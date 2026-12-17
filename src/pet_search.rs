//! Independent one-off pet adoption search: collection, classification,
//! SQLite persistence and owner-scoped marks. It never touches runs, watches,
//! market observations/jobs or Telegram delivery.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::listing::{Listing, olx_id};
use crate::olx::{CollectOptions, Collector, SearchResult};
use crate::pet::{
    PetClassification, PetFilters, PetProfile, analyze_listing, freshness_timestamp,
    is_fresh, merge_listing, preference_score,
};
use crate::service;
use crate::storage::StorageError;

#[derive(Debug, Error)]
pub enum PetSearchError {
    #[error("{0}")]
    Invalid(String),
    #[error("Не удалось получить объявления питомцев: {0}")]
    Collector(String),
    #[error("Ошибка базы данных питомцев: {0}")]
    Database(String),
}

impl From<StorageError> for PetSearchError {
    fn from(error: StorageError) -> Self {
        Self::Database(error.to_string())
    }
}

impl From<service::ServiceError> for PetSearchError {
    fn from(error: service::ServiceError) -> Self {
        Self::Database(error.to_string())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PetSearchCounts {
    pub found: usize,
    pub fetched: usize,
    pub duplicates: usize,
    pub suitable: usize,
    pub clarify: usize,
    pub excluded: usize,
    pub too_old: usize,
    #[serde(default)]
    pub reasons: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PetSourceStats {
    pub category_id: i64,
    pub fetched: usize,
    pub pages: usize,
    pub errors: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PetSearchStats {
    pub counts: PetSearchCounts,
    #[serde(default)]
    pub sources: Vec<PetSourceStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PetCardResponse {
    pub id: i64,
    pub olx_id: String,
    pub listing: Listing,
    pub profile: PetProfile,
    pub decision: String,
    /// UI tab: `suitable` -> "Подходят", `clarify` -> "Уточнить".
    pub tab: String,
    pub reasons: Vec<String>,
    pub favorite: bool,
    pub hidden: bool,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PetSearchResponse {
    pub id: i64,
    pub status: String,
    pub created_at: String,
    pub expires_at: String,
    pub filters: PetFilters,
    pub counts: PetSearchCounts,
    pub stats: Value,
    pub cards: Vec<PetCardResponse>,
}

#[derive(Debug, Clone)]
pub struct AnalyzedPet {
    pub listing: Listing,
    pub profile: PetProfile,
    pub classification: PetClassification,
    pub score: i32,
    pub fresh_ts: i64,
}

fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)
}

fn now_with_offset(now: chrono::DateTime<Utc>) -> String {
    now.to_rfc3339_opts(SecondsFormat::Micros, false)
}

fn search_ttl_expiry(now: chrono::DateTime<Utc>) -> String {
    (now + ChronoDuration::days(crate::pet::PET_RESULT_TTL_DAYS))
        .to_rfc3339_opts(SecondsFormat::Micros, false)
}

async fn collect_source(
    collector: Arc<dyn Collector>,
    config: Config,
) -> (Vec<Listing>, SearchResult) {
    let (sink_tx, mut sink_rx) = mpsc::unbounded_channel();
    let result = collector
        .collect(
            config,
            CollectOptions {
                limit: None,
                known: HashSet::new(),
                check_known: true,
                market_mode: false,
                observation_sink: None,
                stop: CancellationToken::new(),
            },
            sink_tx,
        )
        .await;
    let mut listings = Vec::new();
    while let Ok(collected) = sink_rx.try_recv() {
        listings.push(collected.listing);
    }
    // An implementation may emit items while the future is still running;
    // drain once more after awaiting so buffered items are never dropped.
    while let Ok(collected) = sink_rx.try_recv() {
        listings.push(collected.listing);
    }
    (listings, result)
}

fn merge_sources(all: Vec<Listing>) -> (Vec<Listing>, usize) {
    let total = all.len();
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, Listing> = HashMap::new();
    for listing in all {
        let key = olx_id(&listing.url).unwrap_or_else(|| listing.url.clone());
        if let Some(existing) = map.get_mut(&key) {
            merge_listing(existing, &listing);
        } else {
            order.push(key.clone());
            map.insert(key, listing);
        }
    }
    let listings = order
        .into_iter()
        .filter_map(|key| map.remove(&key))
        .collect::<Vec<_>>();
    let unique = listings.len();
    (listings, total.saturating_sub(unique))
}

fn cleanup_pet_data(connection: &Connection, now_text: &str) -> Result<(), rusqlite::Error> {
    connection.execute(
        "DELETE FROM pet_searches WHERE expires_at <= ?",
        params![now_text],
    )?;
    // Keep favorite cards until the user removes the favorite; all other
    // expired search results are purged after 30 days.
    connection.execute(
        "DELETE FROM pet_cards
         WHERE expires_at <= ?
           AND NOT EXISTS (
               SELECT 1 FROM pet_marks m
               WHERE m.card_id = pet_cards.id AND m.favorite = 1
           )",
        params![now_text],
    )?;
    connection.execute(
        "DELETE FROM pet_marks WHERE card_id NOT IN (SELECT id FROM pet_cards)",
        [],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn save_search(
    connection: &mut Connection,
    owner_user_id: i64,
    filters: &PetFilters,
    stats: &PetSearchStats,
    cards: &[AnalyzedPet],
    created_at: &str,
    expires_at: &str,
    found: usize,
) -> Result<i64, StorageError> {
    let transaction =
        connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    cleanup_pet_data(&transaction, created_at)?;
    transaction.execute(
        "INSERT INTO pet_searches(owner_user_id, created_at, expires_at, profile, stats_json, status, found)
         VALUES (?,?,?,?,?,'completed',?)",
        params![
            owner_user_id,
            created_at,
            expires_at,
            serde_json::to_string(filters)?,
            serde_json::to_string(stats)?,
            found as i64
        ],
    )?;
    let search_id = transaction.last_insert_rowid();
    let mut tab_rank: HashMap<&'static str, i64> = HashMap::new();
    for card in cards {
        let listing_json = serde_json::to_string(&card.listing)?;
        let profile_json = serde_json::to_string(&card.profile)?;
        let reasons_json = serde_json::to_string(&card.classification.reasons)?;
        let photos_json = serde_json::to_string(&card.listing.photos)?;
        let attributes_json = serde_json::to_string(&card.listing.attributes)?;
        let created = card
            .listing
            .created_at
            .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true));
        let bumped = card
            .listing
            .bumped_at
            .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true));
        let price_type = card.listing.price_type.as_str();
        let key = olx_id(&card.listing.url).unwrap_or_else(|| card.listing.url.clone());
        transaction.execute(
            "INSERT INTO pet_cards(
                owner_user_id, olx_id, url, title, description, price_type, price_kzt,
                city, district, created_at, bumped_at, image_url, photos_json,
                attributes_json, seller_id, listing_json, profile_json, decision,
                reasons_json, first_seen_at, last_seen_at, expires_at
             ) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(owner_user_id, olx_id) DO UPDATE SET
                url=excluded.url, title=excluded.title, description=excluded.description,
                price_type=excluded.price_type, price_kzt=excluded.price_kzt,
                city=excluded.city, district=excluded.district,
                created_at=excluded.created_at, bumped_at=excluded.bumped_at,
                image_url=excluded.image_url, photos_json=excluded.photos_json,
                attributes_json=excluded.attributes_json, seller_id=excluded.seller_id,
                listing_json=excluded.listing_json, profile_json=excluded.profile_json,
                decision=excluded.decision, reasons_json=excluded.reasons_json,
                last_seen_at=excluded.last_seen_at, expires_at=excluded.expires_at",
            params![
                owner_user_id,
                key,
                card.listing.url,
                card.listing.title,
                card.listing.description,
                price_type,
                card.listing.price_kzt,
                card.listing.city,
                card.listing.district,
                created,
                bumped,
                card.listing.image_url,
                photos_json,
                attributes_json,
                card.listing.seller_id,
                listing_json,
                profile_json,
                card.classification.decision,
                reasons_json,
                created_at,
                created_at,
                expires_at
            ],
        )?;
        let card_id: i64 = transaction.query_row(
            "SELECT id FROM pet_cards WHERE owner_user_id=? AND olx_id=?",
            params![owner_user_id, key],
            |row| row.get(0),
        )?;
        let rank = tab_rank
            .entry(if card.classification.decision == "suitable" {
                "suitable"
            } else {
                "clarify"
            })
            .or_insert(0);
        transaction.execute(
            "INSERT INTO pet_search_cards(search_id, card_id, decision, rank)
             VALUES (?,?,?,?)
             ON CONFLICT(search_id, card_id) DO UPDATE SET
                decision=excluded.decision, rank=excluded.rank",
            params![search_id, card_id, card.classification.decision, *rank],
        )?;
        *rank += 1;
    }
    transaction.commit()?;
    Ok(search_id)
}

fn row_to_card(
    connection: &Connection,
    owner_user_id: i64,
    card_id: i64,
) -> Result<Option<PetCardResponse>, StorageError> {
    let row = connection
        .query_row(
            "SELECT c.id, c.olx_id, c.listing_json, c.profile_json, c.decision,
                    c.reasons_json, c.first_seen_at, c.last_seen_at, c.expires_at,
                    COALESCE(m.favorite, 0), COALESCE(m.hidden, 0)
             FROM pet_cards c
             LEFT JOIN pet_marks m ON m.card_id=c.id AND m.owner_user_id=c.owner_user_id
             WHERE c.id=? AND c.owner_user_id=?",
            params![card_id, owner_user_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, i64>(9)? != 0,
                    row.get::<_, i64>(10)? != 0,
                ))
            },
        )
        .optional()?;
    let Some((
        id,
        olx_id_value,
        listing_json,
        profile_json,
        decision,
        reasons_json,
        first_seen_at,
        last_seen_at,
        expires_at,
        favorite,
        hidden,
    )) = row
    else {
        return Ok(None);
    };
    let Ok(listing) = serde_json::from_str::<Listing>(&listing_json) else {
        return Ok(None);
    };
    let profile: PetProfile = serde_json::from_str(&profile_json).unwrap_or_default();
    let reasons: Vec<String> = serde_json::from_str(&reasons_json).unwrap_or_default();
    let _ = connection;
    Ok(Some(PetCardResponse {
        id,
        olx_id: olx_id_value,
        listing,
        profile,
        tab: decision.clone(),
        decision,
        reasons,
        favorite,
        hidden,
        first_seen_at,
        last_seen_at,
        expires_at,
    }))
}

