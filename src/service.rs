//! The scan, watch and resume pipeline shared by the CLI and the web API.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::{DateTime, SecondsFormat, Utc};
use fs2::FileExt;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use tokio::sync::{Mutex as AsyncMutex, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use crate::analysis::{Analyser, Analysis, AnalysisError, cache_key, llm_api_key, payload_for};
use crate::config::Config;
use crate::listing::{Listing, filter_reason, olx_id, read_listings};
use crate::olx::{CollectOptions, Collected, Collector, SearchResult};
use crate::storage::{self, RunSummary, StorageError};
use sha2::{Digest, Sha256};

#[derive(Debug, Error)]
pub enum ServiceError {
    #[error("Уже выполняется другое сканирование")]
    Busy,
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("{0}")]
    Message(String),
}

/// Snapshot of pipeline progress, forwarded to the UI.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Progress {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch: Option<bool>,
}

pub type ProgressFn = Arc<dyn Fn(Progress) + Send + Sync>;

fn no_progress() -> ProgressFn {
    Arc::new(|_| {})
}

/// Result of one scan invocation.
#[derive(Debug, Clone, Default)]
pub struct RunOutcome {
    pub run_id: i64,
    pub partial: bool,
    pub processed: usize,
    pub errors: usize,
    pub message: Option<String>,
}

/// Cross-process lock on `data/scan.lock`.
struct ScanLock {
    file: File,
}

impl ScanLock {
    fn acquire(path: &Path) -> Result<Self, ServiceError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| ServiceError::Message(error.to_string()))?;
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|error| ServiceError::Message(error.to_string()))?;
        file.try_lock_exclusive().map_err(|_| ServiceError::Busy)?;
        Ok(Self { file })
    }
}

impl Drop for ScanLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(not(test))]
const DB_RETRY_DELAYS_MS: &[u64] = &[50, 100, 200, 400, 800, 1600];
#[cfg(test)]
const DB_RETRY_DELAYS_MS: &[u64] = &[5, 10, 20, 40, 80];

#[derive(Default)]
struct DbDiagnostics {
    errors: AtomicU64,
    retries: AtomicU64,
    max_ms: AtomicU64,
    last_error: Mutex<Option<String>>,
}

static DB_DIAGNOSTICS_BY_PATH: once_cell::sync::Lazy<Mutex<HashMap<PathBuf, Arc<DbDiagnostics>>>> =
    once_cell::sync::Lazy::new(|| Mutex::new(HashMap::new()));
static DB_QUEUES: once_cell::sync::Lazy<AsyncMutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>> =
    once_cell::sync::Lazy::new(|| AsyncMutex::new(HashMap::new()));
// Keep one SQLite connection per database path. In WAL mode opening and
// closing a connection on every call recreates and reinitializes the
// `-shm`/`-wal` sidecars, which turns idle polling into continuous disk writes.
static DB_CONNECTIONS: once_cell::sync::Lazy<AsyncMutex<HashMap<PathBuf, Arc<Mutex<Connection>>>>> =
    once_cell::sync::Lazy::new(|| AsyncMutex::new(HashMap::new()));

fn diagnostics_for(path: &Path) -> Arc<DbDiagnostics> {
    let mut map = DB_DIAGNOSTICS_BY_PATH.lock().expect("db diagnostics mutex");
    map.entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(DbDiagnostics::default()))
        .clone()
}

