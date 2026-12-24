//! Market price estimation based on exact product comparisons.
//!
//! The language model never invents market prices: Rust recognizes the
//! product model and configuration, selects only exact analogs, cleans the
//! sample and calculates the median and percentiles. Brand/city and generic
//! specification buckets are intentionally not used: they produced false
//! anchors (for example Galaxy S24 compared with Galaxy A21/A32/A55).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use once_cell::sync::Lazy;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::listing::{Listing, olx_id};
use crate::olx::{CollectOptions, Collector};
use crate::product::{ProductIdentity, recognize};
use crate::storage::{self, MarketObservationRow, StorageError};

pub const MARKET_VERSION: u32 = 6;
pub const MIN_SAMPLES: usize = 8;
pub const HIGH_CONFIDENCE_SAMPLES: usize = 15;
pub const MAX_AGE_DAYS: i64 = 30;
pub const CACHE_TTL_HOURS: i64 = 12;
pub const MAX_REFRESH_PER_HOUR: i64 = 10;
pub const MAX_REFRESH_PAGES: u32 = 3;
pub const MAX_PER_SELLER: usize = 2;
pub const IQR_FACTOR: f64 = 1.5;

fn env_i64(name: &str, default: i64, min: i64, max: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .map(|value| value.clamp(min, max))
        .unwrap_or(default)
}

/// Server-configurable hourly limit for background OLX market searches.
pub fn refresh_limit_per_hour() -> i64 {
    env_i64(
        "OLX_MARKET_REFRESH_PER_HOUR",
        MAX_REFRESH_PER_HOUR,
        1,
        10_000,
    )
}

/// Server-configurable OLX pages per background market search.
pub fn refresh_pages_limit() -> u32 {
    env_i64(
        "OLX_MARKET_REFRESH_PAGES",
        i64::from(MAX_REFRESH_PAGES),
        1,
        20,
    ) as u32
}

pub fn max_job_attempts() -> i64 {
    env_i64("OLX_MARKET_MAX_ATTEMPTS", 6, 1, 50)
}

pub fn worker_poll_ms() -> u64 {
    // New jobs signal Notify immediately. Only delayed retries need an idle poll.
    env_i64("OLX_MARKET_WORKER_POLL_MS", 1_000, 10, 10_000) as u64
}

pub fn retry_delay_seconds(attempt: i64) -> i64 {
    let base = env_i64("OLX_MARKET_RETRY_BASE_SECONDS", 60, 0, 86_400);
    let multiplier = 1i64 << (attempt.saturating_sub(1).clamp(0, 6) as u32);
    base.saturating_mul(multiplier).min(3600)
}

/// Numeric summary of a reliable exact-model sample.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketStats {
    pub median: i64,
    pub low: i64,
    pub high: i64,
    pub count: usize,
    /// `model_memory_city`, `model_memory_country`, `model_city` or
    /// `model_country`. Generic brand/spec/city fallbacks are never emitted.
    pub scope: String,
    /// `high` (15+ analogs) or `medium` (8-14 analogs).
    pub comparability: String,
}

impl MarketStats {
    pub fn scope_label(&self) -> &'static str {
        match self.scope.as_str() {
            "model_memory_city" => "той же модели и памяти в вашем городе",
            "model_city" => "той же модели в вашем городе",
            "model_memory_country" => "той же модели и памяти по Казахстану",
            "model_country" => "той же модели по Казахстану",
            // Legacy labels for cached/test data; new assessments never use them.
            "brand_city" => "того же бренда в вашем городе",
            "spec_city" => "той же модели в вашем городе",
            "city" => "по запросу в вашем городе",
            "brand_country" => "того же бренда по Казахстану",
            "spec_country" => "той же модели по Казахстану",
            _ => "по запросу по Казахстану",
        }
    }

    pub fn comparability_label(&self) -> &'static str {
        match self.comparability.as_str() {
            "high" => "высокая",
            "medium" => "средняя",
            _ => "низкая",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketSample {
    pub url: String,
    pub title: String,
    pub price_kzt: i64,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub seller_id: Option<String>,
}

/// Separate geography bucket (city or country) so the UI can explain both
/// sample sizes even when one of them is insufficient or unreliable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketBucket {
    pub scope: String,
    pub label: String,
    pub status: String,
    pub found: usize,
    pub required: usize,
    #[serde(default)]
    pub stats: Option<MarketStats>,
    #[serde(default)]
    pub message: Option<String>,
}

/// A nearby product with explicit differences, shown for reference and
/// never included in the exact median.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimilarSample {
    pub url: String,
    pub title: String,
    pub price_kzt: i64,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub seller_id: Option<String>,
    pub product_type: String,
    pub model_label: String,
    pub differences: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentPrice {
    pub component: String,
    pub label: String,
    pub median_kzt: i64,
    pub samples: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentEstimate {
    pub total_known_kzt: i64,
    pub priced: Vec<ComponentPrice>,
    pub unpriced: Vec<String>,
    pub note: String,
}

/// Complete persisted market result for one listing. The same document is
/// returned by the API, passed to the model and used in Telegram captions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketAssessment {
    #[serde(default)]
    pub version: u32,
    /// `ok`, `insufficient`, `unreliable`, `unknown_model` or `excluded`.
    pub status: String,
    #[serde(default)]
    pub stats: Option<MarketStats>,
    pub found: usize,
    pub required: usize,
    #[serde(default)]
    pub model_key: Option<String>,
    #[serde(default)]
    pub model_label: Option<String>,
    pub city: String,
    pub updated_at: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub samples: Vec<MarketSample>,
    #[serde(default)]
    pub excluded_count: usize,
    #[serde(default)]
    pub excluded_reasons: BTreeMap<String, usize>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub target_price_kzt: Option<i64>,
    #[serde(default)]
    pub delta_kzt: Option<i64>,
    #[serde(default)]
    pub delta_percent: Option<f64>,
    #[serde(default)]
    pub city_bucket: Option<MarketBucket>,
    #[serde(default)]
    pub country_bucket: Option<MarketBucket>,
    /// End of the validity window of a saved median.
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub product_type: Option<String>,
    #[serde(default)]
    pub identity: Option<ProductIdentity>,
    #[serde(default)]
    pub similar_products: Vec<SimilarSample>,
    #[serde(default)]
    pub component_estimate: Option<ComponentEstimate>,
}

impl MarketAssessment {
    pub fn ok(&self) -> bool {
        self.status == "ok" && self.stats.is_some()
    }

    pub fn stats(&self) -> Option<&MarketStats> {
        self.stats.as_ref()
    }

    pub fn expired(&self, now: chrono::DateTime<Utc>) -> bool {
        self.expires_at
            .as_deref()
            .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
            .is_some_and(|expires| expires.with_timezone(&Utc) <= now)
    }

    /// Converts an expired saved median into an explicit unavailable answer
    /// so it cannot reach recommendations, AI prompts or notifications.
    pub fn mark_expired_if_needed(&mut self, now: chrono::DateTime<Utc>) -> bool {
        if !self.expired(now) {
            return false;
        }
        self.status = "insufficient".into();
        self.stats = None;
        self.samples.clear();
        self.delta_kzt = None;
        self.delta_percent = None;
        self.message =
            Some("Срок актуальности сохранённой медианы истёк. Обновите рыночные данные.".into());
        if let Some(city) = self.city_bucket.as_mut() {
            city.status = "insufficient".into();
            city.stats = None;
        }
        if let Some(country) = self.country_bucket.as_mut() {
            country.status = "insufficient".into();
            country.stats = None;
        }
        true
    }
}

fn expiry_after(updated_at: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(updated_at)
        .ok()
        .map(|parsed| {
            (parsed.with_timezone(&Utc) + chrono::Duration::hours(CACHE_TTL_HOURS))
                .to_rfc3339_opts(SecondsFormat::Micros, false)
        })
}

fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)
}

fn comparability_for(scope: &str, count: usize) -> &'static str {
    if scope.starts_with("model") {
        if count >= HIGH_CONFIDENCE_SAMPLES {
            "high"
        } else {
            "medium"
        }
    } else {
        match scope {
            "spec_city" | "spec_country" | "brand_city" | "brand_country" => "medium",
            _ => "low",
        }
    }
}

#[derive(Debug, Clone)]
pub enum MarketOutcome {
    Ok(MarketStats, Vec<i64>),
    Insufficient { found: usize },
    Unreliable { found: usize, reason: String },
}

