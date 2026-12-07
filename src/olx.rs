//! OLX.kz collection through the public JSON offers API.
//!
//! The web UI of OLX is server-rendered, but the same data is exposed as JSON
//! by `/api/v1/offers/`. Using it removes the browser dependency entirely and
//! lets one run walk thousands of cards instead of a few dozen.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures::future::join_all;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::listing::{Listing, filter_reason, matches_query, olx_id};

const API_ROOT: &str = "https://www.olx.kz/api/v1/offers/";
const PAGE_SIZE: usize = 40;
const PREFETCH: usize = 3;
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Outcome of one collection pass.
#[derive(Debug, Default, Clone)]
pub struct SearchResult {
    pub errors: usize,
    pub error: Option<String>,
    pub limited: bool,
}

/// A candidate emitted by a collector.
#[derive(Debug, Clone)]
pub struct Collected {
    pub listing: Listing,
    pub reason: Option<String>,
}

/// Runtime knobs passed to a collector.
#[derive(Debug, Clone, Default)]
pub struct CollectOptions {
    pub limit: Option<usize>,
    pub known: HashSet<String>,
    pub stop: CancellationToken,
}

/// A source of listings. Implementations stream results into `sink`.
pub trait Collector: Send + Sync {
    fn collect(
        &self,
        config: Config,
        options: CollectOptions,
        sink: mpsc::UnboundedSender<Collected>,
    ) -> Pin<Box<dyn Future<Output = SearchResult> + Send>>;
}

/// HTTP collector backed by the public OLX JSON API.
#[derive(Clone)]
pub struct OlxCollector {
    client: reqwest::Client,
}

impl OlxCollector {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent(BROWSER_USER_AGENT)
            .timeout(Duration::from_secs(30))
            .build()
            .expect("the default reqwest client configuration is valid");
        Self { client }
    }
}

impl Default for OlxCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl Collector for OlxCollector {
    fn collect(
        &self,
        config: Config,
        options: CollectOptions,
        sink: mpsc::UnboundedSender<Collected>,
    ) -> Pin<Box<dyn Future<Output = SearchResult> + Send>> {
        let client = self.client.clone();
        Box::pin(async move { collect_with(&client, config, options, sink).await })
    }
}

/// Serializes request starts while still allowing responses to overlap.
#[derive(Clone)]
struct Pacer {
    last: Arc<Mutex<std::time::Instant>>,
    delay: Duration,
}

impl Pacer {
    fn new(delay: Duration) -> Self {
        Self {
            last: Arc::new(Mutex::new(std::time::Instant::now() - delay)),
            delay,
        }
    }

    async fn wait(&self) {
        let mut last = self.last.lock().await;
        let elapsed = last.elapsed();
        if elapsed < self.delay {
            tokio::time::sleep(self.delay - elapsed).await;
        }
        *last = std::time::Instant::now();
    }
}

#[derive(Debug, Deserialize, Default)]
struct OffersPage {
    #[serde(default)]
    data: Vec<Value>,
}

#[derive(Debug)]
struct PageOutcome {
    offers: Vec<Value>,
    error: Option<String>,
}

async fn fetch_page(
    client: &reqwest::Client,
    pacer: &Pacer,
    query: &str,
    offset: usize,
) -> PageOutcome {
    pacer.wait().await;
    let mut last_error = None;
    for attempt in 0..3u32 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(3 * u64::from(attempt))).await;
            pacer.wait().await;
        }
        let response = client
            .get(API_ROOT)
            .query(&[
                ("offset", offset.to_string()),
                ("limit", PAGE_SIZE.to_string()),
                ("query", query.to_string()),
            ])
            .header("Accept", "application/json")
            .send()
            .await;
        match response {
            Ok(response) => {
                let status = response.status();
                if status == reqwest::StatusCode::UNAUTHORIZED
                    || status == reqwest::StatusCode::FORBIDDEN
                    || status == reqwest::StatusCode::TOO_MANY_REQUESTS
                {
                    return PageOutcome {
                        offers: Vec::new(),
                        error: Some(format!("OLX ограничил доступ (HTTP {status}).")),
                    };
                }
                if status.is_server_error() && attempt < 2 {
                    last_error = Some(format!("OLX вернул HTTP {status}."));
                    continue;
                }
                if !status.is_success() {
                    return PageOutcome {
                        offers: Vec::new(),
                        error: Some(format!("OLX вернул HTTP {status}.")),
                    };
                }
                return match response.json::<OffersPage>().await {
                    Ok(page) => PageOutcome {
                        offers: page.data,
                        error: None,
                    },
                    Err(_) => PageOutcome {
                        offers: Vec::new(),
                        error: Some("OLX вернул неожиданный ответ.".into()),
                    },
                };
            }
            Err(error) => {
                if error.is_timeout() || error.is_connect() {
                    last_error = Some("Браузер не смог загрузить страницу OLX.".to_string());
                    continue;
                }
                last_error = Some(format!("Ошибка сети при обращении к OLX: {error}"));
            }
        }
    }
    PageOutcome {
        offers: Vec::new(),
        error: last_error,
    }
}

