//! Local HTTP API and static file server for the web interface.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::analysis::{Analyser, HttpAnalyser};
use crate::config::Config;
use crate::olx::{Collector, OlxCollector};
use crate::service::{
    self, Progress, ProgressFn, ScanRequest, ServiceError, key_present, save_api_key,
};
use crate::storage::{self, RunSummary, StorageError};
use crate::telegram::{self, TelegramSettings};

const ACTIVE_PHASES: [&str; 5] = ["queued", "starting", "searching", "analyzing", "watching"];

/// How the server is exposed: trusted loopback UI or public Telegram Mini App.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeMode {
    Local,
    Telegram,
}

impl RuntimeMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Telegram => "telegram",
        }
    }
}

/// Fixed-window limiter for expensive public endpoints (auth exchange).
#[derive(Default)]
pub struct RateLimiter {
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    fn allow(&self, key: &str, limit: usize, window: Duration) -> bool {
        let now = Instant::now();
        let mut hits = self
            .hits
            .lock()
            .expect("rate limiter mutex is not poisoned");
        let queue = hits.entry(key.to_string()).or_default();
        while queue
            .front()
            .is_some_and(|at| now.duration_since(*at) > window)
        {
            queue.pop_front();
        }
        if queue.len() >= limit {
            return false;
        }
        queue.push_back(now);
        true
    }
}

/// Authenticated Telegram identity attached to protected requests.
#[derive(Debug, Clone)]
pub struct TelegramContext {
    pub user_id: i64,
    pub is_admin: bool,
}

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
    stop: Option<CancellationToken>,
}

type JobHandle = Arc<Mutex<Job>>;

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
    jobs: Arc<Mutex<HashMap<Option<i64>, JobHandle>>>,
    scan_slot: Arc<Semaphore>,
    chat: Arc<crate::chat::Chat>,
    pub collector: Arc<dyn Collector>,
    pub analyser: Arc<dyn Analyser>,
    pub mode: RuntimeMode,
    pub telegram: Option<TelegramSettings>,
    pub auth_limiter: Arc<RateLimiter>,
    pub worker_heartbeat: Arc<Mutex<Option<Instant>>>,
}

/// Construction options; tests inject mock collector and analyser.
pub struct AppOptions {
    pub root: PathBuf,
    pub host: String,
    pub collector: Arc<dyn Collector>,
    pub analyser: Arc<dyn Analyser>,
    pub mode: RuntimeMode,
    pub telegram: Option<TelegramSettings>,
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

#[derive(Debug, Deserialize)]
struct SavedProfileUpdate {
    name: String,
    config: Value,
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
    q: Option<String>,
    min_price_kzt: Option<i64>,
    max_price_kzt: Option<i64>,
    verdict: Option<String>,
    condition: Option<String>,
    #[serde(default)]
    price_drop: bool,
    #[serde(default)]
    new: bool,
    min_score: Option<u8>,
    #[serde(default)]
    has_median: bool,
    discount_min: Option<f64>,
}

/// Builds the router with all API and static routes.
pub fn create_app(options: AppOptions) -> Router {
    create_app_with_state(options).0
}

/// Builds the router together with the shared state (used by `serve` to
/// restore persisted watches before accepting requests).
pub fn create_app_with_state(options: AppOptions) -> (Router, AppState) {
    let AppOptions {
        root,
        host,
        collector,
        analyser,
        mode,
        telegram,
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
        jobs: Arc::new(Mutex::new(HashMap::new())),
        scan_slot: Arc::new(Semaphore::new(1)),
        chat: Arc::new(crate::chat::Chat::new()),
        collector,
        analyser,
        mode,
        telegram,
        auth_limiter: Arc::new(RateLimiter::default()),
        worker_heartbeat: Arc::new(Mutex::new(None)),
    };
    let routes = Router::new()
        .route("/healthz", get(healthz))
        .route("/telegram/webhook", post(telegram_webhook))
        .route("/api/telegram/auth", post(telegram_auth))
        .route("/api/bootstrap", get(bootstrap))
        .route("/api/categories", get(categories))
        .route("/api/categories/suggest", get(suggest_category))
        .route("/api/settings", put(update_settings))
        .route("/api/scans", post(start_scan))
        .route("/api/scans/current", get(scan_status))
        .route("/api/runs", get(runs))
        .route("/api/listings", get(listings))
        .route("/api/listings/{listing_id}/favorite", put(favorite))
        .route("/api/listings/{listing_id}/prices", get(listing_prices))
        .route(
            "/api/listings/{listing_id}/market/refresh",
            post(refresh_listing_market),
        )
        .route(
            "/api/listings/{listing_id}/reanalyze",
            post(reanalyze_listing),
        )
        .route(
            "/api/runs/{run_id}/export",
            get(export).post(export_to_telegram),
        )
        .route("/api/runs/{run_id}/resume-analysis", post(resume_analysis))
        .route("/api/watch", get(watch_state).post(start_watch))
        .route("/api/watch/stop", post(stop_watch))
        .route("/api/access/users", get(access_users))
        .route("/api/access/grant", post(access_grant))
        .route("/api/access/revoke", post(access_revoke))
        .route("/api/profiles", get(list_profiles).post(save_profile))
        .route("/api/profiles/{profile_id}", delete(delete_profile))
        .route("/api/pets/search", post(pet_search))
        .route("/api/pets/library", get(pet_library))
        .route(
            "/api/chat",
            post(listing_chat).layer(axum::extract::DefaultBodyLimit::max(4096)),
        )
        .route("/api/pets/search/{search_id}", get(pet_search_status))
        .route("/api/pets/{card_id}", get(pet_card))
        .route("/api/pets/{card_id}/favorite", post(pet_favorite))
        .route("/api/pets/{card_id}/hide", post(pet_hide))
        .route("/api/stats", get(owner_stats))
        .route("/api/admin/stats", get(admin_stats))
        .route("/", get(index))
        .route("/assets/{*asset}", get(asset));
    let router = match state.mode {
        RuntimeMode::Local => routes.layer(middleware::from_fn_with_state(
            state.clone(),
            local_security,
        )),
        RuntimeMode::Telegram => routes.layer(middleware::from_fn_with_state(
            state.clone(),
            telegram_security,
        )),
    }
    .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024))
    .with_state::<()>(state.clone());
    (router, state)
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

fn is_loopback_host(host: &str) -> bool {
    let hostname = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map(|(name, _)| name).unwrap_or(host)
    };
    matches!(hostname, "127.0.0.1" | "localhost" | "::1")
}

/// Rejects requests that do not come from the local UI process.
async fn local_security(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let expected_origin = format!("http://{}", state.host);
    let headers = request.headers();
    let request_host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    // Loopback names with any port stay accepted (Docker port publishing),
    // while foreign hostnames are still rejected (DNS rebinding).
    let host_ok = request_host == state.host || is_loopback_host(&request_host);
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    if !host_ok
        || origin.as_deref().is_some_and(|origin| {
            origin != expected_origin && origin != format!("http://{request_host}")
        })
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !matches!(request.method(), &Method::GET | &Method::HEAD) {
        let token_ok = headers
            .get("x-local-token")
            .and_then(|value| value.to_str().ok())
            .map(|token| constant_time_eq(token, state.token.as_str()))
            .unwrap_or(false);
        let origin_ok = origin.as_deref() == Some(expected_origin.as_str())
            || origin.as_deref() == Some(format!("http://{request_host}").as_str());
        if !origin_ok || !token_ok {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let mut response = next.run(request).await;
    apply_security_headers(response.headers_mut());
    response
}

fn apply_security_headers(headers: &mut axum::http::HeaderMap) {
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
            "default-src 'self'; script-src 'self' https://telegram.org; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data: https://*.olxcdn.com; connect-src 'self'; \
             object-src 'none'; frame-ancestors 'none'; base-uri 'self'",
        ),
    );
}