fn percentile(sorted: &[i64], p: f64) -> i64 {
    if sorted.is_empty() {
        return 0;
    }
    let index = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// Evaluates a sample with the 1.5 IQR rule and returns only reliable
/// statistics. `found` is the cleaned sample size before outlier removal.
pub fn evaluate_prices(prices: &[i64], scope: &str) -> MarketOutcome {
    let found = prices.len();
    if found < MIN_SAMPLES {
        return MarketOutcome::Insufficient { found };
    }
    let mut sorted = prices.to_vec();
    sorted.sort_unstable();
    let q1 = percentile(&sorted, 0.25);
    let q3 = percentile(&sorted, 0.75);
    let iqr = (q3 - q1) as f64;
    let raw_median = percentile(&sorted, 0.5);
    // Two clearly separated price clusters are not a normal distribution:
    // detect them before relative outlier bounds can discard one cluster.
    for pair in sorted.windows(2) {
        let gap = pair[1] - pair[0];
        if gap as f64 > raw_median as f64 * 0.45 {
            let left = sorted.iter().filter(|price| **price <= pair[0]).count();
            let right = sorted.len() - left;
            if left >= 3 && right >= 3 {
                return MarketOutcome::Unreliable {
                    found,
                    reason: "Выборка распадается на разные ценовые группы.".into(),
                };
            }
        }
    }
    // 1.5 IQR (plan) plus relative guard rails so bait prices such as 1 KZT
    // cannot distort a small sample.
    let floor = ((q1 as f64 - IQR_FACTOR * iqr).round() as i64).max(raw_median / 5);
    let ceiling = ((q3 as f64 + IQR_FACTOR * iqr).round() as i64).min(raw_median.saturating_mul(4));
    let filtered: Vec<i64> = sorted
        .iter()
        .copied()
        .filter(|price| *price >= floor && *price <= ceiling)
        .collect();
    if filtered.len() < MIN_SAMPLES {
        return MarketOutcome::Unreliable {
            found,
            reason: format!(
                "После очистки выбросов осталось {} из {} необходимых аналогов.",
                filtered.len(),
                MIN_SAMPLES
            ),
        };
    }
    let median = if filtered.len() % 2 == 1 {
        filtered[filtered.len() / 2]
    } else {
        (filtered[filtered.len() / 2 - 1] + filtered[filtered.len() / 2]) / 2
    };
    if median <= 0 {
        return MarketOutcome::Unreliable {
            found,
            reason: "Цены в выборке некорректны.".into(),
        };
    }
    // Too wide a spread or two clearly separated price clusters make the
    // median unreliable.
    let filtered_iqr = (percentile(&filtered, 0.75) - percentile(&filtered, 0.25)) as f64;
    if filtered_iqr / median as f64 > 1.0 {
        return MarketOutcome::Unreliable {
            found,
            reason: "Цены слишком разбросаны для надёжной оценки.".into(),
        };
    }
    for pair in filtered.windows(2) {
        let gap = pair[1] - pair[0];
        if gap as f64 > median as f64 * 0.45 {
            let left = filtered.iter().filter(|price| **price <= pair[0]).count();
            let right = filtered.len() - left;
            if left >= 3 && right >= 3 {
                return MarketOutcome::Unreliable {
                    found,
                    reason: "Выборка распадается на разные ценовые группы.".into(),
                };
            }
        }
    }
    let stats = MarketStats {
        median,
        low: percentile(&filtered, 0.25),
        high: percentile(&filtered, 0.75),
        count: filtered.len(),
        scope: scope.to_string(),
        comparability: comparability_for(scope, filtered.len()).to_string(),
    };
    MarketOutcome::Ok(stats, filtered)
}

/// Median and IQR over a sample; kept as a convenience helper.
pub fn market_stats(prices: &[i64], scope: &str) -> Option<MarketStats> {
    market_stats_min(prices, scope, MIN_SAMPLES)
}

pub fn market_stats_min(prices: &[i64], scope: &str, min_count: usize) -> Option<MarketStats> {
    if prices.len() < min_count {
        return None;
    }
    match evaluate_prices(prices, scope) {
        MarketOutcome::Ok(mut stats, _) => {
            if stats.count < min_count {
                return None;
            }
            stats.comparability = comparability_for(scope, stats.count).to_string();
            Some(stats)
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct BookEntry {
    listing: Listing,
    identity: ProductIdentity,
    published_ts: Option<i64>,
}

#[derive(Debug, Clone)]
struct MatchedCandidate {
    sample: MarketSample,
    price_kzt: i64,
    city_lower: String,
    published_ts: i64,
    seller_id: Option<String>,
}

/// In-memory book of market observations indexed by recognized product.
#[derive(Debug, Default, Clone)]
pub struct MarketIndex {
    entries: Vec<BookEntry>,
    seen_urls: HashSet<String>,
}

impl MarketIndex {
    pub fn from_snapshots(snapshots: &[String]) -> Self {
        let mut index = Self::default();
        for text in snapshots {
            let Ok(value) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            let Ok(listing) = serde_json::from_value::<Listing>(value) else {
                continue;
            };
            index.push_listing(&listing);
        }
        index
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds a freshly observed listing. It becomes available for subsequent
    /// cards in the same cycle.
    pub fn push_listing(&mut self, listing: &Listing) {
        if listing.url.is_empty() || listing.title.trim().is_empty() {
            return;
        }
        let identity_key = olx_id(&listing.url).unwrap_or_else(|| listing.url.clone());
        if !self.seen_urls.insert(identity_key) {
            // Same observation refreshed: replace the older entry.
            if let Some(existing) = self.entries.iter_mut().find(|entry| {
                entry.listing.url == listing.url
                    || (olx_id(&entry.listing.url).is_some()
                        && olx_id(&entry.listing.url) == olx_id(&listing.url))
            }) {
                existing.listing = listing.clone();
                existing.identity = recognize(listing);
                existing.published_ts = listing.published_at.map(|date| date.timestamp());
            }
            return;
        }
        let identity = recognize(listing);
        let published_ts = listing.published_at.map(|date| date.timestamp());
        self.entries.push(BookEntry {
            listing: listing.clone(),
            identity,
            published_ts,
        });
    }

    /// Builds a complete assessment for one listing. `query` from the user
    /// profile is intentionally not part of the algorithm: search wording
    /// and user budgets must never change the market median.
    pub fn assess(
        &self,
        target: &Listing,
        city: &str,
        target_price: Option<i64>,
        source: &str,
    ) -> MarketAssessment {
        let identity = recognize(target);
        let updated_at = timestamp();
        let city = city.trim().to_string();
        let model_label = Some(identity.display_label());
        let base = MarketAssessment {
            version: MARKET_VERSION,
            status: "unknown_model".into(),
            stats: None,
            found: 0,
            required: MIN_SAMPLES,
            model_key: identity.model_key.clone(),
            model_label,
            city: city.clone(),
            updated_at: updated_at.clone(),
            source: source.to_string(),
            samples: Vec::new(),
            excluded_count: 0,
            excluded_reasons: BTreeMap::new(),
            message: None,
            target_price_kzt: target_price,
            delta_kzt: None,
            delta_percent: None,
            city_bucket: None,
            country_bucket: None,
            expires_at: expiry_after(&updated_at),
            product_type: Some(identity.product_type.clone()),
            identity: Some(identity.clone()),
            similar_products: Vec::new(),
            component_estimate: None,
        };
        if let Some(exclusion) = &identity.exclusion {
            let mut assessment = base;
            assessment.status = match exclusion.as_str() {
                "non_comparable" => "non_comparable".into(),
                "unknown_storage" | "missing_specs" => "insufficient".into(),
                "missing_model" => "unknown_model".into(),
                _ => "excluded".into(),
            };
            assessment.message = Some(exclusion_message(exclusion));
            return assessment;
        }
        let Some(target_model_key) = identity.model_key.as_deref() else {
            let mut assessment = base;
            assessment.status = "unknown_model".into();
            assessment.message =
                Some("Не удалось надёжно определить модель товара для сравнения с рынком.".into());
            return assessment;
        };
        let _ = target_model_key;
        let Some(target_base_key) = identity.base_model_key.as_deref() else {
            return base;
        };
        let target_identity = &identity;
        let now = Utc::now().timestamp();
        let freshness_cutoff = now - MAX_AGE_DAYS * 24 * 3600;
        let target_id = olx_id(&target.url).unwrap_or_else(|| target.url.clone());
        let city_lower = city.to_lowercase();

        let mut country_candidates: Vec<MatchedCandidate> = Vec::new();
        let mut city_candidates: Vec<MatchedCandidate> = Vec::new();
        let mut excluded: BTreeMap<String, usize> = BTreeMap::new();
        for entry in &self.entries {
            let candidate_identity = &entry.identity;
            if target.url == entry.listing.url
                || olx_id(&entry.listing.url).as_deref() == Some(target_id.as_str())
            {
                continue;
            }
            if candidate_identity.base_model_key.as_deref() != Some(target_base_key) {
                continue;
            }
            let mut excluded_reason: Option<&'static str> = None;
            if entry.published_ts.is_none() {
                excluded_reason = Some("unknown_date");
            } else if entry.published_ts.is_some_and(|ts| ts < freshness_cutoff) {
                excluded_reason = Some("too_old");
            } else if entry
                .listing
                .seller_id
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .is_empty()
            {
                excluded_reason = Some("unknown_seller");
            } else if let Some(reason) = candidate_identity.exclusion.as_deref() {
                excluded_reason = Some(match reason {
                    "unknown_storage" => "unknown_storage",
                    "storage_conflict" => "storage_conflict",
                    "ambiguous_storage" => "ambiguous_storage",
                    "multiple_models" => "multiple_models",
                    "accessory_or_parts" => "accessory_or_parts",
                    "damaged_or_bait" => "damaged_or_bait",
                    "installment_or_service" => "installment_or_service",
                    "replica" => "replica",
                    "multiple_items" => "multiple_items",
                    "legacy_ineligible" => "legacy_ineligible",
                    other => {
                        let _ = other;
                        "excluded"
                    }
                });
            } else if let Err(reason) =
                crate::product::compatibility::exact_match(target_identity, candidate_identity)
            {
                excluded_reason = Some(reason);
            } else if entry.listing.price_kzt.unwrap_or(0) <= 0 {
                excluded_reason = Some("invalid_price");
            }
            if let Some(reason) = excluded_reason {
                *excluded.entry(reason.to_string()).or_default() += 1;
                continue;
            }
            let price = entry.listing.price_kzt.unwrap_or(0);
            let listing = &entry.listing;
            let sample = MarketSample {
                url: listing.url.clone(),
                title: listing.title.clone(),
                price_kzt: price,
                city: listing.city.clone(),
                published_at: listing
                    .published_at
                    .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true)),
                seller_id: listing.seller_id.clone(),
            };
            let candidate = MatchedCandidate {
                sample,
                price_kzt: price,
                city_lower: listing.city.as_deref().unwrap_or_default().to_lowercase(),
                published_ts: entry.published_ts.expect("checked above"),
                seller_id: listing.seller_id.clone(),
            };
            if !city_lower.is_empty() && candidate.city_lower == city_lower {
                city_candidates.push(candidate.clone());
            }
            country_candidates.push(candidate);
        }

        let target_has_storage = target_identity.storage_gb.is_some();
        let city_scope = if target_has_storage {
            "model_memory_city"
        } else {
            "model_city"
        };
        let country_scope = if target_has_storage {
            "model_memory_country"
        } else {
            "model_country"
        };
        let city_result = if !city_lower.is_empty() {
            Some(evaluate_bucket(
                &city_candidates,
                city_scope,
                target_identity,
                target_price,
            ))
        } else {
            None
        };
        let country_result = evaluate_bucket(
            &country_candidates,
            country_scope,
            target_identity,
            target_price,
        );
        let city_bucket = city_result
            .as_ref()
            .map(|result| bucket_summary(city_scope, &city, result));
        let country_bucket = bucket_summary(country_scope, "Казахстан", &country_result);
        let bucket_rank = |status: &str| match status {
            "ok" => 3,
            "unreliable" => 2,
            "insufficient" => 1,
            _ => 0,
        };
        // Reliable city median always wins over a larger country sample.
        // Otherwise use a reliable country median, then the most informative
        // failure bucket (for example city has 1 analog while country has 8
        // but their prices are too dispersed).
        let pick_city = match &city_bucket {
            Some(city_summary) if city_summary.status == "ok" => true,
            Some(_) if country_bucket.status == "ok" => false,
            Some(city_summary) => {
                let city_rank = bucket_rank(&city_summary.status);
                let country_rank = bucket_rank(&country_bucket.status);
                city_rank > country_rank
                    || (city_rank == country_rank && city_summary.found >= country_bucket.found)
            }
            None => false,
        };
        let (chosen_bucket, chosen_result) = if pick_city {
            (
                city_bucket.clone().expect("city bucket exists"),
                city_result.as_ref().expect("city result exists"),
            )
        } else {
            (country_bucket.clone(), &country_result)
        };
        let mut assessment = base;
        assessment.model_key = identity.model_key.clone();
        assessment.model_label = Some(identity.display_label());
        assessment.city_bucket = city_bucket;
        assessment.country_bucket = Some(country_bucket);
        assessment.found = chosen_bucket.found;
        assessment.samples = chosen_result.samples.clone();
        assessment.stats = chosen_bucket.stats.clone();
        assessment.status = chosen_bucket.status.clone();
        match chosen_bucket.status.as_str() {
            "ok" => {
                if let Some(stats) = assessment.stats.as_ref()
                    && let Some(price) = target_price.filter(|price| *price > 0)
                {
                    let delta = price - stats.median;
                    assessment.delta_kzt = Some(delta);
                    assessment.delta_percent =
                        Some(((delta as f64 / stats.median as f64) * 1000.0).round() / 10.0);
                }
            }
            "unreliable" => {
                let reason = chosen_bucket
                    .message
                    .clone()
                    .unwrap_or_else(|| "цены аналогов слишком сильно различаются".into());
                assessment.message = Some(format!("Надёжная медиана пока недоступна. {reason}"));
            }
            _ => {
                assessment.message = Some(format!(
                    "Недостаточно данных для оценки рыночной стоимости. Найдено {} из {} необходимых аналогов.",
                    chosen_bucket.found, MIN_SAMPLES
                ));
            }
        }
        for (reason, count) in &chosen_result.extra_excluded {
            *assessment
                .excluded_reasons
                .entry(reason.clone())
                .or_default() += count;
        }
        for (reason, count) in &excluded {
            *assessment
                .excluded_reasons
                .entry(reason.clone())
                .or_default() += count;
        }
        assessment.excluded_count = assessment.excluded_reasons.values().sum();
        assessment.similar_products = self.similar_products(target_identity, &target_id, now);
        if target_identity.product_type == "desktop_pc" {
            assessment.component_estimate = self.component_estimate(target_identity, now).ok();
        }
        assessment
    }

    fn similar_products(
        &self,
        target: &ProductIdentity,
        target_id: &str,
        now: i64,
    ) -> Vec<SimilarSample> {
        let freshness_cutoff = now - MAX_AGE_DAYS * 24 * 3600;
        let mut similar = Vec::new();
        for entry in &self.entries {
            if similar.len() >= 20 {
                break;
            }
            if olx_id(&entry.listing.url).as_deref() == Some(target_id) {
                continue;
            }
            if entry.published_ts.is_none()
                || entry.published_ts.is_some_and(|ts| ts < freshness_cutoff)
                || entry
                    .listing
                    .seller_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty()
                || entry.identity.exclusion.is_some()
                || entry.listing.price_kzt.unwrap_or(0) <= 0
            {
                continue;
            }
            if crate::product::compatibility::exact_match(target, &entry.identity).is_ok() {
                continue;
            }
            let Some(differences) =
                crate::product::compatibility::similarity_differences(target, &entry.identity)
            else {
                continue;
            };
            if differences.is_empty() || differences.len() > 4 {
                continue;
            }
            similar.push(SimilarSample {
                url: entry.listing.url.clone(),
                title: entry.listing.title.clone(),
                price_kzt: entry.listing.price_kzt.unwrap_or(0),
                city: entry.listing.city.clone(),
                published_at: entry
                    .listing
                    .published_at
                    .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true)),
                seller_id: entry.listing.seller_id.clone(),
                product_type: entry.identity.product_type.clone(),
                model_label: entry.identity.display_label(),
                differences,
            });
        }
        similar
    }

    fn component_estimate(
        &self,
        target: &ProductIdentity,
        now: i64,
    ) -> Result<ComponentEstimate, ()> {
        let freshness_cutoff = now - MAX_AGE_DAYS * 24 * 3600;
        let eligible = |entry: &&BookEntry| {
            entry.published_ts.is_some_and(|ts| ts >= freshness_cutoff)
                && entry
                    .listing
                    .seller_id
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|seller| !seller.is_empty())
                && entry.identity.exclusion.is_none()
                && entry.listing.price_kzt.unwrap_or(0) > 0
        };
        let median = |prices: &mut Vec<i64>| -> Option<(i64, usize)> {
            if prices.len() < 3 {
                return None;
            }
            prices.sort_unstable();
            let mid = prices.len() / 2;
            let value = if prices.len().is_multiple_of(2) {
                (prices[mid - 1] + prices[mid]) / 2
            } else {
                prices[mid]
            };
            Some((value, prices.len()))
        };
        let mut priced = Vec::new();
        let mut unpriced = Vec::new();
        let mut total = 0i64;
        let specs = &target.specs;
        if let Some(cpu) = specs.cpu.as_deref() {
            let mut prices: Vec<i64> = self
                .entries
                .iter()
                .filter(eligible)
                .filter(|entry| entry.identity.product_type == "cpu")
                .filter(|entry| {
                    entry.identity.specs.cpu.as_deref() == Some(cpu)
                        || entry.identity.generation.as_deref() == Some(cpu)
                })
                .filter_map(|entry| entry.listing.price_kzt)
                .collect();
            if let Some((value, samples)) = median(&mut prices) {
                total += value;
                priced.push(ComponentPrice {
                    component: "cpu".into(),
                    label: "Процессор".into(),
                    median_kzt: value,
                    samples,
                });
            } else {
                unpriced.push("процессор".into());
            }
        } else {
            unpriced.push("процессор".into());
        }
        if let Some(gpu) = specs.gpu.as_deref() {
            let mut prices: Vec<i64> = self
                .entries
                .iter()
                .filter(eligible)
                .filter(|entry| entry.identity.product_type == "gpu")
                .filter(|entry| {
                    entry.identity.gpu.as_deref() == Some(gpu)
                        || entry
                            .identity
                            .model
                            .as_deref()
                            .is_some_and(|model| model.eq_ignore_ascii_case(gpu))
                })
                .filter_map(|entry| entry.listing.price_kzt)
                .collect();
            if let Some((value, samples)) = median(&mut prices) {
                total += value;
                priced.push(ComponentPrice {
                    component: "gpu".into(),
                    label: "Видеокарта".into(),
                    median_kzt: value,
                    samples,
                });
            } else {
                unpriced.push("видеокарта".into());
            }
        } else {
            unpriced.push("накопитель".into());
        }
        if let (Some(ram), Some(ram_type)) = (specs.ram_gb, specs.memory_type.as_deref()) {
            let mut prices: Vec<i64> = self
                .entries
                .iter()
                .filter(eligible)
                .filter(|entry| entry.identity.product_type == "ram")
                .filter(|entry| {
                    entry
                        .identity
                        .specs
                        .ram_gb
                        .or(entry.identity.specs.storage_gb)
                        == Some(ram)
                        && entry.identity.specs.memory_type.as_deref() == Some(ram_type)
                })
                .filter_map(|entry| entry.listing.price_kzt)
                .collect();
            if let Some((value, samples)) = median(&mut prices) {
                total += value;
                priced.push(ComponentPrice {
                    component: "ram".into(),
                    label: "Оперативная память".into(),
                    median_kzt: value,
                    samples,
                });
            } else {
                unpriced.push("оперативная память".into());
            }
        } else {
            unpriced.push("оперативная память".into());
        }
        if let Some(storage) = specs.storage_gb {
            let mut prices: Vec<i64> = self
                .entries
                .iter()
                .filter(eligible)
                .filter(|entry| {
                    matches!(
                        entry.identity.product_type.as_str(),
                        "ssd" | "hdd" | "storage"
                    )
                })
                .filter(|entry| {
                    entry.identity.specs.storage_gb == Some(storage)
                        && (specs.storage_type.is_none()
                            || entry.identity.specs.storage_type == specs.storage_type)
                })
                .filter_map(|entry| entry.listing.price_kzt)
                .collect();
            if let Some((value, samples)) = median(&mut prices) {
                total += value;
                priced.push(ComponentPrice {
                    component: "storage".into(),
                    label: "Накопитель".into(),
                    median_kzt: value,
                    samples,
                });
            } else {
                unpriced.push("накопитель".into());
            }
        } else {
            unpriced.push("накопитель".into());
        }
        if priced.is_empty() {
            return Err(());
        }
        Ok(ComponentEstimate {
            total_known_kzt: total,
            priced,
            unpriced,
            note: "Справочная сумма известных рыночных ориентиров компонентов. Это не медиана готового компьютера.".into(),
        })
    }

    /// Legacy helper for callers that only need the numeric stats.
    pub fn stats_for(
        &self,
        city: &str,
        _query: &str,
        target_title: &str,
        target_attributes: &Map<String, Value>,
        exclude_url: &str,
    ) -> Option<MarketStats> {
        let target = Listing {
            url: exclude_url.to_string(),
            title: target_title.to_string(),
            attributes: target_attributes
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            ..Default::default()
        };
        let assessment = self.assess(&target, city, None, "observations");
        assessment.stats
    }

    /// Legacy helper returning exact prices for tests/diagnostics.
    pub fn sample(
        &self,
        city: &str,
        _query: &str,
        target_title: &str,
        target_attributes: &Map<String, Value>,
        exclude_url: &str,
    ) -> (Vec<i64>, &'static str, usize) {
        let target = Listing {
            url: exclude_url.to_string(),
            title: target_title.to_string(),
            attributes: target_attributes
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            ..Default::default()
        };
        let assessment = self.assess(&target, city, None, "observations");
        if let Some(stats) = assessment.stats.as_ref() {
            let scope_static = match stats.scope.as_str() {
                "model_memory_city" => "model_memory_city",
                "model_city" => "model_city",
                "model_memory_country" => "model_memory_country",
                "model_country" => "model_country",
                _ => "model_country",
            };
            (
                assessment
                    .samples
                    .iter()
                    .map(|sample| sample.price_kzt)
                    .collect(),
                scope_static,
                MIN_SAMPLES,
            )
        } else {
            (Vec::new(), "country", MIN_SAMPLES)
        }
    }
}

