//! Listing model, validation and local filtering.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::config::Config;

static ID_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"-ID([A-Za-z0-9]+)\.html$").expect("valid regex"));
static PRICE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)([\d\s\u{a0}\u{202f}]+)\s*(?:тг\.?|₸)").expect("valid regex"));
static WORD_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\W_]+").expect("valid regex"));
static TODAY_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(сегодня|вчера)\s+в\s+(\d{1,2}):(\d{2})").expect("valid regex"));
static DAY_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(\d{1,2})\s+([а-яё]+)\s+(\d{4})").expect("valid regex"));
static CONTACT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"https?://\S+|www\.\S+|[\w.+-]+@[\w.-]+\.[a-zA-Z]{2,}").expect("valid regex")
});
static PHONE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?P<pre>^|[^\w])(?P<phone>\+?\d[\d ()-]{7,}\d)(?P<post>[^\w]|$)")
        .expect("valid regex")
});

/// Kazakhstan has no daylight saving time; OLX prints local time as UTC+5.
pub const OLX_OFFSET_SECONDS: i32 = 5 * 3600;

fn olx_offset() -> FixedOffset {
    FixedOffset::east_opt(OLX_OFFSET_SECONDS).expect("UTC+5 is a valid offset")
}

/// Extracts the stable OLX advertisement id from a listing URL path.
pub fn olx_id(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    ID_RE
        .captures(parsed.path())
        .map(|captures| captures[1].to_string())
}

/// A normalized OLX advertisement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub price_kzt: Option<i64>,
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub attributes: BTreeMap<String, Value>,
    #[serde(default)]
    pub image_url: Option<String>,
    /// Up to three photo URLs; the first one mirrors `image_url`. Used to
    /// let the model identify the item and model from pictures.
    #[serde(default)]
    pub photos: Vec<String>,
    /// OLX category id of the offer, when the API reported one.
    #[serde(default)]
    pub category_id: Option<i64>,
}

impl Listing {
    /// Builds a validated listing from an untrusted JSON object.
    ///
    /// Unknown fields are ignored, matching the original `extra="ignore"` model.
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let object = value.as_object().ok_or("ожидается объект объявления")?;
        let url = canonical_url(
            object
                .get("url")
                .and_then(Value::as_str)
                .ok_or("url обязателен")?,
        )?;
        let title = object
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .ok_or("title обязателен")?;
        if title.chars().count() > 500 {
            return Err("title длиннее 500 символов".into());
        }
        let price_kzt = match object.get("price_kzt") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_i64() {
                Some(price) if price > 0 => Some(price),
                _ => return Err("price_kzt должен быть положительным целым".into()),
            },
        };
        let city = object
            .get("city")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|city| !city.is_empty())
            .map(str::to_string);
        let published_at = match object.get("published_at") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let text = value
                    .as_str()
                    .ok_or("published_at должен быть строкой ISO 8601")?;
                Some(parse_rfc3339(text)?)
            }
        };
        let description = object
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if description.chars().count() > 20_000 {
            return Err("description длиннее 20000 символов".into());
        }
        let attributes = match object.get("attributes") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Object(map)) => {
                let mut attributes = BTreeMap::new();
                for (key, value) in map {
                    match value {
                        Value::String(_) | Value::Number(_) | Value::Bool(_) | Value::Null => {
                            attributes.insert(key.clone(), value.clone());
                        }
                        _ => return Err(format!("attributes.{key}: недопустимый тип")),
                    }
                }
                attributes
            }
            Some(_) => return Err("attributes должен быть объектом".into()),
        };
        let image_url = match object.get("image_url") {
            None | Some(Value::Null) => None,
            Some(value) => {
                canonical_image_url(value.as_str().ok_or("image_url должен быть строкой")?)
            }
        };
        let mut photos: Vec<String> = match object.get("photos") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(canonical_image_url)
                .take(3)
                .collect(),
            Some(_) => return Err("photos должен быть массивом строк".into()),
        };
        if photos.is_empty()
            && let Some(url) = &image_url
        {
            photos.push(url.clone());
        }
        let category_id = match object.get("category_id") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_i64() {
                Some(id) if id > 0 => Some(id),
                _ => return Err("category_id должен быть положительным целым".into()),
            },
        };
        Ok(Self {
            url,
            title: title.to_string(),
            price_kzt,
            city,
            published_at,
            description,
            attributes,
            image_url,
            photos,
            category_id,
        })
    }
}