/// Guards the public Mini App API with Telegram sessions and the webhook
/// with its shared secret. Static assets and `/healthz` stay public.
async fn telegram_security(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_string();
    if path == "/telegram/webhook" {
        // Fail closed: without a webhook secret anyone could forge
        // Telegram updates (registering users, fake favorites callbacks).
        let Some(secret) = state
            .telegram
            .as_ref()
            .and_then(|settings| settings.webhook_secret.as_ref())
        else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let presented = request
            .headers()
            .get("x-telegram-bot-api-secret-token")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !constant_time_eq(presented, secret) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut response = next.run(request).await;
        apply_security_headers(response.headers_mut());
        return response;
    }
    if path.starts_with("/api/") && path != "/api/telegram/auth" {
        let Some(settings) = &state.telegram else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        let now = chrono::Utc::now().timestamp();
        let presented = request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_string();
        let Some((user_id, epoch)) =
            telegram::verify_session(&presented, &settings.session_secret, now)
        else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        let db_path = state.db_path.clone();
        let user = match service::db_call(&db_path, move |connection| {
            Ok(storage::telegram_user(connection, user_id)?)
        })
        .await
        {
            Ok(user) => user,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
        let Some(user) = user else {
            return StatusCode::UNAUTHORIZED.into_response();
        };
        if !(user.access || settings.is_admin(user.user_id)) || user.session_epoch != epoch {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        request.extensions_mut().insert(TelegramContext {
            user_id: user.user_id,
            is_admin: settings.is_admin(user.user_id),
        });
    }
    let mut response = next.run(request).await;
    apply_security_headers(response.headers_mut());
    response
}

async fn healthz(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let schema = service::db_call(&state.db_path, |connection| {
        connection.query_row("SELECT 1", [], |_| Ok(()))?;
        Ok((
            storage::schema_version(connection)?,
            storage::watch_problem(connection)?,
        ))
    })
    .await;
    let worker_alive = state
        .worker_heartbeat
        .lock()
        .expect("heartbeat mutex is not poisoned")
        .is_some_and(|at| at.elapsed() < Duration::from_secs(120));
    match schema {
        Ok((schema, watch_problem))
            if schema == storage::SCHEMA_VERSION && worker_alive && watch_problem.is_none() =>
        {
            (
                StatusCode::OK,
                Json(json!({
                    "ok": true,
                    "mode": state.mode.as_str(),
                    "db": "ok",
                    "schema": schema,
                    "worker": "ok",
                    "watches": "ok",
                })),
            )
        }
        Ok((schema, watch_problem)) => {
            let watch_failed = watch_problem.is_some();
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({
                    "ok": false,
                    "mode": state.mode.as_str(),
                    "db": "ok",
                    "schema": schema,
                    "expected_schema": storage::SCHEMA_VERSION,
                    "worker": if worker_alive { "ok" } else { "stale" },
                    "watches": if watch_failed { "error" } else { "ok" },
                    "watch_error": watch_problem.as_ref().and_then(|row| row.last_error.clone()),
                })),
            )
        }
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "ok": false,
                "mode": state.mode.as_str(),
                "db": "error",
                "schema": null,
                "worker": if worker_alive { "ok" } else { "stale" },
                "watches": "unknown",
            })),
        ),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TelegramAuthRequest {
    init_data: String,
}

async fn telegram_auth(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(request): Json<TelegramAuthRequest>,
) -> Result<Json<Value>, ApiError> {
    let Some(settings) = &state.telegram else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Telegram не настроен"));
    };
    let client_ip = headers
        .get("cf-connecting-ip")
        .or_else(|| headers.get("x-forwarded-for"))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("unknown")
        .to_string();
    if !state
        .auth_limiter
        .allow(&client_ip, 10, Duration::from_secs(60))
    {
        return Err(ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Слишком много попыток входа",
        ));
    }
    let now = chrono::Utc::now().timestamp();
    let identity = telegram::validate_init_data(&request.init_data, &settings.bot_token, now)
        .map_err(|error| ApiError::new(StatusCode::UNAUTHORIZED, error))?;
    if let Some(query_id) = &identity.query_id {
        let query_id = query_id.clone();
        let user_id = identity.user_id;
        let fresh = service::db_call(&state.db_path, move |connection| {
            Ok(storage::remember_query_id(connection, &query_id, user_id)?)
        })
        .await
        .map_err(ApiError::from)?;
        if !fresh {
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "initData уже использован",
            ));
        }
    }
    let force_admin = settings.is_admin(identity.user_id);
    let username = identity.username.clone();
    let first_name = identity.first_name.clone();
    let user_id = identity.user_id;
    service::db_call(&state.db_path, move |connection| {
        storage::upsert_telegram_user(
            connection,
            user_id,
            user_id,
            username.as_deref(),
            first_name.as_deref(),
            force_admin,
        )?;
        Ok(())
    })
    .await
    .map_err(ApiError::from)?;
    let row = service::db_call(&state.db_path, move |connection| {
        Ok(storage::telegram_user(connection, user_id)?)
    })
    .await
    .map_err(ApiError::from)?
    .ok_or_else(|| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "пользователь не сохранён",
        )
    })?;
    let token = telegram::issue_session(
        row.user_id,
        row.session_epoch,
        &settings.session_secret,
        now,
    );
    Ok(Json(json!({
        "token": token,
        "user_id": row.user_id,
        "access": row.access || settings.is_admin(row.user_id),
        "is_admin": settings.is_admin(row.user_id),
    })))
}

async fn telegram_webhook(
    State(state): State<AppState>,
    Json(update): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let Some(settings) = state.telegram.clone() else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Telegram не настроен"));
    };
    let update_id = update.get("update_id").and_then(Value::as_i64);
    if let Some(update_id) = update_id {
        let seen = service::db_call(&state.db_path, move |connection| {
            Ok(storage::telegram_update_seen(connection, update_id)?)
        })
        .await
        .map_err(ApiError::from)?;
        if seen {
            return Ok(Json(json!({"ok": true, "duplicate": true})));
        }
    }
    if let Err(error) = telegram::handle_update(&settings, &state.db_path, &update).await {
        eprintln!("Telegram webhook error: {error}");
        return Err(ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "webhook error",
        ));
    }
    // Acknowledge only after successful processing: if handling failed,
    // Telegram retries and the update is not lost as a duplicate.
    if let Some(update_id) = update_id
        && let Err(error) = service::db_call(&state.db_path, move |connection| {
            storage::remember_update(connection, update_id)?;
            Ok(())
        })
        .await
    {
        eprintln!("Не удалось сохранить update_id: {error}");
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccessUpdate {
    user_id: i64,
}

#[derive(Debug, Default, Deserialize)]
struct AccessQuery {
    #[serde(default)]
    pending: bool,
}

fn require_admin(
    state: &AppState,
    context: &Option<axum::Extension<TelegramContext>>,
) -> Result<(), ApiError> {
    if state.mode == RuntimeMode::Local {
        return Ok(());
    }
    match context {
        Some(axum::Extension(context)) if context.is_admin => Ok(()),
        _ => Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Требуется доступ владельца",
        )),
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PetMarkUpdate {
    favorite: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct PetHideUpdate {
    hidden: Option<bool>,
}

fn pet_search_owner(state: &AppState, context: &Option<axum::Extension<TelegramContext>>) -> i64 {
    request_owner(state, context).unwrap_or(0)
}

fn pet_search_error(error: crate::pet_search::PetSearchError) -> ApiError {
    use crate::pet_search::PetSearchError;
    match error {
        PetSearchError::Invalid(message) => ApiError::bad_request(message),
        PetSearchError::Collector(message) => ApiError::new(StatusCode::BAD_GATEWAY, message),
        PetSearchError::Database(message) => {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, message)
        }
    }
}

async fn pet_search(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Json(filters): Json<crate::pet::PetFilters>,
) -> Result<Json<crate::pet_search::PetSearchResponse>, ApiError> {
    let owner = pet_search_owner(&state, &context);
    let response = crate::pet_search::search_pets(
        state.db_path.clone(),
        state.collector.clone(),
        owner,
        filters,
    )
    .await
    .map_err(pet_search_error)?;
    Ok(Json(response))
}

async fn listing_chat(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Json(question): Json<crate::chat::Question>,
) -> Result<Json<crate::chat::Reply>, ApiError> {
    use crate::chat::Error;
    let owner = request_owner(&state, &context);
    if state.mode == RuntimeMode::Telegram && owner.is_none() {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Войдите через Telegram",
        ));
    }
    state
        .chat
        .ask(&state.db_path, owner, question)
        .await
        .map(Json)
        .map_err(|e| match e {
            Error::Invalid => ApiError::bad_request("Введите вопрос до 500 символов."),
            Error::Expired => {
                ApiError::conflict("Карточка изменилась или чат устарел. Начните новый чат.")
            }
            Error::NotFound => ApiError::new(StatusCode::NOT_FOUND, "Объявление недоступно."),
            Error::Busy => ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "Чат занят или исчерпан лимит вопросов. Попробуйте позже.",
            ),
            Error::Unavailable => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Не удалось получить ответ. Попробуйте ещё раз.",
            ),
        })
}

async fn pet_library(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<crate::pet_search::PetLibrary>, ApiError> {
    crate::pet_search::pet_library(&state.db_path, pet_search_owner(&state, &context))
        .await
        .map(Json)
        .map_err(pet_search_error)
}

async fn pet_search_status(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(search_id): AxumPath<i64>,
) -> Result<Json<crate::pet_search::PetSearchResponse>, ApiError> {
    let owner = pet_search_owner(&state, &context);
    let response = crate::pet_search::get_pet_search(&state.db_path, owner, search_id)
        .await
        .map_err(pet_search_error)?;
    match response {
        Some(response) => Ok(Json(response)),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Поиск питомцев не найден",
        )),
    }
}

async fn pet_card(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(card_id): AxumPath<i64>,
) -> Result<Json<crate::pet_search::PetCardResponse>, ApiError> {
    let owner = pet_search_owner(&state, &context);
    let card = crate::pet_search::get_pet_card(&state.db_path, owner, card_id)
        .await
        .map_err(pet_search_error)?;
    match card {
        Some(card) => Ok(Json(card)),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Карточка питомца не найдена",
        )),
    }
}

async fn pet_favorite(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(card_id): AxumPath<i64>,
    Json(update): Json<PetMarkUpdate>,
) -> Result<Json<Value>, ApiError> {
    let owner = pet_search_owner(&state, &context);
    let favorite = crate::pet_search::set_pet_mark(
        &state.db_path,
        owner,
        card_id,
        crate::pet_search::PetMarkKind::Favorite,
        update.favorite,
    )
    .await
    .map_err(pet_search_error)?;
    match favorite {
        Some(favorite) => Ok(Json(json!({"id": card_id, "favorite": favorite}))),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Карточка питомца не найдена",
        )),
    }
}