async fn collect_with(
    client: &reqwest::Client,
    config: Config,
    options: CollectOptions,
    sink: mpsc::UnboundedSender<Collected>,
) -> SearchResult {
    let mut result = SearchResult::default();
    let pacer = Pacer::new(Duration::from_secs_f64(config.request_delay_seconds.max(0.05)));
    let started_at = chrono::Utc::now();
    let mut seen: HashSet<String> = HashSet::new();
    let mut pages = 0usize;
    let mut navigations = 0usize;
    let mut selected = 0usize;
    let max_pages = config.max_pages as usize;
    let max_navigations = config.max_navigations as usize;
    let mut offset = 0usize;

    'outer: while pages < max_pages && !options.stop.is_cancelled() {
        let count = PREFETCH.min(max_pages - pages);
        if navigations + count > max_navigations {
            result.limited = true;
            break;
        }
        let batch: Vec<usize> = (0..count).map(|index| offset + index * PAGE_SIZE).collect();
        let requests = batch.iter().enumerate().map(|(index, request_offset)| {
            let delay = Duration::from_secs_f64(config.request_delay_seconds.max(0.05)) * index as u32;
            let client = client.clone();
            let pacer = pacer.clone();
            let query = config.query.clone();
            let request_offset = *request_offset;
            async move {
                tokio::time::sleep(delay).await;
                fetch_page(&client, &pacer, &query, request_offset).await
            }
        });
        let responses = join_all(requests).await;
        navigations += responses.len();
        for response in responses {
            if options.stop.is_cancelled() {
                break 'outer;
            }
            pages += 1;
            if let Some(error) = response.error {
                result.error = Some(error);
                break 'outer;
            }
            let full_page = response.offers.len() >= PAGE_SIZE;
            for offer in response.offers {
                if options.stop.is_cancelled() {
                    break 'outer;
                }
                match offer_to_listing(&offer, config.query.as_str(), started_at) {
                    Ok(Some(listing)) => {
                        let identity = olx_id(&listing.url).unwrap_or_else(|| listing.url.clone());
                        if !seen.insert(identity.clone()) || options.known.contains(&identity) {
                            continue;
                        }
                        if filter_reason(&listing, &config, chrono::Utc::now(), Some(started_at), false)
                            .is_some()
                        {
                            continue;
                        }
                        if sink.send(Collected { listing, reason: None }).is_err() {
                            break 'outer;
                        }
                        selected += 1;
                        if let Some(limit) = options.limit
                            && selected >= limit
                        {
                            result.limited = true;
                            break 'outer;
                        }
                    }
                    Ok(None) => {}
                    Err(_) => result.errors += 1,
                }
            }
            if !full_page {
                break 'outer;
            }
        }
        offset += count * PAGE_SIZE;
        if pages >= max_pages {
            result.limited = true;
            break;
        }
    }
    result
}

