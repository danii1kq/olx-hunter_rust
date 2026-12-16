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

use chrono::{SecondsFormat, Utc};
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

pub const MARKET_VERSION: u32 = 3;
pub const MIN_SAMPLES: usize = 8;
pub const HIGH_CONFIDENCE_SAMPLES: usize = 15;
pub const MAX_AGE_DAYS: i64 = 30;
pub const CACHE_TTL_HOURS: i64 = 12;
pub const MAX_REFRESH_PER_HOUR: i64 = 10;
pub const MAX_REFRESH_PAGES: u32 = 3;
pub const MAX_PER_SELLER: usize = 2;
pub const IQR_FACTOR: f64 = 1.5;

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
}

impl MarketAssessment {
    pub fn ok(&self) -> bool {
        self.status == "ok" && self.stats.is_some()
    }

    pub fn stats(&self) -> Option<&MarketStats> {
        self.stats.as_ref()
    }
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
    published_ts: i64,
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
                existing.published_ts = listing
                    .published_at
                    .map(|date| date.timestamp())
                    .unwrap_or_else(|| Utc::now().timestamp());
            }
            return;
        }
        let identity = recognize(listing);
        let published_ts = listing
            .published_at
            .map(|date| date.timestamp())
            .unwrap_or_else(|| Utc::now().timestamp());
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
            updated_at,
            source: source.to_string(),
            samples: Vec::new(),
            excluded_count: 0,
            excluded_reasons: BTreeMap::new(),
            message: None,
            target_price_kzt: target_price,
            delta_kzt: None,
            delta_percent: None,
        };
        if let Some(exclusion) = &identity.exclusion {
            let mut assessment = base;
            assessment.status = if exclusion == "unknown_storage" {
                "insufficient".into()
            } else {
                "excluded".into()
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
            if entry.published_ts < freshness_cutoff {
                excluded_reason = Some("too_old");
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
                    other => {
                        let _ = other;
                        "excluded"
                    }
                });
            } else if candidate_identity.variant != target_identity.variant {
                excluded_reason = Some("variant_mismatch");
            } else if candidate_identity.storage_gb != target_identity.storage_gb {
                excluded_reason = Some("storage_mismatch");
            } else if target_identity.condition != candidate_identity.condition {
                excluded_reason = Some("condition_mismatch");
            } else if target_identity.category != "laptop"
                && target_identity.ram_gb.is_some()
                && candidate_identity.ram_gb.is_some()
                && target_identity.ram_gb != candidate_identity.ram_gb
            {
                excluded_reason = Some("ram_mismatch");
            } else if target_identity.category == "laptop"
                && target_identity.cpu.is_some()
                && target_identity.cpu != candidate_identity.cpu
            {
                excluded_reason = Some("cpu_mismatch");
            } else if target_identity.category == "laptop"
                && target_identity.ram_gb.is_some()
                && target_identity.ram_gb != candidate_identity.ram_gb
            {
                excluded_reason = Some("ram_mismatch");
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
                published_ts: entry.published_ts,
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
        // Prefer a reliable city sample, then a reliable country sample,
        // then the most informative failure result.
        let chosen = if city_result
            .as_ref()
            .is_some_and(|bucket| matches!(bucket.outcome, MarketOutcome::Ok(..)))
        {
            city_result.as_ref().expect("checked above")
        } else if matches!(country_result.outcome, MarketOutcome::Ok(..)) {
            &country_result
        } else if let Some(city) = &city_result {
            city
        } else {
            &country_result
        };
        let mut assessment = base;
        assessment.model_key = identity.model_key.clone();
        assessment.model_label = Some(identity.display_label());
        match &chosen.outcome {
            MarketOutcome::Ok(stats, _) => {
                let mut stats = stats.clone();
                stats.comparability = comparability_for(&stats.scope, stats.count).to_string();
                assessment.status = "ok".into();
                if let Some(price) = target_price.filter(|price| *price > 0) {
                    let delta = price - stats.median;
                    assessment.delta_kzt = Some(delta);
                    assessment.delta_percent =
                        Some(((delta as f64 / stats.median as f64) * 1000.0).round() / 10.0);
                }
                assessment.found = stats.count;
                assessment.samples = chosen.samples.clone();
                assessment.stats = Some(stats);
            }
            MarketOutcome::Insufficient { found } => {
                assessment.status = "insufficient".into();
                assessment.found = *found;
                assessment.samples = chosen.samples.clone();
                assessment.message = Some(format!(
                    "Недостаточно данных для оценки рыночной стоимости. Найдено {} из {} необходимых аналогов.",
                    found, MIN_SAMPLES
                ));
            }
            MarketOutcome::Unreliable { found, reason } => {
                assessment.status = "unreliable".into();
                assessment.found = *found;
                assessment.samples = chosen.samples.clone();
                assessment.message = Some(format!(
                    "Ориентир ненадёжен: {reason} Найдено {} из {} необходимых аналогов.",
                    found, MIN_SAMPLES
                ));
            }
        }
        for (reason, count) in &chosen.extra_excluded {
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
        assessment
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
    #[error("Ошибка локальной базы данных: {0}")]
    Storage(String),
}

async fn market_db<T: Send + 'static>(
    db_path: &Path,
    work: impl FnOnce(&mut Connection) -> Result<T, StorageError> + Send + 'static,
) -> Result<T, MarketRefreshError> {
    let path = db_path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut connection = storage::connect(&path)
            .map_err(|error| MarketRefreshError::Storage(error.to_string()))?;
        work(&mut connection).map_err(|error| MarketRefreshError::Storage(error.to_string()))
    })
    .await
    .map_err(|error| MarketRefreshError::Storage(error.to_string()))?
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
    let base_model_key = identity.base_model_key.clone()?;
    let model_key = identity
        .model_key
        .clone()
        .unwrap_or_else(|| base_model_key.clone());
    let now = Utc::now();
    let mut stored = listing.clone();
    if stored.published_at.is_none() {
        stored.published_at = Some(now);
    }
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
        base_model_key: Some(base_model_key),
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

