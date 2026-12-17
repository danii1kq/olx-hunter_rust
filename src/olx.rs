//! OLX.kz collection through the public JSON offers API.
//!
//! The web UI of OLX is server-rendered, but the same data is exposed as JSON
//! by `/api/v1/offers/`. Using it removes the browser dependency entirely and
//! lets one run walk thousands of cards instead of a few dozen.

use std::collections::{BTreeMap, HashSet};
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
const PAGE_SIZE: usize = 50;
const PREFETCH: usize = 8;
/// OLX answers HTTP 400 for offsets above this value.
const MAX_OFFSET: usize = 1000;
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Outcome of one collection pass.
#[derive(Debug, Default, Clone)]
pub struct SearchResult {
    pub errors: usize,
    pub error: Option<String>,
    pub limited: bool,
    /// Pages actually requested from the feed.
    pub pages: usize,
    /// Offers inspected across those pages.
    pub offers: usize,
    /// Cards rejected inside the collector, counted by reason.
    pub skipped: BTreeMap<String, i64>,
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
    /// When true (watch cycles) known ids are still emitted so the service
    /// can detect price or description changes; early-stop then counts
    /// only ids that are not in `known`.
    pub check_known: bool,
    /// Market refresh mode bypasses user budget/city/query filters and
    /// returns raw OLX offers for exact product recognition later.
    pub market_mode: bool,
    /// Receives every raw OLX listing before user budget/filter checks so
    /// normal searches also fill the independent market observations table.
    pub observation_sink: Option<mpsc::UnboundedSender<Listing>>,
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
    api_root: String,
}

impl OlxCollector {
    pub fn new() -> Self {
        Self::with_api_root(API_ROOT)
    }

    /// Allows integration tests to point the HTTP collector at a local fake
    /// OLX API server while keeping the real client/timeout behaviour.
    pub fn with_api_root(api_root: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(BROWSER_USER_AGENT)
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("the default reqwest client configuration is valid");
        Self {
            client,
            api_root: api_root.into(),
        }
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
        let api_root = self.api_root.clone();
        Box::pin(async move {
            let pacer = Pacer::new(Duration::from_secs_f64(
                config.request_delay_seconds.max(0.05),
            ));
            let fetcher = HttpPageFetcher {
                client,
                pacer,
                api_root,
            };
            collect_with(&fetcher, config, options, sink).await
        })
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

/// One search page source; a mock implementation drives pagination tests.
/// `query` is `None` in category-only mode (generic category queries such
/// as "телефон" browse the category feed instead of full-text search).
trait PageFetcher: Send + Sync {
    fn fetch<'a>(
        &'a self,
        query: Option<&'a str>,
        category_id: Option<i64>,
        city_id: Option<i64>,
        offset: usize,
    ) -> Pin<Box<dyn Future<Output = PageOutcome> + Send + 'a>>;
}

struct HttpPageFetcher {
    client: reqwest::Client,
    pacer: Pacer,
    api_root: String,
}

impl PageFetcher for HttpPageFetcher {
    fn fetch<'a>(
        &'a self,
        query: Option<&'a str>,
        category_id: Option<i64>,
        city_id: Option<i64>,
        offset: usize,
    ) -> Pin<Box<dyn Future<Output = PageOutcome> + Send + 'a>> {
        Box::pin(async move {
            fetch_page(
                &self.client,
                &self.pacer,
                &self.api_root,
                query,
                category_id,
                city_id,
                offset,
            )
            .await
        })
    }
}

fn backoff(attempt: u32) -> Duration {
    let base_ms = 500u64 * 2u64.pow(attempt.min(4));
    let jitter_ms = (uuid::Uuid::new_v4().as_u128() % 250) as u64;
    Duration::from_millis(base_ms + jitter_ms)
}

/// Parses `Retry-After` as seconds, leaving HTTP-date parsing to the caller.
fn retry_after_seconds(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let value = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds);
    }
    let until = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    let delta = until.with_timezone(&chrono::Utc) - chrono::Utc::now();
    Some(delta.num_seconds().max(0) as u64)
}

