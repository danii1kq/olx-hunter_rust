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
static GPU_MODEL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:rtx|gtx|rx)\s*[-]?\s*\d{3,4}\b").expect("valid regex"));
static GPU_MULTI_ITEMS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:^|\s)(?:2|3|4|5|6)\s*(?:шт\.?|штук[аи]?|видеокарт[аы]?|карт[аы]?)\b|цена\s+за\s+(?:две|три|несколько)|оптом|\bлот\b",
    )
    .expect("valid regex")
});
static PRICE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)([\d\s\u{a0}\u{202f}]+)\s*(?:тг\.?|₸)").expect("valid regex"));
static WORD_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\W_]+").expect("valid regex"));
static TODAY_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(сегодня|вчера)\s+в\s+(\d{1,2}):(\d{2})").expect("valid regex"));
static DAY_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(\d{1,2})\s+([а-яё]+)(?:\s+(\d{4}))?").expect("valid regex"));
static DMY_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d{1,2})\.(\d{1,2})(?:\.(\d{2,4}))?").expect("valid regex"));
static ISO_DATE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d{4})-(\d{2})-(\d{2})").expect("valid regex"));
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

/// How the OLX price is expressed. Goods search keeps using `price_kzt`;
/// pet adoption additionally distinguishes free, fixed, negotiable and
/// exchange offers without treating an unknown price as free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceType {
    Free,
    Fixed,
    Negotiable,
    Exchange,
    #[default]
    Unknown,
}

