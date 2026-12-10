//! Local market price estimation.
//!
//! Prices come from comparable OLX listings stored in SQLite. The language
//! model never invents them: the pipeline computes a median with an
//! interquartile filter and passes it as an optional anchor.

use serde::Serialize;

/// One comparable price sample with its scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MarketStats {
    pub median: i64,
    pub low: i64,
    pub high: i64,
    pub count: usize,
    /// `spec_city`, `city`, `spec_country` or `country`.
    pub scope: String,
}

impl MarketStats {
    /// Human-readable scope for the UI and Telegram captions.
    pub fn scope_label(&self) -> &'static str {
        match self.scope.as_str() {
            "spec_city" => "той же модели в вашем городе",
            "city" => "по запросу в вашем городе",
            "spec_country" => "той же модели по Казахстану",
            _ => "по запросу по Казахстану",
        }
    }
}

/// Median and interquartile range over IQR-filtered prices; `None` below
/// ten comparable samples after outlier removal.
pub fn market_stats(prices: &[i64], scope: &str) -> Option<MarketStats> {
    if prices.len() < 10 {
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
    let floor = (q1 - 2 * iqr).max(raw_median * 15 / 100);
    let ceiling = (q3 + 2 * iqr).min(raw_median * 4);
    let filtered: Vec<i64> = sorted
        .iter()
        .copied()
        .filter(|price| *price >= floor && *price <= ceiling)
        .collect();
    if filtered.len() < 10 {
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
    fn labels_every_scope() {
        let stats = market_stats(&[100; 10], "spec_country").unwrap();
        assert!(stats.scope_label().contains("Казахстан"));
    }
}
