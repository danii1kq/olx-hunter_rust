//! Local HTTP API and static file server for the web interface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::analysis::{Analyser, HttpAnalyser};
use crate::config::Config;
use crate::olx::{Collector, OlxCollector};
use crate::service::{
    self, Progress, ProgressFn, ScanRequest, ServiceError, key_present, save_api_key,
};
use crate::storage::{self, RunSummary, StorageError};

const ACTIVE_PHASES: [&str; 4] = ["starting", "searching", "analyzing", "watching"];

/// Mutable state of the current background job, polled by the UI.
#[derive(Debug, Clone, Default)]
pub struct Job {
    pub phase: String,
    pub run_id: Option<i64>,
    pub run: Option<RunSummary>,
    pub processed: i64,
    pub error: Option<String>,
    pub watch: bool,
    pub metrics: Option<Value>,
}

impl Job {
    fn idle() -> Self {
        Self {
            phase: "idle".into(),
            ..Default::default()
        }
    }

    fn active(&self) -> bool {
        ACTIVE_PHASES.contains(&self.phase.as_str())
    }

    fn to_json(&self) -> Value {
        json!({
            "phase": if self.phase.is_empty() { "idle" } else { &self.phase },
            "run_id": self.run_id,
            "run": self.run,
            "processed": self.processed,
            "error": self.error,
            "watch": self.watch,
            "metrics": self.metrics,
        })
    }
}

/// Shared application state.
#[derive(Clone)]
pub struct AppState {
    pub root: PathBuf,
    pub host: String,
    pub token: Arc<String>,
    pub db_path: PathBuf,
    pub config_path: PathBuf,
    pub env_path: PathBuf,
    pub dist: PathBuf,
    pub job: Arc<Mutex<Job>>,
    pub watch_stop: Arc<Mutex<Option<CancellationToken>>>,
    pub collector: Arc<dyn Collector>,
    pub analyser: Arc<dyn Analyser>,
}

/// Construction options; tests inject mock collector and analyser.
pub struct AppOptions {
    pub root: PathBuf,
    pub host: String,
    pub collector: Arc<dyn Collector>,
    pub analyser: Arc<dyn Analyser>,
}

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({"detail": self.message}))).into_response()
    }
}

impl From<ServiceError> for ApiError {
    fn from(error: ServiceError) -> Self {
        match error {
            ServiceError::Busy => Self::conflict("Уже выполняется другое сканирование."),
            ServiceError::Message(message) => Self::bad_request(message),
            ServiceError::Storage(error) => Self::from(error),
            ServiceError::Sqlite(error) => {
                Self::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
            }
        }
    }
}

