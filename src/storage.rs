//! SQLite storage: schema migrations, run bookkeeping and query helpers.
//!
//! The schema mirrors the original Python application so an existing
//! `hunter.sqlite3` keeps working after the switch to Rust.

use std::path::{Path, PathBuf};

use chrono::{SecondsFormat, Utc};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;

use crate::config::Config;
use crate::listing::{Listing, olx_id};
use sha2::{Digest, Sha256};

pub const SCHEMA_VERSION: i64 = 18;

#[derive(Debug, Clone, Default)]
struct ProductColumns {
    base_model_key: Option<String>,
    model_key: Option<String>,
    product_type: String,
    category_id: Option<i64>,
    specs_json: String,
    identity_json: String,
    recognition_version: i64,
}

fn columns_from_identity(identity: &crate::product::ProductIdentity) -> ProductColumns {
    ProductColumns {
        base_model_key: identity.base_model_key.clone(),
        model_key: identity.model_key.clone(),
        product_type: if identity.product_type.is_empty() {
            identity.category.clone()
        } else {
            identity.product_type.clone()
        },
        category_id: identity.category_id,
        specs_json: serde_json::to_string(&identity.specs).unwrap_or_else(|_| "{}".into()),
        identity_json: serde_json::to_string(identity).unwrap_or_else(|_| "{}".into()),
        recognition_version: i64::from(identity.recognition_version),
    }
}

fn identity_columns(listing: &Listing) -> ProductColumns {
    columns_from_identity(&crate::product::recognize(listing))
}

fn snapshot_identity_columns(snapshot: &str) -> ProductColumns {
    match serde_json::from_str::<Listing>(snapshot) {
        Ok(listing) => identity_columns(&listing),
        Err(_) => ProductColumns {
            product_type: "other".into(),
            specs_json: "{}".into(),
            identity_json: "{}".into(),
            ..Default::default()
        },
    }
}

const BASE_SCHEMA: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS listings (
        id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE,
        first_seen TEXT NOT NULL, last_seen TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS runs (
        id INTEGER PRIMARY KEY, started_at TEXT NOT NULL,
        status TEXT NOT NULL, profile TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS analyses (
        cache_key TEXT PRIMARY KEY, result TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS run_items (
        run_id INTEGER NOT NULL REFERENCES runs(id),
        listing_id INTEGER NOT NULL REFERENCES listings(id),
        snapshot TEXT NOT NULL, reason TEXT, result TEXT,
        included INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (run_id, listing_id)
    )",
    "CREATE TABLE IF NOT EXISTS attempts (
        id INTEGER PRIMARY KEY, run_id INTEGER NOT NULL REFERENCES runs(id),
        cache_key TEXT NOT NULL, started_at TEXT NOT NULL, outcome TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS telegram_users (
        user_id INTEGER PRIMARY KEY, chat_id INTEGER NOT NULL,
        username TEXT, first_name TEXT,
        access INTEGER NOT NULL DEFAULT 0, is_admin INTEGER NOT NULL DEFAULT 0,
        session_epoch INTEGER NOT NULL DEFAULT 0,
        created_at TEXT NOT NULL, last_seen TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS user_configs (
        telegram_user_id INTEGER PRIMARY KEY,
        profile TEXT NOT NULL,
        setup_completed INTEGER NOT NULL DEFAULT 0,
        updated_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS user_favorites (
        telegram_user_id INTEGER NOT NULL,
        listing_id INTEGER NOT NULL REFERENCES listings(id),
        created_at TEXT NOT NULL,
        PRIMARY KEY (telegram_user_id, listing_id)
    )",
    "CREATE TABLE IF NOT EXISTS used_query_ids (
        query_id TEXT PRIMARY KEY, user_id INTEGER NOT NULL, seen_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS telegram_updates (
        update_id INTEGER PRIMARY KEY, received_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS telegram_outbox (
        id INTEGER PRIMARY KEY,
        recipient_user_id INTEGER NOT NULL,
        analysis_key TEXT NOT NULL,
        run_id INTEGER, listing_id INTEGER,
        status TEXT NOT NULL DEFAULT 'pending',
        telegram_message_id INTEGER,
        attempts INTEGER NOT NULL DEFAULT 0,
        last_error TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
        UNIQUE (recipient_user_id, analysis_key)
    )",
    "CREATE TABLE IF NOT EXISTS listing_history (
        id INTEGER PRIMARY KEY,
        listing_id INTEGER NOT NULL,
        run_id INTEGER,
        recorded_at TEXT NOT NULL,
        price_kzt INTEGER,
        snapshot TEXT NOT NULL,
        result TEXT,
        included INTEGER NOT NULL DEFAULT 0,
        reason TEXT
    )",
    "CREATE TABLE IF NOT EXISTS watches (
        owner_user_id INTEGER PRIMARY KEY,
        run_id INTEGER,
        profile TEXT NOT NULL,
        interval_seconds INTEGER NOT NULL,
        active INTEGER NOT NULL DEFAULT 1,
        last_cycle_at TEXT,
        next_cycle_at TEXT,
        last_error TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS delivered_listings (
        recipient_user_id INTEGER NOT NULL,
        listing_id INTEGER NOT NULL,
        price_kzt INTEGER,
        delivered_at TEXT NOT NULL,
        PRIMARY KEY (recipient_user_id, listing_id)
    )",
    "CREATE TABLE IF NOT EXISTS webhook_outbox (
        id INTEGER PRIMARY KEY,
        run_id INTEGER NOT NULL,
        listing_id INTEGER NOT NULL,
        analysis_key TEXT NOT NULL UNIQUE,
        status TEXT NOT NULL DEFAULT 'pending',
        attempts INTEGER NOT NULL DEFAULT 0,
        next_attempt_at TEXT,
        last_error TEXT,
        locked_by TEXT,
        locked_until TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS saved_profiles (
        id INTEGER PRIMARY KEY,
        owner_user_id INTEGER NOT NULL DEFAULT 0,
        name TEXT NOT NULL,
        profile TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        UNIQUE (owner_user_id, name)
    )",
    "CREATE TABLE IF NOT EXISTS market_observations (
        id INTEGER PRIMARY KEY,
        model_key TEXT NOT NULL,
        base_model_key TEXT,
        url TEXT NOT NULL UNIQUE,
        olx_id TEXT,
        city TEXT,
        price_kzt INTEGER NOT NULL,
        published_at TEXT,
        seller_id TEXT,
        snapshot TEXT NOT NULL,
        source TEXT NOT NULL DEFAULT 'search',
        observed_at TEXT NOT NULL,
        last_seen_at TEXT NOT NULL,
        expires_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS market_cache (
        base_model_key TEXT NOT NULL,
        city TEXT NOT NULL,
        refreshed_at TEXT NOT NULL,
        expires_at TEXT NOT NULL,
        source TEXT NOT NULL DEFAULT 'observations',
        PRIMARY KEY (base_model_key, city)
    )",
    "CREATE TABLE IF NOT EXISTS market_refresh_log (
        id INTEGER PRIMARY KEY,
        model_key TEXT NOT NULL,
        base_model_key TEXT NOT NULL DEFAULT '',
        city TEXT NOT NULL,
        created_at TEXT NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS market_jobs (
        id INTEGER PRIMARY KEY,
        dedupe_key TEXT NOT NULL,
        base_model_key TEXT NOT NULL,
        model_key TEXT NOT NULL,
        product_type TEXT NOT NULL DEFAULT '',
        category_id INTEGER,
        query TEXT NOT NULL,
        city TEXT NOT NULL,
        listing_id INTEGER,
        run_id INTEGER,
        owner_user_id INTEGER,
        priority INTEGER NOT NULL DEFAULT 50,
        status TEXT NOT NULL DEFAULT 'pending',
        attempts INTEGER NOT NULL DEFAULT 0,
        max_attempts INTEGER NOT NULL DEFAULT 6,
        coalesced_count INTEGER NOT NULL DEFAULT 0,
        next_attempt_at TEXT,
        last_error TEXT,
        last_http_status INTEGER,
        locked_by TEXT,
        locked_until TEXT,
        target_snapshot TEXT NOT NULL,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        finished_at TEXT
    )",
];

#[derive(Debug, Error)]
pub enum StorageError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Message(String),
}

pub type StorageResult<T> = Result<T, StorageError>;

#[cfg(not(test))]
const BUSY_TIMEOUT_MS: i64 = 2_000;
#[cfg(test)]
const BUSY_TIMEOUT_MS: i64 = 100;

/// Opens one connection with the pragmas the application relies on.
pub fn connect(path: &Path) -> StorageResult<Connection> {
    let connection = Connection::open(path)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "busy_timeout", BUSY_TIMEOUT_MS)?;
    Ok(connection)
}

pub fn schema_version(connection: &Connection) -> StorageResult<i64> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(StorageError::Message(
            "Версия базы данных новее версии приложения".into(),
        ));
    }
    Ok(version)
}

fn column_exists(connection: &Connection, table: &str, column: &str) -> StorageResult<bool> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Update only live profiles. Completed runs remain an audit trail and are
/// normalized by Config::from_profile_json if explicitly resumed later.
fn migrate_model_profiles(connection: &Connection) -> StorageResult<()> {
    for (table, scope) in [
        ("user_configs", "1"),
        ("saved_profiles", "1"),
        ("watches", "1"),
        ("runs", "id IN (SELECT run_id FROM watches WHERE active=1)"),
    ] {
        let mut read =
            connection.prepare(&format!("SELECT rowid, profile FROM {table} WHERE {scope}"))?;
        let mut update = connection.prepare(&format!(
            "UPDATE {table} SET profile=json_set(profile,
                '$.ai.model', ?1, '$.ai.fallback_model', ?2) WHERE rowid=?3"
        ))?;
        let profiles = read
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, raw) in profiles {
            // Do not reserialize unrelated settings or drop unknown fields.
            let Ok(value) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let Some(ai) = value.get("ai").and_then(Value::as_object) else {
                continue;
            };
            let primary = ai
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(crate::config::DEFAULT_MODEL);
            let fallback = ai.get("fallback_model").and_then(Value::as_str);
            let normalized = crate::config::model_names(primary, fallback);
            if normalized != (primary, fallback) {
                update.execute(params![normalized.0, normalized.1, id])?;
            }
        }
    }
    Ok(())
}

/// Creates or migrates the database. Call under the scan lock.
pub fn initialize(path: &Path) -> StorageResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| StorageError::Message(error.to_string()))?;
    }
    initialize_connection(path, &mut connect(path)?)
}