fn list_search_cards(
    connection: &Connection,
    owner_user_id: i64,
    search_id: i64,
    include_hidden: bool,
) -> Result<Vec<PetCardResponse>, StorageError> {
    let mut statement = connection.prepare(
        "SELECT sc.card_id
         FROM pet_search_cards sc
         JOIN pet_cards c ON c.id=sc.card_id
         LEFT JOIN pet_marks m ON m.card_id=c.id AND m.owner_user_id=c.owner_user_id
         WHERE sc.search_id=? AND c.owner_user_id=?
           AND (? OR COALESCE(m.hidden, 0)=0)
         ORDER BY CASE sc.decision WHEN 'suitable' THEN 0 ELSE 1 END, sc.rank, c.id",
    )?;
    let ids: Vec<i64> = statement
        .query_map(params![search_id, owner_user_id, include_hidden], |row| {
            row.get(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut cards = Vec::new();
    for card_id in ids {
        if let Some(card) = row_to_card(connection, owner_user_id, card_id)? {
            cards.push(card);
        }
    }
    Ok(cards)
}

#[derive(Debug, Clone)]
struct StoredSearch {
    id: i64,
    status: String,
    created_at: String,
    expires_at: String,
    filters: PetFilters,
    stats_json: String,
}

fn load_search(
    connection: &Connection,
    owner_user_id: i64,
    search_id: i64,
) -> Result<Option<StoredSearch>, StorageError> {
    let row = connection
        .query_row(
            "SELECT id, status, created_at, expires_at, profile, stats_json, expires_at
             FROM pet_searches WHERE id=? AND owner_user_id=?",
            params![search_id, owner_user_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                ))
            },
        )
        .optional()?;
    let Some((id, status, created_at, expires_at, filters_json, stats_json, _)) = row else {
        return Ok(None);
    };
    let filters: PetFilters = serde_json::from_str(&filters_json).unwrap_or_default();
    Ok(Some(StoredSearch {
        id,
        status,
        created_at,
        expires_at,
        filters,
        stats_json,
    }))
}

fn search_response(
    connection: &Connection,
    owner_user_id: i64,
    search_id: i64,
) -> Result<Option<PetSearchResponse>, StorageError> {
    let Some(stored) = load_search(connection, owner_user_id, search_id)? else {
        return Ok(None);
    };
    let stats: Value = serde_json::from_str(&stored.stats_json).unwrap_or_else(|_| json!({}));
    let parsed: PetSearchStats = serde_json::from_value(stats.clone())
        .unwrap_or_else(|_| PetSearchStats {
            counts: PetSearchCounts::default(),
            sources: Vec::new(),
        });
    let cards = list_search_cards(connection, owner_user_id, search_id, false)?;
    Ok(Some(PetSearchResponse {
        id: stored.id,
        status: stored.status,
        created_at: stored.created_at,
        expires_at: stored.expires_at,
        filters: stored.filters,
        counts: parsed.counts,
        stats,
        cards,
    }))
}

/// Runs a complete independent pet search and stores results for 30 days.
pub async fn search_pets(
    db_path: PathBuf,
    collector: Arc<dyn Collector>,
    owner_user_id: i64,
    filters: PetFilters,
) -> Result<PetSearchResponse, PetSearchError> {
    filters.validate().map_err(PetSearchError::Invalid)?;
    let now = Utc::now();
    let created_at = now_with_offset(now);
    let expires_at = search_ttl_expiry(now);

    // Two category-only OLX sources, at most four pages each. The collector
    // is used directly, outside the scan lock, watch state and market table.
    let configs = [
        Config::pet_category_search(65, "Кошки"),
        Config::pet_category_search(256, "Животные даром"),
    ];
    let (first, second) = tokio::join!(
        collect_source(collector.clone(), configs[0].clone()),
        collect_source(collector.clone(), configs[1].clone())
    );
    let mut sources = Vec::new();
    let mut all_listings = Vec::new();
    for (category_id, (listings, result)) in [(65, first), (256, second)] {
        sources.push(PetSourceStats {
            category_id,
            fetched: listings.len(),
            pages: result.pages,
            errors: result.errors,
            error: result.error.clone(),
        });
        all_listings.extend(listings);
    }
    if all_listings.is_empty()
        && let Some(error) = sources
            .iter()
            .filter_map(|source| source.error.clone())
            .next()
    {
        return Err(PetSearchError::Collector(error));
    }

    let (unique_listings, duplicates) = merge_sources(all_listings);
    let found = unique_listings.len();
    let mut counts = PetSearchCounts {
        found,
        duplicates,
        ..Default::default()
    };
    let mut suitable: Vec<AnalyzedPet> = Vec::new();
    let mut clarify: Vec<AnalyzedPet> = Vec::new();
    for listing in unique_listings {
        let (profile, classification) = analyze_listing(&listing, &filters);
        if classification.excluded() {
            counts.excluded += 1;
            for reason in &classification.reasons {
                *counts.reasons.entry(reason.clone()).or_default() += 1;
            }
            continue;
        }
        if !is_fresh(&listing, &filters, now) {
            counts.too_old += 1;
            continue;
        }
        let analyzed = AnalyzedPet {
            score: preference_score(&profile, &filters),
            fresh_ts: freshness_timestamp(&listing),
            listing,
            profile,
            classification,
        };
        if analyzed.classification.decision == "suitable" {
            suitable.push(analyzed);
        } else {
            clarify.push(analyzed);
        }
    }
    let sort_group = |items: &mut Vec<AnalyzedPet>| {
        items.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| right.fresh_ts.cmp(&left.fresh_ts))
                .then_with(|| left.listing.url.cmp(&right.listing.url))
        });
    };
    sort_group(&mut suitable);
    sort_group(&mut clarify);
    counts.suitable = suitable.len();
    counts.clarify = clarify.len();
    counts.fetched = sources.iter().map(|source| source.fetched).sum();
    let stats = PetSearchStats { counts, sources };
    let mut ordered = suitable;
    ordered.extend(clarify);

    let filters_for_db = filters.clone();
    let created_for_db = created_at.clone();
    let expires_for_db = expires_at.clone();
    let stats_for_db = stats.clone();
    let response = service::db_call(&db_path, move |connection| {
        let search_id = save_search(
            connection,
            owner_user_id,
            &filters_for_db,
            &stats_for_db,
            &ordered,
            &created_for_db,
            &expires_for_db,
            found,
        )
        .map_err(service::ServiceError::Storage)?;
        let response = search_response(connection, owner_user_id, search_id)
            .map_err(service::ServiceError::Storage)?
            .ok_or_else(|| service::ServiceError::Message("Поиск питомцев не сохранён".into()))?;
        Ok(response)
    })
    .await?;
    Ok(response)
}