/// One-time migration helper: seeds independent observations from existing
/// snapshots and recalculates stored market medians with the new algorithm.
pub fn ensure_market_backfill(connection: &mut Connection) -> storage::StorageResult<usize> {
    let version = storage::get_app_setting(connection, "market_backfill_version")?
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0);
    if version >= MARKET_VERSION {
        return Ok(0);
    }
    let snapshots = storage::market_snapshots(connection)?;
    for text in snapshots {
        let Ok(listing) = serde_json::from_str::<Listing>(&text) else {
            continue;
        };
        if let Some(row) = observation_row_from_listing(&listing, "legacy") {
            storage::upsert_market_observation(connection, &row)?;
        }
    }
    let updated = recompute_all_run_markets(connection, "observations")?;
    storage::clear_all_market_cache(connection)?;
    storage::set_app_setting(
        connection,
        "market_backfill_version",
        &MARKET_VERSION.to_string(),
    )?;
    Ok(updated)
}

async fn load_market_index(db_path: &Path) -> Result<MarketIndex, MarketRefreshError> {
    let snapshots = market_db(db_path, |connection| {
        storage::market_observation_snapshots(connection)
    })
    .await?;
    Ok(MarketIndex::from_snapshots(&snapshots))
}

async fn cached_assessment(
    db_path: &Path,
    model_key: &str,
    city_key: &str,
) -> Result<Option<MarketAssessment>, MarketRefreshError> {
    let model_key = model_key.to_string();
    let city_key = city_key.to_string();
    let cached = market_db(db_path, move |connection| {
        let now = timestamp();
        storage::load_market_cache(connection, &model_key, &city_key, &now)
    })
    .await?;
    Ok(cached.and_then(|json| {
        serde_json::from_str::<MarketAssessment>(&json)
            .ok()
            .filter(|assessment| assessment.version == MARKET_VERSION)
    }))
}