struct BucketResult {
    outcome: MarketOutcome,
    samples: Vec<MarketSample>,
    extra_excluded: BTreeMap<String, usize>,
}

fn bucket_summary(scope: &str, label: &str, result: &BucketResult) -> MarketBucket {
    match &result.outcome {
        MarketOutcome::Ok(stats, _) => {
            let mut stats = stats.clone();
            stats.comparability = comparability_for(&stats.scope, stats.count).to_string();
            MarketBucket {
                scope: stats.scope.clone(),
                label: label.to_string(),
                status: "ok".into(),
                found: stats.count,
                required: MIN_SAMPLES,
                stats: Some(stats),
                message: None,
            }
        }
        MarketOutcome::Insufficient { found } => MarketBucket {
            scope: scope.to_string(),
            label: label.to_string(),
            status: "insufficient".into(),
            found: *found,
            required: MIN_SAMPLES,
            stats: None,
            message: None,
        },
        MarketOutcome::Unreliable { found, reason } => MarketBucket {
            scope: scope.to_string(),
            label: label.to_string(),
            status: "unreliable".into(),
            found: *found,
            required: MIN_SAMPLES,
            stats: None,
            message: Some(reason.clone()),
        },
    }
}

fn evaluate_bucket(
    candidates: &[MatchedCandidate],
    scope: &str,
    _target: &ProductIdentity,
    _target_price: Option<i64>,
) -> BucketResult {
    // Deduplicate repeated publications and limit one seller's influence.
    let mut excluded: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut seen_publications: HashSet<String> = HashSet::new();
    let mut seller_counts: HashMap<String, usize> = HashMap::new();
    let mut sorted: Vec<&MatchedCandidate> = candidates.iter().collect();
    sorted.sort_by(|left, right| {
        right
            .published_ts
            .cmp(&left.published_ts)
            .then_with(|| left.price_kzt.cmp(&right.price_kzt))
    });
    let mut eligible: Vec<&MatchedCandidate> = Vec::new();
    for candidate in sorted {
        let identity =
            olx_id(&candidate.sample.url).unwrap_or_else(|| candidate.sample.url.clone());
        if !seen_urls.insert(identity) {
            *excluded.entry("duplicate".into()).or_default() += 1;
            continue;
        }
        if let Some(seller) = &candidate.seller_id {
            let normalized_title = candidate
                .sample
                .title
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let publication_key = format!("{seller}|{normalized_title}|{}", candidate.price_kzt);
            if !seen_publications.insert(publication_key) {
                *excluded.entry("duplicate".into()).or_default() += 1;
                continue;
            }
            let count = seller_counts.entry(seller.clone()).or_default();
            if *count >= MAX_PER_SELLER {
                *excluded.entry("seller_limit".into()).or_default() += 1;
                continue;
            }
            *count += 1;
        }
        eligible.push(candidate);
    }
    let prices: Vec<i64> = eligible
        .iter()
        .map(|candidate| candidate.price_kzt)
        .collect();
    let outcome = evaluate_prices(&prices, scope);
    let (samples, removed) = match &outcome {
        MarketOutcome::Ok(_, kept) => {
            let mut remaining: HashMap<i64, usize> = HashMap::new();
            for price in kept {
                *remaining.entry(*price).or_default() += 1;
            }
            let mut samples = Vec::new();
            for candidate in &eligible {
                if samples.len() >= 40 {
                    break;
                }
                if let Some(count) = remaining.get_mut(&candidate.price_kzt)
                    && *count > 0
                {
                    *count -= 1;
                    samples.push(candidate.sample.clone());
                }
            }
            (samples, prices.len().saturating_sub(kept.len()))
        }
        _ => (
            eligible
                .iter()
                .take(20)
                .map(|candidate| candidate.sample.clone())
                .collect(),
            0,
        ),
    };
    if removed > 0 {
        *excluded.entry("outlier".into()).or_default() += removed;
    }
    BucketResult {
        outcome,
        samples,
        extra_excluded: excluded,
    }
}

fn exclusion_message(reason: &str) -> String {
    match reason {
        "unknown_storage" => {
            "Не удалось определить объём памяти товара для точного сравнения с рынком.".into()
        }
        "storage_conflict" => {
            "Характеристики и заголовок противоречат друг другу по объёму памяти.".into()
        }
        "ambiguous_storage" => "В объявлении указано несколько разных объёмов памяти.".into(),
        "multiple_models" => "В объявлении упоминается несколько разных моделей.".into(),
        "accessory_or_parts" => "Это аксессуар или запчасть, а не товар целиком.".into(),
        "damaged_or_bait" => "Объявление о неисправном товаре или приманка.".into(),
        "installment_or_service" => {
            "Это рассрочка, обмен, аренда или другая услуга, а не полная цена товара.".into()
        }
        "replica" => "Объявление о копии или реплике.".into(),
        other => format!("Объявление исключено из рыночной выборки: {other}."),
    }
}

static REFRESH_LOCKS: Lazy<AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
    Lazy::new(|| AsyncMutex::new(HashMap::new()));
static REFRESH_EPOCH: Lazy<std::sync::Mutex<HashMap<String, u64>>> =
    Lazy::new(|| std::sync::Mutex::new(HashMap::new()));

fn refresh_epoch(key: &str) -> u64 {
    REFRESH_EPOCH
        .lock()
        .expect("refresh epoch mutex")
        .get(key)
        .copied()
        .unwrap_or(0)
}

fn bump_refresh_epoch(key: &str) -> u64 {
    let mut epochs = REFRESH_EPOCH.lock().expect("refresh epoch mutex");
    let entry = epochs.entry(key.to_string()).or_default();
    *entry += 1;
    *entry
}