#[derive(Serialize)]
pub struct PetLibrary {
    pub latest: Option<PetSearchResponse>,
    pub marked: Vec<PetCardResponse>,
}

/// Restore the feed without making an OLX request. Bookmarks can outlive a search.
pub async fn pet_library(db_path: &Path, owner: i64) -> Result<PetLibrary, PetSearchError> {
    Ok(service::db_call(db_path, move |connection| {
        cleanup_pet_data(connection, &timestamp())?;
        let latest_id = connection
            .query_row(
                "SELECT id FROM pet_searches WHERE owner_user_id=? ORDER BY created_at DESC,id DESC LIMIT 1",
                [owner],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let latest = if let Some(id) = latest_id {
            search_response(connection, owner, id)?
        } else {
            None
        };
        let mut statement = connection.prepare(
            "SELECT card_id FROM pet_marks WHERE owner_user_id=? AND (favorite=1 OR hidden=1)
             ORDER BY updated_at DESC, card_id DESC",
        )?;
        let mut marked = Vec::new();
        for id in statement.query_map([owner], |row| row.get(0))? {
            if let Some(card) = row_to_card(connection, owner, id?)? {
                marked.push(card);
            }
        }
        Ok(PetLibrary { latest, marked })
    })
    .await?)
}

pub async fn get_pet_search(
    db_path: &Path,
    owner_user_id: i64,
    search_id: i64,
) -> Result<Option<PetSearchResponse>, PetSearchError> {
    let db_path = db_path.to_path_buf();
    let response = service::db_call(&db_path, move |connection| {
        let now_text = timestamp();
        cleanup_pet_data(connection, &now_text)?;
        search_response(connection, owner_user_id, search_id)
            .map_err(service::ServiceError::Storage)
    })
    .await?;
    Ok(response)
}

pub async fn get_pet_card(
    db_path: &Path,
    owner_user_id: i64,
    card_id: i64,
) -> Result<Option<PetCardResponse>, PetSearchError> {
    let db_path = db_path.to_path_buf();
    let response = service::db_call(&db_path, move |connection| {
        let now_text = timestamp();
        cleanup_pet_data(connection, &now_text)?;
        row_to_card(connection, owner_user_id, card_id)
            .map_err(service::ServiceError::Storage)
    })
    .await?;
    Ok(response)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetMarkKind {
    Favorite,
    Hidden,
}

/// Sets or toggles a favorite/hidden mark for one owner. Returns `None` when
/// the card does not exist for this owner (owner isolation).
pub async fn set_pet_mark(
    db_path: &Path,
    owner_user_id: i64,
    card_id: i64,
    kind: PetMarkKind,
    value: Option<bool>,
) -> Result<Option<bool>, PetSearchError> {
    let db_path = db_path.to_path_buf();
    let result = service::db_call(&db_path, move |connection| {
        let now_text = timestamp();
        cleanup_pet_data(connection, &now_text)?;
        let exists: Option<i64> = connection
            .query_row(
                "SELECT id FROM pet_cards WHERE id=? AND owner_user_id=?",
                params![card_id, owner_user_id],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        let current = connection
            .query_row(
                "SELECT favorite, hidden FROM pet_marks WHERE owner_user_id=? AND card_id=?",
                params![owner_user_id, card_id],
                |row| Ok((row.get::<_, i64>(0)? != 0, row.get::<_, i64>(1)? != 0)),
            )
            .optional()?
            .unwrap_or((false, false));
        let (mut favorite, mut hidden) = current;
        let next = match kind {
            PetMarkKind::Favorite => {
                favorite = value.unwrap_or(!favorite);
                favorite
            }
            PetMarkKind::Hidden => {
                hidden = value.unwrap_or(!hidden);
                hidden
            }
        };
        if !favorite && !hidden {
            connection.execute(
                "DELETE FROM pet_marks WHERE owner_user_id=? AND card_id=?",
                params![owner_user_id, card_id],
            )?;
        } else {
            connection.execute(
                "INSERT INTO pet_marks(owner_user_id, card_id, favorite, hidden, updated_at)
                 VALUES (?,?,?,?,?)
                 ON CONFLICT(owner_user_id, card_id) DO UPDATE SET
                    favorite=excluded.favorite, hidden=excluded.hidden,
                    updated_at=excluded.updated_at",
                params![
                    owner_user_id,
                    card_id,
                    favorite as i64,
                    hidden as i64,
                    now_text
                ],
            )?;
        }
        Ok(Some(next))
    })
    .await?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::PriceType;
    use crate::storage;

    #[test]
    fn merge_deduplicates_by_olx_id_and_prefers_richer_text() {
        let make = |title: &str, description: &str| Listing {
            url: "https://www.olx.kz/d/obyavlenie/cat-ID777.html".into(),
            title: title.into(),
            price_kzt: Some(0),
            price_type: PriceType::Free,
            city: Some("Алматы".into()),
            description: description.into(),
            ..Default::default()
        };
        let first = make("Кошка в добрые руки", "коротко");
        let second = make("Кошка в добрые руки", "более подробное описание");
        let (merged, duplicates) = merge_sources(vec![first, second]);
        assert_eq!(duplicates, 1);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].description.contains("подробное"));
    }

    #[test]
    fn cleanup_keeps_favorites_past_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hunter.sqlite3");
        storage::initialize(&path).unwrap();
        let connection = storage::connect(&path).unwrap();
        let past = "2020-01-01T00:00:00+00:00";
        connection
            .execute(
                "INSERT INTO pet_cards(owner_user_id, olx_id, url, title, listing_json,
                    profile_json, decision, first_seen_at, last_seen_at, expires_at)
                 VALUES (7,'1','https://www.olx.kz/d/x-ID1.html','Кошка','{}','{}','suitable',?,?,?)",
                params![past, past, past],
            )
            .unwrap();
        let favorite_id = connection.last_insert_rowid();
        connection
            .execute(
                "INSERT INTO pet_cards(owner_user_id, olx_id, url, title, listing_json,
                    profile_json, decision, first_seen_at, last_seen_at, expires_at)
                 VALUES (7,'2','https://www.olx.kz/d/x-ID2.html','Кошка','{}','{}','suitable',?,?,?)",
                params![past, past, past],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pet_marks(owner_user_id, card_id, favorite, hidden, updated_at)
                 VALUES (7,?,1,0,?)",
                params![favorite_id, past],
            )
            .unwrap();
        cleanup_pet_data(&connection, "2026-12-17T00:00:00+00:00").unwrap();
        let remaining: Vec<i64> = connection
            .prepare("SELECT id FROM pet_cards ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(remaining, vec![favorite_id]);
    }
}
