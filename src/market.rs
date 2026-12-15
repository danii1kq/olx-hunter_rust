//! Local market price estimation.
//!
//! Prices come from comparable OLX listings stored in SQLite. The language
//! model never invents them: the pipeline computes a median with an
//! interquartile filter and passes it as an optional anchor.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::listing::{Listing, matches_query, olx_id, query_tokens, search_tokens};

/// One comparable price sample with its scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketStats {
    pub median: i64,
    pub low: i64,
    pub high: i64,
    pub count: usize,
    /// `model_city`, `spec_city`, `brand_city`, `city`, their `_country`
    /// counterparts, or `country`.
    pub scope: String,
    /// `high` (same model), `medium` (specs/brand) or `low` (query pool).
    pub comparability: String,
}

impl MarketStats {
    /// Human-readable scope for the UI and Telegram captions.
    pub fn scope_label(&self) -> &'static str {
        match self.scope.as_str() {
            "model_memory_city" => "той же модели и памяти в вашем городе",
            "model_city" | "spec_city" => "той же модели в вашем городе",
            "brand_city" => "того же бренда в вашем городе",
            "city" => "по запросу в вашем городе",
            "model_memory_country" => "той же модели и памяти по Казахстану",
            "model_country" | "spec_country" => "той же модели по Казахстану",
            "brand_country" => "того же бренда по Казахстану",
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

fn comparability_for(scope: &str) -> &'static str {
    match scope {
        "model_memory_city" | "model_memory_country" | "model_city" | "model_country" => "high",
        "spec_city" | "spec_country" | "brand_city" | "brand_country" => "medium",
        _ => "low",
    }
}

/// Extracts a normalized memory/storage marker ("128gb", "1tb") from a
/// title or attribute value.
fn memory_key(text: &str) -> Option<String> {
    let tokens = search_tokens(text);
    for pair in tokens.windows(2) {
        if pair[0].chars().all(|character| character.is_ascii_digit())
            && matches!(pair[1].as_str(), "gb" | "гб" | "tb" | "тб")
        {
            let unit = if pair[1].starts_with('т') {
                "tb"
            } else {
                "gb"
            };
            return Some(format!("{}{unit}", pair[0]));
        }
    }
    None
}

fn memory_of(title: &str, attributes: &Map<String, Value>) -> Option<String> {
    for (key, value) in attributes {
        let lowered = key.to_lowercase();
        if !(lowered.contains("memory")
            || lowered.contains("storage")
            || lowered.contains("память")
            || lowered.contains("объем")
            || lowered.contains("объём"))
        {
            continue;
        }
        if let Some(text) = value.as_str() {
            if let Some(memory) = memory_key(text) {
                return Some(memory);
            }
            let trimmed = text.trim();
            if trimmed.chars().all(|character| character.is_ascii_digit()) {
                let unit = if lowered.contains("tb") { "tb" } else { "gb" };
                return Some(format!("{trimmed}{unit}"));
            }
        }
        if let Some(number) = value.as_i64() {
            let unit = if lowered.contains("tb") || lowered.contains("тб") {
                "tb"
            } else {
                "gb"
            };
            return Some(format!("{number}{unit}"));
        }
    }
    memory_key(title)
}

/// Modification tokens that distinguish variants of the same model:
/// iPhone 14 vs 14 Pro Max, Galaxy S23 vs S23 Ultra, etc.
pub fn model_modifiers(title: &str) -> Vec<String> {
    const MODIFIERS: &[(&str, &str)] = &[
        ("pro", "pro"),
        ("про", "pro"),
        ("max", "max"),
        ("макс", "max"),
        ("plus", "plus"),
        ("плюс", "plus"),
        ("mini", "mini"),
        ("мини", "mini"),
        ("ultra", "ultra"),
        ("ультра", "ultra"),
        ("se", "se"),
        ("lite", "lite"),
        ("лайт", "lite"),
        ("fe", "fe"),
        ("air", "air"),
        ("note", "note"),
        ("fold", "fold"),
        ("flip", "flip"),
        ("neo", "neo"),
        ("touch", "touch"),
        ("edge", "edge"),
        ("gt", "gt"),
        ("rs", "rs"),
    ];
    let mut found: Vec<String> = crate::listing::query_tokens(title)
        .into_iter()
        .filter_map(|token| {
            MODIFIERS
                .iter()
                .find(|(word, _)| *word == token)
                .map(|(_, normalized)| (*normalized).to_string())
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// One listing normalized for in-memory market comparison.
#[derive(Debug, Clone)]
pub struct MarketCandidate {
    pub url: String,
    pub title: String,
    pub price_kzt: i64,
    pub city: String,
    pub published_at: i64,
    pub market_eligible: bool,
    pub attributes: Map<String, Value>,
    pub brand: Option<String>,
    pub model: Option<String>,
    pub modifiers: Vec<String>,
    pub state: Option<String>,
    pub memory: Option<String>,
}

/// In-memory index of market candidates. Loading all snapshots once per
/// scan cycle replaces one full table scan per analysed card.
#[derive(Debug, Default, Clone)]
pub struct MarketIndex {
    candidates: Vec<MarketCandidate>,
}

impl MarketIndex {
    pub fn from_snapshots(snapshots: &[String]) -> Self {
        let mut candidates = Vec::with_capacity(snapshots.len());
        for text in snapshots {
            let Ok(value) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if let Some(candidate) = candidate_from_snapshot(&value) {
                candidates.push(candidate);
            }
        }
        Self { candidates }
    }

    pub fn len(&self) -> usize {
        self.candidates.len()
    }

    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    /// Adds a freshly observed listing so subsequent cards in the same
    /// cycle can compare against it.
    pub fn push_listing(&mut self, listing: &Listing) {
        if let Some(candidate) = candidate_from_listing(listing) {
            self.candidates.push(candidate);
        }
    }

    /// Comparable price sample for one listing, widened from the model to
    /// the brand to the whole query, and from the city to the country.
    /// Never includes the target itself, stale listings (older than 30
    /// days), broken/bait listings or cards in a different condition.
    /// Returns `(prices, scope, min_count)`.
    pub fn sample(
        &self,
        city: &str,
        query: &str,
        target_title: &str,
        target_attributes: &Map<String, Value>,
        exclude_url: &str,
    ) -> (Vec<i64>, &'static str, usize) {
        let effective: Vec<(&String, &Value)> = target_attributes
            .iter()
            .filter(|(key, _)| *key != "vrassrochku")
            .collect();
        let spec_eligible = effective.len() >= 2;
        let target_brand = brand_of(target_title, target_attributes);
        let target_model = model_token(target_title);
        let target_modifiers = model_modifiers(target_title);
        let target_memory = memory_of(target_title, target_attributes);
        let target_state = target_attributes
            .get("state")
            .and_then(Value::as_str)
            .map(str::to_lowercase);
        let freshness_cutoff = (chrono::Utc::now() - chrono::Duration::days(30)).timestamp();
        let city_lower = city.to_lowercase();
        let mut model_memory_city = Vec::new();
        let mut model_city = Vec::new();
        let mut spec_city = Vec::new();
        let mut brand_city = Vec::new();
        let mut city_all = Vec::new();
        let mut model_memory_country = Vec::new();
        let mut model_country = Vec::new();
        let mut spec_country = Vec::new();
        let mut brand_country = Vec::new();
        let mut country_all = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();
        for candidate in &self.candidates {
            if !candidate.market_eligible {
                continue;
            }
            if !exclude_url.is_empty() && candidate.url == exclude_url {
                continue;
            }
            if candidate.published_at < freshness_cutoff {
                continue;
            }
            if !matches_query(&candidate.title, query) {
                continue;
            }
            let identity = olx_id(&candidate.url)
                .or_else(|| (!candidate.url.is_empty()).then(|| candidate.url.clone()));
            if let Some(identity) = identity
                && !seen_ids.insert(identity)
            {
                continue;
            }
            let same_state = match &target_state {
                Some(state) => candidate.state.as_deref() == Some(state.as_str()),
                None => true,
            };
            if !same_state {
                continue;
            }
            let same_city = candidate.city == city_lower;
            let matches_spec = spec_eligible
                && effective.iter().all(|(key, value)| {
                    candidate
                        .attributes
                        .get(key.as_str())
                        .is_some_and(|candidate_value| candidate_value == *value)
                });
            let is_brand = target_brand.is_some() && candidate.brand == target_brand;
            let is_model = is_brand
                && target_model.is_some()
                && candidate.model == target_model
                && candidate.modifiers == target_modifiers;
            let is_model_memory =
                is_model && target_memory.is_some() && candidate.memory == target_memory;
            let price = candidate.price_kzt;
            country_all.push(price);
            if matches_spec {
                spec_country.push(price);
            }
            if is_brand {
                brand_country.push(price);
                if is_model {
                    model_country.push(price);
                    if is_model_memory {
                        model_memory_country.push(price);
                    }
                }
            }
            if same_city {
                city_all.push(price);
                if matches_spec {
                    spec_city.push(price);
                }
                if is_brand {
                    brand_city.push(price);
                    if is_model {
                        model_city.push(price);
                        if is_model_memory {
                            model_memory_city.push(price);
                        }
                    }
                }
            }
        }
        for (prices, scope, min_count) in [
            (model_memory_city, "model_memory_city", 8),
            (model_city, "model_city", 8),
            (spec_city, "spec_city", 10),
            (brand_city, "brand_city", 10),
            (model_memory_country, "model_memory_country", 8),
            (model_country, "model_country", 8),
            (spec_country, "spec_country", 10),
            (brand_country, "brand_country", 10),
            (city_all, "city", 10),
            (country_all, "country", 10),
        ] {
            if prices.len() >= min_count {
                return (prices, scope, min_count);
            }
        }
        (Vec::new(), "country", 10)
    }

    pub fn stats_for(
        &self,
        city: &str,
        query: &str,
        target_title: &str,
        target_attributes: &Map<String, Value>,
        exclude_url: &str,
    ) -> Option<MarketStats> {
        let (prices, scope, min_count) =
            self.sample(city, query, target_title, target_attributes, exclude_url);
        market_stats_min(&prices, scope, min_count)
    }
}

fn candidate_from_snapshot(value: &Value) -> Option<MarketCandidate> {
    let price_kzt = value
        .get("price_kzt")
        .and_then(Value::as_i64)
        .filter(|price| *price > 0)?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let attributes = value
        .get("attributes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let published_at = value
        .get("published_at")
        .and_then(Value::as_str)
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|date| date.timestamp())
        .unwrap_or(0);
    let brand = brand_of(&title, &attributes);
    let model = model_token(&title);
    let modifiers = model_modifiers(&title);
    let memory = memory_of(&title, &attributes);
    let state = attributes
        .get("state")
        .and_then(Value::as_str)
        .map(str::to_lowercase);
    Some(MarketCandidate {
        url: value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        title,
        price_kzt,
        city: value
            .get("city")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase(),
        published_at,
        market_eligible: value
            .get("market_eligible")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        attributes,
        brand,
        model,
        modifiers,
        state,
        memory,
    })
}

fn candidate_from_listing(listing: &Listing) -> Option<MarketCandidate> {
    let price_kzt = listing.price_kzt.filter(|price| *price > 0)?;
    if crate::listing::market_exclusion(&format!("{} {}", listing.title, listing.description))
        .is_some()
    {
        return None;
    }
    let attributes: Map<String, Value> = listing
        .attributes
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let brand = brand_of(&listing.title, &attributes);
    let model = model_token(&listing.title);
    let modifiers = model_modifiers(&listing.title);
    let memory = memory_of(&listing.title, &attributes);
    let state = attributes
        .get("state")
        .and_then(Value::as_str)
        .map(str::to_lowercase);
    Some(MarketCandidate {
        url: listing.url.clone(),
        title: listing.title.clone(),
        price_kzt,
        city: listing.city.as_deref().unwrap_or_default().to_lowercase(),
        published_at: listing
            .published_at
            .map(|date| date.timestamp())
            .unwrap_or_else(|| chrono::Utc::now().timestamp()),
        market_eligible: true,
        attributes,
        brand,
        model,
        modifiers,
        state,
        memory,
    })
}

/// Brand tokens seen in OLX titles, mapped to a normalized brand id.
const BRAND_TOKENS: &[(&str, &str)] = &[
    ("iphone", "apple"),
    ("айфон", "apple"),
    ("apple", "apple"),
    ("macbook", "apple"),
    ("макбук", "apple"),
    ("samsung", "samsung"),
    ("самсунг", "samsung"),
    ("galaxy", "samsung"),
    ("xiaomi", "xiaomi"),
    ("redmi", "redmi"),
    ("редми", "redmi"),
    ("poco", "poco"),
    ("поко", "poco"),
    ("huawei", "huawei"),
    ("хуавей", "huawei"),
    ("honor", "honor"),
    ("хонор", "honor"),
    ("realme", "realme"),
    ("реалми", "realme"),
    ("oppo", "oppo"),
    ("оппо", "oppo"),
    ("vivo", "vivo"),
    ("виво", "vivo"),
    ("sony", "sony"),
    ("motorola", "motorola"),
    ("моторола", "motorola"),
    ("nokia", "nokia"),
    ("zte", "zte"),
    ("infinix", "infinix"),
    ("tecno", "tecno"),
    ("pixel", "google"),
    ("oneplus", "oneplus"),
    ("asus", "asus"),
    ("acer", "acer"),
    ("hp", "hp"),
    ("dell", "dell"),
    ("lenovo", "lenovo"),
    ("леново", "lenovo"),
    ("msi", "msi"),
    ("lg", "lg"),
];

/// Normalized brand of a listing: the manufacturer/brand attribute when
/// present, otherwise a known brand token from the title.
pub fn brand_of(title: &str, attributes: &Map<String, Value>) -> Option<String> {
    for (key, value) in attributes {
        let lowered = key.to_lowercase();
        if (lowered.contains("manufacturer") || lowered.contains("brand"))
            && let Some(text) = value.as_str()
            && !text.trim().is_empty()
        {
            return Some(text.trim().to_lowercase());
        }
    }
    query_tokens(title)
        .iter()
        .find_map(|token| BRAND_TOKENS.iter().find(|(word, _)| word == token))
        .map(|(_, brand)| brand.to_string())
}

/// Model token of a listing title: the first digit-bearing token that is
/// not a storage size ("128gb", "1024гб") or a large plain number.
pub fn model_token(title: &str) -> Option<String> {
    query_tokens(title).into_iter().find(|token| {
        if !token.chars().any(|character| character.is_ascii_digit()) {
            return false;
        }
        if ["гб", "gb", "тб", "tb"]
            .iter()
            .any(|suffix| token.ends_with(suffix))
        {
            return false;
        }
        if token.chars().all(|character| character.is_ascii_digit())
            && token.parse::<i64>().is_ok_and(|value| value >= 64)
        {
            return false;
        }
        true
    })
}

/// Median and interquartile range over IQR-filtered prices; `None` below
/// ten comparable samples after outlier removal.
pub fn market_stats(prices: &[i64], scope: &str) -> Option<MarketStats> {
    market_stats_min(prices, scope, 10)
}

/// Same as [`market_stats`] with a custom minimum sample size. Tight
/// model-specific buckets may legitimately be smaller than generic ones.
pub fn market_stats_min(prices: &[i64], scope: &str, min_count: usize) -> Option<MarketStats> {
    if prices.len() < min_count {
        return None;
    }
    let mut sorted = prices.to_vec();
    sorted.sort_unstable();
    let percentile = |sorted: &[i64], p: f64| -> i64 {
        let index = ((sorted.len() - 1) as f64 * p).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    };
    let q1 = percentile(&sorted, 0.25);
    let q3 = percentile(&sorted, 0.75);
    let iqr = q3 - q1;
    let raw_median = percentile(&sorted, 0.5);
    // IQR removes the long tail; the relative bounds also drop bait prices
    // (parts, "real price" listings) that sit far below any plausible deal.
    let floor = (q1 - 2 * iqr).max(raw_median * 20 / 100);
    let ceiling = (q3 + 2 * iqr).min(raw_median * 4);
    let filtered: Vec<i64> = sorted
        .iter()
        .copied()
        .filter(|price| *price >= floor && *price <= ceiling)
        .collect();
    if filtered.len() < min_count {
        return None;
    }
    let median = if filtered.len() % 2 == 1 {
        filtered[filtered.len() / 2]
    } else {
        (filtered[filtered.len() / 2 - 1] + filtered[filtered.len() / 2]) / 2
    };
    Some(MarketStats {
        median,
        low: percentile(&filtered, 0.25),
        high: percentile(&filtered, 0.75),
        count: filtered.len(),
        scope: scope.to_string(),
        comparability: comparability_for(scope).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_ten_samples() {
        assert!(market_stats(&[100; 9], "city").is_none());
    }

    #[test]
    fn filters_extreme_outliers() {
        let mut prices: Vec<i64> = (1..=20).map(|value| value * 10_000).collect();
        prices.push(1); // broken / bait listing
        let stats = market_stats(&prices, "city").unwrap();
        assert_eq!(stats.median, 110_000);
        assert!(stats.low >= 45_000);
        assert_eq!(stats.count, 19); // the 1 KZT bait price is dropped
    }

    #[test]
    fn brand_and_model_extraction() {
        let attrs: Map<String, Value> = serde_json::json!({"mobile_phone_manufacturer": "Apple"})
            .as_object()
            .unwrap()
            .clone();
        assert_eq!(
            brand_of("iPhone 12 Pro Max", &Map::new()).as_deref(),
            Some("apple")
        );
        assert_eq!(
            brand_of("Айфон 18 про макс", &Map::new()).as_deref(),
            Some("apple")
        );
        assert_eq!(
            brand_of("Samsung Galaxy S23", &attrs).as_deref(),
            Some("apple")
        );
        assert_eq!(
            brand_of("MacBook Air M2", &Map::new()).as_deref(),
            Some("apple")
        );
        assert_eq!(brand_of("Продам телефон", &Map::new()), None);
        assert_eq!(
            model_token("iPhone 12 Pro Max 256 GB").as_deref(),
            Some("12")
        );
        assert_eq!(
            model_token("Айфон 18 про макс 1024гб").as_deref(),
            Some("18")
        );
        assert_eq!(
            model_token("ThinkPad T14 128GB SSD").as_deref(),
            Some("t14")
        );
        assert_eq!(model_token("Продам телефон 128gb"), None);
    }

    #[test]
    fn model_bucket_needs_only_eight_samples() {
        let prices: Vec<i64> = (8..=15).map(|value| value * 10_000).collect();
        assert!(market_stats(&prices, "model_city").is_none());
        let stats = market_stats_min(&prices, "model_city", 8).unwrap();
        assert_eq!(stats.count, 8);
        assert_eq!(stats.scope_label(), "той же модели в вашем городе");
    }

    #[test]
    fn modifiers_distinguish_model_variants() {
        assert_eq!(model_modifiers("iPhone 14 Pro Max"), vec!["max", "pro"]);
        assert_eq!(model_modifiers("Айфон 14 про макс"), vec!["max", "pro"]);
        assert!(model_modifiers("Galaxy S23").is_empty());
        assert_eq!(model_modifiers("Galaxy S23 Ultra"), vec!["ultra"]);
        let stats = market_stats(&[100; 10], "model_city").unwrap();
        assert_eq!(stats.comparability_label(), "высокая");
        let stats = market_stats(&[100; 10], "city").unwrap();
        assert_eq!(stats.comparability_label(), "низкая");
    }

    #[test]
    fn labels_every_scope() {
        let stats = market_stats(&[100; 10], "spec_country").unwrap();
        assert!(stats.scope_label().contains("Казахстан"));
        let stats = market_stats(&[100; 10], "model_memory_city").unwrap();
        assert!(stats.scope_label().contains("памяти"));
    }

    #[test]
    fn sample_deduplicates_olx_ids_and_prefers_same_memory() {
        let now = chrono::Utc::now().to_rfc3339();
        let snapshot = |id: usize, title: &str, price: i64| {
            serde_json::json!({
                "url": format!("https://www.olx.kz/d/obyavlenie/x-ID{id}.html"),
                "title": title,
                "price_kzt": price,
                "city": "Алматы",
                "published_at": now,
                "attributes": {"state": "Б/у"},
            })
            .to_string()
        };
        let mut snapshots = Vec::new();
        for index in 0..9 {
            snapshots.push(snapshot(
                1000 + index,
                "iPhone 15 256GB",
                300_000 + index as i64 * 1000,
            ));
        }
        // Duplicate OLX id with an absurd price must not affect the median.
        snapshots.push(snapshot(1000, "iPhone 14 256GB", 50_000));
        // Same model but different memory must not enter the tight bucket.
        for index in 0..9 {
            snapshots.push(snapshot(
                2000 + index,
                "iPhone 15 128GB",
                200_000 + index as i64 * 1000,
            ));
        }
        let index = MarketIndex::from_snapshots(&snapshots);
        let attrs = serde_json::json!({"state": "Б/у"})
            .as_object()
            .unwrap()
            .clone();
        let (prices, scope, _) = index.sample(
            "Алматы",
            "iphone 15",
            "iPhone 15 256 ГБ",
            &attrs,
            "https://www.olx.kz/d/obyavlenie/target-ID9999.html",
        );
        assert_eq!(scope, "model_memory_city");
        assert_eq!(prices.len(), 9);
        assert!(prices.iter().all(|price| *price >= 300_000));
        let stats = market_stats_min(&prices, scope, 8).unwrap();
        assert_eq!(stats.median, 304_000);
        assert!(stats.comparability == "high");
    }
}