async fn db_queue(path: &Path) -> Arc<AsyncMutex<()>> {
    let key = path.to_path_buf();
    let mut queues = DB_QUEUES.lock().await;
    queues
        .entry(key)
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

async fn db_connection(path: &Path) -> Result<Arc<Mutex<Connection>>, ServiceError> {
    let key = path.to_path_buf();
    let mut connections = DB_CONNECTIONS.lock().await;
    if !path.exists() {
        connections.remove(&key);
    }
    if let Some(connection) = connections.get(&key) {
        return Ok(connection.clone());
    }
    let connection = Arc::new(Mutex::new(storage::connect(&key)?));
    connections.insert(key, connection.clone());
    Ok(connection)
}

/// Drops the cached connection so schema migrations can switch journal modes.
async fn db_connection_close(path: &Path) {
    let mut connections = DB_CONNECTIONS.lock().await;
    connections.remove(path);
}

fn sqlite_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(code, _)
            if matches!(
                code.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

pub(crate) fn is_transient_db_error(error: &ServiceError) -> bool {
    match error {
        ServiceError::Sqlite(error) => sqlite_busy(error),
        ServiceError::Storage(StorageError::Sqlite(error)) => sqlite_busy(error),
        ServiceError::Message(message) => {
            let lowered = message.to_lowercase();
            lowered.contains("database is locked")
                || lowered.contains("database table is locked")
                || lowered.contains("sqlite_busy")
                || lowered.contains("sqlite_locked")
        }
        _ => false,
    }
}

fn record_db_error(diagnostics: &DbDiagnostics, error: &ServiceError) {
    diagnostics.errors.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut last) = diagnostics.last_error.lock() {
        *last = Some(error.to_string());
    }
}

fn record_db_duration(diagnostics: &DbDiagnostics, ms: u64) {
    let mut current = diagnostics.max_ms.load(Ordering::Relaxed);
    while ms > current {
        match diagnostics.max_ms.compare_exchange_weak(
            current,
            ms,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(value) => current = value,
        }
    }
}

/// Snapshot of SQLite contention diagnostics for one database path.
pub fn db_diagnostics_for(path: &Path) -> Value {
    json_diagnostics(&diagnostics_for(path))
}

/// Snapshot of SQLite contention diagnostics for the admin panel and tests.
pub fn db_diagnostics() -> Value {
    let map = DB_DIAGNOSTICS_BY_PATH.lock().expect("db diagnostics mutex");
    let mut errors = 0u64;
    let mut retries = 0u64;
    let mut max_ms = 0u64;
    let mut last_error = None;
    for diagnostics in map.values() {
        errors += diagnostics.errors.load(Ordering::SeqCst);
        retries += diagnostics.retries.load(Ordering::SeqCst);
        max_ms = max_ms.max(diagnostics.max_ms.load(Ordering::Relaxed));
        if let Ok(value) = diagnostics.last_error.lock()
            && value.is_some()
        {
            last_error = value.clone();
        }
    }
    serde_json::json!({
        "errors": errors,
        "retries": retries,
        "max_ms": max_ms,
        "last_error": last_error,
    })
}

fn json_diagnostics(diagnostics: &DbDiagnostics) -> serde_json::Value {
    let last_error = diagnostics
        .last_error
        .lock()
        .ok()
        .and_then(|value| value.clone());
    serde_json::json!({
        "errors": diagnostics.errors.load(Ordering::SeqCst),
        "retries": diagnostics.retries.load(Ordering::SeqCst),
        "max_ms": diagnostics.max_ms.load(Ordering::Relaxed),
        "last_error": last_error,
    })
}

/// Runs a short blocking database section on the blocking pool.
///
/// All application operations for one database path are serialized through a
/// shared queue, and transient SQLITE_BUSY/SQLITE_LOCKED failures are retried
/// with bounded exponential backoff. This makes concurrent scans, market
/// refreshes, outbox workers and HTTP reads unable to starve each other.
pub async fn db_call<T, F>(path: &Path, work: F) -> Result<T, ServiceError>
where
    T: Send + 'static,
    F: FnMut(&mut Connection) -> Result<T, ServiceError> + Send + 'static,
{
    let path = path.to_path_buf();
    let diagnostics = diagnostics_for(&path);
    let queue = db_queue(&path).await;
    let _guard = queue.lock().await;
    let connection = db_connection(&path).await?;
    tokio::task::spawn_blocking(move || {
        let mut work = work;
        let mut retry_index = 0usize;
        loop {
            let started = Instant::now();
            let outcome: Result<T, ServiceError> = {
                let mut connection = connection
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                work(&mut connection)
            };
            record_db_duration(&diagnostics, started.elapsed().as_millis() as u64);
            match outcome {
                Ok(value) => return Ok(value),
                Err(error) => {
                    if is_transient_db_error(&error) {
                        record_db_error(&diagnostics, &error);
                        if let Some(delay) = DB_RETRY_DELAYS_MS.get(retry_index) {
                            retry_index += 1;
                            diagnostics.retries.fetch_add(1, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(*delay));
                            continue;
                        }
                    } else if matches!(
                        error,
                        ServiceError::Sqlite(_) | ServiceError::Storage(StorageError::Sqlite(_))
                    ) {
                        record_db_error(&diagnostics, &error);
                    }
                    return Err(error);
                }
            }
        }
    })
    .await
    .map_err(|error| ServiceError::Message(format!("фоновая задача упала: {error}")))?
}

/// Initializes the database and optionally recovers interrupted runs.
pub async fn prepare_database(path: PathBuf, recover: bool) -> Result<(), ServiceError> {
    let already_ready = if path.exists() {
        db_call(&path, |connection| {
            Ok(storage::schema_version(connection)? == storage::SCHEMA_VERSION)
        })
        .await
        .unwrap_or(false)
    } else {
        false
    };
    if already_ready && !recover {
        db_call(&path, move |connection| {
            crate::market::ensure_market_backfill(connection)?;
            Ok(())
        })
        .await?;
        return Ok(());
    }
    let lock_path = path.parent().unwrap_or(Path::new(".")).join("scan.lock");
    match ScanLock::acquire(&lock_path) {
        Ok(_lock) => {
            let init_path = path.clone();
            let queue = db_queue(&path).await;
            let guard = queue.lock().await;
            db_connection_close(&path).await;
            tokio::task::spawn_blocking(move || storage::initialize(&init_path))
                .await
                .map_err(|error| {
                    ServiceError::Message(format!("фоновая задача упала: {error}"))
                })??;
            drop(guard);
            db_call(&path, move |connection| {
                crate::market::ensure_market_backfill(connection)?;
                Ok(())
            })
            .await?;
            if recover {
                db_call(&path, |connection| {
                    storage::recover_runs(connection, None)?;
                    Ok(())
                })
                .await?;
            }
            Ok(())
        }
        Err(ServiceError::Busy) if already_ready => Ok(()),
        Err(error) => Err(error),
    }
}

/// Everything one scan needs.
#[derive(Clone)]
pub struct ScanRequest {
    pub config: Config,
    pub db_path: PathBuf,
    pub input_path: Option<PathBuf>,
    pub limit: Option<usize>,
    pub use_ai: bool,
    pub retry_failed: bool,
    pub run_id: Option<i64>,
    pub keep_open: bool,
    pub stop: CancellationToken,
    pub skip_known: bool,
    /// Allows automatic supplemental OLX searches for market data.
    pub auto_market_refresh: bool,
    /// Telegram workspace owner; `None` for local runs.
    pub owner_user_id: Option<i64>,
}

impl ScanRequest {
    /// A plain foreground scan of the configured profile.
    pub fn new(config: Config, db_path: PathBuf) -> Self {
        Self {
            config,
            db_path,
            input_path: None,
            limit: None,
            use_ai: false,
            retry_failed: false,
            run_id: None,
            keep_open: false,
            stop: CancellationToken::new(),
            skip_known: false,
            auto_market_refresh: false,
            owner_user_id: None,
        }
    }
}

/// Executes one scan: collect, persist, analyse, finalize.
pub async fn run_scan(
    request: ScanRequest,
    collector: Arc<dyn Collector>,
    analyser: Arc<dyn Analyser>,
    progress: Option<ProgressFn>,
) -> Result<RunOutcome, ServiceError> {
    let progress = progress.unwrap_or_else(no_progress);
    let ScanRequest {
        config,
        db_path,
        input_path,
        limit,
        use_ai,
        retry_failed,
        run_id,
        keep_open,
        stop,
        skip_known,
        auto_market_refresh,
        owner_user_id,
    } = request;
    // Generic queries ("телефон") automatically search the matching OLX
    // category unless the user picked one explicitly or none at all
    // matches. The effective category lands in the stored run profile,
    // so resumed runs and analysis criteria stay consistent.
    let mut config = config;
    if config.category_id.is_none()
        && let Some(suggested) = crate::categories::suggest(&config.query)
    {
        config.category_id = Some(suggested.id);
    }
    let _lock = ScanLock::acquire(&db_path.parent().unwrap_or(Path::new(".")).join("scan.lock"))?;
    let init_path = db_path.clone();
    db_call(&db_path, move |_| {
        storage::initialize(&init_path)?;
        Ok(())
    })
    .await?;
    db_call(&db_path, move |connection| {
        crate::market::ensure_market_backfill(connection)?;
        Ok(())
    })
    .await?;

    let run_config = config.clone();
    let run_id = db_call(&db_path, move |connection| {
        storage::recover_scans(connection, run_id)?;
        match run_id {
            None => Ok(storage::start_run(connection, &run_config, owner_user_id)?),
            Some(id) => {
                if storage::find_run(connection, id)?.is_none() {
                    return Err(ServiceError::Message("Запуск не найден".into()));
                }
                storage::reset_run_for_resume(connection, id)?;
                Ok(id)
            }
        }
    })
    .await?;

    let started_at = Utc::now();
    let started = Instant::now();
    progress(Progress {
        phase: Some("searching".into()),
        run_id: Some(run_id),
        ..Default::default()
    });

    let known: HashSet<String> = if skip_known {
        db_call(&db_path, move |connection| {
            Ok(storage::known_olx_ids(connection, owner_user_id)?)
        })
        .await?
    } else {
        HashSet::new()
    };
    // Market observations are loaded lazily per exact model family through
    // indexed SQLite queries, never by reading the whole table for a card.
    let mut market_lookup = MarketLookup::default();

    // Analysis workers consume listing ids while collection keeps running.
    let (queue_tx, queue_rx) = mpsc::unbounded_channel::<i64>();
    let queue_rx = Arc::new(AsyncMutex::new(queue_rx));
    let pause = Arc::new(PauseState::default());
    let budget = Arc::new(Budget::new());
    let processed_ids = Arc::new(Mutex::new(HashSet::new()));
    let analysis_handle = if use_ai {
        Some(tokio::spawn(run_analysis_pool(
            db_path.clone(),
            run_id,
            config.clone(),
            queue_rx,
            analyser.clone(),
            retry_failed,
            stop.clone(),
            pause.clone(),
            budget.clone(),
            processed_ids.clone(),
        )))
    } else {
        None
    };
    let mut processed = 0usize;
    let mut fingerprints: HashSet<String> = HashSet::new();
    let mut metrics = serde_json::Map::new();
    let source: SearchResult = if let Some(input_path) = &input_path {
        let (listings, errors) = tokio::task::spawn_blocking({
            let input_path = input_path.clone();
            move || read_listings(&input_path)
        })
        .await
        .map_err(|error| ServiceError::Message(error.to_string()))?
        .map_err(ServiceError::Message)?;
        for listing in listings {
            if !fingerprints.insert(listing_fingerprint(&listing)) {
                continue;
            }
            if let Some(listing_id) = store_listing(
                &db_path,
                run_id,
                &config,
                &listing,
                None,
                true,
                started_at,
                use_ai,
                auto_market_refresh,
                Some(&collector),
                &mut market_lookup,
                &queue_tx,
                &mut metrics,
                &started,
            )
            .await?
            {
                let _ = listing_id;
                processed += 1;
            }
        }
        SearchResult {
            errors,
            ..Default::default()
        }
    } else {
        let (sink_tx, mut sink_rx) = mpsc::unbounded_channel::<Collected>();
        let (observation_tx, mut observation_rx) = mpsc::unbounded_channel::<Listing>();
        let observation_db = db_path.clone();
        let observation_handle = tokio::spawn(async move {
            let mut batch: Vec<Listing> = Vec::new();
            loop {
                match observation_rx.recv().await {
                    Some(listing) => {
                        batch.push(listing);
                        if batch.len() >= 20 {
                            flush_market_observations(&observation_db, &mut batch).await;
                        }
                    }
                    None => {
                        flush_market_observations(&observation_db, &mut batch).await;
                        break;
                    }
                }
            }
        });
        let options = CollectOptions {
            limit,
            known,
            check_known: skip_known,
            market_mode: false,
            observation_sink: Some(observation_tx),
            stop: stop.clone(),
        };
        let collect_future = collector.collect(config.clone(), options, sink_tx);
        let collect_handle = tokio::spawn(collect_future);
        while let Some(collected) = sink_rx.recv().await {
            if !fingerprints.insert(listing_fingerprint(&collected.listing)) {
                continue;
            }
            if let Some(listing_id) = store_listing(
                &db_path,
                run_id,
                &config,
                &collected.listing,
                collected.reason,
                false,
                started_at,
                use_ai,
                auto_market_refresh,
                Some(&collector),
                &mut market_lookup,
                &queue_tx,
                &mut metrics,
                &started,
            )
            .await?
            {
                processed += 1;
                let _ = listing_id;
            }
        }
        let collect_result = collect_handle
            .await
            .map_err(|error| ServiceError::Message(error.to_string()))?;
        let _ = observation_handle.await;
        collect_result
    };
    if use_ai {
        // Fresh findings were enqueued while collecting. Only after them
        // resume cards paused by temporary provider limits from SQLite.
        let pending = db_call(&db_path, move |connection| {
            Ok(storage::pending_retry_listing_ids(connection, run_id)?)
        })
        .await?;
        for listing_id in pending {
            let _ = queue_tx.send(listing_id);
        }
        // In an active watch, new market observations can invalidate the
        // saved AI conclusion. Rebuild payloads for stale cards and queue
        // them behind new findings, respecting the same per-run AI budget.
        if keep_open {
            market_lookup.indices.clear();
            let stale_ids =
                rebuild_stale_items(&db_path, run_id, &config, &mut market_lookup).await?;
            for listing_id in stale_ids {
                let _ = queue_tx.send(listing_id);
            }
        }
    }

    metrics.insert(
        "collection_seconds".into(),
        Value::from((started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0),
    );
    metrics.insert("collection_pages".into(), Value::from(source.pages as u64));
    metrics.insert("offers_scanned".into(), Value::from(source.offers as u64));
    for (reason, count) in &source.skipped {
        add_skipped(&mut metrics, reason, *count);
    }
    let mut source_error = source.error;
    if source.errors > 0 && source_error.is_none() {
        source_error = Some(format!(
            "Не удалось обработать карточек или страниц: {}.",
            source.errors
        ));
    }
    let clean = source_error.is_none() && !source.limited;
    db_call(&db_path, {
        let source_error = source_error.clone();
        move |connection| {
            if keep_open && !clean {
                connection.execute(
                    "UPDATE runs SET collection_error=? WHERE id=?",
                    rusqlite::params![source_error, run_id],
                )?;
            } else {
                storage::set_collection_state(connection, run_id, clean, source_error.as_deref())?;
            }
            Ok(())
        }
    })
    .await?;
    progress(Progress {
        phase: Some(if use_ai { "analyzing" } else { "searching" }.into()),
        run_id: Some(run_id),
        ..Default::default()
    });

    drop(queue_tx);
    let analysis = match analysis_handle {
        Some(handle) => handle
            .await
            .map_err(|error| ServiceError::Message(error.to_string()))?,
        None => AnalysisOutcome::default(),
    };

    metrics.insert("processed".into(), Value::from(processed as u64));
    metrics.insert(
        "model_seconds".into(),
        Value::from((analysis.model_seconds * 1000.0).round() / 1000.0),
    );
    let stats_json = Value::Object(metrics.clone()).to_string();
    db_call(&db_path, move |connection| {
        storage::save_run_stats(connection, run_id, &stats_json)?;
        Ok(())
    })
    .await?;
    let (partial, message) = finish_run(&db_path, run_id, analysis).await?;
    if let Err(error) = crate::notify::notify_new_items(&db_path, run_id, owner_user_id).await {
        eprintln!("Уведомление не отправлено: {error}");
    }
    if keep_open {
        db_call(&db_path, move |connection| {
            storage::set_run_watching(connection, run_id)?;
            Ok(())
        })
        .await?;
        progress(Progress {
            phase: Some("watching".into()),
            run_id: Some(run_id),
            error: message.clone(),
            metrics: Some(Value::Object(metrics)),
            watch: Some(true),
        });
    } else {
        progress(Progress {
            phase: Some(if partial { "partial" } else { "completed" }.into()),
            run_id: Some(run_id),
            metrics: Some(Value::Object(metrics)),
            ..Default::default()
        });
    }
    Ok(RunOutcome {
        run_id,
        partial,
        processed,
        errors: source.errors,
        message,
    })
}

/// Records how many cards each local filter rejected, for the history UI.
fn count_skipped(metrics: &mut serde_json::Map<String, Value>, reason: &str) {
    add_skipped(metrics, reason, 1);
}

fn add_skipped(metrics: &mut serde_json::Map<String, Value>, reason: &str, amount: i64) {
    if amount <= 0 {
        return;
    }
    let map = metrics
        .entry("skipped_reasons")
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Some(object) = map.as_object_mut() {
        let count = object.get(reason).and_then(Value::as_u64).unwrap_or(0) + amount as u64;
        object.insert(reason.to_string(), Value::from(count));
    }
}

#[derive(Default)]
struct MarketLookup {
    indices: HashMap<String, crate::market::MarketIndex>,
}

async fn assess_market(
    db_path: &Path,
    lookup: &mut MarketLookup,
    listing: &Listing,
    city: &str,
) -> Result<crate::market::MarketAssessment, ServiceError> {
    let identity = crate::product::recognize(listing);
    if !identity.comparable() || identity.base_model_key.is_none() {
        return Ok(crate::market::MarketIndex::default().assess(
            listing,
            city,
            listing.price_kzt,
            "observations",
        ));
    }
    let base_key = identity
        .base_model_key
        .clone()
        .expect("base key checked above");
    if !lookup.indices.contains_key(&base_key) {
        let key = base_key.clone();
        let snapshots = db_call(db_path, move |connection| {
            let now = storage::timestamp();
            Ok(storage::market_observation_snapshots_for_model(
                connection, &key, &now,
            )?)
        })
        .await?;
        lookup.indices.insert(
            base_key.clone(),
            crate::market::MarketIndex::from_snapshots(&snapshots),
        );
    }
    Ok(lookup
        .indices
        .get(&base_key)
        .expect("inserted above")
        .assess(listing, city, listing.price_kzt, "observations"))
}

/// Persists raw OLX listings into the independent market observations
/// table before user budget/keyword filters reject them.
async fn flush_market_observations(db_path: &Path, batch: &mut Vec<Listing>) {
    let rows: Vec<storage::MarketObservationRow> = batch
        .drain(..)
        .filter_map(|listing| crate::market::observation_row_from_listing(&listing, "search"))
        .collect();
    if rows.is_empty() {
        return;
    }
    if let Err(error) = db_call(db_path, move |connection| {
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut affected = HashSet::new();
        let mut previous = transaction.prepare_cached(
            "SELECT base_model_key FROM market_observations
             WHERE url=? AND base_model_key IS NOT NULL AND base_model_key IS NOT ?",
        )?;
        for row in &rows {
            // A corrected title can move an offer out of its old comparison group.
            let old_key = previous
                .query_row(rusqlite::params![row.url, row.base_model_key], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?;
            if storage::upsert_market_observation(&transaction, row)? {
                affected.extend(old_key);
                affected.extend(row.base_model_key.clone());
            }
        }
        drop(previous);
        crate::market::recompute_models_market(&transaction, &affected, "search")?;
        transaction.commit()?;
        Ok(())
    })
    .await
    {
        eprintln!("Не удалось сохранить рыночные наблюдения: {error}");
    }
}

#[allow(clippy::too_many_arguments)]
async fn store_listing(
    db_path: &Path,
    run_id: i64,
    config: &Config,
    listing: &Listing,
    source_reason: Option<String>,
    keep_filtered: bool,
    started_at: DateTime<Utc>,
    use_ai: bool,
    auto_market_refresh: bool,
    collector: Option<&Arc<dyn Collector>>,
    market_lookup: &mut MarketLookup,
    queue_tx: &mpsc::UnboundedSender<i64>,
    metrics: &mut serde_json::Map<String, Value>,
    started: &Instant,
) -> Result<Option<i64>, ServiceError> {
    let reason = filter_reason(listing, config, Utc::now(), Some(started_at), false);
    if let Some(reason) = reason
        && !keep_filtered
    {
        count_skipped(metrics, reason);
        return Ok(None);
    }
    // Watch cycles revisit known cards: unchanged versions skip storage
    // and never spend a model call; changed ones are re-evaluated and the
    // new version is appended to price history.
    let listing_for_lookup = listing.clone();
    let existing = db_call(db_path, move |connection| {
        Ok(storage::existing_run_item(
            connection,
            run_id,
            &listing_for_lookup,
        )?)
    })
    .await?;
    let mut changed_listing_id: Option<i64> = None;
    if let Some((listing_id, Some(record))) = existing {
        if storage::snapshot_matches_listing(&record.snapshot, listing) {
            db_call(db_path, move |connection| {
                connection.execute(
                    "UPDATE listings SET last_seen=? WHERE id=?",
                    rusqlite::params![storage::timestamp(), listing_id],
                )?;
                Ok(())
            })
            .await?;
            // Resume a queue paused by rate limits; keep manual retry
            // confirmation for ambiguous/failed attempts.
            if record.result.is_none() && record.reason.as_deref() == Some("analysis_pending") {
                let _ = queue_tx.send(listing_id);
            }
            if reason.is_none()
                && auto_market_refresh
                && let Some(collector) = collector
            {
                let needs_refresh = record
                    .market_json
                    .as_deref()
                    .and_then(|json| {
                        serde_json::from_str::<crate::market::MarketAssessment>(json).ok()
                    })
                    .map(|assessment| assessment.needs_refresh_at(Utc::now()))
                    .unwrap_or(true);
                if needs_refresh
                    && let Err(error) = crate::market::enqueue_market_refresh(
                        db_path.to_path_buf(),
                        (*collector).clone(),
                        listing.clone(),
                        config.city.clone(),
                        Some(run_id),
                        None,
                    )
                    .await
                {
                    eprintln!("Не удалось поставить задание рынка: {error}");
                }
            }
            return Ok(None);
        }
        changed_listing_id = Some(listing_id);
    }
    let reason = reason.map(str::to_string).or(source_reason);
    let mut payload: Option<String> = None;
    let mut cached: Option<String> = None;
    let mut market_json: Option<String> = None;
    let mut final_reason = reason;
    if final_reason.is_none() {
        let assessment = assess_market(db_path, market_lookup, listing, &config.city).await?;
        if auto_market_refresh
            && matches!(assessment.status.as_str(), "insufficient" | "unreliable")
            && let Some(collector) = collector
        {
            // Supplemental OLX searches run in a persistent background queue
            // and never delay collection or block AI evaluation.
            if let Err(error) = crate::market::enqueue_market_refresh(
                db_path.to_path_buf(),
                (*collector).clone(),
                listing.clone(),
                config.city.clone(),
                Some(run_id),
                None,
            )
            .await
            {
                eprintln!("Не удалось поставить задание рынка: {error}");
            }
        }
        market_json =
            Some(serde_json::to_string(&assessment).expect("market assessment is serializable"));
        let mut prepared = payload_for(listing, config);
        // User budget, manual reference price and actual market data are
        // separate fields; the model never recomputes market percentages.
        crate::market::enrich_payload_with_market(&mut prepared, &assessment);
        let prepared = crate::analysis::fit_payload(prepared);
        let key = cache_key(&prepared, &config.ai.model);
        let match_result = db_call(db_path, move |connection| {
            Ok(storage::cached_analysis(connection, &key)?)
        })
        .await?;
        if let Some(result) = match_result {
            cached = Some(result);
        } else if use_ai {
            if listing.description.trim().is_empty() && listing.attributes.is_empty() {
                // Nothing beyond the title and price: do not spend a model call.
                final_reason = Some("empty_details".into());
            } else {
                payload = Some(serde_json::to_string(&prepared).expect("payload is serializable"));
                final_reason = Some("analysis_pending".into());
            }
        } else {
            final_reason = Some("not_analyzed".into());
        }
    }
    let included = cached
        .as_deref()
        .and_then(|result| result_included(result, config))
        .unwrap_or(false);
    if let Some(listing_id) = changed_listing_id {
        let listing_clone = listing.clone();
        let reason_clone = final_reason.clone();
        let payload_clone = payload.clone();
        let cached_clone = cached.clone();
        let market_clone = market_json.clone();
        db_call(db_path, move |connection| {
            storage::replace_run_item_listing_with_market(
                connection,
                run_id,
                listing_id,
                &listing_clone,
                reason_clone.as_deref(),
                cached_clone.as_deref(),
                payload_clone.as_deref(),
                included,
                market_clone.as_deref(),
            )?;
            Ok(())
        })
        .await?;
        if payload.is_some() {
            let _ = queue_tx.send(listing_id);
        }
        return Ok(Some(listing_id));
    }
    let listing_clone = listing.clone();
    let reason_clone = final_reason.clone();
    let payload_clone = payload.clone();
    let cached_clone = cached.clone();
    let market_clone = market_json;
    let listing_id = db_call(db_path, move |connection| {
        Ok(storage::save_item_with_market(
            connection,
            run_id,
            &listing_clone,
            reason_clone.as_deref(),
            payload_clone.as_deref(),
            cached_clone.as_deref(),
            included,
            market_clone.as_deref(),
        )?)
    })
    .await?;
    if listing_id.is_some() {
        metrics.entry("first_saved_seconds").or_insert_with(|| {
            Value::from((started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0)
        });
    }
    if payload.is_some()
        && let Some(id) = listing_id
    {
        let _ = queue_tx.send(id);
    }
    Ok(listing_id)
}

/// Rebuilds market assessments and model payloads for results produced by
/// an older analysis/product revision so they can be re-evaluated with the
/// current algorithm while keeping existing notifications untouched.
async fn rebuild_stale_items(
    db_path: &Path,
    run_id: i64,
    config: &Config,
    lookup: &mut MarketLookup,
) -> Result<Vec<i64>, ServiceError> {
    let stale = db_call(db_path, move |connection| {
        Ok(storage::stale_result_listing_ids(connection, run_id)?)
    })
    .await?;
    if stale.is_empty() {
        return Ok(Vec::new());
    }
    let stale_set: HashSet<i64> = stale.iter().copied().collect();
    let items = db_call(db_path, move |connection| {
        Ok(storage::run_item_snapshots(connection, run_id)?)
    })
    .await?;
    let mut ids = Vec::new();
    for (listing_id, snapshot) in items {
        if !stale_set.contains(&listing_id) {
            continue;
        }
        let Ok(mut listing) = serde_json::from_str::<Listing>(&snapshot) else {
            continue;
        };
        if listing.description.trim().is_empty() {
            let url = listing.url.clone();
            let identity = olx_id(&url);
            if let Some(observation) = db_call(db_path, move |connection| {
                Ok(storage::market_observation_with_description(
                    connection,
                    &url,
                    identity.as_deref(),
                )?)
            })
            .await?
                && observation.title == listing.title
                && observation.price_kzt == listing.price_kzt
                && !observation.description.trim().is_empty()
            {
                listing.description = observation.description;
            }
        }
        let assessment = assess_market(db_path, lookup, &listing, &config.city).await?;
        let mut payload = payload_for(&listing, config);
        if listing.description.trim().is_empty() {
            payload["criteria"]["description_incomplete"] = Value::Bool(true);
        }
        crate::market::enrich_payload_with_market(&mut payload, &assessment);
        let payload = crate::analysis::fit_payload(payload);
        let market_json =
            serde_json::to_string(&assessment).expect("market assessment is serializable");
        let payload_json = serde_json::to_string(&payload).expect("payload is serializable");
        db_call(db_path, move |connection| {
            storage::update_run_item_market_and_payload(
                connection,
                run_id,
                listing_id,
                &market_json,
                &payload_json,
            )?;
            Ok(())
        })
        .await?;
        ids.push(listing_id);
    }
    Ok(ids)
}

fn result_included(result: &str, config: &Config) -> Option<bool> {
    let analysis: Analysis = serde_json::from_str(result).ok()?;
    Some(
        analysis.score >= config.min_score && analysis.verdict == crate::analysis::Verdict::Inspect,
    )
}

/// Within-run identity: the OLX id when present, otherwise a content hash.
fn listing_fingerprint(listing: &Listing) -> String {
    if let Some(id) = olx_id(&listing.url) {
        return id;
    }
    let mut hasher = Sha256::new();
    hasher.update(listing.title.to_lowercase().as_bytes());
    hasher.update(b"|");
    hasher.update(listing.price_kzt.unwrap_or_default().to_string().as_bytes());
    hasher.update(b"|");
    hasher.update(
        listing
            .city
            .as_deref()
            .unwrap_or_default()
            .to_lowercase()
            .as_bytes(),
    );
    hex::encode(hasher.finalize())
}

#[derive(Default)]
struct PauseState {
    paused: AtomicBool,
    message: Mutex<Option<String>>,
    until: Mutex<Option<String>>,
}

impl PauseState {
    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    fn pause(&self, message: &str, until: Option<String>) {
        let mut current = self.message.lock().expect("pause mutex is not poisoned");
        if current.is_none() {
            *current = Some(message.to_string());
            *self.until.lock().expect("pause mutex is not poisoned") = until;
        }
        self.paused.store(true, Ordering::SeqCst);
    }
}

struct Budget {
    used: AtomicU32,
}

impl Budget {
    fn new() -> Self {
        Self {
            used: AtomicU32::new(0),
        }
    }

    /// Reserves one slot of the per-run budget, or returns false.
    /// A limit of `0` means unlimited: counting continues for symmetry with
    /// `release`, but it never blocks.
    fn try_reserve(&self, limit: u32) -> bool {
        let mut current = self.used.load(Ordering::SeqCst);
        loop {
            if limit != 0 && current >= limit {
                return false;
            }
            match self.used.compare_exchange(
                current,
                current + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return true,
                Err(value) => current = value,
            }
        }
    }

    fn release(&self) {
        self.used.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct AnalysisOutcome {
    message: Option<String>,
    until: Option<String>,
    model_seconds: f64,
}

/// Processes listings from `receiver` with `config.ai.workers` concurrent calls.
#[allow(clippy::too_many_arguments)]
async fn run_analysis_pool(
    db_path: PathBuf,
    run_id: i64,
    config: Config,
    receiver: Arc<AsyncMutex<mpsc::UnboundedReceiver<i64>>>,
    analyser: Arc<dyn Analyser>,
    retry_failed: bool,
    stop: CancellationToken,
    pause: Arc<PauseState>,
    budget: Arc<Budget>,
    processed_ids: Arc<Mutex<HashSet<i64>>>,
) -> AnalysisOutcome {
    let model_seconds = Arc::new(AtomicU64::new(0));
    let mut handles = Vec::new();
    for _ in 0..config.ai.workers.max(1) {
        let db_path = db_path.clone();
        let config = config.clone();
        let receiver = receiver.clone();
        let analyser = analyser.clone();
        let pause = pause.clone();
        let budget = budget.clone();
        let stop = stop.clone();
        let model_seconds = model_seconds.clone();
        let processed_ids = processed_ids.clone();
        handles.push(tokio::spawn(async move {
            loop {
                let listing_id = {
                    let mut receiver = receiver.lock().await;
                    receiver.recv().await
                };
                let Some(listing_id) = listing_id else {
                    break;
                };
                if !processed_ids
                    .lock()
                    .expect("processed ids mutex")
                    .insert(listing_id)
                {
                    continue;
                }
                if stop.is_cancelled() || pause.is_paused() {
                    continue;
                }
                process_one(
                    &db_path,
                    run_id,
                    &config,
                    listing_id,
                    analyser.as_ref(),
                    retry_failed,
                    &pause,
                    &budget,
                    &model_seconds,
                )
                .await;
            }
        }));
    }
    for handle in handles {
        let _ = handle.await;
    }
    AnalysisOutcome {
        message: pause.message.lock().expect("pause mutex").clone(),
        until: pause.until.lock().expect("pause mutex").clone(),
        model_seconds: model_seconds.load(Ordering::SeqCst) as f64 / 1000.0,
    }
}

enum ExtraReservation {
    Reserved(i64),
    BudgetExhausted,
    DailyLimit,
    DbError,
}

/// Reserves both the per-run budget slot and the daily attempt row for an
/// additional model request (text-only retry or fallback model).
async fn reserve_extra_model_call(
    db_path: &Path,
    run_id: i64,
    cache_key: &str,
    config: &Config,
    budget: &Arc<Budget>,
) -> ExtraReservation {
    if !budget.try_reserve(config.ai.max_per_run) {
        return ExtraReservation::BudgetExhausted;
    }
    let db = db_path.to_path_buf();
    let key = cache_key.to_string();
    let per_day = config.ai.max_per_day;
    match db_call(&db, move |connection| {
        Ok(storage::reserve_extra_attempt(
            connection, run_id, &key, per_day,
        )?)
    })
    .await
    {
        Ok(Some(id)) => ExtraReservation::Reserved(id),
        Ok(None) => {
            budget.release();
            ExtraReservation::DailyLimit
        }
        Err(_) => {
            budget.release();
            ExtraReservation::DbError
        }
    }
}

#[derive(Debug, Default)]
struct ProcessOutcome {
    fresh: bool,
    error: Option<String>,
}

/// Rebuilds the compact model payload for one run item from its current
/// snapshot and persisted market assessment. The market fingerprint and
/// snapshot hash returned here are captured before the request and compared
/// inside the save transaction.
fn prepare_analysis_payload(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    config: &Config,
) -> Result<Option<(Value, String, String)>, ServiceError> {
    let Some((snapshot, market_json)) =
        storage::run_item_payload_state(connection, run_id, listing_id)?
    else {
        return Ok(None);
    };
    let Ok(mut listing) = serde_json::from_str::<Listing>(&snapshot) else {
        return Ok(None);
    };
    if listing.description.trim().is_empty() {
        let url = listing.url.clone();
        let identity = olx_id(&url);
        if let Some(observation) =
            storage::market_observation_with_description(connection, &url, identity.as_deref())?
            && observation.title == listing.title
            && observation.price_kzt == listing.price_kzt
            && !observation.description.trim().is_empty()
        {
            listing.description = observation.description;
        }
    }
    let persisted = market_json
        .as_deref()
        .and_then(|text| serde_json::from_str::<crate::market::MarketAssessment>(text).ok())
        .filter(|assessment| {
            assessment.version == crate::market::MARKET_VERSION && !assessment.expired(Utc::now())
        });
    let mut derived_market = false;
    let assessment = match persisted {
        Some(assessment) => assessment,
        None => {
            derived_market = true;
            let identity = crate::product::recognize(&listing);
            if let Some(base_key) = identity.base_model_key.as_deref() {
                let snapshots = storage::market_observation_snapshots_for_model(
                    connection,
                    base_key,
                    &storage::timestamp(),
                )
                .unwrap_or_default();
                crate::market::MarketIndex::from_snapshots(&snapshots).assess(
                    &listing,
                    &config.city,
                    listing.price_kzt,
                    "observations",
                )
            } else {
                crate::market::MarketIndex::default().assess(
                    &listing,
                    &config.city,
                    listing.price_kzt,
                    "observations",
                )
            }
        }
    };
    if derived_market {
        let market_json =
            serde_json::to_string(&assessment).expect("market assessment is serializable");
        connection.execute(
            "UPDATE run_items SET market_json=?, market_version=?
             WHERE run_id=? AND listing_id=?",
            rusqlite::params![
                market_json,
                crate::market::MARKET_VERSION,
                run_id,
                listing_id
            ],
        )?;
    }
    let mut payload = payload_for(&listing, config);
    if listing.description.trim().is_empty() {
        payload["criteria"]["description_incomplete"] = Value::Bool(true);
    }
    crate::market::enrich_payload_with_market(&mut payload, &assessment);
    let payload = crate::analysis::fit_payload(payload);
    let payload_json = serde_json::to_string(&payload).expect("payload is always serializable");
    storage::set_analysis_input(connection, run_id, listing_id, &payload_json)?;
    let market_hash = crate::market::analysis_market_hash(&assessment);
    let snapshot_hash = hex::encode(Sha256::digest(snapshot.as_bytes()));
    Ok(Some((payload, market_hash, snapshot_hash)))
}

#[allow(clippy::too_many_arguments)]
async fn process_one(
    db_path: &Path,
    run_id: i64,
    config: &Config,
    listing_id: i64,
    analyser: &dyn Analyser,
    retry_failed: bool,
    pause: &PauseState,
    budget: &Arc<Budget>,
    model_seconds: &AtomicU64,
) -> ProcessOutcome {
    enum Prepared {
        Cached {
            fresh: bool,
        },
        Skip(&'static str),
        BudgetExhausted,
        DailyLimit,
        Reserved {
            payload: Value,
            candidates: Vec<(String, String)>,
            attempt: i64,
            total: i64,
            market_hash: String,
            snapshot_hash: String,
        },
    }

    if pause.is_paused() {
        return ProcessOutcome {
            error: pause.message.lock().expect("pause mutex").clone(),
            ..Default::default()
        };
    }
    let config_for_db = config.clone();
    let budget_for_db = budget.clone();
    let prepared = match db_call(db_path, move |connection| {
        let Some((payload, market_hash, snapshot_hash)) =
            prepare_analysis_payload(connection, run_id, listing_id, &config_for_db)?
        else {
            return Ok(Prepared::Skip("Нет данных для анализа."));
        };
        // Compute one key per candidate for lookup, reservation and storage.
        let models = crate::analysis::model_candidates(
            &config_for_db.ai.model,
            config_for_db.ai.fallback_model.as_deref(),
        );
        let mut candidates = Vec::with_capacity(models.len());
        for model in models {
            let key = cache_key(&payload, &model);
            if let Some(result) = storage::cached_analysis(connection, &key)? {
                let included = result_included(&result, &config_for_db).unwrap_or(false);
                let fresh = storage::set_item(
                    connection,
                    run_id,
                    listing_id,
                    None,
                    Some(&result),
                    included,
                    false,
                    &market_hash,
                    &snapshot_hash,
                )?;
                return Ok(Prepared::Cached { fresh });
            }
            candidates.push((model, key));
        }
        let key = &candidates[0].1;
        let (total, legacy) = storage::attempt_counts(connection, key)?;
        if total >= 2 && total != legacy {
            storage::set_item(
                connection,
                run_id,
                listing_id,
                Some("retry_limit"),
                None,
                false,
                false,
                &market_hash,
                &snapshot_hash,
            )?;
            return Ok(Prepared::Skip("Исчерпан лимит попыток анализа."));
        }
        if total > 0 && !retry_failed {
            storage::set_item(
                connection,
                run_id,
                listing_id,
                Some("retry_requires_confirmation"),
                None,
                false,
                true,
                &market_hash,
                &snapshot_hash,
            )?;
            return Ok(Prepared::Skip("Нужно подтвердить повторный анализ."));
        }
        if !budget_for_db.try_reserve(config_for_db.ai.max_per_run) {
            return Ok(Prepared::BudgetExhausted);
        }
        match storage::reserve_attempt(
            connection,
            run_id,
            listing_id,
            key,
            config_for_db.ai.max_per_day,
        ) {
            Ok(Some(attempt)) => Ok(Prepared::Reserved {
                payload,
                candidates,
                attempt,
                total,
                market_hash,
                snapshot_hash,
            }),
            Ok(None) => {
                budget_for_db.release();
                Ok(Prepared::DailyLimit)
            }
            Err(error) => {
                budget_for_db.release();
                Err(error.into())
            }
        }
    })
    .await
    {
        Ok(prepared) => prepared,
        Err(error) => {
            let message =
                format!("Ошибка локальной базы данных. Проверьте историю запуска: {error}");
            pause.pause(&message, None);
            return ProcessOutcome {
                error: Some(message),
                ..Default::default()
            };
        }
    };
    let (payload, mut candidates, attempt, total, market_hash, snapshot_hash) = match prepared {
        Prepared::Reserved {
            payload,
            candidates,
            attempt,
            total,
            market_hash,
            snapshot_hash,
        } => (
            payload,
            candidates,
            attempt,
            total,
            market_hash,
            snapshot_hash,
        ),
        Prepared::Cached { fresh } => {
            return ProcessOutcome {
                fresh,
                error: if fresh {
                    None
                } else {
                    Some("Рыночные данные или объявление изменились во время анализа.".into())
                },
            };
        }
        Prepared::Skip(message) => {
            return ProcessOutcome {
                error: Some(message.into()),
                ..Default::default()
            };
        }
        Prepared::BudgetExhausted => {
            let message = "Достигнут лимит текущей сессии анализа.".to_string();
            pause.pause(&message, None);
            return ProcessOutcome {
                error: Some(message),
                ..Default::default()
            };
        }
        Prepared::DailyLimit => {
            let tomorrow = Utc::now().date_naive() + chrono::Duration::days(1);
            let until = tomorrow
                .and_hms_opt(0, 0, 0)
                .map(|date| date.and_utc().to_rfc3339());
            let message = "Достигнут суточный лимит запросов к модели.".to_string();
            pause.pause(&message, until);
            return ProcessOutcome {
                error: Some(message),
                ..Default::default()
            };
        }
    };

    // One HTTP request per reservation: the primary call already holds
    // `attempt`; a text-only retry and every fallback-model call reserve
    // both the per-run budget and the daily attempt row before going out.
    let mut extras = Vec::new();
    let has_photos = !crate::analysis::payload_photos(&payload).is_empty();
    let mut last_error: Option<AnalysisError> = None;
    let mut success: Option<(Analysis, usize)> = None;
    let mut primary_duration_ms: i64 = 0;
    'candidates: for (candidate_index, (candidate, candidate_key)) in candidates.iter().enumerate()
    {
        let is_fallback = candidate_index > 0;
        let mut with_images = has_photos;
        let mut attempt_id: Option<i64> = (!is_fallback).then_some(attempt);
        loop {
            let reservation = match attempt_id {
                Some(id) => id,
                None => {
                    match reserve_extra_model_call(db_path, run_id, candidate_key, config, budget)
                        .await
                    {
                        ExtraReservation::Reserved(id) => {
                            attempt_id = Some(id);
                            id
                        }
                        ExtraReservation::BudgetExhausted => {
                            pause.pause("Достигнут лимит текущей сессии анализа.", None);
                            break 'candidates;
                        }
                        ExtraReservation::DailyLimit => {
                            let tomorrow = Utc::now().date_naive() + chrono::Duration::days(1);
                            let until = tomorrow
                                .and_hms_opt(0, 0, 0)
                                .map(|date| date.and_utc().to_rfc3339());
                            pause.pause("Достигнут суточный лимит запросов к модели.", until);
                            break 'candidates;
                        }
                        ExtraReservation::DbError => {
                            pause.pause(
                                "Ошибка локальной базы данных. Проверьте историю запуска.",
                                None,
                            );
                            break 'candidates;
                        }
                    }
                }
            };
            let call_started = Instant::now();
            let response = analyser
                .analyse(payload.clone(), candidate.clone(), with_images)
                .await;
            let elapsed_ms = call_started.elapsed().as_millis() as i64;
            model_seconds.fetch_add(elapsed_ms.max(0) as u64, Ordering::SeqCst);
            let is_primary_row = reservation == attempt;
            if is_primary_row {
                primary_duration_ms = elapsed_ms;
            }
            if !is_primary_row {
                extras.push(storage::ExtraAttempt {
                    id: reservation,
                    outcome: match (&response, is_fallback) {
                        (Ok(_), true) => "fallback_success",
                        (Ok(_), false) => "image_retry_success",
                        (Err(_), _) => "extra_failed",
                    },
                    answered_model: response.is_ok().then(|| candidate.clone()),
                    duration_ms: elapsed_ms,
                });
            }
            match response {
                Ok(analysis) => {
                    success = Some((analysis, candidate_index));
                    break 'candidates;
                }
                Err(error) => {
                    let retry_text_only = with_images && crate::analysis::image_shape_error(&error);
                    let fallback_allowed = crate::analysis::fallback_eligible(&error);
                    last_error = Some(error);
                    if retry_text_only {
                        // The text-only retry is a fresh billable HTTP
                        // request: reserve a new budget slot and attempt row.
                        with_images = false;
                        attempt_id = None;
                        continue;
                    }
                    if is_fallback || !fallback_allowed {
                        break 'candidates;
                    }
                    continue 'candidates;
                }
            }
        }
    }

    let used_index = success.as_ref().map_or(0, |(_, index)| *index);
    let (model, store_key) = candidates.swap_remove(used_index);
    let mut answered_model = None;
    let mut fallback_reason = None;
    let (outcome, mut reason, result): (&str, Option<&str>, Option<String>) = match success {
        Some((analysis, _)) => {
            // Only the request that actually returned the answer is a success.
            let primary_outcome = if extras.is_empty() {
                answered_model = Some(model);
                "success"
            } else {
                fallback_reason = Some(if used_index == 0 {
                    "image_rejected"
                } else {
                    "primary_failed"
                });
                "primary_failed"
            };
            (
                primary_outcome,
                None,
                Some(serde_json::to_string(&analysis).expect("analysis is serializable")),
            )
        }
        None => match last_error.unwrap_or(AnalysisError::Unavailable) {
            AnalysisError::AuthRejected { .. } | AnalysisError::MissingKey => {
                pause.pause(
                    "Модель отклонила ключ или доступ. Проверьте настройки.",
                    None,
                );
                ("auth_rejected", Some("analysis_pending"), None)
            }
            AnalysisError::RateLimited { retry_at } => {
                pause.pause(
                    "Сервис модели ограничил запросы. Продолжите анализ после паузы.",
                    retry_at.clone(),
                );
                ("rate_limited", Some("analysis_pending"), None)
            }
            AnalysisError::Unavailable | AnalysisError::Provider { .. } => {
                pause.pause(
                    "Ошибка сервиса модели. Для текущей карточки нужен явный повтор.",
                    None,
                );
                ("ambiguous", Some("retry_requires_confirmation"), None)
            }
            AnalysisError::InvalidResponse(_) => (
                "invalid_response",
                Some("retry_requires_confirmation"),
                None,
            ),
        },
    };
    if matches!(outcome, "ambiguous" | "invalid_response") && total > 0 {
        reason = Some("retry_limit");
    }
    let included = result
        .as_deref()
        .and_then(|result| result_included(result, config))
        .unwrap_or(false);
    let keep_payload = result.is_none() && reason != Some("retry_limit");
    let result_was_some = result.is_some();
    let outcome_code = outcome;
    let (message, until) = {
        let message = pause.message.lock().expect("pause mutex").clone();
        let until = pause.until.lock().expect("pause mutex").clone();
        (message, until)
    };
    let saved = match db_call(db_path, move |connection| {
        let fresh = storage::finish_attempt(
            connection,
            attempt,
            &extras,
            outcome_code,
            &store_key,
            result.as_deref(),
            run_id,
            listing_id,
            reason,
            included,
            keep_payload,
            message.as_deref(),
            until.as_deref(),
            answered_model.as_deref(),
            fallback_reason,
            primary_duration_ms,
            &market_hash,
            &snapshot_hash,
        )?;
        Ok(fresh)
    })
    .await
    {
        Ok(fresh) => fresh,
        Err(error) => {
            // The model call was already spent: never hide a failed write.
            pause.pause(
                "Не удалось сохранить результат анализа. Проверьте историю запуска.",
                None,
            );
            let detail = format!("Не удалось сохранить результат анализа: {error}");
            let detail_for_db = detail.clone();
            let _ = db_call(db_path, move |connection| {
                connection.execute(
                    "UPDATE runs SET analysis_error=?,
                        status=CASE WHEN status='completed' THEN 'partial' ELSE status END
                     WHERE id=?",
                    rusqlite::params![detail_for_db, run_id],
                )?;
                Ok(())
            })
            .await;
            return ProcessOutcome {
                error: Some(detail),
                ..Default::default()
            };
        }
    };
    if result_was_some {
        if saved {
            ProcessOutcome {
                fresh: true,
                ..Default::default()
            }
        } else {
            ProcessOutcome {
                error: Some(
                    "Рыночные данные или объявление изменились во время анализа. Карточка поставлена на повторный анализ."
                        .into(),
                ),
                ..Default::default()
            }
        }
    } else {
        let error = if pause.is_paused() {
            pause.message.lock().expect("pause mutex").clone()
        } else if outcome_code == "invalid_response" {
            Some("Модель вернула некорректный ответ. Нужен явный повтор.".into())
        } else {
            Some("Не удалось получить оценку модели.".into())
        };
        ProcessOutcome {
            error,
            ..Default::default()
        }
    }
}

/// Updates status and counters at the end of a scan.
async fn finish_run(
    db_path: &Path,
    run_id: i64,
    outcome: AnalysisOutcome,
) -> Result<(bool, Option<String>), ServiceError> {
    db_call(db_path, move |connection| {
        let run = storage::find_run(connection, run_id)?
            .ok_or_else(|| ServiceError::Message("Запуск не найден".into()))?;
        let (remaining, terminal) = storage::finalize_counters(connection, run_id)?;
        let message = outcome.message.clone().or_else(|| {
            if remaining > 0 {
                Some("Некоторые объявления ожидают подтверждения повторного анализа.".into())
            } else if terminal > 0 {
                Some("Для некоторых объявлений исчерпаны попытки анализа.".into())
            } else {
                None
            }
        });
        let partial = run.collection_error.is_some() || message.is_some();
        let status = if partial { "partial" } else { "completed" };
        storage::update_run_status(
            connection,
            run_id,
            status,
            message.as_deref(),
            outcome.until.as_deref(),
        )?;
        Ok((partial, run.collection_error.or(message)))
    })
    .await
}

pub struct WatchOptions {
    pub interval_seconds: Option<u64>,
    pub scan_slot: Option<Arc<Semaphore>>,
    pub admin: bool,
    /// Whether watch cycles analyse cards with the model. The CLI passes
    /// its `--ai` flag; API watches keep AI enabled.
    pub use_ai: bool,
    /// Run to continue when restoring a saved watch after a restart.
    pub initial_run_id: Option<i64>,
    /// Saved next-cycle timestamp; a restored watch waits for it instead of
    /// running immediately.
    pub resume_next_cycle_at: Option<String>,
    /// Allows automatic market refreshes during watch cycles.
    pub auto_market_refresh: bool,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            interval_seconds: None,
            scan_slot: None,
            admin: false,
            use_ai: true,
            initial_run_id: None,
            resume_next_cycle_at: None,
            auto_market_refresh: false,
        }
    }
}

fn watch_retry_delay(interval: u64, failures: u32) -> std::time::Duration {
    let seconds = (1u64 << failures.min(4)).min(interval.max(1)).max(1);
    std::time::Duration::from_secs(seconds)
}

async fn wait_or_stop(stop: &CancellationToken, wait: std::time::Duration) {
    tokio::select! {
        _ = stop.cancelled() => {}
        _ = tokio::time::sleep(wait) => {}
    }
}

async fn record_watch_retry(
    db_path: &Path,
    owner_key: i64,
    run_id: Option<i64>,
    error: &str,
    wait: std::time::Duration,
) {
    let now = Utc::now();
    let cycle_at = now.to_rfc3339_opts(SecondsFormat::Micros, false);
    let next_at = (now
        + chrono::Duration::from_std(wait)
            .unwrap_or_else(|_| chrono::Duration::seconds(wait.as_secs().max(1) as i64)))
    .to_rfc3339_opts(SecondsFormat::Micros, false);
    let db = db_path.to_path_buf();
    let error = error.to_string();
    let _ = db_call(&db, move |connection| {
        storage::recover_scans(connection, None)?;
        storage::update_watch_cycle(
            connection,
            owner_key,
            run_id,
            &cycle_at,
            None,
            Some(&next_at),
            Some(&error),
            "retrying",
        )?;
        Ok(())
    })
    .await;
}

/// Repeats scans in one run until `stop` is cancelled, persisting the
/// watch state and cycle timestamps in SQLite so a server restart can
/// restore it.
#[allow(clippy::too_many_arguments)]
pub async fn run_watch(
    config: Config,
    db_path: PathBuf,
    collector: Arc<dyn Collector>,
    analyser: Arc<dyn Analyser>,
    progress: Option<ProgressFn>,
    stop: CancellationToken,
    options: WatchOptions,
    owner_user_id: Option<i64>,
) -> Result<(), ServiceError> {
    let progress = progress.unwrap_or_else(no_progress);
    let owner_key = owner_user_id.unwrap_or(0);
    let interval = options
        .interval_seconds
        .unwrap_or(config.watch_interval_seconds);
    prepare_database(db_path.clone(), false).await?;
    let profile = config.to_profile_json();
    {
        let db = db_path.clone();
        let profile = profile.clone();
        let initial_run_id = options.initial_run_id;
        let use_ai = options.use_ai;
        db_call(&db, move |connection| {
            storage::save_watch(
                connection,
                owner_key,
                initial_run_id,
                &profile,
                interval,
                use_ai,
            )?;
            Ok(())
        })
        .await?;
    }
    let result = watch_loop(
        config,
        db_path.clone(),
        collector,
        analyser,
        progress,
        stop,
        options,
        owner_user_id,
        interval,
    )
    .await;
    let status = match &result {
        Ok(status) => *status,
        Err(_) => "error",
    };
    let error_text = result.as_ref().err().map(|error| error.to_string());
    let db = db_path;
    let _ = db_call(&db, move |connection| {
        if status == "error" {
            storage::recover_scans(connection, None)?;
        }
        storage::set_watch_inactive(connection, owner_key, status, error_text.as_deref())?;
        Ok(())
    })
    .await;
    result.map(|_| ())
}

#[allow(clippy::too_many_arguments)]
async fn watch_loop(
    config: Config,
    db_path: PathBuf,
    collector: Arc<dyn Collector>,
    analyser: Arc<dyn Analyser>,
    progress: ProgressFn,
    stop: CancellationToken,
    options: WatchOptions,
    owner_user_id: Option<i64>,
    interval: u64,
) -> Result<&'static str, ServiceError> {
    let owner_key = owner_user_id.unwrap_or(0);
    let mut run_id: Option<i64> = options.initial_run_id;
    let mut first_cycle = true;
    let mut exit_status: &'static str = "stopped";
    let mut db_failures: u32 = 0;
    while !stop.is_cancelled() {
        if first_cycle {
            first_cycle = false;
            // A restored watch honours its saved schedule instead of
            // running an extra cycle immediately after startup.
            if let Some(next_at) = options.resume_next_cycle_at.as_deref()
                && let Ok(due) = DateTime::parse_from_rfc3339(next_at)
            {
                let due = due.with_timezone(&Utc);
                let now = Utc::now();
                if due > now {
                    progress(Progress {
                        phase: Some("watching".into()),
                        run_id,
                        ..Default::default()
                    });
                    let wait = (due - now)
                        .to_std()
                        .unwrap_or_else(|_| std::time::Duration::from_secs(0));
                    tokio::select! {
                        _ = stop.cancelled() => break,
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
            }
        }
        if stop.is_cancelled() {
            break;
        }
        // Provider rate limiting applies to every watch owner, including
        // unlimited ones, and persists in runs.analysis_retry_at between
        // cycles: skip model work until the cooldown expires.
        if let Some(id) = run_id {
            let retry_at = match db_call(&db_path, move |connection| {
                Ok(storage::find_run(connection, id)?.and_then(|run| run.analysis_retry_at))
            })
            .await
            {
                Ok(value) => value,
                Err(error) if is_transient_db_error(&error) => {
                    db_failures += 1;
                    let wait = watch_retry_delay(interval, db_failures);
                    let message = format!("Временная ошибка базы данных: {error}");
                    progress(Progress {
                        phase: Some("watching".into()),
                        run_id,
                        error: Some(message.clone()),
                        ..Default::default()
                    });
                    record_watch_retry(&db_path, owner_key, run_id, &message, wait).await;
                    wait_or_stop(&stop, wait).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let Some(retry_at) = retry_at
                && let Ok(until) = DateTime::parse_from_rfc3339(&retry_at)
                && until.with_timezone(&Utc) > Utc::now()
            {
                let now = Utc::now();
                let until_utc = until.with_timezone(&Utc);
                let wait = (until_utc - now)
                    .to_std()
                    .unwrap_or_else(|_| std::time::Duration::from_secs(1))
                    .min(std::time::Duration::from_secs(interval))
                    .max(std::time::Duration::from_secs(1));
                let next_at = (now
                    + chrono::Duration::from_std(wait)
                        .unwrap_or_else(|_| chrono::Duration::seconds(interval as i64)))
                .to_rfc3339_opts(SecondsFormat::Micros, false);
                let message = format!("Сервис модели ограничивает запросы до {retry_at}");
                progress(Progress {
                    phase: Some("watching".into()),
                    run_id: Some(id),
                    error: Some(message.clone()),
                    ..Default::default()
                });
                let db = db_path.clone();
                let cycle_at = now.to_rfc3339_opts(SecondsFormat::Micros, false);
                let error_text = message.clone();
                let _ = db_call(&db, move |connection| {
                    storage::update_watch_cycle(
                        connection,
                        owner_key,
                        Some(id),
                        &cycle_at,
                        None,
                        Some(&next_at),
                        Some(&error_text),
                        "rate_limited",
                    )?;
                    Ok(())
                })
                .await;
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tokio::time::sleep(wait) => {}
                }
                continue;
            }
        }
        let permit = if let Some(slot) = &options.scan_slot {
            progress(Progress {
                phase: Some("queued".into()),
                run_id,
                ..Default::default()
            });
            tokio::select! {
                biased;
                _ = stop.cancelled() => break,
                acquired = slot.acquire() => Some(acquired.map_err(|_| ServiceError::Busy)?),
            }
        } else {
            None
        };
        if let Some(owner) = owner_user_id.filter(|_| !options.admin) {
            let allowed = match db_call(&db_path, move |connection| {
                Ok(storage::telegram_user(connection, owner)?
                    .is_some_and(|user| user.access || crate::telegram::is_env_admin(user.user_id)))
            })
            .await
            {
                Ok(value) => value,
                Err(error) if is_transient_db_error(&error) => {
                    drop(permit);
                    db_failures += 1;
                    let wait = watch_retry_delay(interval, db_failures);
                    let message = format!("Временная ошибка базы данных: {error}");
                    progress(Progress {
                        phase: Some("watching".into()),
                        run_id,
                        error: Some(message.clone()),
                        ..Default::default()
                    });
                    record_watch_retry(&db_path, owner_key, run_id, &message, wait).await;
                    wait_or_stop(&stop, wait).await;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if !allowed || stop.is_cancelled() {
                drop(permit);
                if !allowed {
                    exit_status = "access_revoked";
                    let db = db_path.clone();
                    let _ = db_call(&db, move |connection| {
                        storage::set_watch_inactive(
                            connection,
                            owner_key,
                            "access_revoked",
                            Some("Доступ отозван"),
                        )?;
                        Ok(())
                    })
                    .await;
                }
                break;
            }
        }
        let mut request = ScanRequest::new(config.clone(), db_path.clone());
        request.use_ai = options.use_ai;
        request.run_id = run_id;
        request.keep_open = true;
        request.skip_known = true;
        request.auto_market_refresh = options.auto_market_refresh;
        request.stop = stop.clone();
        request.owner_user_id = owner_user_id;
        let outcome = run_scan(
            request,
            collector.clone(),
            analyser.clone(),
            Some(progress.clone()),
        )
        .await;
        drop(permit);
        match outcome {
            Ok(outcome) => {
                db_failures = 0;
                run_id = Some(outcome.run_id);
                let cycle_now = Utc::now();
                let cycle_at = cycle_now.to_rfc3339_opts(SecondsFormat::Micros, false);
                let next_at = (cycle_now
                    + chrono::Duration::seconds(interval.min(i64::MAX as u64) as i64))
                .to_rfc3339_opts(SecondsFormat::Micros, false);
                let cycle_error = if outcome.partial {
                    outcome.message.clone()
                } else {
                    None
                };
                let last_status = if outcome.partial {
                    "partial"
                } else {
                    "completed"
                };
                let success_at = if outcome.partial {
                    None
                } else {
                    Some(cycle_at.clone())
                };
                let db = db_path.clone();
                let _ = db_call(&db, move |connection| {
                    storage::update_watch_cycle(
                        connection,
                        owner_key,
                        run_id,
                        &cycle_at,
                        success_at.as_deref(),
                        Some(&next_at),
                        cycle_error.as_deref(),
                        last_status,
                    )?;
                    Ok(())
                })
                .await;
            }
            Err(ServiceError::Busy) => progress(Progress {
                phase: Some("watching".into()),
                run_id,
                error: Some("Уже выполняется другое сканирование.".into()),
                ..Default::default()
            }),
            Err(error) if is_transient_db_error(&error) => {
                db_failures += 1;
                let wait = watch_retry_delay(interval, db_failures);
                let message = format!("Временная ошибка базы данных: {error}");
                progress(Progress {
                    phase: Some("watching".into()),
                    run_id,
                    error: Some(message.clone()),
                    ..Default::default()
                });
                record_watch_retry(&db_path, owner_key, run_id, &message, wait).await;
                wait_or_stop(&stop, wait).await;
                continue;
            }
            Err(error) => return Err(error),
        }
        tokio::select! {
            _ = stop.cancelled() => break,
            _ = tokio::time::sleep(std::time::Duration::from_secs(interval)) => {}
        }
    }
    if let Some(run_id) = run_id {
        db_call(&db_path, move |connection| {
            connection.execute(
                "UPDATE runs SET status='completed' WHERE id=? AND status IN ('watching', 'running', 'partial')",
                [run_id],
            )?;
            Ok(())
        })
        .await?;
    }
    progress(Progress {
        phase: Some("completed".into()),
        run_id,
        watch: Some(false),
        ..Default::default()
    });
    Ok(exit_status)
}

/// Continues the saved analysis queue of one run.
pub async fn resume_analysis(
    db_path: PathBuf,
    run_id: i64,
    retry_failed: bool,
    analyser: Arc<dyn Analyser>,
    progress: Option<ProgressFn>,
) -> Result<(bool, Option<String>), ServiceError> {
    resume_with_exemptions(
        db_path,
        run_id,
        retry_failed,
        analyser,
        progress,
        crate::telegram::env_unlimited_ids(),
    )
    .await
}

async fn resume_with_exemptions(
    db_path: PathBuf,
    run_id: i64,
    retry_failed: bool,
    analyser: Arc<dyn Analyser>,
    progress: Option<ProgressFn>,
    unlimited: Vec<i64>,
) -> Result<(bool, Option<String>), ServiceError> {
    let progress = progress.unwrap_or_else(no_progress);
    let _lock = ScanLock::acquire(&db_path.parent().unwrap_or(Path::new(".")).join("scan.lock"))?;
    let (config, owner_user_id) = db_call(&db_path, move |connection| {
        let run = storage::find_run(connection, run_id)?
            .ok_or_else(|| ServiceError::Message("Запуск не найден".into()))?;
        let mut config = Config::from_profile_json(&run.profile).map_err(ServiceError::Message)?;
        // Runs started before unlimited was granted (or before server-side
        // limits) still carry old budgets in their stored profile; apply
        // the current server-managed limits, keeping unlimited exemptions.
        crate::telegram::apply_model_limits(run.owner_user_id, &mut config, &unlimited);
        if let Some(retry_at) = &run.analysis_retry_at
            && let Ok(retry_at) = DateTime::parse_from_rfc3339(retry_at)
            && retry_at.with_timezone(&Utc) > Utc::now()
        {
            return Err(ServiceError::Message(
                "Сервис модели ещё ограничивает запросы".into(),
            ));
        }
        Ok((config, run.owner_user_id))
    })
    .await?;
    let stale_ids =
        rebuild_stale_items(&db_path, run_id, &config, &mut MarketLookup::default()).await?;
    let has_stale = !stale_ids.is_empty();
    let mut ids = db_call(&db_path, move |connection| {
        let ids = storage::pending_listing_ids(connection, run_id)?;
        if ids.is_empty() && !has_stale {
            return Err(ServiceError::Message(
                "В очереди этого запуска нет объявлений".into(),
            ));
        }
        storage::reset_run_for_resume(connection, run_id)?;
        Ok(ids)
    })
    .await?;
    ids.extend(stale_ids);
    progress(Progress {
        phase: Some("analyzing".into()),
        run_id: Some(run_id),
        ..Default::default()
    });

    let (queue_tx, queue_rx) = mpsc::unbounded_channel::<i64>();
    for id in ids {
        let _ = queue_tx.send(id);
    }
    drop(queue_tx);
    let queue_rx = Arc::new(AsyncMutex::new(queue_rx));
    let pause = Arc::new(PauseState::default());
    let budget = Arc::new(Budget::new());
    let stop = CancellationToken::new();
    let outcome = run_analysis_pool(
        db_path.clone(),
        run_id,
        config,
        queue_rx,
        analyser,
        retry_failed,
        stop,
        pause,
        budget,
        Arc::new(Mutex::new(HashSet::new())),
    )
    .await;
    let (partial, message) = finish_run(&db_path, run_id, outcome).await?;
    if let Err(error) = crate::notify::notify_new_items(&db_path, run_id, owner_user_id).await {
        eprintln!("Уведомление не отправлено: {error}");
    }
    progress(Progress {
        phase: Some(if partial { "partial" } else { "completed" }.into()),
        run_id: Some(run_id),
        ..Default::default()
    });
    Ok((partial, message))
}

/// Re-evaluates one card on explicit user request with the current market
/// assessment and model contract. A failed/rate-limited call keeps the
/// previous result visible and stale, and never creates repeat notifications.
pub async fn reanalyze_listing(
    db_path: PathBuf,
    run_id: i64,
    listing_id: i64,
    analyser: Arc<dyn Analyser>,
) -> Result<(), ServiceError> {
    let _lock = ScanLock::acquire(&db_path.parent().unwrap_or(Path::new(".")).join("scan.lock"))?;
    let init_path = db_path.clone();
    db_call(&db_path, move |_| {
        storage::initialize(&init_path)?;
        Ok(())
    })
    .await?;
    let (config, snapshot) = db_call(&db_path, move |connection| {
        let run = storage::find_run(connection, run_id)?
            .ok_or_else(|| ServiceError::Message("Запуск не найден".into()))?;
        let mut config = Config::from_profile_json(&run.profile).map_err(ServiceError::Message)?;
        crate::telegram::apply_server_model_limits(run.owner_user_id, &mut config);
        if let Some(retry_at) = &run.analysis_retry_at
            && let Ok(retry_at) = DateTime::parse_from_rfc3339(retry_at)
            && retry_at.with_timezone(&Utc) > Utc::now()
        {
            return Err(ServiceError::Message(
                "Сервис модели ещё ограничивает запросы".into(),
            ));
        }
        let snapshot: Option<String> = connection
            .query_row(
                "SELECT snapshot FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![run_id, listing_id],
                |row| row.get(0),
            )
            .optional()?;
        let snapshot = snapshot
            .ok_or_else(|| ServiceError::Message("Объявление не найдено в запуске".into()))?;
        Ok((config, snapshot))
    })
    .await?;
    let Ok(mut listing) = serde_json::from_str::<Listing>(&snapshot) else {
        return Err(ServiceError::Message("Снимок объявления повреждён".into()));
    };
    if listing.description.trim().is_empty() {
        let url = listing.url.clone();
        let identity = olx_id(&url);
        if let Some(observation) = db_call(&db_path, move |connection| {
            Ok(storage::market_observation_with_description(
                connection,
                &url,
                identity.as_deref(),
            )?)
        })
        .await?
            && observation.title == listing.title
            && observation.price_kzt == listing.price_kzt
            && !observation.description.trim().is_empty()
        {
            listing.description = observation.description;
        }
    }
    let mut lookup = MarketLookup::default();
    let assessment = assess_market(&db_path, &mut lookup, &listing, &config.city).await?;
    let mut payload = payload_for(&listing, &config);
    if listing.description.trim().is_empty() {
        payload["criteria"]["description_incomplete"] = Value::Bool(true);
    }
    crate::market::enrich_payload_with_market(&mut payload, &assessment);
    let payload = crate::analysis::fit_payload(payload);
    let payload_json = serde_json::to_string(&payload).expect("payload is serializable");
    let market_json =
        serde_json::to_string(&assessment).expect("market assessment is serializable");
    db_call(&db_path, move |connection| {
        storage::update_run_item_market_and_payload(
            connection,
            run_id,
            listing_id,
            &market_json,
            &payload_json,
        )?;
        connection.execute(
            "UPDATE run_items SET reason='analysis_pending' WHERE run_id=? AND listing_id=?",
            rusqlite::params![run_id, listing_id],
        )?;
        Ok(())
    })
    .await?;
    let pause = Arc::new(PauseState::default());
    let budget = Arc::new(Budget::new());
    let model_seconds = Arc::new(AtomicU64::new(0));
    let outcome = process_one(
        &db_path,
        run_id,
        &config,
        listing_id,
        analyser.as_ref(),
        true,
        &pause,
        &budget,
        &model_seconds,
    )
    .await;
    if !outcome.fresh {
        let message = if pause.is_paused() {
            pause
                .message
                .lock()
                .expect("pause mutex")
                .clone()
                .unwrap_or_else(|| "Не удалось пересчитать оценку".into())
        } else {
            outcome
                .error
                .unwrap_or_else(|| "Не удалось пересчитать оценку".into())
        };
        return Err(ServiceError::Message(message));
    }
    db_call(&db_path, move |connection| {
        connection.execute(
            "UPDATE runs SET analysis_error=NULL, analysis_retry_at=NULL WHERE id=?",
            [run_id],
        )?;
        Ok(())
    })
    .await?;
    Ok(())
}

/// Reads run summaries for the CLI and API.
pub async fn summaries(
    db_path: &Path,
    run_id: Option<i64>,
    limit: i64,
    owner_user_id: Option<i64>,
) -> Result<Vec<RunSummary>, ServiceError> {
    db_call(db_path, move |connection| {
        Ok(storage::run_summaries(
            connection,
            run_id,
            limit,
            owner_user_id,
        )?)
    })
    .await
}

/// True when an API key is configured in the environment or `.env`.
pub fn key_present(env_path: &Path) -> bool {
    if llm_api_key().is_some() {
        return true;
    }
    if !env_path.exists() {
        return false;
    }
    dotenvy::from_path_iter(env_path)
        .map(|values| {
            values.filter_map(Result::ok).any(|(key, value)| {
                matches!(key.as_str(), "LLM_API_KEY" | "OPENCODE_API_KEY")
                    && !value.trim().is_empty()
            })
        })
        .unwrap_or(false)
}

/// Stores a new API key in `.env` and the current process environment.
pub fn save_api_key(env_path: &Path, key: &str) -> Result<(), ServiceError> {
    if key.contains(['\r', '\n', '\0']) {
        return Err(ServiceError::Message(
            "Ключ должен занимать одну строку".into(),
        ));
    }
    let mut lines: Vec<String> = std::fs::read_to_string(env_path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim_start().starts_with("LLM_API_KEY="))
        .map(str::to_string)
        .collect();
    lines.push(format!("LLM_API_KEY={key}"));
    std::fs::write(env_path, lines.join("\n") + "\n")
        .map_err(|error| ServiceError::Message(error.to_string()))?;
    crate::analysis::set_llm_api_key(Some(key.to_string()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::{AnalyseFuture, Verdict};
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn db_calls_reuse_one_connection_per_path() {
        let dir =
            std::env::temp_dir().join(format!("olx-hunter-db-reuse-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("hunter.sqlite3");
        prepare_database(db.clone(), false).await.unwrap();
        let first = db_connection(&db).await.unwrap();
        let second = db_connection(&db).await.unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        drop(first);
        drop(second);
        db_connection_close(&db).await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    struct MockCollector {
        calls: AtomicUsize,
        seen_known: Mutex<Vec<HashSet<String>>>,
    }

    impl Collector for MockCollector {
        fn collect(
            &self,
            _config: Config,
            options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.seen_known.lock().unwrap().push(options.known.clone());
            let _ = sink.send(Collected {
                listing: Listing {
                    url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
                    title: "ThinkPad".into(),
                    price_kzt: Some(170_000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Рабочий ноутбук, 16 ГБ".into(),
                    ..Default::default()
                },
                reason: None,
            });
            Box::pin(async { SearchResult::default() })
        }
    }

    struct MockAnalyser {
        calls: AtomicUsize,
        fail_always: AtomicBool,
        last_payload: Mutex<Option<Value>>,
    }

    impl Analyser for MockAnalyser {
        fn analyse(&self, payload: Value, _model: String, _with_images: bool) -> AnalyseFuture {
            self.calls.fetch_add(1, Ordering::SeqCst);
            *self.last_payload.lock().unwrap() = Some(payload);
            let fail = self.fail_always.load(Ordering::SeqCst);
            Box::pin(async move {
                if fail {
                    Err(AnalysisError::InvalidResponse("synthetic failure".into()))
                } else {
                    Ok(Analysis {
                        score: 8,
                        confidence: Some(8),
                        requirements_score: None,
                        condition_score: None,
                        trust_score: None,
                        price_score: None,
                        risk_score: None,
                        summary: "Проверить".into(),
                        pros: vec![],
                        risks: vec![],
                        verdict: Verdict::Inspect,
                        matched_requirements: vec![],
                        missing_information: vec![],
                        questions_to_seller: vec![],
                        photo_findings: vec![],
                        confirmed_specs: vec![],
                        seller_claims: vec![],
                        assumptions: vec![],
                    })
                }
            })
        }
    }

    fn config() -> Config {
        Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n[ai]\nworkers = 2\n",
        )
        .unwrap()
    }

    fn analyser() -> Arc<MockAnalyser> {
        Arc::new(MockAnalyser {
            calls: AtomicUsize::new(0),
            fail_always: AtomicBool::new(false),
            last_payload: Mutex::new(None),
        })
    }

    #[test]
    fn zero_per_run_budget_never_blocks() {
        let unlimited = Budget::new();
        for _ in 0..1000 {
            assert!(unlimited.try_reserve(0));
        }
        unlimited.release();
        let limited = Budget::new();
        assert!(limited.try_reserve(2));
        assert!(limited.try_reserve(2));
        assert!(!limited.try_reserve(2));
    }

    struct FixedCollector {
        listing: Listing,
    }

    impl Collector for FixedCollector {
        fn collect(
            &self,
            _config: Config,
            _options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            let _ = sink.send(Collected {
                listing: self.listing.clone(),
                reason: None,
            });
            Box::pin(async { SearchResult::default() })
        }
    }

    #[tokio::test]
    async fn market_anchor_is_computed_when_reference_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let attributes: std::collections::BTreeMap<String, Value> = attrs
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        db_call(&db_path, {
            let attributes = attributes.clone();
            move |connection| {
                let run_id = storage::start_run(connection, &config(), None)?;
                for index in 0..12 {
                    let listing = Listing {
                        url: format!("https://www.olx.kz/d/obyavlenie/s24-seed-ID{index}.html"),
                        title: "Samsung Galaxy S24 128GB".into(),
                        price_kzt: Some(100_000 + index * 1000),
                        city: Some("Алматы".into()),
                        published_at: Some(Utc::now()),
                        description: "Телефон в хорошем состоянии".into(),
                        attributes: attributes.clone(),
                        seller_id: Some(format!("seller-{index}")),
                        ..Default::default()
                    };
                    storage::save_item(connection, run_id, &listing, None, None, None, false)?;
                    if let Some(row) = crate::market::observation_row_from_listing(&listing, "olx")
                    {
                        storage::upsert_market_observation(connection, &row)?;
                    }
                }
                Ok(())
            }
        })
        .await
        .unwrap();
        let collector = Arc::new(FixedCollector {
            listing: Listing {
                url: "https://www.olx.kz/d/obyavlenie/target-ID999.html".into(),
                title: "Samsung Galaxy S24 128GB".into(),
                price_kzt: Some(170_000),
                city: Some("Алматы".into()),
                published_at: Some(Utc::now()),
                description: "Телефон в хорошем состоянии".into(),
                attributes,
                ..Default::default()
            },
        });
        let analyser = analyser();
        let mut request = ScanRequest::new(config(), db_path);
        request.use_ai = true;
        run_scan(request, collector, analyser.clone(), None)
            .await
            .unwrap();
        let payload = analyser.last_payload.lock().unwrap().clone().unwrap();
        assert_eq!(payload["criteria"]["market_scope"], "model_memory_city");
        assert_eq!(payload["criteria"]["market_price_kzt"], 105_500);
        assert_eq!(payload["criteria"]["market_sample"], 12);
        assert_eq!(payload["criteria"]["market_status"], "ok");
        assert_eq!(payload["criteria"]["reference_price_kzt"], Value::Null);
    }
    #[tokio::test]
    async fn generic_query_auto_selects_a_category() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let mut generic = config();
        generic.query = "телефон".into();
        let mut request = ScanRequest::new(generic, db_path.clone());
        request.use_ai = false;
        run_scan(request, collector, analyser(), None)
            .await
            .unwrap();
        let summaries = summaries(&db_path, None, 10, None).await.unwrap();
        let run_id = summaries[0].id;
        // Run summaries only expose a few profile fields; the stored
        // profile itself carries the effective category.
        let stored = db_call(&db_path, move |connection| {
            Ok(storage::find_run(connection, run_id)?)
        })
        .await
        .unwrap()
        .unwrap();
        let profile: Value = serde_json::from_str(&stored.profile).unwrap();
        assert_eq!(profile["category_id"], 85);
    }

    #[tokio::test]
    async fn scan_saves_and_analyses_listings() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let analyser = analyser();
        let mut request = ScanRequest::new(config(), db_path.clone());
        request.use_ai = true;
        let outcome = run_scan(request, collector, analyser.clone(), None)
            .await
            .unwrap();
        assert!(!outcome.partial);
        assert_eq!(outcome.processed, 1);
        assert_eq!(analyser.calls.load(Ordering::SeqCst), 1);
        let summaries = summaries(&db_path, None, 10, None).await.unwrap();
        assert_eq!(summaries[0].saved, 1);
        assert_eq!(summaries[0].analyzed, 1);
        assert_eq!(summaries[0].included, 1);
    }

    #[tokio::test]
    async fn keep_open_preserves_analysis_errors_while_watching() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let mock = analyser();
        mock.fail_always.store(true, Ordering::SeqCst);
        let mut request = ScanRequest::new(config(), db_path.clone());
        request.use_ai = true;
        request.keep_open = true;
        let outcome = run_scan(request, collector, mock, None).await.unwrap();
        assert!(outcome.partial);
        let rows = summaries(&db_path, Some(outcome.run_id), 1, None)
            .await
            .unwrap();
        assert_eq!(rows[0].status, "watching");
        assert!(
            rows[0].analysis_error.is_some(),
            "analysis error was cleared when switching to watching"
        );
    }

    #[tokio::test]
    async fn failed_attempt_needs_explicit_retry() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let analyser = analyser();
        analyser.fail_always.store(true, Ordering::SeqCst);
        let mut profile = config();
        profile.ai.fallback_model = Some("test-backup".into());
        let mut request = ScanRequest::new(profile, db_path.clone());
        request.use_ai = true;
        let first = run_scan(request.clone(), collector.clone(), analyser.clone(), None)
            .await
            .unwrap();
        assert!(first.partial);
        // Primary and fallback are two real HTTP requests.
        assert_eq!(analyser.calls.load(Ordering::SeqCst), 2);
        // A second scan does not retry without confirmation.
        let second = run_scan(request.clone(), collector.clone(), analyser.clone(), None)
            .await
            .unwrap();
        assert!(second.partial);
        assert_eq!(analyser.calls.load(Ordering::SeqCst), 2);
        request.retry_failed = true;
        let _ = run_scan(request, collector, analyser.clone(), None)
            .await
            .unwrap();
        // Retry repeats both requests.
        assert_eq!(analyser.calls.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn successful_fallback_counts_one_answer_and_caches_the_actual_model() {
        struct FallBack;
        impl Analyser for FallBack {
            fn analyse(&self, _: Value, model: String, _: bool) -> AnalyseFuture {
                Box::pin(async move {
                    match model.as_str() {
                        "offline" => Err(AnalysisError::Provider { status: 503 }),
                        "hy4-flash" => Ok(mock_analysis()),
                        _ => panic!("unexpected model {model}"),
                    }
                })
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("data/hunter.sqlite3");
        let mut profile = config();
        profile.ai.model = "offline".into();
        profile.ai.fallback_model = Some("hy4-flash".into());
        let mut request = ScanRequest::new(profile, db.clone());
        request.use_ai = true;
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let first = run_scan(request, collector, Arc::new(FallBack), None)
            .await
            .unwrap();
        assert!(!first.partial);
        let conn = storage::connect(&db).unwrap();
        let mut query = conn
            .prepare("SELECT outcome, answered_model, cache_key FROM attempts ORDER BY id")
            .unwrap();
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "primary_failed");
        assert!(rows[0].1.is_none());
        assert_eq!(rows[1].0, "fallback_success");
        assert_eq!(rows[1].1.as_deref(), Some("hy4-flash"));
        assert!(
            storage::cached_analysis(&conn, &rows[0].2)
                .unwrap()
                .is_none()
        );
        assert!(
            storage::cached_analysis(&conn, &rows[1].2)
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn fallback_request_requires_its_own_budget() {
        for (budget_line, per_run, per_day) in [
            ("max_per_run = 1\nmax_per_day = 0", 1, 0),
            ("max_per_run = 0\nmax_per_day = 1", 0, 1),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let db_path = dir.path().join("data/hunter.sqlite3");
            prepare_database(db_path.clone(), false).await.unwrap();
            let collector = Arc::new(MockCollector {
                calls: AtomicUsize::new(0),
                seen_known: Mutex::new(Vec::new()),
            });
            let mock = analyser();
            mock.fail_always.store(true, Ordering::SeqCst);
            let mut limited = Config::from_toml(&format!(
                "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n[ai]\nworkers = 1\nfallback_model = \"test-backup\"\n{budget_line}\n"
            ))
            .unwrap();
            limited.ai.max_per_run = per_run;
            limited.ai.max_per_day = per_day;
            let mut request = ScanRequest::new(limited, db_path.clone());
            request.use_ai = true;
            let outcome = run_scan(request, collector, mock.clone(), None)
                .await
                .unwrap();
            assert!(outcome.partial);
            // The fallback call is denied before any HTTP request goes out.
            assert_eq!(
                mock.calls.load(Ordering::SeqCst),
                1,
                "fallback bypassed the budget ({budget_line})"
            );
            let attempts_count = db_call(&db_path, |connection| {
                let count: i64 =
                    connection.query_row("SELECT count(*) FROM attempts", [], |row| row.get(0))?;
                Ok(count)
            })
            .await
            .unwrap();
            assert_eq!(attempts_count, 1);
        }
    }

    /// A run started under tight limits: three pending payloads, the daily
    /// budget already burned, and a retry timestamp in the future.
    async fn seed_limited_run(db_path: &Path, owner: i64) -> i64 {
        let limited = Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n[ai]\nmax_per_run = 1\nmax_per_day = 1\nworkers = 2\n",
        )
        .unwrap();
        db_call(db_path, move |connection| {
            let run_id = storage::start_run(connection, &limited, Some(owner))?;
            let mut first_id = None;
            for index in 0..3 {
                let listing = Listing {
                    url: format!(
                        "https://www.olx.kz/d/obyavlenie/thinkpad-resume-{owner}-ID{index}.html"
                    ),
                    title: format!("ThinkPad variant {index}"),
                    price_kzt: Some(170_000 + i64::from(index) * 1000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Рабочий ноутбук".into(),
                    ..Default::default()
                };
                let payload = payload_for(&listing, &limited).to_string();
                let id = storage::save_item(
                    connection,
                    run_id,
                    &listing,
                    None,
                    Some(&payload),
                    None,
                    false,
                )?;
                if first_id.is_none() {
                    first_id = id;
                }
            }
            storage::reserve_attempt(connection, run_id, first_id.unwrap(), "burned", 1)?;
            let tomorrow = (Utc::now() + chrono::Duration::days(1)).to_rfc3339();
            connection.execute(
                "UPDATE runs SET analysis_retry_at=? WHERE id=?",
                rusqlite::params![tomorrow, run_id],
            )?;
            Ok(run_id)
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn resume_bypasses_old_limits_for_unlimited_owner() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let run_id = seed_limited_run(&db_path, 42).await;
        // Budget bypass is about old per-run/per-day limits; provider
        // cooldown is tested separately and applies to unlimited too.
        db_call(&db_path, move |connection| {
            connection.execute(
                "UPDATE runs SET analysis_retry_at=NULL WHERE id=?",
                [run_id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let mock = analyser();
        let outcome =
            resume_with_exemptions(db_path, run_id, false, mock.clone(), None, vec![42]).await;
        let (partial, _) = outcome.unwrap();
        assert!(!partial);
        assert_eq!(mock.calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn provider_cooldown_applies_to_unlimited_owner_too() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let run_id = seed_limited_run(&db_path, 42).await;
        let result =
            resume_with_exemptions(db_path, run_id, false, analyser(), None, vec![42]).await;
        let error = result.unwrap_err().to_string();
        assert!(error.contains("ограничивает запросы"), "{error}");
    }

    #[tokio::test]
    async fn resume_still_blocks_limited_owner_until_retry_time() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let run_id = seed_limited_run(&db_path, 43).await;
        let error = resume_analysis(db_path, run_id, false, analyser(), None)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("ограничивает запросы"), "{error}");
    }

    #[tokio::test]
    async fn watches_share_scan_slot_and_cancel_while_queued() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let connection = storage::connect(&db_path).unwrap();
        for owner in [11, 22] {
            storage::upsert_telegram_user(&connection, owner, owner, None, None, false).unwrap();
            storage::set_telegram_access(&connection, owner, true).unwrap();
        }
        drop(connection);
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let slot = Arc::new(Semaphore::new(1));
        let held = slot.acquire().await.unwrap();
        let (events, mut updates) = tokio::sync::mpsc::unbounded_channel();
        let start = |owner, stop: CancellationToken| {
            let events = events.clone();
            let progress: ProgressFn = Arc::new(move |progress| {
                if let Some(phase) = progress.phase {
                    let _ = events.send((owner, phase));
                }
            });
            tokio::spawn(run_watch(
                config(),
                db_path.clone(),
                collector.clone(),
                analyser(),
                Some(progress),
                stop,
                WatchOptions {
                    interval_seconds: Some(60),
                    scan_slot: Some(slot.clone()),
                    admin: false,
                    use_ai: true,
                    initial_run_id: None,
                    resume_next_cycle_at: None,
                    auto_market_refresh: false,
                },
                Some(owner),
            ))
        };
        let first_stop = CancellationToken::new();
        let second_stop = CancellationToken::new();
        let first = start(11, first_stop.clone());
        let second = start(22, second_stop.clone());
        let mut queued = HashSet::new();
        for _ in 0..2 {
            let (owner, phase) =
                tokio::time::timeout(std::time::Duration::from_secs(3), updates.recv())
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(phase, "queued");
            queued.insert(owner);
        }
        assert_eq!(queued, HashSet::from([11, 22]));
        assert_eq!(collector.calls.load(Ordering::SeqCst), 0);
        first_stop.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(3), first)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        drop(held);
        while let Some((owner, phase)) =
            tokio::time::timeout(std::time::Duration::from_secs(3), updates.recv())
                .await
                .unwrap()
        {
            if owner == 22 && phase == "watching" {
                break;
            }
        }
        let first_stop = CancellationToken::new();
        let first = start(11, first_stop.clone());
        while let Some((owner, phase)) =
            tokio::time::timeout(std::time::Duration::from_secs(3), updates.recv())
                .await
                .unwrap()
        {
            if owner == 11 && phase == "watching" {
                break;
            }
        }
        let second_runs = summaries(&db_path, None, 10, Some(22)).await.unwrap();
        assert_eq!(second_runs[0].status, "watching");
        assert_eq!(
            collector.seen_known.lock().unwrap().as_slice(),
            &[HashSet::new(), HashSet::new()]
        );
        first_stop.cancel();
        second_stop.cancel();
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn watch_reuses_one_run_and_skips_known_listings() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let stop = CancellationToken::new();
        let handle = tokio::spawn(run_watch(
            config(),
            db_path.clone(),
            collector.clone(),
            analyser(),
            None,
            stop.clone(),
            WatchOptions {
                interval_seconds: Some(1),
                ..Default::default()
            },
            None,
        ));
        for _ in 0..200 {
            if collector.calls.load(Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        stop.cancel();
        handle.await.unwrap().unwrap();
        let seen = collector.seen_known.lock().unwrap().clone();
        assert!(seen.len() >= 2);
        assert!(seen[0].is_empty());
        assert!(seen[1].contains("1"));
        let summaries = summaries(&db_path, None, 10, None).await.unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].status, "completed");
        let connection = storage::connect(&db_path).unwrap();
        let watch = storage::watch_for(&connection, 0).unwrap().unwrap();
        assert!(!watch.active, "stopped watch must be deactivated in SQLite");
        assert!(watch.last_cycle_at.is_some());
    }

    struct ChangingCollector {
        prices: Vec<i64>,
        calls: AtomicUsize,
    }

    impl Collector for ChangingCollector {
        fn collect(
            &self,
            _config: Config,
            _options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            let index = self.calls.fetch_add(1, Ordering::SeqCst);
            let price = self
                .prices
                .get(index)
                .copied()
                .unwrap_or_else(|| *self.prices.last().unwrap());
            let _ = sink.send(Collected {
                listing: Listing {
                    url: "https://www.olx.kz/d/obyavlenie/iphone-ID5.html".into(),
                    title: "iPhone 12".into(),
                    price_kzt: Some(price),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Отличное состояние, комплект".into(),
                    ..Default::default()
                },
                reason: None,
            });
            Box::pin(async { SearchResult::default() })
        }
    }

    #[tokio::test]
    async fn watch_cycles_skip_unchanged_cards_and_reevaluate_price_changes() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let collector = Arc::new(ChangingCollector {
            prices: vec![170_000, 170_000, 150_000],
            calls: AtomicUsize::new(0),
        });
        let mock = analyser();
        let mut config = Config::from_toml(
            "query = \"iPhone\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n[ai]\nworkers = 1\n",
        )
        .unwrap();
        // Drop the fallback for deterministic call counts.
        config.ai.fallback_model = None;
        let mut first = ScanRequest::new(config.clone(), db_path.clone());
        first.use_ai = true;
        first.keep_open = true;
        let first = run_scan(first, collector.clone(), mock.clone(), None)
            .await
            .unwrap();
        assert_eq!(mock.calls.load(Ordering::SeqCst), 1);

        // Second cycle: same data, known id emitted by the collector; no
        // model call and no duplicate history version.
        let mut second = ScanRequest::new(config.clone(), db_path.clone());
        second.use_ai = true;
        second.keep_open = true;
        second.skip_known = true;
        second.run_id = Some(first.run_id);
        let _ = run_scan(second, collector.clone(), mock.clone(), None)
            .await
            .unwrap();
        assert_eq!(
            mock.calls.load(Ordering::SeqCst),
            1,
            "unchanged card spent a model call"
        );
        let connection = storage::connect(&db_path).unwrap();
        let listing_id: i64 = connection
            .query_row("SELECT id FROM listings WHERE olx_id='5'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            storage::listing_price_history(&connection, listing_id, None)
                .unwrap()
                .len(),
            1
        );

        // Third cycle: price dropped, card is re-evaluated and history
        // keeps both versions.
        let mut third = ScanRequest::new(config, db_path.clone());
        third.use_ai = true;
        third.keep_open = true;
        third.skip_known = true;
        third.run_id = Some(first.run_id);
        let _ = run_scan(third, collector.clone(), mock.clone(), None)
            .await
            .unwrap();
        assert_eq!(mock.calls.load(Ordering::SeqCst), 2);
        let history = storage::listing_price_history(&connection, listing_id, None).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].price_kzt, Some(170_000));
        assert_eq!(history[1].price_kzt, Some(150_000));
        let notified: i64 = connection
            .query_row(
                "SELECT notified FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![first.run_id, listing_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(notified, 0, "re-evaluated card should be deliverable");
    }

    struct PhotoCollector;

    impl Collector for PhotoCollector {
        fn collect(
            &self,
            _config: Config,
            _options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            let photo =
                "https://frankfurt.apollo.olxcdn.com/v1/files/a/image;s=1000x750".to_string();
            let _ = sink.send(Collected {
                listing: Listing {
                    url: "https://www.olx.kz/d/obyavlenie/photo-ID9.html".into(),
                    title: "ThinkPad X1".into(),
                    price_kzt: Some(150_000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Рабочий ноутбук".into(),
                    image_url: Some(photo.clone()),
                    photos: vec![photo],
                    ..Default::default()
                },
                reason: None,
            });
            Box::pin(async { SearchResult::default() })
        }
    }

    struct ImageRetryAnalyser {
        calls: AtomicUsize,
    }

    impl Analyser for ImageRetryAnalyser {
        fn analyse(&self, _payload: Value, _model: String, with_images: bool) -> AnalyseFuture {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if with_images {
                    Err(AnalysisError::Provider { status: 400 })
                } else {
                    Ok(Analysis {
                        score: 8,
                        confidence: Some(8),
                        requirements_score: None,
                        condition_score: None,
                        trust_score: None,
                        price_score: None,
                        risk_score: None,
                        summary: "ok".into(),
                        pros: vec![],
                        risks: vec![],
                        verdict: Verdict::Inspect,
                        matched_requirements: vec![],
                        missing_information: vec![],
                        questions_to_seller: vec![],
                        photo_findings: vec![],
                        confirmed_specs: vec![],
                        seller_claims: vec![],
                        assumptions: vec![],
                    })
                }
            })
        }
    }

    #[tokio::test]
    async fn text_only_retry_reserves_its_own_budget() {
        for (max_per_run, expected_calls, expected_rows, expected_partial) in
            [(1u32, 1usize, 1i64, true), (2, 2, 2, false)]
        {
            let dir = tempfile::tempdir().unwrap();
            let db_path = dir.path().join("data/hunter.sqlite3");
            prepare_database(db_path.clone(), false).await.unwrap();
            let mut config = Config::from_toml(&format!(
                "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 500000\n[ai]\nworkers = 1\nmax_per_run = {max_per_run}\nmax_per_day = 50\n"
            ))
            .unwrap();
            config.ai.fallback_model = None;
            let mock = Arc::new(ImageRetryAnalyser {
                calls: AtomicUsize::new(0),
            });
            let mut request = ScanRequest::new(config, db_path.clone());
            request.use_ai = true;
            request.limit = Some(1);
            let outcome = run_scan(request, Arc::new(PhotoCollector), mock.clone(), None)
                .await
                .unwrap();
            assert_eq!(
                mock.calls.load(Ordering::SeqCst),
                expected_calls,
                "max_per_run={max_per_run}"
            );
            assert_eq!(outcome.partial, expected_partial);
            let rows: i64 = db_call(&db_path, |connection| {
                let count: i64 = connection.query_row(
                    "SELECT count(*) FROM attempts WHERE outcome != 'reserved'",
                    [],
                    |row| row.get(0),
                )?;
                Ok(count)
            })
            .await
            .unwrap();
            assert_eq!(
                rows, expected_rows,
                "attempt rows for max_per_run={max_per_run}"
            );
            if expected_calls == 2 {
                let conn = storage::connect(&db_path).unwrap();
                let (answers, first, last): (i64, String, String) = conn.query_row(
                    "SELECT count(answered_model), (SELECT outcome FROM attempts ORDER BY id LIMIT 1),
                     (SELECT outcome FROM attempts ORDER BY id DESC LIMIT 1) FROM attempts",
                    [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
                assert_eq!(answers, 1);
                assert_eq!(first, "primary_failed");
                assert_eq!(last, "image_retry_success");
            }
        }
    }

    struct OnceCollector {
        calls: AtomicUsize,
    }

    impl Collector for OnceCollector {
        fn collect(
            &self,
            _config: Config,
            _options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                let _ = sink.send(Collected {
                    listing: Listing {
                        url: "https://www.olx.kz/d/obyavlenie/paused-ID77.html".into(),
                        title: "ThinkPad T14".into(),
                        price_kzt: Some(150_000),
                        city: Some("Алматы".into()),
                        published_at: Some(Utc::now()),
                        description: "Рабочий ноутбук".into(),
                        ..Default::default()
                    },
                    reason: None,
                });
            }
            Box::pin(async { SearchResult::default() })
        }
    }

    struct CooldownAnalyser {
        calls: AtomicUsize,
        retry_at: String,
        call_times: Mutex<Vec<Instant>>,
    }

    impl Analyser for CooldownAnalyser {
        fn analyse(&self, _payload: Value, _model: String, _with_images: bool) -> AnalyseFuture {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            self.call_times.lock().unwrap().push(Instant::now());
            let retry_at = self.retry_at.clone();
            Box::pin(async move {
                if call == 0 {
                    Err(AnalysisError::RateLimited {
                        retry_at: Some(retry_at),
                    })
                } else {
                    Ok(Analysis {
                        score: 8,
                        confidence: Some(8),
                        requirements_score: None,
                        condition_score: None,
                        trust_score: None,
                        price_score: None,
                        risk_score: None,
                        summary: "ok".into(),
                        pros: vec![],
                        risks: vec![],
                        verdict: Verdict::Inspect,
                        matched_requirements: vec![],
                        missing_information: vec![],
                        questions_to_seller: vec![],
                        photo_findings: vec![],
                        confirmed_specs: vec![],
                        seller_claims: vec![],
                        assumptions: vec![],
                    })
                }
            })
        }
    }

    #[tokio::test]
    async fn watch_respects_provider_cooldown_and_resumes_queue_from_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let retry_at = (Utc::now() + chrono::Duration::seconds(2)).to_rfc3339();
        let analyser = Arc::new(CooldownAnalyser {
            calls: AtomicUsize::new(0),
            retry_at,
            call_times: Mutex::new(Vec::new()),
        });
        let collector = Arc::new(OnceCollector {
            calls: AtomicUsize::new(0),
        });
        let stop = CancellationToken::new();
        let mut watch_config = config();
        watch_config.ai.fallback_model = None;
        let handle = tokio::spawn(run_watch(
            watch_config,
            db_path.clone(),
            collector,
            analyser.clone(),
            None,
            stop.clone(),
            WatchOptions {
                interval_seconds: Some(1),
                ..Default::default()
            },
            None,
        ));
        for _ in 0..240 {
            if analyser.calls.load(Ordering::SeqCst) >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        stop.cancel();
        handle.await.unwrap().unwrap();
        assert!(
            analyser.calls.load(Ordering::SeqCst) >= 2,
            "paused card was not resumed from SQLite after cooldown"
        );
        let times = analyser.call_times.lock().unwrap().clone();
        let delta = times[1].duration_since(times[0]);
        assert!(
            delta >= std::time::Duration::from_millis(1500),
            "provider cooldown was ignored between watch cycles: {delta:?}, calls={}",
            times.len()
        );
        let connection = storage::connect(&db_path).unwrap();
        let (result, pending): (Option<String>, i64) = connection
            .query_row(
                "SELECT result, CASE WHEN analysis_input IS NOT NULL AND result IS NULL THEN 1 ELSE 0 END
                 FROM run_items WHERE listing_id=(SELECT id FROM listings WHERE olx_id='77')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(result.is_some());
        assert_eq!(pending, 0);
    }

    #[tokio::test]
    async fn restored_watch_waits_for_saved_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let collector = Arc::new(MockCollector {
            calls: AtomicUsize::new(0),
            seen_known: Mutex::new(Vec::new()),
        });
        let stop = CancellationToken::new();
        let next_at = (Utc::now() + chrono::Duration::seconds(60)).to_rfc3339();
        let handle = tokio::spawn(run_watch(
            config(),
            db_path.clone(),
            collector.clone(),
            analyser(),
            None,
            stop.clone(),
            WatchOptions {
                interval_seconds: Some(60),
                resume_next_cycle_at: Some(next_at),
                ..Default::default()
            },
            None,
        ));
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        assert_eq!(
            collector.calls.load(Ordering::SeqCst),
            0,
            "restored watch ran before its saved next_cycle_at"
        );
        stop.cancel();
        handle.await.unwrap().unwrap();
        let connection = storage::connect(&db_path).unwrap();
        let row = storage::watch_for(&connection, 0).unwrap().unwrap();
        assert!(!row.active);
        assert_eq!(row.last_status, "stopped");
    }

    #[tokio::test]
    async fn backfill_recomputes_market_and_stale_results_reanalyze_without_renotify() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let scan_config = Config::from_toml(
            "query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nmin_score = 8\n[ai]\nworkers = 1\n",
        )
        .unwrap();
        let attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let attributes: std::collections::BTreeMap<String, Value> = attrs
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let old_result = r#"{"score":8,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        let (run_id, target_id) = {
            let config = scan_config.clone();
            let attributes = attributes.clone();
            db_call(&db_path, move |connection| {
                let run_id = storage::start_run(connection, &config, None)?;
                for index in 0..9 {
                    let listing = Listing {
                        url: format!(
                            "https://www.olx.kz/d/obyavlenie/s24-backfill-ID{index}.html"
                        ),
                        title: "Samsung Galaxy S24 128GB".into(),
                        price_kzt: Some(130_000 + index * 1000),
                        city: Some("Алматы".into()),
                        published_at: Some(Utc::now()),
                        description: "Телефон в хорошем состоянии".into(),
                        attributes: attributes.clone(),
                        seller_id: Some(format!("seller-{index}")),
                        ..Default::default()
                    };
                    storage::save_item(connection, run_id, &listing, None, None, None, false)?;
                }
                let target = Listing {
                    url: "https://www.olx.kz/d/obyavlenie/target-ID999.html".into(),
                    title: "Samsung Galaxy S24 128GB".into(),
                    price_kzt: Some(138_000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Телефон в хорошем состоянии".into(),
                    attributes: attributes.clone(),
                    ..Default::default()
                };
                let target_id = storage::save_item(
                    connection,
                    run_id,
                    &target,
                    None,
                    None,
                    Some(old_result),
                    true,
                )?
                .unwrap();
                connection.execute(
                    "UPDATE run_items SET result_revision=0, notified=1, market_json='{\"legacy\":true}'
                     WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, target_id],
                )?;
                storage::set_app_setting(connection, "market_backfill_version", "0")?;
                Ok((run_id, target_id))
            })
            .await
            .unwrap()
        };
        let backfill_path = db_path.clone();
        db_call(&db_path, move |_| {
            let mut connection = storage::connect(&backfill_path)?;
            crate::market::ensure_market_backfill(&mut connection)?;
            Ok(())
        })
        .await
        .unwrap();
        {
            let connection = storage::connect(&db_path).unwrap();
            let market_json: String = connection
                .query_row(
                    "SELECT market_json FROM run_items WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, target_id],
                    |row| row.get(0),
                )
                .unwrap();
            let assessment: crate::market::MarketAssessment =
                serde_json::from_str(&market_json).unwrap();
            assert_eq!(assessment.status, "ok");
            assert_eq!(assessment.stats.as_ref().unwrap().median, 134_000);
            assert_eq!(assessment.stats.as_ref().unwrap().count, 9);
            assert!(
                storage::stale_result_listing_ids(&connection, run_id)
                    .unwrap()
                    .contains(&target_id)
            );
            let feed = storage::listing_feed(
                &connection,
                &storage::ListingQuery {
                    run_id: Some(run_id),
                    limit: 50,
                    ..Default::default()
                },
            )
            .unwrap();
            let row = feed.iter().find(|row| row.id == target_id).unwrap();
            assert!(row.analysis_stale);
            assert_eq!(row.market.as_ref().unwrap().status, "ok");
            // Recalculating the market must not make an old item new again.
            assert!(
                storage::unnotified_items(&connection, run_id)
                    .unwrap()
                    .is_empty()
            );
        }
        let analyzer = analyser();
        let (partial, _) = resume_analysis(db_path.clone(), run_id, false, analyzer.clone(), None)
            .await
            .unwrap();
        assert!(!partial);
        assert_eq!(analyzer.calls.load(Ordering::SeqCst), 1);
        let payload = analyzer.last_payload.lock().unwrap().clone().unwrap();
        assert_eq!(payload["criteria"]["market_status"], "ok");
        assert_eq!(payload["criteria"]["market_price_kzt"], 134_000);
        assert_eq!(payload["criteria"]["market_sample"], 9);
        let connection = storage::connect(&db_path).unwrap();
        let (revision, notified): (i64, i64) = connection
            .query_row(
                "SELECT result_revision, notified FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![run_id, target_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(revision, i64::from(crate::analysis::ANALYSIS_REVISION));
        assert_eq!(
            notified, 1,
            "reanalysis must not trigger a repeat notification"
        );
        assert!(
            storage::stale_result_listing_ids(&connection, run_id)
                .unwrap()
                .is_empty()
        );
        assert!(
            storage::unnotified_items(&connection, run_id)
                .unwrap()
                .is_empty()
        );
    }

    struct FailingAnalyser {
        error: AnalysisError,
    }

    impl Analyser for FailingAnalyser {
        fn analyse(&self, _payload: Value, _model: String, _with_images: bool) -> AnalyseFuture {
            let error = self.error.clone();
            Box::pin(async move { Err(error) })
        }
    }

    #[tokio::test]
    async fn reanalysis_failure_preserves_previous_result_for_429_and_503() {
        for error in [
            AnalysisError::RateLimited {
                retry_at: Some((Utc::now() + chrono::Duration::minutes(5)).to_rfc3339()),
            },
            AnalysisError::Provider { status: 503 },
            AnalysisError::Unavailable,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let db_path = dir.path().join("data/hunter.sqlite3");
            prepare_database(db_path.clone(), false).await.unwrap();
            let old_result = r#"{"score":9,"summary":"old good score","pros":[],"risks":[],"verdict":"inspect"}"#;
            let (run_id, listing_id) = db_call(&db_path, move |connection| {
                let run_id = storage::start_run(connection, &config(), None)?;
                let target = Listing {
                    url: "https://www.olx.kz/d/obyavlenie/target-ID999.html".into(),
                    title: "ThinkPad T14".into(),
                    price_kzt: Some(170_000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Рабочий ноутбук".into(),
                    ..Default::default()
                };
                let listing_id = storage::save_item(
                    connection,
                    run_id,
                    &target,
                    None,
                    Some("{\"criteria\":{}}"),
                    Some(old_result),
                    true,
                )?
                .unwrap();
                connection.execute(
                    "UPDATE run_items SET result_revision=0, result_stale=1, notified=1,
                        reason='analysis_pending'
                     WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, listing_id],
                )?;
                Ok((run_id, listing_id))
            })
            .await
            .unwrap();
            let analyser = Arc::new(FailingAnalyser {
                error: error.clone(),
            });
            let outcome = reanalyze_listing(db_path.clone(), run_id, listing_id, analyser).await;
            assert!(outcome.is_err(), "{error:?} must report the failure");
            let connection = storage::connect(&db_path).unwrap();
            let (result, included, stale, notified, revision): (
                Option<String>,
                i64,
                i64,
                i64,
                i64,
            ) = connection
                .query_row(
                    "SELECT result, included, result_stale, notified, result_revision
                     FROM run_items WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, listing_id],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .unwrap();
            assert_eq!(result.as_deref(), Some(old_result), "{error:?}");
            assert_eq!(included, 1, "{error:?}");
            assert_eq!(stale, 1, "{error:?}");
            assert_eq!(notified, 1, "{error:?}");
            assert_eq!(revision, 0, "{error:?}");
            assert!(
                storage::unnotified_items(&connection, run_id)
                    .unwrap()
                    .is_empty()
            );
            assert!(
                storage::notify_item(&connection, run_id, listing_id)
                    .unwrap()
                    .is_none(),
                "stale result must not enter delivery"
            );
        }
    }

    #[tokio::test]
    async fn reanalysis_respects_provider_cooldown_and_daily_limits() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let old_result = r#"{"score":8,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        let (run_id, listing_id) = db_call(&db_path, move |connection| {
            let run_id = storage::start_run(connection, &config(), None)?;
            let target = Listing {
                url: "https://www.olx.kz/d/obyavlenie/cooldown-ID1.html".into(),
                title: "Samsung Galaxy S24 128GB".into(),
                price_kzt: Some(138_000),
                city: Some("Алматы".into()),
                description: "Телефон в хорошем состоянии".into(),
                ..Default::default()
            };
            let listing_id = storage::save_item(
                connection,
                run_id,
                &target,
                None,
                Some("{\"criteria\":{}}"),
                Some(old_result),
                true,
            )?
            .unwrap();
            let retry_at = (Utc::now() + chrono::Duration::minutes(10)).to_rfc3339();
            connection.execute(
                "UPDATE runs SET analysis_retry_at=? WHERE id=?",
                rusqlite::params![retry_at, run_id],
            )?;
            Ok((run_id, listing_id))
        })
        .await
        .unwrap();
        let analyser = analyser();
        let error = reanalyze_listing(db_path.clone(), run_id, listing_id, analyser.clone())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("ограничивает"), "{error}");
        assert_eq!(analyser.calls.load(Ordering::SeqCst), 0);
        let connection = storage::connect(&db_path).unwrap();
        let (result, stale): (Option<String>, i64) = connection
            .query_row(
                "SELECT result, result_stale FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![run_id, listing_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(result.as_deref(), Some(old_result));
        assert_eq!(stale, 0);

        // Daily model limit is enforced even when no cooldown is active.
        connection
            .execute(
                "UPDATE runs SET analysis_retry_at=NULL, profile=? WHERE id=?",
                rusqlite::params![
                    serde_json::json!({
                        "query": "Samsung Galaxy S24",
                        "city": "Алматы",
                        "max_price_kzt": 200000,
                        "ai": { "workers": 1, "max_per_day": 1 }
                    })
                    .to_string(),
                    run_id
                ],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO attempts(run_id,cache_key,started_at,outcome) VALUES (?,?,?,'success')",
                rusqlite::params![run_id, "previous-card-key", storage::timestamp()],
            )
            .unwrap();
        drop(connection);
        let error = reanalyze_listing(db_path.clone(), run_id, listing_id, analyser.clone())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("суточный лимит"), "{error}");
        assert_eq!(analyser.calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn reanalysis_reuses_matching_observation_description_and_flags_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let attributes: std::collections::BTreeMap<String, Value> = attrs
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let reusable = Listing {
            url: "https://www.olx.kz/d/obyavlenie/desc-ID1.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Полный текст описания из наблюдения".into(),
            attributes: attributes.clone(),
            ..Default::default()
        };
        let incomplete = Listing {
            url: "https://www.olx.kz/d/obyavlenie/desc-ID2.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(139_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: String::new(),
            attributes,
            ..Default::default()
        };
        let observation = crate::market::observation_row_from_listing(&reusable, "search").unwrap();
        let (run_id, first_id, second_id) = {
            let reusable = reusable.clone();
            let incomplete = incomplete.clone();
            db_call(&db_path, move |connection| {
                storage::upsert_market_observation(connection, &observation)?;
                let run_id = storage::start_run(connection, &config(), None)?;
                let mut first = reusable.clone();
                first.description.clear();
                let first_id = storage::save_item(
                    connection,
                    run_id,
                    &first,
                    None,
                    Some("{\"criteria\":{}}"),
                    None,
                    false,
                )?
                .unwrap();
                let second_id = storage::save_item(
                    connection,
                    run_id,
                    &incomplete,
                    None,
                    Some("{\"criteria\":{}}"),
                    None,
                    false,
                )?
                .unwrap();
                Ok((run_id, first_id, second_id))
            })
            .await
            .unwrap()
        };
        let first_analyser = analyser();
        reanalyze_listing(db_path.clone(), run_id, first_id, first_analyser.clone())
            .await
            .unwrap();
        let payload = first_analyser.last_payload.lock().unwrap().clone().unwrap();
        assert_eq!(
            payload["listing"]["description"],
            "Полный текст описания из наблюдения"
        );
        assert!(payload["criteria"].get("description_incomplete").is_none());

        let second_analyser = analyser();
        reanalyze_listing(db_path.clone(), run_id, second_id, second_analyser.clone())
            .await
            .unwrap();
        let payload = second_analyser
            .last_payload
            .lock()
            .unwrap()
            .clone()
            .unwrap();
        assert_eq!(payload["criteria"]["description_incomplete"], true);
    }

    struct ObservationCollector {
        listing: Listing,
    }

    impl Collector for ObservationCollector {
        fn collect(
            &self,
            _config: Config,
            options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            if let Some(observation_sink) = &options.observation_sink {
                let _ = observation_sink.send(self.listing.clone());
            }
            let _ = sink.send(Collected {
                listing: self.listing.clone(),
                reason: None,
            });
            Box::pin(async { SearchResult::default() })
        }
    }

    #[tokio::test]
    async fn market_batch_skips_unchanged_rows_and_refreshes_both_models_on_correction() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("hunter.sqlite3");
        prepare_database(db.clone(), false).await.unwrap();
        let gpu = |id, title: &str| Listing {
            url: format!("https://www.olx.kz/d/obyavlenie/card-ID{id}.html"),
            title: title.into(),
            price_kzt: Some(170_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            ..Default::default()
        };
        let targets = [gpu(1, "RTX 4060 8GB"), gpu(2, "RTX 3060 8GB")];
        db_call(&db, move |c| {
            let run = storage::start_run(c, &config(), None)?;
            for listing in &targets {
                storage::save_item(c, run, listing, None, None, None, false)?;
            }
            Ok(())
        })
        .await
        .unwrap();
        let mut offer = gpu(3, "RTX 4060 8GB");
        flush_market_observations(&db, &mut vec![offer.clone()]).await;
        let changes = db_call(&db, |c| {
            assert_eq!(
                c.query_row("SELECT count(market_json) FROM run_items", [], |r| r
                    .get::<_, i64>(0))?,
                1
            );
            Ok(c.total_changes())
        })
        .await
        .unwrap();
        flush_market_observations(&db, &mut vec![offer.clone()]).await;
        db_call(&db, move |c| {
            assert_eq!(c.total_changes(), changes);
            c.execute("UPDATE run_items SET market_json=NULL", [])?;
            Ok(())
        })
        .await
        .unwrap();
        offer.title = "RTX 3060 8GB".into();
        flush_market_observations(&db, &mut vec![offer]).await;
        db_call(&db, |c| {
            assert_eq!(
                c.query_row("SELECT count(market_json) FROM run_items", [], |r| r
                    .get::<_, i64>(0))?,
                2
            );
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn normal_search_accumulates_observations_before_user_budget_filters() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let listing = Listing {
            url: "https://www.olx.kz/d/obyavlenie/s24-over-budget-ID5.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Телефон в хорошем состоянии".into(),
            attributes: attrs
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            ..Default::default()
        };
        let collector = Arc::new(ObservationCollector {
            listing: listing.clone(),
        });
        let scan_config = Config::from_toml(
            "query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\nmax_price_kzt = 100000\n",
        )
        .unwrap();
        let mut request = ScanRequest::new(scan_config, db_path.clone());
        request.use_ai = false;
        let outcome = run_scan(request, collector, analyser(), None)
            .await
            .unwrap();
        // Card is rejected for the user by budget, but raw OLX observation
        // is still stored for independent market analytics.
        assert_eq!(outcome.processed, 0);
        let connection = storage::connect(&db_path).unwrap();
        assert_eq!(storage::market_observation_count(&connection).unwrap(), 1);
        let snapshot: String = connection
            .query_row(
                "SELECT snapshot FROM market_observations WHERE url=?",
                [&listing.url],
                |row| row.get(0),
            )
            .unwrap();
        assert!(snapshot.contains("Samsung Galaxy S24 128GB"));
    }

    struct MarketModeCollector {
        normal: Listing,
        market: Vec<Listing>,
        market_calls: AtomicUsize,
    }

    impl Collector for MarketModeCollector {
        fn collect(
            &self,
            config: Config,
            options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            if options.market_mode {
                self.market_calls.fetch_add(1, Ordering::SeqCst);
                assert_eq!(config.max_pages, crate::market::MAX_REFRESH_PAGES);
                assert_eq!(config.max_price_kzt, None);
                assert_eq!(config.min_price_kzt, None);
                for listing in &self.market {
                    let _ = sink.send(Collected {
                        listing: listing.clone(),
                        reason: None,
                    });
                }
            } else {
                let _ = sink.send(Collected {
                    listing: self.normal.clone(),
                    reason: None,
                });
            }
            Box::pin(async { SearchResult::default() })
        }
    }

    #[tokio::test]
    async fn scan_auto_refreshes_market_when_exact_analogs_are_missing() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let attributes: std::collections::BTreeMap<String, Value> = attrs
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let make = |url: &str, price: i64| Listing {
            url: url.into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(price),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Телефон в хорошем состоянии".into(),
            attributes: attributes.clone(),
            seller_id: Some(format!("seller-{url}")),
            ..Default::default()
        };
        let collector = Arc::new(MarketModeCollector {
            normal: make("https://www.olx.kz/d/obyavlenie/target-ID999.html", 138_000),
            market: (0..9)
                .map(|index| {
                    make(
                        &format!("https://www.olx.kz/d/obyavlenie/market-ID{index}.html"),
                        130_000 + index as i64 * 1000,
                    )
                })
                .collect(),
            market_calls: AtomicUsize::new(0),
        });
        let scan_config = Config::from_toml(
            "query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\nmin_price_kzt = 100000\nmax_price_kzt = 160000\n[ai]\nworkers = 1\n",
        )
        .unwrap();
        let analyser = analyser();
        let mut request = ScanRequest::new(scan_config, db_path.clone());
        request.use_ai = true;
        request.auto_market_refresh = true;
        run_scan(request, collector.clone(), analyser.clone(), None)
            .await
            .unwrap();
        crate::market::wait_market_refresh_queue_idle(&db_path).await;
        assert_eq!(collector.market_calls.load(Ordering::SeqCst), 1);
        let payload = analyser.last_payload.lock().unwrap().clone().unwrap();
        // Background search never blocks or falsifies the initial AI call.
        assert_eq!(payload["criteria"]["market_status"], "insufficient");
        assert_eq!(payload["criteria"]["market_price_kzt"], Value::Null);
        assert_eq!(payload["criteria"]["max_price_kzt"], 160_000);
        let connection = storage::connect(&db_path).unwrap();
        assert_eq!(storage::market_observation_count(&connection).unwrap(), 9);
        let market_json: String = connection
            .query_row(
                "SELECT market_json FROM run_items WHERE result IS NOT NULL LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let assessment: crate::market::MarketAssessment =
            serde_json::from_str(&market_json).unwrap();
        assert_eq!(assessment.status, "ok");
        assert_eq!(assessment.stats.as_ref().unwrap().median, 134_000);
        let stale: i64 = connection
            .query_row(
                "SELECT result_stale FROM run_items WHERE result IS NOT NULL LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stale, 1, "market change must mark the AI answer stale");
    }

    #[tokio::test]
    async fn unchanged_watch_card_enqueues_market_refresh_for_insufficient_samples() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let attributes: std::collections::BTreeMap<String, Value> = attrs
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let listing = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID997.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Телефон в хорошем состоянии".into(),
            attributes,
            seller_id: Some("seller-997".into()),
            ..Default::default()
        };
        let collector = Arc::new(MarketModeCollector {
            normal: listing,
            market: Vec::new(),
            market_calls: AtomicUsize::new(0),
        });
        let config = Config::from_toml(
            "query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n[ai]\nworkers = 1\n",
        )
        .unwrap();
        let analyser = analyser();
        let mut first = ScanRequest::new(config.clone(), db_path.clone());
        first.use_ai = false;
        let first_run = run_scan(first, collector.clone(), analyser.clone(), None)
            .await
            .unwrap();
        assert_eq!(collector.market_calls.load(Ordering::SeqCst), 0);

        let mut second = ScanRequest::new(config, db_path.clone());
        second.use_ai = false;
        second.skip_known = true;
        second.run_id = Some(first_run.run_id);
        second.auto_market_refresh = true;
        run_scan(second, collector.clone(), analyser, None)
            .await
            .unwrap();
        crate::market::wait_market_refresh_queue_idle(&db_path).await;
        assert_eq!(
            collector.market_calls.load(Ordering::SeqCst),
            1,
            "unchanged insufficient card must enqueue a market refresh"
        );
    }

    fn mock_analysis() -> Analysis {
        Analysis {
            score: 8,
            confidence: Some(8),
            requirements_score: None,
            condition_score: None,
            trust_score: None,
            price_score: None,
            risk_score: None,
            summary: "Нормальное предложение".into(),
            pros: vec![],
            risks: vec![],
            verdict: Verdict::Inspect,
            matched_requirements: vec![],
            missing_information: vec![],
            questions_to_seller: vec![],
            photo_findings: vec![],
            confirmed_specs: vec![],
            seller_claims: vec![],
            assumptions: vec![],
        }
    }

    struct RacingAnalyser {
        db_path: PathBuf,
        run_id: i64,
        listing_id: i64,
        mutate: &'static str,
        calls: AtomicUsize,
    }

    impl Analyser for RacingAnalyser {
        fn analyse(&self, _payload: Value, _model: String, _with_images: bool) -> AnalyseFuture {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let db_path = self.db_path.clone();
            let run_id = self.run_id;
            let listing_id = self.listing_id;
            let mutate = self.mutate;
            Box::pin(async move {
                db_call(&db_path, move |connection| {
                    if mutate == "market" {
                        let assessment = crate::market::MarketAssessment {
                            version: crate::market::MARKET_VERSION,
                            status: "ok".into(),
                            stats: Some(crate::market::MarketStats {
                                median: 135_000,
                                low: 120_000,
                                high: 150_000,
                                count: 12,
                                scope: "model_memory_city".into(),
                                comparability: "medium".into(),
                            }),
                            found: 12,
                            required: 8,
                            model_key: Some("smartphone:apple:iphone:13|storage=128".into()),
                            model_label: Some("Apple iPhone 13 · 128 ГБ".into()),
                            city: "Алматы".into(),
                            updated_at: "2026-12-16T00:00:00Z".into(),
                            source: "observations".into(),
                            samples: vec![],
                            excluded_count: 0,
                            excluded_reasons: Default::default(),
                            message: None,
                            target_price_kzt: Some(170_000),
                            delta_kzt: None,
                            delta_percent: None,
                            city_bucket: None,
                            country_bucket: None,
                            expires_at: Some("2099-01-01T00:00:00Z".into()),
                            product_type: Some("smartphone".into()),
                            identity: None,
                            similar_products: Vec::new(),
                            component_estimate: None,
                        };
                        connection.execute(
                            "UPDATE run_items SET market_json=? WHERE run_id=? AND listing_id=?",
                            rusqlite::params![
                                serde_json::to_string(&assessment).unwrap(),
                                run_id,
                                listing_id
                            ],
                        )?;
                    } else {
                        let snapshot: String = connection.query_row(
                            "SELECT snapshot FROM run_items WHERE run_id=? AND listing_id=?",
                            rusqlite::params![run_id, listing_id],
                            |row| row.get(0),
                        )?;
                        let mut value: Value = serde_json::from_str(&snapshot).unwrap();
                        value["price_kzt"] = serde_json::json!(171_000);
                        connection.execute(
                            "UPDATE run_items SET snapshot=? WHERE run_id=? AND listing_id=?",
                            rusqlite::params![value.to_string(), run_id, listing_id],
                        )?;
                    }
                    Ok(())
                })
                .await
                .unwrap();
                Ok(mock_analysis())
            })
        }
    }

    struct EmptyCollector;

    impl Collector for EmptyCollector {
        fn collect(
            &self,
            _config: Config,
            _options: CollectOptions,
            _sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            Box::pin(async { SearchResult::default() })
        }
    }

    #[tokio::test]
    async fn market_or_listing_change_during_ai_marks_answer_stale_and_requeues() {
        for mutate in ["market", "snapshot"] {
            let dir = tempfile::tempdir().unwrap();
            let db_path = dir.path().join("data/hunter.sqlite3");
            prepare_database(db_path.clone(), false).await.unwrap();
            let scan_config = config();
            let (run_id, listing_id) = {
                let config = scan_config.clone();
                db_call(&db_path, move |connection| {
                    let run_id = storage::start_run(connection, &config, None)?;
                    let listing = Listing {
                        url: "https://www.olx.kz/d/obyavlenie/racing-ID1.html".into(),
                        title: "Apple iPhone 13 128GB".into(),
                        price_kzt: Some(170_000),
                        city: Some("Алматы".into()),
                        published_at: Some(Utc::now()),
                        description: "Телефон в хорошем состоянии".into(),
                        attributes: serde_json::json!({
                            "capacity": "128 Гб",
                            "mobile_phone_manufacturer": "Apple",
                            "state": "Б/у"
                        })
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                        ..Default::default()
                    };
                    let listing_id = storage::save_item(
                        connection,
                        run_id,
                        &listing,
                        None,
                        Some("{\"criteria\":{}}"),
                        None,
                        false,
                    )?
                    .unwrap();
                    Ok((run_id, listing_id))
                })
                .await
                .unwrap()
            };
            let racing = Arc::new(RacingAnalyser {
                db_path: db_path.clone(),
                run_id,
                listing_id,
                mutate,
                calls: AtomicUsize::new(0),
            });
            let error = reanalyze_listing(db_path.clone(), run_id, listing_id, racing.clone())
                .await
                .expect_err("changed facts must not be reported as success")
                .to_string();
            assert!(
                error.contains("изменились"),
                "{mutate}: unexpected error {error}"
            );
            let connection = storage::connect(&db_path).unwrap();
            let (result, stale, included, reason): (Option<String>, i64, i64, Option<String>) =
                connection
                    .query_row(
                        "SELECT result, result_stale, included, reason
                         FROM run_items WHERE run_id=? AND listing_id=?",
                        rusqlite::params![run_id, listing_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .unwrap();
            assert!(
                result
                    .as_deref()
                    .is_some_and(|text| text.contains("\"score\":8"))
            );
            assert_eq!(stale, 1, "{mutate}");
            assert_eq!(included, 0, "{mutate}");
            assert_eq!(reason.as_deref(), Some("analysis_pending"), "{mutate}");
            assert!(
                storage::unnotified_items(&connection, run_id)
                    .unwrap()
                    .is_empty()
            );
            assert!(
                storage::notify_item(&connection, run_id, listing_id)
                    .unwrap()
                    .is_none()
            );
            assert!(
                storage::pending_retry_listing_ids(&connection, run_id)
                    .unwrap()
                    .contains(&listing_id),
                "{mutate}: changed card must be queued for reanalysis"
            );
            drop(connection);

            let mock = analyser();
            let mut request = ScanRequest::new(scan_config, db_path.clone());
            request.use_ai = true;
            request.run_id = Some(run_id);
            run_scan(request, Arc::new(EmptyCollector), mock.clone(), None)
                .await
                .unwrap();
            assert_eq!(mock.calls.load(Ordering::SeqCst), 1, "{mutate}");
            let connection = storage::connect(&db_path).unwrap();
            let (stale, included): (i64, i64) = connection
                .query_row(
                    "SELECT result_stale, included FROM run_items WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, listing_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(stale, 0, "{mutate}: fresh retry must clear stale flag");
            assert_eq!(included, 1, "{mutate}");
        }
    }

    #[tokio::test]
    async fn invalid_model_response_returns_explicit_error_and_preserves_old_result() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let old_result = r#"{"score":8,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        let (run_id, listing_id) = {
            let config = config();
            db_call(&db_path, move |connection| {
                let run_id = storage::start_run(connection, &config, None)?;
                let listing = Listing {
                    url: "https://www.olx.kz/d/obyavlenie/invalid-ID1.html".into(),
                    title: "Apple iPhone 13 128GB".into(),
                    price_kzt: Some(170_000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Телефон в хорошем состоянии".into(),
                    attributes: serde_json::json!({
                        "capacity": "128 Гб",
                        "mobile_phone_manufacturer": "Apple",
                        "state": "Б/у"
                    })
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
                    ..Default::default()
                };
                let listing_id = storage::save_item(
                    connection,
                    run_id,
                    &listing,
                    None,
                    Some("{\"criteria\":{}}"),
                    Some(old_result),
                    true,
                )?
                .unwrap();
                Ok((run_id, listing_id))
            })
            .await
            .unwrap()
        };
        let analyser = Arc::new(FailingAnalyser {
            error: AnalysisError::InvalidResponse("not json".into()),
        });
        let error = reanalyze_listing(db_path.clone(), run_id, listing_id, analyser)
            .await
            .expect_err("invalid response must be an explicit API error")
            .to_string();
        assert!(
            error.to_lowercase().contains("некорректн") || error.contains("ответ"),
            "{error}"
        );
        let connection = storage::connect(&db_path).unwrap();
        let result: Option<String> = connection
            .query_row(
                "SELECT result FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![run_id, listing_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(result.as_deref(), Some(old_result));
    }

    #[tokio::test]
    async fn scan_processes_new_findings_without_automatic_mass_reanalysis_of_stale_history() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let old_result =
            r#"{"score":9,"summary":"old archive","pros":[],"risks":[],"verdict":"inspect"}"#;
        let run_id = {
            let config = config();
            db_call(&db_path, move |connection| {
                let run_id = storage::start_run(connection, &config, None)?;
                let listing = Listing {
                    url: "https://www.olx.kz/d/obyavlenie/archive-ID1.html".into(),
                    title: "ThinkPad T14 Gen 1 старый архив".into(),
                    price_kzt: Some(170_000),
                    city: Some("Алматы".into()),
                    published_at: Some(Utc::now()),
                    description: "Рабочий ноутбук".into(),
                    attributes: serde_json::json!({
                        "capacity": "512 Гб",
                        "laptop_manufacturer": "Lenovo",
                        "state": "Б/у"
                    })
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
                    ..Default::default()
                };
                let listing_id = storage::save_item(
                    connection,
                    run_id,
                    &listing,
                    None,
                    Some("{\"criteria\":{}}"),
                    Some(old_result),
                    true,
                )?
                .unwrap();
                connection.execute(
                    "UPDATE run_items SET result_revision=0, result_stale=1
                     WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, listing_id],
                )?;
                Ok(run_id)
            })
            .await
            .unwrap()
        };
        let mock = analyser();
        let collector = Arc::new(FixedCollector {
            listing: Listing {
                url: "https://www.olx.kz/d/obyavlenie/new-ID2.html".into(),
                title: "ThinkPad T14 Gen 1 новый".into(),
                price_kzt: Some(169_000),
                city: Some("Алматы".into()),
                published_at: Some(Utc::now()),
                description: "Рабочий ноутбук".into(),
                attributes: serde_json::json!({
                    "capacity": "512 Гб",
                    "laptop_manufacturer": "Lenovo",
                    "state": "Б/у"
                })
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
                ..Default::default()
            },
        });
        let mut request = ScanRequest::new(config(), db_path.clone());
        request.use_ai = true;
        request.run_id = Some(run_id);
        run_scan(request, collector, mock.clone(), None)
            .await
            .unwrap();
        assert_eq!(
            mock.calls.load(Ordering::SeqCst),
            1,
            "archived stale answers must not be mass-reanalysed automatically"
        );
        let payload = mock.last_payload.lock().unwrap().clone().unwrap();
        assert_eq!(payload["listing"]["title"], "ThinkPad T14 Gen 1 новый");
        let connection = storage::connect(&db_path).unwrap();
        let archived: i64 = connection
            .query_row(
                "SELECT result_stale FROM run_items
                 WHERE run_id=? AND snapshot LIKE '%archive-ID1%'",
                [run_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(archived, 1);
    }

    #[tokio::test]
    async fn normal_search_observations_recalculate_affected_models_and_mark_results_stale() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let scan_config = config();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Телефон в рабочем состоянии".into(),
            attributes: serde_json::json!({
                "state": "Б/у",
                "capacity": "128 Гб",
                "mobile_phone_manufacturer": "Samsung"
            })
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
            ..Default::default()
        };
        let old_result = r#"{"score":9,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        let (run_id, listing_id) = {
            let config = scan_config.clone();
            let target = target.clone();
            db_call(&db_path, move |connection| {
                let run_id = storage::start_run(connection, &config, None)?;
                let initial_market = crate::market::MarketIndex::default().assess(
                    &target,
                    &config.city,
                    target.price_kzt,
                    "observations",
                );
                let market_json = serde_json::to_string(&initial_market).unwrap();
                let listing_id = storage::save_item_with_market(
                    connection,
                    run_id,
                    &target,
                    None,
                    None,
                    Some(old_result),
                    true,
                    Some(&market_json),
                )?
                .unwrap();
                Ok((run_id, listing_id))
            })
            .await
            .unwrap()
        };
        let mut batch: Vec<Listing> = (0..8)
            .map(|index| {
                let mut listing = target.clone();
                listing.url = format!("https://www.olx.kz/d/obyavlenie/search-seed-ID{index}.html");
                listing.price_kzt = Some(130_000 + index as i64 * 1000);
                listing.seller_id = Some(format!("seller-{index}"));
                listing
            })
            .collect();
        flush_market_observations(&db_path, &mut batch).await;
        let connection = storage::connect(&db_path).unwrap();
        let market_json: String = connection
            .query_row(
                "SELECT market_json FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![run_id, listing_id],
                |row| row.get(0),
            )
            .unwrap();
        let assessment: crate::market::MarketAssessment =
            serde_json::from_str(&market_json).unwrap();
        assert_eq!(assessment.status, "ok");
        assert_eq!(assessment.stats.as_ref().unwrap().median, 133_500);
        assert_eq!(assessment.stats.as_ref().unwrap().count, 8);
        let (result, stale): (Option<String>, i64) = connection
            .query_row(
                "SELECT result, result_stale
                     FROM run_items WHERE run_id=? AND listing_id=?",
                rusqlite::params![run_id, listing_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(result.is_some());
        assert_eq!(stale, 1);
        let (base_model_key, model_key, category): (Option<String>, Option<String>, String) =
            connection
                .query_row(
                    "SELECT base_model_key, model_key, category
                     FROM run_items WHERE run_id=? AND listing_id=?",
                    rusqlite::params![run_id, listing_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
        assert_eq!(
            base_model_key.as_deref(),
            Some("smartphone:samsung:galaxy_s:24")
        );
        assert!(
            model_key
                .as_deref()
                .unwrap_or_default()
                .contains("storage=128")
        );
        assert_eq!(category, "smartphone");
    }

    struct CycleCollector {
        calls: AtomicUsize,
        stop: CancellationToken,
        stop_at: usize,
    }

    impl Collector for CycleCollector {
        fn collect(
            &self,
            _config: Config,
            _options: CollectOptions,
            sink: mpsc::UnboundedSender<Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if call >= self.stop_at {
                self.stop.cancel();
            }
            let listing = Listing {
                url: format!("https://www.olx.kz/d/obyavlenie/cycle-ID{call}.html"),
                title: "Samsung Galaxy S24 128GB".into(),
                price_kzt: Some(138_000 + call as i64),
                city: Some("Алматы".into()),
                published_at: Some(Utc::now()),
                description: "Телефон в рабочем состоянии".into(),
                attributes: serde_json::json!({
                    "state": "Б/у",
                    "capacity": "128 Гб",
                    "mobile_phone_manufacturer": "Samsung"
                })
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
                ..Default::default()
            };
            let _ = sink.send(Collected {
                listing,
                reason: None,
            });
            Box::pin(async { SearchResult::default() })
        }
    }

    #[tokio::test]
    async fn watch_survives_temporary_sqlite_lock_and_resumes_after_release() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let profile = config().to_profile_json();
        db_call(&db_path, move |connection| {
            storage::save_watch(connection, 0, None, &profile, 15, false)?;
            Ok(())
        })
        .await
        .unwrap();
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let lock_db = db_path.clone();
        let lock_handle = std::thread::spawn(move || {
            let connection = storage::connect(&lock_db).unwrap();
            connection.execute_batch("BEGIN EXCLUSIVE").unwrap();
            locked_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(850));
            connection.execute_batch("ROLLBACK").unwrap();
        });
        locked_rx.recv().unwrap();
        let before = db_diagnostics_for(&db_path);
        let stop = CancellationToken::new();
        let collector = Arc::new(CycleCollector {
            calls: AtomicUsize::new(0),
            stop: stop.clone(),
            stop_at: 1,
        });
        let result = watch_loop(
            config(),
            db_path.clone(),
            collector.clone(),
            analyser(),
            Arc::new(|_| {}),
            stop.clone(),
            WatchOptions {
                interval_seconds: Some(1),
                use_ai: false,
                ..Default::default()
            },
            None,
            1,
        )
        .await;
        lock_handle.join().unwrap();
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(
            collector.calls.load(Ordering::SeqCst),
            1,
            "watch must resume automatically after SQLite lock release"
        );
        let after = db_diagnostics_for(&db_path);
        assert!(
            after["retries"].as_u64().unwrap() > before["retries"].as_u64().unwrap(),
            "SQLITE_BUSY retry must be recorded: {before} -> {after}"
        );
        let connection = storage::connect(&db_path).unwrap();
        let row = storage::watch_for(&connection, 0).unwrap().unwrap();
        assert_eq!(row.last_status, "completed");
        assert_eq!(row.last_error, None);
    }

    #[tokio::test]
    async fn hundred_watch_cycles_with_parallel_market_analysis_and_outbox_writes() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("data/hunter.sqlite3");
        prepare_database(db_path.clone(), false).await.unwrap();
        let seed_run = db_call(&db_path, move |connection| {
            Ok(storage::start_run(connection, &config(), None)?)
        })
        .await
        .unwrap();
        let before = db_diagnostics_for(&db_path);
        let mut writers = Vec::new();
        for worker in 0..4usize {
            let db = db_path.clone();
            writers.push(tokio::spawn(async move {
                for index in 0..25usize {
                    let sequence = worker * 100 + index;
                    let db = db.clone();
                    db_call(&db, move |connection| {
                        let now = storage::timestamp();
                        let title = "Apple iPhone 14 128GB".to_string();
                        let snapshot = serde_json::json!({
                            "url": format!("https://www.olx.kz/d/obyavlenie/obs-ID{sequence}.html"),
                            "title": title,
                            "price_kzt": 138_000 + sequence as i64,
                            "city": "Алматы",
                            "published_at": now,
                            "attributes": {"state": "Б/у", "capacity": "128 Гб"}
                        })
                        .to_string();
                        let row = storage::MarketObservationRow {
                            url: format!("https://www.olx.kz/d/obyavlenie/obs-ID{sequence}.html"),
                            olx_id: Some(format!("obs-ID{sequence}")),
                            model_key: "smartphone:apple:iphone:14|storage=128".into(),
                            base_model_key: Some("smartphone:apple:iphone:14".into()),
                            product_type: "smartphone".into(),
                            category_id: None,
                            specs_json: "{}".into(),
                            identity_json: "{}".into(),
                            recognition_version: 0,
                            city: Some("Алматы".into()),
                            price_kzt: 138_000 + sequence as i64,
                            published_at: Some(now.clone()),
                            seller_id: Some(format!("seller-{worker}")),
                            snapshot,
                            source: "search".into(),
                            observed_at: now.clone(),
                            last_seen_at: now.clone(),
                            expires_at: "2099-01-01T00:00:00Z".into(),
                        };
                        storage::upsert_market_observation(connection, &row)?;
                        storage::record_attempt(
                            connection,
                            seed_run,
                            &format!("key-{sequence}"),
                            "success",
                            Some("test-model"),
                            None,
                        )?;
                        connection.execute(
                            "INSERT OR IGNORE INTO telegram_outbox(
                                 recipient_user_id, analysis_key, run_id, listing_id, status,
                                 created_at, updated_at
                             ) VALUES (?,?,?,NULL,'pending',?,?)",
                            rusqlite::params![
                                1000 + worker as i64,
                                format!("cycle-outbox-{sequence}"),
                                seed_run,
                                now,
                                now
                            ],
                        )?;
                        Ok(())
                    })
                    .await
                    .unwrap();
                }
            }));
        }
        let stop = CancellationToken::new();
        let collector = Arc::new(CycleCollector {
            calls: AtomicUsize::new(0),
            stop: stop.clone(),
            stop_at: 100,
        });
        let started = std::time::Instant::now();
        run_watch(
            config(),
            db_path.clone(),
            collector.clone(),
            analyser(),
            None,
            stop,
            WatchOptions {
                interval_seconds: Some(0),
                use_ai: false,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        for writer in writers {
            writer.await.unwrap();
        }
        assert_eq!(collector.calls.load(Ordering::SeqCst), 100);
        let after = db_diagnostics_for(&db_path);
        assert_eq!(
            after["errors"].as_u64().unwrap(),
            before["errors"].as_u64().unwrap(),
            "application write queue must avoid SQLite errors: {before} -> {after}"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "100 watch cycles took too long: {:?}",
            started.elapsed()
        );
        let connection = storage::connect(&db_path).unwrap();
        let row = storage::watch_for(&connection, 0).unwrap().unwrap();
        assert!(!row.active);
        assert_eq!(row.last_status, "stopped");
        assert_eq!(storage::market_observation_count(&connection).unwrap(), 100);
    }
}