/// Converts one API offer into a validated listing.
///
/// Returns `Ok(None)` when the card is not a matching, public OLX advertisement.
fn offer_to_listing(
    offer: &Value,
    query: &str,
    _observed_at: chrono::DateTime<chrono::Utc>,
) -> Result<Option<Listing>, String> {
    let object = offer.as_object().ok_or("ожидается объект объявления")?;
    let url = object.get("url").and_then(Value::as_str).unwrap_or_default();
    let title = object.get("title").and_then(Value::as_str).unwrap_or_default().trim();
    if url.is_empty() || title.is_empty() || !matches_query(title, query) {
        return Ok(None);
    }
    let price_kzt = offer_price(object.get("params"));
    let city = object
        .get("location")
        .and_then(|location| location.get("city"))
        .and_then(|city| city.get("name"))
        .and_then(Value::as_str)
        .map(|city| city.trim().to_string())
        .filter(|city| !city.is_empty());
    let published_at = object
        .get("created_time")
        .and_then(Value::as_str)
        .or_else(|| object.get("last_refresh_time").and_then(Value::as_str))
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .map(|date| date.with_timezone(&chrono::Utc));
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(20_000)
        .collect::<String>();
    let image_url = object
        .get("photos")
        .and_then(Value::as_array)
        .and_then(|photos| photos.first())
        .and_then(|photo| photo.get("link"))
        .and_then(Value::as_str)
        .map(|link| link.replace(";s={width}x{height}", ";s=400x300"));
    let attributes = offer_attributes(object.get("params"));
    let raw = serde_json::json!({
        "url": url,
        "title": title,
        "price_kzt": price_kzt,
        "city": city,
        "published_at": published_at.map(|date| date.to_rfc3339()),
        "description": description,
        "attributes": attributes,
        "image_url": image_url,
    });
    Listing::from_value(&raw).map(Some)
}

fn offer_price(params: Option<&Value>) -> Option<i64> {
    let params = params?.as_array()?;
    for param in params {
        if param.get("key").and_then(Value::as_str) != Some("price") {
            continue;
        }
        let value = param.get("value")?;
        if let Some(price) = value.get("value").and_then(Value::as_i64)
            && price > 0
        {
            return Some(price);
        }
        if let Some(label) = value.get("label").and_then(Value::as_str) {
            return crate::listing::parse_price(label);
        }
    }
    None
}

fn offer_attributes(params: Option<&Value>) -> serde_json::Map<String, Value> {
    let mut attributes = serde_json::Map::new();
    let Some(params) = params.and_then(Value::as_array) else {
        return attributes;
    };
    for param in params {
        let key = param.get("key").and_then(Value::as_str).unwrap_or_default();
        if key.is_empty() || key == "price" {
            continue;
        }
        let label = param
            .get("value")
            .and_then(|value| value.get("label"))
            .and_then(Value::as_str)
            .or_else(|| param.get("name").and_then(Value::as_str))
            .unwrap_or_default();
        if !label.is_empty() {
            attributes.insert(key.to_string(), Value::String(label.to_string()));
        }
    }
    attributes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer() -> Value {
        serde_json::json!({
            "id": 401611041,
            "url": "https://www.olx.kz/d/obyavlenie/lenovo-thinkpad-x1-IDrb7nr.html",
            "title": "Lenovo ThinkPad X1 Carbon Gen 10th",
            "description": "Отличное состояние, 16 ГБ",
            "created_time": "2026-10-06T19:00:19+05:00",
            "last_refresh_time": "2026-12-07T00:18:02+05:00",
            "params": [
                {"key": "price", "name": "Цена", "value": {"value": 450000, "label": "450 000 тг."}},
                {"key": "state", "name": "Состояние", "value": {"label": "Б/у"}}
            ],
            "location": {"city": {"id": 1, "name": "Алматы"}},
            "photos": [{"link": "https://frankfurt.apollo.olxcdn.com:443/v1/files/x-KZ/image;s={width}x{height}"}]
        })
    }

    #[test]
    fn converts_api_offer_to_listing() {
        let listing = offer_to_listing(&offer(), "thinkpad x1", chrono::Utc::now())
            .unwrap()
            .unwrap();
        assert_eq!(listing.price_kzt, Some(450_000));
        assert_eq!(listing.city.as_deref(), Some("Алматы"));
        assert_eq!(listing.attributes.get("state").and_then(Value::as_str), Some("Б/у"));
        assert!(listing.image_url.as_deref().unwrap().ends_with(";s=400x300"));
        assert_eq!(listing.published_at.unwrap().to_rfc3339(), "2026-10-06T14:00:19+00:00");
    }

    #[test]
    fn skips_cards_that_do_not_match_the_query() {
        assert!(offer_to_listing(&offer(), "macbook", chrono::Utc::now()).unwrap().is_none());
        let mut broken = offer();
        broken["url"] = Value::String("https://example.org/d/x".into());
        assert!(offer_to_listing(&broken, "thinkpad x1", chrono::Utc::now()).is_err());
    }
}