async fn pet_hide(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(card_id): AxumPath<i64>,
    Json(update): Json<PetHideUpdate>,
) -> Result<Json<Value>, ApiError> {
    let owner = pet_search_owner(&state, &context);
    let hidden = crate::pet_search::set_pet_mark(
        &state.db_path,
        owner,
        card_id,
        crate::pet_search::PetMarkKind::Hidden,
        update.hidden,
    )
    .await
    .map_err(pet_search_error)?;
    match hidden {
        Some(hidden) => Ok(Json(json!({"id": card_id, "hidden": hidden}))),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Карточка питомца не найдена",
        )),
    }
}

/// Workspace owner for this request: the Telegram user, or `None` locally.
fn request_owner(
    state: &AppState,
    context: &Option<axum::Extension<TelegramContext>>,
) -> Option<i64> {
    if state.mode != RuntimeMode::Telegram {
        return None;
    }
    context
        .as_ref()
        .map(|axum::Extension(context)| context.user_id)
}

/// Loads the profile for a scan: per-user DB config in Telegram mode,
/// the local TOML file otherwise. Users from `UNLIMITED_TELEGRAM_IDS` get
/// unlimited model-request budgets (`0` = no limit) regardless of the
/// values stored in their profile, so saving settings cannot revoke it.
/// The zero budgets are also written into the run profile, which keeps
/// resumed analyses unlimited too.
async fn load_request_config(state: &AppState, owner: Option<i64>) -> Result<Config, ApiError> {
    match owner {
        Some(user_id) => {
            let stored = service::db_call(&state.db_path, move |connection| {
                Ok(storage::user_config(connection, user_id)?)
            })
            .await
            .map_err(ApiError::from)?;
            let Some((profile, _)) = stored else {
                return Err(ApiError::bad_request("Сначала завершите настройку"));
            };
            let mut config = Config::from_profile_json(&profile).map_err(ApiError::bad_request)?;
            crate::telegram::apply_server_model_limits(Some(user_id), &mut config);
            Ok(config)
        }
        None => Config::load(&state.config_path).map_err(ApiError::bad_request),
    }
}

/// The full OLX category tree (flat, sorted by slug path) for the picker.
async fn categories() -> Json<Value> {
    Json(json!({"categories": crate::categories::all()}))
}

#[derive(Debug, Deserialize)]
struct SuggestQuery {
    q: Option<String>,
}

/// Suggests a category for a free-form search text ("телефон" ->
/// "Мобильные телефоны / смартфоны"). Null when nothing generic matches.
async fn suggest_category(Query(query): Query<SuggestQuery>) -> Json<Value> {
    let text = query.q.as_deref().unwrap_or_default();
    match crate::categories::suggest(text) {
        Some(category) => Json(json!({
            "category_id": category.id,
            "name": category.name,
            "path": crate::categories::path_names(category.id),
        })),
        None => Json(json!({"category_id": null})),
    }
}

