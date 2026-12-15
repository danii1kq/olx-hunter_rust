//! Local market price estimation.
//!
//! Prices come from comparable OLX listings stored in SQLite. The language
//! model never invents them: the pipeline computes a median with an
//! interquartile filter and passes it as an optional anchor.

use serde::Serialize;
use serde_json::{Map, Value};

use crate::listing::query_tokens;

/// One comparable price sample with its scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
            "model_city" | "spec_city" => "той же модели в вашем городе",
            "brand_city" => "того же бренда в вашем городе",
            "city" => "по запросу в вашем городе",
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
        "model_city" | "model_country" => "high",
        "spec_city" | "spec_country" | "brand_city" | "brand_country" => "medium",
        _ => "low",
    }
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
    }
}