/// Validates and canonicalizes a public OLX listing link.
pub fn canonical_url(value: &str) -> Result<String, String> {
    let parsed = Url::parse(value.trim()).map_err(|_| "некорректная ссылка на объявление")?;
    if parsed.scheme() != "https" {
        return Err("требуется ссылка HTTPS на OLX.kz".into());
    }
    if !matches!(parsed.host_str(), Some("olx.kz") | Some("www.olx.kz")) {
        return Err("требуется ссылка HTTPS на OLX.kz".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("некорректная ссылка на объявление".into());
    }
    if parsed.path().is_empty() || parsed.path() == "/" {
        return Err("некорректная ссылка на объявление".into());
    }
    Ok(format!("https://www.olx.kz{}", parsed.path()))
}

fn canonical_image_url(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let parsed = Url::parse(value).ok()?;
    let host = parsed.host_str()?;
    if parsed.scheme() != "https" {
        return None;
    }
    if !(host == "olxcdn.com" || host.ends_with(".olxcdn.com")) {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    if parsed.port().is_some() && parsed.port() != Some(443) {
        return None;
    }
    Some(value.to_string())
}

/// Parses an RFC 3339 timestamp and requires an explicit timezone.
pub fn parse_rfc3339(text: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(text.trim())
        .map(|date| date.with_timezone(&Utc))
        .map_err(|_| "дата должна содержать часовой пояс".into())
}

/// Reads a JSON array of listings, returning valid unique items and an error count.
pub fn read_listings(path: &Path) -> Result<(Vec<Listing>, usize), String> {
    let metadata = std::fs::metadata(path).map_err(|error| error.to_string())?;
    if metadata.len() > 2 * 1024 * 1024 {
        return Err("Файл больше 2 МиБ".into());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let data: Value =
        serde_json::from_str(text).map_err(|error| format!("Некорректный JSON: {error}"))?;
    let items = data.as_array().ok_or("Ожидается JSON-массив объявлений")?;
    if items.len() > 50 {
        return Err("Ожидается JSON-массив не более чем из 50 объявлений".into());
    }
    let mut result = Vec::new();
    let mut errors = 0;
    let mut seen = HashSet::new();
    for item in items {
        match Listing::from_value(item) {
            Ok(listing) => {
                let identity = olx_id(&listing.url).unwrap_or_else(|| listing.url.clone());
                if seen.insert(identity) {
                    result.push(listing);
                }
            }
            Err(_) => errors += 1,
        }
    }
    Ok((result, errors))
}

/// Why a listing was skipped, or `None` when it passes every local filter.
pub fn filter_reason(
    listing: &Listing,
    config: &Config,
    now: DateTime<Utc>,
    since: Option<DateTime<Utc>>,
    allow_unknown: bool,
) -> Option<&'static str> {
    if let Some(price) = listing.price_kzt {
        if config.max_price_kzt.is_some_and(|max| price > max) {
            return Some("price_above_limit");
        }
        if config.min_price_kzt.is_some_and(|min| price < min) {
            return Some("price_below_limit");
        }
    }
    if let Some(city) = &listing.city
        && city.to_lowercase() != config.city.to_lowercase()
    {
        return Some("wrong_city");
    }
    if let Some(published) = listing.published_at {
        let earliest = since.unwrap_or(now) - Duration::hours(i64::from(config.max_age_hours));
        if published < earliest || published > now {
            return Some("outside_age_window");
        }
    }
    if allow_unknown {
        return None;
    }
    if listing.price_kzt.is_none() {
        return Some("unknown_price");
    }
    if listing.city.is_none() {
        return Some("unknown_city");
    }
    if listing.published_at.is_none() {
        return Some("unknown_date");
    }
    None
}

/// Markers of damaged, broken or bait listings that must not shape the
/// market median. Negations such as "без дефектов" are not flagged.
const MARKET_EXCLUSIONS: &[&str] = &[
    "не работает",
    "сломан",
    "на запчаст",
    "донор",
    "брак",
    "дефект",
    "разбит",
    "битый",
    "не включа",
    "неисправ",
    "после ремонта",
    "требует ремонта",
    "восстановлен",
    "уценк",
    "реальная цена",
    "реальную цену",
    "реальные цены",
];

fn is_negated(lowered: &str, index: usize) -> bool {
    // Stay on char boundaries: Cyrillic is two bytes per char.
    let start = lowered[..index]
        .char_indices()
        .rev()
        .take(10)
        .last()
        .map(|(offset, _)| offset)
        .unwrap_or(0);
    let prefix = &lowered[start..index];
    prefix.contains("без ") || prefix.contains("не имеет")
}

/// Returns the first exclusion marker found in a listing text.
pub fn market_exclusion(text: &str) -> Option<&'static str> {
    let lowered = text.to_lowercase();
    MARKET_EXCLUSIONS.iter().copied().find(|marker| {
        lowered
            .match_indices(marker)
            .any(|(index, _)| !is_negated(&lowered, index))
    })
}
/// Replaces links, e-mail addresses and phone numbers with a neutral marker.
pub fn redact(text: &str) -> String {
    let text = CONTACT_RE.replace_all(text, "[контакт]");
    PHONE_RE
        .replace_all(&text, "${pre}[контакт]${post}")
        .into_owned()
}

/// Parses a human-readable OLX date such as `вчера в 22:10`.
pub fn parse_date(text: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let local = now.with_timezone(&olx_offset());
    let text = text.to_lowercase();
    if let Some(captures) = TODAY_RE.captures(&text) {
        let days_back = i64::from(&captures[1] == "вчера");
        let hour: u32 = captures[2].parse().ok()?;
        let minute: u32 = captures[3].parse().ok()?;
        let day = local.date_naive() - Duration::days(days_back);
        return olx_offset()
            .with_ymd_and_hms(day.year(), day.month(), day.day(), hour, minute, 0)
            .single()
            .map(|date| date.with_timezone(&Utc));
    }
    if let Some(captures) = DAY_RE.captures(&text) {
        let day: u32 = captures[1].parse().ok()?;
        let month = month_number(&captures[2])?;
        let year: i32 = captures[3].parse().ok()?;
        let date = NaiveDate::from_ymd_opt(year, month, day)?;
        return olx_offset()
            .with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
            .single()
            .map(|date| date.with_timezone(&Utc));
    }
    None
}

fn month_number(name: &str) -> Option<u32> {
    Some(match name {
        "января" => 1,
        "февраля" => 2,
        "марта" => 3,
        "апреля" => 4,
        "мая" => 5,
        "июня" => 6,
        "июля" => 7,
        "августа" => 8,
        "сентября" => 9,
        "октября" => 10,
        "ноября" => 11,
        "декабря" => 12,
        _ => return None,
    })
}

/// Extracts a positive tenge amount from OLX price text.
pub fn parse_price(text: &str) -> Option<i64> {
    let captures = PRICE_RE.captures(text)?;
    let digits: String = captures[1].chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<i64>().ok().filter(|price| *price > 0)
}

/// Lowercase word tokens of a text (letters and digits, no underscores).
pub fn query_tokens(text: &str) -> Vec<String> {
    WORD_RE
        .find_iter(&text.to_lowercase())
        .map(|word| word.as_str().to_string())
        .collect()
}

/// Curated synonym groups: a query for one word should also find listings
/// that use another word for the same kind of item ("телефон" finds
/// "смартфон" and "iPhone"). Precision is left to the model stage.
const SYNONYM_GROUPS: &[&[&str]] = &[
    &["телефон", "смартфон", "айфон", "iphone"],
    &["ноутбук", "ноут", "лэптоп", "laptop", "макбук", "macbook"],
    &["авто", "автомобиль", "машина", "car"],
    &["телевизор", "телик", "tv"],
    &["велосипед", "байк", "bicycle"],
    &["наушники", "earbuds", "headphones"],
];

fn stem_match(left: &str, right: &str) -> bool {
    let shortest = left.chars().count().min(right.chars().count());
    shortest >= 4 && (left.starts_with(right) || right.starts_with(left))
}

fn synonym_group(token: &str) -> Option<usize> {
    // Word forms count too: "смартфоны" belongs to the "смартфон" group.
    SYNONYM_GROUPS.iter().position(|group| {
        group
            .iter()
            .any(|member| *member == token || stem_match(member, token))
    })
}

/// True when two tokens denote the same word for search purposes: equal,
/// in one synonym group, or sharing a stem of at least four characters
/// ("телефон" vs "телефоны", "ноутбук" vs "ноутбуки").
pub fn tokens_match(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    if let (Some(a), Some(b)) = (synonym_group(left), synonym_group(right))
        && a == b
    {
        return true;
    }
    stem_match(left, right)
}

/// True when every query word matches one of the title words, with stem
/// and synonym expansion (see [`tokens_match`]).
pub fn matches_query(title: &str, query: &str) -> bool {
    let words = query_tokens(query);
    if words.is_empty() {
        return false;
    }
    let title_words = query_tokens(title);
    words.iter().all(|word| {
        title_words
            .iter()
            .any(|candidate| tokens_match(word, candidate))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 6, 8, 0, 0).unwrap()
    }

    #[test]
    fn parses_relative_and_absolute_dates() {
        assert_eq!(
            parse_date("Сегодня в 12:30", now()),
            Some(Utc.with_ymd_and_hms(2026, 12, 6, 7, 30, 0).unwrap())
        );
        assert_eq!(
            parse_date("Опубликовано вчера в 22:10", now()),
            Some(Utc.with_ymd_and_hms(2026, 12, 5, 17, 10, 0).unwrap())
        );
        assert_eq!(
            parse_date("04 декабря 2026 г.", now()),
            Some(Utc.with_ymd_and_hms(2026, 12, 3, 19, 0, 0).unwrap())
        );
        assert_eq!(parse_date("неизвестно", now()), None);
    }

    #[test]
    fn parses_prices() {
        assert_eq!(parse_price("170 000 тг. Договорная"), Some(170_000));
        assert_eq!(parse_price("12 500 ₸"), Some(12_500));
        assert_eq!(parse_price("Бесплатно"), None);
    }

    #[test]
    fn query_words_must_all_match() {
        assert!(matches_query("Lenovo ThinkPad T14 Gen 2", "thinkpad t14"));
        assert!(!matches_query("Lenovo ThinkPad T460", "thinkpad t14"));
    }

    #[test]
    fn query_matching_expands_stems_and_synonyms() {
        // Word forms share a stem.
        assert!(matches_query("Телефоны б/у в хорошем состоянии", "телефон"));
        assert!(matches_query("Ноутбуки Lenovo", "ноутбук"));
        // Synonyms: a "телефон" query finds smartphone and iPhone titles.
        assert!(matches_query("Samsung Galaxy S23 смартфон", "телефон"));
        assert!(matches_query("iPhone 13, 128 ГБ", "телефон"));
        assert!(matches_query("Айфон 12 Продам", "iphone"));
        assert!(matches_query("MacBook Air M2", "ноутбук"));
        // Specific tokens still have to match.
        assert!(!matches_query("iPhone 12", "iphone 13"));
        assert!(!matches_query("Смартфон Samsung", "ноутбук"));
    }

    #[test]
    fn listing_keeps_photos_and_category() {
        let listing = Listing::from_value(&serde_json::json!({
            "url": "https://www.olx.kz/d/obyavlenie/x-ID9.html",
            "title": "Телефон",
            "image_url": "https://frankfurt.apollo.olxcdn.com/v1/files/a/image;s=1000x750",
            "photos": [
                "https://frankfurt.apollo.olxcdn.com/v1/files/a/image;s=1000x750",
                "https://frankfurt.apollo.olxcdn.com/v1/files/b/image;s=1000x750",
                "https://frankfurt.apollo.olxcdn.com/v1/files/c/image;s=1000x750",
                "https://frankfurt.apollo.olxcdn.com/v1/files/d/image;s=1000x750",
                "https://evil.example/x.jpg"
            ],
            "category_id": 85
        }))
        .unwrap();
        assert_eq!(listing.photos.len(), 3);
        assert_eq!(listing.category_id, Some(85));
        let legacy = Listing::from_value(&serde_json::json!({
            "url": "https://www.olx.kz/d/obyavlenie/x-ID9.html",
            "title": "Телефон",
            "image_url": "https://frankfurt.apollo.olxcdn.com/v1/files/a/image;s=1000x750"
        }))
        .unwrap();
        assert_eq!(legacy.photos.len(), 1);
        assert_eq!(legacy.category_id, None);
    }

    #[test]
    fn extracts_olx_id_from_path() {
        assert_eq!(
            olx_id("https://www.olx.kz/d/obyavlenie/example-IDabc123.html"),
            Some("abc123".into())
        );
        assert_eq!(olx_id("https://www.olx.kz/d/obyavlenie/example.html"), None);
    }

    #[test]
    fn canonicalizes_urls_and_rejects_foreign_hosts() {
        assert_eq!(
            canonical_url("https://olx.kz/d/obyavlenie/x-ID1.html?tracking=1#frag").unwrap(),
            "https://www.olx.kz/d/obyavlenie/x-ID1.html"
        );
        assert!(canonical_url("http://www.olx.kz/d/x").is_err());
        assert!(canonical_url("https://example.org/d/x").is_err());
    }

    #[test]
    fn flags_damaged_and_bait_listings() {
        assert!(market_exclusion("Ноутбук не работает, на запчасти").is_some());
        assert!(market_exclusion("Срочно! Реальная цена, торг").is_some());
        assert_eq!(
            market_exclusion("Отличный ноутбук, без дефектов и царапин"),
            None
        );
        assert_eq!(market_exclusion("Lenovo ThinkPad, состояние хорошее"), None);
    }
    #[test]
    fn redacts_contacts() {
        let text = redact("Звоните +7 777 123 45 67, почта seller@example.com или https://t.me/x");
        assert!(!text.contains("777 123"));
        assert!(!text.contains("seller@example.com"));
        assert!(!text.contains("t.me"));
        assert_eq!(text, "Звоните [контакт], почта [контакт] или [контакт]");
    }

    #[test]
    fn filters_by_price_city_and_age() {
        let mut config = Config::from_toml(
            "query = \"ThinkPad\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nmax_age_hours = 72\n",
        )
        .unwrap();
        config.validate().unwrap();
        let listing = Listing {
            url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
            title: "ThinkPad".into(),
            price_kzt: Some(150_000),
            city: Some("Алматы".into()),
            published_at: Some(now() - Duration::hours(1)),
            ..Default::default()
        };
        assert_eq!(filter_reason(&listing, &config, now(), None, false), None);
        let expensive = Listing {
            price_kzt: Some(250_000),
            ..listing.clone()
        };
        assert_eq!(
            filter_reason(&expensive, &config, now(), None, false),
            Some("price_above_limit")
        );
        let mut ranged = config.clone();
        ranged.min_price_kzt = Some(160_000);
        assert_eq!(
            filter_reason(&listing, &ranged, now(), None, false),
            Some("price_below_limit")
        );
        let mut unbounded = config.clone();
        unbounded.max_price_kzt = None;
        assert_eq!(
            filter_reason(&expensive, &unbounded, now(), None, false),
            None
        );
        let foreign = Listing {
            city: Some("Астана".into()),
            ..listing.clone()
        };
        assert_eq!(
            filter_reason(&foreign, &config, now(), None, false),
            Some("wrong_city")
        );
        let stale = Listing {
            published_at: Some(now() - Duration::hours(100)),
            ..listing.clone()
        };
        assert_eq!(
            filter_reason(&stale, &config, now(), None, false),
            Some("outside_age_window")
        );
        let unknown = Listing {
            price_kzt: None,
            ..listing
        };
        assert_eq!(
            filter_reason(&unknown, &config, now(), None, false),
            Some("unknown_price")
        );
        assert_eq!(filter_reason(&unknown, &config, now(), None, true), None);
    }

    #[test]
    fn validates_import_objects() {
        let value = serde_json::json!({
            "url": "https://www.olx.kz/d/obyavlenie/x-ID9.html",
            "title": "  ThinkPad  ",
            "price_kzt": 1000,
            "published_at": "2026-12-01T10:00:00+05:00",
            "attributes": {"ram_gb": 16, "seller": "private", "ok": true},
            "unknown_field": "ignored"
        });
        let listing = Listing::from_value(&value).unwrap();
        assert_eq!(listing.title, "ThinkPad");
        assert_eq!(listing.city, None);
        assert_eq!(listing.attributes.len(), 3);
        assert!(
            Listing::from_value(&serde_json::json!({"url": "https://example.org/x", "title": "x"}))
                .is_err()
        );
        assert!(
            Listing::from_value(
                &serde_json::json!({"url": "https://www.olx.kz/d/x", "title": "x", "price_kzt": 0})
            )
            .is_err()
        );
        assert!(Listing::from_value(&serde_json::json!({"url": "https://www.olx.kz/d/x", "title": "x", "published_at": "2026-12-01T10:00:00"})).is_err());
    }
}