/// Service health for the owner: watches, queues, AI attempts and outbox.
async fn admin_stats(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &context)?;
    let worker_heartbeat_age = state
        .worker_heartbeat
        .lock()
        .expect("heartbeat mutex is not poisoned")
        .map(|at| at.elapsed().as_secs());
    let delivery_worker_alive = worker_heartbeat_age.is_some_and(|age| age < 120);
    let sqlite_diagnostics = service::db_diagnostics_for(&state.db_path);
    let stats = service::db_call(&state.db_path, move |connection| {
        let mut outbox = serde_json::Map::new();
        {
            let mut statement = connection
                .prepare("SELECT status, count(*) FROM telegram_outbox GROUP BY status")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (status, count) = row?;
                outbox.insert(status, json!(count));
            }
        }
        let mut runs = serde_json::Map::new();
        {
            let mut statement =
                connection.prepare("SELECT status, count(*) FROM runs GROUP BY status")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (status, count) = row?;
                runs.insert(status, json!(count));
            }
        }
        let today = chrono::Utc::now()
            .date_naive()
            .format("%Y-%m-%d")
            .to_string();
        let attempts_today: i64 = connection.query_row(
            "SELECT count(*) FROM attempts WHERE started_at>=?",
            [&today],
            |row| row.get(0),
        )?;
        let mut attempts_by_outcome = serde_json::Map::new();
        {
            let mut statement = connection.prepare(
                "SELECT outcome, count(*) FROM attempts WHERE started_at>=? GROUP BY outcome",
            )?;
            let rows = statement.query_map([&today], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (outcome, count) = row?;
                attempts_by_outcome.insert(outcome, json!(count));
            }
        }
        let mut answered_models = serde_json::Map::new();
        {
            let mut statement = connection.prepare(
                "SELECT COALESCE(answered_model, 'unknown'), count(*) FROM attempts
                 WHERE started_at>=? GROUP BY answered_model",
            )?;
            let rows = statement.query_map([&today], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (model, count) = row?;
                answered_models.insert(model, json!(count));
            }
        }
        let mut fallback_reasons = serde_json::Map::new();
        {
            let mut statement = connection.prepare(
                "SELECT COALESCE(fallback_reason, 'none'), count(*) FROM attempts
                 WHERE started_at>=? GROUP BY fallback_reason",
            )?;
            let rows = statement.query_map([&today], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (reason, count) = row?;
                fallback_reasons.insert(reason, json!(count));
            }
        }
        let avg_model_ms: Option<f64> = connection.query_row(
            "SELECT avg(duration_ms) FROM attempts WHERE started_at>=? AND duration_ms IS NOT NULL",
            [&today],
            |row| row.get(0),
        )?;
        let mut webhook_outbox = serde_json::Map::new();
        {
            let mut statement = connection
                .prepare("SELECT status, count(*) FROM webhook_outbox GROUP BY status")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (status, count) = row?;
                webhook_outbox.insert(status, json!(count));
            }
        }
        let pending_queue: i64 = connection.query_row(
            "SELECT count(*) FROM run_items WHERE analysis_input IS NOT NULL AND result IS NULL",
            [],
            |row| row.get(0),
        )?;
        // Market analytics diagnostics for the admin panel.
        let mut market_status = serde_json::Map::new();
        let mut excluded_reasons = serde_json::Map::new();
        let mut total_cards = 0i64;
        let mut cards_with_median = 0i64;
        {
            let mut statement = connection.prepare("SELECT market_json FROM run_items")?;
            let rows = statement.query_map([], |row| row.get::<_, Option<String>>(0))?;
            for row in rows {
                total_cards += 1;
                let json = row?;
                let assessment = json.as_deref().and_then(|text| {
                    serde_json::from_str::<crate::market::MarketAssessment>(text).ok()
                });
                let status = assessment
                    .as_ref()
                    .map(|item| item.status.clone())
                    .unwrap_or_else(|| "missing".into());
                let entry = market_status
                    .entry(status.clone())
                    .or_insert_with(|| json!(0));
                if let Some(count) = entry.as_i64() {
                    *entry = json!(count + 1);
                }
                if status == "ok" {
                    cards_with_median += 1;
                }
                if let Some(assessment) = assessment {
                    for (reason, count) in assessment.excluded_reasons {
                        let entry = excluded_reasons.entry(reason).or_insert_with(|| json!(0));
                        if let Some(total) = entry.as_i64() {
                            *entry = json!(total + count as i64);
                        }
                    }
                }
            }
        }
        let now_text = storage::timestamp();
        let observations_fresh = storage::fresh_market_observation_count(connection, &now_text)?;
        let observations_total = storage::market_observation_count(connection)?;
        let mut observations_by_source = serde_json::Map::new();
        {
            let mut statement = connection
                .prepare("SELECT source, count(*) FROM market_observations GROUP BY source")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (source, count) = row?;
                observations_by_source.insert(source, json!(count));
            }
        }
        let cache_fresh: i64 = connection.query_row(
            "SELECT count(*) FROM market_cache WHERE expires_at>?",
            [&now_text],
            |row| row.get(0),
        )?;
        let cache_total: i64 =
            connection.query_row("SELECT count(*) FROM market_cache", [], |row| row.get(0))?;
        let refresh_used = storage::market_refreshes_last_hour(connection)?;
        let refresh_remaining = (crate::market::refresh_limit_per_hour() - refresh_used).max(0);
        let olx_errors_total: i64 = connection.query_row(
            "SELECT count(*) FROM runs WHERE collection_error IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        let olx_errors_today: i64 = connection.query_row(
            "SELECT count(*) FROM runs WHERE collection_error IS NOT NULL AND started_at>=?",
            [&today],
            |row| row.get(0),
        )?;
        let stale_cards = storage::stale_result_count(connection)?;
        let median_share = if total_cards > 0 {
            (cards_with_median as f64 / total_cards as f64 * 1000.0).round() / 10.0
        } else {
            0.0
        };
        let mut recognition_categories = serde_json::Map::new();
        let mut recognized_total = 0i64;
        let mut recognition_total = 0i64;
        {
            let mut statement = connection.prepare(
                "SELECT COALESCE(NULLIF(category, ''), 'other') AS cat,
                        count(*),
                        COALESCE(sum(CASE WHEN model_key IS NOT NULL
                            AND base_model_key IS NOT NULL THEN 1 ELSE 0 END), 0),
                        COALESCE(sum(CASE WHEN market_json IS NOT NULL
                            AND json_extract(market_json, '$.status')='ok'
                            AND (json_extract(market_json, '$.expires_at') IS NULL
                                 OR json_extract(market_json, '$.expires_at') > ?)
                            THEN 1 ELSE 0 END), 0)
                 FROM run_items GROUP BY cat ORDER BY count(*) DESC",
            )?;
            let rows = statement.query_map([&now_text], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?;
            for row in rows {
                let (category, total, recognized, with_median) = row?;
                recognition_total += total;
                recognized_total += recognized;
                let percent = |part: i64| {
                    if total > 0 {
                        (part as f64 / total as f64 * 1000.0).round() / 10.0
                    } else {
                        0.0
                    }
                };
                recognition_categories.insert(
                    category,
                    json!({
                        "total": total,
                        "recognized": recognized,
                        "recognized_share_percent": percent(recognized),
                        "with_median": with_median,
                        "median_share_percent": percent(with_median),
                    }),
                );
            }
        }
        let recognized_share = if recognition_total > 0 {
            (recognized_total as f64 / recognition_total as f64 * 1000.0).round() / 10.0
        } else {
            0.0
        };
        let mut olx_categories = serde_json::Map::new();
        {
            let mut statement = connection.prepare(
                "SELECT COALESCE(NULLIF(category_id, 0), 0),
                        COALESCE(NULLIF(product_type, ''), NULLIF(category, ''), 'other'),
                        count(*),
                        COALESCE(sum(CASE WHEN model_key IS NOT NULL AND base_model_key IS NOT NULL
                            THEN 1 ELSE 0 END), 0),
                        COALESCE(sum(CASE WHEN market_json IS NOT NULL
                            AND json_extract(market_json, '$.status')='ok'
                            AND (json_extract(market_json, '$.expires_at') IS NULL
                                 OR json_extract(market_json, '$.expires_at') > ?)
                            THEN 1 ELSE 0 END), 0),
                        COALESCE(sum(CASE WHEN market_json IS NOT NULL
                            AND json_extract(market_json, '$.status')='ok'
                            AND (json_extract(market_json, '$.expires_at') IS NULL
                                 OR json_extract(market_json, '$.expires_at') > ?)
                            THEN COALESCE(json_extract(market_json, '$.stats.count'), 0)
                            ELSE 0 END), 0),
                        avg(CASE WHEN market_json IS NOT NULL
                            AND json_extract(market_json, '$.status')='ok'
                            AND (json_extract(market_json, '$.expires_at') IS NULL
                                 OR json_extract(market_json, '$.expires_at') > ?)
                            THEN json_extract(market_json, '$.stats.count') END)
                 FROM run_items GROUP BY 1, 2 ORDER BY count(*) DESC",
            )?;
            let rows = statement.query_map([&now_text, &now_text, &now_text], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<f64>>(6)?,
                ))
            })?;
            for row in rows {
                let (
                    category_id,
                    product_type,
                    total,
                    recognized,
                    with_median,
                    exact_total,
                    avg_exact,
                ) = row?;
                let percent = |part: i64| {
                    if total > 0 {
                        (part as f64 / total as f64 * 1000.0).round() / 10.0
                    } else {
                        0.0
                    }
                };
                let (name, path) = if category_id > 0 {
                    crate::categories::by_id(category_id)
                        .map(|category| (category.name.clone(), Some(category.path.clone())))
                        .unwrap_or_else(|| (product_type.clone(), None))
                } else {
                    (product_type.clone(), None)
                };
                let key = if category_id > 0 {
                    format!("{category_id}:{product_type}")
                } else {
                    format!("uncategorized:{product_type}")
                };
                olx_categories.insert(
                    key,
                    json!({
                        "category_id": if category_id > 0 { Some(category_id) } else { None },
                        "name": name,
                        "path": path,
                        "product_type": product_type,
                        "total": total,
                        "recognized": recognized,
                        "recognized_share_percent": percent(recognized),
                        "with_median": with_median,
                        "median_share_percent": percent(with_median),
                        "exact_analogs_total": exact_total,
                        "avg_exact_analogs": avg_exact.map(|value| (value * 10.0).round() / 10.0),
                    }),
                );
            }
        }
        let persistent_worker = storage::market_job_stats(connection, &now_text)?;
        let mut market_worker = crate::market::queue_status();
        if let Some(worker) = market_worker.as_object_mut() {
            let runtime_error = worker.get("last_error").cloned().unwrap_or(Value::Null);
            let runtime_state = worker
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_string();
            if let Some(jobs) = persistent_worker.as_object() {
                for (key, value) in jobs {
                    if key == "last_error" && value.is_null() {
                        continue;
                    }
                    worker.insert(key.clone(), value.clone());
                }
            }
            if worker.get("last_error").is_none_or(Value::is_null) && !runtime_error.is_null() {
                worker.insert("last_error".into(), runtime_error);
            }
            let pending = worker.get("pending").and_then(Value::as_i64).unwrap_or(0);
            let due = worker.get("due").and_then(Value::as_i64).unwrap_or(0);
            if worker.get("running").is_none_or(Value::is_null) && runtime_state != "running" {
                let state = if pending > 0 {
                    if due > 0 { "queued" } else { "retrying" }
                } else if worker.get("last_error").is_none_or(Value::is_null) {
                    "idle"
                } else {
                    "retrying"
                };
                worker.insert("state".into(), Value::String(state.into()));
            }
        }
        let watches: Vec<Value> = storage::active_watches(connection)?
            .into_iter()
            .map(|watch| {
                json!({
                    "owner_user_id": watch.owner_user_id,
                    "run_id": watch.run_id,
                    "interval_seconds": watch.interval_seconds,
                    "use_ai": watch.use_ai,
                    "last_cycle_at": watch.last_cycle_at,
                    "last_success_at": watch.last_success_at,
                    "next_cycle_at": watch.next_cycle_at,
                    "last_status": watch.last_status,
                    "last_error": watch.last_error,
                })
            })
            .collect();
        let watch_problem = storage::watch_problem(connection)?;
        let watch_rows: Vec<Value> = storage::recent_watches(connection)?
            .into_iter()
            .map(|watch| {
                json!({
                    "owner_user_id": watch.owner_user_id,
                    "run_id": watch.run_id,
                    "interval_seconds": watch.interval_seconds,
                    "active": watch.active,
                    "use_ai": watch.use_ai,
                    "last_cycle_at": watch.last_cycle_at,
                    "last_success_at": watch.last_success_at,
                    "next_cycle_at": watch.next_cycle_at,
                    "last_status": watch.last_status,
                    "last_error": watch.last_error,
                })
            })
            .collect();
        Ok(json!({
            "outbox": outbox,
            "webhook_outbox": webhook_outbox,
            "runs": runs,
            "attempts_today": attempts_today,
            "attempts_by_outcome": attempts_by_outcome,
            "answered_models": answered_models,
            "fallback_reasons": fallback_reasons,
            "avg_model_ms": avg_model_ms,
            "pending_queue": pending_queue,
            "stale_cards": stale_cards,
            "watches_health": {
                "ok": watch_problem.is_none(),
                "active_count": watches.len(),
                "problem_run_id": watch_problem.as_ref().and_then(|row| row.run_id),
                "problem_status": watch_problem.as_ref().map(|row| row.last_status.clone()),
                "problem_error": watch_problem.as_ref().and_then(|row| row.last_error.clone()),
                "rows": watch_rows,
            },
            "delivery": {
                "worker_alive": delivery_worker_alive,
                "heartbeat_age_seconds": worker_heartbeat_age,
                "outbox": outbox,
                "webhook_outbox": webhook_outbox,
            },
            "market_worker": market_worker,
            "sqlite": sqlite_diagnostics,
            "recognition": {
                "total_cards": recognition_total,
                "recognized_cards": recognized_total,
                "recognized_share_percent": recognized_share,
                "categories": recognition_categories,
                "olx_categories": olx_categories,
            },
            "market": {
                "total_cards": total_cards,
                "with_median": cards_with_median,
                "median_share_percent": median_share,
                "statuses": market_status,
                "excluded_reasons": excluded_reasons,
                "observations_fresh": observations_fresh,
                "observations_total": observations_total,
                "observations_by_source": observations_by_source,
                "cache_fresh": cache_fresh,
                "cache_total": cache_total,
                "refresh_used_hour": refresh_used,
                "refresh_remaining_hour": refresh_remaining,
                "refresh_limit_hour": crate::market::refresh_limit_per_hour(),
                "refresh_pages_limit": crate::market::refresh_pages_limit(),
                "max_job_attempts": crate::market::max_job_attempts(),
                "olx_errors_total": olx_errors_total,
                "olx_errors_today": olx_errors_today,
            },
            "active_watches": watches,
        }))
    })
    .await?;
    Ok(Json(stats))
}

async fn access_users(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Query(query): Query<AccessQuery>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &context)?;
    let users = service::db_call(&state.db_path, move |connection| {
        Ok(storage::list_telegram_users(connection, query.pending)?)
    })
    .await
    .map_err(ApiError::from)?;
    Ok(Json(json!({
        "users": users.iter().map(|user| {
            let effective_admin = state
                .telegram
                .as_ref()
                .map(|settings| settings.is_admin(user.user_id))
                .unwrap_or(user.is_admin);
            json!({
            "user_id": user.user_id,
            "chat_id": user.chat_id,
            "username": user.username,
            "first_name": user.first_name,
            "access": user.access || effective_admin,
            "is_admin": effective_admin,
            })
        }).collect::<Vec<_>>()
    })))
}