async fn refresh_lock(key: &str) -> Arc<AsyncMutex<()>> {
    let mut locks = REFRESH_LOCKS.lock().await;
    locks
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(AsyncMutex::new(())))
        .clone()
}

#[derive(Debug, thiserror::Error)]
pub enum MarketRefreshError {
    #[error("Слишком много обновлений рыночных данных. Попробуйте позже.")]
    RateLimited,
    #[error("Не удалось получить рыночные данные: {0}")]
    Collector(String),
    #[error("OLX вернул неполный ответ, повтор будет выполнен позже: {0}")]
    Partial(String),
    #[error("Ошибка локальной базы данных: {0}")]
    Storage(String),
}

async fn market_db<T: Send + 'static>(
    db_path: &Path,
    work: impl FnMut(&mut Connection) -> Result<T, StorageError> + Send + 'static,
) -> Result<T, MarketRefreshError> {
    let mut work = work;
    crate::service::db_call(db_path, move |connection| {
        work(connection).map_err(crate::service::ServiceError::Storage)
    })
    .await
    .map_err(|error| MarketRefreshError::Storage(error.to_string()))
}

fn cache_times() -> (String, String) {
    let now = Utc::now();
    (
        now.to_rfc3339_opts(SecondsFormat::Micros, false),
        (now + chrono::Duration::hours(CACHE_TTL_HOURS))
            .to_rfc3339_opts(SecondsFormat::Micros, false),
    )
}

/// Converts a listing into an observation row for the independent market
/// database. Excluded listings are stored too so the UI can report why they
/// were not used.
pub fn observation_row_from_listing(
    listing: &Listing,
    source: &str,
) -> Option<MarketObservationRow> {
    let price = listing.price_kzt.filter(|price| *price > 0)?;
    let identity = recognize(listing);
    let base_model_key = identity.base_model_key.clone();
    let model_key = identity.model_key.clone().unwrap_or_else(|| {
        if identity.product_type.trim().is_empty() || identity.product_type == "other" {
            "unrecognized:other".into()
        } else {
            format!("unrecognized:{}", identity.product_type)
        }
    });
    let now = Utc::now();
    let mut stored = listing.clone();
    // Never invent a publication date: listings without a known date stay
    // in observations for diagnostics but are excluded from market samples.
    stored.market_eligible = Some(
        listing.market_eligible != Some(false)
            && crate::listing::market_exclusion(&format!(
                "{} {}",
                listing.title, listing.description
            ))
            .is_none(),
    );
    let published_at = stored
        .published_at
        .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true));
    let expires_at = (stored.published_at.unwrap_or(now) + chrono::Duration::days(MAX_AGE_DAYS))
        .to_rfc3339_opts(SecondsFormat::Secs, true);
    let snapshot = serde_json::to_string(&stored).ok()?;
    Some(MarketObservationRow {
        url: listing.url.clone(),
        olx_id: olx_id(&listing.url),
        model_key,
        base_model_key,
        product_type: identity.product_type.clone(),
        category_id: identity.category_id,
        specs_json: serde_json::to_string(&identity.specs).unwrap_or_else(|_| "{}".into()),
        identity_json: serde_json::to_string(&identity).unwrap_or_else(|_| "{}".into()),
        recognition_version: i64::from(identity.recognition_version),
        city: listing.city.clone(),
        price_kzt: price,
        published_at,
        seller_id: listing.seller_id.clone(),
        snapshot,
        source: source.to_string(),
        observed_at: now.to_rfc3339_opts(SecondsFormat::Micros, false),
        last_seen_at: now.to_rfc3339_opts(SecondsFormat::Micros, false),
        expires_at,
    })
}