async fn fetch_page(
    client: &reqwest::Client,
    pacer: &Pacer,
    api_root: &str,
    query: Option<&str>,
    category_id: Option<i64>,
    city_id: Option<i64>,
    offset: usize,
) -> PageOutcome {
    let mut params: Vec<(&str, String)> = vec![
        ("offset", offset.to_string()),
        ("limit", PAGE_SIZE.to_string()),
    ];
    if let Some(query) = query {
        params.push(("query", query.to_string()));
    }
    if let Some(category_id) = category_id {
        params.push(("category_id", category_id.to_string()));
    }
    if let Some(city_id) = city_id {
        params.push(("city_id", city_id.to_string()));
    }
    let mut last_error = None;
    for attempt in 0..3u32 {
        pacer.wait().await;
        let response = client
            .get(api_root)
            .query(&params)
            .header("Accept", "application/json")
            .send()
            .await;
        match response {
            Ok(response) => {
                let status = response.status();
                if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                    let wait = retry_after_seconds(response.headers());
                    if attempt < 2
                        && let Some(seconds) = wait
                        && seconds <= 15
                    {
                        tokio::time::sleep(Duration::from_secs(seconds)).await;
                        last_error = Some(format!("OLX ограничил доступ (HTTP {status})."));
                        continue;
                    }
                    return PageOutcome {
                        offers: Vec::new(),
                        error: Some(match wait {
                            Some(seconds) => format!(
                                "OLX ограничил доступ (HTTP {status}, повтор через {seconds} с)."
                            ),
                            None => format!("OLX ограничил доступ (HTTP {status})."),
                        }),
                    };
                }
                if status == reqwest::StatusCode::UNAUTHORIZED
                    || status == reqwest::StatusCode::FORBIDDEN
                {
                    return PageOutcome {
                        offers: Vec::new(),
                        error: Some(format!("OLX ограничил доступ (HTTP {status}).")),
                    };
                }
                if status.is_server_error() && attempt < 2 {
                    last_error = Some(format!("OLX вернул HTTP {status}."));
                    tokio::time::sleep(backoff(attempt)).await;
                    continue;
                }
                if !status.is_success() {
                    // A 400 on a deep offset means "no more results", not a
                    // transport failure: keep everything collected so far.
                    if status == reqwest::StatusCode::BAD_REQUEST && offset > 0 {
                        return PageOutcome {
                            offers: Vec::new(),
                            error: None,
                        };
                    }
                    return PageOutcome {
                        offers: Vec::new(),
                        error: Some(format!("OLX вернул HTTP {status}.")),
                    };
                }
                return read_offers_page(response).await;
            }
            Err(error) => {
                if error.is_timeout() || error.is_connect() {
                    last_error = Some("Не удалось загрузить страницу OLX.".to_string());
                    if attempt < 2 {
                        tokio::time::sleep(backoff(attempt)).await;
                    }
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

/// Upper bound for one OLX page body; a normal page is far below this.
const MAX_PAGE_BYTES: usize = 16 * 1024 * 1024;

async fn read_offers_page(mut response: reqwest::Response) -> PageOutcome {
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > MAX_PAGE_BYTES {
                    return PageOutcome {
                        offers: Vec::new(),
                        error: Some("OLX вернул слишком большой ответ.".into()),
                    };
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => {
                return PageOutcome {
                    offers: Vec::new(),
                    error: Some("OLX вернул неожиданный ответ.".into()),
                };
            }
        }
    }
    match serde_json::from_slice::<OffersPage>(&bytes) {
        Ok(page) => PageOutcome {
            offers: page.data,
            error: None,
        },
        Err(_) => PageOutcome {
            offers: Vec::new(),
            error: Some("OLX вернул неожиданный ответ.".into()),
        },
    }
}

async fn collect_with(
    fetcher: &dyn PageFetcher,
    config: Config,
    options: CollectOptions,
    sink: mpsc::UnboundedSender<Collected>,
) -> SearchResult {
    let mut result = SearchResult::default();
    let started_at = chrono::Utc::now();
    let mut seen: HashSet<String> = HashSet::new();
    let mut pages = 0usize;
    let mut navigations = 0usize;
    let mut selected = 0usize;
    let mut fresh_selected = 0usize;
    let mut offers_scanned = 0usize;
    let mut empty_batches = 0usize;
    let max_pages = config.max_pages as usize;
    let max_navigations = config.max_navigations as usize;
    // Pet adoption collection is raw category browsing: city, price,
    // freshness and condition rules are applied by the pet classifier, not
    // by the goods pre-filter.
    let pet_mode = config.mode == crate::config::SearchMode::PetAdoption;
    // A generic query naming the selected category itself ("телефон" in
    // "Мобильные телефоны") browses the category feed: full-text search
    // would miss listings that never spell the word out in the title.
    let category_only = config
        .category_id
        .is_some_and(|category_id| crate::categories::is_generic_query(&config.query, category_id));
    let search_query: Option<&str> = (!category_only).then_some(config.query.as_str());
    let mut offset = 0usize;

    'outer: while pages < max_pages && !options.stop.is_cancelled() {
        // OLX rejects offsets past MAX_OFFSET with HTTP 400, so the feed ends there.
        if offset > MAX_OFFSET {
            result.limited = true;
            break;
        }
        // Never ask for more pages than the remaining navigation budget:
        // a small max_navigations must limit the batch, not abort the walk.
        let batch_slots = PREFETCH
            .min(max_navigations.saturating_sub(navigations))
            .min(max_pages.saturating_sub(pages));
        let requested: Vec<usize> = (0..batch_slots)
            .map(|index| offset + index * PAGE_SIZE)
            .filter(|request_offset| *request_offset <= MAX_OFFSET)
            .collect();
        let count = requested.len();
        if count == 0 {
            result.limited = true;
            break;
        }
        let batch_start_fresh = fresh_selected;
        let requests = requested
            .iter()
            .map(|request_offset| {
                fetcher.fetch(
                    search_query,
                    config.category_id,
                    config.city_id,
                    *request_offset,
                )
            });
        let responses = join_all(requests).await;
        navigations += responses.len();
        let mut batch_has_offers = false;
        let mut end_of_feed = false;
        for response in responses {
            if options.stop.is_cancelled() {
                break 'outer;
            }
            pages += 1;
            if let Some(error) = response.error {
                result.error = Some(error);
                break 'outer;
            }
            if response.offers.is_empty() {
                // OLX can answer an offset with an empty page in the middle of
                // the feed, so one empty page does not end the walk.
                continue;
            }
            batch_has_offers = true;
            let full_page = response.offers.len() >= PAGE_SIZE;
            offers_scanned += response.offers.len();
            for offer in response.offers {
                if options.stop.is_cancelled() {
                    break 'outer;
                }
                match offer_to_listing(
                    &offer,
                    config.query.as_str(),
                    category_only || options.market_mode || pet_mode,
                    started_at,
                ) {
                    Ok(Some(listing)) => {
                        let identity = olx_id(&listing.url).unwrap_or_else(|| listing.url.clone());
                        let is_known = options.known.contains(&identity);
                        if !seen.insert(identity.clone()) {
                            continue;
                        }
                        if let Some(observation_sink) = &options.observation_sink {
                            let _ = observation_sink.send(listing.clone());
                        }
                        if is_known && !options.check_known {
                            continue;
                        }
                        if !options.market_mode
                            && !pet_mode
                            && let Some(reason) = filter_reason(
                                &listing,
                                &config,
                                chrono::Utc::now(),
                                Some(started_at),
                                false,
                            )
                        {
                            *result.skipped.entry(reason.to_string()).or_default() += 1;
                            continue;
                        }
                        if sink
                            .send(Collected {
                                listing,
                                reason: None,
                            })
                            .is_err()
                        {
                            break 'outer;
                        }
                        selected += 1;
                        if !is_known {
                            fresh_selected += 1;
                        }
                        if let Some(limit) = options.limit
                            && selected >= limit
                        {
                            result.limited = true;
                            break 'outer;
                        }
                    }
                    Ok(None) => {
                        let title = offer
                            .get("title")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or_default();
                        let url = offer.get("url").and_then(Value::as_str).unwrap_or_default();
                        if !url.is_empty()
                            && !title.is_empty()
                            && !category_only
                            && !matches_query(title, config.query.as_str())
                        {
                            *result
                                .skipped
                                .entry("query_mismatch".to_string())
                                .or_default() += 1;
                        }
                    }
                    Err(_) => result.errors += 1,
                }
            }
            if !full_page {
                end_of_feed = true;
                break;
            }
        }
        offset += count * PAGE_SIZE;
        if end_of_feed || !batch_has_offers {
            break;
        }
        // The feed is newest-first: two full batches without a single new
        // candidate (watch mode with everything already known, or filters
        // rejecting everything fresh) mean deeper pages will not help.
        if fresh_selected == batch_start_fresh {
            empty_batches += 1;
            if empty_batches >= 2 {
                result.limited = true;
                break;
            }
        } else {
            empty_batches = 0;
        }
        if pages >= max_pages {
            result.limited = true;
            break;
        }
    }
    result.pages = pages;
    result.offers = offers_scanned;
    result
}

/// Converts one API offer into a validated listing.
///
/// Returns `Ok(None)` when the card is not a matching, public OLX advertisement.
fn offer_to_listing(
    offer: &Value,
    query: &str,
    category_only: bool,
    _observed_at: chrono::DateTime<chrono::Utc>,
) -> Result<Option<Listing>, String> {
    let object = offer.as_object().ok_or("ожидается объект объявления")?;
    let url = object
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let title = object
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if url.is_empty() || title.is_empty() || (!category_only && !matches_query(title, query)) {
        return Ok(None);
    }
    let (price_kzt, price_type) = offer_price(object.get("params"));
    let city = object
        .get("location")
        .and_then(|location| location.get("city"))
        .and_then(|city| city.get("name"))
        .and_then(Value::as_str)
        .map(|city| city.trim().to_string())
        .filter(|city| !city.is_empty());
    let district = object
        .get("location")
        .and_then(|location| location.get("district"))
        .and_then(|district| district.get("name"))
        .and_then(Value::as_str)
        .map(|district| district.trim().to_string())
        .filter(|district| !district.is_empty());
    // The visible card date on OLX is the last bump/refresh, not the creation
    // date. Keep both: goods freshness uses `published_at` as before, while
    // pet adoption freshness uses the true publication date.
    let created_at = object
        .get("created_time")
        .and_then(Value::as_str)
        .and_then(sane_offer_date);
    let bump_raw = object
        .get("pushup_time")
        .and_then(Value::as_str)
        .or_else(|| object.get("last_refresh_time").and_then(Value::as_str));
    let bumped_at = bump_raw.and_then(sane_offer_date);
    let published_at = if bump_raw.is_some() {
        // Preserve the legacy goods freshness rule: an invalid bump date must
        // not silently fall back to the older created_time.
        bumped_at
    } else {
        created_at
    };
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .take(20_000)
        .collect::<String>();
    let photos: Vec<String> = object
        .get("photos")
        .and_then(Value::as_array)
        .map(|photos| {
            photos
                .iter()
                .filter_map(|photo| photo.get("link"))
                .filter_map(Value::as_str)
                .take(3)
                .map(|link| link.replace(";s={width}x{height}", ";s=1000x750"))
                .collect()
        })
        .unwrap_or_default();
    let image_url = photos.first().cloned();
    let category_id = object
        .get("category")
        .and_then(|category| category.get("id"))
        .and_then(Value::as_i64)
        .filter(|id| *id > 0);
    let attributes = offer_attributes(object.get("params"));
    let seller_id = offer_seller_id(object);
    let raw = serde_json::json!({
        "url": url,
        "title": title,
        "price_kzt": price_kzt,
        "price_type": price_type.as_str(),
        "city": city,
        "district": district,
        "published_at": published_at.map(|date| date.to_rfc3339()),
        "created_at": created_at.map(|date| date.to_rfc3339()),
        "bumped_at": bumped_at.map(|date| date.to_rfc3339()),
        "description": description,
        "attributes": attributes,
        "image_url": image_url,
        "photos": photos,
        "category_id": category_id,
        "seller_id": seller_id,
    });
    Listing::from_value(&raw).map(Some)
}

/// Seller/shop id from the OLX offer when the feed exposes one.
fn offer_seller_id(object: &serde_json::Map<String, Value>) -> Option<String> {
    for key in ["user_id", "seller_id", "shop_id", "business_id"] {
        if let Some(value) = object.get(key).and_then(|value| match value {
            Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        }) {
            return Some(value);
        }
    }
    for key in ["user", "seller", "shop", "business"] {
        if let Some(value) = object
            .get(key)
            .and_then(Value::as_object)
            .and_then(|nested| nested.get("id"))
            .and_then(|value| match value {
                Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
        {
            return Some(value);
        }
    }
    None
}

/// Parses an OLX timestamp and rejects implausible dates (far future or
/// older than ten years) instead of poisoning freshness filters.
fn sane_offer_date(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let date = chrono::DateTime::parse_from_rfc3339(text)
        .ok()?
        .with_timezone(&chrono::Utc);
    let now = chrono::Utc::now();
    if date < now - chrono::Duration::days(3650) || date > now + chrono::Duration::days(1) {
        return None;
    }
    Some(date)
}

fn offer_price(params: Option<&Value>) -> (Option<i64>, crate::listing::PriceType) {
    use crate::listing::PriceType;
    let Some(params) = params.and_then(Value::as_array) else {
        return (None, PriceType::Unknown);
    };
    for param in params {
        if param.get("key").and_then(Value::as_str) != Some("price") {
            continue;
        }
        let Some(value) = param.get("value") else {
            continue;
        };
        let currency = value
            .get("currency")
            .and_then(Value::as_str)
            .map(|code| code.trim().to_ascii_uppercase());
        // A structured price in another currency is not a tenge amount;
        // do not silently treat it as KZT. Missing currency is legacy KZT.
        if currency.as_deref().is_some_and(|code| code != "KZT") {
            return (None, PriceType::Unknown);
        }
        let raw_type = value
            .get("type")
            .and_then(Value::as_str)
            .map(|text| text.trim().to_lowercase());
        let numeric = value.get("value").and_then(Value::as_i64);
        let price_type = match raw_type.as_deref() {
            Some("free") => PriceType::Free,
            Some("exchange") => PriceType::Exchange,
            Some("arranged") | Some("negotiable") => PriceType::Negotiable,
            Some("price") | Some("fixed") => {
                if value
                    .get("negotiable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    PriceType::Negotiable
                } else {
                    PriceType::Fixed
                }
            }
            _ => PriceType::Unknown,
        };
        if price_type == PriceType::Free {
            return (Some(0), PriceType::Free);
        }
        if let Some(price) = numeric.filter(|price| *price > 0) {
            let kind = if price_type == PriceType::Unknown {
                PriceType::Fixed
            } else {
                price_type
            };
            return (Some(price), kind);
        }
        if matches!(price_type, PriceType::Negotiable | PriceType::Exchange) {
            return (None, price_type);
        }
        if let Some(label) = value.get("label").and_then(Value::as_str) {
            let lowered = label.to_lowercase();
            if lowered.contains("бесплат") || lowered.contains("даром") || lowered.contains("безвозмезд")
            {
                return (Some(0), PriceType::Free);
            }
            if let Some(price) = crate::listing::parse_price(label) {
                return (Some(price), PriceType::Fixed);
            }
        }
        return (None, price_type);
    }
    (None, PriceType::Unknown)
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
        let listing = offer_to_listing(&offer(), "thinkpad x1", false, chrono::Utc::now())
            .unwrap()
            .unwrap();
        assert_eq!(listing.price_kzt, Some(450_000));
        assert_eq!(listing.city.as_deref(), Some("Алматы"));
        assert_eq!(
            listing.attributes.get("state").and_then(Value::as_str),
            Some("Б/у")
        );
        assert!(
            listing
                .image_url
                .as_deref()
                .unwrap()
                .ends_with(";s=1000x750")
        );
        assert_eq!(
            listing.photos,
            listing.image_url.iter().cloned().collect::<Vec<_>>()
        );
        assert_eq!(listing.category_id, None);
        assert_eq!(
            listing.published_at.unwrap().to_rfc3339(),
            "2026-12-06T19:18:02+00:00"
        );
    }

    struct CannedFetcher {
        pages: std::sync::Mutex<Vec<Vec<Value>>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl PageFetcher for CannedFetcher {
        fn fetch<'a>(
            &'a self,
            _query: Option<&'a str>,
            _category_id: Option<i64>,
            _city_id: Option<i64>,
            offset: usize,
        ) -> Pin<Box<dyn Future<Output = PageOutcome> + Send + 'a>> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let page = self
                .pages
                .lock()
                .unwrap()
                .get(offset / PAGE_SIZE)
                .cloned()
                .unwrap_or_default();
            Box::pin(async move {
                PageOutcome {
                    offers: page,
                    error: None,
                }
            })
        }
    }

    fn api_offer(index: usize) -> Value {
        let now = chrono::Utc::now();
        serde_json::json!({
            "url": format!("https://www.olx.kz/d/obyavlenie/thinkpad-ID{index}.html"),
            "title": format!("ThinkPad T14 {index}"),
            "description": "Рабочий ноутбук",
            "created_time": (now - chrono::Duration::hours(2)).to_rfc3339(),
            "last_refresh_time": now.to_rfc3339(),
            "params": [{"key": "price", "value": {"value": 100000}}],
            "location": {"city": {"name": "Алматы"}},
        })
    }

    fn page(range: std::ops::Range<usize>) -> Vec<Value> {
        range.map(api_offer).collect()
    }

    async fn run_canned(
        pages: Vec<Vec<Value>>,
        max_pages: u32,
        known: HashSet<String>,
    ) -> (usize, SearchResult) {
        run_canned_query(pages, max_pages, known, None).await
    }

    async fn run_canned_query(
        pages: Vec<Vec<Value>>,
        max_pages: u32,
        known: HashSet<String>,
        category_id: Option<i64>,
    ) -> (usize, SearchResult) {
        let fetcher = CannedFetcher {
            pages: std::sync::Mutex::new(pages),
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let mut config = Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nmax_age_hours = 168\nrequest_delay_seconds = 0\n",
        )
        .unwrap();
        config.max_pages = max_pages;
        config.category_id = category_id;
        let result = collect_with(
            &fetcher,
            config,
            CollectOptions {
                limit: None,
                known,
                check_known: false,
                market_mode: false,
                observation_sink: None,
                stop: CancellationToken::new(),
            },
            sender,
        )
        .await;
        let mut count = 0;
        while receiver.try_recv().is_ok() {
            count += 1;
        }
        (count, result)
    }

    #[tokio::test]
    async fn walks_full_pages_until_a_partial_one() {
        let (count, result) = run_canned(
            vec![page(0..50), page(50..100), page(100..105)],
            10,
            HashSet::new(),
        )
        .await;
        assert_eq!(count, 105);
        assert!(result.error.is_none());
        assert!(!result.limited);
    }

    #[tokio::test]
    async fn empty_page_does_not_hide_later_pages() {
        let (count, result) = run_canned(
            vec![page(0..50), Vec::new(), page(50..100)],
            10,
            HashSet::new(),
        )
        .await;
        assert_eq!(count, 100);
        assert!(result.error.is_none());
    }

    #[tokio::test]
    async fn all_empty_pages_end_the_feed() {
        let (count, result) = run_canned(vec![Vec::new(), Vec::new()], 10, HashSet::new()).await;
        assert_eq!(count, 0);
        assert!(result.error.is_none());
    }

    #[tokio::test]
    async fn page_limit_marks_the_result_limited() {
        let (count, result) = run_canned(vec![page(0..50), page(50..100)], 1, HashSet::new()).await;
        assert_eq!(count, 50);
        assert!(result.limited);
    }

    #[tokio::test]
    async fn known_ids_are_not_emitted() {
        let known = HashSet::from(["1".to_string()]);
        let (count, _) = run_canned(vec![page(0..50)], 10, known).await;
        assert_eq!(count, 49);
    }

    #[test]
    fn free_price_and_publication_date_are_distinguished_from_bump_date() {
        let mut free = offer();
        free["title"] = Value::String("Красотка в добрые руки".into());
        free["category"] = serde_json::json!({"id": 65});
        free["created_time"] = Value::String("2026-12-10T10:00:00+05:00".into());
        free["pushup_time"] = Value::String("2026-12-16T12:00:00+05:00".into());
        free["last_refresh_time"] = Value::String("2026-12-16T12:00:00+05:00".into());
        free["params"] = serde_json::json!([
            {"key": "price", "value": {"value": 0, "type": "free", "currency": "KZT", "label": "Бесплатно"}},
            {"key": "cat_breed", "value": {"label": "Домашняя"}}
        ]);
        free["location"] = serde_json::json!({
            "city": {"name": "Алматы"},
            "district": {"name": "Бостандыкский район"}
        });
        let listing = offer_to_listing(&free, "кошки", true, chrono::Utc::now())
            .unwrap()
            .expect("free pet listing");
        assert_eq!(listing.price_type, crate::listing::PriceType::Free);
        assert_eq!(listing.price_kzt, Some(0));
        assert_eq!(listing.category_id, Some(65));
        assert_eq!(listing.district.as_deref(), Some("Бостандыкский район"));
        assert_eq!(
            listing.created_at.unwrap().to_rfc3339(),
            "2026-12-10T05:00:00+00:00"
        );
        assert_eq!(
            listing.bumped_at.unwrap().to_rfc3339(),
            "2026-12-16T07:00:00+00:00"
        );
        assert_eq!(
            listing.published_at.unwrap().to_rfc3339(),
            "2026-12-16T07:00:00+00:00",
            "goods freshness keeps using the last bump"
        );
    }

    #[test]
    fn pet_category_search_uses_category_only_and_city_id() {
        let config = crate::config::Config::pet_category_search(65, "Кошки");
        assert!(crate::categories::is_generic_query(&config.query, 65));
        assert_eq!(config.city_id, Some(1));
        assert_eq!(config.max_pages, 4);
        assert_eq!(config.max_navigations, 4);
        assert_eq!(config.mode, crate::config::SearchMode::PetAdoption);
        assert_eq!(config.category_id, Some(65));
    }

    type SeenPage = (Option<String>, Option<i64>, Option<i64>, usize);
    struct RecordingFetcher {
        seen: std::sync::Mutex<Vec<SeenPage>>,
    }

    impl PageFetcher for RecordingFetcher {
        fn fetch<'a>(
            &'a self,
            query: Option<&'a str>,
            category_id: Option<i64>,
            city_id: Option<i64>,
            offset: usize,
        ) -> Pin<Box<dyn Future<Output = PageOutcome> + Send + 'a>> {
            self.seen.lock().unwrap().push((
                query.map(str::to_string),
                category_id,
                city_id,
                offset,
            ));
            let mut pet = offer();
            pet["title"] = Value::String("Красотка в добрые руки".into());
            pet["params"] = serde_json::json!([
                {"key": "price", "value": {"value": 0, "type": "free", "currency": "KZT", "label": "Бесплатно"}}
            ]);
            pet["location"] = serde_json::json!({"city": {"name": "Алматы"}});
            Box::pin(async move {
                PageOutcome {
                    offers: vec![pet],
                    error: None,
                }
            })
        }
    }

    #[tokio::test]
    async fn free_cat_titles_need_no_cat_word_and_pass_city_id() {
        let fetcher = RecordingFetcher {
            seen: std::sync::Mutex::new(Vec::new()),
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let result = collect_with(
            &fetcher,
            crate::config::Config::pet_category_search(65, "Кошки"),
            CollectOptions {
                limit: None,
                known: HashSet::new(),
                check_known: true,
                market_mode: false,
                observation_sink: None,
                stop: CancellationToken::new(),
            },
            sender,
        )
        .await;
        let mut listings = Vec::new();
        while let Ok(collected) = receiver.try_recv() {
            listings.push(collected.listing);
        }
        assert_eq!(listings.len(), 1);
        assert_eq!(listings[0].title, "Красотка в добрые руки");
        assert_eq!(listings[0].price_type, crate::listing::PriceType::Free);
        let seen = fetcher.seen.lock().unwrap();
        assert!(!seen.is_empty());
        assert!(seen.iter().all(|(query, category, city, _)| {
            query.is_none() && *category == Some(65) && *city == Some(1)
        }));
        assert_eq!(result.error, None);
        assert!(result.pages <= 4);
    }

    #[test]
    fn rejects_foreign_currency_and_implausible_dates() {
        let mut usd = offer();
        usd["params"][0] = serde_json::json!({
            "key": "price",
            "value": {"value": 1000, "currency": "USD", "label": "1000 $"}
        });
        let listing = offer_to_listing(&usd, "thinkpad x1", false, chrono::Utc::now())
            .unwrap()
            .unwrap();
        assert_eq!(listing.price_kzt, None);

        let mut future = offer();
        let future_date = (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339();
        future["pushup_time"] = Value::String(future_date.clone());
        future["last_refresh_time"] = Value::String(future_date);
        let listing = offer_to_listing(&future, "thinkpad x1", false, chrono::Utc::now())
            .unwrap()
            .unwrap();
        assert_eq!(listing.published_at, None);
        assert!(sane_offer_date("not a date").is_none());
        assert!(sane_offer_date("1990-01-01T00:00:00+00:00").is_none());
    }

    #[tokio::test]
    async fn small_navigation_budget_limits_the_batch_instead_of_aborting() {
        let fetcher = CannedFetcher {
            pages: std::sync::Mutex::new(vec![page(0..50), page(50..100), page(100..150)]),
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let mut config = Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nmax_age_hours = 168\nrequest_delay_seconds = 0\n",
        )
        .unwrap();
        config.max_navigations = 2;
        let result = collect_with(
            &fetcher,
            config,
            CollectOptions {
                limit: None,
                known: HashSet::new(),
                check_known: false,
                market_mode: false,
                observation_sink: None,
                stop: CancellationToken::new(),
            },
            sender,
        )
        .await;
        let mut emitted = 0;
        while receiver.try_recv().is_ok() {
            emitted += 1;
        }
        assert_eq!(emitted, 100);
        assert_eq!(result.pages, 2);
        assert_eq!(result.offers, 100);
        assert!(result.limited);
    }

    #[test]
    fn skips_cards_that_do_not_match_the_query() {
        assert!(
            offer_to_listing(&offer(), "macbook", false, chrono::Utc::now())
                .unwrap()
                .is_none()
        );
        let mut broken = offer();
        broken["url"] = Value::String("https://example.org/d/x".into());
        assert!(offer_to_listing(&broken, "thinkpad x1", false, chrono::Utc::now()).is_err());
    }

    #[test]
    fn category_only_mode_keeps_unworded_titles() {
        let mut phone = offer();
        phone["title"] = Value::String("Samsung Galaxy S23".into());
        phone["category"] = serde_json::json!({"id": 85, "type": "electronics"});
        // Generic "телефон" query in the phones category: the title has no
        // "телефон" word, yet the listing belongs to the feed.
        assert!(
            offer_to_listing(&phone, "телефон", true, chrono::Utc::now())
                .unwrap()
                .is_some()
        );
        // The same title is rejected in plain query mode.
        assert!(
            offer_to_listing(&phone, "телефон", false, chrono::Utc::now())
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn two_newless_batches_stop_the_walk() {
        let pages: Vec<Vec<Value>> = (0..30)
            .map(|page_index| {
                (0..50)
                    .map(|index| {
                        let mut offer = api_offer(page_index * 50 + index);
                        offer["title"] = Value::String("MacBook Air".into());
                        offer
                    })
                    .collect()
            })
            .collect();
        let fetcher = CannedFetcher {
            pages: std::sync::Mutex::new(pages),
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let (sender, _receiver) = mpsc::unbounded_channel();
        let config = Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nmax_age_hours = 168\nrequest_delay_seconds = 0\nmax_pages = 30\n",
        )
        .unwrap();
        let result = collect_with(
            &fetcher,
            config,
            CollectOptions {
                limit: None,
                known: HashSet::new(),
                check_known: false,
                market_mode: false,
                observation_sink: None,
                stop: CancellationToken::new(),
            },
            sender,
        )
        .await;
        // Two prefetch batches of eight pages, not all twelve.
        assert!(result.limited);
        assert!(fetcher.calls.load(std::sync::atomic::Ordering::SeqCst) <= 16);
    }

    #[tokio::test]
    async fn check_known_emits_known_cards_but_early_stop_counts_fresh_only() {
        // 20 full pages, every id known to the watcher.
        let pages: Vec<Vec<Value>> = (0..20)
            .map(|page_index| page(page_index * 50..(page_index + 1) * 50))
            .collect();
        let known: HashSet<String> = (0..1000).map(|index| index.to_string()).collect();
        let fetcher = CannedFetcher {
            pages: std::sync::Mutex::new(pages),
            calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let config = Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nmax_age_hours = 168\nrequest_delay_seconds = 0\nmax_pages = 20\n",
        )
        .unwrap();
        let result = collect_with(
            &fetcher,
            config,
            CollectOptions {
                limit: None,
                known,
                check_known: true,
                market_mode: false,
                observation_sink: None,
                stop: CancellationToken::new(),
            },
            sender,
        )
        .await;
        let mut emitted = 0;
        while receiver.try_recv().is_ok() {
            emitted += 1;
        }
        // Two batches were walked (so known cards could be checked for
        // changes), then the walk stopped despite 4 pages remaining.
        assert!(result.limited);
        assert_eq!(emitted, 16 * 50);
        assert_eq!(fetcher.calls.load(std::sync::atomic::Ordering::SeqCst), 16);
    }
}