async fn access_grant(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Json(update): Json<AccessUpdate>,
) -> Result<Json<Value>, ApiError> {
    set_access(&state, &context, update.user_id, true).await
}

async fn access_revoke(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Json(update): Json<AccessUpdate>,
) -> Result<Json<Value>, ApiError> {
    set_access(&state, &context, update.user_id, false).await
}

async fn set_access(
    state: &AppState,
    context: &Option<axum::Extension<TelegramContext>>,
    user_id: i64,
    access: bool,
) -> Result<Json<Value>, ApiError> {
    require_admin(state, context)?;
    let changed = service::db_call(&state.db_path, move |connection| {
        Ok(storage::set_telegram_access(connection, user_id, access)?)
    })
    .await
    .map_err(ApiError::from)?;
    if !changed {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Пользователь не найден",
        ));
    }
    if !access && let Some(stop) = current_watch(state, Some(user_id)) {
        stop.cancel();
    }
    Ok(Json(json!({"user_id": user_id, "access": access})))
}

async fn bootstrap(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Json<Value> {
    let owner = request_owner(&state, &context);
    let (config, setup_completed) = match owner {
        Some(user_id) => {
            let stored = service::db_call(&state.db_path, move |connection| {
                Ok(storage::user_config(connection, user_id)?)
            })
            .await
            .unwrap_or(None);
            match stored {
                Some((profile, done)) => {
                    let parsed = serde_json::from_str::<Value>(&profile)
                        .ok()
                        .and_then(|value| serde_json::from_value::<Config>(value).ok());
                    let has_config = parsed.is_some();
                    let value = parsed.and_then(|mut config| {
                        crate::telegram::apply_server_model_limits(Some(user_id), &mut config);
                        serde_json::to_value(config).ok()
                    });
                    (value, done && has_config)
                }
                None => (None, false),
            }
        }
        None => {
            let done = service::db_call(&state.db_path, |connection| {
                Ok(storage::setup_completed(connection)?)
            })
            .await
            .unwrap_or(false);
            let config = Config::load(&state.config_path)
                .ok()
                .and_then(|config| serde_json::to_value(config).ok());
            (config, done)
        }
    };
    let setup_completed = setup_completed && config.is_some();
    Json(json!({
        "token": state.token.as_str(),
        "mode": state.mode.as_str(),
        "setup_completed": setup_completed,
        "has_key": key_present(&state.env_path),
        "config": config,
    }))
}

async fn update_settings(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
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
    if state.mode == RuntimeMode::Telegram {
        // The model key stays server-managed; only the profile is per-user.
        let Some(user_id) = request_owner(&state, &context) else {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "Требуется авторизация Telegram",
            ));
        };
        crate::telegram::apply_server_model_limits(Some(user_id), &mut config);
        let profile = config.to_profile_json();
        service::prepare_database(state.db_path.clone(), false)
            .await
            .map_err(ApiError::from)?;
        service::db_call(&state.db_path, move |connection| {
            storage::save_user_config(connection, user_id, &profile, true)?;
            Ok(())
        })
        .await
        .map_err(ApiError::from)?;
        return Ok(Json(
            json!({"ok": true, "has_key": key_present(&state.env_path)}),
        ));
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

fn progress_updater(job: JobHandle) -> ProgressFn {
    Arc::new(move |progress: Progress| {
        let mut job = job.lock().expect("job mutex is not poisoned");
        if let Some(phase) = progress.phase {
            if ACTIVE_PHASES.contains(&phase.as_str()) {
                job.phase = phase;
            }
            if job.phase == "searching" {
                job.error = None;
            }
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

fn begin_job(
    state: &AppState,
    run_id: Option<i64>,
    stop: Option<CancellationToken>,
    owner: Option<i64>,
) -> Result<JobHandle, ApiError> {
    let mut jobs = state.jobs.lock().expect("jobs mutex is not poisoned");
    if jobs
        .get(&owner)
        .is_some_and(|job| job.lock().expect("job mutex is not poisoned").active())
    {
        return Err(ApiError::conflict("Поиск уже выполняется"));
    }
    let job = Arc::new(Mutex::new(Job {
        phase: "queued".into(),
        run_id,
        watch: stop.is_some(),
        stop,
        ..Default::default()
    }));
    jobs.insert(owner, job.clone());
    Ok(job)
}

fn owner_job(state: &AppState, owner: Option<i64>) -> Option<JobHandle> {
    state
        .jobs
        .lock()
        .expect("jobs mutex is not poisoned")
        .get(&owner)
        .cloned()
}

fn current_watch(state: &AppState, owner: Option<i64>) -> Option<CancellationToken> {
    owner_job(state, owner)?
        .lock()
        .expect("job mutex is not poisoned")
        .stop
        .clone()
}

fn fail_job(job: &JobHandle, message: &str) {
    let mut job = job.lock().expect("job mutex is not poisoned");
    job.phase = "failed".into();
    job.error = Some(message.to_string());
    job.watch = false;
    job.stop = None;
}

async fn start_scan(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Json(options): Json<ScanRequestOptions>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if options.limit == Some(0) {
        return Err(ApiError::invalid("limit должен быть положительным"));
    }
    let owner = request_owner(&state, &context);
    if !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала завершите настройку"));
    }
    let config = load_request_config(&state, owner).await?;
    let job = begin_job(&state, None, None, owner)?;
    let mut request = ScanRequest::new(config, state.db_path.clone());
    request.owner_user_id = owner;
    request.use_ai = true;
    request.auto_market_refresh = true;
    request.limit = options.limit;
    request.retry_failed = options.retry_failed;
    let scan_slot = state.scan_slot.clone();
    let progress = progress_updater(job.clone());
    let collector = state.collector.clone();
    let analyser = state.analyser.clone();
    tokio::spawn(async move {
        let Ok(_permit) = scan_slot.acquire().await else {
            fail_job(&job, "Очередь поиска закрыта");
            return;
        };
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
    context: Option<axum::Extension<TelegramContext>>,
    Json(options): Json<WatchRequestOptions>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if let Some(interval) = options.interval_seconds
        && !(15..=3600).contains(&interval)
    {
        return Err(ApiError::invalid(
            "interval_seconds должен быть от 15 до 3600",
        ));
    }
    let owner = request_owner(&state, &context);
    if !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала завершите настройку"));
    }
    let config = load_request_config(&state, owner).await?;
    let admin = context.as_ref().is_some_and(|ctx| ctx.is_admin);
    spawn_watch_job(
        &state,
        owner,
        config,
        options.interval_seconds,
        admin,
        None,
        true,
        None,
    )?;
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

#[allow(clippy::too_many_arguments)]
fn spawn_watch_job(
    state: &AppState,
    owner: Option<i64>,
    config: Config,
    interval_seconds: Option<u64>,
    admin: bool,
    initial_run_id: Option<i64>,
    use_ai: bool,
    resume_next_cycle_at: Option<String>,
) -> Result<(), ApiError> {
    let stop = CancellationToken::new();
    let job = begin_job(state, initial_run_id, Some(stop.clone()), owner)?;
    let progress = progress_updater(job.clone());
    let collector = state.collector.clone();
    let analyser = state.analyser.clone();
    let db_path = state.db_path.clone();
    let watch_options = service::WatchOptions {
        interval_seconds,
        scan_slot: Some(state.scan_slot.clone()),
        admin,
        use_ai,
        initial_run_id,
        resume_next_cycle_at,
        auto_market_refresh: true,
    };
    tokio::spawn(async move {
        let result = service::run_watch(
            config,
            db_path,
            collector,
            analyser,
            Some(progress),
            stop,
            watch_options,
            owner,
        )
        .await;
        match result {
            Ok(()) => {
                let mut job = job.lock().expect("job mutex is not poisoned");
                job.phase = "completed".into();
                job.watch = false;
                job.stop = None;
                job.error = None;
            }
            Err(error) => fail_job(&job, &error.to_string()),
        }
    });
    Ok(())
}

/// Restores saved active watches after a server restart. Telegram owners
/// are re-checked for access; broken profiles or revoked users are
/// deactivated instead of being resurrected.
async fn restore_watches(state: &AppState) {
    let rows = match service::db_call(&state.db_path, |connection| {
        Ok(storage::watches_to_restore(connection)?)
    })
    .await
    {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("Не удалось прочитать сохранённые наблюдения: {error}");
            return;
        }
    };
    for row in rows {
        let owner = (row.owner_user_id != 0).then_some(row.owner_user_id);
        if let Some(user_id) = owner {
            let allowed = service::db_call(&state.db_path, move |connection| {
                Ok(storage::telegram_user(connection, user_id)?
                    .is_some_and(|user| user.access || crate::telegram::is_env_admin(user.user_id)))
            })
            .await
            .unwrap_or(false);
            if !allowed {
                let db = state.db_path.clone();
                let owner_key = row.owner_user_id;
                let _ = service::db_call(&db, move |connection| {
                    storage::set_watch_inactive(
                        connection,
                        owner_key,
                        "access_revoked",
                        Some("Доступ отозван"),
                    )?;
                    Ok(())
                })
                .await;
                continue;
            }
        }
        let Ok(mut config) = Config::from_profile_json(&row.profile) else {
            let db = state.db_path.clone();
            let owner_key = row.owner_user_id;
            let _ = service::db_call(&db, move |connection| {
                storage::set_watch_inactive(
                    connection,
                    owner_key,
                    "error",
                    Some("Профиль наблюдения повреждён"),
                )?;
                Ok(())
            })
            .await;
            continue;
        };
        crate::telegram::apply_server_model_limits(owner, &mut config);
        let admin = owner.is_none_or(|user_id| {
            state
                .telegram
                .as_ref()
                .is_some_and(|settings| settings.is_admin(user_id))
                || crate::telegram::is_env_admin(user_id)
        });
        let interval = Some(row.interval_seconds.clamp(15, 3600) as u64);
        if let Err(error) = spawn_watch_job(
            state,
            owner,
            config,
            interval,
            admin,
            row.run_id,
            row.use_ai,
            row.next_cycle_at.clone(),
        ) {
            let db = state.db_path.clone();
            let owner_key = row.owner_user_id;
            let _ = service::db_call(&db, move |connection| {
                storage::set_watch_inactive(
                    connection,
                    owner_key,
                    "error",
                    Some("Наблюдение не запущено"),
                )?;
                Ok(())
            })
            .await;
            eprintln!("Наблюдение не восстановлено: {error:?}");
        }
    }
}

async fn watch_state(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let owner_key = owner.unwrap_or(0);
    let row = service::db_call(&state.db_path, move |connection| {
        Ok(storage::watch_for(connection, owner_key)?)
    })
    .await?;
    let job =
        owner_job(&state, owner).map(|job| job.lock().expect("job mutex is not poisoned").clone());
    let running = job.as_ref().is_some_and(|job| job.active() && job.watch);
    let active = row.as_ref().is_some_and(|row| row.active);
    Ok(Json(match row {
        Some(row) => json!({
            "active": active,
            "running": running,
            "run_id": row.run_id.or(job.as_ref().and_then(|job| job.run_id)),
            "interval_seconds": row.interval_seconds,
            "use_ai": row.use_ai,
            "last_cycle_at": row.last_cycle_at,
            "last_success_at": row.last_success_at,
            "next_cycle_at": row.next_cycle_at,
            "last_status": row.last_status,
            "last_error": row.last_error.or(job.and_then(|job| job.error)),
            "profile": serde_json::from_str::<Value>(&row.profile).unwrap_or(Value::Null),
            "market_worker": crate::market::queue_status(),
        }),
        None => json!({
            "active": false,
            "running": running,
            "run_id": job.as_ref().and_then(|job| job.run_id),
            "interval_seconds": null,
            "use_ai": null,
            "last_cycle_at": null,
            "last_success_at": null,
            "next_cycle_at": null,
            "last_status": null,
            "last_error": job.and_then(|job| job.error),
            "profile": null,
            "market_worker": crate::market::queue_status(),
        }),
    }))
}

async fn stop_watch(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let token = current_watch(&state, owner);
    let Some(token) = token else {
        return Err(ApiError::conflict("Фоновый поиск не запущен"));
    };
    token.cancel();
    Ok(Json(json!({"stopping": true})))
}

async fn scan_status(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Json<Value> {
    let owner = request_owner(&state, &context);
    let mut job = owner_job(&state, owner)
        .map(|job| job.lock().expect("job mutex is not poisoned").clone())
        .unwrap_or_else(Job::idle);
    if job.phase.is_empty() {
        job.phase = "idle".into();
    }
    if (job.run_id.is_some() || job.phase == "idle")
        && let Ok(rows) = service::summaries(&state.db_path, job.run_id, 1, owner).await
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

async fn runs(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<Vec<RunSummary>>, ApiError> {
    let owner = request_owner(&state, &context);
    Ok(Json(
        service::summaries(&state.db_path, None, 100, owner).await?,
    ))
}

async fn listings(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Query(query): Query<ListingsQuery>,
) -> Result<Json<Vec<storage::ListingRow>>, ApiError> {
    let owner = request_owner(&state, &context);
    let title = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty());
    if title.is_some_and(|title| title.chars().count() > 200) {
        return Err(ApiError::bad_request(
            "Поиск по названию ограничен 200 символами",
        ));
    }
    if query.min_price_kzt.is_some_and(|value| value < 0)
        || query.max_price_kzt.is_some_and(|value| value < 0)
        || query
            .min_price_kzt
            .zip(query.max_price_kzt)
            .is_some_and(|(min, max)| min > max)
    {
        return Err(ApiError::bad_request("Проверьте диапазон цен"));
    }
    if query
        .verdict
        .as_deref()
        .is_some_and(|verdict| verdict != "clarify")
    {
        return Err(ApiError::bad_request("Неизвестный фильтр оценки"));
    }
    if query
        .condition
        .as_deref()
        .is_some_and(|condition| !matches!(condition, "new" | "used"))
    {
        return Err(ApiError::bad_request("Неизвестное состояние товара"));
    }
    if query
        .min_score
        .is_some_and(|score| !(1..=10).contains(&score))
    {
        return Err(ApiError::bad_request("Порог оценки должен быть от 1 до 10"));
    }
    if query
        .discount_min
        .is_some_and(|value| !value.is_finite() || !(0.0..=100.0).contains(&value))
    {
        return Err(ApiError::bad_request(
            "Скидка к рынку должна быть от 0 до 100 процентов",
        ));
    }
    let requested_limit = query.limit.unwrap_or(200).clamp(1, 500);
    let requested_offset = query.offset.unwrap_or(0).max(0);
    let request = storage::ListingQuery {
        run_id: query.run_id,
        favorites: query.favorites,
        included_only: query.included,
        limit: requested_limit,
        offset: requested_offset,
        only_new: query.new,
        price_drop: query.price_drop,
        sort: query
            .sort
            .as_deref()
            .and_then(storage::ListingSort::parse)
            .unwrap_or_default(),
        owner_user_id: owner,
        title: title.map(str::to_owned),
        min_price_kzt: query.min_price_kzt,
        max_price_kzt: query.max_price_kzt,
        clarify_only: query.verdict.is_some(),
        condition: query.condition.clone(),
        min_score: query.min_score,
        has_median: query.has_median,
        min_discount_percent: query.discount_min,
    };
    let rows = service::db_call(&state.db_path, move |connection| {
        Ok(storage::listing_feed(connection, &request)?)
    })
    .await?;
    Ok(Json(rows))
}

async fn list_profiles(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let profiles = service::db_call(&state.db_path, move |connection| {
        Ok(storage::list_saved_profiles(connection, owner)?)
    })
    .await?;
    Ok(Json(json!({ "profiles": profiles })))
}

async fn save_profile(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    Json(update): Json<SavedProfileUpdate>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let name = update.name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.contains(['\r', '\n', '\0']) {
        return Err(ApiError::invalid(
            "Название профиля должно быть от 1 до 80 символов",
        ));
    }
    let mut config: Config = serde_json::from_value(update.config)
        .map_err(|error| ApiError::invalid(error.to_string()))?;
    config.validate().map_err(ApiError::invalid)?;
    if state.mode == RuntimeMode::Telegram {
        let Some(user_id) = owner else {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "Требуется авторизация Telegram",
            ));
        };
        crate::telegram::apply_server_model_limits(Some(user_id), &mut config);
    }
    let name = name.to_string();
    let profile = config.to_profile_json();
    let saved = service::db_call(&state.db_path, move |connection| {
        let id = storage::save_saved_profile(connection, owner, &name, &profile)?;
        Ok(json!({ "id": id, "name": name, "profile": serde_json::from_str::<Value>(&profile).unwrap_or(Value::Null) }))
    })
    .await?;
    Ok(Json(saved))
}

async fn delete_profile(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(profile_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let removed = service::db_call(&state.db_path, move |connection| {
        Ok(storage::delete_saved_profile(
            connection, owner, profile_id,
        )?)
    })
    .await?;
    if !removed {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Профиль не найден"));
    }
    Ok(Json(json!({ "deleted": true })))
}

async fn owner_stats(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let today = chrono::Utc::now().date_naive().to_string();
    let stats = service::db_call(&state.db_path, move |connection| {
        let (runs, saved, included): (i64, i64, i64) = connection.query_row(
            "SELECT count(*), COALESCE(sum(saved),0), COALESCE(sum(included),0)
             FROM (
                 SELECT r.id,
                        (SELECT count(*) FROM run_items i WHERE i.run_id=r.id) AS saved,
                        (SELECT count(*) FROM run_items i WHERE i.run_id=r.id AND i.included=1 AND i.result_stale=0) AS included
                 FROM runs r WHERE (?1 IS NULL OR r.owner_user_id=?1)
             )",
            [owner],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let attempts_today: i64 = connection.query_row(
            "SELECT count(*) FROM attempts a JOIN runs r ON r.id=a.run_id
             WHERE a.started_at>=?2 AND (?1 IS NULL OR r.owner_user_id=?1)",
            rusqlite::params![owner, today],
            |row| row.get(0),
        )?;
        let mut outbox = serde_json::Map::new();
        {
            let mut statement = connection.prepare(
                "SELECT status, count(*) FROM telegram_outbox
                 WHERE (?1 IS NULL OR recipient_user_id=?1) GROUP BY status",
            )?;
            let rows = statement.query_map([owner], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            for row in rows {
                let (status, count) = row?;
                outbox.insert(status, json!(count));
            }
        }
        let saved_profiles: i64 = connection.query_row(
            "SELECT count(*) FROM saved_profiles WHERE owner_user_id=?",
            [owner.unwrap_or(0)],
            |row| row.get(0),
        )?;
        let watch = if let Some(user_id) = owner {
            storage::watch_for(connection, user_id)?.map(|watch| {
                json!({
                    "active": watch.active,
                    "run_id": watch.run_id,
                    "interval_seconds": watch.interval_seconds,
                    "last_cycle_at": watch.last_cycle_at,
                    "last_success_at": watch.last_success_at,
                    "next_cycle_at": watch.next_cycle_at,
                    "last_status": watch.last_status,
                    "last_error": watch.last_error,
                })
            })
        } else {
            None
        };
        Ok(json!({
            "runs": runs,
            "saved": saved,
            "included": included,
            "attempts_today": attempts_today,
            "outbox": outbox,
            "saved_profiles": saved_profiles,
            "watch": watch,
        }))
    })
    .await?;
    Ok(Json(stats))
}

async fn listing_prices(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(listing_id): AxumPath<i64>,
) -> Result<Json<Vec<storage::PricePoint>>, ApiError> {
    let owner = request_owner(&state, &context);
    let history = service::db_call(&state.db_path, move |connection| {
        if !storage::listing_visible_to(connection, listing_id, owner)? {
            return Ok(None);
        }
        Ok(Some(storage::listing_price_history(
            connection, listing_id, owner,
        )?))
    })
    .await?
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Объявление не найдено"))?;
    Ok(Json(history))
}

#[derive(Debug, Default, Deserialize)]
struct MarketRefreshQuery {
    run_id: Option<i64>,
}

async fn refresh_listing_market(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(listing_id): AxumPath<i64>,
    Query(query): Query<MarketRefreshQuery>,
) -> Result<Json<storage::ListingRow>, ApiError> {
    let owner = request_owner(&state, &context);
    let run_id = query.run_id;
    let target = service::db_call(&state.db_path, move |connection| {
        Ok(storage::listing_market_target(
            connection, listing_id, run_id, owner,
        )?)
    })
    .await?
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Объявление не найдено"))?;
    let listing: crate::listing::Listing =
        serde_json::from_str(&target.snapshot).map_err(|_| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Снимок объявления повреждён",
            )
        })?;
    let config = Config::from_profile_json(&target.profile).map_err(ApiError::invalid)?;
    let _assessment = crate::market::refresh_market_for_listing(
        state.db_path.clone(),
        state.collector.clone(),
        listing,
        config.city,
        true,
    )
    .await
    .map_err(|error| match error {
        crate::market::MarketRefreshError::RateLimited => {
            ApiError::new(StatusCode::TOO_MANY_REQUESTS, error.to_string())
        }
        crate::market::MarketRefreshError::Collector(_)
        | crate::market::MarketRefreshError::Partial(_) => {
            ApiError::new(StatusCode::BAD_GATEWAY, error.to_string())
        }
        crate::market::MarketRefreshError::Storage(_) => {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
        }
    })?;
    let row = service::db_call(&state.db_path, move |connection| {
        Ok(storage::listing_row_for(
            connection,
            target.run_id,
            listing_id,
        )?)
    })
    .await?
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Объявление не найдено"))?;
    Ok(Json(row))
}

async fn reanalyze_listing(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(listing_id): AxumPath<i64>,
    Query(query): Query<MarketRefreshQuery>,
) -> Result<Json<storage::ListingRow>, ApiError> {
    if !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала укажите ключ модели"));
    }
    let owner = request_owner(&state, &context);
    let run_id = query.run_id;
    let target = service::db_call(&state.db_path, move |connection| {
        Ok(storage::listing_market_target(
            connection, listing_id, run_id, owner,
        )?)
    })
    .await?
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Объявление не найдено"))?;
    service::reanalyze_listing(
        state.db_path.clone(),
        target.run_id,
        listing_id,
        state.analyser.clone(),
    )
    .await?;
    let row = service::db_call(&state.db_path, move |connection| {
        Ok(storage::listing_row_for(
            connection,
            target.run_id,
            listing_id,
        )?)
    })
    .await?
    .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Объявление не найдено"))?;
    Ok(Json(row))
}

async fn favorite(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(listing_id): AxumPath<i64>,
    Json(update): Json<FavoriteUpdate>,
) -> Result<Json<Value>, ApiError> {
    let owner = request_owner(&state, &context);
    let ids = service::db_call(&state.db_path, move |connection| {
        Ok(storage::set_favorite(
            connection,
            listing_id,
            update.favorite,
            owner,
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
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(run_id): AxumPath<i64>,
    Json(options): Json<AnalysisRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    if !key_present(&state.env_path) {
        return Err(ApiError::bad_request("Сначала укажите ключ модели"));
    }
    let owner = request_owner(&state, &context);
    let rows = service::summaries(&state.db_path, Some(run_id), 1, owner).await?;
    let Some(run) = rows.into_iter().next() else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Запуск не найден"));
    };
    if run.pending == 0 && run.stale == 0 {
        return Err(ApiError::conflict("В очереди этого запуска нет объявлений"));
    }
    if run.pending > 0 && run.pending == run.needs_retry && !options.retry_failed && run.stale == 0
    {
        return Err(ApiError::conflict(
            "Оставшиеся карточки требуют явного повтора",
        ));
    }
    // Provider cooldown applies to everyone, including unlimited users.
    if let Some(retry_at) = &run.analysis_retry_at
        && let Ok(until) = chrono::DateTime::parse_from_rfc3339(retry_at)
        && until > chrono::Utc::now()
    {
        return Err(ApiError::conflict("Сервис модели ещё ограничивает запросы"));
    }
    let job = begin_job(&state, Some(run_id), None, owner)?;
    let progress = progress_updater(job.clone());
    let analyser = state.analyser.clone();
    let db_path = state.db_path.clone();
    let scan_slot = state.scan_slot.clone();
    tokio::spawn(async move {
        let Ok(_permit) = scan_slot.acquire().await else {
            fail_job(&job, "Очередь поиска закрыта");
            return;
        };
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
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(run_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let owner = request_owner(&state, &context);
    let csv = run_csv(&state, run_id, owner).await?;
    let mut response = Response::new(Body::from(csv));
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

async fn export_to_telegram(
    State(state): State<AppState>,
    context: Option<axum::Extension<TelegramContext>>,
    AxumPath(run_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let (Some(owner), Some(settings)) = (request_owner(&state, &context), &state.telegram) else {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Откройте приложение в Telegram",
        ));
    };
    let csv = run_csv(&state, run_id, Some(owner)).await?;
    let bot = telegram::BotClient::new(&settings.bot_token).map_err(internal)?;
    bot.send_document(owner, format!("olx-run-{run_id}.csv"), csv)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "Не удалось отправить файл. Откройте чат с ботом, нажмите /start и повторите.",
            )
        })?;
    Ok(Json(json!({"ok": true})))
}

async fn run_csv(state: &AppState, run_id: i64, owner: Option<i64>) -> Result<String, ApiError> {
    if service::summaries(&state.db_path, Some(run_id), 1, owner)
        .await?
        .is_empty()
    {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "Запуск не найден"));
    }
    let rows = service::db_call(&state.db_path, move |connection| {
        Ok(storage::export_rows(connection, run_id)?)
    })
    .await
    .map_err(|error| match error {
        ServiceError::Message(message) => ApiError::new(StatusCode::NOT_FOUND, message),
        other => other.into(),
    })?;
    export_csv(&rows).map_err(internal)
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
    service::prepare_database(db_path.clone(), true).await?;
    let mode = match std::env::var("OLX_HUNTER_MODE")
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .as_str()
    {
        "telegram" => RuntimeMode::Telegram,
        _ => RuntimeMode::Local,
    };
    let telegram = match mode {
        RuntimeMode::Telegram => Some(
            TelegramSettings::from_env()
                .map_err(|error| anyhow::anyhow!(error))?
                .ok_or_else(|| anyhow::anyhow!("Для режима Telegram задайте TELEGRAM_BOT_TOKEN"))?,
        ),
        RuntimeMode::Local => None,
    };
    if mode == RuntimeMode::Telegram {
        let settings = telegram.as_ref().expect("telegram settings checked above");
        if settings.public_base_url.is_none() {
            return Err(anyhow::anyhow!(
                "Для режима Telegram задайте PUBLIC_BASE_URL (HTTPS)"
            ));
        }
    }
    let (app, state) = create_app_with_state(AppOptions {
        root,
        host: bind.to_string(),
        collector: Arc::new(OlxCollector::new()),
        analyser: Arc::new(HttpAnalyser::new()),
        mode,
        telegram,
    });
    crate::market::start_market_worker(db_path.clone(), state.collector.clone()).await;
    restore_watches(&state).await;
    // Daily SQLite backups with a 7-day retention window.
    let backup_db = db_path.clone();
    let backup_dir = backup_db
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("backups");
    tokio::spawn(async move {
        loop {
            let db = backup_db.clone();
            let dir = backup_dir.clone();
            let result = service::db_call(&db, move |connection| {
                Ok(storage::daily_backup(connection, &dir, 7)?)
            })
            .await;
            if let Err(error) = result {
                eprintln!("Резервная копия не создана: {error}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(24 * 60 * 60)).await;
        }
    });
    // Single durable outbox worker: atomically claims due Telegram
    // deliveries, retries with backoff and rechecks access/version.
    let delivery_db = db_path;
    let worker_id = format!("telegram-worker-{}", uuid::Uuid::new_v4().simple());
    let heartbeat = state.worker_heartbeat.clone();
    *heartbeat.lock().expect("heartbeat mutex") = Some(Instant::now());
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            *heartbeat.lock().expect("heartbeat mutex") = Some(Instant::now());
            match crate::notify::deliver_outbox(&delivery_db, None, &worker_id).await {
                Ok(0) => {}
                Ok(_) => {}
                Err(error) => eprintln!("Ошибка доставки уведомлений: {error}"),
            }
            if let Err(error) =
                crate::notify::deliver_webhook_outbox(&delivery_db, &worker_id).await
            {
                eprintln!("Ошибка доставки webhook: {error}");
            }
        }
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
            mode: RuntimeMode::Local,
            telegram: None,
        })
    }

    async fn body_json(response: Response) -> Value {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    }

    #[tokio::test]
    async fn healthz_reports_stopped_watch_as_unhealthy() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        let db_path = dir.path().join("data").join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let (app, state) = create_app_with_state(AppOptions {
            root: dir.path().to_path_buf(),
            host: "127.0.0.1:8765".into(),
            collector: Arc::new(crate::olx::OlxCollector::new()),
            analyser: Arc::new(HttpAnalyser::new()),
            mode: RuntimeMode::Local,
            telegram: None,
        });
        *state.worker_heartbeat.lock().unwrap() = Some(std::time::Instant::now());
        let request = || {
            Request::builder()
                .uri("/healthz")
                .header("Host", "127.0.0.1:8765")
                .body(Body::empty())
                .unwrap()
        };
        let healthy = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(healthy.status(), StatusCode::OK);
        let body = body_json(healthy).await;
        assert_eq!(body["ok"], true);
        assert_eq!(body["watches"], "ok");

        service::db_call(&db_path, |connection| {
            storage::save_watch(connection, 7, Some(1), "{}", 120, true)?;
            storage::set_watch_inactive(connection, 7, "error", Some("database is locked"))?;
            Ok(())
        })
        .await
        .unwrap();
        let unhealthy = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(unhealthy.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = body_json(unhealthy).await;
        assert_eq!(body["ok"], false);
        assert_eq!(body["watches"], "error");
        assert_eq!(body["watch_error"], "database is locked");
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
        let loopback_other_port = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/bootstrap")
                    .header("Host", "127.0.0.1:9999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(loopback_other_port.status(), StatusCode::OK);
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

    fn signed_init_data(bot_token: &str, user_id: i64, auth_date: i64) -> String {
        let user = json!({"id": user_id, "first_name": "Admin"});
        let mut pairs = [
            ("auth_date".to_string(), auth_date.to_string()),
            ("query_id".to_string(), "query-42".to_string()),
            ("user".to_string(), user.to_string()),
        ];
        pairs.sort();
        let data_check = pairs
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join("\n");
        let secret = telegram::hmac_sha256(b"WebAppData", bot_token.as_bytes());
        let mac = telegram::hmac_sha256(&secret, data_check.as_bytes());
        let hash: String = mac.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut encoded: Vec<String> = pairs
            .iter()
            .map(|(key, value)| {
                format!(
                    "{}={}",
                    url::form_urlencoded::byte_serialize(key.as_bytes()).collect::<String>(),
                    url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>()
                )
            })
            .collect();
        encoded.push(format!("hash={hash}"));
        encoded.join("&")
    }

    #[tokio::test]
    async fn telegram_mode_requires_valid_session_and_webhook_secret() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        let db_path = dir.path().join("data").join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let config = Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\n").unwrap();
        let (own_run, other_run) = {
            let mut connection = storage::connect(&db_path).unwrap();
            (
                storage::start_run(&mut connection, &config, Some(42)).unwrap(),
                storage::start_run(&mut connection, &config, Some(73)).unwrap(),
            )
        };
        let app = create_app(AppOptions {
            root: dir.path().to_path_buf(),
            host: "example.com".into(),
            collector: Arc::new(crate::olx::OlxCollector::new()),
            analyser: Arc::new(HttpAnalyser::new()),
            mode: RuntimeMode::Telegram,
            telegram: Some(TelegramSettings {
                bot_token: "123:test-token".into(),
                webhook_secret: Some("hook-secret".into()),
                session_secret: "session-secret".into(),
                public_base_url: Some("https://example.com".into()),
                admin_ids: vec![42],
                unlimited_ids: vec![42],
            }),
        });

        let unauthenticated = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/runs")
                    .header("Host", "example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);

        let bad_webhook = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/telegram/webhook")
                    .header("Host", "example.com")
                    .header("Content-Type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_webhook.status(), StatusCode::FORBIDDEN);

        let now = chrono::Utc::now().timestamp();
        let raw = signed_init_data("123:test-token", 42, now);
        let tampered = format!("{raw}x");
        let bad_auth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/telegram/auth")
                    .header("Host", "example.com")
                    .header("Content-Type", "application/json")
                    .body(Body::from(json!({"init_data": tampered}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_auth.status(), StatusCode::UNAUTHORIZED);

        let auth = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/telegram/auth")
                    .header("Host", "example.com")
                    .header("Content-Type", "application/json")
                    .body(Body::from(json!({"init_data": raw.clone()}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(auth.status(), StatusCode::OK);
        let body = body_json(auth).await;
        assert_eq!(body["access"], true);
        assert_eq!(body["is_admin"], true);
        let token = body["token"].as_str().unwrap().to_string();

        let replay = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/telegram/auth")
                    .header("Host", "example.com")
                    .header("Content-Type", "application/json")
                    .body(Body::from(json!({"init_data": raw.clone()}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::UNAUTHORIZED);

        let authorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/runs")
                    .header("Host", "example.com")
                    .header("Authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authorized.status(), StatusCode::OK);

        for (method, run_id, expected) in [
            ("GET", own_run, StatusCode::OK),
            ("GET", other_run, StatusCode::NOT_FOUND),
            ("POST", other_run, StatusCode::NOT_FOUND),
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(format!("/api/runs/{run_id}/export"))
                        .header("Host", "example.com")
                        .header("Authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }

    #[tokio::test]
    async fn admin_stats_reports_olx_categories_and_persistent_market_queue() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data").join("hunter.sqlite3");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        storage::initialize(&db_path).unwrap();
        service::db_call(&db_path, |connection| {
            let config =
                Config::from_toml("query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n").unwrap();
            let run_id = storage::start_run(connection, &config, None)?;
            let attributes = serde_json::json!({
                "state": "Б/у",
                "capacity": "128 Гб",
                "mobile_phone_manufacturer": "Samsung"
            });
            let listing = crate::listing::Listing {
                url: "https://www.olx.kz/d/obyavlenie/stats-ID1.html".into(),
                title: "Samsung Galaxy S24 128GB".into(),
                price_kzt: Some(150_000),
                city: Some("Алматы".into()),
                published_at: Some(chrono::Utc::now()),
                attributes: attributes
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
                category_id: Some(85),
                seller_id: Some("seller-1".into()),
                ..Default::default()
            };
            let listing_id =
                storage::save_item(connection, run_id, &listing, None, None, None, false)?.unwrap();
            let market = serde_json::json!({
                "version": crate::market::MARKET_VERSION,
                "status": "ok",
                "stats": {
                    "median": 150000, "low": 140000, "high": 160000, "count": 9,
                    "scope": "model_memory_city", "comparability": "medium"
                },
                "found": 9, "required": 8, "city": "Алматы",
                "updated_at": "2026-01-01T00:00:00Z",
                "expires_at": "2099-01-01T00:00:00Z",
                "product_type": "smartphone"
            })
            .to_string();
            connection.execute(
                "UPDATE run_items SET market_json=?, category_id=85, product_type='smartphone'
                 WHERE run_id=? AND listing_id=?",
                rusqlite::params![market, run_id, listing_id],
            )?;
            storage::enqueue_market_job(
                connection,
                storage::NewMarketJob {
                    dedupe_key: "smartphone:samsung:galaxy_s:24|алматы|85|samsung galaxy s24"
                        .into(),
                    base_model_key: "smartphone:samsung:galaxy_s:24".into(),
                    model_key: "smartphone:samsung:galaxy_s:24|storage=128".into(),
                    product_type: "smartphone".into(),
                    category_id: Some(85),
                    query: "Samsung Galaxy S24".into(),
                    city: "Алматы".into(),
                    listing_id: Some(listing_id),
                    run_id: Some(run_id),
                    owner_user_id: None,
                    priority: 50,
                    max_attempts: 6,
                    target_snapshot: serde_json::to_string(&listing).unwrap(),
                    olx_id: Some("1".into()),
                    listing_url: listing.url.clone(),
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let app = test_app(dir.path());
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/admin/stats")
                    .header("Host", "127.0.0.1:8765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await;
        let category = &body["recognition"]["olx_categories"]["85:smartphone"];
        assert_eq!(category["total"], 1);
        assert_eq!(category["with_median"], 1);
        assert_eq!(category["exact_analogs_total"], 9);
        assert_eq!(category["avg_exact_analogs"], 9.0);
        assert_eq!(body["market_worker"]["pending"], 1);
        assert_eq!(body["market_worker"]["by_status"]["pending"], 1);
        assert!(body["market"]["refresh_limit_hour"].as_i64().unwrap() >= 1);
        assert!(body["market"]["refresh_pages_limit"].as_i64().unwrap() >= 1);
    }
}