/// Adds the single persisted market assessment to the model payload. The
/// model sees user budget, manual reference and actual market data as
/// separate fields and never recalculates percentages itself.
pub fn enrich_payload_with_market(payload: &mut Value, assessment: &MarketAssessment) {
    let Some(criteria) = payload.get_mut("criteria").and_then(Value::as_object_mut) else {
        return;
    };
    criteria.insert(
        "market_status".into(),
        Value::String(assessment.status.clone()),
    );
    criteria.insert("market_version".into(), Value::from(MARKET_VERSION));
    criteria.insert(
        "market_model".into(),
        assessment
            .model_label
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    criteria.insert("market_city".into(), Value::String(assessment.city.clone()));
    criteria.insert("market_found".into(), Value::from(assessment.found as u64));
    criteria.insert(
        "market_required".into(),
        Value::from(assessment.required as u64),
    );
    criteria.insert(
        "market_fingerprint".into(),
        Value::String(analysis_market_hash(assessment)),
    );
    criteria.insert(
        "market_excluded_count".into(),
        Value::from(assessment.excluded_count as u64),
    );
    if let Some(stats) = assessment.stats() {
        criteria.insert("market_price_kzt".into(), Value::from(stats.median));
        criteria.insert("market_median_kzt".into(), Value::from(stats.median));
        criteria.insert("market_low_kzt".into(), Value::from(stats.low));
        criteria.insert("market_high_kzt".into(), Value::from(stats.high));
        criteria.insert("market_scope".into(), Value::String(stats.scope.clone()));
        criteria.insert("market_sample".into(), Value::from(stats.count as u64));
        criteria.insert(
            "market_comparability".into(),
            Value::String(stats.comparability.clone()),
        );
        criteria.insert(
            "market_delta_kzt".into(),
            assessment.delta_kzt.map(Value::from).unwrap_or(Value::Null),
        );
        criteria.insert(
            "market_delta_percent".into(),
            assessment
                .delta_percent
                .map(Value::from)
                .unwrap_or(Value::Null),
        );
    } else {
        criteria.insert("market_price_kzt".into(), Value::Null);
        criteria.insert("market_median_kzt".into(), Value::Null);
        criteria.insert("market_low_kzt".into(), Value::Null);
        criteria.insert("market_high_kzt".into(), Value::Null);
        criteria.insert("market_scope".into(), Value::String("insufficient".into()));
        criteria.insert("market_sample".into(), Value::from(0u64));
        criteria.insert("market_comparability".into(), Value::Null);
        criteria.insert("market_delta_kzt".into(), Value::Null);
        criteria.insert("market_delta_percent".into(), Value::Null);
    }
    criteria.insert(
        "market_message".into(),
        assessment
            .message
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
}

/// Recomputes persisted assessments for every run item from the shared
/// observations table.
pub fn recompute_all_run_markets(
    connection: &Connection,
    source: &str,
) -> storage::StorageResult<usize> {
    let snapshots = storage::market_observation_snapshots(connection)?;
    let index = MarketIndex::from_snapshots(&snapshots);
    let contexts = storage::run_items_market_context(connection)?;
    let mut updated = 0usize;
    for (run_id, listing_id, snapshot, profile, _) in contexts {
        let Ok(listing) = serde_json::from_str::<Listing>(&snapshot) else {
            continue;
        };
        let identity = recognize(&listing);
        storage::update_run_item_identity_columns(connection, run_id, listing_id, &identity)?;
        let Ok(config) = Config::from_profile_json(&profile) else {
            continue;
        };
        let assessment = index.assess(&listing, &config.city, listing.price_kzt, source);
        let json = serde_json::to_string(&assessment)?;
        storage::update_run_item_market(connection, run_id, listing_id, &json)?;
        updated += 1;
    }
    Ok(updated)
}

/// Recomputes only the cards belonging to the affected base models, using
/// the indexed run_items.base_model_key column. Used after normal search
/// observations arrive.
pub fn recompute_models_market(
    transaction: &rusqlite::Transaction<'_>,
    base_model_keys: &HashSet<String>,
    source: &str,
) -> storage::StorageResult<usize> {
    if base_model_keys.is_empty() {
        return Ok(0);
    }
    let now = timestamp();
    let mut updated = 0usize;
    for base_key in base_model_keys {
        let contexts = storage::run_items_market_context_for_model(transaction, base_key)?;
        if contexts.is_empty() {
            continue;
        }
        let snapshots =
            storage::market_observation_snapshots_for_model(transaction, base_key, &now)?;
        let index = MarketIndex::from_snapshots(&snapshots);
        for (run_id, listing_id, snapshot, profile, _) in contexts {
            let Ok(listing) = serde_json::from_str::<Listing>(&snapshot) else {
                continue;
            };
            let Ok(config) = Config::from_profile_json(&profile) else {
                continue;
            };
            let assessment = index.assess(&listing, &config.city, listing.price_kzt, source);
            let json = serde_json::to_string(&assessment)?;
            storage::update_run_item_market(transaction, run_id, listing_id, &json)?;
            updated += 1;
        }
    }
    Ok(updated)
}

fn reindex_stored_observations(connection: &Connection) -> storage::StorageResult<()> {
    for mut row in storage::all_market_observations(connection)? {
        let Ok(mut listing) = serde_json::from_str::<Listing>(&row.snapshot) else {
            continue;
        };
        listing.market_eligible = Some(
            listing.market_eligible != Some(false)
                && crate::listing::market_exclusion(&format!(
                    "{} {}",
                    listing.title, listing.description
                ))
                .is_none(),
        );
        let identity = recognize(&listing);
        row.model_key = identity.model_key.clone().unwrap_or_else(|| {
            if identity.product_type.trim().is_empty() || identity.product_type == "other" {
                "unrecognized:other".into()
            } else {
                format!("unrecognized:{}", identity.product_type)
            }
        });
        row.base_model_key = identity.base_model_key.clone();
        row.product_type = identity.product_type.clone();
        row.category_id = identity.category_id;
        row.specs_json = serde_json::to_string(&identity.specs).unwrap_or_else(|_| "{}".into());
        row.identity_json = serde_json::to_string(&identity).unwrap_or_else(|_| "{}".into());
        row.recognition_version = i64::from(identity.recognition_version);
        row.city = listing.city.clone();
        row.price_kzt = listing.price_kzt.unwrap_or(row.price_kzt);
        row.published_at = listing
            .published_at
            .map(|date| date.to_rfc3339_opts(SecondsFormat::Secs, true));
        row.seller_id = listing.seller_id.clone();
        row.snapshot = serde_json::to_string(&listing)?;
        storage::update_market_observation_identity(connection, &row)?;
    }
    Ok(())
}

/// One-time migration helper: re-recognizes stored observations, seeds
/// independent observations from existing snapshots and recalculates stored
/// market medians with the new algorithm. Does not start any paid AI calls.
pub fn ensure_market_backfill(connection: &mut Connection) -> storage::StorageResult<usize> {
    let version = storage::get_app_setting(connection, "market_backfill_version")?
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    if version >= MARKET_VERSION {
        return Ok(0);
    }
    reindex_stored_observations(connection)?;
    let existing_urls: HashSet<String> = storage::all_market_observations(connection)?
        .into_iter()
        .map(|row| row.url)
        .collect();
    let snapshots = storage::market_snapshots(connection)?;
    for text in snapshots {
        let Ok(listing) = serde_json::from_str::<Listing>(&text) else {
            continue;
        };
        if existing_urls.contains(&listing.url) {
            continue;
        }
        if let Some(row) = observation_row_from_listing(&listing, "legacy") {
            storage::upsert_market_observation(connection, &row)?;
        }
    }
    let now = timestamp();
    storage::prune_expired_market_observations(connection, &now)?;
    let updated = recompute_all_run_markets(connection, "observations")?;
    storage::clear_all_market_cache(connection)?;
    storage::set_app_setting(
        connection,
        "market_backfill_version",
        &MARKET_VERSION.to_string(),
    )?;
    Ok(updated)
}

/// Stable fingerprint of the market facts that influenced an AI analysis.
/// Timestamps, sample URLs and exclusion counters do not trigger a costly
/// re-analysis; status, median, range and product configuration do.
pub fn analysis_market_hash(assessment: &MarketAssessment) -> String {
    use sha2::{Digest, Sha256};
    let stats = assessment.stats.as_ref().map(|stats| {
        serde_json::json!({
            "median": stats.median,
            "low": stats.low,
            "high": stats.high,
            "count": stats.count,
            "scope": stats.scope,
            "comparability": stats.comparability,
        })
    });
    let canonical = serde_json::json!({
        "status": assessment.status,
        "model_key": assessment.model_key,
        "city": assessment.city.to_lowercase(),
        "stats": stats,
    });
    hex::encode(Sha256::digest(canonical.to_string().as_bytes()))
}

pub fn market_json_analysis_hash(market_json: Option<&str>) -> String {
    market_json
        .and_then(|text| serde_json::from_str::<MarketAssessment>(text).ok())
        .map(|assessment| analysis_market_hash(&assessment))
        .unwrap_or_else(|| "legacy".into())
}

async fn load_index_for_base(
    db_path: &Path,
    base_key: &str,
) -> Result<MarketIndex, MarketRefreshError> {
    let base_key = base_key.to_string();
    let snapshots = market_db(db_path, move |connection| {
        let now = timestamp();
        storage::market_observation_snapshots_for_model(connection, &base_key, &now)
    })
    .await?;
    Ok(MarketIndex::from_snapshots(&snapshots))
}

async fn fresh_refresh_cache(
    db_path: &Path,
    base_key: &str,
    city_key: &str,
) -> Result<Option<storage::MarketRefreshCache>, MarketRefreshError> {
    let base_key = base_key.to_string();
    let city_key = city_key.to_string();
    market_db(db_path, move |connection| {
        let now = timestamp();
        storage::market_refresh_cache(connection, &base_key, &city_key, &now)
    })
    .await
}

async fn compute_assessment(
    db_path: &Path,
    target: &Listing,
    base_key: &str,
    city: &str,
    source: &str,
    updated_at: Option<String>,
) -> Result<MarketAssessment, MarketRefreshError> {
    let index = load_index_for_base(db_path, base_key).await?;
    let mut assessment = index.assess(target, city, target.price_kzt, source);
    if let Some(updated_at) = updated_at {
        assessment.expires_at = expiry_after(&updated_at);
        assessment.updated_at = updated_at;
    }
    Ok(assessment)
}

/// Independent market refresh: queries OLX without user budget or keyword
/// filters (at most three pages), stores observations and recalculates all
/// affected run items. The shared cache stores only freshness of the
/// observation query; each listing gets its own assessment with its own
/// exclusion of self, delta and percentages. Concurrent refreshes of one
/// model are coalesced, including manual forced refreshes.
fn normalized_query_key(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Shared market refresh cache and lock scope: same base model in different
/// categories or with different search phrases (for example S24 vs S24 FE)
/// must never reuse each other's observation request.
fn market_scope_key(base_key: &str, category_id: Option<i64>, query: &str) -> String {
    format!(
        "{}|cat={}|query={}",
        base_key,
        category_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "none".into()),
        normalized_query_key(query)
    )
}

impl MarketAssessment {
    /// Whether a background refresh should be requested for this assessment.
    /// Reliable medians are refreshed only after their expiry; insufficient
    /// and unreliable samples need another OLX query when a new card version
    /// is observed or a watch cycle revisits the card.
    pub fn needs_refresh_at(&self, now: DateTime<Utc>) -> bool {
        match self.status.as_str() {
            "ok" => {
                if self.expires_at.is_none() {
                    return true;
                }
                self.expired(now)
            }
            "insufficient" | "unreliable" => true,
            _ => false,
        }
    }
}

pub async fn refresh_market_for_listing(
    db_path: PathBuf,
    collector: Arc<dyn Collector>,
    target: Listing,
    city: String,
    force: bool,
) -> Result<MarketAssessment, MarketRefreshError> {
    let identity = recognize(&target);
    let city_text = city.trim().to_string();
    if !identity.comparable() {
        return Ok(MarketIndex::default().assess(
            &target,
            &city_text,
            target.price_kzt,
            "observations",
        ));
    }
    let model_key = identity
        .model_key
        .clone()
        .expect("comparable identity has model_key");
    let base_key = identity
        .base_model_key
        .clone()
        .unwrap_or_else(|| model_key.clone());
    let query = identity.search_query();
    let category_id = identity
        .category_id
        .or_else(|| crate::product::registry::default_category_id(&identity.product_type));
    let scope_key = market_scope_key(&base_key, category_id, &query);
    let city_key = city_text.to_lowercase();
    let lock_key = format!("{}|{scope_key}|{city_key}", db_path.display());
    let start_epoch = refresh_epoch(&lock_key);

    if !force && let Some(cache) = fresh_refresh_cache(&db_path, &scope_key, &city_key).await? {
        return compute_assessment(
            &db_path,
            &target,
            &base_key,
            &city_text,
            "observations",
            Some(cache.refreshed_at),
        )
        .await;
    }

    let lock = refresh_lock(&lock_key).await;
    let _guard = lock.lock().await;
    if !force && let Some(cache) = fresh_refresh_cache(&db_path, &scope_key, &city_key).await? {
        return compute_assessment(
            &db_path,
            &target,
            &base_key,
            &city_text,
            "observations",
            Some(cache.refreshed_at),
        )
        .await;
    }
    if force && refresh_epoch(&lock_key) != start_epoch {
        // Another manual refresh of this model completed while this request
        // was waiting on the per-model lock; reuse its fresh observations.
        let cache = fresh_refresh_cache(&db_path, &scope_key, &city_key).await?;
        return compute_assessment(
            &db_path,
            &target,
            &base_key,
            &city_text,
            "olx",
            cache.map(|entry| entry.refreshed_at),
        )
        .await;
    }

    let model_key_for_log = model_key.clone();
    let base_key_for_log = base_key.clone();
    let city_key_for_log = city_key.clone();
    let allowed = market_db(&db_path, move |connection| {
        storage::claim_market_refresh(
            connection,
            &model_key_for_log,
            &base_key_for_log,
            &city_key_for_log,
            refresh_limit_per_hour(),
        )
    })
    .await?;
    if !allowed {
        return Err(MarketRefreshError::RateLimited);
    }

    let config = Config::market_search_for(&query, &city_text, category_id);
    let (sink_tx, mut sink_rx) = mpsc::unbounded_channel();
    let collect_result = collector
        .collect(
            config,
            CollectOptions {
                limit: None,
                known: HashSet::new(),
                check_known: true,
                market_mode: true,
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
    let collect_error = collect_result.error.clone();
    if listings.is_empty()
        && let Some(error) = collect_result.error
    {
        // A failed search is never silently treated as a completed job.
        return Err(MarketRefreshError::Collector(error));
    }
    let rows: Vec<MarketObservationRow> = listings
        .iter()
        .filter_map(|listing| observation_row_from_listing(listing, "olx"))
        .collect();

    let target_for_db = target.clone();
    let city_for_db = city_text.clone();
    let city_key_for_db = city_key.clone();
    let base_key_for_db = base_key.clone();
    let scope_key_for_db = scope_key.clone();
    let complete = collect_error.is_none();
    let (refreshed_at, expires_at) = cache_times();
    let refreshed_for_db = refreshed_at.clone();
    let expires_for_db = expires_at.clone();
    let assessment = market_db(&db_path, move |connection| {
        // Commit the sample, freshness marker and affected cards together.
        let transaction =
            connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let connection = &transaction;
        for row in &rows {
            storage::upsert_market_observation(connection, row)?;
        }
        let now_text = timestamp();
        storage::prune_expired_market_observations(connection, &now_text)?;
        // A partial response may contribute observed listings, but it must
        // never become a fresh cache marker or make a queued retry skip the
        // next OLX request.
        if complete {
            storage::save_market_refresh_cache(
                connection,
                &scope_key_for_db,
                &city_key_for_db,
                &refreshed_for_db,
                &expires_for_db,
                "olx",
            )?;
        } else {
            storage::clear_market_cache(connection, &scope_key_for_db, &city_key_for_db)?;
        }
        let snapshots = storage::market_observation_snapshots_for_model(
            connection,
            &base_key_for_db,
            &now_text,
        )?;
        let index = MarketIndex::from_snapshots(&snapshots);
        for (run_id, listing_id, snapshot, profile, _) in
            storage::run_items_market_context_for_model(connection, &base_key_for_db)?
        {
            let Ok(listing) = serde_json::from_str::<Listing>(&snapshot) else {
                continue;
            };
            let Ok(config) = Config::from_profile_json(&profile) else {
                continue;
            };
            let mut item_assessment =
                index.assess(&listing, &config.city, listing.price_kzt, "olx");
            item_assessment.expires_at = expiry_after(&refreshed_for_db);
            item_assessment.updated_at = refreshed_for_db.clone();
            let json = serde_json::to_string(&item_assessment)?;
            storage::update_run_item_market(connection, run_id, listing_id, &json)?;
        }
        // Always compute the returned assessment for the exact requested
        // listing/version, never reuse a sibling card's assessment from the
        // persisted run-item loop above.
        let mut target_assessment =
            index.assess(&target_for_db, &city_for_db, target_for_db.price_kzt, "olx");
        target_assessment.expires_at = expiry_after(&refreshed_for_db);
        target_assessment.updated_at = refreshed_for_db.clone();
        transaction.commit()?;
        Ok(target_assessment)
    })
    .await?;
    if complete {
        bump_refresh_epoch(&lock_key);
    } else if let Some(error) = collect_error {
        return Err(MarketRefreshError::Partial(error));
    }
    Ok(assessment)
}

#[derive(Clone)]
struct WorkerHandle {
    collector: Arc<tokio::sync::RwLock<Arc<dyn Collector>>>,
    notify: Arc<tokio::sync::Notify>,
}

static MARKET_WORKERS: Lazy<tokio::sync::Mutex<HashMap<PathBuf, WorkerHandle>>> =
    Lazy::new(|| tokio::sync::Mutex::new(HashMap::new()));

#[derive(Default)]
struct QueueRuntime {
    running: Option<String>,
    last_error: Option<String>,
    last_started_at: Option<String>,
    last_finished_at: Option<String>,
    processed: u64,
    dropped: u64,
}

static MARKET_RUNTIME: Lazy<std::sync::Mutex<QueueRuntime>> =
    Lazy::new(|| std::sync::Mutex::new(QueueRuntime::default()));

fn now_text() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false)
}

/// In-memory worker diagnostics. Persistent queue counters are merged from
/// `market_jobs` by the admin endpoint.
pub fn queue_status() -> Value {
    let runtime = MARKET_RUNTIME.lock().expect("market runtime mutex");
    let state = if runtime.running.is_some() {
        "running"
    } else if runtime.last_error.is_some() {
        "retrying"
    } else {
        "idle"
    };
    serde_json::json!({
        "state": state,
        "pending": 0,
        "running": runtime.running,
        "processed": runtime.processed,
        "coalesced": 0,
        "dropped": runtime.dropped,
        "retries": 0,
        "last_error": runtime.last_error,
        "last_started_at": runtime.last_started_at,
        "last_finished_at": runtime.last_finished_at,
        "next_retry_at": null,
        "capacity": 0,
    })
}

fn normalized_db_key(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// Starts (or refreshes the collector of) the persistent market worker for
/// one database path. The worker reads jobs from SQLite, so a server restart
/// never loses queued refreshes.
pub async fn ensure_market_worker(
    db_path: PathBuf,
    collector: Arc<dyn Collector>,
) -> Arc<tokio::sync::Notify> {
    let key = normalized_db_key(&db_path);
    let mut workers = MARKET_WORKERS.lock().await;
    if let Some(handle) = workers.get(&key) {
        *handle.collector.write().await = collector;
        let notify = handle.notify.clone();
        drop(workers);
        notify.notify_waiters();
        return notify;
    }
    let collector_slot = Arc::new(tokio::sync::RwLock::new(collector));
    let notify = Arc::new(tokio::sync::Notify::new());
    workers.insert(
        key,
        WorkerHandle {
            collector: collector_slot.clone(),
            notify: notify.clone(),
        },
    );
    drop(workers);
    let loop_db = db_path.clone();
    let loop_notify = notify.clone();
    tokio::spawn(async move {
        market_worker_loop(loop_db, collector_slot, loop_notify).await;
    });
    notify.notify_one();
    notify
}

pub async fn start_market_worker(db_path: PathBuf, collector: Arc<dyn Collector>) {
    let _ = ensure_market_worker(db_path, collector).await;
}

// Keep the handle alive without exposing its internals.
#[allow(dead_code)]
fn _handle_is_send_sync(_: &WorkerHandle) {}

async fn market_worker_loop(
    db_path: PathBuf,
    collector: Arc<tokio::sync::RwLock<Arc<dyn Collector>>>,
    notify: Arc<tokio::sync::Notify>,
) {
    let worker_id = format!(
        "worker-{}-{}",
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    if let Err(error) = market_db(&db_path, move |connection| {
        storage::recover_market_jobs(connection)
    })
    .await
    {
        eprintln!("Не удалось восстановить очередь рынка: {error}");
    }
    let poll = std::time::Duration::from_millis(worker_poll_ms());
    loop {
        if !db_path.exists() {
            break;
        }
        let claim_db = db_path.clone();
        let claim_worker = worker_id.clone();
        let claimed = market_db(&claim_db, move |connection| {
            storage::claim_next_market_job(connection, &claim_worker)
        })
        .await;
        match claimed {
            Ok(Some(job)) => {
                process_market_job(&db_path, &collector, job).await;
            }
            Ok(None) => {
                tokio::select! {
                    _ = notify.notified() => {}
                    _ = tokio::time::sleep(poll) => {}
                }
            }
            Err(error) => {
                if let Ok(mut runtime) = MARKET_RUNTIME.lock() {
                    runtime.last_error = Some(format!("Очередь рынка: {error}"));
                }
                tokio::time::sleep(poll).await;
            }
        }
    }
}

fn http_status_from_error(message: &str) -> Option<i64> {
    regex::Regex::new(r"(?i)(?:http|статус|status)\s*(\d{3})")
        .ok()
        .and_then(|regex| regex.captures(message))
        .and_then(|captures| captures[1].parse::<i64>().ok())
        .or_else(|| {
            if message.contains("429") {
                Some(429)
            } else if message.contains("503") {
                Some(503)
            } else {
                None
            }
        })
}

async fn schedule_market_job_retry(
    db_path: &Path,
    job_id: i64,
    next_attempt_at: String,
    error: String,
    http_status: Option<i64>,
    charge_attempt: bool,
) {
    let error_for_db = error.clone();
    let next_for_db = next_attempt_at.clone();
    let result = market_db(db_path, move |connection| {
        storage::retry_market_job(
            connection,
            job_id,
            &next_for_db,
            &error_for_db,
            http_status,
            charge_attempt,
        )
    })
    .await;
    if let Ok(mut runtime) = MARKET_RUNTIME.lock() {
        runtime.last_error = Some(error);
    }
    if let Err(db_error) = result {
        eprintln!("Не удалось сохранить повтор задания рынка: {db_error}");
    }
}

async fn process_market_job(
    db_path: &Path,
    collector_slot: &Arc<tokio::sync::RwLock<Arc<dyn Collector>>>,
    job: storage::MarketJob,
) {
    {
        let mut runtime = MARKET_RUNTIME.lock().expect("market runtime mutex");
        runtime.running = Some(format!("{}|{}", job.base_model_key, job.city));
        runtime.last_started_at = Some(now_text());
    }
    let target = match serde_json::from_str::<Listing>(&job.target_snapshot) {
        Ok(listing) => listing,
        Err(error) => {
            let next = now_text();
            schedule_market_job_retry(
                db_path,
                job.id,
                next,
                format!("Повреждён снимок задания рынка: {error}"),
                None,
                true,
            )
            .await;
            if let Ok(mut runtime) = MARKET_RUNTIME.lock() {
                runtime.running = None;
                runtime.last_finished_at = Some(now_text());
            }
            return;
        }
    };
    let collector = collector_slot.read().await.clone();
    let outcome = refresh_market_for_listing(
        db_path.to_path_buf(),
        collector,
        target,
        job.city.clone(),
        false,
    )
    .await;
    match outcome {
        Ok(_) => {
            let complete = market_db(db_path, move |connection| {
                storage::complete_market_job(connection, job.id)
            })
            .await;
            if let Err(error) = complete {
                schedule_market_job_retry(
                    db_path,
                    job.id,
                    now_text(),
                    format!("Не удалось завершить задание рынка: {error}"),
                    None,
                    false,
                )
                .await;
            }
            if let Ok(mut runtime) = MARKET_RUNTIME.lock() {
                runtime.processed += 1;
                runtime.last_error = None;
            }
        }
        Err(MarketRefreshError::RateLimited) => {
            let next = market_db(db_path, |connection| {
                storage::market_refresh_next_window(connection)
            })
            .await
            .unwrap_or_else(|_| {
                (Utc::now() + chrono::Duration::minutes(5))
                    .to_rfc3339_opts(SecondsFormat::Micros, false)
            });
            schedule_market_job_retry(
                db_path,
                job.id,
                next,
                "Достигнут часовой лимит дополнительных поисков OLX; задание перенесено".into(),
                Some(429),
                false,
            )
            .await;
        }
        Err(error) => {
            let http_status = http_status_from_error(&error.to_string());
            let delay = retry_delay_seconds(job.attempts.max(1));
            let next = (Utc::now() + chrono::Duration::seconds(delay))
                .to_rfc3339_opts(SecondsFormat::Micros, false);
            schedule_market_job_retry(
                db_path,
                job.id,
                next,
                format!("Не удалось обновить рыночные данные: {error}"),
                http_status,
                true,
            )
            .await;
            if let Ok(mut runtime) = MARKET_RUNTIME.lock() {
                runtime.dropped += 0;
            }
        }
    }
    if let Ok(mut runtime) = MARKET_RUNTIME.lock() {
        runtime.running = None;
        runtime.last_finished_at = Some(now_text());
    }
}

/// Persists a background OLX market refresh into SQLite and wakes the worker.
/// Duplicate base model/city/category/query jobs coalesce in the database.
pub async fn enqueue_market_refresh(
    db_path: PathBuf,
    collector: Arc<dyn Collector>,
    listing: Listing,
    city: String,
    run_id: Option<i64>,
    owner_user_id: Option<i64>,
) -> Result<(), MarketRefreshError> {
    let identity = recognize(&listing);
    if !identity.comparable() {
        return Ok(());
    }
    let Some(base_model_key) = identity.base_model_key.clone() else {
        return Ok(());
    };
    let model_key = identity
        .model_key
        .clone()
        .unwrap_or_else(|| base_model_key.clone());
    let query = identity.search_query();
    let category_id = identity
        .category_id
        .or_else(|| crate::product::registry::default_category_id(&identity.product_type));
    let query_key = normalized_query_key(&query);
    let scope_key = market_scope_key(&base_model_key, category_id, &query);
    let dedupe_key = format!(
        "{}|{}|{}|{}",
        base_model_key,
        city.trim().to_lowercase(),
        category_id.map(|id| id.to_string()).unwrap_or_default(),
        query_key
    );
    let target_snapshot = serde_json::to_string(&listing)
        .map_err(|error| MarketRefreshError::Storage(error.to_string()))?;
    let olx_id = olx_id(&listing.url);
    let listing_url = listing.url.clone();
    let job = storage::NewMarketJob {
        dedupe_key,
        base_model_key,
        model_key,
        product_type: identity.product_type.clone(),
        category_id,
        query,
        city: city.trim().to_string(),
        listing_id: None,
        run_id,
        owner_user_id,
        priority: 50,
        max_attempts: max_job_attempts(),
        target_snapshot,
        olx_id,
        listing_url,
    };
    // A small sample is common. Until the successful search expires, another
    // job would only read its marker, compute a result and discard it.
    let queued = market_db(&db_path, move |connection| {
        if storage::market_refresh_cache(connection, &scope_key, &job.city, &timestamp())?.is_some()
        {
            return Ok(false);
        }
        storage::enqueue_market_job(connection, job.clone()).map(|_| true)
    })
    .await?;
    if queued {
        ensure_market_worker(db_path, collector).await.notify_one();
    }
    Ok(())
}

/// Waits until the persistent queue has no active jobs (used by tests and
/// graceful checks). Bounded to avoid hanging diagnostics.
pub async fn wait_market_refresh_queue_idle(db_path: &Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let active = market_db(db_path, |connection| {
            connection
                .query_row(
                    "SELECT count(*) FROM market_jobs WHERE status IN ('pending','running','retry')",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(storage::StorageError::from)
        })
        .await
        .unwrap_or(0);
        if active == 0 || std::time::Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
}

#[cfg(test)]
#[path = "market/v6_tests.rs"]
mod v6_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(id: usize, title: &str, price: i64, attrs: Value) -> String {
        serde_json::json!({
            "url": format!("https://www.olx.kz/d/obyavlenie/x-ID{id}.html"),
            "title": title,
            "price_kzt": price,
            "city": "Алматы",
            "published_at": Utc::now().to_rfc3339(),
            "seller_id": format!("seller-{id}"),
            "attributes": attrs,
        })
        .to_string()
    }

    fn s24_attrs() -> Value {
        serde_json::json!({"state": "Б/у", "capacity": "128 Гб", "mobile_phone_manufacturer": "Samsung"})
    }

    #[test]
    fn ignores_brand_fallbacks_and_reports_insufficient_exact_model() {
        let mut snapshots = vec![snapshot(
            1,
            "Samsung Galaxy S24 128GB",
            139_000,
            s24_attrs(),
        )];
        for index in 0..20 {
            snapshots.push(snapshot(
                100 + index,
                &format!("Samsung Galaxy A{index} 128GB"),
                25_000 + index as i64 * 1000,
                s24_attrs(),
            ));
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            attributes: s24_attrs()
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..Default::default()
        };
        let assessment = index.assess(&target, "Алматы", Some(138_000), "observations");
        assert_eq!(assessment.status, "insufficient");
        assert_eq!(assessment.found, 1);
        assert_eq!(assessment.required, 8);
        assert!(assessment.stats.is_none());
        assert!(assessment.message.unwrap().contains("1 из 8"));
        assert!(
            assessment
                .samples
                .iter()
                .all(|sample| sample.title.contains("S24"))
        );
        assert!(!assessment.excluded_reasons.contains_key("outlier"));
    }

    #[test]
    fn calculates_median_for_fifteen_exact_s24_samples() {
        let mut snapshots = Vec::new();
        for index in 0..15 {
            snapshots.push(snapshot(
                100 + index,
                "Samsung Galaxy S24 128GB",
                130_000 + index as i64 * 1_000,
                s24_attrs(),
            ));
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = s24_attrs()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(130_000),
            city: Some("Алматы".into()),
            attributes: attrs,
            ..Default::default()
        };
        let assessment = index.assess(&target, "Алматы", Some(130_000), "observations");
        assert_eq!(assessment.status, "ok");
        let stats = assessment.stats.unwrap();
        assert_eq!(stats.median, 137_000);
        assert_eq!(stats.count, 15);
        assert_eq!(stats.scope, "model_memory_city");
        assert_eq!(stats.comparability, "high");
        assert_eq!(assessment.delta_kzt, Some(-7_000));
        assert_eq!(assessment.samples.len(), 15);
    }

    #[test]
    fn s24_plus_and_other_series_never_mix_with_s24() {
        let mut snapshots = Vec::new();
        for index in 0..10 {
            snapshots.push(snapshot(
                100 + index,
                "Samsung Galaxy S24+ 128GB",
                190_000 + index as i64 * 1_000,
                s24_attrs(),
            ));
            snapshots.push(snapshot(
                200 + index,
                "Samsung Galaxy S24 Ultra 128GB",
                280_000 + index as i64 * 1_000,
                s24_attrs(),
            ));
        }
        snapshots.push(snapshot(
            1,
            "Samsung Galaxy S24 128GB",
            140_000,
            s24_attrs(),
        ));
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = s24_attrs()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            attributes: attrs,
            ..Default::default()
        };
        let assessment = index.assess(&target, "Алматы", Some(138_000), "observations");
        assert_eq!(assessment.status, "insufficient");
        assert_eq!(assessment.found, 1);
        assert_eq!(
            assessment.excluded_reasons.get("variant_mismatch"),
            Some(&20)
        );
    }

    #[test]
    fn search_query_and_budget_do_not_change_assessment() {
        let mut snapshots = Vec::new();
        for index in 0..9 {
            snapshots.push(snapshot(
                100 + index,
                "Samsung Galaxy S24 128GB",
                135_000 + index as i64 * 1_000,
                s24_attrs(),
            ));
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = s24_attrs()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(140_000),
            city: Some("Алматы".into()),
            attributes: attrs,
            ..Default::default()
        };
        let first = index.assess(&target, "Алматы", Some(140_000), "observations");
        let second = index.assess(&target, "Алматы", Some(140_000), "observations");
        assert_eq!(first.stats, second.stats);
        assert_eq!(first.stats.unwrap().median, 139_000);
    }

    #[test]
    fn excludes_installment_and_limits_seller_duplicates() {
        let mut snapshots = Vec::new();
        for index in 0..9 {
            let mut value: Value = serde_json::from_str(&snapshot(
                100 + index,
                "Samsung Galaxy S24 128GB",
                130_000 + index as i64 * 1000,
                s24_attrs(),
            ))
            .unwrap();
            value["seller_id"] = Value::String("shop-1".into());
            snapshots.push(value.to_string());
        }
        snapshots.push(snapshot(
            999,
            "Samsung Galaxy S24 128GB в рассрочку 7 000",
            7_000,
            s24_attrs(),
        ));
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = s24_attrs()
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            attributes: attrs,
            ..Default::default()
        };
        let assessment = index.assess(&target, "Алматы", Some(138_000), "observations");
        assert_eq!(assessment.status, "insufficient");
        // At most two listings from one seller are counted.
        assert_eq!(assessment.found, 2);
        assert_eq!(assessment.excluded_reasons.get("seller_limit"), Some(&7));
        assert_eq!(
            assessment.excluded_reasons.get("installment_or_service"),
            Some(&1)
        );
    }

    struct RefreshCollector {
        listings: Vec<Listing>,
        calls: std::sync::atomic::AtomicUsize,
        market_flags: std::sync::Mutex<Vec<bool>>,
    }

    impl Collector for RefreshCollector {
        fn collect(
            &self,
            config: Config,
            options: CollectOptions,
            sink: mpsc::UnboundedSender<crate::olx::Collected>,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::olx::SearchResult> + Send>>
        {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.market_flags.lock().unwrap().push(options.market_mode);
            assert_eq!(config.max_pages, MAX_REFRESH_PAGES);
            assert_eq!(config.max_price_kzt, None);
            assert_eq!(config.min_price_kzt, None);
            for listing in &self.listings {
                let _ = sink.send(crate::olx::Collected {
                    listing: listing.clone(),
                    reason: None,
                });
            }
            Box::pin(async { crate::olx::SearchResult::default() })
        }
    }

    fn s24_listing(id: usize, price: i64) -> Listing {
        let attrs: serde_json::Map<String, Value> = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        })
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
        Listing {
            url: format!("https://www.olx.kz/d/obyavlenie/s24-ID{id}.html"),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(price),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: "Телефон в хорошем состоянии".into(),
            attributes: attrs.into_iter().collect(),
            seller_id: Some(format!("seller-{id}")),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn independent_refresh_ignores_budget_caches_and_limits_searches() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let collector = Arc::new(RefreshCollector {
            listings: (0..9)
                .map(|index| s24_listing(100 + index, 130_000 + index as i64 * 1000))
                .collect(),
            calls: std::sync::atomic::AtomicUsize::new(0),
            market_flags: std::sync::Mutex::new(Vec::new()),
        });
        let target = s24_listing(999, 138_000);
        let first = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target.clone(),
            "Алматы".into(),
            false,
        )
        .await
        .unwrap();
        assert_eq!(first.status, "ok");
        let stats = first.stats.clone().unwrap();
        assert_eq!(stats.median, 134_000);
        assert_eq!(stats.count, 9);
        assert_eq!(first.found, 9);
        assert_eq!(first.samples.len(), 9);
        assert_eq!(collector.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(collector.market_flags.lock().unwrap()[0]);
        let connection = storage::connect(&db_path).unwrap();
        assert_eq!(storage::market_observation_count(&connection).unwrap(), 9);

        // The shared 12-hour cache prevents a second OLX request.
        let second = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target.clone(),
            "Алматы".into(),
            false,
        )
        .await
        .unwrap();
        assert_eq!(second.stats, first.stats);
        assert_eq!(collector.calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Forced refreshes respect the server limit of 10 per hour.
        for _ in 0..9 {
            refresh_market_for_listing(
                db_path.clone(),
                collector.clone(),
                target.clone(),
                "Алматы".into(),
                true,
            )
            .await
            .unwrap();
        }
        let blocked = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target.clone(),
            "Алматы".into(),
            true,
        )
        .await;
        assert!(matches!(blocked, Err(MarketRefreshError::RateLimited)));
        assert_eq!(
            collector.calls.load(std::sync::atomic::Ordering::SeqCst),
            10
        );
    }

    #[tokio::test]
    async fn concurrent_refreshes_of_same_model_share_one_query() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let collector = Arc::new(RefreshCollector {
            listings: (0..9)
                .map(|index| s24_listing(200 + index, 130_000 + index as i64 * 1000))
                .collect(),
            calls: std::sync::atomic::AtomicUsize::new(0),
            market_flags: std::sync::Mutex::new(Vec::new()),
        });
        let target = s24_listing(998, 138_000);
        let (left, right) = tokio::join!(
            refresh_market_for_listing(
                db_path.clone(),
                collector.clone(),
                target.clone(),
                "Алматы".into(),
                false
            ),
            refresh_market_for_listing(
                db_path.clone(),
                collector.clone(),
                target.clone(),
                "Алматы".into(),
                false
            )
        );
        assert_eq!(left.unwrap().stats.unwrap().median, 134_000);
        assert_eq!(right.unwrap().stats.unwrap().median, 134_000);
        assert_eq!(collector.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn two_listings_of_same_model_get_isolated_assessments_and_self_exclusion() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let mut listings: Vec<Listing> = (0..8)
            .map(|index| s24_listing(100 + index, 135_000 + index as i64 * 1000))
            .collect();
        let target_a = s24_listing(900, 139_000);
        let target_b = s24_listing(901, 131_000);
        listings.push(target_a.clone());
        listings.push(target_b.clone());
        let collector = Arc::new(RefreshCollector {
            listings,
            calls: std::sync::atomic::AtomicUsize::new(0),
            market_flags: std::sync::Mutex::new(Vec::new()),
        });
        let first = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target_a.clone(),
            "Алматы".into(),
            false,
        )
        .await
        .unwrap();
        assert_eq!(first.status, "ok");
        let stats_a = first.stats.clone().unwrap();
        assert_eq!(stats_a.count, 9);
        assert_eq!(stats_a.median, 138_000);
        assert_eq!(first.delta_kzt, Some(1_000));
        assert!(
            first
                .samples
                .iter()
                .all(|sample| !sample.url.contains("ID900"))
        );
        assert!(
            first
                .samples
                .iter()
                .any(|sample| sample.url.contains("ID901"))
        );

        let second = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target_b.clone(),
            "Алматы".into(),
            false,
        )
        .await
        .unwrap();
        assert_eq!(
            collector.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "shared freshness cache must not repeat the OLX query"
        );
        assert_eq!(second.status, "ok");
        assert_eq!(second.target_price_kzt, Some(131_000));
        assert_eq!(second.delta_kzt, Some(-8_000));
        assert_ne!(second.delta_kzt, first.delta_kzt);
        assert!(
            second
                .samples
                .iter()
                .all(|sample| !sample.url.contains("ID901"))
        );
        assert!(
            second
                .samples
                .iter()
                .any(|sample| sample.url.contains("ID900"))
        );
        assert_eq!(second.stats.unwrap().median, 139_000);
    }

    #[tokio::test]
    async fn forced_refresh_returns_exact_requested_card_when_same_model_cards_exist_in_db() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let target_a = s24_listing(900, 139_000);
        let target_b = s24_listing(901, 131_000);
        let config =
            Config::from_toml("query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n").unwrap();
        {
            let mut connection = storage::connect(&db_path).unwrap();
            let run_id = storage::start_run(&mut connection, &config, None).unwrap();
            storage::save_item(&mut connection, run_id, &target_a, None, None, None, false)
                .unwrap();
            storage::save_item(&mut connection, run_id, &target_b, None, None, None, false)
                .unwrap();
        }
        let mut listings: Vec<Listing> = (0..8)
            .map(|index| s24_listing(100 + index, 135_000 + index as i64 * 1000))
            .collect();
        listings.push(target_a.clone());
        listings.push(target_b.clone());
        let collector = Arc::new(RefreshCollector {
            listings,
            calls: std::sync::atomic::AtomicUsize::new(0),
            market_flags: std::sync::Mutex::new(Vec::new()),
        });
        let assessment = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target_b.clone(),
            "Алматы".into(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(assessment.status, "ok");
        assert_eq!(assessment.target_price_kzt, Some(131_000));
        assert_eq!(assessment.stats.as_ref().unwrap().median, 139_000);
        assert_eq!(assessment.delta_kzt, Some(-8_000));
        assert!(
            assessment
                .samples
                .iter()
                .all(|sample| !sample.url.contains("ID901")),
            "requested card must be excluded from its own sample"
        );
        assert!(
            assessment
                .samples
                .iter()
                .any(|sample| sample.url.contains("ID900"))
        );
        let assessment_a = refresh_market_for_listing(
            db_path.clone(),
            collector.clone(),
            target_a.clone(),
            "Алматы".into(),
            true,
        )
        .await
        .unwrap();
        assert_eq!(assessment_a.target_price_kzt, Some(139_000));
        assert_eq!(assessment_a.stats.as_ref().unwrap().median, 138_000);
        assert_eq!(assessment_a.delta_kzt, Some(1_000));
        assert!(
            assessment_a
                .samples
                .iter()
                .any(|sample| sample.url.contains("ID901"))
        );
        let connection = storage::connect(&db_path).unwrap();
        let stored: String = connection
            .query_row(
                "SELECT market_json FROM run_items WHERE market_json IS NOT NULL
                 ORDER BY listing_id DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let stored: MarketAssessment = serde_json::from_str(&stored).unwrap();
        assert_eq!(stored.target_price_kzt, Some(131_000));
    }

    #[test]
    fn seven_analogs_are_insufficient_and_eight_are_enough() {
        let mut snapshots: Vec<String> = (0..7)
            .map(|index| {
                snapshot(
                    100 + index,
                    "Samsung Galaxy S24 128GB",
                    140_000 + index as i64 * 1000,
                    s24_attrs(),
                )
            })
            .collect();
        let attrs = s24_attrs();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            attributes: attrs
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..Default::default()
        };
        let seven = MarketIndex::from_snapshots(&snapshots).assess(
            &target,
            "Алматы",
            Some(138_000),
            "observations",
        );
        assert_eq!(seven.status, "insufficient");
        assert_eq!(seven.found, 7);
        assert!(seven.stats.is_none());
        snapshots.push(snapshot(107, "Samsung Galaxy S24 128GB", 147_000, attrs));
        let eight = MarketIndex::from_snapshots(&snapshots).assess(
            &target,
            "Алматы",
            Some(138_000),
            "observations",
        );
        assert_eq!(eight.status, "ok");
        assert_eq!(eight.found, 8);
        assert_eq!(eight.stats.unwrap().count, 8);
    }

    #[test]
    fn repeated_gpu_names_are_not_mixed_models() {
        let identify = |title: &str| {
            recognize(&Listing {
                title: title.into(),
                price_kzt: Some(250_000),
                ..Default::default()
            })
        };
        assert!(!identify("RTX 4070 Ti Super / rtx4070 ti super 16GB").multiple_models);
        assert!(identify("RTX 4070 12GB / RTX 4070 Ti 12GB").multiple_models);
        assert!(identify("RX 6700 XT 12GB / RX 7700 XT 12GB").multiple_models);
    }

    #[test]
    fn gpu_market_buckets_keep_model_vram_variant_condition_and_format_separate() {
        let used = serde_json::json!({"state": "Б/у", "subcategory": "Видеокарты"});
        let new = serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"});
        let mut snapshots = Vec::new();
        let mut id = 1000usize;
        let mut push = |title: &str, price: i64, attrs: &Value| {
            snapshots.push(snapshot(id, title, price, attrs.clone()));
            id += 1;
        };
        for index in 0..8 {
            let title = if index % 2 == 0 {
                "ASUS RTX 4060 8GB"
            } else {
                "Palit RTX 4060 8GB"
            };
            push(title, 180_000 + index as i64 * 1000, &used);
            push("ASUS RTX 3060 8GB", 100_000 + index as i64 * 1000, &used);
            push("ASUS RTX 3070 8GB", 150_000 + index as i64 * 1000, &used);
            push("ASUS RTX 4060 8GB", 220_000 + index as i64 * 1000, &new);
            push("ASUS RTX 4060 Ti 8GB", 210_000 + index as i64 * 1000, &used);
            push(
                "Видеокарта для ноутбука RTX 4060 8GB",
                200_000 + index as i64 * 1000,
                &used,
            );
            push("RTX 3080 10GB", 250_000 + index as i64 * 1000, &used);
            push("RTX 3080 12GB", 300_000 + index as i64 * 1000, &used);
            push("RX 6700 XT 12GB", 200_000 + index as i64 * 1000, &used);
            push("RX 7700 XT 12GB", 260_000 + index as i64 * 1000, &used);
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = used
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let target = |title: &str, price: i64, attrs: &serde_json::Map<String, Value>| Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: title.into(),
            price_kzt: Some(price),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            attributes: attrs.clone().into_iter().collect(),
            ..Default::default()
        };
        let rtx4060 = index.assess(
            &target("Gigabyte RTX 4060 8GB", 182_000, &attrs),
            "Алматы",
            Some(182_000),
            "observations",
        );
        assert_eq!(rtx4060.status, "ok");
        let stats = rtx4060.stats.unwrap();
        assert_eq!(stats.count, 8, "3060/3070/new/mobile cards must not mix");
        assert_eq!(stats.median, 183_500);
        assert!(rtx4060.excluded_reasons.contains_key("variant_mismatch"));
        assert!(rtx4060.excluded_reasons.contains_key("condition_mismatch"));
        assert!(rtx4060.excluded_reasons.contains_key("format_mismatch"));

        let gb10 = index.assess(
            &target("Gigabyte RTX 3080 10GB", 255_000, &attrs),
            "Алматы",
            Some(255_000),
            "observations",
        );
        assert_eq!(gb10.status, "ok");
        assert_eq!(gb10.stats.unwrap().median, 253_500);
        assert!(gb10.excluded_reasons.contains_key("storage_mismatch"));
        let gb12 = index.assess(
            &target("Gigabyte RTX 3080 12GB", 305_000, &attrs),
            "Алматы",
            Some(305_000),
            "observations",
        );
        assert_eq!(gb12.status, "ok");
        assert_eq!(gb12.stats.unwrap().median, 303_500);

        let rx7700 = index.assess(
            &target("ASUS RX 7700 XT 12GB", 263_000, &attrs),
            "Алматы",
            Some(263_000),
            "observations",
        );
        assert_eq!(rx7700.status, "ok");
        assert_eq!(rx7700.stats.unwrap().median, 263_500);
        let rx6700 = index.assess(
            &target("ASUS RX 6700 XT 12GB", 203_000, &attrs),
            "Алматы",
            Some(203_000),
            "observations",
        );
        assert_eq!(rx6700.status, "ok");
        assert_eq!(rx6700.stats.unwrap().median, 203_500);
    }

    #[test]
    fn laptop_without_video_card_does_not_use_rtx_samples() {
        let attrs = serde_json::json!({"state": "Б/у"});
        let mut snapshots = Vec::new();
        for index in 0..8 {
            snapshots.push(snapshot(
                300 + index,
                "Lenovo Legion 5 RTX 4060 i5-1135G7 16/512",
                170_000 + index as i64 * 1000,
                attrs.clone(),
            ));
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Lenovo Legion 5 i5-1135G7 16/512".into(),
            price_kzt: Some(170_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            attributes: attrs
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..Default::default()
        };
        let no_gpu = index.assess(&target, "Алматы", Some(170_000), "observations");
        assert_eq!(no_gpu.status, "insufficient");
        assert_eq!(no_gpu.found, 0);
        assert!(no_gpu.excluded_reasons.contains_key("gpu_mismatch"));

        let with_gpu = Listing {
            title: "Lenovo Legion 5 RTX 4060 i5-1135G7 16/512".into(),
            ..target
        };
        let matched = index.assess(&with_gpu, "Алматы", Some(170_000), "observations");
        assert_eq!(matched.status, "ok");
        assert_eq!(matched.stats.unwrap().count, 8);
    }

    #[test]
    fn reliable_city_median_wins_over_larger_country_sample() {
        let attrs = s24_attrs();
        let mut snapshots = Vec::new();
        for index in 0..8 {
            snapshots.push(snapshot(
                200 + index,
                "Samsung Galaxy S24 128GB",
                135_000 + index as i64 * 1000,
                attrs.clone(),
            ));
        }
        for index in 0..10 {
            let mut value: Value = serde_json::from_str(&snapshot(
                300 + index,
                "Samsung Galaxy S24 128GB",
                150_000 + index as i64 * 1000,
                attrs.clone(),
            ))
            .unwrap();
            value["city"] = Value::String("Астана".into());
            snapshots.push(value.to_string());
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            attributes: attrs
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            ..Default::default()
        };
        let assessment = index.assess(&target, "Алматы", Some(138_000), "observations");
        assert_eq!(assessment.status, "ok");
        let stats = assessment.stats.as_ref().unwrap();
        assert_eq!(stats.scope, "model_memory_city");
        assert_eq!(stats.count, 8);
        assert_eq!(stats.median, 138_500);
        assert_eq!(assessment.city_bucket.as_ref().unwrap().status, "ok");
        assert_eq!(assessment.country_bucket.as_ref().unwrap().status, "ok");
    }

    #[test]
    fn unknown_seller_unknown_date_and_legacy_ineligible_cards_are_excluded() {
        let attrs = s24_attrs();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            attributes: attrs
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            ..Default::default()
        };
        let base_snapshot = |id: usize| -> Value {
            serde_json::from_str(&snapshot(
                100 + id,
                "Samsung Galaxy S24 128GB",
                135_000 + id as i64 * 1000,
                attrs.clone(),
            ))
            .unwrap()
        };
        let without_seller: Vec<String> = (0..8)
            .map(|index| {
                let mut value = base_snapshot(index);
                value.as_object_mut().unwrap().remove("seller_id");
                value.to_string()
            })
            .collect();
        let assessment = MarketIndex::from_snapshots(&without_seller).assess(
            &target,
            "Алматы",
            Some(138_000),
            "observations",
        );
        assert_eq!(assessment.status, "insufficient");
        assert!(!assessment.ok());
        assert_eq!(assessment.excluded_reasons.get("unknown_seller"), Some(&8));

        let without_date: Vec<String> = (0..8)
            .map(|index| {
                let mut value = base_snapshot(index);
                value["published_at"] = Value::Null;
                value.to_string()
            })
            .collect();
        let assessment = MarketIndex::from_snapshots(&without_date).assess(
            &target,
            "Алматы",
            Some(138_000),
            "observations",
        );
        assert_eq!(assessment.status, "insufficient");
        assert_eq!(assessment.excluded_reasons.get("unknown_date"), Some(&8));

        let legacy_flagged: Vec<String> = (0..8)
            .map(|index| {
                let mut value = base_snapshot(index);
                value["market_eligible"] = Value::Bool(false);
                value.to_string()
            })
            .collect();
        let assessment = MarketIndex::from_snapshots(&legacy_flagged).assess(
            &target,
            "Алматы",
            Some(138_000),
            "observations",
        );
        assert_eq!(assessment.status, "insufficient");
        assert_eq!(
            assessment.excluded_reasons.get("legacy_ineligible"),
            Some(&8)
        );

        let valid: Vec<String> = (0..8)
            .map(|index| base_snapshot(index).to_string())
            .collect();
        let assessment = MarketIndex::from_snapshots(&valid).assess(
            &target,
            "Алматы",
            Some(138_000),
            "observations",
        );
        assert_eq!(assessment.status, "ok");
        assert_eq!(assessment.stats.unwrap().count, 8);
        assert!(assessment.expires_at.is_some());
    }

    #[test]
    fn observation_does_not_invent_date_and_preserves_legacy_ineligibility() {
        let attrs: std::collections::BTreeMap<String, Value> = s24_attrs()
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let listing = Listing {
            url: "https://www.olx.kz/d/obyavlenie/no-date-ID1.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(130_000),
            city: Some("Алматы".into()),
            published_at: None,
            seller_id: Some("shop-1".into()),
            attributes: attrs.clone(),
            ..Default::default()
        };
        let row = observation_row_from_listing(&listing, "search").unwrap();
        assert_eq!(row.published_at, None);
        let snapshot: Value = serde_json::from_str(&row.snapshot).unwrap();
        assert!(snapshot["published_at"].is_null());
        assert_eq!(snapshot["market_eligible"], Value::Bool(true));

        let flagged = Listing {
            market_eligible: Some(false),
            published_at: Some(Utc::now()),
            description: String::new(),
            ..listing
        };
        let row = observation_row_from_listing(&flagged, "legacy").unwrap();
        let snapshot: Value = serde_json::from_str(&row.snapshot).unwrap();
        assert_eq!(snapshot["market_eligible"], Value::Bool(false));
        let stored: Listing = serde_json::from_str(&row.snapshot).unwrap();
        assert_eq!(
            recognize(&stored).exclusion.as_deref(),
            Some("legacy_ineligible")
        );
    }

    #[test]
    fn reports_city_and_country_buckets_separately() {
        let mut snapshots = vec![snapshot(
            1,
            "Samsung Galaxy S24 128GB",
            140_000,
            s24_attrs(),
        )];
        let mut astana = |id: usize, price: i64| {
            let mut value: Value = serde_json::from_str(&snapshot(
                id,
                "Samsung Galaxy S24 128GB",
                price,
                s24_attrs(),
            ))
            .unwrap();
            value["city"] = Value::String("Астана".into());
            snapshots.push(value.to_string());
        };
        for index in 0..3 {
            astana(10 + index, 100_000);
        }
        for index in 0..4 {
            astana(20 + index, 300_000);
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = s24_attrs();
        let target = Listing {
            url: "https://www.olx.kz/d/obyavlenie/target-ID9999.html".into(),
            title: "Samsung Galaxy S24 128GB".into(),
            price_kzt: Some(138_000),
            city: Some("Алматы".into()),
            attributes: attrs
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..Default::default()
        };
        let assessment = index.assess(&target, "Алматы", Some(138_000), "observations");
        assert_eq!(assessment.status, "unreliable");
        let city = assessment.city_bucket.unwrap();
        let country = assessment.country_bucket.unwrap();
        assert_eq!(city.status, "insufficient");
        assert_eq!(city.found, 1);
        assert_eq!(city.label, "Алматы");
        assert_eq!(country.status, "unreliable");
        assert_eq!(country.found, 8);
        assert_eq!(country.label, "Казахстан");
        let message = assessment.message.unwrap();
        assert!(
            message.contains("Надёжная медиана пока недоступна"),
            "{message}"
        );
    }

    #[tokio::test]
    async fn ten_concurrent_forced_refreshes_share_one_olx_search() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("hunter.sqlite3");
        storage::initialize(&db_path).unwrap();
        let collector = Arc::new(RefreshCollector {
            listings: (0..9)
                .map(|index| s24_listing(300 + index, 130_000 + index as i64 * 1000))
                .collect(),
            calls: std::sync::atomic::AtomicUsize::new(0),
            market_flags: std::sync::Mutex::new(Vec::new()),
        });
        let target = s24_listing(999, 138_000);
        let futures = (0..10).map(|_| {
            refresh_market_for_listing(
                db_path.clone(),
                collector.clone(),
                target.clone(),
                "Алматы".into(),
                true,
            )
        });
        let results = futures::future::join_all(futures).await;
        for result in results {
            let assessment = result.unwrap();
            assert_eq!(assessment.status, "ok");
            assert_eq!(assessment.stats.unwrap().median, 134_000);
        }
        assert_eq!(
            collector.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "concurrent manual refreshes must coalesce into one search"
        );
    }

    #[test]
    fn outlier_and_cluster_checks_mark_unreliable() {
        let prices: Vec<i64> = (1..=20).map(|value| value * 10_000).collect();
        let mut with_bait = prices.clone();
        with_bait.push(1);
        let stats = market_stats_min(&with_bait, "model_city", 8).unwrap();
        assert_eq!(stats.median, 110_000);
        assert_eq!(stats.count, 19);
        let clusters = vec![
            30_000, 31_000, 32_000, 33_000, 34_000, 35_000, 36_000, 37_000, 200_000, 205_000,
            210_000, 215_000, 220_000, 225_000, 230_000, 235_000,
        ];
        match evaluate_prices(&clusters, "model_memory_city") {
            MarketOutcome::Unreliable { .. } => {}
            other => panic!("expected unreliable cluster sample, got {other:?}"),
        }
    }
}