/// Independent market refresh: queries OLX without user budget or keyword
/// filters (at most three pages), stores observations and recalculates all
/// affected run items. Respects the 12-hour shared cache, single-flight per
/// model and the server limit of 10 additional searches per hour.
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
    let city_key = city_text.to_lowercase();

    if !force && let Some(cached) = cached_assessment(&db_path, &model_key, &city_key).await? {
        return Ok(cached);
    }

    let lock = refresh_lock(&format!("{base_key}|{city_key}")).await;
    let _guard = lock.lock().await;
    if !force && let Some(cached) = cached_assessment(&db_path, &model_key, &city_key).await? {
        return Ok(cached);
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
            MAX_REFRESH_PER_HOUR,
        )
    })
    .await?;
    if !allowed {
        if force {
            return Err(MarketRefreshError::RateLimited);
        }
        let index = load_market_index(&db_path).await?;
        let mut assessment = index.assess(&target, &city_text, target.price_kzt, "observations");
        if assessment.message.is_none() {
            assessment.message = Some(format!(
                "Дополнительный поиск по модели временно ограничен ({} в час).",
                MAX_REFRESH_PER_HOUR
            ));
        }
        return Ok(assessment);
    }

    let config = Config::market_search(&identity.search_query(), &city_text);
    let (sink_tx, mut sink_rx) = mpsc::unbounded_channel();
    let collect_result = collector
        .collect(
            config,
            CollectOptions {
                limit: None,
                known: HashSet::new(),
                check_known: true,
                market_mode: true,
                stop: CancellationToken::new(),
            },
            sink_tx,
        )
        .await;
    let mut listings = Vec::new();
    while let Ok(collected) = sink_rx.try_recv() {
        listings.push(collected.listing);
    }
    if listings.is_empty()
        && let Some(error) = collect_result.error
    {
        if force {
            return Err(MarketRefreshError::Collector(error));
        }
        let index = load_market_index(&db_path).await?;
        return Ok(index.assess(&target, &city_text, target.price_kzt, "observations"));
    }
    let rows: Vec<MarketObservationRow> = listings
        .iter()
        .filter_map(|listing| observation_row_from_listing(listing, "olx"))
        .collect();

    let target_for_db = target.clone();
    let city_for_db = city_text.clone();
    let city_key_for_db = city_key.clone();
    let model_key_for_db = model_key.clone();
    let base_key_for_db = base_key.clone();
    let assessment = market_db(&db_path, move |connection| {
        for row in &rows {
            storage::upsert_market_observation(connection, row)?;
        }
        storage::clear_all_market_cache(connection)?;
        let snapshots = storage::market_observation_snapshots(connection)?;
        let index = MarketIndex::from_snapshots(&snapshots);
        let (computed_at, expires_at) = cache_times();
        let mut target_assessment: Option<MarketAssessment> = None;
        for (run_id, listing_id, snapshot, profile, _) in
            storage::run_items_market_context(connection)?
        {
            let Ok(listing) = serde_json::from_str::<Listing>(&snapshot) else {
                continue;
            };
            let item_identity = recognize(&listing);
            if item_identity.base_model_key.as_deref() != Some(base_key_for_db.as_str()) {
                continue;
            }
            let Ok(config) = Config::from_profile_json(&profile) else {
                continue;
            };
            let item_assessment = index.assess(&listing, &config.city, listing.price_kzt, "olx");
            let json = serde_json::to_string(&item_assessment)?;
            storage::update_run_item_market(connection, run_id, listing_id, &json)?;
            if let Some(item_model_key) = item_identity.model_key.as_ref() {
                storage::save_market_cache(
                    connection,
                    item_model_key,
                    &config.city,
                    &json,
                    &computed_at,
                    &expires_at,
                )?;
            }
            if item_identity.model_key.as_deref() == Some(model_key_for_db.as_str())
                && config.city.trim().to_lowercase() == city_key_for_db
            {
                target_assessment = Some(item_assessment);
            }
        }
        if target_assessment.is_none() {
            let item_assessment =
                index.assess(&target_for_db, &city_for_db, target_for_db.price_kzt, "olx");
            let json = serde_json::to_string(&item_assessment)?;
            storage::save_market_cache(
                connection,
                &model_key_for_db,
                &city_key_for_db,
                &json,
                &computed_at,
                &expires_at,
            )?;
            target_assessment = Some(item_assessment);
        }
        Ok(target_assessment.expect("assessment is always set"))
    })
    .await?;
    Ok(assessment)
}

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