/// Use the worker's existing connection while holding the scan lock.
pub(crate) fn initialize_connection(path: &Path, connection: &mut Connection) -> StorageResult<()> {
    let version = schema_version(connection)?;
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    let had_listings: bool = connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='listings'",
            [],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if had_listings {
        let suffix = if version == 0 {
            ".pre-web.bak".to_string()
        } else {
            format!(".v{version}.bak")
        };
        let backup_path = path.with_file_name(format!(
            "{}{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            suffix
        ));
        if !backup_path.exists() {
            backup_with_check(connection, &backup_path)?;
        }
    }
    connection.pragma_update(None, "journal_mode", "WAL")?;
    {
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for statement in BASE_SCHEMA {
            transaction.execute(statement, [])?;
        }
        if !column_exists(&transaction, "listings", "favorite")? {
            transaction.execute(
                "ALTER TABLE listings ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !column_exists(&transaction, "listings", "olx_id")? {
            transaction.execute("ALTER TABLE listings ADD COLUMN olx_id TEXT", [])?;
        }
        if !column_exists(&transaction, "run_items", "analysis_input")? {
            transaction.execute("ALTER TABLE run_items ADD COLUMN analysis_input TEXT", [])?;
        }
        for (column, definition) in [
            ("collection_finished", "INTEGER NOT NULL DEFAULT 0"),
            ("collection_error", "TEXT"),
            ("analysis_error", "TEXT"),
            ("analysis_retry_at", "TEXT"),
            ("stats_json", "TEXT"),
            ("owner_user_id", "INTEGER"),
        ] {
            if !column_exists(&transaction, "runs", column)? {
                transaction.execute(
                    &format!("ALTER TABLE runs ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }
        if !column_exists(&transaction, "run_items", "notified")? {
            transaction.execute(
                "ALTER TABLE run_items ADD COLUMN notified INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !column_exists(&transaction, "run_items", "market_json")? {
            transaction.execute("ALTER TABLE run_items ADD COLUMN market_json TEXT", [])?;
        }
        for (column, definition) in [
            ("market_version", "INTEGER NOT NULL DEFAULT 0"),
            ("result_revision", "INTEGER NOT NULL DEFAULT 0"),
            ("result_stale", "INTEGER NOT NULL DEFAULT 0"),
            ("analysis_market_hash", "TEXT"),
            ("base_model_key", "TEXT"),
            ("model_key", "TEXT"),
            ("category", "TEXT NOT NULL DEFAULT 'other'"),
            ("product_type", "TEXT NOT NULL DEFAULT ''"),
            ("category_id", "INTEGER"),
            ("specs_json", "TEXT"),
            ("identity_json", "TEXT"),
            ("recognition_version", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !column_exists(&transaction, "run_items", column)? {
                transaction.execute(
                    &format!("ALTER TABLE run_items ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }
        if version < 15 {
            transaction.execute(
                "UPDATE run_items SET result_stale=1
                 WHERE result IS NOT NULL AND result_revision<?",
                [i64::from(crate::analysis::ANALYSIS_REVISION)],
            )?;
        }
        for (column, definition) in [
            ("product_type", "TEXT NOT NULL DEFAULT ''"),
            ("category_id", "INTEGER"),
            ("specs_json", "TEXT"),
            ("identity_json", "TEXT"),
            ("recognition_version", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !column_exists(&transaction, "market_observations", column)? {
                transaction.execute(
                    &format!("ALTER TABLE market_observations ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }
        if version < 16 {
            transaction.execute(
                "UPDATE run_items SET result_stale=1
                 WHERE result IS NOT NULL AND (result_stale=1 OR result_revision<?)",
                [i64::from(crate::analysis::ANALYSIS_REVISION)],
            )?;
            transaction.execute(
                "UPDATE run_items SET product_type=category WHERE product_type=''",
                [],
            )?;
            transaction.execute(
                "UPDATE market_observations SET product_type='other' WHERE product_type=''",
                [],
            )?;
        }
        if version < 14 {
            // The old cache stored a complete assessment of one listing
            // under a shared model key, which could poison other listings
            // of the same model. It is rebuildable, so recreate it as a
            // shared freshness marker for market observations.
            transaction.execute("DROP TABLE IF EXISTS market_cache", [])?;
            transaction.execute(
                "CREATE TABLE market_cache (
                    base_model_key TEXT NOT NULL,
                    city TEXT NOT NULL,
                    refreshed_at TEXT NOT NULL,
                    expires_at TEXT NOT NULL,
                    source TEXT NOT NULL DEFAULT 'observations',
                    PRIMARY KEY (base_model_key, city)
                )",
                [],
            )?;
            transaction.execute(
                "UPDATE run_items SET result_stale=1 WHERE result IS NOT NULL",
                [],
            )?;
        }
        if !column_exists(&transaction, "telegram_outbox", "next_attempt_at")? {
            transaction.execute(
                "ALTER TABLE telegram_outbox ADD COLUMN next_attempt_at TEXT",
                [],
            )?;
        }
        if !column_exists(&transaction, "telegram_outbox", "price_kzt")? {
            transaction.execute(
                "ALTER TABLE telegram_outbox ADD COLUMN price_kzt INTEGER",
                [],
            )?;
        }
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS telegram_outbox_due ON telegram_outbox(status, next_attempt_at)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS listing_history_listing ON listing_history(listing_id, id)",
            [],
        )?;
        for (column, definition) in [
            ("answered_model", "TEXT"),
            ("fallback_reason", "TEXT"),
            ("duration_ms", "INTEGER"),
        ] {
            if !column_exists(&transaction, "attempts", column)? {
                transaction.execute(
                    &format!("ALTER TABLE attempts ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }
        transaction.execute(
            "UPDATE runs SET collection_finished=1 WHERE status IN ('completed', 'partial')",
            [],
        )?;
        {
            let mut statement = transaction.prepare("SELECT id, url FROM listings")?;
            let rows = statement
                .query_map([], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for (id, url) in rows {
                transaction.execute(
                    "UPDATE listings SET olx_id=? WHERE id=?",
                    params![olx_id(&url), id],
                )?;
            }
        }
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS listings_olx_id ON listings(olx_id)",
            [],
        )?;
        transaction.execute(
            "UPDATE listings SET favorite=1 WHERE olx_id IN (
                SELECT olx_id FROM listings WHERE favorite=1 AND olx_id IS NOT NULL
            )",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS run_items_listing_run ON run_items(listing_id, run_id DESC)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS run_items_base_model ON run_items(base_model_key)",
            [],
        )?;
        for (column, definition) in [
            ("product_type", "TEXT NOT NULL DEFAULT ''"),
            ("category_id", "INTEGER"),
            ("specs_json", "TEXT"),
            ("identity_json", "TEXT"),
            ("recognition_version", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            if !column_exists(&transaction, "market_observations", column)? {
                transaction.execute(
                    &format!("ALTER TABLE market_observations ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS market_observations_model ON market_observations(model_key, city)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS market_observations_expiry ON market_observations(expires_at)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS market_observations_base
             ON market_observations(base_model_key, expires_at)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS market_refresh_log_time ON market_refresh_log(created_at)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS attempts_cache_outcome ON attempts(cache_key, outcome)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS attempts_started_at ON attempts(started_at)",
            [],
        )?;
        for (table, column, definition) in [
            ("telegram_outbox", "locked_by", "TEXT"),
            ("telegram_outbox", "locked_until", "TEXT"),
            ("watches", "use_ai", "INTEGER NOT NULL DEFAULT 1"),
            ("watches", "last_success_at", "TEXT"),
            ("watches", "last_status", "TEXT NOT NULL DEFAULT ''"),
        ] {
            if !column_exists(&transaction, table, column)? {
                transaction.execute(
                    &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
                    [],
                )?;
            }
        }
        if version < 9 {
            // v8 -> v9 data migration: backfill version history from existing
            // run snapshots and last delivered prices from confirmed sends.
            // NOT EXISTS / OR IGNORE keep a repeated migration duplicate-free.
            transaction.execute(
                "INSERT INTO listing_history(listing_id,run_id,recorded_at,price_kzt,snapshot,result,included,reason)
                 SELECT i.listing_id, i.run_id,
                        COALESCE(r.started_at, strftime('%Y-%m-%dT%H:%M:%fZ','now')),
                        json_extract(i.snapshot, '$.price_kzt'),
                        i.snapshot, i.result, i.included, i.reason
                 FROM run_items i LEFT JOIN runs r ON r.id=i.run_id
                 WHERE NOT EXISTS (
                     SELECT 1 FROM listing_history h
                     WHERE h.listing_id=i.listing_id
                       AND h.run_id=i.run_id
                       AND h.snapshot=i.snapshot
                 )
                 ORDER BY i.run_id, i.rowid",
                [],
            )?;
            transaction.execute(
                "INSERT OR IGNORE INTO delivered_listings(recipient_user_id, listing_id, price_kzt, delivered_at)
                 SELECT o.recipient_user_id, o.listing_id,
                        COALESCE(o.price_kzt, json_extract(i.snapshot, '$.price_kzt')),
                        o.updated_at
                 FROM telegram_outbox o
                 JOIN run_items i ON i.run_id=o.run_id AND i.listing_id=o.listing_id
                 WHERE o.status='sent' AND o.listing_id IS NOT NULL
                   AND o.id=(
                       SELECT max(o2.id) FROM telegram_outbox o2
                       WHERE o2.recipient_user_id=o.recipient_user_id
                         AND o2.listing_id=o.listing_id
                         AND o2.status='sent'
                   )",
                [],
            )?;
        }
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS market_jobs_due ON market_jobs(status, priority, next_attempt_at)",
            [],
        )?;
        transaction.execute(
            "CREATE INDEX IF NOT EXISTS market_jobs_dedupe ON market_jobs(dedupe_key, status)",
            [],
        )?;
        if version < 17 {
            // v17: independent pet-adoption searches/cards/marks. Pet data
            // never enters market_observations or market_jobs and survives
            // goods pipeline migrations unchanged.
            transaction.execute(
                "CREATE TABLE IF NOT EXISTS pet_searches (
                    id INTEGER PRIMARY KEY,
                    owner_user_id INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL,
                    expires_at TEXT NOT NULL,
                    profile TEXT NOT NULL,
                    stats_json TEXT NOT NULL DEFAULT '{}',
                    status TEXT NOT NULL DEFAULT 'completed',
                    found INTEGER NOT NULL DEFAULT 0,
                    error TEXT
                )",
                [],
            )?;
            transaction.execute(
                "CREATE INDEX IF NOT EXISTS pet_searches_owner
                 ON pet_searches(owner_user_id, created_at DESC)",
                [],
            )?;
            transaction.execute(
                "CREATE TABLE IF NOT EXISTS pet_cards (
                    id INTEGER PRIMARY KEY,
                    owner_user_id INTEGER NOT NULL DEFAULT 0,
                    olx_id TEXT NOT NULL,
                    url TEXT NOT NULL,
                    title TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    price_type TEXT NOT NULL DEFAULT 'unknown',
                    price_kzt INTEGER,
                    city TEXT,
                    district TEXT,
                    created_at TEXT,
                    bumped_at TEXT,
                    image_url TEXT,
                    photos_json TEXT NOT NULL DEFAULT '[]',
                    attributes_json TEXT NOT NULL DEFAULT '{}',
                    seller_id TEXT,
                    listing_json TEXT NOT NULL,
                    profile_json TEXT NOT NULL,
                    decision TEXT NOT NULL,
                    reasons_json TEXT NOT NULL DEFAULT '[]',
                    first_seen_at TEXT NOT NULL,
                    last_seen_at TEXT NOT NULL,
                    expires_at TEXT NOT NULL,
                    UNIQUE (owner_user_id, olx_id)
                )",
                [],
            )?;
            transaction.execute(
                "CREATE INDEX IF NOT EXISTS pet_cards_owner_expiry
                 ON pet_cards(owner_user_id, expires_at)",
                [],
            )?;
            transaction.execute(
                "CREATE TABLE IF NOT EXISTS pet_search_cards (
                    search_id INTEGER NOT NULL REFERENCES pet_searches(id) ON DELETE CASCADE,
                    card_id INTEGER NOT NULL REFERENCES pet_cards(id) ON DELETE CASCADE,
                    decision TEXT NOT NULL,
                    rank INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (search_id, card_id)
                )",
                [],
            )?;
            transaction.execute(
                "CREATE INDEX IF NOT EXISTS pet_search_cards_order
                 ON pet_search_cards(search_id, decision, rank)",
                [],
            )?;
            transaction.execute(
                "CREATE TABLE IF NOT EXISTS pet_marks (
                    owner_user_id INTEGER NOT NULL,
                    card_id INTEGER NOT NULL REFERENCES pet_cards(id) ON DELETE CASCADE,
                    favorite INTEGER NOT NULL DEFAULT 0,
                    hidden INTEGER NOT NULL DEFAULT 0,
                    updated_at TEXT NOT NULL,
                    PRIMARY KEY (owner_user_id, card_id)
                )",
                [],
            )?;
        }
        if version < 18 {
            migrate_model_profiles(&transaction)?;
        }
        transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        transaction.commit()?;
    }
    Ok(())
}

/// Current UTC timestamp in the format stored in SQLite.
pub fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)
}

/// Marks unfinished runs as interrupted after a crash.
pub fn recover_runs(connection: &mut Connection, keep_id: Option<i64>) -> StorageResult<()> {
    recover_open_runs(connection, keep_id, true)
}

pub(crate) fn recover_scans(
    connection: &mut Connection,
    keep_id: Option<i64>,
) -> StorageResult<()> {
    recover_open_runs(connection, keep_id, false)
}

fn recover_open_runs(
    connection: &mut Connection,
    keep_id: Option<i64>,
    include_watches: bool,
) -> StorageResult<()> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    transaction.execute(
        "UPDATE runs SET status='interrupted',
            collection_error=CASE WHEN collection_finished=0
                THEN coalesce(collection_error, 'Сбор объявлений был прерван.')
                ELSE collection_error END
        WHERE (status='running' OR (?2 AND status='watching')) AND (?1 IS NULL OR id!=?1)",
        params![keep_id, include_watches],
    )?;
    recover_reserved_attempts(&transaction)?;
    transaction.commit()?;
    Ok(())
}

/// Marks attempts left reserved by a crash as ambiguous; they keep counting
/// against the daily budget, matching the original behaviour.
pub fn recover_reserved_attempts(connection: &Connection) -> StorageResult<()> {
    connection.execute(
        "UPDATE attempts SET outcome=CASE WHEN outcome='reserved' THEN 'ambiguous'
            ELSE 'extra_interrupted' END WHERE outcome IN ('reserved','extra_reserved')",
        [],
    )?;
    Ok(())
}

/// Inserts a new run row and returns its id.
pub fn start_run(
    connection: &mut Connection,
    config: &Config,
    owner_user_id: Option<i64>,
) -> StorageResult<i64> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT INTO runs(started_at,status,profile,owner_user_id) VALUES (?, 'running', ?, ?)",
        params![timestamp(), config.to_profile_json(), owner_user_id],
    )?;
    let id = transaction.last_insert_rowid();
    transaction.commit()?;
    Ok(id)
}

/// Content hash of the listing fields that matter for change detection:
/// price, title, description, city, attributes, photos and category.
pub fn listing_content_hash(listing: &Listing) -> String {
    let canonical = serde_json::json!({
        "title": listing.title,
        "price_kzt": listing.price_kzt,
        "city": listing.city,
        "description": listing.description,
        "attributes": listing.attributes,
        "photos": listing.photos,
        "image_url": listing.image_url,
        "category_id": listing.category_id,
    });
    hex::encode(Sha256::digest(canonical.to_string().as_bytes()))
}

/// True when a stored snapshot still describes the freshly fetched listing.
/// Legacy snapshots without `content_hash` fall back to comparing the fields
/// they did store, so upgrading does not re-analyse every known card.
pub fn snapshot_matches_listing(snapshot: &str, listing: &Listing) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(snapshot) else {
        return false;
    };
    if let Some(hash) = value.get("content_hash").and_then(Value::as_str) {
        return hash == listing_content_hash(listing);
    }
    let stored_title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if stored_title != listing.title {
        return false;
    }
    if value.get("price_kzt").and_then(Value::as_i64) != listing.price_kzt {
        return false;
    }
    let stored_city = value.get("city").and_then(Value::as_str);
    if stored_city != listing.city.as_deref() {
        return false;
    }
    let stored_attributes = value.get("attributes").and_then(Value::as_object);
    let current_attributes = serde_json::to_value(&listing.attributes)
        .ok()
        .and_then(|value| value.as_object().cloned());
    if stored_attributes != current_attributes.as_ref() {
        return false;
    }
    let stored_photos: Vec<String> = value
        .get("photos")
        .and_then(Value::as_array)
        .map(|photos| {
            photos
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !stored_photos.is_empty() {
        if stored_photos != listing.photos {
            return false;
        }
    } else if value.get("image_url").and_then(Value::as_str) != listing.image_url.as_deref() {
        return false;
    }
    true
}

fn snapshot_json(listing: &Listing) -> String {
    let market_eligible = listing.market_eligible != Some(false)
        && crate::listing::market_exclusion(&format!("{} {}", listing.title, listing.description))
            .is_none();
    serde_json::json!({
        "url": listing.url,
        "title": listing.title,
        "price_kzt": listing.price_kzt,
        "city": listing.city,
        "published_at": listing.published_at,
        "image_url": listing.image_url,
        "photos": listing.photos,
        "category_id": listing.category_id,
        "description": listing.description,
        "attributes": listing.attributes,
        "seller_id": listing.seller_id,
        "content_hash": listing_content_hash(listing),
        "market_eligible": market_eligible,
    })
    .to_string()
}

/// Upserts the listing and records it in the run. Returns the listing id when
/// this run item is new.
pub fn save_item(
    connection: &mut Connection,
    run_id: i64,
    listing: &Listing,
    reason: Option<&str>,
    payload: Option<&str>,
    result: Option<&str>,
    included: bool,
) -> StorageResult<Option<i64>> {
    save_item_with_market(
        connection, run_id, listing, reason, payload, result, included, None,
    )
}

/// Same as [`save_item`], but also persists the market comparison computed
/// at observation time so the feed does not rebuild the market index for
/// every request.
#[allow(clippy::too_many_arguments)]
pub fn save_item_with_market(
    connection: &mut Connection,
    run_id: i64,
    listing: &Listing,
    reason: Option<&str>,
    payload: Option<&str>,
    result: Option<&str>,
    included: bool,
    market_json: Option<&str>,
) -> StorageResult<Option<i64>> {
    let now = timestamp();
    let snapshot = snapshot_json(listing);
    let identity = olx_id(&listing.url);
    let columns = identity_columns(listing);
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut existing: Option<i64> = None;
    if let Some(identity) = &identity {
        existing = transaction
            .query_row(
                "SELECT id FROM listings WHERE olx_id=? ORDER BY id LIMIT 1",
                [identity],
                |row| row.get(0),
            )
            .optional()?;
    }
    if existing.is_none() {
        existing = transaction
            .query_row(
                "SELECT id FROM listings WHERE url=?",
                [&listing.url],
                |row| row.get(0),
            )
            .optional()?;
    }
    let listing_id = match existing {
        Some(id) => {
            transaction.execute(
                "UPDATE listings SET last_seen=? WHERE id=?",
                params![now, id],
            )?;
            id
        }
        None => {
            transaction.execute(
                "INSERT INTO listings(url,first_seen,last_seen,olx_id) VALUES (?,?,?,?)",
                params![listing.url, now, now, identity],
            )?;
            transaction.last_insert_rowid()
        }
    };
    let analysis_market_hash =
        result.map(|_| crate::market::market_json_analysis_hash(market_json));
    transaction.execute(
        "INSERT INTO run_items(run_id,listing_id,snapshot,reason,result,included,analysis_input,market_json,market_version,result_revision,result_stale,analysis_market_hash,base_model_key,model_key,category,product_type,category_id,specs_json,identity_json,recognition_version)
         VALUES (?,?,?,?,?,?,?,?,?,?,0,?,?,?,?,?,?,?,?,?) ON CONFLICT(run_id,listing_id) DO NOTHING",
        params![
            run_id,
            listing_id,
            &snapshot,
            reason,
            result,
            included,
            payload,
            market_json,
            crate::market::MARKET_VERSION,
            if result.is_some() {
                i64::from(crate::analysis::ANALYSIS_REVISION)
            } else {
                0
            },
            analysis_market_hash,
            columns.base_model_key,
            columns.model_key,
            columns.product_type,
            columns.product_type,
            columns.category_id,
            columns.specs_json,
            columns.identity_json,
            columns.recognition_version
        ],
    )?;
    let inserted = transaction.changes() > 0;
    if inserted {
        transaction.execute(
            "INSERT INTO listing_history(listing_id,run_id,recorded_at,price_kzt,snapshot,result,included,reason)
             VALUES (?,?,?,?,?,?,?,?)",
            params![
                listing_id,
                run_id,
                now,
                listing.price_kzt,
                snapshot,
                result,
                included,
                reason
            ],
        )?;
    }
    transaction.commit()?;
    Ok(inserted.then_some(listing_id))
}

/// State of one listing version inside a run.
#[derive(Debug, Clone)]
pub struct RunItemRecord {
    pub snapshot: String,
    pub reason: Option<String>,
    pub result: Option<String>,
    pub included: bool,
    pub notified: bool,
    pub market_json: Option<String>,
}

/// Finds the stored listing id and its run item state for `listing`.
pub fn existing_run_item(
    connection: &Connection,
    run_id: i64,
    listing: &Listing,
) -> StorageResult<Option<(i64, Option<RunItemRecord>)>> {
    let mut listing_id: Option<i64> = None;
    if let Some(identity) = olx_id(&listing.url) {
        listing_id = connection
            .query_row(
                "SELECT id FROM listings WHERE olx_id=? ORDER BY id LIMIT 1",
                [identity],
                |row| row.get(0),
            )
            .optional()?;
    }
    if listing_id.is_none() {
        listing_id = connection
            .query_row(
                "SELECT id FROM listings WHERE url=?",
                [&listing.url],
                |row| row.get(0),
            )
            .optional()?;
    }
    let Some(listing_id) = listing_id else {
        return Ok(None);
    };
    let record = connection
        .query_row(
            "SELECT snapshot, reason, result, included, notified, market_json
             FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| {
                Ok(RunItemRecord {
                    snapshot: row.get(0)?,
                    reason: row.get(1)?,
                    result: row.get(2)?,
                    included: row.get::<_, i64>(3)? != 0,
                    notified: row.get::<_, i64>(4)? != 0,
                    market_json: row.get(5)?,
                })
            },
        )
        .optional()?;
    Ok(Some((listing_id, record)))
}

/// Replaces a changed listing version in a run, resetting analysis state
/// and the notification flag, and appends the new version to price history.
#[allow(clippy::too_many_arguments)]
pub fn replace_run_item_snapshot(
    connection: &mut Connection,
    run_id: i64,
    listing_id: i64,
    snapshot: &str,
    reason: Option<&str>,
    result: Option<&str>,
    payload: Option<&str>,
    included: bool,
) -> StorageResult<()> {
    replace_run_item_snapshot_with_market(
        connection, run_id, listing_id, snapshot, reason, result, payload, included, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn replace_run_item_snapshot_with_market(
    connection: &mut Connection,
    run_id: i64,
    listing_id: i64,
    snapshot: &str,
    reason: Option<&str>,
    result: Option<&str>,
    payload: Option<&str>,
    included: bool,
    market_json: Option<&str>,
) -> StorageResult<()> {
    let now = timestamp();
    let price = serde_json::from_str::<Value>(snapshot)
        .ok()
        .and_then(|value| value.get("price_kzt").and_then(Value::as_i64));
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let analysis_market_hash =
        result.map(|_| crate::market::market_json_analysis_hash(market_json));
    let columns = snapshot_identity_columns(snapshot);
    transaction.execute(
        "UPDATE run_items SET snapshot=?, reason=?, result=?, included=?, analysis_input=?,
            market_json=?, market_version=?, notified=0,
            result_revision=CASE WHEN ? IS NOT NULL THEN ? ELSE 0 END,
            result_stale=0,
            analysis_market_hash=?,
            base_model_key=?, model_key=?, category=?, product_type=?, category_id=?,
            specs_json=?, identity_json=?, recognition_version=?
         WHERE run_id=? AND listing_id=?",
        params![
            snapshot,
            reason,
            result,
            included,
            payload,
            market_json,
            crate::market::MARKET_VERSION,
            result,
            i64::from(crate::analysis::ANALYSIS_REVISION),
            analysis_market_hash,
            columns.base_model_key,
            columns.model_key,
            columns.product_type,
            columns.product_type,
            columns.category_id,
            columns.specs_json,
            columns.identity_json,
            columns.recognition_version,
            run_id,
            listing_id
        ],
    )?;
    transaction.execute(
        "INSERT INTO listing_history(listing_id,run_id,recorded_at,price_kzt,snapshot,result,included,reason)
         VALUES (?,?,?,?,?,?,?,?)",
        params![
            listing_id, run_id, now, price, snapshot, result, included, reason
        ],
    )?;
    transaction.execute(
        "UPDATE listings SET last_seen=? WHERE id=?",
        params![now, listing_id],
    )?;
    transaction.commit()?;
    Ok(())
}

/// Replaces a changed listing version, building the snapshot from `listing`.
#[allow(clippy::too_many_arguments)]
pub fn replace_run_item_listing(
    connection: &mut Connection,
    run_id: i64,
    listing_id: i64,
    listing: &Listing,
    reason: Option<&str>,
    result: Option<&str>,
    payload: Option<&str>,
    included: bool,
) -> StorageResult<()> {
    replace_run_item_listing_with_market(
        connection, run_id, listing_id, listing, reason, result, payload, included, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn replace_run_item_listing_with_market(
    connection: &mut Connection,
    run_id: i64,
    listing_id: i64,
    listing: &Listing,
    reason: Option<&str>,
    result: Option<&str>,
    payload: Option<&str>,
    included: bool,
    market_json: Option<&str>,
) -> StorageResult<()> {
    let snapshot = snapshot_json(listing);
    replace_run_item_snapshot_with_market(
        connection,
        run_id,
        listing_id,
        &snapshot,
        reason,
        result,
        payload,
        included,
        market_json,
    )
}

/// Updates the last stored history version of a run item with its result.
pub fn sync_history_result(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    result: Option<&str>,
    included: bool,
) -> StorageResult<()> {
    let snapshot: Option<String> = connection
        .query_row(
            "SELECT snapshot FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(snapshot) = snapshot else {
        return Ok(());
    };
    connection.execute(
        "UPDATE listing_history SET result=?, included=?
         WHERE id=(
             SELECT id FROM listing_history
             WHERE listing_id=? AND run_id=? AND snapshot=?
             ORDER BY id DESC LIMIT 1
         )",
        params![result, included, listing_id, run_id, snapshot],
    )?;
    Ok(())
}

/// One stored version of a listing: price and analysis state at that time.
#[derive(Debug, Clone, Serialize)]
pub struct PricePoint {
    pub recorded_at: String,
    pub price_kzt: Option<i64>,
    pub reason: Option<String>,
    pub included: bool,
}

/// Price and version history of one listing, oldest first. Telegram
/// callers pass the owner so shared listing ids never leak another
/// user's observation dates, prices and reasons.
pub struct ListingMarketTarget {
    pub run_id: i64,
    pub snapshot: String,
    pub profile: String,
}

/// Latest visible run item for a listing, used by the manual market refresh
/// endpoint. Owner scoping prevents probing another user's listing ids.
pub fn listing_row_for(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<Option<ListingRow>> {
    let mut statement = connection.prepare(
        "SELECT i.listing_id, i.run_id, i.snapshot, i.result, i.reason, i.included, 0,
                i.market_json, i.result_revision, i.result_stale, i.analysis_market_hash
         FROM run_items i WHERE i.run_id=? AND i.listing_id=?",
    )?;
    let mut rows = statement.query(params![run_id, listing_id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    Ok(Some(listing_row_from(row)?))
}

pub fn listing_market_target(
    connection: &Connection,
    listing_id: i64,
    run_id: Option<i64>,
    owner: Option<i64>,
) -> StorageResult<Option<ListingMarketTarget>> {
    Ok(connection
        .query_row(
            "SELECT i.run_id, i.snapshot, r.profile
             FROM run_items i JOIN runs r ON r.id=i.run_id
             WHERE i.listing_id=? AND (? IS NULL OR i.run_id=?)
               AND (? IS NULL OR r.owner_user_id=?)
             ORDER BY i.run_id DESC LIMIT 1",
            params![listing_id, run_id, run_id, owner, owner],
            |row| {
                Ok(ListingMarketTarget {
                    run_id: row.get(0)?,
                    snapshot: row.get(1)?,
                    profile: row.get(2)?,
                })
            },
        )
        .optional()?)
}

pub fn listing_price_history(
    connection: &Connection,
    listing_id: i64,
    owner: Option<i64>,
) -> StorageResult<Vec<PricePoint>> {
    let mut statement = connection.prepare(
        "SELECT h.recorded_at, h.price_kzt, h.reason, h.included
         FROM listing_history h
         JOIN runs r ON r.id=h.run_id
         WHERE h.listing_id=? AND (? IS NULL OR r.owner_user_id=?)
         ORDER BY h.id",
    )?;
    let points = statement
        .query_map(params![listing_id, owner, owner], |row| {
            Ok(PricePoint {
                recorded_at: row.get(0)?,
                price_kzt: row.get(1)?,
                reason: row.get(2)?,
                included: row.get::<_, i64>(3)? != 0,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(points)
}

/// True when the listing appears in a run of `owner` (or at all locally).
pub fn listing_visible_to(
    connection: &Connection,
    listing_id: i64,
    owner: Option<i64>,
) -> StorageResult<bool> {
    match owner {
        Some(owner) => Ok(connection
            .query_row(
                "SELECT 1 FROM listings l
                 JOIN run_items i ON i.listing_id=l.id
                 JOIN runs r ON r.id=i.run_id
                 WHERE l.id=? AND r.owner_user_id=? LIMIT 1",
                params![listing_id, owner],
                |_| Ok(()),
            )
            .optional()?
            .is_some()),
        None => Ok(connection
            .query_row(
                "SELECT 1 FROM listings WHERE id=?",
                [listing_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some()),
    }
}

/// Saved background watch: one active watch per workspace owner.
#[derive(Debug, Clone, Serialize)]
pub struct WatchRow {
    pub owner_user_id: i64,
    pub run_id: Option<i64>,
    pub profile: String,
    pub interval_seconds: i64,
    pub active: bool,
    pub use_ai: bool,
    pub last_cycle_at: Option<String>,
    pub last_success_at: Option<String>,
    pub next_cycle_at: Option<String>,
    /// `running`, `completed`, `partial`, `rate_limited`, `stopped`,
    /// `access_revoked` or `error`.
    pub last_status: String,
    pub last_error: Option<String>,
}

fn watch_from_row(row: &Row<'_>) -> rusqlite::Result<WatchRow> {
    Ok(WatchRow {
        owner_user_id: row.get(0)?,
        run_id: row.get(1)?,
        profile: row.get(2)?,
        interval_seconds: row.get(3)?,
        active: row.get::<_, i64>(4)? != 0,
        last_cycle_at: row.get(5)?,
        next_cycle_at: row.get(6)?,
        last_error: row.get(7)?,
        use_ai: row.get::<_, i64>(8)? != 0,
        last_success_at: row.get(9)?,
        last_status: row.get(10)?,
    })
}

const WATCH_SELECT: &str = "SELECT owner_user_id, run_id, profile, interval_seconds, active,
        last_cycle_at, next_cycle_at, last_error, use_ai, last_success_at, last_status
 FROM watches ";

/// Creates or reactivates the watch row for one owner. Existing schedule
/// fields (`next_cycle_at`, `last_success_at`) are kept when a saved watch
/// is restored after a restart.
#[allow(clippy::too_many_arguments)]
pub fn save_watch(
    connection: &Connection,
    owner_key: i64,
    run_id: Option<i64>,
    profile: &str,
    interval_seconds: u64,
    use_ai: bool,
) -> StorageResult<()> {
    let now = timestamp();
    connection.execute(
        "INSERT INTO watches(owner_user_id,run_id,profile,interval_seconds,active,use_ai,last_cycle_at,last_success_at,next_cycle_at,last_error,last_status,created_at,updated_at)
         VALUES (?,?,?,?,1,?,NULL,NULL,NULL,NULL,'running',?,?)
         ON CONFLICT(owner_user_id) DO UPDATE SET run_id=excluded.run_id, profile=excluded.profile,
            interval_seconds=excluded.interval_seconds, active=1, use_ai=excluded.use_ai,
            last_error=NULL, last_status='running', updated_at=excluded.updated_at",
        params![
            owner_key,
            run_id,
            profile,
            interval_seconds as i64,
            i64::from(use_ai),
            now,
            now
        ],
    )?;
    Ok(())
}

/// Records one finished watch cycle: last run time, last successful time,
/// next check, error and status (`completed`, `partial`, `rate_limited`).
#[allow(clippy::too_many_arguments)]
pub fn update_watch_cycle(
    connection: &Connection,
    owner_key: i64,
    run_id: Option<i64>,
    last_cycle_at: &str,
    last_success_at: Option<&str>,
    next_cycle_at: Option<&str>,
    last_error: Option<&str>,
    last_status: &str,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE watches SET run_id=?, last_cycle_at=?, last_success_at=COALESCE(?, last_success_at),
            next_cycle_at=?, last_error=?, last_status=?, updated_at=?
         WHERE owner_user_id=?",
        params![
            run_id,
            last_cycle_at,
            last_success_at,
            next_cycle_at,
            last_error,
            last_status,
            timestamp(),
            owner_key
        ],
    )?;
    Ok(())
}

/// Stops a saved watch (manual stop, revoked access or fatal error).
pub fn set_watch_inactive(
    connection: &Connection,
    owner_key: i64,
    status: &str,
    error: Option<&str>,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE watches SET active=0, next_cycle_at=NULL, last_status=?,
            last_error=COALESCE(?, last_error), updated_at=? WHERE owner_user_id=?",
        params![status, error, timestamp(), owner_key],
    )?;
    Ok(())
}

pub fn watch_for(connection: &Connection, owner_key: i64) -> StorageResult<Option<WatchRow>> {
    Ok(connection
        .query_row(
            &format!("{WATCH_SELECT} WHERE owner_user_id=?"),
            [owner_key],
            watch_from_row,
        )
        .optional()?)
}

pub fn active_watches(connection: &Connection) -> StorageResult<Vec<WatchRow>> {
    let mut statement = connection.prepare(&format!(
        "{WATCH_SELECT} WHERE active=1 ORDER BY owner_user_id"
    ))?;
    let rows = statement
        .query_map([], watch_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Watches that should run at server startup: active ones and watches that
/// were deactivated only because SQLite was temporarily busy/locked. Access
/// and saved profile/settings are re-checked by the caller before spawning.
pub fn watches_to_restore(connection: &Connection) -> StorageResult<Vec<WatchRow>> {
    let mut statement = connection.prepare(&format!(
        "{WATCH_SELECT}
         WHERE active=1 OR (
             active=0 AND last_status IN ('error', 'retrying')
             AND (
                 lower(COALESCE(last_error, '')) LIKE '%database is locked%'
                 OR lower(COALESCE(last_error, '')) LIKE '%database table is locked%'
                 OR lower(COALESCE(last_error, '')) LIKE '%sqlite_busy%'
                 OR lower(COALESCE(last_error, '')) LIKE '%sqlite_locked%'
             )
         )
         ORDER BY owner_user_id"
    ))?;
    let rows = statement
        .query_map([], watch_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Latest watch row stopped/failing because of an error, for health checks.
pub fn watch_problem(connection: &Connection) -> StorageResult<Option<WatchRow>> {
    Ok(connection
        .query_row(
            &format!(
                "{WATCH_SELECT}
                 WHERE (active=1 AND last_status IN ('error', 'retrying'))
                    OR (active=0 AND last_status='error')
                 ORDER BY updated_at DESC LIMIT 1"
            ),
            [],
            watch_from_row,
        )
        .optional()?)
}

pub fn recent_watches(connection: &Connection) -> StorageResult<Vec<WatchRow>> {
    let mut statement = connection.prepare(&format!(
        "{WATCH_SELECT} ORDER BY active DESC, updated_at DESC LIMIT 50"
    ))?;
    let rows = statement
        .query_map([], watch_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// A budget of zero is unlimited. Still record the call but skip counting
/// all of the owner's requests for the day when no ceiling is enforced.
fn reserve_model_call(
    connection: &mut Connection,
    run_id: i64,
    listing_id: Option<i64>,
    cache_key: &str,
    per_day: u32,
) -> StorageResult<Option<i64>> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let now = Utc::now();
    if per_day != 0 {
        let day = now.date_naive();
        let today = day.to_string();
        let tomorrow = (day + chrono::Duration::days(1)).to_string();
        if daily_attempt_count(&transaction, run_id, &today, &tomorrow)? >= i64::from(per_day) {
            return Ok(None);
        }
    }
    let outcome = if listing_id.is_some() {
        "reserved"
    } else {
        "extra_reserved"
    };
    transaction.execute(
        "INSERT INTO attempts(run_id,cache_key,started_at,outcome) VALUES (?,?,?,?)",
        params![
            run_id,
            cache_key,
            now.to_rfc3339_opts(SecondsFormat::Micros, false),
            outcome
        ],
    )?;
    let id = transaction.last_insert_rowid();
    if let Some(listing_id) = listing_id {
        transaction.execute(
            "UPDATE run_items SET reason='retry_requires_confirmation' WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
        )?;
    }
    transaction.commit()?;
    Ok(Some(id))
}

pub fn reserve_attempt(
    connection: &mut Connection,
    run_id: i64,
    listing_id: i64,
    cache_key: &str,
    per_day: u32,
) -> StorageResult<Option<i64>> {
    reserve_model_call(connection, run_id, Some(listing_id), cache_key, per_day)
}

pub fn reserve_extra_attempt(
    connection: &mut Connection,
    run_id: i64,
    cache_key: &str,
    per_day: u32,
) -> StorageResult<Option<i64>> {
    reserve_model_call(connection, run_id, None, cache_key, per_day)
}

fn daily_attempt_count(
    connection: &Connection,
    run_id: i64,
    today: &str,
    tomorrow: &str,
) -> StorageResult<i64> {
    Ok(connection.query_row(
        "SELECT count(*) FROM attempts a JOIN runs r ON r.id=a.run_id
         WHERE a.started_at>=? AND a.started_at<? AND r.owner_user_id IS (
             SELECT owner_user_id FROM runs WHERE id=?
         )",
        params![today, tomorrow, run_id],
        |row| row.get(0),
    )?)
}

/// A fallback or text retry has its own timing and its own reservation.
pub struct ExtraAttempt {
    pub id: i64,
    pub outcome: &'static str,
    pub answered_model: Option<String>,
    pub duration_ms: i64,
}

/// One run with aggregate counters, shaped exactly like the frontend expects.
#[derive(Debug, Clone, Serialize)]
pub struct RunSummary {
    pub id: i64,
    pub started_at: String,
    pub status: String,
    pub profile: Value,
    pub saved: i64,
    pub analyzed: i64,
    pub pending: i64,
    pub included: i64,
    pub needs_retry: i64,
    pub stale: i64,
    pub collection_finished: bool,
    pub collection_error: Option<String>,
    pub analysis_error: Option<String>,
    pub analysis_retry_at: Option<String>,
    pub stats: Option<Value>,
}

fn run_summary_from_row(row: &Row<'_>) -> rusqlite::Result<RunSummary> {
    let profile: String = row.get(3)?;
    let profile: Value = serde_json::from_str(&profile).unwrap_or(Value::Null);
    let reduced = serde_json::json!({
        "query": profile.get("query").cloned().unwrap_or(Value::Null),
        "city": profile.get("city").cloned().unwrap_or(Value::Null),
        "min_price_kzt": profile.get("min_price_kzt").cloned().unwrap_or(Value::Null),
        "max_price_kzt": profile.get("max_price_kzt").cloned().unwrap_or(Value::Null),
        "category_id": profile.get("category_id").cloned().unwrap_or(Value::Null),
        "min_score": profile.get("min_score").cloned().unwrap_or(Value::Null),
    });
    Ok(RunSummary {
        id: row.get(0)?,
        started_at: row.get(1)?,
        status: row.get(2)?,
        profile: reduced,
        collection_finished: row.get::<_, i64>(4)? != 0,
        collection_error: row.get(5)?,
        analysis_error: row.get(6)?,
        analysis_retry_at: row.get(7)?,
        saved: row.get(8)?,
        analyzed: row.get(9)?,
        pending: row.get(10)?,
        included: row.get(11)?,
        needs_retry: row.get(12)?,
        stale: row.get(13)?,
        stats: row
            .get::<_, Option<String>>(14)?
            .and_then(|text| serde_json::from_str(&text).ok()),
    })
}

fn summary_select() -> String {
    format!(
        "
    SELECT r.id, r.started_at, r.status, r.profile,
        r.collection_finished, r.collection_error, r.analysis_error, r.analysis_retry_at,
        count(i.listing_id) AS saved, count(i.result) AS analyzed,
        count(i.analysis_input) AS pending,
        coalesce(sum(CASE WHEN i.result_stale=0 THEN i.included ELSE 0 END), 0) AS included,
        count(CASE WHEN i.analysis_input IS NOT NULL
            AND i.reason='retry_requires_confirmation' THEN 1 END) AS needs_retry,
        count(CASE WHEN i.result IS NOT NULL
            AND (i.result_stale=1 OR i.result_revision < {}) THEN 1 END) AS stale,
        r.stats_json
    FROM (SELECT * FROM runs ",
        crate::analysis::ANALYSIS_REVISION
    )
}

/// Returns run summaries, newest first. `run_id` narrows the result to one
/// run; when `owner` is set only that user's runs are visible.
pub fn run_summaries(
    connection: &Connection,
    run_id: Option<i64>,
    limit: i64,
    owner: Option<i64>,
) -> StorageResult<Vec<RunSummary>> {
    let mut conditions: Vec<&str> = Vec::new();
    let mut params: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(id) = run_id {
        conditions.push("id=?");
        params.push(id.into());
    }
    conditions.push("(?=0 OR owner_user_id=?)");
    params.push(i64::from(owner.is_some()).into());
    params.push(owner.unwrap_or(0).into());
    params.push(limit.into());
    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {} ", conditions.join(" AND "))
    };
    let sql = format!(
        "{}{where_clause}ORDER BY id DESC LIMIT ?) r
        LEFT JOIN run_items i ON i.run_id=r.id
        GROUP BY r.id ORDER BY r.id DESC",
        summary_select()
    );
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(params), run_summary_from_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Stored run row used to resume analysis.
#[derive(Debug, Clone)]
pub struct RunRow {
    pub id: i64,
    pub status: String,
    pub profile: String,
    pub analysis_retry_at: Option<String>,
    pub collection_error: Option<String>,
    pub owner_user_id: Option<i64>,
}

pub fn find_run(connection: &Connection, run_id: i64) -> StorageResult<Option<RunRow>> {
    Ok(connection
        .query_row(
            "SELECT id, status, profile, analysis_retry_at, collection_error, owner_user_id FROM runs WHERE id=?",
            [run_id],
            |row| {
                Ok(RunRow {
                    id: row.get(0)?,
                    status: row.get(1)?,
                    profile: row.get(2)?,
                    analysis_retry_at: row.get(3)?,
                    collection_error: row.get(4)?,
                    owner_user_id: row.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Listing ids of a run that still have a prepared model payload.
pub fn pending_listing_ids(connection: &Connection, run_id: i64) -> StorageResult<Vec<i64>> {
    let mut statement = connection.prepare(
        "SELECT listing_id FROM run_items WHERE run_id=? AND analysis_input IS NOT NULL
         ORDER BY CASE
             WHEN result IS NULL THEN 0
             WHEN result_stale=1 OR result_revision<? THEN 1
             ELSE 2
         END,
         rowid",
    )?;
    let rows = statement
        .query_map(
            params![run_id, i64::from(crate::analysis::ANALYSIS_REVISION)],
            |row| row.get(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Pending cards paused only by temporary provider limits (not the ones
/// waiting for explicit manual retry). Used by watch cycles to resume the
/// saved queue even when the card is no longer on the first feed pages.
pub fn pending_retry_listing_ids(connection: &Connection, run_id: i64) -> StorageResult<Vec<i64>> {
    let mut statement = connection.prepare(
        "SELECT listing_id FROM run_items
         WHERE run_id=? AND analysis_input IS NOT NULL
           AND (result IS NULL OR result_stale=1)
           AND reason='analysis_pending'
         ORDER BY rowid",
    )?;
    let rows = statement
        .query_map([run_id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Distinct OLX ids that already have a saved analysis.
pub fn known_olx_ids(
    connection: &Connection,
    owner_user_id: Option<i64>,
) -> StorageResult<std::collections::HashSet<String>> {
    let mut statement = connection.prepare(
        "SELECT DISTINCT l.olx_id FROM listings l JOIN run_items i ON i.listing_id=l.id
         JOIN runs r ON r.id=i.run_id
         WHERE r.owner_user_id IS ? AND i.result IS NOT NULL AND l.olx_id IS NOT NULL",
    )?;
    let rows = statement
        .query_map([owner_user_id], |row| row.get::<_, String>(0))?
        .collect::<Result<std::collections::HashSet<_>, _>>()?;
    Ok(rows)
}

pub fn cached_analysis(connection: &Connection, cache_key: &str) -> StorageResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT result FROM analyses WHERE cache_key=?",
            [cache_key],
            |row| row.get(0),
        )
        .optional()?)
}

/// Attempts already spent for one cache key, split into total and legacy failures.
pub fn attempt_counts(connection: &Connection, cache_key: &str) -> StorageResult<(i64, i64)> {
    Ok(connection.query_row(
        "SELECT count(*) AS total, count(CASE WHEN outcome='failed' THEN 1 END) AS legacy
         FROM attempts WHERE cache_key=? AND outcome IN ('reserved','ambiguous','invalid_response','failed')",
        [cache_key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

pub fn analysis_input(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT analysis_input FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten())
}

fn current_market_hash(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<String> {
    let market_json: Option<String> = connection
        .query_row(
            "SELECT market_json FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(crate::market::market_json_analysis_hash(
        market_json.as_deref(),
    ))
}

fn current_snapshot_hash(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<String> {
    let snapshot: String = connection
        .query_row(
            "SELECT snapshot FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or_default();
    Ok(hex::encode(Sha256::digest(snapshot.as_bytes())))
}

/// Snapshot and persisted market assessment of one run item, used right
/// before a model request so both listing version and market facts are
/// captured exactly as sent to the model.
pub fn run_item_payload_state(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<Option<(String, Option<String>)>> {
    Ok(connection
        .query_row(
            "SELECT snapshot, market_json FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub fn set_analysis_input(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    payload: &str,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE run_items SET analysis_input=? WHERE run_id=? AND listing_id=?",
        params![payload, run_id, listing_id],
    )?;
    Ok(())
}

/// Updates one run item after a model attempt. A failed retry NEVER erases
/// an earlier result: stale conclusions remain visible until a fresh
/// successful analysis arrives. Returns true when the answer matched the
/// listing version and market facts it was requested for.
#[allow(clippy::too_many_arguments)]
pub fn set_item(
    connection: &mut Connection,
    run_id: i64,
    listing_id: i64,
    reason: Option<&str>,
    result: Option<&str>,
    included: bool,
    keep_payload: bool,
    expected_market_hash: &str,
    expected_snapshot_hash: &str,
) -> StorageResult<bool> {
    if let Some(result) = result {
        let market_hash = current_market_hash(connection, run_id, listing_id)?;
        let snapshot_hash = current_snapshot_hash(connection, run_id, listing_id)?;
        let fresh = market_hash == expected_market_hash && snapshot_hash == expected_snapshot_hash;
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if fresh {
            transaction.execute(
                "UPDATE run_items SET reason=?, result=?, included=?,
                    result_revision=?, result_stale=0, analysis_market_hash=?,
                    analysis_input=CASE WHEN ? THEN analysis_input END
                 WHERE run_id=? AND listing_id=?",
                params![
                    reason,
                    result,
                    included,
                    crate::analysis::ANALYSIS_REVISION as i64,
                    market_hash,
                    keep_payload,
                    run_id,
                    listing_id
                ],
            )?;
            sync_history_result(&transaction, run_id, listing_id, Some(result), included)?;
            transaction.commit()?;
            return Ok(true);
        }
        transaction.execute(
            "UPDATE run_items SET reason='analysis_pending', result=?, included=0,
                result_revision=?, result_stale=1, analysis_market_hash=?
             WHERE run_id=? AND listing_id=?",
            params![
                result,
                crate::analysis::ANALYSIS_REVISION as i64,
                expected_market_hash,
                run_id,
                listing_id
            ],
        )?;
        sync_history_result(&transaction, run_id, listing_id, Some(result), false)?;
        transaction.commit()?;
        return Ok(false);
    }
    connection.execute(
        "UPDATE run_items SET reason=?,
            analysis_input=CASE WHEN ? THEN analysis_input END
         WHERE run_id=? AND listing_id=?",
        params![reason, keep_payload, run_id, listing_id],
    )?;
    Ok(false)
}

/// Stores the outcome of an attempt and the optional valid analysis atomically.
/// On failure the previous result, inclusion and market hash are preserved.
/// Returns true only for a fresh successful result whose listing snapshot and
/// market fingerprint still match the facts sent to the model.
#[allow(clippy::too_many_arguments)]
pub fn finish_attempt(
    connection: &mut Connection,
    attempt_id: i64,
    extras: &[ExtraAttempt],
    outcome: &str,
    cache_key: &str,
    result: Option<&str>,
    run_id: i64,
    listing_id: i64,
    reason: Option<&str>,
    included: bool,
    keep_payload: bool,
    message: Option<&str>,
    retry_time: Option<&str>,
    answered_model: Option<&str>,
    fallback_reason: Option<&str>,
    duration_ms: i64,
    expected_market_hash: &str,
    expected_snapshot_hash: &str,
) -> StorageResult<bool> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    transaction.execute(
        "UPDATE attempts SET outcome=?, answered_model=?, fallback_reason=?, duration_ms=? WHERE id=?",
        params![outcome, answered_model, fallback_reason, duration_ms, attempt_id],
    )?;
    for extra in extras {
        transaction.execute(
            "UPDATE attempts SET outcome=?, answered_model=?, duration_ms=? WHERE id=? AND run_id=?",
            params![extra.outcome, extra.answered_model, extra.duration_ms, extra.id, run_id],
        )?;
    }
    let mut fresh_result = false;
    if let Some(result) = result {
        transaction.execute(
            "INSERT INTO analyses VALUES(?,?) ON CONFLICT DO NOTHING",
            params![cache_key, result],
        )?;
        let market_hash = current_market_hash(&transaction, run_id, listing_id)?;
        let snapshot_hash = current_snapshot_hash(&transaction, run_id, listing_id)?;
        let fresh = market_hash == expected_market_hash && snapshot_hash == expected_snapshot_hash;
        fresh_result = fresh;
        if fresh {
            transaction.execute(
                "UPDATE run_items SET reason=?, result=?, included=?,
                    result_revision=?, result_stale=0, analysis_market_hash=?,
                    analysis_input=CASE WHEN ? THEN analysis_input END
                 WHERE run_id=? AND listing_id=?",
                params![
                    reason,
                    result,
                    included,
                    crate::analysis::ANALYSIS_REVISION as i64,
                    market_hash,
                    keep_payload,
                    run_id,
                    listing_id
                ],
            )?;
            sync_history_result(&transaction, run_id, listing_id, Some(result), included)?;
        } else {
            // The market or listing changed while the model was working.
            // Keep the answer only as stale history, never as a recommendation
            // or notification, and mark the card for a fresh reanalysis.
            transaction.execute(
                "UPDATE run_items SET reason='analysis_pending', result=?, included=0,
                    result_revision=?, result_stale=1, analysis_market_hash=?
                 WHERE run_id=? AND listing_id=?",
                params![
                    result,
                    crate::analysis::ANALYSIS_REVISION as i64,
                    expected_market_hash,
                    run_id,
                    listing_id
                ],
            )?;
            sync_history_result(&transaction, run_id, listing_id, Some(result), false)?;
        }
    } else {
        transaction.execute(
            "UPDATE run_items SET reason=?,
                analysis_input=CASE WHEN ? THEN analysis_input END
             WHERE run_id=? AND listing_id=?",
            params![reason, keep_payload, run_id, listing_id],
        )?;
    }
    if let Some(message) = message {
        transaction.execute(
            "UPDATE runs SET analysis_error=?, analysis_retry_at=? WHERE id=?",
            params![message, retry_time, run_id],
        )?;
    }
    transaction.commit()?;
    Ok(fresh_result)
}

/// Inserts a standalone attempt record (used for the fallback model call).
pub fn record_attempt(
    connection: &Connection,
    run_id: i64,
    cache_key: &str,
    outcome: &str,
    answered_model: Option<&str>,
    fallback_reason: Option<&str>,
) -> StorageResult<()> {
    connection.execute(
        "INSERT INTO attempts(run_id,cache_key,started_at,outcome,answered_model,fallback_reason)
         VALUES (?,?,?, ?,?,?)",
        params![
            run_id,
            cache_key,
            Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false),
            outcome,
            answered_model,
            fallback_reason
        ],
    )?;
    Ok(())
}

pub fn update_run_status(
    connection: &Connection,
    run_id: i64,
    status: &str,
    analysis_error: Option<&str>,
    analysis_retry_at: Option<&str>,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE runs SET status=?, analysis_error=?, analysis_retry_at=? WHERE id=?",
        params![status, analysis_error, analysis_retry_at, run_id],
    )?;
    Ok(())
}

/// Switches a kept-open run into watching without erasing analysis errors
/// or the retry timestamp recorded by the last cycle.
pub fn set_run_watching(connection: &Connection, run_id: i64) -> StorageResult<()> {
    connection.execute("UPDATE runs SET status='watching' WHERE id=?", [run_id])?;
    Ok(())
}

pub fn set_collection_state(
    connection: &Connection,
    run_id: i64,
    finished: bool,
    error: Option<&str>,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE runs SET collection_finished=?, collection_error=? WHERE id=?",
        params![finished, error, run_id],
    )?;
    Ok(())
}

/// Persists measured pipeline metrics for the history view.
pub fn save_run_stats(connection: &Connection, run_id: i64, stats: &str) -> StorageResult<()> {
    connection.execute(
        "UPDATE runs SET stats_json=? WHERE id=?",
        params![stats, run_id],
    )?;
    Ok(())
}

pub fn reset_run_for_resume(connection: &Connection, run_id: i64) -> StorageResult<()> {
    connection.execute(
        "UPDATE runs SET status='running', collection_error=NULL, analysis_error=NULL,
            analysis_retry_at=NULL WHERE id=?",
        [run_id],
    )?;
    Ok(())
}

/// Counters used when finalizing a run.
pub fn finalize_counters(connection: &Connection, run_id: i64) -> StorageResult<(i64, i64)> {
    Ok(connection.query_row(
        "SELECT count(analysis_input), count(CASE WHEN reason='retry_limit' THEN 1 END)
         FROM run_items WHERE run_id=?",
        [run_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

pub fn setup_completed(connection: &Connection) -> StorageResult<bool> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM app_settings WHERE key='setup_completed'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

pub fn mark_setup_completed(connection: &Connection) -> StorageResult<()> {
    connection.execute(
        "INSERT OR REPLACE INTO app_settings VALUES('setup_completed', '1')",
        [],
    )?;
    Ok(())
}

/// One saved run item as returned to the UI.
#[derive(Debug, Clone, Serialize)]
pub struct ListingRow {
    pub id: i64,
    pub run_id: i64,
    pub listing: Value,
    pub analysis: Option<Value>,
    pub reason: Option<String>,
    pub included: bool,
    pub favorite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market: Option<crate::market::MarketAssessment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_drop_percent: Option<i64>,
    pub is_new: bool,
    pub analysis_stale: bool,
}

/// Ordering options for the listing feed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ListingSort {
    #[default]
    Newest,
    Score,
    PriceAsc,
    PriceDesc,
    Recent,
    Discount,
}

impl ListingSort {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "newest" => Self::Newest,
            "score" => Self::Score,
            "price" => Self::PriceAsc,
            "price_desc" => Self::PriceDesc,
            "recent" => Self::Recent,
            "discount" => Self::Discount,
            _ => return None,
        })
    }

    fn order_by(self) -> &'static str {
        match self {
            Self::Newest => "i.listing_id DESC",
            Self::Score => {
                "(i.result IS NULL OR i.result_stale=1) ASC, json_extract(i.result, '$.score') DESC, i.listing_id DESC"
            }
            Self::PriceAsc => {
                "(json_extract(i.snapshot, '$.price_kzt') IS NULL) ASC, json_extract(i.snapshot, '$.price_kzt') ASC, i.listing_id DESC"
            }
            Self::PriceDesc => {
                "(json_extract(i.snapshot, '$.price_kzt') IS NULL) ASC, json_extract(i.snapshot, '$.price_kzt') DESC, i.listing_id DESC"
            }
            Self::Recent => {
                "(json_extract(i.snapshot, '$.published_at') IS NULL) ASC, json_extract(i.snapshot, '$.published_at') DESC, i.listing_id DESC"
            }
            Self::Discount => {
                "(COALESCE(json_extract(i.market_json, '$.status'), '') != 'ok' OR (json_extract(i.market_json, '$.expires_at') IS NOT NULL AND json_extract(i.market_json, '$.expires_at') <= ?12)) ASC, (CASE WHEN COALESCE(json_extract(i.market_json, '$.status'), '')='ok' AND COALESCE(json_extract(i.market_json, '$.stats.median'), 0)>0 AND COALESCE(json_extract(i.snapshot, '$.price_kzt'), 0)>0 THEN (100.0 * (json_extract(i.market_json, '$.stats.median') - json_extract(i.snapshot, '$.price_kzt')) / json_extract(i.market_json, '$.stats.median')) ELSE -1000.0 END) DESC, i.listing_id DESC"
            }
        }
    }
}

/// One page request for the listing feed.
#[derive(Debug, Clone)]
pub struct ListingQuery {
    pub run_id: Option<i64>,
    pub favorites: bool,
    pub included_only: bool,
    pub limit: i64,
    pub offset: i64,
    pub sort: ListingSort,
    pub owner_user_id: Option<i64>,
    pub title: Option<String>,
    pub min_price_kzt: Option<i64>,
    pub max_price_kzt: Option<i64>,
    pub clarify_only: bool,
    pub only_new: bool,
    pub price_drop: bool,
    pub condition: Option<String>,
    pub min_score: Option<u8>,
    pub has_median: bool,
    pub min_discount_percent: Option<f64>,
}

impl Default for ListingQuery {
    fn default() -> Self {
        Self {
            run_id: None,
            favorites: false,
            included_only: false,
            limit: 200,
            offset: 0,
            sort: ListingSort::default(),
            owner_user_id: None,
            title: None,
            min_price_kzt: None,
            max_price_kzt: None,
            clarify_only: false,
            only_new: false,
            price_drop: false,
            condition: None,
            min_score: None,
            has_median: false,
            min_discount_percent: None,
        }
    }
}

/// Reads a page of run items for the UI. `favorites` ignores `run_id` and
/// returns the latest item of every favorite listing.
pub fn listing_rows(
    connection: &Connection,
    query: &ListingQuery,
) -> StorageResult<Vec<ListingRow>> {
    let by_badge = query.only_new || query.price_drop;
    let limit = query.limit.clamp(1, 500);
    let offset = query.offset.max(0);
    let (source, run_id, order_by) = if query.favorites {
        let order_by = match query.sort {
            ListingSort::Newest => "i.run_id DESC, i.listing_id DESC",
            sort => sort.order_by(),
        };
        let favorites_source = match query.owner_user_id {
            Some(_) => {
                "FROM user_favorites f JOIN listings l ON l.id=f.listing_id
                JOIN run_items i ON i.listing_id=l.id JOIN runs r ON r.id=i.run_id
                WHERE f.telegram_user_id=?1 AND r.owner_user_id=?1"
            }
            None => "FROM listings l JOIN run_items i ON l.id=i.listing_id WHERE l.favorite=1",
        };
        (
            format!(
                "SELECT * FROM (
                SELECT i.*, 1 AS favorite, row_number() OVER (
                    PARTITION BY COALESCE('olx:' || l.olx_id, 'row:' || l.id)
                    ORDER BY i.run_id DESC, i.listing_id DESC
                ) AS position
                {favorites_source}
            ) WHERE position=1"
            ),
            None,
            order_by,
        )
    } else {
        let run_id = match query.run_id {
            Some(id) => Some(id),
            None => connection.query_row(
                "SELECT max(id) FROM runs WHERE (?1 IS NULL OR owner_user_id=?1)",
                [query.owner_user_id],
                |row| row.get::<_, Option<i64>>(0),
            )?,
        };
        (
            "SELECT i.*, CASE WHEN ?1 IS NULL THEN l.favorite ELSE EXISTS (
                  SELECT 1 FROM user_favorites f WHERE f.telegram_user_id=?1 AND f.listing_id=l.id
              ) END AS favorite
             FROM run_items i JOIN listings l ON l.id=i.listing_id JOIN runs r ON r.id=i.run_id
             WHERE i.run_id=?2 AND (?1 IS NULL OR r.owner_user_id=?1)"
                .to_owned(),
            run_id,
            query.sort.order_by(),
        )
    };
    // SQLite's built-in lower() only handles ASCII.
    connection.create_scalar_function(
        "lower_title",
        1,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(ctx
                .get::<Option<String>>(0)?
                .map(|title| title.to_lowercase()))
        },
    )?;
    connection.create_scalar_function(
        "contains_ci",
        2,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let text = ctx
                .get::<Option<String>>(0)?
                .unwrap_or_default()
                .to_lowercase();
            let needle = ctx
                .get::<Option<String>>(1)?
                .unwrap_or_default()
                .to_lowercase();
            Ok(text.contains(&needle))
        },
    )?;
    let condition_mode: i64 = match query.condition.as_deref() {
        Some("new") => 1,
        Some("used") => 2,
        _ => 0,
    };
    let min_score = i64::from(query.min_score.unwrap_or(0));
    let now_text = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    let sql = format!(
        "SELECT i.listing_id, i.run_id, i.snapshot, i.result, i.reason, i.included, i.favorite, i.market_json,
                i.result_revision, i.result_stale, i.analysis_market_hash
         FROM ({source}) i
         WHERE (?3=0 OR (i.included=1 AND i.result_stale=0
                  AND (i.market_json IS NULL
                       OR json_extract(i.market_json, '$.expires_at') IS NULL
                       OR json_extract(i.market_json, '$.expires_at') > ?12)))
           AND (?4 IS NULL OR instr(lower_title(json_extract(i.snapshot, '$.title')), ?4)>0)
           AND (?5 IS NULL OR json_extract(i.snapshot, '$.price_kzt')>=?5)
           AND (?6 IS NULL OR json_extract(i.snapshot, '$.price_kzt')<=?6)
           AND (?7=0 OR json_extract(i.result, '$.verdict')='clarify')
           AND (?10=0 OR (?10=1 AND (
                 contains_ci(COALESCE(json_extract(i.snapshot, '$.attributes.state'), ''), 'нов')
                 OR contains_ci(COALESCE(json_extract(i.snapshot, '$.attributes.state'), ''), 'new')
               ))
               OR (?10=2 AND (
                 contains_ci(COALESCE(json_extract(i.snapshot, '$.attributes.state'), ''), 'б/у')
                 OR contains_ci(COALESCE(json_extract(i.snapshot, '$.attributes.state'), ''), 'б у')
                 OR contains_ci(COALESCE(json_extract(i.snapshot, '$.attributes.state'), ''), 'used')
                 OR contains_ci(COALESCE(json_extract(i.snapshot, '$.attributes.state'), ''), 'подерж')
                 OR lower_title(COALESCE(json_extract(i.snapshot, '$.attributes.state'), '')) = 'бу'
               )))
           AND (?11=0 OR (i.result_stale=0
                  AND (i.market_json IS NULL
                       OR json_extract(i.market_json, '$.expires_at') IS NULL
                       OR json_extract(i.market_json, '$.expires_at') > ?12)
                  AND COALESCE(json_extract(i.result, '$.score'), 0)>=?11))
           AND (?13=0 OR (COALESCE(json_extract(i.market_json, '$.status'), '')='ok'
                  AND json_extract(i.market_json, '$.stats.median') IS NOT NULL
                  AND (json_extract(i.market_json, '$.expires_at') IS NULL
                       OR json_extract(i.market_json, '$.expires_at') > ?12)))
           AND (?14 IS NULL OR (COALESCE(json_extract(i.market_json, '$.status'), '')='ok'
                  AND COALESCE(json_extract(i.market_json, '$.stats.median'), 0)>0
                  AND COALESCE(json_extract(i.snapshot, '$.price_kzt'), 0)>0
                  AND (json_extract(i.market_json, '$.expires_at') IS NULL
                       OR json_extract(i.market_json, '$.expires_at') > ?12)
                  AND (100.0 * (json_extract(i.market_json, '$.stats.median') - json_extract(i.snapshot, '$.price_kzt'))
                       / json_extract(i.market_json, '$.stats.median')) >= ?14))
         ORDER BY {order_by} LIMIT ?8 OFFSET ?9"
    );
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params![
        query.owner_user_id,
        run_id,
        query.included_only,
        query.title.as_deref().map(str::to_lowercase),
        query.min_price_kzt,
        query.max_price_kzt,
        query.clarify_only,
        if by_badge { -1 } else { limit },
        if by_badge { 0 } else { offset },
        condition_mode,
        min_score,
        now_text,
        i64::from(query.has_median),
        query.min_discount_percent
    ])?;
    let mut result = Vec::new();
    if !by_badge {
        while let Some(row) = rows.next()? {
            result.push(listing_row_from(row)?);
        }
        return Ok(result);
    }

    // Keep one ordered cursor. Apply the same owner-scoped badges as the UI
    // before counting matches toward the page, without loading the whole run.
    let mut skip = offset;
    let mut batch = Vec::with_capacity(256);
    let now = Utc::now();
    loop {
        while batch.len() < 256 {
            let Some(row) = rows.next()? else { break };
            batch.push(listing_row_from(row)?);
        }
        if batch.is_empty() {
            break;
        }
        add_badges(connection, &mut batch, query.owner_user_id, now)?;
        for row in batch.drain(..) {
            if (query.only_new && !row.is_new)
                || (query.price_drop && row.price_drop_percent.unwrap_or(0) <= 0)
            {
                continue;
            }
            if skip > 0 {
                skip -= 1;
                continue;
            }
            result.push(row);
            if result.len() == limit as usize {
                return Ok(result);
            }
        }
    }
    Ok(result)
}

fn listing_row_from(row: &Row<'_>) -> rusqlite::Result<ListingRow> {
    let snapshot: String = row.get(2)?;
    let analysis: Option<String> = row.get(3)?;
    let market_json: Option<String> = row.get(7)?;
    let result_revision: i64 = row.get(8)?;
    let result_stale: i64 = row.get(9)?;
    let stored_market_hash: Option<String> = row.get(10)?;
    let current_market_hash = crate::market::market_json_analysis_hash(market_json.as_deref());
    let now = Utc::now();
    let mut market_expired = false;
    let market = market_json.and_then(|text| {
        serde_json::from_str::<crate::market::MarketAssessment>(&text)
            .ok()
            .filter(|assessment| assessment.version == crate::market::MARKET_VERSION)
            .map(|mut assessment| {
                market_expired = assessment.mark_expired_if_needed(now);
                assessment
            })
    });
    let analysis_stale = analysis.is_some()
        && (result_stale != 0
            || result_revision < i64::from(crate::analysis::ANALYSIS_REVISION)
            || market_expired
            || stored_market_hash.as_deref() != Some(current_market_hash.as_str()));
    let included = row.get::<_, i64>(5)? != 0 && !analysis_stale;
    Ok(ListingRow {
        id: row.get(0)?,
        run_id: row.get(1)?,
        listing: serde_json::from_str(&snapshot).unwrap_or(Value::Null),
        analysis: analysis.and_then(|text| serde_json::from_str(&text).ok()),
        reason: row.get(4)?,
        included,
        favorite: row.get::<_, i64>(6)? != 0,
        market,
        price_drop_percent: None,
        is_new: false,
        analysis_stale,
    })
}

/// Load market comparisons only for the requested page.
pub fn listing_feed(
    connection: &Connection,
    query: &ListingQuery,
) -> StorageResult<Vec<ListingRow>> {
    let mut rows = listing_rows(connection, query)?;
    if !query.only_new && !query.price_drop {
        add_badges(connection, &mut rows, query.owner_user_id, Utc::now())?;
    }
    add_market(connection, &mut rows)?;
    Ok(rows)
}

/// Adds market comparison, price-drop and freshness badges to a feed page.
/// `owner` scopes price history to the caller's own runs.
pub fn enrich_listing_rows(
    connection: &Connection,
    rows: &mut [ListingRow],
    owner: Option<i64>,
) -> StorageResult<()> {
    add_badges(connection, rows, owner, Utc::now())?;
    add_market(connection, rows)
}

fn add_badges(
    connection: &Connection,
    rows: &mut [ListingRow],
    owner: Option<i64>,
    now: chrono::DateTime<Utc>,
) -> StorageResult<()> {
    if rows.is_empty() {
        return Ok(());
    }
    use std::collections::HashMap;
    // Fetch the two latest owner-scoped prices and first_seen in two bulk
    // queries instead of two queries per card.
    let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
    let placeholders = vec!["?"; ids.len()].join(",");
    let history_sql = format!(
        "SELECT h.listing_id, h.price_kzt FROM listing_history h
         JOIN runs r ON r.id=h.run_id
         WHERE h.listing_id IN ({placeholders}) AND h.price_kzt IS NOT NULL
           AND (? IS NULL OR r.owner_user_id=?)
         ORDER BY h.listing_id, h.id DESC"
    );
    let owner_params = owner;
    let mut history: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut params_vec: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(ids.len() + 2);
        for id in &ids {
            params_vec.push(id);
        }
        params_vec.push(&owner_params);
        params_vec.push(&owner_params);
        let mut statement = connection.prepare(&history_sql)?;
        let mut result = statement.query(params_vec.as_slice())?;
        while let Some(row) = result.next()? {
            let listing_id: i64 = row.get(0)?;
            let price: i64 = row.get(1)?;
            let entry = history.entry(listing_id).or_default();
            if entry.len() < 2 {
                entry.push(price);
            }
        }
    }
    let first_seen_sql =
        format!("SELECT id, first_seen FROM listings WHERE id IN ({placeholders})");
    let mut first_seen_map: HashMap<i64, String> = HashMap::new();
    {
        let mut params_vec: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(ids.len());
        for id in &ids {
            params_vec.push(id);
        }
        let mut statement = connection.prepare(&first_seen_sql)?;
        let mut result = statement.query(params_vec.as_slice())?;
        while let Some(row) = result.next()? {
            first_seen_map.insert(row.get(0)?, row.get(1)?);
        }
    }
    for row in rows {
        let price = row.listing.get("price_kzt").and_then(Value::as_i64);
        let prices = history.get(&row.id).cloned().unwrap_or_default();
        let previous = match (prices.first().copied(), prices.get(1).copied(), price) {
            (Some(latest), Some(previous), Some(current)) if latest == current => Some(previous),
            (Some(latest), _, Some(current)) if latest != current => Some(latest),
            _ => None,
        };
        if let (Some(previous), Some(current)) = (previous, price)
            && previous > current
            && previous > 0
        {
            row.price_drop_percent = Some((previous - current) * 100 / previous);
        }
        if let Some(first_seen) = first_seen_map.get(&row.id)
            && let Ok(date) = chrono::DateTime::parse_from_rfc3339(first_seen)
        {
            row.is_new = now - date.with_timezone(&Utc) < chrono::Duration::hours(48);
        }
    }
    Ok(())
}

fn add_market(connection: &Connection, rows: &mut [ListingRow]) -> StorageResult<()> {
    use std::collections::{HashMap, HashSet};
    let mut configs: HashMap<i64, Option<Config>> = HashMap::new();
    let mut lazy_index: Option<crate::market::MarketIndex> = None;
    let mut seen_ids: HashSet<i64> = HashSet::new();
    for row in rows {
        if !seen_ids.insert(row.id) {
            continue;
        }
        if row.market.is_some() {
            continue;
        }
        let Ok(listing) = serde_json::from_value::<crate::listing::Listing>(row.listing.clone())
        else {
            continue;
        };
        let run_id = row.run_id;
        let config = configs
            .entry(run_id)
            .or_insert_with(|| {
                find_run(connection, run_id)
                    .ok()
                    .flatten()
                    .and_then(|run| Config::from_profile_json(&run.profile).ok())
            })
            .clone();
        let Some(config) = config else {
            continue;
        };
        if lazy_index.is_none() {
            let snapshots = market_observation_snapshots(connection)?;
            lazy_index = Some(crate::market::MarketIndex::from_snapshots(&snapshots));
        }
        if let Some(index) = &lazy_index {
            row.market =
                Some(index.assess(&listing, &config.city, listing.price_kzt, "observations"));
        }
    }
    Ok(())
}

/// Toggles a favorite. In Telegram mode (`owner` set) favorites are
/// per-user; locally they keep the shared listing flag behaviour.
pub fn set_favorite(
    connection: &mut Connection,
    listing_id: i64,
    favorite: bool,
    owner_user_id: Option<i64>,
) -> StorageResult<Vec<i64>> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if let Some(owner) = owner_user_id {
        // Only listings from the owner's own runs can be favorited;
        // otherwise sequential ids become an existence oracle.
        let exists: bool = transaction
            .query_row(
                "SELECT 1 FROM listings l
                 JOIN run_items i ON i.listing_id=l.id
                 JOIN runs r ON r.id=i.run_id
                 WHERE l.id=? AND r.owner_user_id=? LIMIT 1",
                params![listing_id, owner],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            transaction.commit()?;
            return Ok(Vec::new());
        }
        if favorite {
            transaction.execute(
                "INSERT OR IGNORE INTO user_favorites(telegram_user_id,listing_id,created_at) VALUES (?,?,?)",
                params![owner, listing_id, timestamp()],
            )?;
        } else {
            transaction.execute(
                "DELETE FROM user_favorites WHERE telegram_user_id=? AND listing_id=?",
                params![owner, listing_id],
            )?;
        }
        transaction.commit()?;
        return Ok(vec![listing_id]);
    }
    let mut statement = transaction.prepare(
        "UPDATE listings SET favorite=? WHERE id=? OR olx_id=(SELECT olx_id FROM listings WHERE id=?)
         RETURNING id",
    )?;
    let ids = statement
        .query_map(
            params![i64::from(favorite), listing_id, listing_id],
            |row| row.get(0),
        )?
        .collect::<Result<Vec<i64>, _>>()?;
    drop(statement);
    transaction.commit()?;
    Ok(ids)
}

/// Snapshot and result of every included item of a run, for CSV export.
pub fn export_rows(connection: &Connection, run_id: i64) -> StorageResult<Vec<(String, String)>> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    connection.execute(
        "UPDATE run_items SET result_stale=1, included=0,
            reason=CASE WHEN reason IS NULL THEN 'analysis_pending' ELSE reason END
         WHERE run_id=? AND result IS NOT NULL AND result_stale=0
           AND market_json IS NOT NULL
           AND json_extract(market_json, '$.expires_at') IS NOT NULL
           AND json_extract(market_json, '$.expires_at') <= ?",
        params![run_id, now],
    )?;
    let mut statement = connection.prepare(
        "SELECT snapshot, result FROM run_items
         WHERE run_id=? AND included=1 AND result_stale=0 AND result IS NOT NULL",
    )?;
    let rows = statement
        .query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn run_exists(connection: &Connection, run_id: i64) -> StorageResult<bool> {
    Ok(connection
        .query_row("SELECT 1 FROM runs WHERE id=?", [run_id], |_| Ok(()))
        .optional()?
        .is_some())
}

fn notify_item_from_parts(
    listing_id: i64,
    snapshot: &str,
    result: &str,
    market_json: Option<&str>,
) -> Option<crate::notify::NotifyItem> {
    let snapshot: Value = serde_json::from_str(snapshot).ok()?;
    let result: Value = serde_json::from_str(result).ok()?;
    let market = market_json
        .and_then(|text| serde_json::from_str::<crate::market::MarketAssessment>(text).ok())
        .filter(|assessment| {
            assessment.version == crate::market::MARKET_VERSION && !assessment.expired(Utc::now())
        });
    Some(crate::notify::NotifyItem {
        id: listing_id,
        title: snapshot
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        price_kzt: snapshot.get("price_kzt").and_then(Value::as_i64),
        score: result.get("score").and_then(Value::as_u64).unwrap_or(0) as u8,
        verdict: result
            .get("verdict")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        summary: result
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        url: snapshot
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        image_url: snapshot
            .get("image_url")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        city: snapshot
            .get("city")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        pros: string_list(result.get("pros")),
        risks: string_list(result.get("risks")),
        market,
        previous_price_kzt: None,
        analysis_key: hex::encode(Sha256::digest(
            format!(
                "{}|{}|{}|{}",
                snapshot
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                snapshot
                    .get("content_hash")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                snapshot
                    .get("price_kzt")
                    .and_then(Value::as_i64)
                    .map(|price| price.to_string())
                    .unwrap_or_default(),
                result
            )
            .as_bytes(),
        )),
        attributes: snapshot
            .get("attributes")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
    })
}

pub fn market_json_is_expired(market_json: Option<&str>, now: chrono::DateTime<Utc>) -> bool {
    market_json
        .and_then(|text| serde_json::from_str::<crate::market::MarketAssessment>(text).ok())
        .is_some_and(|assessment| assessment.expired(now))
}

fn stored_market_hash_matches(
    stored: Option<&str>,
    market_json: Option<&str>,
    now: chrono::DateTime<Utc>,
) -> bool {
    if market_json_is_expired(market_json, now) {
        return false;
    }
    let current = crate::market::market_json_analysis_hash(market_json);
    stored == Some(current.as_str())
}

/// Shortlisted items of a run that have not been delivered yet.
pub fn unnotified_items(
    connection: &Connection,
    run_id: i64,
) -> StorageResult<Vec<(i64, crate::notify::NotifyItem)>> {
    let mut statement = connection.prepare(
        "SELECT listing_id, snapshot, result, market_json, analysis_market_hash FROM run_items
         WHERE run_id=? AND included=1 AND result IS NOT NULL AND result_stale=0 AND notified=0
         ORDER BY rowid",
    )?;
    let rows = statement.query_map([run_id], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    })?;
    let mut items = Vec::new();
    for row in rows {
        let (id, snapshot, result, market_json, stored_hash) = row?;
        if !stored_market_hash_matches(stored_hash.as_deref(), market_json.as_deref(), Utc::now()) {
            connection.execute(
                "UPDATE run_items SET result_stale=1, included=0, reason='analysis_pending'
                 WHERE run_id=? AND listing_id=?",
                params![run_id, id],
            )?;
            continue;
        }
        if let Some(item) = notify_item_from_parts(id, &snapshot, &result, market_json.as_deref()) {
            items.push((id, item));
        }
    }
    Ok(items)
}

/// True only while the stored analysis is current and eligible for
/// recommendations/notifications. Rechecked right before queueing/sending.
pub fn run_item_freshly_included(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<bool> {
    let row = connection
        .query_row(
            "SELECT included, result IS NOT NULL, result_stale, result_revision,
                    market_json, analysis_market_hash
             FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)? != 0,
                    row.get::<_, i64>(1)? != 0,
                    row.get::<_, i64>(2)? == 0,
                    row.get::<_, i64>(3)? >= i64::from(crate::analysis::ANALYSIS_REVISION),
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((included, has_result, not_stale, revision_ok, market_json, stored_hash)) = row else {
        return Ok(false);
    };
    if !included || !has_result || !not_stale || !revision_ok {
        return Ok(false);
    }
    if !stored_market_hash_matches(stored_hash.as_deref(), market_json.as_deref(), Utc::now()) {
        connection.execute(
            "UPDATE run_items SET result_stale=1, included=0, reason='analysis_pending'
             WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
        )?;
        return Ok(false);
    }
    Ok(true)
}

/// One analyzed shortlisted item of a run, used by outbox retries.
pub fn notify_item(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<Option<crate::notify::NotifyItem>> {
    let row = connection
        .query_row(
            "SELECT snapshot, result, market_json, analysis_market_hash FROM run_items
             WHERE run_id=? AND listing_id=? AND result IS NOT NULL AND included=1
               AND result_stale=0 AND result_revision>=?",
            params![
                run_id,
                listing_id,
                i64::from(crate::analysis::ANALYSIS_REVISION)
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((snapshot, result, market_json, stored_hash)) = row else {
        return Ok(None);
    };
    if !stored_market_hash_matches(stored_hash.as_deref(), market_json.as_deref(), Utc::now()) {
        connection.execute(
            "UPDATE run_items SET result_stale=1, included=0, reason='analysis_pending'
             WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
        )?;
        return Ok(None);
    }
    Ok(notify_item_from_parts(
        listing_id,
        &snapshot,
        &result,
        market_json.as_deref(),
    ))
}

/// Latest snapshot of every known listing, used to build the in-memory
/// market index once per cycle.
pub fn market_snapshots(connection: &Connection) -> StorageResult<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT i.snapshot FROM run_items i JOIN listings l ON l.id=i.listing_id
         WHERE i.run_id=(SELECT max(j.run_id) FROM run_items j WHERE j.listing_id=l.id)",
    )?;
    let snapshots = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(snapshots)
}

/// Comparable price sample for one listing. Thin wrapper around
/// [`crate::market::MarketIndex`] for callers that need a one-off lookup.
pub fn market_sample(
    connection: &Connection,
    city: &str,
    query: &str,
    target_title: &str,
    target_attributes: &serde_json::Map<String, Value>,
    exclude_url: &str,
) -> StorageResult<(Vec<i64>, &'static str, usize)> {
    let snapshots = market_snapshots(connection)?;
    let index = crate::market::MarketIndex::from_snapshots(&snapshots);
    Ok(index.sample(city, query, target_title, target_attributes, exclude_url))
}

/// One normalized market observation stored independently of user scans.
#[derive(Debug, Clone)]
pub struct MarketObservationRow {
    pub url: String,
    pub olx_id: Option<String>,
    pub model_key: String,
    pub base_model_key: Option<String>,
    pub product_type: String,
    pub category_id: Option<i64>,
    pub specs_json: String,
    pub identity_json: String,
    pub recognition_version: i64,
    pub city: Option<String>,
    pub price_kzt: i64,
    pub published_at: Option<String>,
    pub seller_id: Option<String>,
    pub snapshot: String,
    pub source: String,
    pub observed_at: String,
    pub last_seen_at: String,
    pub expires_at: String,
}

pub fn all_market_observations(
    connection: &Connection,
) -> StorageResult<Vec<MarketObservationRow>> {
    let mut statement = connection.prepare(
        "SELECT url, olx_id, model_key, base_model_key, city, price_kzt, published_at,
                seller_id, snapshot, source, observed_at, last_seen_at, expires_at,
                product_type, category_id, specs_json, identity_json, recognition_version
         FROM market_observations ORDER BY id",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok(MarketObservationRow {
                url: row.get(0)?,
                olx_id: row.get(1)?,
                model_key: row.get(2)?,
                base_model_key: row.get(3)?,
                city: row.get(4)?,
                price_kzt: row.get(5)?,
                published_at: row.get(6)?,
                seller_id: row.get(7)?,
                snapshot: row.get(8)?,
                source: row.get(9)?,
                observed_at: row.get(10)?,
                last_seen_at: row.get(11)?,
                expires_at: row.get(12)?,
                product_type: row.get::<_, Option<String>>(13)?.unwrap_or_default(),
                category_id: row.get(14)?,
                specs_json: row
                    .get::<_, Option<String>>(15)?
                    .unwrap_or_else(|| "{}".into()),
                identity_json: row
                    .get::<_, Option<String>>(16)?
                    .unwrap_or_else(|| "{}".into()),
                recognition_version: row.get::<_, Option<i64>>(17)?.unwrap_or(0),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn update_market_observation_identity(
    connection: &Connection,
    row: &MarketObservationRow,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE market_observations SET model_key=?, base_model_key=?, olx_id=?,
            city=?, price_kzt=?, published_at=?, seller_id=?, snapshot=?,
            product_type=?, category_id=?, specs_json=?, identity_json=?, recognition_version=?
         WHERE url=?",
        params![
            row.model_key,
            row.base_model_key,
            row.olx_id,
            row.city,
            row.price_kzt,
            row.published_at,
            row.seller_id,
            row.snapshot,
            row.product_type,
            row.category_id,
            row.specs_json,
            row.identity_json,
            row.recognition_version,
            row.url
        ],
    )?;
    Ok(())
}

/// Returns true only when the row was inserted or refreshed.
pub fn upsert_market_observation(
    connection: &Connection,
    row: &MarketObservationRow,
) -> StorageResult<bool> {
    // Watch cycles re-read the same listings every interval. Rewriting an
    // unchanged observation only to bump `last_seen_at` wastes WAL bandwidth,
    // so refresh the row at most once an hour unless its content changed.
    let mut statement = connection.prepare_cached(
        "INSERT INTO market_observations(
             model_key, base_model_key, url, olx_id, city, price_kzt, published_at,
             seller_id, snapshot, source, observed_at, last_seen_at, expires_at,
             product_type, category_id, specs_json, identity_json, recognition_version
         ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(url) DO UPDATE SET
             model_key=excluded.model_key,
             base_model_key=excluded.base_model_key,
             olx_id=excluded.olx_id,
             city=excluded.city,
             price_kzt=excluded.price_kzt,
             published_at=excluded.published_at,
             seller_id=excluded.seller_id,
             snapshot=excluded.snapshot,
             source=excluded.source,
             last_seen_at=excluded.last_seen_at,
             expires_at=excluded.expires_at,
             product_type=excluded.product_type,
             category_id=excluded.category_id,
             specs_json=excluded.specs_json,
             identity_json=excluded.identity_json,
             recognition_version=excluded.recognition_version
         WHERE excluded.snapshot <> market_observations.snapshot
            OR excluded.city IS NOT market_observations.city
            OR excluded.olx_id IS NOT market_observations.olx_id
            OR excluded.price_kzt IS NOT market_observations.price_kzt
            OR excluded.model_key IS NOT market_observations.model_key
            OR excluded.base_model_key IS NOT market_observations.base_model_key
            OR excluded.published_at IS NOT market_observations.published_at
            OR excluded.seller_id IS NOT market_observations.seller_id
            OR excluded.category_id IS NOT market_observations.category_id
            OR excluded.product_type IS NOT market_observations.product_type
            OR excluded.recognition_version IS NOT market_observations.recognition_version
            OR excluded.specs_json IS NOT market_observations.specs_json
            OR excluded.identity_json IS NOT market_observations.identity_json
            OR unixepoch(excluded.last_seen_at) >= unixepoch(market_observations.last_seen_at) + 3600",
    )?;
    let written = statement.execute(params![
        row.model_key,
        row.base_model_key,
        row.url,
        row.olx_id,
        row.city,
        row.price_kzt,
        row.published_at,
        row.seller_id,
        row.snapshot,
        row.source,
        row.observed_at,
        row.last_seen_at,
        row.expires_at,
        row.product_type,
        row.category_id,
        row.specs_json,
        row.identity_json,
        row.recognition_version
    ])?;
    Ok(written != 0)
}

pub fn market_observation_snapshots(connection: &Connection) -> StorageResult<Vec<String>> {
    let mut statement = connection
        .prepare("SELECT snapshot FROM market_observations ORDER BY last_seen_at DESC, id DESC")?;
    let snapshots = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(snapshots)
}

/// Indexed lookup of fresh observations for one exact model family.
pub fn market_observation_snapshots_for_model(
    connection: &Connection,
    base_model_key: &str,
    now: &str,
) -> StorageResult<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT snapshot FROM market_observations
         WHERE base_model_key=? AND expires_at>=?
         ORDER BY last_seen_at DESC, id DESC",
    )?;
    let snapshots = statement
        .query_map(params![base_model_key, now], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(snapshots)
}

/// Latest observation snapshot for the same listing when it carries the
/// description missing from old historical snapshots.
pub fn market_observation_with_description(
    connection: &Connection,
    url: &str,
    olx_id: Option<&str>,
) -> StorageResult<Option<Listing>> {
    let snapshot: Option<String> = connection
        .query_row(
            "SELECT snapshot FROM market_observations
             WHERE url=? OR (? IS NOT NULL AND olx_id=?)
             ORDER BY last_seen_at DESC, id DESC LIMIT 1",
            params![url, olx_id, olx_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(snapshot.and_then(|text| serde_json::from_str::<Listing>(&text).ok()))
}

pub fn prune_expired_market_observations(
    connection: &Connection,
    now: &str,
) -> StorageResult<usize> {
    let removed =
        connection.execute("DELETE FROM market_observations WHERE expires_at<?", [now])?;
    Ok(removed)
}

pub fn market_observation_count(connection: &Connection) -> StorageResult<i64> {
    Ok(
        connection.query_row("SELECT count(*) FROM market_observations", [], |row| {
            row.get(0)
        })?,
    )
}

pub fn fresh_market_observation_count(connection: &Connection, now: &str) -> StorageResult<i64> {
    Ok(connection.query_row(
        "SELECT count(*) FROM market_observations WHERE expires_at>=?",
        [now],
        |row| row.get(0),
    )?)
}

pub fn clear_market_cache(
    connection: &Connection,
    base_model_key: &str,
    city: &str,
) -> StorageResult<()> {
    connection.execute(
        "DELETE FROM market_cache WHERE base_model_key=? AND city=?",
        params![base_model_key, city.to_lowercase()],
    )?;
    Ok(())
}

pub fn clear_all_market_cache(connection: &Connection) -> StorageResult<()> {
    connection.execute("DELETE FROM market_cache", [])?;
    Ok(())
}

/// Shared freshness marker: the OLX query for this model family/city was
/// completed recently. Assessments are always computed per listing from
/// observations and never cached as a ready answer for another listing.
#[derive(Debug, Clone)]
pub struct MarketRefreshCache {
    pub refreshed_at: String,
    pub expires_at: String,
    pub source: String,
}

pub fn market_refresh_cache(
    connection: &Connection,
    base_model_key: &str,
    city: &str,
    now: &str,
) -> StorageResult<Option<MarketRefreshCache>> {
    // Rebuildable marker only; no per-listing assessment is cached here.
    Ok(connection
        .query_row(
            "SELECT refreshed_at, expires_at, source FROM market_cache
             WHERE base_model_key=? AND city=? AND expires_at>?",
            params![base_model_key, city.to_lowercase(), now],
            |row| {
                Ok(MarketRefreshCache {
                    refreshed_at: row.get(0)?,
                    expires_at: row.get(1)?,
                    source: row.get(2)?,
                })
            },
        )
        .optional()?)
}

pub fn save_market_refresh_cache(
    connection: &Connection,
    base_model_key: &str,
    city: &str,
    refreshed_at: &str,
    expires_at: &str,
    source: &str,
) -> StorageResult<()> {
    connection.execute(
        "INSERT INTO market_cache(base_model_key, city, refreshed_at, expires_at, source)
         VALUES (?,?,?,?,?)
         ON CONFLICT(base_model_key, city) DO UPDATE SET
             refreshed_at=excluded.refreshed_at,
             expires_at=excluded.expires_at,
             source=excluded.source",
        params![
            base_model_key,
            city.to_lowercase(),
            refreshed_at,
            expires_at,
            source
        ],
    )?;
    Ok(())
}

pub fn latest_market_refresh_id(
    connection: &Connection,
    base_model_key: &str,
    city: &str,
) -> StorageResult<i64> {
    Ok(connection.query_row(
        "SELECT COALESCE(max(id), 0) FROM market_refresh_log
         WHERE base_model_key=? AND city=?",
        params![base_model_key, city.to_lowercase()],
        |row| row.get(0),
    )?)
}

pub fn market_refreshes_last_hour(connection: &Connection) -> StorageResult<i64> {
    let cutoff =
        (Utc::now() - chrono::Duration::hours(1)).to_rfc3339_opts(SecondsFormat::Micros, false);
    Ok(connection.query_row(
        "SELECT count(*) FROM market_refresh_log WHERE created_at>=?",
        [cutoff],
        |row| row.get(0),
    )?)
}

/// Reserves one additional OLX market refresh in the hourly server budget.
pub fn claim_market_refresh(
    connection: &mut Connection,
    model_key: &str,
    base_model_key: &str,
    city: &str,
    max_per_hour: i64,
) -> StorageResult<bool> {
    let now = Utc::now();
    let now_text = now.to_rfc3339_opts(SecondsFormat::Micros, false);
    let cutoff = (now - chrono::Duration::hours(1)).to_rfc3339_opts(SecondsFormat::Micros, false);
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    transaction.execute(
        "DELETE FROM market_refresh_log WHERE created_at<?",
        [&cutoff],
    )?;
    let count: i64 = transaction.query_row(
        "SELECT count(*) FROM market_refresh_log WHERE created_at>=?",
        [&cutoff],
        |row| row.get(0),
    )?;
    if count >= max_per_hour {
        transaction.commit()?;
        return Ok(false);
    }
    transaction.execute(
        "INSERT INTO market_refresh_log(model_key, base_model_key, city, created_at)
         VALUES (?,?,?,?)",
        params![model_key, base_model_key, city.to_lowercase(), now_text],
    )?;
    transaction.commit()?;
    Ok(true)
}

fn previous_market_hash(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<String> {
    let previous: Option<String> = connection
        .query_row(
            "SELECT market_json FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    Ok(crate::market::market_json_analysis_hash(
        previous.as_deref(),
    ))
}

pub fn update_run_item_market(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    market_json: &str,
) -> StorageResult<()> {
    let old_hash = previous_market_hash(connection, run_id, listing_id)?;
    let new_hash = crate::market::market_json_analysis_hash(Some(market_json));
    let changed = old_hash != new_hash;
    connection.execute(
        "UPDATE run_items SET market_json=?, market_version=?,
            result_stale=CASE WHEN ? AND result IS NOT NULL
                AND COALESCE(analysis_market_hash, '') != ? THEN 1 ELSE result_stale END
         WHERE run_id=? AND listing_id=?",
        params![
            market_json,
            crate::market::MARKET_VERSION,
            changed,
            new_hash,
            run_id,
            listing_id
        ],
    )?;
    Ok(())
}

pub fn update_run_item_market_and_payload(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    market_json: &str,
    payload: &str,
) -> StorageResult<()> {
    let old_hash = previous_market_hash(connection, run_id, listing_id)?;
    let new_hash = crate::market::market_json_analysis_hash(Some(market_json));
    let changed = old_hash != new_hash;
    connection.execute(
        "UPDATE run_items SET market_json=?, market_version=?, analysis_input=?,
            result_stale=CASE WHEN ? AND result IS NOT NULL
                AND COALESCE(analysis_market_hash, '') != ? THEN 1 ELSE result_stale END
         WHERE run_id=? AND listing_id=?",
        params![
            market_json,
            crate::market::MARKET_VERSION,
            payload,
            changed,
            new_hash,
            run_id,
            listing_id
        ],
    )?;
    Ok(())
}

/// Run items needing their market comparison (re)computed.
pub fn run_item_snapshots(
    connection: &Connection,
    run_id: i64,
) -> StorageResult<Vec<(i64, String)>> {
    let mut statement = connection
        .prepare("SELECT listing_id, snapshot FROM run_items WHERE run_id=? ORDER BY listing_id")?;
    let rows = statement
        .query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub type RunItemMarketContext = (i64, i64, String, String, Option<String>);

pub fn run_items_market_context(
    connection: &Connection,
) -> StorageResult<Vec<RunItemMarketContext>> {
    let mut statement = connection.prepare(
        "SELECT i.run_id, i.listing_id, i.snapshot, r.profile, i.market_json
         FROM run_items i JOIN runs r ON r.id=i.run_id
         ORDER BY i.run_id DESC, i.listing_id DESC",
    )?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Indexed market context for one recognized base model, avoiding a full
/// scan of all saved cards when a single model changes.
pub fn run_items_market_context_for_model(
    connection: &Connection,
    base_model_key: &str,
) -> StorageResult<Vec<RunItemMarketContext>> {
    let mut statement = connection.prepare(
        "SELECT i.run_id, i.listing_id, i.snapshot, r.profile, i.market_json
         FROM run_items i JOIN runs r ON r.id=i.run_id
         WHERE i.base_model_key=?
         ORDER BY i.run_id DESC, i.listing_id DESC",
    )?;
    let rows = statement
        .query_map([base_model_key], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn update_run_item_identity_columns(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    identity: &crate::product::ProductIdentity,
) -> StorageResult<()> {
    let columns = columns_from_identity(identity);
    update_run_item_columns(connection, run_id, listing_id, &columns)
}

fn update_run_item_columns(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    columns: &ProductColumns,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE run_items SET base_model_key=?, model_key=?, category=?, product_type=?,
            category_id=?, specs_json=?, identity_json=?, recognition_version=?
         WHERE run_id=? AND listing_id=?",
        params![
            columns.base_model_key,
            columns.model_key,
            columns.product_type,
            columns.product_type,
            columns.category_id,
            columns.specs_json,
            columns.identity_json,
            columns.recognition_version,
            run_id,
            listing_id
        ],
    )?;
    Ok(())
}

pub fn update_run_item_identity(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    identity: &crate::product::ProductIdentity,
) -> StorageResult<()> {
    update_run_item_identity_columns(connection, run_id, listing_id, identity)
}

/// Stored analysis results produced by an older prompt/product revision.
pub fn stale_result_listing_ids(connection: &Connection, run_id: i64) -> StorageResult<Vec<i64>> {
    let mut statement = connection.prepare(
        "SELECT listing_id FROM run_items
         WHERE run_id=? AND result IS NOT NULL
           AND (result_stale=1 OR result_revision<?)
         ORDER BY listing_id",
    )?;
    let rows = statement
        .query_map(
            params![run_id, i64::from(crate::analysis::ANALYSIS_REVISION)],
            |row| row.get(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn stale_result_count(connection: &Connection) -> StorageResult<i64> {
    Ok(connection.query_row(
        "SELECT count(*) FROM run_items
         WHERE result IS NOT NULL AND (result_stale=1 OR result_revision<?)",
        [i64::from(crate::analysis::ANALYSIS_REVISION)],
        |row| row.get(0),
    )?)
}

pub fn get_app_setting(connection: &Connection, key: &str) -> StorageResult<Option<String>> {
    Ok(connection
        .query_row("SELECT value FROM app_settings WHERE key=?", [key], |row| {
            row.get(0)
        })
        .optional()?)
}

pub fn set_app_setting(connection: &Connection, key: &str, value: &str) -> StorageResult<()> {
    connection.execute(
        "INSERT OR REPLACE INTO app_settings(key, value) VALUES (?,?)",
        params![key, value],
    )?;
    Ok(())
}

/// One named search profile saved by a user.
#[derive(Debug, Clone, Serialize)]
pub struct SavedProfile {
    pub id: i64,
    pub name: String,
    pub profile: Value,
    pub created_at: String,
    pub updated_at: String,
}

pub fn list_saved_profiles(
    connection: &Connection,
    owner: Option<i64>,
) -> StorageResult<Vec<SavedProfile>> {
    let owner_key = owner.unwrap_or(0);
    let mut statement = connection.prepare(
        "SELECT id, name, profile, created_at, updated_at
         FROM saved_profiles WHERE owner_user_id=? ORDER BY name COLLATE NOCASE, id",
    )?;
    let rows = statement
        .query_map([owner_key], |row| {
            let profile: String = row.get(2)?;
            Ok(SavedProfile {
                id: row.get(0)?,
                name: row.get(1)?,
                profile: serde_json::from_str(&profile).unwrap_or(Value::Null),
                created_at: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn save_saved_profile(
    connection: &Connection,
    owner: Option<i64>,
    name: &str,
    profile: &str,
) -> StorageResult<i64> {
    let now = timestamp();
    let owner_key = owner.unwrap_or(0);
    connection.execute(
        "INSERT INTO saved_profiles(owner_user_id,name,profile,created_at,updated_at)
         VALUES (?,?,?,?,?)
         ON CONFLICT(owner_user_id, name) DO UPDATE SET
             profile=excluded.profile, updated_at=excluded.updated_at",
        params![owner_key, name, profile, now, now],
    )?;
    let id: i64 = connection.query_row(
        "SELECT id FROM saved_profiles WHERE owner_user_id=? AND name=?",
        params![owner_key, name],
        |row| row.get(0),
    )?;
    Ok(id)
}

pub fn delete_saved_profile(
    connection: &Connection,
    owner: Option<i64>,
    id: i64,
) -> StorageResult<bool> {
    let owner_key = owner.unwrap_or(0);
    let changed = connection.execute(
        "DELETE FROM saved_profiles WHERE id=? AND owner_user_id=?",
        params![id, owner_key],
    )?;
    Ok(changed > 0)
}

/// One queued Telegram delivery.
#[derive(Debug, Clone)]
pub struct OutboxRow {
    pub id: i64,
    pub recipient_user_id: i64,
    pub analysis_key: String,
    pub run_id: i64,
    pub listing_id: i64,
    pub status: String,
    pub telegram_message_id: Option<i64>,
    pub attempts: i64,
    pub next_attempt_at: Option<String>,
    pub price_kzt: Option<i64>,
    pub locked_by: Option<String>,
    pub locked_until: Option<String>,
}

/// Queues a delivery unless the same user+analysis was already queued.
/// Existing rows (sent, pending or failed) are left untouched; callers
/// must not treat "already exists" as "already delivered".
pub fn enqueue_outbox(
    connection: &Connection,
    recipient_user_id: i64,
    analysis_key: &str,
    run_id: i64,
    listing_id: i64,
    price_kzt: Option<i64>,
) -> StorageResult<bool> {
    let now = timestamp();
    let changed = connection.execute(
        "INSERT OR IGNORE INTO telegram_outbox(recipient_user_id,analysis_key,run_id,listing_id,status,price_kzt,created_at,updated_at)
         VALUES (?,?,?,?,'pending',?,?,?)",
        params![
            recipient_user_id,
            analysis_key,
            run_id,
            listing_id,
            price_kzt,
            now,
            now
        ],
    )?;
    Ok(changed > 0)
}

/// Last price successfully delivered to a recipient: `None` when the
/// listing was never delivered, `Some(None)` when it was delivered
/// without a price, `Some(Some(price))` for the last delivered price.
pub fn last_delivered_price(
    connection: &Connection,
    recipient_user_id: i64,
    listing_id: i64,
) -> StorageResult<Option<Option<i64>>> {
    Ok(connection
        .query_row(
            "SELECT price_kzt FROM delivered_listings
             WHERE recipient_user_id=? AND listing_id=?",
            params![recipient_user_id, listing_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()?)
}

/// Status of one queued delivery, or `None` when it was never queued.
pub fn outbox_status(
    connection: &Connection,
    recipient_user_id: i64,
    analysis_key: &str,
) -> StorageResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT status FROM telegram_outbox WHERE recipient_user_id=? AND analysis_key=?",
            params![recipient_user_id, analysis_key],
            |row| row.get::<_, String>(0),
        )
        .optional()?)
}

/// Atomically claims due deliveries for one worker: pending/failed rows
/// past their backoff and stale `sending` rows whose lease expired. The
/// claim runs in an IMMEDIATE transaction, so two workers can never take
/// the same row.
pub fn claim_due_outbox(
    connection: &mut Connection,
    worker_id: &str,
    run_id: Option<i64>,
    limit: i64,
) -> StorageResult<Vec<OutboxRow>> {
    let now = timestamp();
    let lease =
        (Utc::now() + chrono::Duration::seconds(300)).to_rfc3339_opts(SecondsFormat::Micros, false);
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut rows: Vec<OutboxRow> = {
        let mut statement = transaction.prepare(
            "SELECT id, recipient_user_id, analysis_key, run_id, listing_id, status,
                    telegram_message_id, attempts, next_attempt_at, price_kzt,
                    locked_by, locked_until
             FROM telegram_outbox
             WHERE (
                    (status IN ('pending', 'failed')
                     AND (next_attempt_at IS NULL OR next_attempt_at <= ?))
                 OR (status = 'sending' AND (locked_until IS NULL OR locked_until <= ?))
             )
             AND (? IS NULL OR run_id = ?)
             ORDER BY id LIMIT ?",
        )?;
        statement
            .query_map(params![now, now, run_id, run_id, limit], |row| {
                Ok(OutboxRow {
                    id: row.get(0)?,
                    recipient_user_id: row.get(1)?,
                    analysis_key: row.get(2)?,
                    run_id: row.get(3)?,
                    listing_id: row.get(4)?,
                    status: row.get(5)?,
                    telegram_message_id: row.get(6)?,
                    attempts: row.get(7)?,
                    next_attempt_at: row.get(8)?,
                    price_kzt: row.get(9)?,
                    locked_by: row.get(10)?,
                    locked_until: row.get(11)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    for row in &mut rows {
        transaction.execute(
            "UPDATE telegram_outbox SET status='sending', locked_by=?, locked_until=?, updated_at=?
             WHERE id=?",
            params![worker_id, lease, now, row.id],
        )?;
        row.status = "sending".into();
        row.locked_by = Some(worker_id.to_string());
        row.locked_until = Some(lease.clone());
    }
    transaction.commit()?;
    Ok(rows)
}

/// Confirms one delivery: outbox status, the run item's notified flag and
/// the last delivered price change in one transaction, so a crash cannot
/// resend or lose the flag.
pub fn mark_outbox_sent(
    connection: &mut Connection,
    outbox_id: i64,
    telegram_message_id: i64,
    run_id: i64,
    listing_id: i64,
) -> StorageResult<()> {
    let now = timestamp();
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    transaction.execute(
        "UPDATE telegram_outbox SET status='sent', telegram_message_id=?,
            attempts=attempts+1, last_error=NULL, next_attempt_at=NULL,
            locked_by=NULL, locked_until=NULL, updated_at=?
         WHERE id=?",
        params![telegram_message_id, now, outbox_id],
    )?;
    transaction.execute(
        "UPDATE run_items SET notified=1 WHERE run_id=? AND listing_id=?",
        params![run_id, listing_id],
    )?;
    transaction.execute(
        "INSERT INTO delivered_listings(recipient_user_id, listing_id, price_kzt, delivered_at)
         SELECT recipient_user_id, listing_id, price_kzt, ? FROM telegram_outbox WHERE id=?
         ON CONFLICT(recipient_user_id, listing_id) DO UPDATE SET
            price_kzt=excluded.price_kzt, delivered_at=excluded.delivered_at",
        params![now, outbox_id],
    )?;
    transaction.commit()?;
    Ok(())
}

/// Exponential retry delay with a one-hour cap: 30s, 60s, 120s, ...
pub fn retry_delay_seconds(attempt: i64) -> i64 {
    let exponent = attempt.saturating_sub(1).clamp(0, 7) as u32;
    (30i64 * 2i64.pow(exponent)).min(3600)
}

fn retry_timestamp(delay_seconds: i64) -> String {
    (Utc::now() + chrono::Duration::seconds(delay_seconds))
        .to_rfc3339_opts(SecondsFormat::Micros, false)
}

/// Records a failed delivery. Blocked recipients are terminal; temporary
/// errors become `failed` with a backoff, honouring Telegram's Retry-After.
pub fn record_outbox_failure(
    connection: &Connection,
    outbox_id: i64,
    error: &str,
    blocked: bool,
    retry_after_seconds: Option<u64>,
) -> StorageResult<()> {
    let attempts: i64 = connection
        .query_row(
            "SELECT attempts FROM telegram_outbox WHERE id=?",
            [outbox_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let next_attempt = attempts + 1;
    if blocked {
        connection.execute(
            "UPDATE telegram_outbox SET status='blocked', attempts=?, last_error=?,
                next_attempt_at=NULL, locked_by=NULL, locked_until=NULL, updated_at=?
             WHERE id=?",
            params![next_attempt, error, timestamp(), outbox_id],
        )?;
    } else {
        let delay = retry_after_seconds
            .map(|seconds| i64::try_from(seconds).unwrap_or(i64::MAX).min(3600))
            .unwrap_or_else(|| retry_delay_seconds(next_attempt));
        connection.execute(
            "UPDATE telegram_outbox SET status='failed', attempts=?, last_error=?,
                next_attempt_at=?, locked_by=NULL, locked_until=NULL, updated_at=? WHERE id=?",
            params![
                next_attempt,
                error,
                retry_timestamp(delay),
                timestamp(),
                outbox_id
            ],
        )?;
    }
    Ok(())
}

/// Stops further deliveries for a recipient (revoked access or missing chat).
pub fn block_outbox_recipient(
    connection: &Connection,
    recipient_user_id: i64,
    reason: &str,
) -> StorageResult<usize> {
    let changed = connection.execute(
        "UPDATE telegram_outbox SET status='blocked', last_error=?,
            locked_by=NULL, locked_until=NULL, updated_at=?
         WHERE recipient_user_id=? AND status IN ('pending', 'failed')",
        params![reason, timestamp(), recipient_user_id],
    )?;
    Ok(changed)
}

/// Marks one undeliverable row as blocked (e.g. the run item vanished).
pub fn block_outbox_row(
    connection: &Connection,
    outbox_id: i64,
    reason: &str,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE telegram_outbox SET status='blocked', last_error=?, updated_at=? WHERE id=?",
        params![reason, timestamp(), outbox_id],
    )?;
    Ok(())
}

/// One queued JSON-webhook delivery, tracked independently of Telegram.
#[derive(Debug, Clone)]
pub struct WebhookRow {
    pub id: i64,
    pub run_id: i64,
    pub listing_id: i64,
    pub analysis_key: String,
    pub attempts: i64,
}

pub fn enqueue_webhook_outbox(
    connection: &Connection,
    run_id: i64,
    listing_id: i64,
    analysis_key: &str,
) -> StorageResult<bool> {
    let now = timestamp();
    let changed = connection.execute(
        "INSERT OR IGNORE INTO webhook_outbox(run_id,listing_id,analysis_key,status,created_at,updated_at)
         VALUES (?,?,?,'pending',?,?)",
        params![run_id, listing_id, analysis_key, now, now],
    )?;
    Ok(changed > 0)
}

pub fn claim_due_webhook_outbox(
    connection: &mut Connection,
    worker_id: &str,
    limit: i64,
) -> StorageResult<Vec<WebhookRow>> {
    let now = timestamp();
    let lease =
        (Utc::now() + chrono::Duration::seconds(300)).to_rfc3339_opts(SecondsFormat::Micros, false);
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let rows: Vec<WebhookRow> = {
        let mut statement = transaction.prepare(
            "SELECT id, run_id, listing_id, analysis_key, attempts
             FROM webhook_outbox
             WHERE (
                    (status IN ('pending', 'failed')
                     AND (next_attempt_at IS NULL OR next_attempt_at <= ?))
                 OR (status = 'sending' AND (locked_until IS NULL OR locked_until <= ?))
             )
             ORDER BY id LIMIT ?",
        )?;
        statement
            .query_map(params![now, now, limit], |row| {
                Ok(WebhookRow {
                    id: row.get(0)?,
                    run_id: row.get(1)?,
                    listing_id: row.get(2)?,
                    analysis_key: row.get(3)?,
                    attempts: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    for row in &rows {
        transaction.execute(
            "UPDATE webhook_outbox SET status='sending', locked_by=?, locked_until=?, updated_at=?
             WHERE id=?",
            params![worker_id, lease, now, row.id],
        )?;
    }
    transaction.commit()?;
    Ok(rows)
}

pub fn mark_webhook_sent(connection: &Connection, webhook_id: i64) -> StorageResult<()> {
    connection.execute(
        "UPDATE webhook_outbox SET status='sent', attempts=attempts+1, last_error=NULL,
            next_attempt_at=NULL, locked_by=NULL, locked_until=NULL, updated_at=? WHERE id=?",
        params![timestamp(), webhook_id],
    )?;
    Ok(())
}

pub fn record_webhook_failure(
    connection: &Connection,
    webhook_id: i64,
    error: &str,
    retry_after_seconds: Option<u64>,
) -> StorageResult<()> {
    let attempts: i64 = connection
        .query_row(
            "SELECT attempts FROM webhook_outbox WHERE id=?",
            [webhook_id],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let next_attempt = attempts + 1;
    let delay = retry_after_seconds
        .map(|seconds| i64::try_from(seconds).unwrap_or(i64::MAX).min(3600))
        .unwrap_or_else(|| retry_delay_seconds(next_attempt));
    connection.execute(
        "UPDATE webhook_outbox SET status='failed', attempts=?, last_error=?,
            next_attempt_at=?, locked_by=NULL, locked_until=NULL, updated_at=? WHERE id=?",
        params![
            next_attempt,
            error,
            retry_timestamp(delay),
            timestamp(),
            webhook_id
        ],
    )?;
    Ok(())
}

pub fn block_webhook_row(
    connection: &Connection,
    webhook_id: i64,
    reason: &str,
) -> StorageResult<()> {
    connection.execute(
        "UPDATE webhook_outbox SET status='blocked', last_error=?,
            locked_by=NULL, locked_until=NULL, updated_at=? WHERE id=?",
        params![reason, timestamp(), webhook_id],
    )?;
    Ok(())
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Marks delivered items so a later run does not repeat them.
pub fn mark_notified(connection: &mut Connection, run_id: i64, ids: &[i64]) -> StorageResult<()> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    {
        let mut statement = transaction
            .prepare("UPDATE run_items SET notified=1 WHERE run_id=? AND listing_id=?")?;
        for id in ids {
            statement.execute(params![run_id, id])?;
        }
    }
    transaction.commit()?;
    Ok(())
}

/// One registered Telegram user and its access state.
#[derive(Debug, Clone)]
pub struct TelegramUserRow {
    pub user_id: i64,
    pub chat_id: i64,
    pub username: Option<String>,
    pub first_name: Option<String>,
    pub access: bool,
    pub is_admin: bool,
    pub session_epoch: i64,
}

/// Registers or refreshes a Telegram user seen through the bot or Mini App.
pub fn upsert_telegram_user(
    connection: &Connection,
    user_id: i64,
    chat_id: i64,
    username: Option<&str>,
    first_name: Option<&str>,
    force_admin: bool,
) -> StorageResult<()> {
    let now = timestamp();
    connection.execute(
        "INSERT INTO telegram_users(user_id,chat_id,username,first_name,access,is_admin,created_at,last_seen)
         VALUES (?,?,?,?,?, ?,?,?)
         ON CONFLICT(user_id) DO UPDATE SET chat_id=excluded.chat_id,
            username=excluded.username, first_name=excluded.first_name, last_seen=excluded.last_seen,
            access=CASE WHEN excluded.is_admin=1 THEN 1 ELSE telegram_users.access END,
            is_admin=CASE WHEN excluded.is_admin=1 THEN 1 ELSE telegram_users.is_admin END",
        params![
            user_id,
            chat_id,
            username,
            first_name,
            i64::from(force_admin),
            i64::from(force_admin),
            now,
            now
        ],
    )?;
    Ok(())
}

pub fn telegram_user(
    connection: &Connection,
    user_id: i64,
) -> StorageResult<Option<TelegramUserRow>> {
    Ok(connection
        .query_row(
            "SELECT user_id, chat_id, username, first_name, access, is_admin, session_epoch
             FROM telegram_users WHERE user_id=?",
            [user_id],
            |row| {
                Ok(TelegramUserRow {
                    user_id: row.get(0)?,
                    chat_id: row.get(1)?,
                    username: row.get(2)?,
                    first_name: row.get(3)?,
                    access: row.get::<_, i64>(4)? != 0,
                    is_admin: row.get::<_, i64>(5)? != 0,
                    session_epoch: row.get(6)?,
                })
            },
        )
        .optional()?)
}

/// Grants or revokes Mini App access. Revoking also invalidates live sessions.
pub fn set_telegram_access(
    connection: &Connection,
    user_id: i64,
    access: bool,
) -> StorageResult<bool> {
    let changed = connection.execute(
        "UPDATE telegram_users SET access=?, session_epoch=session_epoch+? WHERE user_id=?",
        params![i64::from(access), i64::from(!access), user_id],
    )?;
    Ok(changed > 0)
}

pub fn list_telegram_users(
    connection: &Connection,
    pending_only: bool,
) -> StorageResult<Vec<TelegramUserRow>> {
    let sql = if pending_only {
        "SELECT user_id, chat_id, username, first_name, access, is_admin, session_epoch
         FROM telegram_users WHERE access=0 ORDER BY created_at"
    } else {
        "SELECT user_id, chat_id, username, first_name, access, is_admin, session_epoch
         FROM telegram_users ORDER BY access DESC, created_at"
    };
    let mut statement = connection.prepare(sql)?;
    let rows = statement
        .query_map([], |row| {
            Ok(TelegramUserRow {
                user_id: row.get(0)?,
                chat_id: row.get(1)?,
                username: row.get(2)?,
                first_name: row.get(3)?,
                access: row.get::<_, i64>(4)? != 0,
                is_admin: row.get::<_, i64>(5)? != 0,
                session_epoch: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Saves a Telegram user's search profile and setup flag.
pub fn save_user_config(
    connection: &Connection,
    user_id: i64,
    profile_json: &str,
    setup_completed: bool,
) -> StorageResult<()> {
    connection.execute(
        "INSERT INTO user_configs(telegram_user_id,profile,setup_completed,updated_at) VALUES (?,?,?,?)
         ON CONFLICT(telegram_user_id) DO UPDATE SET profile=excluded.profile,
            setup_completed=excluded.setup_completed, updated_at=excluded.updated_at",
        params![user_id, profile_json, i64::from(setup_completed), timestamp()],
    )?;
    Ok(())
}

/// Loads a Telegram user's saved profile `(profile_json, setup_completed)`.
pub fn user_config(connection: &Connection, user_id: i64) -> StorageResult<Option<(String, bool)>> {
    Ok(connection
        .query_row(
            "SELECT profile, setup_completed FROM user_configs WHERE telegram_user_id=?",
            [user_id],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0)),
        )
        .optional()?)
}

/// Records a Mini App `query_id`; returns false when it was already used.
pub fn remember_query_id(
    connection: &Connection,
    query_id: &str,
    user_id: i64,
) -> StorageResult<bool> {
    let changed = connection.execute(
        "INSERT OR IGNORE INTO used_query_ids(query_id,user_id,seen_at) VALUES (?,?,?)",
        params![query_id, user_id, timestamp()],
    )?;
    Ok(changed > 0)
}

/// True when this Telegram update id was already processed successfully.
pub fn telegram_update_seen(connection: &Connection, update_id: i64) -> StorageResult<bool> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM telegram_updates WHERE update_id=?",
            [update_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Records a Telegram update id; returns false for duplicates.
pub fn remember_update(connection: &Connection, update_id: i64) -> StorageResult<bool> {
    let changed = connection.execute(
        "INSERT OR IGNORE INTO telegram_updates(update_id,received_at) VALUES (?,?)",
        params![update_id, timestamp()],
    )?;
    Ok(changed > 0)
}

/// Creates today's backup in `dir` (once per day) and keeps only the
/// newest `keep` daily files. Returns the path when a backup exists.
pub fn daily_backup(
    connection: &Connection,
    dir: &Path,
    keep: usize,
) -> StorageResult<Option<PathBuf>> {
    std::fs::create_dir_all(dir).map_err(|error| StorageError::Message(error.to_string()))?;
    let path = dir.join(format!("hunter-{}.sqlite3", Utc::now().format("%Y%m%d")));
    if !path.exists() {
        backup_to(connection, &path)?;
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|error| StorageError::Message(error.to_string()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().and_then(|extension| extension.to_str()) == Some("sqlite3")
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("hunter-"))
        })
        .collect();
    files.sort();
    while files.len() > keep.max(1) {
        let oldest = files.remove(0);
        let _ = std::fs::remove_file(oldest);
    }
    Ok(Some(path))
}

/// Writes a consistent SQLite backup to `path` via `VACUUM INTO`.
pub fn backup_to(connection: &Connection, path: &Path) -> StorageResult<()> {
    backup_with_check(connection, path)
}

/// VACUUM INTO a temporary sibling, verify SQLite integrity of the copy,
/// and only then atomically publish it at `path`.
fn backup_with_check(connection: &Connection, path: &Path) -> StorageResult<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| StorageError::Message(error.to_string()))?;
    }
    let temporary = path.with_extension("tmp");
    if temporary.exists() {
        std::fs::remove_file(&temporary)
            .map_err(|error| StorageError::Message(error.to_string()))?;
    }
    connection.execute("VACUUM INTO ?1", [temporary.to_string_lossy().as_ref()])?;
    let check = match Connection::open(&temporary) {
        Ok(check) => check,
        Err(error) => {
            let _ = std::fs::remove_file(&temporary);
            return Err(StorageError::Message(format!(
                "резервная копия не открывается: {error}"
            )));
        }
    };
    let integrity: String = check
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            StorageError::Message(format!("проверка резервной копии не удалась: {error}"))
        })?;
    drop(check);
    if !integrity.eq_ignore_ascii_case("ok") {
        let _ = std::fs::remove_file(&temporary);
        return Err(StorageError::Message(format!(
            "резервная копия повреждена: {integrity}"
        )));
    }
    if path.exists() {
        std::fs::remove_file(path).map_err(|error| StorageError::Message(error.to_string()))?;
    }
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        StorageError::Message(error.to_string())
    })?;
    Ok(())
}

/// Path helper used by callers that only have the database file.
pub fn database_dir(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// One persistent background market refresh job.
#[derive(Debug, Clone)]
pub struct MarketJob {
    pub id: i64,
    pub dedupe_key: String,
    pub base_model_key: String,
    pub model_key: String,
    pub product_type: String,
    pub category_id: Option<i64>,
    pub query: String,
    pub city: String,
    pub listing_id: Option<i64>,
    pub run_id: Option<i64>,
    pub owner_user_id: Option<i64>,
    pub priority: i64,
    pub status: String,
    pub attempts: i64,
    pub max_attempts: i64,
    pub coalesced_count: i64,
    pub next_attempt_at: Option<String>,
    pub last_error: Option<String>,
    pub last_http_status: Option<i64>,
    pub target_snapshot: String,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewMarketJob {
    pub dedupe_key: String,
    pub base_model_key: String,
    pub model_key: String,
    pub product_type: String,
    pub category_id: Option<i64>,
    pub query: String,
    pub city: String,
    pub listing_id: Option<i64>,
    pub run_id: Option<i64>,
    pub owner_user_id: Option<i64>,
    pub priority: i64,
    pub max_attempts: i64,
    pub target_snapshot: String,
    pub olx_id: Option<String>,
    pub listing_url: String,
}

fn market_job_from_row(row: &Row<'_>) -> rusqlite::Result<MarketJob> {
    Ok(MarketJob {
        id: row.get(0)?,
        dedupe_key: row.get(1)?,
        base_model_key: row.get(2)?,
        model_key: row.get(3)?,
        product_type: row.get(4)?,
        category_id: row.get(5)?,
        query: row.get(6)?,
        city: row.get(7)?,
        listing_id: row.get(8)?,
        run_id: row.get(9)?,
        owner_user_id: row.get(10)?,
        priority: row.get(11)?,
        status: row.get(12)?,
        attempts: row.get(13)?,
        max_attempts: row.get(14)?,
        coalesced_count: row.get(15)?,
        next_attempt_at: row.get(16)?,
        last_error: row.get(17)?,
        last_http_status: row.get(18)?,
        target_snapshot: row.get(19)?,
        created_at: row.get(20)?,
        updated_at: row.get(21)?,
        finished_at: row.get(22)?,
    })
}

const MARKET_JOB_COLUMNS: &str = "id, dedupe_key, base_model_key, model_key, product_type,
    category_id, query, city, listing_id, run_id, owner_user_id, priority, status, attempts,
    max_attempts, coalesced_count, next_attempt_at, last_error, last_http_status,
    target_snapshot, created_at, updated_at, finished_at";

/// Embraces a new market refresh into the persistent queue. Duplicate requests
/// for the same base model, city and search expression coalesce before queueing.
pub fn enqueue_market_job(
    connection: &mut Connection,
    job: NewMarketJob,
) -> StorageResult<(i64, bool)> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut priority = job.priority;
    if let Some(run_id) = job.run_id {
        let watched: bool = transaction
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM watches WHERE run_id=? AND active=1)",
                [run_id],
                |row| row.get(0),
            )
            .unwrap_or(false);
        if watched {
            priority = priority.min(10);
        }
    }
    let favorite: bool = if let Some(olx_id) = job.olx_id.as_deref() {
        transaction
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM listings l
                    LEFT JOIN user_favorites f ON f.listing_id=l.id
                    WHERE (l.olx_id=? OR l.url=?)
                      AND (l.favorite=1 OR f.telegram_user_id IS NOT NULL)
                 )",
                params![olx_id, job.listing_url],
                |row| row.get(0),
            )
            .unwrap_or(false)
    } else {
        transaction
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM listings l
                    LEFT JOIN user_favorites f ON f.listing_id=l.id
                    WHERE l.url=? AND (l.favorite=1 OR f.telegram_user_id IS NOT NULL)
                 )",
                [&job.listing_url],
                |row| row.get(0),
            )
            .unwrap_or(false)
    };
    if favorite {
        priority = priority.min(20);
    }
    let existing: Option<i64> = transaction
        .query_row(
            "SELECT id FROM market_jobs
             WHERE dedupe_key=? AND status IN ('pending','running','retry')
             ORDER BY id LIMIT 1",
            [&job.dedupe_key],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        transaction.execute(
            "UPDATE market_jobs SET priority=MIN(priority, ?), coalesced_count=coalesced_count+1,
                updated_at=? WHERE id=?",
            params![priority, now, id],
        )?;
        transaction.commit()?;
        return Ok((id, true));
    }
    transaction.execute(
        "INSERT INTO market_jobs(dedupe_key, base_model_key, model_key, product_type, category_id,
            query, city, listing_id, run_id, owner_user_id, priority, status, attempts,
            max_attempts, coalesced_count, next_attempt_at, target_snapshot, created_at, updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?,?, 'pending', 0, ?, 0, ?, ?, ?, ?)",
        params![
            job.dedupe_key,
            job.base_model_key,
            job.model_key,
            job.product_type,
            job.category_id,
            job.query,
            job.city,
            job.listing_id,
            job.run_id,
            job.owner_user_id,
            priority,
            job.max_attempts,
            now,
            job.target_snapshot,
            now,
            now
        ],
    )?;
    let id = transaction.last_insert_rowid();
    transaction.commit()?;
    Ok((id, false))
}

/// At worker startup jobs left in `running` by a crash are resurrected as
/// retries rather than lost.
pub fn recover_market_jobs(connection: &Connection) -> StorageResult<usize> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    let count = connection.execute(
        "UPDATE market_jobs SET status='retry', next_attempt_at=?,
            last_error=COALESCE(last_error, 'Фоновый обработчик был перезапущен'),
            locked_by=NULL, locked_until=NULL, updated_at=?
         WHERE status='running'",
        params![now, now],
    )?;
    Ok(count)
}

/// Claims the highest-priority due job and marks it as running.
pub fn claim_next_market_job(
    connection: &mut Connection,
    worker_id: &str,
) -> StorageResult<Option<MarketJob>> {
    let now_dt = Utc::now();
    let now = now_dt.to_rfc3339_opts(SecondsFormat::Micros, false);
    let locked_until =
        (now_dt + chrono::Duration::minutes(10)).to_rfc3339_opts(SecondsFormat::Micros, false);
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let row: Option<MarketJob> = transaction
        .query_row(
            &format!(
                "SELECT {MARKET_JOB_COLUMNS} FROM market_jobs
                 WHERE status IN ('pending','retry')
                   AND (next_attempt_at IS NULL OR next_attempt_at<=?)
                 ORDER BY priority ASC, COALESCE(next_attempt_at, created_at), id
                 LIMIT 1"
            ),
            [&now],
            market_job_from_row,
        )
        .optional()?;
    let Some(mut job) = row else {
        transaction.commit()?;
        return Ok(None);
    };
    transaction.execute(
        "UPDATE market_jobs SET status='running', attempts=attempts+1,
            locked_by=?, locked_until=?, updated_at=? WHERE id=?",
        params![worker_id, locked_until, now, job.id],
    )?;
    job.status = "running".into();
    job.attempts += 1;
    let _ = &job;
    transaction.commit()?;
    Ok(Some(job))
}

pub fn complete_market_job(connection: &Connection, job_id: i64) -> StorageResult<()> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    connection.execute(
        "UPDATE market_jobs SET status='done', locked_by=NULL, locked_until=NULL,
            last_error=NULL, finished_at=?, updated_at=? WHERE id=?",
        params![now, now, job_id],
    )?;
    Ok(())
}

/// Records a retry/failure. `charge_attempt=false` keeps rate-limit
/// reschedules from exhausting the attempt budget.
pub fn retry_market_job(
    connection: &Connection,
    job_id: i64,
    next_attempt_at: &str,
    error: &str,
    http_status: Option<i64>,
    charge_attempt: bool,
) -> StorageResult<String> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    let (attempts, max_attempts): (i64, i64) = connection.query_row(
        "SELECT attempts, max_attempts FROM market_jobs WHERE id=?",
        [job_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let attempts = if charge_attempt {
        attempts
    } else {
        attempts.saturating_sub(1).max(0)
    };
    let status = if charge_attempt && attempts >= max_attempts {
        "failed"
    } else {
        "retry"
    };
    let finished = (status == "failed").then_some(now.as_str());
    connection.execute(
        "UPDATE market_jobs SET status=?, attempts=?, next_attempt_at=?, last_error=?,
            last_http_status=?, locked_by=NULL, locked_until=NULL, updated_at=?, finished_at=?
         WHERE id=?",
        params![
            status,
            attempts,
            next_attempt_at,
            error,
            http_status,
            now,
            finished,
            job_id
        ],
    )?;
    Ok(status.into())
}

pub fn full_market_job(connection: &Connection, job_id: i64) -> StorageResult<Option<MarketJob>> {
    Ok(connection
        .query_row(
            &format!("SELECT {MARKET_JOB_COLUMNS} FROM market_jobs WHERE id=?"),
            [job_id],
            market_job_from_row,
        )
        .optional()?)
}

/// Next moment when the hourly refresh budget has room.
pub fn market_refresh_next_window(connection: &Connection) -> StorageResult<String> {
    let now = Utc::now();
    let cutoff = (now - chrono::Duration::hours(1)).to_rfc3339_opts(SecondsFormat::Micros, false);
    let oldest: Option<String> = connection.query_row(
        "SELECT min(created_at) FROM market_refresh_log WHERE created_at>=?",
        [&cutoff],
        |row| row.get(0),
    )?;
    let next = oldest
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(&text).ok())
        .map(|date| date.with_timezone(&Utc) + chrono::Duration::hours(1))
        .filter(|next| *next > now)
        .unwrap_or(now + chrono::Duration::seconds(1));
    Ok(next.to_rfc3339_opts(SecondsFormat::Micros, false))
}

/// Persistent queue diagnostics for the admin panel.
pub fn market_job_stats(connection: &Connection, now: &str) -> StorageResult<Value> {
    let mut by_status = serde_json::Map::new();
    {
        let mut statement =
            connection.prepare("SELECT status, count(*) FROM market_jobs GROUP BY status")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (status, count) = row?;
            by_status.insert(status, serde_json::json!(count));
        }
    }
    let pending: i64 = connection.query_row(
        "SELECT count(*) FROM market_jobs WHERE status IN ('pending','retry')",
        [],
        |row| row.get(0),
    )?;
    let due: i64 = connection.query_row(
        "SELECT count(*) FROM market_jobs WHERE status IN ('pending','retry')
            AND (next_attempt_at IS NULL OR next_attempt_at<=?)",
        [now],
        |row| row.get(0),
    )?;
    let running: i64 = connection.query_row(
        "SELECT count(*) FROM market_jobs WHERE status='running'",
        [],
        |row| row.get(0),
    )?;
    let done: i64 = connection.query_row(
        "SELECT count(*) FROM market_jobs WHERE status='done'",
        [],
        |row| row.get(0),
    )?;
    let failed: i64 = connection.query_row(
        "SELECT count(*) FROM market_jobs WHERE status='failed'",
        [],
        |row| row.get(0),
    )?;
    let coalesced: i64 = connection.query_row(
        "SELECT COALESCE(sum(coalesced_count),0) FROM market_jobs",
        [],
        |row| row.get(0),
    )?;
    let retries: i64 = connection.query_row(
        "SELECT COALESCE(sum(CASE WHEN attempts>1 THEN attempts-1 ELSE 0 END),0) FROM market_jobs",
        [],
        |row| row.get(0),
    )?;
    let (next_attempt, last_error): (Option<String>, Option<String>) = connection.query_row(
        "SELECT (SELECT min(next_attempt_at) FROM market_jobs WHERE status IN ('pending','retry')),
                (SELECT last_error FROM market_jobs WHERE last_error IS NOT NULL
                 ORDER BY updated_at DESC, id DESC LIMIT 1)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let (last_started, last_finished): (Option<String>, Option<String>) = connection.query_row(
        "SELECT (SELECT max(updated_at) FROM market_jobs WHERE status='running'),
                (SELECT max(finished_at) FROM market_jobs WHERE finished_at IS NOT NULL)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(serde_json::json!({
        "pending": pending,
        "due": due,
        "running": running,
        "done": done,
        "failed": failed,
        "coalesced": coalesced,
        "retries": retries,
        "by_status": by_status,
        "next_retry_at": next_attempt,
        "last_error": last_error,
        "last_started_at": last_started,
        "last_finished_at": last_finished,
        "processed": done,
    }))
}

#[cfg(test)]
#[path = "storage_v6_tests.rs"]
mod v6_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hunter.sqlite3");
        (dir, path)
    }

    #[test]
    fn unchanged_observation_skips_frequent_reseen_writes() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        let mut row = MarketObservationRow {
            url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
            olx_id: Some("1".into()),
            model_key: "gpu:rtx:4070".into(),
            base_model_key: Some("gpu:rtx:4070".into()),
            product_type: "gpu".into(),
            category_id: Some(38),
            specs_json: "{}".into(),
            identity_json: "{}".into(),
            recognition_version: 6,
            city: Some("Алматы".into()),
            price_kzt: 250_000,
            published_at: Some("2026-12-24T09:00:00+00:00".into()),
            seller_id: Some("s1".into()),
            snapshot: "{\"title\":\"RTX 4070\"}".into(),
            source: "search".into(),
            observed_at: "2026-12-24T10:00:00.000000+00:00".into(),
            last_seen_at: "2026-12-24T10:00:00.000000+00:00".into(),
            expires_at: "2027-01-23T10:00:00.000000+00:00".into(),
        };
        assert!(upsert_market_observation(&connection, &row).unwrap());
        row.last_seen_at = "2026-12-24T10:01:00.000000+00:00".into();
        row.expires_at = "2027-01-23T10:01:00.000000+00:00".into();
        assert!(!upsert_market_observation(&connection, &row).unwrap());
        assert_eq!(
            all_market_observations(&connection).unwrap()[0].last_seen_at,
            "2026-12-24T10:00:00.000000+00:00"
        );
        row.last_seen_at = "2026-12-24T12:00:00.000000+00:00".into();
        row.expires_at = "2027-01-23T12:00:00.000000+00:00".into();
        upsert_market_observation(&connection, &row).unwrap();
        assert_eq!(
            all_market_observations(&connection).unwrap()[0].last_seen_at,
            "2026-12-24T12:00:00.000000+00:00"
        );
        row.snapshot = "{\"title\":\"RTX 4070 Ti\"}".into();
        row.last_seen_at = "2026-12-24T12:01:00.000000+00:00".into();
        assert!(upsert_market_observation(&connection, &row).unwrap());
        row.recognition_version += 1;
        assert!(upsert_market_observation(&connection, &row).unwrap());
        row.last_seen_at = "2026-12-24T18:00:59+05:00".into();
        assert!(!upsert_market_observation(&connection, &row).unwrap());
        row.last_seen_at = "2026-12-24T18:01:00+05:00".into();
        assert!(upsert_market_observation(&connection, &row).unwrap());
        assert_eq!(
            all_market_observations(&connection).unwrap()[0].last_seen_at,
            "2026-12-24T18:01:00+05:00"
        );
    }

    fn listing(index: i64) -> Listing {
        Listing {
            url: format!("https://www.olx.kz/d/obyavlenie/x-ID{index}.html"),
            title: format!("ThinkPad {index}"),
            price_kzt: Some(170_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            ..Default::default()
        }
    }

    #[test]
    fn market_sample_prefers_model_bucket_over_generic_city() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"телефон\"\ncity = \"Алматы\"\nmax_price_kzt = 900000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        for index in 0..9 {
            let mut item = listing(100 + index);
            item.title = format!("iPhone 12 Pro Max 128GB {index}");
            item.price_kzt = Some(110_000 + index * 2_000);
            item.seller_id = Some(format!("seller-{index}"));
            item.attributes
                .insert("state".into(), serde_json::json!("Б/у"));
            save_item(&mut connection, run_id, &item, None, None, None, false).unwrap();
        }
        for index in 0..15 {
            let mut item = listing(200 + index);
            item.title = format!("Смартфон Redmi {index}");
            item.price_kzt = Some(30_000 + index * 1_000);
            save_item(&mut connection, run_id, &item, None, None, None, false).unwrap();
        }
        let mut target_attributes = serde_json::Map::new();
        target_attributes.insert("state".into(), serde_json::json!("Б/у"));
        let (prices, scope, min_count) = market_sample(
            &connection,
            "Алматы",
            "телефон",
            "iPhone 12 Pro Max 128 GB",
            &target_attributes,
            "",
        )
        .unwrap();
        assert_eq!(scope, "model_memory_city");
        assert_eq!(min_count, 8);
        assert_eq!(prices.len(), 9);
        let stats = crate::market::market_stats_min(&prices, scope, min_count).unwrap();
        assert!(stats.median > 100_000, "median {}", stats.median);
    }

    #[test]
    fn persisted_market_stats_are_returned_by_listing_rows() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config = Config::from_toml("query = \"iPhone 15\"\ncity = \"Алматы\"\n").unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let item = listing(1);
        let stats = crate::market::MarketStats {
            median: 300_000,
            low: 280_000,
            high: 320_000,
            count: 9,
            scope: "model_memory_city".into(),
            comparability: "medium".into(),
        };
        let market = crate::market::MarketAssessment {
            version: crate::market::MARKET_VERSION,
            status: "ok".into(),
            stats: Some(stats),
            found: 9,
            required: crate::market::MIN_SAMPLES,
            model_key: Some("smartphone:apple:iphone:15|storage=128".into()),
            model_label: Some("Apple iPhone 15 · 128 ГБ".into()),
            city: "Алматы".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            source: "observations".into(),
            samples: vec![],
            excluded_count: 0,
            excluded_reasons: Default::default(),
            message: None,
            target_price_kzt: Some(300_000),
            delta_kzt: Some(0),
            delta_percent: Some(0.0),
            city_bucket: None,
            country_bucket: None,
            expires_at: None,
            product_type: Some("smartphone".into()),
            identity: None,
            similar_products: Vec::new(),
            component_estimate: None,
        };
        let market_json = serde_json::to_string(&market).unwrap();
        save_item_with_market(
            &mut connection,
            run_id,
            &item,
            None,
            None,
            None,
            false,
            Some(&market_json),
        )
        .unwrap();
        let query = ListingQuery {
            run_id: Some(run_id),
            favorites: false,
            included_only: false,
            limit: 10,
            offset: 0,
            sort: ListingSort::default(),
            owner_user_id: None,
            title: None,
            min_price_kzt: None,
            max_price_kzt: None,
            clarify_only: false,
            ..Default::default()
        };
        let mut rows = listing_rows(&connection, &query).unwrap();
        assert_eq!(rows[0].market.as_ref(), Some(&market));
        // Enrichment keeps the stored assessment instead of replacing it.
        enrich_listing_rows(&connection, &mut rows, None).unwrap();
        assert_eq!(
            rows[0]
                .market
                .as_ref()
                .unwrap()
                .stats
                .as_ref()
                .unwrap()
                .median,
            300_000
        );
    }

    #[test]
    fn stale_analysis_is_excluded_from_recommendations_and_notifications() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config = Config::from_toml("query = \"iPhone 15\"\ncity = \"Алматы\"\n").unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let item = listing(1);
        let result = r#"{"score":9,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        let listing_id = save_item(
            &mut connection,
            run_id,
            &item,
            None,
            None,
            Some(result),
            true,
        )
        .unwrap()
        .unwrap();
        connection
            .execute(
                "UPDATE run_items SET result_stale=1 WHERE run_id=? AND listing_id=?",
                params![run_id, listing_id],
            )
            .unwrap();
        let included = listing_rows(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                included_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(included.is_empty());
        let all = listing_rows(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].analysis_stale);
        assert!(!all[0].included);
        assert!(unnotified_items(&connection, run_id).unwrap().is_empty());
        assert!(
            notify_item(&connection, run_id, listing_id)
                .unwrap()
                .is_none()
        );
        let summaries = run_summaries(&connection, Some(run_id), 1, None).unwrap();
        assert_eq!(summaries[0].included, 0);
        assert_eq!(summaries[0].stale, 1);
    }

    #[test]
    fn saved_profiles_are_owner_scoped() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        let first = save_saved_profile(
            &connection,
            Some(42),
            "ThinkPad",
            "{\"query\":\"ThinkPad\"}",
        )
        .unwrap();
        let second =
            save_saved_profile(&connection, Some(73), "iPhone", "{\"query\":\"iPhone\"}").unwrap();
        // Same name for the same owner updates instead of duplicating.
        let updated =
            save_saved_profile(&connection, Some(42), "ThinkPad", "{\"query\":\"T14\"}").unwrap();
        assert_eq!(first, updated);
        let own = list_saved_profiles(&connection, Some(42)).unwrap();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].profile["query"], "T14");
        assert_eq!(list_saved_profiles(&connection, Some(73)).unwrap().len(), 1);
        // Another owner cannot delete this profile.
        assert!(!delete_saved_profile(&connection, Some(73), second + 100).unwrap());
        assert!(!delete_saved_profile(&connection, Some(73), first).unwrap());
        assert!(delete_saved_profile(&connection, Some(42), first).unwrap());
        assert!(
            list_saved_profiles(&connection, Some(42))
                .unwrap()
                .is_empty()
        );
        assert_eq!(list_saved_profiles(&connection, None).unwrap().len(), 0);
    }

    #[test]
    fn expired_market_assessment_is_stale_and_excluded_from_rows_and_notifications() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config = Config::from_toml("query = \"iPhone 15\"\ncity = \"Алматы\"\n").unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let item = listing(1);
        let market_json = serde_json::json!({
            "version": crate::market::MARKET_VERSION,
            "status": "ok",
            "stats": {
                "median": 300000, "low": 280000, "high": 320000, "count": 12,
                "scope": "model_memory_city", "comparability": "medium"
            },
            "found": 12,
            "required": 8,
            "model_key": "smartphone:apple:iphone:15|storage=128",
            "model_label": "Apple iPhone 15 · 128 ГБ",
            "city": "Алматы",
            "updated_at": "2026-01-01T00:00:00+00:00",
            "source": "observations",
            "samples": [],
            "expires_at": "2000-01-01T00:00:00.000000+00:00"
        })
        .to_string();
        let result = r#"{"score":9,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        save_item_with_market(
            &mut connection,
            run_id,
            &item,
            None,
            None,
            Some(result),
            true,
            Some(&market_json),
        )
        .unwrap();
        let all = listing_feed(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(all.len(), 1);
        assert!(all[0].analysis_stale);
        assert!(!all[0].included);
        let market = all[0].market.as_ref().unwrap();
        assert_eq!(market.status, "insufficient");
        assert!(market.stats.is_none());
        assert!(
            market
                .message
                .as_deref()
                .unwrap_or_default()
                .contains("истёк")
        );
        let included = listing_feed(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                included_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            included.is_empty(),
            "expired median result must not enter shortlist"
        );
        assert!(unnotified_items(&connection, run_id).unwrap().is_empty());
        assert!(
            notify_item(&connection, run_id, all[0].id)
                .unwrap()
                .is_none()
        );
        assert!(!run_item_freshly_included(&connection, run_id, all[0].id).unwrap());
        let exported = export_rows(&connection, run_id).unwrap();
        assert!(exported.is_empty());
    }

    #[test]
    fn watches_interrupted_by_sqlite_lock_are_selected_for_restore() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        save_watch(&connection, 42, Some(1), "{}", 120, true).unwrap();
        set_watch_inactive(&connection, 42, "error", Some("database is locked")).unwrap();
        let rows = watches_to_restore(&connection).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].owner_user_id, 42);
        let problem = watch_problem(&connection).unwrap().unwrap();
        assert_eq!(problem.last_status, "error");
        set_watch_inactive(&connection, 42, "stopped", None).unwrap();
        assert!(watches_to_restore(&connection).unwrap().is_empty());
        assert!(watch_problem(&connection).unwrap().is_none());
    }

    #[test]
    fn migration_v15_reindexes_observations_and_preserves_all_user_data() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let snapshot = serde_json::json!({
            "url": "https://www.olx.kz/d/obyavlenie/legacy-thinkpad-ID1.html",
            "title": "Новый Сенсорный ThinkPad T14/ Ultra 7 / 2026г/ 32:GB:Озу",
            "price_kzt": 725000,
            "city": "Алматы",
            "published_at": "2026-12-10T10:00:00Z",
            "description": "",
            "attributes": {"laptop_manufacturer": "Lenovo", "state": "Б/у"},
            "market_eligible": true
        })
        .to_string();
        let old_result = r#"{"score":9,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
        {
            let connection = connect(&path).unwrap();
            connection
                .execute_batch(&format!(
                    "INSERT INTO runs(id,started_at,status,profile)
                     VALUES (1,'2026-01-01T00:00:00Z','completed',
                             '{{\"query\":\"ThinkPad T14\",\"city\":\"Алматы\"}}');
                     INSERT INTO listings(id,url,first_seen,last_seen,favorite,olx_id)
                     VALUES (1,'https://www.olx.kz/d/obyavlenie/legacy-thinkpad-ID1.html',
                             '2026-01-01','2026-01-01',1,'1');
                     INSERT INTO listing_history(listing_id,run_id,recorded_at,price_kzt,snapshot,result,included,reason)
                     VALUES (1,1,'2026-01-01T00:00:00Z',725000,'{snapshot}','{old_result}',1,NULL);
                     INSERT INTO delivered_listings(recipient_user_id,listing_id,price_kzt,delivered_at)
                     VALUES (42,1,700000,'2026-01-02T00:00:00Z');
                     INSERT INTO saved_profiles(id,owner_user_id,name,profile,created_at,updated_at)
                     VALUES (1,42,'Мой профиль','{{}}','2026-01-01','2026-01-01');
                     INSERT INTO user_configs(telegram_user_id,profile,setup_completed,updated_at)
                     VALUES (42,'{{}}',1,'2026-01-01');
                     INSERT INTO watches(owner_user_id,run_id,profile,interval_seconds,active,last_status,created_at,updated_at)
                     VALUES (42,1,'{{}}',120,1,'running','2026-01-01','2026-01-01');
                     INSERT INTO app_settings(key,value) VALUES ('market_backfill_version','4');
                     INSERT INTO run_items(run_id,listing_id,snapshot,result,included,market_version,
                         result_revision,result_stale,notified,base_model_key,model_key,category)
                     VALUES (1,1,'{snapshot}','{old_result}',1,4,8,0,1,NULL,NULL,'other');
                     INSERT INTO market_observations(model_key,base_model_key,url,olx_id,city,price_kzt,
                         published_at,seller_id,snapshot,source,observed_at,last_seen_at,expires_at)
                     VALUES ('laptop:lenovo:thinkpad:|ram=7|storage=2026',
                             'laptop:lenovo:thinkpad:', 'https://www.olx.kz/d/obyavlenie/legacy-thinkpad-ID1.html',
                             '1','Алматы',725000,'2026-12-10T10:00:00Z',NULL,
                             '{snapshot}','legacy','2026-12-10T10:00:00Z','2026-12-10T10:00:00Z','2099-01-01T00:00:00Z');
                     PRAGMA user_version=14;"
                ))
                .unwrap();
        }
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        assert_eq!(schema_version(&connection).unwrap(), SCHEMA_VERSION);
        crate::market::ensure_market_backfill(&mut connection).unwrap();
        let counts = |table: &str| -> i64 {
            connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap()
        };
        assert_eq!(counts("listing_history"), 1);
        assert_eq!(counts("delivered_listings"), 1);
        assert_eq!(counts("saved_profiles"), 1);
        assert_eq!(counts("user_configs"), 1);
        assert_eq!(counts("watches"), 1);
        assert_eq!(
            connection
                .query_row("SELECT favorite FROM listings WHERE id=1", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
        let (model_key, base_model_key, snapshot): (String, Option<String>, String) = connection
            .query_row(
                "SELECT model_key, base_model_key, snapshot FROM market_observations LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert!(!model_key.contains("2026"), "{model_key}");
        assert!(!model_key.contains("ram=7"), "{model_key}");
        assert_eq!(
            base_model_key.as_deref(),
            Some("laptop:lenovo:thinkpad:t14")
        );
        assert!(!snapshot.contains("\"storage=2026\""));
        let (base, model, category): (Option<String>, Option<String>, String) = connection
            .query_row(
                "SELECT base_model_key, model_key, category FROM run_items WHERE run_id=1 AND listing_id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(base.as_deref(), Some("laptop:lenovo:thinkpad:t14"));
        assert!(!model.as_deref().unwrap_or_default().contains("2026"));
        assert_eq!(category, "laptop");
        let (result, stale, market_version, market_json): (String, i64, i64, String) = connection
            .query_row(
                "SELECT result, result_stale, market_version, market_json
                 FROM run_items WHERE run_id=1 AND listing_id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert!(result.contains("old"));
        assert_eq!(
            stale, 1,
            "old AI results must become stale without paid reanalysis"
        );
        assert_eq!(market_version, i64::from(crate::market::MARKET_VERSION));
        let assessment: crate::market::MarketAssessment =
            serde_json::from_str(&market_json).unwrap();
        assert_eq!(assessment.version, crate::market::MARKET_VERSION);
        assert_eq!(
            connection
                .query_row(
                    "SELECT notified FROM run_items WHERE run_id=1 AND listing_id=1",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            1,
            "migration must not reset delivered notification state"
        );
    }

    #[test]
    fn migration_v14_marks_old_results_stale_and_rebuilds_cache() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        {
            let connection = connect(&path).unwrap();
            connection
                .execute_batch(
                    "DROP TABLE market_cache;
                     CREATE TABLE market_cache (
                         model_key TEXT NOT NULL,
                         city TEXT NOT NULL,
                         assessment_json TEXT NOT NULL,
                         computed_at TEXT NOT NULL,
                         expires_at TEXT NOT NULL,
                         PRIMARY KEY (model_key, city)
                     );
                     INSERT INTO runs(id,started_at,status,profile)
                     VALUES (1,'2026-01-01','completed','{}');
                     INSERT INTO listings(id,url,first_seen,last_seen)
                     VALUES (1,'https://www.olx.kz/d/obyavlenie/x-ID1.html','2026-01-01','2026-01-01');
                     INSERT INTO run_items(run_id,listing_id,snapshot,result,included)
                     VALUES (1,1,'{}','{\"score\":9,\"summary\":\"old\",\"pros\":[],\"risks\":[],\"verdict\":\"inspect\"}',1);
                     PRAGMA user_version=13;",
                )
                .unwrap();
        }
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        assert_eq!(schema_version(&connection).unwrap(), SCHEMA_VERSION);
        let stale: i64 = connection
            .query_row("SELECT result_stale FROM run_items", [], |row| row.get(0))
            .unwrap();
        assert_eq!(stale, 1);
        let columns: Vec<String> = connection
            .prepare("PRAGMA table_info(market_cache)")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(columns.contains(&"base_model_key".to_string()));
        assert!(columns.contains(&"refreshed_at".to_string()));
    }

    #[test]
    fn initialize_is_idempotent_and_keeps_rows() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        assert_eq!(schema_version(&connection).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn migrates_a_legacy_database_with_backup() {
        let (dir, path) = temp_db();
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute(
                    "CREATE TABLE listings (id INTEGER PRIMARY KEY, url TEXT UNIQUE, first_seen TEXT, last_seen TEXT)",
                    [],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO listings VALUES(1, 'https://www.olx.kz/d/example-ID1.html', 'a', 'b')",
                    [],
                )
                .unwrap();
        }
        initialize(&path).unwrap();
        assert!(dir.path().join("hunter.sqlite3.pre-web.bak").exists());
        let connection = connect(&path).unwrap();
        let (url, favorite): (String, i64) = connection
            .query_row("SELECT url, favorite FROM listings WHERE id=1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .unwrap();
        assert_eq!(url, "https://www.olx.kz/d/example-ID1.html");
        assert_eq!(favorite, 0);
    }

    #[test]
    fn records_runs_and_items() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let first = save_item(
            &mut connection,
            run_id,
            &listing(1),
            None,
            Some("{\"a\":1}"),
            None,
            false,
        )
        .unwrap();
        assert!(first.is_some());
        let again = save_item(
            &mut connection,
            run_id,
            &listing(1),
            None,
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(again, None);
        let summaries = run_summaries(&connection, Some(run_id), 1, None).unwrap();
        assert_eq!(summaries[0].saved, 1);
        assert_eq!(summaries[0].pending, 1);
        assert_eq!(summaries[0].profile["query"], "ThinkPad");
    }

    #[test]
    fn reserves_attempts_within_the_daily_budget() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let listing_id = save_item(
            &mut connection,
            run_id,
            &listing(1),
            None,
            Some("{}"),
            None,
            false,
        )
        .unwrap()
        .unwrap();
        assert!(
            reserve_attempt(&mut connection, run_id, listing_id, "key", 1)
                .unwrap()
                .is_some()
        );
        assert!(
            reserve_attempt(&mut connection, run_id, listing_id, "key", 1)
                .unwrap()
                .is_none()
        );
        // Zero per-day budget means unlimited.
        assert!(
            reserve_attempt(&mut connection, run_id, listing_id, "key", 0)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn recovers_reserved_attempts_as_ambiguous() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let listing_id = save_item(
            &mut connection,
            run_id,
            &listing(1),
            None,
            Some("{}"),
            None,
            false,
        )
        .unwrap()
        .unwrap();
        let attempt = reserve_attempt(&mut connection, run_id, listing_id, "key", 10)
            .unwrap()
            .unwrap();
        recover_runs(&mut connection, Some(run_id)).unwrap();
        let outcome: String = connection
            .query_row(
                "SELECT outcome FROM attempts WHERE id=?",
                [attempt],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(outcome, "ambiguous");
    }

    #[test]
    fn lists_items_with_pagination_and_sorting() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        for index in 1..=3 {
            let item = Listing {
                price_kzt: Some(index * 100),
                ..listing(index)
            };
            let result = format!(
                r#"{{"score": {index}, "summary": "ok", "pros": [], "risks": [], "verdict": "inspect"}}"#
            );
            save_item(
                &mut connection,
                run_id,
                &item,
                None,
                None,
                Some(&result),
                index == 3,
            )
            .unwrap();
        }
        let newest = listing_rows(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                limit: 2,
                sort: ListingSort::Newest,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(newest.len(), 2);
        assert_eq!(newest[0].listing["price_kzt"], 300);
        let by_score = listing_rows(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                sort: ListingSort::Score,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_score[0].analysis.as_ref().unwrap()["score"], 3);
        let included = listing_rows(
            &connection,
            &ListingQuery {
                run_id: Some(run_id),
                included_only: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(included.len(), 1);
        assert_eq!(included[0].listing["price_kzt"], 300);
    }

    #[test]
    fn filters_before_paginating_runs_and_favorites() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config = Config::from_toml("query = \"Ноутбук\"\ncity = \"Алматы\"\n").unwrap();
        let run_id = start_run(&mut connection, &config, Some(11)).unwrap();
        for index in 1..=30 {
            let item = Listing {
                title: if index <= 3 {
                    "НОУТБУК"
                } else {
                    "Клавиатура"
                }
                .into(),
                price_kzt: Some(index * 100),
                ..listing(index)
            };
            let id = save_item(
                &mut connection,
                run_id,
                &item,
                None,
                None,
                Some(r#"{"verdict":"clarify"}"#),
                false,
            )
            .unwrap()
            .unwrap();
            set_favorite(&mut connection, id, true, Some(11)).unwrap();
        }
        for favorites in [false, true] {
            let mut query = ListingQuery {
                favorites,
                run_id: Some(run_id),
                owner_user_id: Some(11),
                title: Some("ноутбук".into()),
                min_price_kzt: Some(200),
                max_price_kzt: Some(300),
                clarify_only: true,
                limit: 1,
                sort: ListingSort::PriceAsc,
                ..Default::default()
            };
            assert_eq!(
                listing_rows(&connection, &query).unwrap()[0].listing["price_kzt"],
                200
            );
            query.offset = 1;
            assert_eq!(
                listing_rows(&connection, &query).unwrap()[0].listing["price_kzt"],
                300
            );
            query.offset = 2;
            assert!(listing_rows(&connection, &query).unwrap().is_empty());
        }
    }

    #[test]
    fn telegram_favorite_is_visible_only_to_its_owner() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config = Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\n").unwrap();
        let first = start_run(&mut connection, &config, Some(11)).unwrap();
        let second = start_run(&mut connection, &config, Some(22)).unwrap();
        let id = save_item(&mut connection, first, &listing(1), None, None, None, false)
            .unwrap()
            .unwrap();
        save_item(
            &mut connection,
            second,
            &listing(1),
            None,
            None,
            None,
            false,
        )
        .unwrap();
        set_favorite(&mut connection, id, true, Some(11)).unwrap();

        for (owner, run_id, expected) in [(11, first, true), (22, second, false)] {
            let rows = listing_rows(
                &connection,
                &ListingQuery {
                    run_id: Some(run_id),
                    owner_user_id: Some(owner),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(rows[0].favorite, expected);
        }
        set_favorite(&mut connection, id, false, Some(11)).unwrap();
        assert!(
            !listing_rows(
                &connection,
                &ListingQuery {
                    run_id: Some(first),
                    owner_user_id: Some(11),
                    ..Default::default()
                }
            )
            .unwrap()[0]
                .favorite
        );
    }

    #[test]
    fn backup_to_writes_a_readable_copy() {
        let (dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        let backup = dir.path().join("backups").join("hunter-copy.sqlite3");
        backup_to(&connection, &backup).unwrap();
        let copy = connect(&backup).unwrap();
        assert_eq!(schema_version(&copy).unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn telegram_access_grant_and_revoke_cycle() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        upsert_telegram_user(&connection, 42, 42, Some("alice"), Some("Alice"), false).unwrap();
        let mut user = telegram_user(&connection, 42).unwrap().unwrap();
        assert!(!user.access);
        assert_eq!(user.session_epoch, 0);
        assert!(set_telegram_access(&connection, 42, true).unwrap());
        user = telegram_user(&connection, 42).unwrap().unwrap();
        assert!(user.access);
        assert_eq!(user.session_epoch, 0);
        assert!(set_telegram_access(&connection, 42, false).unwrap());
        user = telegram_user(&connection, 42).unwrap().unwrap();
        assert!(!user.access);
        assert_eq!(user.session_epoch, 1);
        assert!(!set_telegram_access(&connection, 999, true).unwrap());
        assert_eq!(list_telegram_users(&connection, true).unwrap().len(), 1);
        upsert_telegram_user(&connection, 7, 7, None, None, true).unwrap();
        let admin = telegram_user(&connection, 7).unwrap().unwrap();
        assert!(admin.access && admin.is_admin);
    }

    fn seed_included_item(connection: &mut Connection) -> (i64, i64) {
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let run_id = start_run(connection, &config, None).unwrap();
        let item = Listing {
            url: "https://www.olx.kz/d/obyavlenie/outbox-ID1.html".into(),
            title: "ThinkPad".into(),
            price_kzt: Some(170_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            ..Default::default()
        };
        let result =
            serde_json::json!({"score": 8, "summary": "ok", "pros": [], "risks": [], "verdict": "inspect"})
                .to_string();
        let listing_id = save_item(connection, run_id, &item, None, None, Some(&result), true)
            .unwrap()
            .unwrap();
        (run_id, listing_id)
    }

    #[test]
    fn failed_delivery_never_counts_as_delivered() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let (run_id, listing_id) = seed_included_item(&mut connection);
        assert!(
            enqueue_outbox(&connection, 42, "key-1", run_id, listing_id, Some(170_000)).unwrap()
        );
        // Re-enqueueing an existing pending row is a no-op, not a delivery.
        assert!(
            !enqueue_outbox(&connection, 42, "key-1", run_id, listing_id, Some(170_000)).unwrap()
        );
        assert_eq!(
            outbox_status(&connection, 42, "key-1").unwrap().as_deref(),
            Some("pending")
        );
        assert_eq!(unnotified_items(&connection, run_id).unwrap().len(), 1);

        let due = claim_due_outbox(&mut connection, "worker-a", Some(run_id), 10).unwrap();
        assert_eq!(due.len(), 1);
        record_outbox_failure(&connection, due[0].id, "timeout", false, None).unwrap();
        assert_eq!(
            outbox_status(&connection, 42, "key-1").unwrap().as_deref(),
            Some("failed")
        );
        // Backoff keeps the row out of the next immediate pass.
        assert!(
            claim_due_outbox(&mut connection, "worker-a", Some(run_id), 10)
                .unwrap()
                .is_empty()
        );
        // Re-enqueueing after a failure must not mark the item as delivered.
        assert!(
            !enqueue_outbox(&connection, 42, "key-1", run_id, listing_id, Some(170_000)).unwrap()
        );
        assert_eq!(unnotified_items(&connection, run_id).unwrap().len(), 1);
        // After the backoff elapses the row becomes due again.
        connection
            .execute(
                "UPDATE telegram_outbox SET next_attempt_at='2000-01-01T00:00:00.000000+00:00' WHERE recipient_user_id=42",
                [],
            )
            .unwrap();
        assert_eq!(
            claim_due_outbox(&mut connection, "worker-a", None, 10)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn blocked_recipient_stops_deliveries_and_sent_is_atomic() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let (run_id, listing_id) = seed_included_item(&mut connection);
        enqueue_outbox(&connection, 42, "key-1", run_id, listing_id, Some(170_000)).unwrap();
        let row = claim_due_outbox(&mut connection, "worker-a", None, 10)
            .unwrap()
            .remove(0);
        record_outbox_failure(
            &connection,
            row.id,
            "Forbidden: bot was blocked",
            true,
            None,
        )
        .unwrap();
        assert!(
            claim_due_outbox(&mut connection, "worker-a", None, 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            outbox_status(&connection, 42, "key-1").unwrap().as_deref(),
            Some("blocked")
        );
        // A blocked row stays terminal even when re-enqueued.
        assert!(
            !enqueue_outbox(&connection, 42, "key-1", run_id, listing_id, Some(170_000)).unwrap()
        );
        assert_eq!(
            outbox_status(&connection, 42, "key-1").unwrap().as_deref(),
            Some("blocked")
        );

        // Fresh row: confirm delivery atomically and mark the run item.
        enqueue_outbox(&connection, 43, "key-2", run_id, listing_id, Some(150_000)).unwrap();
        let row = claim_due_outbox(&mut connection, "worker-a", Some(run_id), 10)
            .unwrap()
            .into_iter()
            .find(|row| row.recipient_user_id == 43)
            .unwrap();
        mark_outbox_sent(&mut connection, row.id, 777, run_id, listing_id).unwrap();
        assert_eq!(
            outbox_status(&connection, 43, "key-2").unwrap().as_deref(),
            Some("sent")
        );
        assert!(
            claim_due_outbox(&mut connection, "worker-a", None, 10)
                .unwrap()
                .is_empty()
        );
        assert!(unnotified_items(&connection, run_id).unwrap().is_empty());
        assert_eq!(
            last_delivered_price(&connection, 43, listing_id).unwrap(),
            Some(Some(150_000))
        );
        assert_eq!(
            last_delivered_price(&connection, 42, listing_id).unwrap(),
            None
        );
        // Re-enqueue after confirmed delivery is still ignored.
        assert!(
            !enqueue_outbox(&connection, 43, "key-2", run_id, listing_id, Some(150_000)).unwrap()
        );
        assert!(
            !enqueue_outbox(&connection, 43, "key-2", run_id, listing_id, Some(150_000)).unwrap()
        );
    }

    #[test]
    fn outbox_claim_is_atomic_and_recovers_expired_leases() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let (run_id, listing_id) = seed_included_item(&mut connection);
        enqueue_outbox(&connection, 42, "key-1", run_id, listing_id, Some(170_000)).unwrap();
        let first = claim_due_outbox(&mut connection, "worker-1", None, 10).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].status, "sending");
        assert_eq!(first[0].locked_by.as_deref(), Some("worker-1"));
        assert!(first[0].locked_until.is_some());
        // A second concurrent worker cannot claim the same row.
        let second = claim_due_outbox(&mut connection, "worker-2", None, 10).unwrap();
        assert!(second.is_empty());
        assert_eq!(
            outbox_status(&connection, 42, "key-1").unwrap().as_deref(),
            Some("sending")
        );
        // Once the lease expires, another worker may reclaim the stuck row.
        connection
            .execute(
                "UPDATE telegram_outbox SET locked_until='2000-01-01T00:00:00.000000+00:00'",
                [],
            )
            .unwrap();
        let recovered = claim_due_outbox(&mut connection, "worker-2", None, 10).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].locked_by.as_deref(), Some("worker-2"));
        // Confirmation clears lease fields and sets terminal status.
        mark_outbox_sent(&mut connection, recovered[0].id, 55, run_id, listing_id).unwrap();
        let (status, locked_by, locked_until): (String, Option<String>, Option<String>) =
            connection
                .query_row(
                    "SELECT status, locked_by, locked_until FROM telegram_outbox WHERE id=?",
                    [recovered[0].id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
        assert_eq!(status, "sent");
        assert!(locked_by.is_none());
        assert!(locked_until.is_none());
    }

    #[test]
    fn webhook_delivery_state_is_independent_from_telegram() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let (run_id, listing_id) = seed_included_item(&mut connection);
        enqueue_outbox(
            &connection,
            42,
            "telegram-key",
            run_id,
            listing_id,
            Some(170_000),
        )
        .unwrap();
        assert!(enqueue_webhook_outbox(&connection, run_id, listing_id, "webhook-key").unwrap());
        assert!(!enqueue_webhook_outbox(&connection, run_id, listing_id, "webhook-key").unwrap());
        let telegram = claim_due_outbox(&mut connection, "w", None, 10).unwrap();
        assert_eq!(telegram.len(), 1);
        let webhook = claim_due_webhook_outbox(&mut connection, "w", 10).unwrap();
        assert_eq!(webhook.len(), 1);
        assert_eq!(webhook[0].analysis_key, "webhook-key");
        assert!(
            claim_due_webhook_outbox(&mut connection, "w2", 10)
                .unwrap()
                .is_empty()
        );
        // Confirming Telegram does not mark the webhook as delivered.
        mark_outbox_sent(&mut connection, telegram[0].id, 10, run_id, listing_id).unwrap();
        assert!(
            claim_due_webhook_outbox(&mut connection, "w2", 10)
                .unwrap()
                .is_empty()
        );
        record_webhook_failure(&connection, webhook[0].id, "HTTP 500", None).unwrap();
        assert!(
            claim_due_webhook_outbox(&mut connection, "w2", 10)
                .unwrap()
                .is_empty()
        );
        connection
            .execute(
                "UPDATE webhook_outbox SET next_attempt_at='2000-01-01T00:00:00.000000+00:00'",
                [],
            )
            .unwrap();
        let retry = claim_due_webhook_outbox(&mut connection, "w2", 10).unwrap();
        assert_eq!(retry.len(), 1);
        mark_webhook_sent(&connection, retry[0].id).unwrap();
        let status: String = connection
            .query_row(
                "SELECT status FROM webhook_outbox WHERE id=?",
                [retry[0].id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "sent");
    }

    #[test]
    fn migration_v8_to_v9_backfills_history_and_delivered_prices_without_duplicates() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let (run_id, listing_id) = seed_included_item(&mut connection);
        // Simulate an old v8 database: empty v9 tables and old version.
        connection
            .execute("DELETE FROM listing_history", [])
            .unwrap();
        connection
            .execute("DELETE FROM delivered_listings", [])
            .unwrap();
        connection
            .execute(
                "INSERT INTO telegram_outbox(recipient_user_id,analysis_key,run_id,listing_id,status,attempts,price_kzt,created_at,updated_at)
                 VALUES (42,'old-key',?,?,'sent',1,NULL,'2026-01-01','2026-01-02')",
                params![run_id, listing_id],
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 8).unwrap();
        drop(connection);
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        let history: i64 = connection
            .query_row("SELECT count(*) FROM listing_history", [], |row| row.get(0))
            .unwrap();
        assert_eq!(history, 1);
        let (price, delivered_at): (Option<i64>, String) = connection
            .query_row(
                "SELECT price_kzt, delivered_at FROM delivered_listings WHERE recipient_user_id=42 AND listing_id=?",
                [listing_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(price, Some(170_000));
        assert_eq!(delivered_at, "2026-01-02");
        // Re-running the same migration step must not duplicate rows.
        drop(connection);
        let connection = connect(&path).unwrap();
        connection.pragma_update(None, "user_version", 8).unwrap();
        drop(connection);
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        let history_again: i64 = connection
            .query_row("SELECT count(*) FROM listing_history", [], |row| row.get(0))
            .unwrap();
        assert_eq!(history_again, 1);
        let delivered_again: i64 = connection
            .query_row("SELECT count(*) FROM delivered_listings", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(delivered_again, 1);
    }

    #[test]
    fn retry_after_and_exponential_backoff_schedule_next_attempt() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        assert_eq!(retry_delay_seconds(1), 30);
        assert_eq!(retry_delay_seconds(2), 60);
        assert_eq!(retry_delay_seconds(3), 120);
        assert_eq!(retry_delay_seconds(20), 3600);
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let mut connection = connection;
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let _ = run_id;
        // Insert a minimal outbox row directly to test timestamp math.
        for (key, retry_after) in [("a", None), ("b", Some(5u64))] {
            let row_id: i64 = connection
                .query_row(
                    "INSERT INTO telegram_outbox(recipient_user_id,analysis_key,run_id,listing_id,status,attempts,created_at,updated_at)
                     VALUES (1,?,1,1,'pending',0,'2026-01-01','2026-01-01') RETURNING id",
                    [key],
                    |row| row.get(0),
                )
                .unwrap();
            let before = Utc::now();
            record_outbox_failure(&connection, row_id, "err", false, retry_after).unwrap();
            let next: String = connection
                .query_row(
                    "SELECT next_attempt_at FROM telegram_outbox WHERE id=?",
                    [row_id],
                    |row| row.get(0),
                )
                .unwrap();
            let parsed = chrono::DateTime::parse_from_rfc3339(&next)
                .unwrap()
                .with_timezone(&Utc);
            let expected_min =
                before + chrono::Duration::seconds(if retry_after.is_some() { 4 } else { 29 });
            assert!(parsed >= expected_min, "{key}: {next}");
            let stored_attempts: i64 = connection
                .query_row(
                    "SELECT attempts FROM telegram_outbox WHERE id=?",
                    [row_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(stored_attempts, 1);
        }
    }

    #[test]
    fn watch_rows_persist_reactivate_and_stop() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        assert!(watch_for(&connection, 42).unwrap().is_none());
        save_watch(&connection, 42, Some(7), "{\"query\":\"x\"}", 120, false).unwrap();
        let row = watch_for(&connection, 42).unwrap().unwrap();
        assert_eq!(row.run_id, Some(7));
        assert_eq!(row.interval_seconds, 120);
        assert!(row.active);
        assert!(!row.use_ai);
        update_watch_cycle(
            &connection,
            42,
            Some(8),
            "2026-12-15T10:00:00+00:00",
            Some("2026-12-15T10:00:01+00:00"),
            Some("2026-12-15T10:02:00+00:00"),
            None,
            "completed",
        )
        .unwrap();
        let row = watch_for(&connection, 42).unwrap().unwrap();
        assert_eq!(row.run_id, Some(8));
        assert_eq!(
            row.last_cycle_at.as_deref(),
            Some("2026-12-15T10:00:00+00:00")
        );
        assert_eq!(
            row.last_success_at.as_deref(),
            Some("2026-12-15T10:00:01+00:00")
        );
        assert_eq!(
            row.next_cycle_at.as_deref(),
            Some("2026-12-15T10:02:00+00:00")
        );
        assert_eq!(row.last_status, "completed");
        assert_eq!(active_watches(&connection).unwrap().len(), 1);
        set_watch_inactive(&connection, 42, "stopped", Some("stopped")).unwrap();
        let row = watch_for(&connection, 42).unwrap().unwrap();
        assert!(!row.active);
        assert!(row.next_cycle_at.is_none());
        assert_eq!(row.last_status, "stopped");
        assert_eq!(row.last_error.as_deref(), Some("stopped"));
        assert!(active_watches(&connection).unwrap().is_empty());
        save_watch(&connection, 42, Some(8), "{\"query\":\"x\"}", 60, true).unwrap();
        let row = watch_for(&connection, 42).unwrap().unwrap();
        assert!(row.active);
        assert!(row.use_ai);
        assert!(row.last_error.is_none());
        assert_eq!(row.interval_seconds, 60);
    }

    #[test]
    fn changed_listing_versions_are_archived_in_price_history() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let mut item = Listing {
            url: "https://www.olx.kz/d/obyavlenie/phone-ID77.html".into(),
            title: "iPhone 12".into(),
            price_kzt: Some(180_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Отличное состояние".into(),
            ..Default::default()
        };
        let snapshot = snapshot_json(&item);
        assert!(snapshot_matches_listing(&snapshot, &item));
        save_item(&mut connection, run_id, &item, None, None, None, false).unwrap();
        let (listing_id, record) = existing_run_item(&connection, run_id, &item)
            .unwrap()
            .unwrap();
        let record = record.unwrap();
        assert!(snapshot_matches_listing(&record.snapshot, &item));
        // Legacy snapshot without content_hash still matches stored fields.
        let legacy: Value = serde_json::from_str(&record.snapshot).unwrap();
        let mut legacy = legacy;
        legacy.as_object_mut().unwrap().remove("content_hash");
        assert!(snapshot_matches_listing(&legacy.to_string(), &item));

        // Price drop: changed snapshot differs and history appends new version.
        item.price_kzt = Some(158_000);
        assert!(!snapshot_matches_listing(&record.snapshot, &item));
        let changed_snapshot = snapshot_json(&item);
        replace_run_item_snapshot(
            &mut connection,
            run_id,
            listing_id,
            &changed_snapshot,
            Some("analysis_pending"),
            None,
            Some("{}"),
            false,
        )
        .unwrap();
        let points = listing_price_history(&connection, listing_id, None).unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].price_kzt, Some(180_000));
        assert_eq!(points[1].price_kzt, Some(158_000));
        // A description-only change is detected too.
        item.description = "Появилась царапина".into();
        assert!(!snapshot_matches_listing(&changed_snapshot, &item));
        // Result sync writes into the latest version row.
        sync_history_result(&connection, run_id, listing_id, Some("{}"), true).unwrap();
        let points = listing_price_history(&connection, listing_id, None).unwrap();
        assert!(points.last().unwrap().included);
    }

    #[test]
    fn badge_filters_paginate_past_500_candidates() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        connection.execute_batch(
            "INSERT INTO runs(id, started_at, status, profile, owner_user_id)
             VALUES (1, '2026-01-01', 'completed', '{}', 10), (2, '2026-01-01', 'completed', '{}', 20);
             WITH RECURSIVE ids(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM ids WHERE n<504)
             INSERT INTO listings(id, url, first_seen, last_seen)
             SELECT n, 'item/'||n, CASE WHEN n <= 3 THEN strftime('%Y-%m-%dT%H:%M:%SZ','now')
                 ELSE '2020-01-01T00:00:00Z' END, '2026-01-01' FROM ids;
             INSERT INTO run_items(run_id, listing_id, snapshot)
             SELECT 1, id, json_object('price_kzt',90) FROM listings;
             INSERT INTO listing_history(listing_id, run_id, price_kzt, recorded_at, snapshot)
             VALUES (1,1,100,'2026-01-01','{}'), (2,1,100,'2026-01-01','{}'), (3,2,200,'2026-01-01','{}');"
        ).unwrap();
        let mut query = ListingQuery {
            owner_user_id: Some(10),
            run_id: Some(1),
            only_new: true,
            limit: 1,
            ..Default::default()
        };
        let page = |q: &ListingQuery| listing_feed(&connection, q).unwrap();
        assert_eq!(page(&query)[0].id, 3);
        query.price_drop = true;
        let first = page(&query);
        assert_eq!(first[0].id, 2);
        assert_eq!(first[0].price_drop_percent, Some(10));
        query.offset = 1;
        assert_eq!(page(&query)[0].id, 1);
        query.only_new = false;
        query.offset = 2;
        assert!(page(&query).is_empty());
    }

    #[test]
    fn price_history_never_mixes_owners() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 500000\n")
                .unwrap();
        let run_a = start_run(&mut connection, &config, Some(10)).unwrap();
        let run_b = start_run(&mut connection, &config, Some(20)).unwrap();
        let mut item = listing(1);
        item.price_kzt = Some(100_000);
        save_item(&mut connection, run_a, &item, None, None, None, false)
            .unwrap()
            .unwrap();
        let listing_id = existing_run_item(&connection, run_a, &item)
            .unwrap()
            .unwrap()
            .0;
        item.price_kzt = Some(95_000);
        item.description = "Другая версия".into();
        replace_run_item_listing(
            &mut connection,
            run_a,
            listing_id,
            &item,
            None,
            None,
            None,
            false,
        )
        .unwrap();
        item.price_kzt = Some(200_000);
        item.description = "Чужой снимок".into();
        save_item(&mut connection, run_b, &item, None, None, None, false).unwrap();

        let own = listing_price_history(&connection, listing_id, Some(10)).unwrap();
        assert_eq!(own.len(), 2);
        assert_eq!(own[0].price_kzt, Some(100_000));
        assert_eq!(own[1].price_kzt, Some(95_000));
        let foreign = listing_price_history(&connection, listing_id, Some(20)).unwrap();
        assert_eq!(foreign.len(), 1);
        assert_eq!(foreign[0].price_kzt, Some(200_000));
        assert!(listing_visible_to(&connection, listing_id, Some(10)).unwrap());
        assert!(!listing_visible_to(&connection, listing_id, Some(99)).unwrap());
    }

    #[test]
    fn notification_key_tracks_price_version_and_inclusion() {
        let (_dir, path) = temp_db();
        initialize(&path).unwrap();
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 500000\n")
                .unwrap();
        let run_id = start_run(&mut connection, &config, None).unwrap();
        let mut item = listing(5);
        item.price_kzt = Some(100_000);
        let result =
            serde_json::json!({"score": 8, "summary": "ok", "pros": [], "risks": [], "verdict": "inspect"})
                .to_string();
        save_item(
            &mut connection,
            run_id,
            &item,
            None,
            None,
            Some(&result),
            true,
        )
        .unwrap();
        let listing_id = existing_run_item(&connection, run_id, &item)
            .unwrap()
            .unwrap()
            .0;
        let first = notify_item(&connection, run_id, listing_id)
            .unwrap()
            .unwrap();
        // Same result JSON but a lower price is a new notification version.
        item.price_kzt = Some(95_000);
        replace_run_item_listing(
            &mut connection,
            run_id,
            listing_id,
            &item,
            None,
            Some(&result),
            None,
            true,
        )
        .unwrap();
        let second = notify_item(&connection, run_id, listing_id)
            .unwrap()
            .unwrap();
        assert_ne!(first.analysis_key, second.analysis_key);
        // Items that leave the shortlist are no longer deliverable.
        item.price_kzt = Some(90_000);
        replace_run_item_listing(
            &mut connection,
            run_id,
            listing_id,
            &item,
            None,
            Some(&result),
            None,
            false,
        )
        .unwrap();
        assert!(
            notify_item(&connection, run_id, listing_id)
                .unwrap()
                .is_none()
        );
        // Re-enqueuing the old version does not recreate a stale delivery.
        enqueue_outbox(
            &connection,
            7,
            &first.analysis_key,
            run_id,
            listing_id,
            Some(100_000),
        )
        .unwrap();
        assert_eq!(
            outbox_status(&connection, 7, &first.analysis_key)
                .unwrap()
                .as_deref(),
            Some("pending")
        );
    }

    #[test]
    fn daily_backup_creates_today_file_and_prunes_old_ones() {
        let (dir, path) = temp_db();
        initialize(&path).unwrap();
        let connection = connect(&path).unwrap();
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        for day in 1..=9 {
            std::fs::write(backups.join(format!("hunter-2025010{day}.sqlite3")), b"old").unwrap();
        }
        let created = daily_backup(&connection, &backups, 7).unwrap().unwrap();
        assert!(created.exists());
        assert!(created.is_file());
        let remaining: Vec<_> = std::fs::read_dir(&backups)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(remaining.len(), 7);
        assert!(
            remaining
                .iter()
                .all(|name| name != "hunter-20250101.sqlite3")
        );
        // Second call on the same day reuses the file instead of failing.
        let again = daily_backup(&connection, &backups, 7).unwrap().unwrap();
        assert_eq!(created, again);
    }
}