impl From<StorageError> for ApiError {
    fn from(error: StorageError) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsUpdate {
    config: Value,
    #[serde(default)]
    api_key: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnalysisRequest {
    #[serde(default)]
    retry_failed: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanRequestOptions {
    #[serde(default)]
    retry_failed: bool,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct WatchRequestOptions {
    #[serde(default)]
    interval_seconds: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct FavoriteUpdate {
    favorite: bool,
}

#[derive(Debug, Default, Deserialize)]
struct ListingsQuery {
    run_id: Option<i64>,
    #[serde(default)]
    favorites: bool,
    #[serde(default)]
    included: bool,
    limit: Option<i64>,
    offset: Option<i64>,
    sort: Option<String>,
}

/// Builds the router with all API and static routes.
pub fn create_app(options: AppOptions) -> Router {
    let AppOptions {
        root,
        host,
        collector,
        analyser,
    } = options;
    let state = AppState {
        db_path: root.join("data").join("hunter.sqlite3"),
        config_path: root.join("config.local.toml"),
        env_path: root.join(".env"),
        dist: root.join("frontend").join("dist"),
        root,
        host,
        token: Arc::new(format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        )),
        job: Arc::new(Mutex::new(Job::idle())),
        watch_stop: Arc::new(Mutex::new(None)),
        collector,
        analyser,
    };
    Router::new()
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/settings", put(update_settings))
        .route("/api/scans", post(start_scan))
        .route("/api/scans/current", get(scan_status))
        .route("/api/runs", get(runs))
        .route("/api/listings", get(listings))
        .route("/api/listings/{listing_id}/favorite", put(favorite))
        .route("/api/runs/{run_id}/export", get(export))
        .route("/api/runs/{run_id}/resume-analysis", post(resume_analysis))
        .route("/api/watch", post(start_watch))
        .route("/api/watch/stop", post(stop_watch))
        .route("/", get(index))
        .route("/assets/{*asset}", get(asset))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            local_security,
        ))
        .with_state(state)
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (a, b) in left.iter().zip(right) {
        difference |= a ^ b;
    }
    difference == 0
}

/// Rejects requests that do not come from the local UI process.
async fn local_security(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let expected_origin = format!("http://{}", state.host);
    let headers = request.headers();
    let host_ok = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .map(|host| host == state.host)
        .unwrap_or(false);
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    if !host_ok
        || origin
            .as_deref()
            .is_some_and(|origin| origin != expected_origin)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !matches!(request.method(), &Method::GET | &Method::HEAD) {
        let token_ok = headers
            .get("x-local-token")
            .and_then(|value| value.to_str().ok())
            .map(|token| constant_time_eq(token, state.token.as_str()))
            .unwrap_or(false);
        if origin.as_deref() != Some(expected_origin.as_str()) || !token_ok {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("geolocation=(), camera=(), microphone=()"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data: https://*.olxcdn.com; connect-src 'self'; \
             object-src 'none'; frame-ancestors 'none'; base-uri 'self'",
        ),
    );
    response
}

async fn bootstrap(State(state): State<AppState>) -> Json<Value> {
    let mut setup_completed = service::db_call(&state.db_path, |connection| {
        Ok(storage::setup_completed(connection)?)
    })
    .await
    .unwrap_or(false);
    let config = Config::load(&state.config_path)
        .ok()
        .and_then(|config| serde_json::to_value(config).ok());
    if config.is_none() {
        setup_completed = false;
    }
    Json(json!({
        "token": state.token.as_str(),
        "setup_completed": setup_completed,
        "has_key": key_present(&state.env_path),
        "config": config,
    }))
}

async fn update_settings(
    State(state): State<AppState>,
    Json(update): Json<SettingsUpdate>,
) -> Result<Json<Value>, ApiError> {
    let mut config: Config = serde_json::from_value(update.config.clone())
        .map_err(|error| ApiError::invalid(error.to_string()))?;
    config.validate().map_err(ApiError::invalid)?;
    if let Some(key) = &update.api_key
        && key.contains(['\r', '\n', '\0'])
    {
        return Err(ApiError::invalid("Ключ должен занимать одну строку"));
    }
    if update.api_key.as_deref().unwrap_or_default().is_empty() && !key_present(&state.env_path) {
        return Err(ApiError::invalid("Укажите ключ модели"));
    }
    let serialized = toml::to_string(&config)
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let temporary = state.config_path.with_extension("toml.tmp");
    tokio::fs::write(&temporary, serialized)
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    if let Some(key) = &update.api_key
        && !key.is_empty()
    {
        save_api_key(&state.env_path, key)?;
    }
    tokio::fs::rename(&temporary, &state.config_path)
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    service::prepare_database(state.db_path.clone(), false)
        .await
        .map_err(ApiError::from)?;
    service::db_call(&state.db_path, |connection| {
        storage::mark_setup_completed(connection)?;
        Ok(())
    })
    .await?;
    Ok(Json(
        json!({"ok": true, "has_key": key_present(&state.env_path)}),
    ))
}

fn progress_updater(job: Arc<Mutex<Job>>) -> ProgressFn {
    Arc::new(move |progress: Progress| {
        let mut job = job.lock().expect("job mutex is not poisoned");
        if let Some(phase) = progress.phase {
            if matches!(phase.as_str(), "completed" | "partial" | "failed") {
                job.watch = false;
            }
            job.phase = phase;
        }
        if let Some(run_id) = progress.run_id {
            job.run_id = Some(run_id);
        }
        if let Some(error) = progress.error {
            job.error = Some(error);
        }
        if let Some(watch) = progress.watch {
            job.watch = watch;
        }
        if let Some(metrics) = progress.metrics {
            job.metrics = Some(metrics);
        }
    })
}

fn begin_job(state: &AppState, run_id: Option<i64>, watch: bool) -> Result<(), ApiError> {
    let mut job = state.job.lock().expect("job mutex is not poisoned");
    if job.active() {
        return Err(ApiError::conflict("Поиск уже выполняется"));
    }
    *job = Job {
        phase: "starting".into(),
        run_id,
        watch,
        ..Default::default()
    };
    Ok(())
}

fn fail_job(job: &Arc<Mutex<Job>>, message: &str) {
    let mut job = job.lock().expect("job mutex is not poisoned");
    job.phase = "failed".into();
    job.error = Some(message.to_string());
    job.watch = false;
}

async fn start_scan(
    State(state): State<AppState>,
    Json(options): Json<ScanRequestOptions>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if options.limit == Some(0) {
        return Err(ApiError::invalid("limit должен быть положительным"));
    }
    if !state.config_path.exists() || !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала завершите настройку"));
    }
    let config = Config::load(&state.config_path).map_err(ApiError::bad_request)?;
    begin_job(&state, None, false)?;
    let mut request = ScanRequest::new(config, state.db_path.clone());
    request.use_ai = true;
    request.limit = options.limit;
    request.retry_failed = options.retry_failed;
    let job = state.job.clone();
    let progress = progress_updater(job.clone());
    let collector = state.collector.clone();
    let analyser = state.analyser.clone();
    tokio::spawn(async move {
        match service::run_scan(request, collector, analyser, Some(progress)).await {
            Ok(outcome) => {
                let mut job = job.lock().expect("job mutex is not poisoned");
                if outcome.partial {
                    job.phase = "partial".into();
                } else {
                    job.phase = "completed".into();
                }
                job.error = outcome.message;
            }
            Err(error) => fail_job(&job, &error.to_string()),
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

async fn start_watch(
    State(state): State<AppState>,
    Json(options): Json<WatchRequestOptions>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if let Some(interval) = options.interval_seconds
        && !(15..=3600).contains(&interval)
    {
        return Err(ApiError::invalid(
            "interval_seconds должен быть от 15 до 3600",
        ));
    }
    if !state.config_path.exists() || !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала завершите настройку"));
    }
    let config = Config::load(&state.config_path).map_err(ApiError::bad_request)?;
    begin_job(&state, None, true)?;
    let stop = CancellationToken::new();
    *state
        .watch_stop
        .lock()
        .expect("watch mutex is not poisoned") = Some(stop.clone());
    let job = state.job.clone();
    let progress = progress_updater(job.clone());
    let collector = state.collector.clone();
    let analyser = state.analyser.clone();
    let db_path = state.db_path.clone();
    let watch_stop = state.watch_stop.clone();
    tokio::spawn(async move {
        let result = service::run_watch(
            config,
            db_path,
            collector,
            analyser,
            Some(progress),
            stop.clone(),
            options.interval_seconds,
        )
        .await;
        let mut current = watch_stop.lock().expect("watch mutex is not poisoned");
        if current.as_ref().is_some_and(|token| token == &stop) {
            *current = None;
        }
        match result {
            Ok(()) => {
                let mut job = job.lock().expect("job mutex is not poisoned");
                job.phase = "completed".into();
                job.watch = false;
            }
            Err(error) => fail_job(&job, &error.to_string()),
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

async fn stop_watch(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    let token = state
        .watch_stop
        .lock()
        .expect("watch mutex is not poisoned")
        .clone();
    let Some(token) = token else {
        return Err(ApiError::conflict("Фоновый поиск не запущен"));
    };
    token.cancel();
    Ok(Json(json!({"stopping": true})))
}

async fn scan_status(State(state): State<AppState>) -> Json<Value> {
    let mut job = state.job.lock().expect("job mutex is not poisoned").clone();
    if job.phase.is_empty() {
        job.phase = "idle".into();
    }
    if (job.run_id.is_some() || job.phase == "idle")
        && let Ok(rows) = service::summaries(&state.db_path, job.run_id, 1).await
        && let Some(run) = rows.into_iter().next()
    {
        job.run_id = Some(run.id);
        if job.phase == "idle" {
            job.phase = run.status.clone();
        }
        job.processed = run.saved;
        job.run = Some(run);
    }
    Json(job.to_json())
}

async fn runs(State(state): State<AppState>) -> Result<Json<Vec<RunSummary>>, ApiError> {
    Ok(Json(service::summaries(&state.db_path, None, 100).await?))
}

async fn listings(
    State(state): State<AppState>,
    Query(query): Query<ListingsQuery>,
) -> Result<Json<Vec<storage::ListingRow>>, ApiError> {
    let request = storage::ListingQuery {
        run_id: query.run_id,
        favorites: query.favorites,
        included_only: query.included,
        limit: query.limit.unwrap_or(200).clamp(1, 500),
        offset: query.offset.unwrap_or(0).max(0),
        sort: query
            .sort
            .as_deref()
            .and_then(storage::ListingSort::parse)
            .unwrap_or_default(),
    };
    let rows = service::db_call(&state.db_path, move |connection| {
        Ok(storage::listing_rows(connection, &request)?)
    })
    .await?;
    Ok(Json(rows))
}

async fn favorite(
    State(state): State<AppState>,
    AxumPath(listing_id): AxumPath<i64>,
    Json(update): Json<FavoriteUpdate>,
) -> Result<Json<Value>, ApiError> {
    let ids = service::db_call(&state.db_path, move |connection| {
        Ok(storage::set_favorite(
            connection,
            listing_id,
            update.favorite,
        )?)
    })
    .await?;
    if ids.is_empty() {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Объявление не найдено",
        ));
    }
    Ok(Json(json!({"favorite": update.favorite, "ids": ids})))
}

async fn resume_analysis(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<i64>,
    Json(options): Json<AnalysisRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала укажите ключ модели"));
    }
    let rows = service::summaries(&state.db_path, Some(run_id), 1).await?;
    let Some(run) = rows.into_iter().next() else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Запуск не найден"));
    };
    if run.pending == 0 {
        return Err(ApiError::conflict("В очереди этого запуска нет объявлений"));
    }
    if run.pending == run.needs_retry && !options.retry_failed {
        return Err(ApiError::conflict(
            "Оставшиеся карточки требуют явного повтора",
        ));
    }
    if let Some(retry_at) = &run.analysis_retry_at
        && let Ok(until) = chrono::DateTime::parse_from_rfc3339(retry_at)
        && until > chrono::Utc::now()
    {
        return Err(ApiError::conflict("Сервис модели ещё ограничивает запросы"));
    }
    begin_job(&state, Some(run_id), false)?;
    let job = state.job.clone();
    let progress = progress_updater(job.clone());
    let analyser = state.analyser.clone();
    let db_path = state.db_path.clone();
    tokio::spawn(async move {
        match service::resume_analysis(
            db_path,
            run_id,
            options.retry_failed,
            analyser,
            Some(progress),
        )
        .await
        {
            Ok((partial, message)) => {
                let mut job = job.lock().expect("job mutex is not poisoned");
                job.phase = if partial {
                    "partial".into()
                } else {
                    "completed".into()
                };
                job.error = message;
            }
            Err(error) => fail_job(&job, &error.to_string()),
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

async fn export(
    State(state): State<AppState>,
    AxumPath(run_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let rows = service::db_call(&state.db_path, move |connection| {
        if !storage::run_exists(connection, run_id)? {
            return Err(ServiceError::Message("Запуск не найден".into()));
        }
        Ok(storage::export_rows(connection, run_id)?)
    })
    .await
    .map_err(|error| match error {
        ServiceError::Message(message) => ApiError::new(StatusCode::NOT_FOUND, message),
        other => other.into(),
    })?;
    let body = export_csv(&rows).map_err(internal)?;
    let mut response = Response::new(Body::from(body));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"olx-run-{run_id}.csv\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok(response)
}

/// Builds the UTF-8 BOM CSV shared by the HTTP endpoint and the CLI export.
pub fn export_csv(rows: &[(String, String)]) -> Result<String, String> {
    let mut writer = csv::WriterBuilder::new()
        .quote_style(csv::QuoteStyle::Always)
        .from_writer(Vec::new());
    writer
        .write_record([
            "score",
            "price_kzt",
            "title",
            "city",
            "verdict",
            "summary",
            "risks",
            "url",
        ])
        .map_err(|error| error.to_string())?;
    for (snapshot, result) in rows {
        let item: Value = serde_json::from_str(snapshot).unwrap_or(Value::Null);
        let result: Value = serde_json::from_str(result).unwrap_or(Value::Null);
        let risks = result
            .get("risks")
            .and_then(Value::as_array)
            .map(|risks| {
                risks
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        let values = [
            text_value(result.get("score")),
            text_value(item.get("price_kzt")),
            text_value(item.get("title")),
            text_value(item.get("city")),
            text_value(result.get("verdict")),
            text_value(result.get("summary")),
            risks,
            text_value(item.get("url")),
        ];
        writer
            .write_record(values.iter().map(|value| sanitize_csv(value)))
            .map_err(|error| error.to_string())?;
    }
    let bytes = writer
        .into_inner()
        .map_err(|error| error.into_error().to_string())?;
    Ok(format!("\u{feff}{}", String::from_utf8_lossy(&bytes)))
}

fn text_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn sanitize_csv(value: &str) -> String {
    if value
        .trim_start()
        .starts_with(['=', '+', '-', '@', '\t', '\r'])
    {
        format!("'{value}")
    } else {
        value.to_string()
    }
}

fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

async fn index(State(state): State<AppState>) -> Response {
    let path = state.dist.join("index.html");
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], bytes).into_response(),
        Err(_) => ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Интерфейс ещё не собран")
            .into_response(),
    }
}

async fn asset(State(state): State<AppState>, AxumPath(asset): AxumPath<String>) -> Response {
    let base = state.dist.join("assets");
    let Ok(base) = base.canonicalize() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(target) = base.join(&asset).canonicalize() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !target.starts_with(&base) || !target.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Ok(bytes) = tokio::fs::read(&target).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = match target.extension().and_then(|extension| extension.to_str()) {
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("map") => "application/json",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, content_type)], bytes).into_response()
}

/// Starts the local server, preparing the database first.
pub async fn serve(root: PathBuf, bind: &str) -> anyhow::Result<()> {
    let db_path = root.join("data").join("hunter.sqlite3");
    service::prepare_database(db_path, true).await?;
    let app = create_app(AppOptions {
        root,
        host: bind.to_string(),
        collector: Arc::new(OlxCollector::new()),
        analyser: Arc::new(HttpAnalyser::new()),
    });
    let listener = tokio::net::TcpListener::bind(bind).await?;
    println!("OLX Hunter запущен на http://{bind}");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn test_app(root: &std::path::Path) -> Router {
        create_app(AppOptions {
            root: root.to_path_buf(),
            host: "127.0.0.1:8765".into(),
            collector: Arc::new(crate::olx::OlxCollector::new()),
            analyser: Arc::new(HttpAnalyser::new()),
        })
    }

    async fn body_json(response: Response) -> Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    }

    #[tokio::test]
    async fn bootstrap_is_local_only_and_returns_a_token() {
        let dir = tempfile::tempdir().unwrap();
        let app = test_app(dir.path());
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/bootstrap")
                    .header("Host", "evil.example:8765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/bootstrap")
                    .header("Host", "127.0.0.1:8765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await;
        assert!(body["token"].as_str().unwrap().len() > 20);
        assert_eq!(body["setup_completed"], false);
    }

    #[tokio::test]
    async fn mutating_requests_require_origin_and_token() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        storage::initialize(&dir.path().join("data").join("hunter.sqlite3")).unwrap();
        let app = test_app(dir.path());
        let bootstrap = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/bootstrap")
                    .header("Host", "127.0.0.1:8765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let token = body_json(bootstrap).await["token"]
            .as_str()
            .unwrap()
            .to_string();
        let payload = json!({
            "config": {
                "query": "ThinkPad", "city": "Алматы", "max_price_kzt": 200000,
                "max_age_hours": 72, "min_score": 8, "desired": [], "red_flags": [],
                "reference_price_kzt": null, "request_delay_seconds": 0.2,
                "max_pages": 50, "max_navigations": 500, "watch_interval_seconds": 120,
                "ai": {"model": "test", "max_per_run": 20, "max_per_day": 50, "workers": 2}
            },
            "api_key": "synthetic-secret"
        })
        .to_string();
        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header("Host", "127.0.0.1:8765")
                    .header("Content-Type", "application/json")
                    .body(Body::from(payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::FORBIDDEN);
        let authorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri("/api/settings")
                    .header("Host", "127.0.0.1:8765")
                    .header("Origin", "http://127.0.0.1:8765")
                    .header("X-Local-Token", token)
                    .header("Content-Type", "application/json")
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authorized.status(), StatusCode::OK);
        assert!(dir.path().join("config.local.toml").exists());
        assert!(
            std::fs::read_to_string(dir.path().join(".env"))
                .unwrap()
                .contains("synthetic-secret")
        );
        let saved = Config::load(&dir.path().join("config.local.toml")).unwrap();
        assert_eq!(saved.query, "ThinkPad");
    }

    #[test]
    fn export_csv_neutralizes_formulas() {
        let rows = vec![(
            serde_json::json!({
                "url": "https://www.olx.kz/d/obyavlenie/x-ID1.html",
                "title": "=cmd|' /C calc'!A0",
                "city": "Алматы",
                "price_kzt": 170000,
            })
            .to_string(),
            serde_json::json!({
                "score": 8,
                "summary": "+SUM(A1)",
                "risks": ["@risk"],
                "verdict": "inspect",
            })
            .to_string(),
        )];
        let csv = export_csv(&rows).unwrap();
        assert!(csv.starts_with('\u{feff}'));
        assert!(csv.contains("\"score\",\"price_kzt\",\"title\""));
        assert!(csv.contains("\"'=cmd|"));
        assert!(csv.contains("\"'+SUM(A1)\""));
        assert!(csv.contains("\"'@risk\""));
    }
}