impl PriceType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Fixed => "fixed",
            Self::Negotiable => "negotiable",
            Self::Exchange => "exchange",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_lowercase().as_str() {
            "free" | "бесплатно" => Some(Self::Free),
            "fixed" | "price" | "фиксированная" => Some(Self::Fixed),
            "negotiable" | "arranged" | "договорная" | "торг" => {
                Some(Self::Negotiable)
            }
            "exchange" | "обмен" => Some(Self::Exchange),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// A normalized OLX advertisement.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub price_kzt: Option<i64>,
    #[serde(default)]
    pub price_type: PriceType,
    #[serde(default)]
    pub city: Option<String>,
    /// OLX district/city area when the feed reports one.
    #[serde(default)]
    pub district: Option<String>,
    #[serde(default)]
    pub published_at: Option<DateTime<Utc>>,
    /// True publication time (`created_time` on OLX).
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    /// Last bump time (`pushup_time`/`last_refresh_time` on OLX).
    #[serde(default)]
    pub bumped_at: Option<DateTime<Utc>>,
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
    /// OLX seller/shop id when the feed exposes one. Used to limit the
    /// influence of a single seller on the market sample.
    #[serde(default)]
    pub seller_id: Option<String>,
    /// Stored market-cleaning decision from older snapshots. `Some(false)`
    /// must stay ineligible even when the original description is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_eligible: Option<bool>,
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
        let price_type = match object.get("price_type") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let text = value.as_str().ok_or("price_type должен быть строкой")?;
                Some(PriceType::parse(text).ok_or(
                    "price_type должен быть free, fixed, negotiable, exchange или unknown",
                )?)
            }
        };
        let price_kzt = match object.get("price_kzt") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_i64() {
                Some(0) if price_type == Some(PriceType::Free) => Some(0),
                Some(price) if price > 0 => Some(price),
                _ => return Err("price_kzt должен быть положительным целым".into()),
            },
        };
        let price_type = price_type.unwrap_or(if price_kzt.is_some_and(|price| price > 0) {
            PriceType::Fixed
        } else {
            PriceType::Unknown
        });
        let city = object
            .get("city")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|city| !city.is_empty())
            .map(str::to_string);
        let district = object
            .get("district")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|district| !district.is_empty())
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
        let created_at = match object.get("created_at") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let text = value
                    .as_str()
                    .ok_or("created_at должен быть строкой ISO 8601")?;
                Some(parse_rfc3339(text)?)
            }
        };
        let bumped_at = match object.get("bumped_at") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let text = value
                    .as_str()
                    .ok_or("bumped_at должен быть строкой ISO 8601")?;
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
        let seller_id = object
            .get("seller_id")
            .or_else(|| object.get("user_id"))
            .and_then(|value| match value {
                Value::String(text) if !text.trim().is_empty() => Some(text.trim().to_string()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .or_else(|| {
                ["user", "shop", "seller"].iter().find_map(|key| {
                    object
                        .get(*key)
                        .and_then(Value::as_object)
                        .and_then(|nested| nested.get("id"))
                        .and_then(|value| match value {
                            Value::String(text) if !text.trim().is_empty() => {
                                Some(text.trim().to_string())
                            }
                            Value::Number(number) => Some(number.to_string()),
                            _ => None,
                        })
                })
            });
        let market_eligible = object.get("market_eligible").and_then(Value::as_bool);
        Ok(Self {
            url,
            title: title.to_string(),
            price_kzt,
            price_type,
            city,
            district,
            published_at,
            created_at,
            bumped_at,
            description,
            attributes,
            image_url,
            photos,
            category_id,
            seller_id,
            market_eligible,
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

/// Titles that describe accessories, spare parts or repair services rather
/// than the item itself. Filtered before any model call unless the query
/// itself mentions the same thing ("чехол", "экран", "ремонт").
const ACCESSORY_MARKERS: &[&str] = &[
    "аксессуар",
    "запчаст",
    "чехол",
    "защитное стекло",
    "стекло защит",
    "плёнка",
    "пленка",
    "зарядное устройство",
    "кабель",
    "переходник",
    "аккумулятор для",
    "батарея для",
    "дисплей на ",
    "экран на ",
    "дисплей для ",
    "экран для ",
    "корпус для",
    "крышка для",
    "модуль камеры",
    "ремонт",
    "разборка",
];

/// True when the user's query explicitly asks for the same kind of thing
/// as the marker ("чехол", "аккумулятор", "не работает"), so the filter
/// must not hide it.
/// Context markers showing an accessory/repair word is a bonus or extra
/// rather than the item itself ("iPhone 15 + чехол в подарок").
const BONUS_MARKERS: &[&str] = &["в подарок", "подарок", "в комплекте", "комплект", "бонус"];

fn context_window(
    lowered: &str,
    index: usize,
    end: usize,
    before: usize,
    after: usize,
) -> (&str, &str) {
    let start = lowered[..index]
        .char_indices()
        .rev()
        .take(before)
        .last()
        .map(|(offset, _)| offset)
        .unwrap_or(0);
    let stop = lowered[end..]
        .char_indices()
        .take(after)
        .last()
        .map(|(offset, character)| end + offset + character.len_utf8())
        .unwrap_or(lowered.len());
    (&lowered[start..index], &lowered[end..stop])
}

fn is_negated(lowered: &str, index: usize, end: usize) -> bool {
    let (prefix, suffix) = context_window(lowered, index, end, 24, 24);
    const PREFIX_NEGATIONS: &[&str] = &["без ", "не ", "не имеет ", "нет "];
    const SUFFIX_NEGATIONS: &[&str] = &[
        " не требуется",
        " не нужен",
        " не нужна",
        " не было",
        " отсутствует",
    ];
    PREFIX_NEGATIONS
        .iter()
        .any(|marker| prefix.contains(marker))
        || SUFFIX_NEGATIONS
            .iter()
            .any(|marker| suffix.contains(marker))
}

fn is_bonus_context(lowered: &str, index: usize, end: usize) -> bool {
    let (prefix, suffix) = context_window(lowered, index, end, 28, 28);
    let context = format!("{prefix}|{suffix}");
    BONUS_MARKERS.iter().any(|marker| context.contains(marker))
        || prefix.trim_end().ends_with('+')
        || suffix.trim_start().starts_with('+')
}

fn has_unwanted_accessory(title_lower: &str, query_lower: &str) -> bool {
    for marker in ACCESSORY_MARKERS {
        for (index, matched) in title_lower.match_indices(marker) {
            let end = index + matched.len();
            if is_negated(title_lower, index, end) || is_bonus_context(title_lower, index, end) {
                continue;
            }
            if !query_mentions(query_lower, marker) {
                return true;
            }
        }
    }
    false
}

/// Checks a configured keyword against a listing text. Numeric tokens match
/// at token boundaries ("128" matches "128GB" and "12/128" but not "1280"),
/// and common unit spellings ("ГБ"/"GB") are treated as equal.
fn keyword_matches(haystack_lower: &str, keyword: &str) -> bool {
    let keyword = keyword.trim().to_lowercase().replace('ё', "е");
    if keyword.is_empty() {
        return true;
    }
    let normalize_unit = |token: String| -> String {
        match token.as_str() {
            "gb" | "гб" => "gb".into(),
            "tb" | "тб" => "tb".into(),
            "mb" | "мб" => "mb".into(),
            "mm" | "мм" => "mm".into(),
            "inch" | "дюйм" | "дюйма" | "дюймов" => "inch".into(),
            _ => token,
        }
    };
    let keyword_tokens: Vec<String> = search_tokens(&keyword)
        .into_iter()
        .map(normalize_unit)
        .collect();
    if keyword_tokens.is_empty() {
        return haystack_lower.contains(&keyword);
    }
    let haystack = haystack_lower.replace('ё', "е");
    let haystack_tokens: Vec<String> = search_tokens(&haystack)
        .into_iter()
        .map(normalize_unit)
        .collect();
    if keyword_tokens.len() == 2
        && keyword_tokens[0].chars().all(|c| c.is_ascii_digit())
        && matches!(keyword_tokens[1].as_str(), "gb" | "tb" | "mb")
    {
        return haystack_tokens
            .iter()
            .any(|token| token == &keyword_tokens[0]);
    }
    keyword_tokens.iter().all(|wanted| {
        haystack_tokens
            .iter()
            .any(|candidate| tokens_match(wanted, candidate))
    })
}

fn query_mentions(query_lower: &str, marker: &str) -> bool {
    if query_lower.contains(marker) {
        return true;
    }
    let root = |word: &str| -> Option<String> {
        let chars: Vec<char> = word.chars().collect();
        if chars.len() < 4 {
            return None;
        }
        let root_len = chars.len().saturating_sub(2).max(3).min(chars.len());
        Some(chars.into_iter().take(root_len).collect())
    };
    if marker
        .split_whitespace()
        .filter_map(root)
        .any(|part| query_lower.contains(&part))
    {
        return true;
    }
    // Common synonym pairs so "экран" lets through "дисплей на ..." titles.
    let synonyms: &[&str] = if marker.contains("экран") || marker.contains("дисплей") {
        &["экран", "дисплей", "монитор"]
    } else if marker.contains("стекл")
        || marker.contains("защит")
        || marker.contains("лёнк")
        || marker.contains("ленк")
    {
        &["стекло", "защит", "плёнка", "пленка"]
    } else if marker.contains("заряд") || marker.contains("кабел") {
        &["заряд", "кабель", "адаптер", "провод"]
    } else {
        &[]
    };
    synonyms
        .iter()
        .filter_map(|word| root(word))
        .any(|part| query_lower.contains(&part))
}

fn condition_matches(listing: &Listing, wanted: &str) -> bool {
    let Some(state) = listing
        .attributes
        .get("state")
        .and_then(Value::as_str)
        .map(str::to_lowercase)
    else {
        return false;
    };
    match wanted {
        "new" => state.contains("нов") || state.contains("new"),
        "used" => {
            state.contains("б/у")
                || state.contains("бу")
                || state.contains("б у")
                || state.contains("used")
                || state.contains("подерж")
        }
        _ => false,
    }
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
    let haystack = format!("{} {}", listing.title, listing.description).to_lowercase();
    if config
        .required_keywords
        .iter()
        .any(|keyword| !keyword_matches(&haystack, keyword))
    {
        return Some("missing_required_keyword");
    }
    if config.excluded_keywords.iter().any(|keyword| {
        !keyword.trim().is_empty() && haystack.contains(&keyword.trim().to_lowercase())
    }) {
        return Some("excluded_keyword");
    }
    if let Some(wanted) = config.condition.as_deref()
        && !condition_matches(listing, wanted)
    {
        return Some("wrong_condition");
    }
    let query_lower = config.query.to_lowercase();
    let title_lower = listing.title.to_lowercase();
    if has_unwanted_accessory(&title_lower, &query_lower) {
        return Some("accessory_or_parts");
    }
    if let Some(marker) = market_exclusion(&format!(
        "{title_lower} {}",
        listing.description.to_lowercase()
    )) && !query_mentions(&query_lower, marker)
    {
        return Some("bait_or_broken");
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

/// Account-lock markers: a locked iPhone is not a usable phone and must not
/// shape the market median. Negations such as "без iCloud" or
/// "iCloud отключен" describe an unlocked device and are allowed.
const ACCOUNT_LOCK_PHRASES: &[&str] = &[
    "activation lock",
    "icloud lock",
    "icloud заблокирован",
    "заблокирован icloud",
    "заблокирован по icloud",
    "привязан к icloud",
    "не отвязан от icloud",
    "icloud не отвязан",
    "не снят с icloud",
    "icloud не снят",
    "icloud пароль",
    "пароль icloud",
];

const ACCOUNT_LOCK_GENERIC: &[&str] = &[
    "заблокирован",
    "заблокированн",
    "блокировк",
    "не активирован",
    "не разблокирован",
    "passcode",
    "код доступа",
    "пароль на вход",
    "забыт пароль",
    "забыли пароль",
];

fn unnegated_lock_phrase(lowered: &str, marker: &str) -> bool {
    lowered.match_indices(marker).any(|(index, matched)| {
        let end = index + matched.len();
        if is_negated(lowered, index, end) {
            return false;
        }
        let (prefix, suffix) = context_window(lowered, index, end, 24, 24);
        // "не снят с iCloud" is still locked, while "снят с iCloud" is not.
        const DOUBLE_NEGATIONS: &[&str] = &["не снят", "не отвязан", "не отключ", "не удал"];
        if DOUBLE_NEGATIONS
            .iter()
            .any(|double| prefix.contains(double) || suffix.contains(double))
        {
            return true;
        }
        let negated_prefix = ["без ", "снят", "отвязан", "отключ", "удал", "разблок"]
            .iter()
            .any(|negation| prefix.contains(negation));
        let negated_suffix = [" снят", " отключ", " отвязан", " удал", " разблок", " нет"]
            .iter()
            .any(|negation| suffix.contains(negation));
        !(negated_prefix || negated_suffix)
    })
}

fn unnegated_icloud_word(lowered: &str) -> bool {
    for marker in ["icloud", "айклауд"] {
        for (index, matched) in lowered.match_indices(marker) {
            let end = index + matched.len();
            let (prefix, suffix) = context_window(lowered, index, end, 32, 32);
            const DOUBLE_NEGATIONS: &[&str] = &["не снят", "не отвязан", "не отключ", "не удал"];
            if DOUBLE_NEGATIONS
                .iter()
                .any(|double| prefix.contains(double) || suffix.contains(double))
            {
                return true;
            }
            const REMOVED_PREFIX: &[&str] = &[
                "без ",
                "нет ",
                "снят",
                "отвязан",
                "отключ",
                "удал",
                "не привязан",
            ];
            const REMOVED_SUFFIX: &[&str] = &[
                " снят",
                " отключ",
                " отвязан",
                " удал",
                " не привязан",
                " разблок",
                " нет",
            ];
            if REMOVED_PREFIX
                .iter()
                .any(|negation| prefix.contains(negation))
                || REMOVED_SUFFIX
                    .iter()
                    .any(|negation| suffix.contains(negation))
            {
                continue;
            }
            return true;
        }
    }
    false
}

fn account_lock_marker(lowered: &str) -> bool {
    for phrase in ACCOUNT_LOCK_PHRASES {
        if unnegated_lock_phrase(lowered, phrase) {
            return true;
        }
    }
    for marker in ACCOUNT_LOCK_GENERIC {
        if lowered.match_indices(marker).any(|(index, matched)| {
            let end = index + matched.len();
            if is_negated(lowered, index, end) {
                return false;
            }
            let (prefix, suffix) = context_window(lowered, index, end, 24, 24);
            const REMOVED: &[&str] = &["без ", "снят", "отвязан", "разблок", "нет "];
            !(REMOVED.iter().any(|negation| prefix.contains(negation))
                || [" снят", " разблок", " нет"]
                    .iter()
                    .any(|negation| suffix.contains(negation)))
        }) {
            return true;
        }
    }
    unnegated_icloud_word(lowered)
}

/// Returns the first exclusion marker found in a listing text.
pub fn market_exclusion(text: &str) -> Option<&'static str> {
    let lowered = text.to_lowercase();
    if account_lock_marker(&lowered) {
        return Some("locked_account");
    }
    MARKET_EXCLUSIONS.iter().copied().find(|marker| {
        lowered
            .match_indices(marker)
            .any(|(index, matched)| !is_negated(&lowered, index, index + matched.len()))
    })
}
/// Market-only cleaning rules: listings that must not shape a median even
/// when they remain visible in the user's catalog.
fn contains_unnegated(lowered: &str, marker: &str) -> bool {
    lowered
        .match_indices(marker)
        .any(|(index, matched)| !is_negated(lowered, index, index + matched.len()))
}

pub fn market_candidate_exclusion(title: &str, description: &str) -> Option<&'static str> {
    let title_lower = title.to_lowercase();
    let description_lower = description.to_lowercase();
    for marker in ACCESSORY_MARKERS {
        for (index, matched) in title_lower.match_indices(marker) {
            let end = index + matched.len();
            if !is_negated(&title_lower, index, end) && !is_bonus_context(&title_lower, index, end)
            {
                return Some("accessory_or_parts");
            }
        }
    }
    if market_exclusion(&format!("{title_lower} {description_lower}")).is_some() {
        return Some("damaged_or_bait");
    }
    const INSTALLMENT_TITLE: &[&str] = &[
        "рассрочк",
        "0-0-12",
        "ежемесячн",
        "в месяц",
        "первый взнос",
        "первоначальный взнос",
        "аренд",
        "скупк",
        "выкуп",
        "обмен",
        "обменяю",
    ];
    if INSTALLMENT_TITLE
        .iter()
        .any(|marker| contains_unnegated(&title_lower, marker))
        || [
            "первый взнос",
            "ежемесячн",
            "0-0-12",
            "платеж в месяц",
            "платёж в месяц",
        ]
        .iter()
        .any(|marker| contains_unnegated(&description_lower, marker))
    {
        return Some("installment_or_service");
    }
    const REPLICA_TITLE: &[&str] = &["реплик", "подделк", "не оригинал", "копия", "копии"];
    for marker in REPLICA_TITLE {
        if title_lower
            .match_indices(marker)
            .any(|(index, matched)| !is_negated(&title_lower, index, index + matched.len()))
        {
            return Some("replica");
        }
    }
    const DAMAGE_TITLE: &[&str] = &[
        "трещин",
        "скол",
        "утоплен",
        "залит",
        "нет изображения",
        "не читает",
        "не видит сеть",
        "не включается",
        "под восстановление",
    ];
    if DAMAGE_TITLE
        .iter()
        .any(|marker| contains_unnegated(&title_lower, marker))
    {
        return Some("damaged_or_bait");
    }
    let gpu_candidate = title_lower.contains("видеокарт")
        || title_lower.contains("geforce")
        || title_lower.contains("radeon")
        || GPU_MODEL_RE.is_match(&title_lower);
    if gpu_candidate {
        const GPU_PARTS: &[&str] = &[
            "кулер для",
            "вентилятор для",
            "радиатор",
            "система охлаждения",
            "охлаждение для",
            "бэкплейт",
            "кожух",
            "без чипа",
            "только плата",
            "плата от",
            "запчаст",
            "донор",
            "трафарет",
        ];
        if GPU_PARTS
            .iter()
            .any(|marker| contains_unnegated(&title_lower, marker))
        {
            return Some("accessory_or_parts");
        }
        const GPU_REPAIR: &[&str] = &[
            "ремонт",
            "паян",
            "перепаян",
            "реболл",
            "прогрев",
            "отвал",
            "артефакт",
            "не запускается",
            "перегрев",
            "греется",
            "не держит частот",
        ];
        if GPU_REPAIR
            .iter()
            .any(|marker| contains_unnegated(&title_lower, marker))
        {
            return Some("damaged_or_bait");
        }
        const GPU_RENTAL: &[&str] = &["аренд", "прокат", "напрокат", "в аренду"];
        if GPU_RENTAL
            .iter()
            .any(|marker| contains_unnegated(&title_lower, marker))
        {
            return Some("installment_or_service");
        }
        if GPU_MULTI_ITEMS_RE.is_match(&title_lower) {
            return Some("multiple_items");
        }
    }
    None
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
        let year = match captures.get(3) {
            Some(year) => year.as_str().parse().ok()?,
            None => {
                // Yearless dates belong to the current year unless that
                // would place them in the future, then to the previous year.
                let candidate = NaiveDate::from_ymd_opt(local.year(), month, day)?;
                if candidate > local.date_naive() + Duration::days(1) {
                    local.year() - 1
                } else {
                    local.year()
                }
            }
        };
        let date = NaiveDate::from_ymd_opt(year, month, day)?;
        return olx_offset()
            .with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
            .single()
            .map(|date| date.with_timezone(&Utc));
    }
    if let Some(captures) = DMY_RE.captures(&text) {
        let day: u32 = captures[1].parse().ok()?;
        let month: u32 = captures[2].parse().ok()?;
        let year = match captures.get(3) {
            Some(year) => {
                let parsed: i32 = year.as_str().parse().ok()?;
                if parsed < 100 { 2000 + parsed } else { parsed }
            }
            None => local.year(),
        };
        let date = NaiveDate::from_ymd_opt(year, month, day)?;
        return olx_offset()
            .with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
            .single()
            .map(|date| date.with_timezone(&Utc));
    }
    if let Some(captures) = ISO_DATE_RE.captures(&text) {
        let year: i32 = captures[1].parse().ok()?;
        let month: u32 = captures[2].parse().ok()?;
        let day: u32 = captures[3].parse().ok()?;
        let date = NaiveDate::from_ymd_opt(year, month, day)?;
        return olx_offset()
            .with_ymd_and_hms(date.year(), date.month(), date.day(), 0, 0, 0)
            .single()
            .map(|date| date.with_timezone(&Utc));
    }
    if text.contains("сегодня") || text.contains("вчера") {
        let days_back = i64::from(text.contains("вчера"));
        let day = local.date_naive() - Duration::days(days_back);
        return olx_offset()
            .with_ymd_and_hms(day.year(), day.month(), day.day(), 0, 0, 0)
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
    // Generic category words are synonyms for each other, while Apple
    // brand/model words are a separate group: query "iphone" must not
    // match every smartphone.
    &["телефон", "смартфон"],
    &["айфон", "iphone"],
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

fn token_in_group(token: &str, group: &[&str]) -> bool {
    group
        .iter()
        .any(|member| *member == token || stem_match(member, token))
}

fn synonym_group(token: &str) -> Option<usize> {
    // Word forms count too: "смартфоны" belongs to the "смартфон" group.
    SYNONYM_GROUPS
        .iter()
        .position(|group| token_in_group(token, group))
}

/// Generic category queries ("телефон", "смартфон") also match iPhone
/// listings, but a specific "iphone"/"айфон" query never matches another
/// smartphone brand.
fn generic_matches_iphone(query_token: &str, title_token: &str) -> bool {
    const GENERIC: &[&str] = &["телефон", "смартфон"];
    const IPHONE: &[&str] = &["айфон", "iphone"];
    token_in_group(query_token, GENERIC) && token_in_group(title_token, IPHONE)
}

/// Token match without synonyms (equal or shared stem). Used when checking
/// whether a query literally names a category.
pub fn tokens_match_name(left: &str, right: &str) -> bool {
    left == right || stem_match(left, right)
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
    if generic_matches_iphone(left, right) {
        return true;
    }
    stem_match(left, right)
}

/// Splits mixed letter/digit tokens so "iphone15" and "iphone 15" compare
/// equal, while "iphone15" still requires the model number to match.
fn split_alnum(token: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut current_digit: Option<bool> = None;
    for character in token.chars() {
        let is_digit = character.is_ascii_digit();
        if let Some(previous) = current_digit
            && previous != is_digit
        {
            parts.push(std::mem::take(&mut current));
        }
        current_digit = Some(is_digit);
        current.push(character);
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// Search tokens: lowercase words split at letter/digit boundaries.
pub fn search_tokens(text: &str) -> Vec<String> {
    query_tokens(text)
        .into_iter()
        .flat_map(|token| split_alnum(&token))
        .collect()
}

/// True when every query word matches one of the title words, with stem
/// and synonym expansion (see [`tokens_match`]). Compact spellings such
/// as "iphone15" and spaced "iphone 15" are equivalent.
pub fn matches_query(title: &str, query: &str) -> bool {
    let words = search_tokens(query);
    if words.is_empty() {
        return false;
    }
    let title_words = search_tokens(title);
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
        // Fallback formats: yearless day-month, numeric dates and bare days.
        assert_eq!(
            parse_date("4 декабря", now()),
            Some(Utc.with_ymd_and_hms(2026, 12, 3, 19, 0, 0).unwrap())
        );
        assert_eq!(
            parse_date("04.12.2026", now()),
            Some(Utc.with_ymd_and_hms(2026, 12, 3, 19, 0, 0).unwrap())
        );
        assert_eq!(
            parse_date("вчера", now()),
            Some(Utc.with_ymd_and_hms(2026, 12, 4, 19, 0, 0).unwrap())
        );
        assert_eq!(parse_date("31.02.2026", now()), None);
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
        // An iPhone query must not match another brand that has a number 15.
        assert!(!matches_query("Samsung Galaxy A15 128 ГБ", "iphone"));
        assert!(!matches_query("Samsung Galaxy A15 128 ГБ", "iphone 15"));
    }

    #[test]
    fn accessory_and_negation_context_keep_real_items() {
        let config = Config::from_toml("query = \"iphone 15\"\ncity = \"Алматы\"\n").unwrap();
        let listing = |title: &str| Listing {
            url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
            title: title.into(),
            price_kzt: Some(300_000),
            city: Some("Алматы".into()),
            published_at: Some(now() - Duration::hours(1)),
            description: String::new(),
            ..Default::default()
        };
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 128GB + чехол в подарок"),
                &config,
                now(),
                None,
                false
            ),
            None
        );
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 128GB, ремонт не требуется"),
                &config,
                now(),
                None,
                false
            ),
            None
        );
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 128GB без ремонта"),
                &config,
                now(),
                None,
                false
            ),
            None
        );
        assert_eq!(
            filter_reason(&listing("Ремонт iPhone 15"), &config, now(), None, false),
            Some("accessory_or_parts")
        );
        assert_eq!(
            filter_reason(&listing("Чехол для iPhone 15"), &config, now(), None, false),
            Some("accessory_or_parts")
        );
    }

    #[test]
    fn query_matches_compact_and_spaced_model_variants() {
        for query in ["iphone 15", "iphone15", "IPhone 15", "айфон 15", "айфон15"] {
            assert!(
                matches_query("Apple iPhone 15 Pro 256 ГБ", query),
                "query {query:?} should match iPhone 15"
            );
            assert!(
                matches_query("Айфон 15 Pro Max", query),
                "query {query:?} should match Айфон 15"
            );
        }
        // The model number is still required: iphone15 must not match 12.
        assert!(!matches_query("iPhone 12 128GB", "iphone 15"));
        assert!(!matches_query("iPhone 12 128GB", "iphone15"));
        assert!(matches_query("iPhone 12 128GB", "iphone12"));
    }

    #[test]
    fn keyword_condition_and_accessory_filters_apply_before_ai() {
        let mut config =
            Config::from_toml("query = \"iphone 15\"\ncity = \"Алматы\"\nmax_price_kzt = 500000\n")
                .unwrap();
        let listing = |title: &str, description: &str, state: Option<&str>| {
            let mut attributes = BTreeMap::new();
            if let Some(state) = state {
                attributes.insert("state".to_string(), Value::String(state.to_string()));
            }
            Listing {
                url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
                title: title.into(),
                price_kzt: Some(300_000),
                city: Some("Алматы".into()),
                published_at: Some(now() - Duration::hours(2)),
                description: description.into(),
                attributes,
                ..Default::default()
            }
        };
        let good = listing("iPhone 15 128GB", "Отличное состояние", Some("Б/у"));
        assert_eq!(filter_reason(&good, &config, now(), None, false), None);
        // Accessory titles are dropped, but an intentional accessory query works.
        let accessory = listing("Экран дисплей на все iphone 15", "", Some("Новый"));
        assert_eq!(
            filter_reason(&accessory, &config, now(), None, false),
            Some("accessory_or_parts")
        );
        let mut screen_query = config.clone();
        screen_query.query = "экран iphone".into();
        assert_eq!(
            filter_reason(&accessory, &screen_query, now(), None, false),
            None
        );
        // Broken/bait titles are dropped too unless explicitly searched.
        let broken = listing("iPhone 15 не работает", "", Some("Б/у"));
        assert_eq!(
            filter_reason(&broken, &config, now(), None, false),
            Some("bait_or_broken")
        );
        let mut broken_query = config.clone();
        broken_query.query = "iphone не работает".into();
        assert_eq!(
            filter_reason(&broken, &broken_query, now(), None, false),
            None
        );
        // Required / excluded keywords and condition filter.
        config.required_keywords = vec!["128".into()];
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 256GB", "", Some("Б/у")),
                &config,
                now(),
                None,
                false
            ),
            Some("missing_required_keyword")
        );
        // Numeric keywords respect token boundaries: 128 must not match 1280.
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 1280GB", "", Some("Б/у")),
                &config,
                now(),
                None,
                false
            ),
            Some("missing_required_keyword")
        );
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 128GB", "", Some("Б/у")),
                &config,
                now(),
                None,
                false
            ),
            None
        );
        // Structured storage characteristic: "256 гб" matches "256GB".
        config.required_keywords = vec!["256 гб".into()];
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 256GB", "", Some("Б/у")),
                &config,
                now(),
                None,
                false
            ),
            None
        );
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 512GB", "", Some("Б/у")),
                &config,
                now(),
                None,
                false
            ),
            Some("missing_required_keyword")
        );
        config.required_keywords.clear();
        config.excluded_keywords = vec!["256".into()];
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 256GB", "", Some("Б/у")),
                &config,
                now(),
                None,
                false
            ),
            Some("excluded_keyword")
        );
        config.excluded_keywords.clear();
        config.condition = Some("new".into());
        assert_eq!(
            filter_reason(&good, &config, now(), None, false),
            Some("wrong_condition")
        );
        assert_eq!(
            filter_reason(
                &listing("iPhone 15 128GB", "", Some("Новый")),
                &config,
                now(),
                None,
                false
            ),
            None
        );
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

    #[test]
    fn account_locks_are_excluded_but_negations_are_honored() {
        for locked in [
            "iPhone 13 128GB iCloud",
            "iPhone 13 iCloud locked 128GB",
            "Айфон 13 128 ГБ айклауд",
            "iPhone 13 128GB заблокирован iCloud",
            "iPhone 13 Activation Lock 128GB",
            "iPhone 13 iCloud не отвязан 128GB",
            "iPhone 13 не снят с iCloud 128GB",
            "iPhone 13 passcode lock",
        ] {
            assert_eq!(market_exclusion(locked), Some("locked_account"), "{locked}");
        }
        for unlocked in [
            "iPhone 13 128GB iCloud отключен",
            "iPhone 13 128GB без iCloud",
            "iPhone 13 снят с iCloud 128GB",
            "iPhone 13 отвязан от iCloud 128GB",
            "iPhone 13 iCloud не привязан",
            "iPhone 13 не заблокирован",
            "iPhone 13 без блокировки",
            "Samsung Galaxy S24 128GB",
        ] {
            assert_eq!(market_exclusion(unlocked), None, "{unlocked}");
        }
    }
}
