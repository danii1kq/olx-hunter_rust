//! Product recognition for market comparison.
//!
//! Market medians are only meaningful between identical products: the same
//! model, variant and configuration. This module turns a listing title and
//! OLX attributes into a normalized product identity instead of comparing
//! whole brands or arbitrary shared parameters.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::listing::{Listing, query_tokens};

static SLASH_MEMORY_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(\d{1,2})\s*(?:/|\+|плюс)\s*(\d{2,4})\s*(?:gb|gv|гб|g|тб|tb)?\b")
        .expect("valid regex")
});
static STORAGE_UNIT_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(\d{1,4})\s*(gb|gv|гб|тб|tb|g)\b").expect("valid regex"));
static RAM_UNIT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:(\d{1,3})\s*[:\-]?\s*(?:gb|гб)\s*[:\-]?\s*(?:ram|озу|оператив\w*)|(?:ram|озу|оператив\w*)\s*[:\-]?\s*(\d{1,3})\s*(?:gb|гб)?)",
    )
    .expect("valid regex")
});
static PLUS_ATTACHED_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b([a-z]\d{1,3})\s*\+").expect("valid regex"));
static GEN_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(?:gen|поколение)\s*(\d{1,2})").expect("valid regex"));
static DISPLAY_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)(1[0-8])\s*(?:["”]|дюйм)"#).expect("valid regex"));
static CPU_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:intel\s+)?(?:core\s+)?(i[3579](?:[-\s]?\d{4,5}[a-z]{0,2})?|ryzen\s*[3579](?:\s*\d{4}[a-z]{0,2})?|celeron|pentium|athlon|m[1-4](?:\s*(?:pro|max))?|ultra\s*[579])",
    )
    .expect("valid regex")
});
static GPU_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(rtx\s*\d{4}(?:\s*(?:ti|super))?|gtx\s*\d{3,4}(?:\s*ti)?|radeon\s*rx\s*\d{4}[a-z]*|arc\s*a\d{3})\b",
    )
    .expect("valid regex")
});
static GPU_MODEL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(rtx|gtx|rx)\s*[-]?\s*(\d{3,4})\s*(ti\s*super|super\s*ti|ti|super|xtx|xt|gre)?\b",
    )
    .expect("valid regex")
});
static SAMSUNG_MODEL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:note\s*)?([safm])\s*(\d{1,2})\b").expect("valid regex"));
static IPHONE_MODEL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\biphone\s*(\d{1,2}|xr|xs|x|se)\b").expect("valid regex"));

const NOISE_TOKENS: &[&str] = &[
    "продам",
    "продаю",
    "продается",
    "продаётся",
    "срочно",
    "торг",
    "новый",
    "новая",
    "новое",
    "б",
    "у",
    "бу",
    "used",
    "new",
    "телефон",
    "смартфон",
    "айфон",
    "iphone",
    "samsung",
    "самсунг",
    "galaxy",
    "apple",
    "xiaomi",
    "redmi",
    "редми",
    "poco",
    "поко",
    "google",
    "pixel",
    "5g",
    "4g",
    "lte",
    "dual",
    "sim",
    "сим",
    "карты",
    "карта",
    "гарантия",
    "состояние",
    "отличное",
    "хорошее",
    "идеальное",
    "как",
    "в",
    "подарок",
    "чехол",
    "комплект",
    "коробка",
    "коробкой",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductIdentity {
    pub category: String,
    pub brand: Option<String>,
    pub family: Option<String>,
    pub generation: Option<String>,
    pub variant: String,
    pub storage_gb: Option<u32>,
    pub ram_gb: Option<u32>,
    pub cpu: Option<String>,
    #[serde(default)]
    pub gpu: Option<String>,
    /// GPU form factor: desktop, mobile, external or prebuilt.
    #[serde(default)]
    pub format: Option<String>,
    /// Board partner (ASUS, Palit, Gigabyte...), shown but not part of the
    /// comparison key.
    #[serde(default)]
    pub board_vendor: Option<String>,
    pub condition: Option<String>,
    /// Exact comparison key. Includes storage (and laptop specs) so 128 GB
    /// and 256 GB variants never share a median.
    pub model_key: Option<String>,
    /// Model without storage/configuration, used to explain why a nearby
    /// observation was excluded from the exact bucket.
    pub base_model_key: Option<String>,
    /// Human-readable canonical model name.
    pub display_name: String,
    /// Non-empty when the listing cannot be used for market comparison.
    pub exclusion: Option<String>,
    /// True when the title mentions several different products.
    pub multiple_models: bool,
}

impl ProductIdentity {
    pub fn comparable(&self) -> bool {
        self.exclusion.is_none() && self.model_key.is_some()
    }

    pub fn display_label(&self) -> String {
        let mut parts = Vec::new();
        if self.category == "gpu" {
            if let Some(vendor) = &self.board_vendor {
                parts.push(vendor.clone());
            }
            parts.push(self.display_name.clone());
            if let Some(vram) = self.storage_gb {
                parts.push(format!("{vram} ГБ"));
            }
            if let Some(format) = &self.format {
                match format.as_str() {
                    "mobile" => parts.push("для ноутбука".into()),
                    "external" => parts.push("внешняя".into()),
                    "prebuilt" => parts.push("в сборе".into()),
                    _ => {}
                }
            }
        } else {
            parts.push(self.display_name.clone());
            if self.category == "laptop" {
                if let Some(cpu) = &self.cpu {
                    parts.push(cpu.to_uppercase());
                }
                if let Some(gpu) = &self.gpu {
                    parts.push(gpu.to_uppercase());
                }
            }
            if let (Some(ram), Some(storage)) = (self.ram_gb, self.storage_gb) {
                parts.push(format!("{ram}/{storage} ГБ"));
            } else if let Some(storage) = self.storage_gb {
                parts.push(format!("{storage} ГБ"));
            } else if let Some(ram) = self.ram_gb {
                parts.push(format!("{ram} ГБ ОЗУ"));
            }
        }
        if let Some(condition) = &self.condition {
            parts.push(match condition.as_str() {
                "new" => "Новый".into(),
                "used" => "Б/у".into(),
                other => other.to_string(),
            });
        }
        parts.join(" · ")
    }

    /// Search phrase for an independent OLX market refresh.
    pub fn search_query(&self) -> String {
        self.display_name.clone()
    }
}

fn empty_identity() -> ProductIdentity {
    ProductIdentity {
        category: "other".into(),
        brand: None,
        family: None,
        generation: None,
        variant: "base".into(),
        storage_gb: None,
        ram_gb: None,
        cpu: None,
        gpu: None,
        format: None,
        board_vendor: None,
        condition: None,
        model_key: None,
        base_model_key: None,
        display_name: String::new(),
        exclusion: None,
        multiple_models: false,
    }
}

fn transliterate_cyrillic(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        let latin = match character {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "g",
            'д' => "d",
            'е' | 'ё' => "e",
            'ж' => "zh",
            'з' => "z",
            'и' => "i",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "h",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "sch",
            'ъ' | 'ь' => "",
            'ы' => "y",
            'э' => "e",
            'ю' => "yu",
            'я' => "ya",
            'і' => "i",
            other => {
                out.push(other);
                continue;
            }
        };
        out.push_str(latin);
    }
    out
}

/// Normalizes mixed Cyrillic/Latin phone titles and splits attached model
/// modifiers so "13про", "13Pro" and "13 pro" become identical tokens.
fn normalize_model_text(text: &str) -> String {
    let mut lower = text.to_lowercase().replace('ё', "е");
    for (from, to) in [
        ("айфон", "iphone"),
        ("промакс", "promax"),
        ("про", "pro"),
        ("макс", "max"),
        ("плюс", "plus"),
        ("мини", "mini"),
        ("ультра", "ultra"),
        ("редми", "redmi"),
        ("поко", "poco"),
        ("сяоми", "xiaomi"),
        ("ксяоми", "xiaomi"),
    ] {
        lower = lower.replace(from, to);
    }
    let transliterated = transliterate_cyrillic(&lower).replace("promax", "pro max");
    let characters: Vec<char> = transliterated.chars().collect();
    let mut out = String::with_capacity(transliterated.len() + 8);
    for (index, character) in characters.iter().copied().enumerate() {
        let previous = index
            .checked_sub(1)
            .and_then(|i| characters.get(i).copied());
        let next = characters.get(index + 1).copied();
        if let Some(previous) = previous
            && previous.is_ascii_alphanumeric()
            && character.is_ascii_alphanumeric()
            && previous.is_ascii_digit() != character.is_ascii_digit()
        {
            // Keep compact network tokens such as 4G/5G intact.
            let compact_network = previous.is_ascii_digit()
                && character == 'g'
                && matches!(previous, '4' | '5')
                && !next.is_some_and(|value| value.is_ascii_alphanumeric());
            if !compact_network {
                out.push(' ');
            }
        }
        out.push(character);
    }
    out
}

fn normalized_tokens(normalized: &str) -> Vec<String> {
    normalized
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// Detects a model "Plus" suffix from a plus sign without confusing it with
/// memory configurations like "8+128GB".
fn plus_sign_variant(text: &str) -> bool {
    for (index, _) in text.char_indices().filter(|(_, ch)| *ch == '+') {
        let before = &text[..index];
        let digits = before
            .chars()
            .rev()
            .take_while(|character| character.is_ascii_digit())
            .count();
        if digits == 0 || digits > 2 {
            continue;
        }
        let next = text[index + 1..].chars().next();
        if !next.is_some_and(|character| character.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn latinize_lookalikes(text: &str) -> String {
    text.to_lowercase()
        .replace('ё', "е")
        .chars()
        .map(|character| match character {
            'а' => 'a',
            'в' => 'b',
            'е' => 'e',
            'к' => 'k',
            'м' => 'm',
            'н' => 'h',
            'о' => 'o',
            'р' => 'p',
            'с' => 's',
            'т' => 't',
            'у' => 'y',
            'х' => 'x',
            'і' => 'i',
            other => other,
        })
        .collect()
}

fn normalize_token(token: &str) -> String {
    if token.chars().any(|character| character.is_ascii_digit()) {
        latinize_lookalikes(token)
    } else {
        token.to_lowercase().replace('ё', "е")
    }
}

fn tokens(text: &str) -> Vec<String> {
    query_tokens(text)
        .into_iter()
        .map(|token| normalize_token(&token))
        .filter(|token| !token.is_empty())
        .collect()
}

fn attribute_text(attributes: &BTreeMap<String, Value>) -> String {
    let mut out = Vec::new();
    for (key, value) in attributes {
        let value = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            other => other.to_string(),
        };
        out.push(format!("{key} {value}"));
    }
    out.join(" ")
}

fn attribute_by_key(attributes: &BTreeMap<String, Value>, candidates: &[&str]) -> Option<String> {
    for (key, value) in attributes {
        let lowered = key.to_lowercase();
        if candidates
            .iter()
            .any(|candidate| lowered.contains(candidate))
        {
            let text = match value {
                Value::String(text) => text.trim().to_string(),
                Value::Number(number) => number.to_string(),
                _ => continue,
            };
            if !text.is_empty() && text != "0" {
                return Some(text);
            }
        }
    }
    None
}

fn condition_of(title: &str, attributes: &BTreeMap<String, Value>) -> Option<String> {
    if let Some(state) = attribute_by_key(attributes, &["state", "состояние"]) {
        let lowered = state.to_lowercase();
        if lowered.contains("нов") || lowered.contains("new") {
            return Some("new".into());
        }
        if lowered.contains("б/у")
            || lowered.contains("бу")
            || lowered.contains("б у")
            || lowered.contains("used")
            || lowered.contains("подерж")
        {
            return Some("used".into());
        }
    }
    let lowered = title.to_lowercase();
    if lowered.contains("б/у")
        || lowered.contains("бу ")
        || lowered.contains("подерж")
        || lowered.contains("used")
    {
        return Some("used".into());
    }
    if (lowered.contains("новый")
        || lowered.contains("новая")
        || lowered.contains("новое")
        || lowered.contains("новые"))
        && !lowered.contains("как новый")
        && !lowered.contains("как новая")
    {
        return Some("new".into());
    }
    None
}

fn parse_storage_number(number: u32, unit: &str) -> Option<u32> {
    if number == 0 || number > 4096 {
        return None;
    }
    // "2026г" is a year, not 2026 GB.
    if (1900..=2100).contains(&number) && unit == "г" {
        return None;
    }
    if unit.starts_with('т') || unit.eq_ignore_ascii_case("tb") {
        Some(number.saturating_mul(1024))
    } else if number >= 8 {
        // Exclude network tokens such as 4G/5G from storage parsing.
        Some(number)
    } else {
        None
    }
}

fn storage_values(text: &str) -> Vec<u32> {
    let mut values = Vec::new();
    for captures in STORAGE_UNIT_RE.captures_iter(text) {
        let number: u32 = captures[1].parse().ok().unwrap_or(0);
        let unit = captures[2].to_lowercase();
        if let Some(gb) = parse_storage_number(number, &unit) {
            values.push(gb);
        }
    }
    values.sort_unstable();
    values.dedup();
    values
}

fn parse_capacity_attribute(value: &str) -> (Option<u32>, bool) {
    let values = storage_values(value);
    if values.len() == 1 {
        return (Some(values[0]), false);
    }
    if values.len() > 1 {
        return (None, true);
    }
    let trimmed = value.trim();
    if let Ok(number) = trimmed.parse::<u32>()
        && number >= 8
    {
        return (Some(number), false);
    }
    (None, false)
}

fn parse_slash_memory(text: &str) -> Vec<(Option<u32>, Option<u32>)> {
    let mut found = Vec::new();
    for captures in SLASH_MEMORY_RE.captures_iter(text) {
        let first: u32 = captures[1].parse().ok().unwrap_or(0);
        let second: u32 = captures[2].parse().ok().unwrap_or(0);
        if (16..=2048).contains(&second) {
            if first <= 64 {
                found.push((Some(first), Some(second)));
            } else if second <= 64 {
                found.push((Some(second), Some(first)));
            }
        } else if (16..=2048).contains(&first) && second <= 64 {
            found.push((Some(second), Some(first)));
        }
    }
    found
}

fn starage_values_without_ram(text: &str) -> Vec<u32> {
    let without_ram = RAM_UNIT_RE.replace_all(text, " ");
    storage_values(&without_ram)
}

fn parse_ram(text: &str, attributes: &BTreeMap<String, Value>) -> Option<u32> {
    if let Some(value) = attribute_by_key(
        attributes,
        &["ram", "озу", "оператив", "memory_ram", "ram_gb"],
    ) {
        if let Some(captures) = RAM_UNIT_RE.captures(&value) {
            let number = captures
                .get(1)
                .or_else(|| captures.get(2))
                .and_then(|m| m.as_str().parse::<u32>().ok());
            if number.is_some() {
                return number;
            }
        }
        if let Ok(number) = value.trim().parse::<u32>()
            && (1..=256).contains(&number)
        {
            return Some(number);
        }
    }
    if let Some(captures) = RAM_UNIT_RE.captures(text) {
        return captures
            .get(1)
            .or_else(|| captures.get(2))
            .and_then(|m| m.as_str().parse::<u32>().ok());
    }
    None
}

fn storage_and_ram(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    _is_laptop: bool,
) -> (Option<u32>, Option<u32>, bool, bool) {
    // Returns (storage, ram, storage_conflict, ambiguous_storage).
    let slash_configs = parse_slash_memory(title);
    let mut storage_choices = std::collections::HashSet::new();
    let mut ram_choices = std::collections::HashSet::new();
    for (ram, storage) in &slash_configs {
        if let Some(storage) = storage {
            storage_choices.insert(*storage);
        }
        if let Some(ram) = ram {
            ram_choices.insert(*ram);
        }
    }
    for value in starage_values_without_ram(title) {
        storage_choices.insert(value);
    }
    let mut ambiguous = storage_choices.len() > 1 || ram_choices.len() > 1;
    let title_storage = if storage_choices.len() == 1 {
        storage_choices.iter().next().copied()
    } else {
        None
    };
    let title_ram = if ram_choices.len() == 1 {
        ram_choices.iter().next().copied()
    } else {
        None
    };
    let mut attr_storage = None;
    if let Some(capacity) = attributes
        .iter()
        .find(|(key, _)| {
            let key = key.to_lowercase();
            (key.contains("capacity")
                || key.contains("storage")
                || key.contains("накопител")
                || key.contains("памят")
                || key.contains("объем")
                || key.contains("объём"))
                && !key.contains("ram")
                && !key.contains("озу")
                && !key.contains("оператив")
        })
        .map(|(_, value)| value)
    {
        let text = match capacity {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => String::new(),
        };
        let (parsed, multi) = parse_capacity_attribute(&text);
        attr_storage = parsed;
        ambiguous |= multi;
    }
    let mut conflict = false;
    let storage = match (attr_storage, title_storage) {
        (Some(attribute), Some(title_value)) if attribute != title_value => {
            conflict = true;
            Some(attribute)
        }
        (Some(attribute), _) => Some(attribute),
        (None, Some(title_value)) if !ambiguous => Some(title_value),
        _ => None,
    };
    let ram = parse_ram(title, attributes).or(title_ram);
    (storage, ram, conflict, ambiguous)
}

fn variant_from_tokens(tokens: &[String]) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for token in tokens {
        match token.as_str() {
            "ultra" | "ультра" => parts.push("ultra"),
            "pro" | "про" => parts.push("pro"),
            "max" | "макс" => parts.push("max"),
            "plus" | "плюс" => parts.push("plus"),
            "mini" | "мини" => parts.push("mini"),
            "fe" => parts.push("fe"),
            "lite" | "лайт" => parts.push("lite"),
            "air" | "эир" => parts.push("air"),
            "se" => parts.push("se"),
            "note" => parts.push("note"),
            "fold" => parts.push("fold"),
            "flip" => parts.push("flip"),
            "edge" => parts.push("edge"),
            "gt" => parts.push("gt"),
            "xl" => parts.push("xl"),
            "ti" => parts.push("ti"),
            "super" => parts.push("super"),
            "xt" | "xtx" | "gre" => parts.push(token),
            "4g" | "5g" => parts.push(token),
            "lte" => {}
            token if token.len() == 1 && token.chars().all(|c| c.is_ascii_lowercase()) => {
                parts.push(token)
            }
            token
                if token.len() >= 2
                    && token.starts_with('g')
                    && token[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                parts.push(token)
            }
            _ => {}
        }
    }
    parts.sort();
    parts.dedup();
    if parts.is_empty() {
        "base".into()
    } else {
        parts.join("_")
    }
}

fn brand_from_text_and_attrs(
    title: &str,
    attributes: &BTreeMap<String, Value>,
) -> (Option<String>, String, String) {
    let lowered = title.to_lowercase();
    let latin = latinize_lookalikes(title);
    let token_list = tokens(title);
    let attribute_text_lower = attribute_text(attributes).to_lowercase();
    let laptop_by_attributes = attributes
        .keys()
        .any(|key| key.to_lowercase().contains("laptop"));
    let laptop_by_title = lowered.contains("ноутбук")
        || lowered.contains("ноут")
        || lowered.contains("ультрабук")
        || lowered.contains("ultrabook")
        || lowered.contains("macbook")
        || lowered.contains("макбук")
        || lowered.contains("thinkpad")
        || lowered.contains("ideapad")
        || lowered.contains("legion")
        || lowered.contains("aspire")
        || lowered.contains("zenbook")
        || lowered.contains("vivobook")
        || lowered.contains("pavilion");
    let phone_by_attributes = attributes.keys().any(|key| {
        let key = key.to_lowercase();
        key.contains("mobile_phone")
    });
    let phone_by_title = lowered.contains("телефон")
        || lowered.contains("смартфон")
        || lowered.contains("айфон")
        || lowered.contains("iphone");
    let gpu_explicit = attribute_text_lower.contains("видеокарт")
        || lowered.contains("видеокарт")
        || lowered.contains("graphics card")
        || lowered.contains(" gpu");
    let gpu_model =
        GPU_MODEL_RE.is_match(title) || lowered.contains("geforce") || lowered.contains("radeon");
    let mut category = if gpu_explicit
        && (!(laptop_by_attributes || laptop_by_title) || lowered.contains("видеокарт"))
        || (gpu_model
            && !(laptop_by_attributes || laptop_by_title)
            && !phone_by_attributes
            && !phone_by_title)
    {
        "gpu"
    } else if laptop_by_attributes || laptop_by_title {
        "laptop"
    } else if phone_by_attributes || phone_by_title {
        "smartphone"
    } else {
        "other"
    }
    .to_string();

    let manufacturer = attribute_by_key(
        attributes,
        &[
            "mobile_phone_manufacturer",
            "laptop_manufacturer",
            "manufacturer",
            "brand",
        ],
    )
    .map(|value| value.to_lowercase());
    let manufacturer_brand = manufacturer.as_deref().and_then(|value| {
        if value.contains("samsung") || value.contains("самсунг") {
            Some("samsung")
        } else if value.contains("apple") {
            Some("apple")
        } else if value.contains("xiaomi") {
            Some("xiaomi")
        } else if value.contains("redmi") {
            Some("redmi")
        } else if value.contains("poco") {
            Some("poco")
        } else if value.contains("google") {
            Some("google")
        } else if value.contains("lenovo") || value.contains("thinkpad") || value.contains("ibm") {
            Some("lenovo")
        } else if value.contains("hp") || value.contains("hewlett") {
            Some("hp")
        } else if value.contains("dell") {
            Some("dell")
        } else if value.contains("acer") {
            Some("acer")
        } else if value.contains("asus") {
            Some("asus")
        } else if value.contains("msi") {
            Some("msi")
        } else if value.contains("huawei") || value.contains("хуавей") {
            Some("huawei")
        } else if value.contains("honor") || value.contains("хонор") {
            Some("honor")
        } else if value.contains("realme") || value.contains("реалми") {
            Some("realme")
        } else if value.contains("oppo") || value.contains("оппо") {
            Some("oppo")
        } else if value.contains("vivo") || value.contains("виво") {
            Some("vivo")
        } else if value.contains("oneplus") {
            Some("oneplus")
        } else if value.contains("nokia") {
            Some("nokia")
        } else if value.contains("motorola") {
            Some("motorola")
        } else if value.contains("sony") {
            Some("sony")
        } else if value.contains("realme") {
            Some("realme")
        } else if value.contains("zte") {
            Some("zte")
        } else if value.contains("infinix") {
            Some("infinix")
        } else if value.contains("tecno") {
            Some("tecno")
        } else {
            None
        }
    });
    let mut brand = manufacturer_brand;
    if brand.is_none() {
        let has = |needle: &str| {
            token_list.iter().any(|token| token == needle) || lowered.contains(needle)
        };
        brand = if lowered.contains("samsung")
            || lowered.contains("самсунг")
            || lowered.contains("galaxy")
            || latin.contains("galaxy")
        {
            Some("samsung")
        } else if lowered.contains("iphone")
            || lowered.contains("айфон")
            || lowered.contains("macbook")
            || lowered.contains("макбук")
        {
            Some("apple")
        } else if lowered.contains("redmi") || lowered.contains("редми") {
            Some("redmi")
        } else if lowered.contains("poco") || lowered.contains("поко") {
            Some("poco")
        } else if lowered.contains("xiaomi")
            || lowered.contains("сяоми")
            || lowered.contains("ксяоми")
        {
            Some("xiaomi")
        } else if lowered.contains("pixel")
            || lowered.contains("гугл")
            || lowered.contains("google")
        {
            Some("google")
        } else if lowered.contains("lenovo")
            || lowered.contains("леново")
            || lowered.contains("thinkpad")
            || lowered.contains("ideapad")
        {
            Some("lenovo")
        } else if has("hp") || lowered.contains("hewlett") {
            Some("hp")
        } else if lowered.contains("dell") {
            Some("dell")
        } else if lowered.contains("acer") || lowered.contains("aspire") {
            Some("acer")
        } else if lowered.contains("asus")
            || lowered.contains("zenbook")
            || lowered.contains("vivobook")
        {
            Some("asus")
        } else if lowered.contains("msi") {
            Some("msi")
        } else if lowered.contains("huawei") || lowered.contains("хуавей") {
            Some("huawei")
        } else if lowered.contains("honor") || lowered.contains("хонор") {
            Some("honor")
        } else if lowered.contains("realme") || lowered.contains("реалми") {
            Some("realme")
        } else if lowered.contains("oppo") || lowered.contains("оппо") {
            Some("oppo")
        } else if lowered.contains("vivo") || lowered.contains("виво") {
            Some("vivo")
        } else if lowered.contains("oneplus") {
            Some("oneplus")
        } else if lowered.contains("nokia") {
            Some("nokia")
        } else if lowered.contains("motorola") || lowered.contains("моторола") {
            Some("motorola")
        } else if lowered.contains("sony") {
            Some("sony")
        } else if lowered.contains("zte") {
            Some("zte")
        } else if lowered.contains("infinix") {
            Some("infinix")
        } else if lowered.contains("tecno") {
            Some("tecno")
        } else {
            None
        };
    }
    if category == "other"
        && let Some(detected) = brand
        && matches!(
            detected,
            "samsung"
                | "apple"
                | "xiaomi"
                | "redmi"
                | "poco"
                | "google"
                | "huawei"
                | "honor"
                | "realme"
                | "oppo"
                | "vivo"
                | "oneplus"
                | "nokia"
                | "motorola"
                | "sony"
                | "zte"
                | "infinix"
                | "tecno"
        )
    {
        category = "smartphone".into();
    }
    (brand.map(str::to_string), category, latin)
}

fn gpu_board_vendor(title: &str, attributes: &BTreeMap<String, Value>) -> Option<String> {
    let lower = format!(
        "{} {}",
        title.to_lowercase(),
        attribute_text(attributes).to_lowercase()
    );
    const VENDORS: &[(&str, &str)] = &[
        ("aorus", "Aorus"),
        ("asus", "ASUS"),
        ("gigabyte", "Gigabyte"),
        ("msi", "MSI"),
        ("palit", "Palit"),
        ("gainward", "Gainward"),
        ("zotac", "Zotac"),
        ("evga", "EVGA"),
        ("inno3d", "Inno3D"),
        ("colorful", "Colorful"),
        ("sapphire", "Sapphire"),
        ("powercolor", "PowerColor"),
        ("xfx", "XFX"),
        ("pny", "PNY"),
        ("manli", "Manli"),
        ("emtek", "Emtek"),
        ("biostar", "Biostar"),
        ("founders edition", "Founders Edition"),
    ];
    VENDORS
        .iter()
        .find(|(needle, _)| lower.contains(needle))
        .map(|(_, label)| (*label).to_string())
}

fn gpu_format(title: &str) -> &'static str {
    let lower = title.to_lowercase();
    if lower.contains("для ноутбук")
        || lower.contains("ноутбуч")
        || lower.contains("laptop")
        || lower.contains("mobile")
        || lower.contains("мобильн")
    {
        "mobile"
    } else if lower.contains("внешн") || lower.contains("egpu") || lower.contains("thunderbolt")
    {
        "external"
    } else if lower.contains("системный блок")
        || lower.contains("игровой компьютер")
        || lower.contains("готовый компьютер")
        || lower.contains("готовый пк")
        || lower.contains("сборк")
        || lower.starts_with("пк ")
        || lower.starts_with("компьютер ")
    {
        "prebuilt"
    } else {
        "desktop"
    }
}

fn default_gpu_vram(brand: &str, family: &str, generation: &str, variant: &str) -> Option<u32> {
    let has = |part: &str| variant.split('_').any(|value| value == part);
    let key = (brand, family, generation);
    match key {
        ("nvidia", "rtx", "5090") => Some(32),
        ("nvidia", "rtx", "5080") => Some(16),
        ("nvidia", "rtx", "5070") if has("ti") => Some(16),
        ("nvidia", "rtx", "5070") => Some(12),
        ("nvidia", "rtx", "5060") if has("ti") => None,
        ("nvidia", "rtx", "5060") => Some(8),
        ("nvidia", "rtx", "4090") => Some(24),
        ("nvidia", "rtx", "4080") => Some(16),
        ("nvidia", "rtx", "4070") if has("ti") && has("super") => Some(16),
        ("nvidia", "rtx", "4070") if has("ti") => Some(12),
        ("nvidia", "rtx", "4070") => Some(12),
        ("nvidia", "rtx", "4060") if has("ti") => None,
        ("nvidia", "rtx", "4060") => Some(8),
        ("nvidia", "rtx", "3090") => Some(24),
        ("nvidia", "rtx", "3080") if has("ti") => Some(12),
        ("nvidia", "rtx", "3080") => None,
        ("nvidia", "rtx", "3070") => Some(8),
        ("nvidia", "rtx", "3060") if has("ti") => Some(8),
        ("nvidia", "rtx", "3060") => None,
        ("nvidia", "rtx", "2080") if has("ti") => Some(11),
        ("nvidia", "rtx", "2080") => Some(8),
        ("nvidia", "rtx", "2070") => Some(8),
        ("nvidia", "rtx", "2060") if has("super") => Some(8),
        ("nvidia", "rtx", "2060") => None,
        ("nvidia", "gtx", "1660") => Some(6),
        ("nvidia", "gtx", "1650") => Some(4),
        ("nvidia", "gtx", "1630") => Some(4),
        ("nvidia", "gtx", "1080") if has("ti") => Some(11),
        ("nvidia", "gtx", "1080") => Some(8),
        ("nvidia", "gtx", "1070") => Some(8),
        ("nvidia", "gtx", "1060") => None,
        ("nvidia", "gtx", "1050") if has("ti") => Some(4),
        ("nvidia", "gtx", "1050") => Some(2),
        ("amd", "rx", "7900") if has("xtx") => Some(24),
        ("amd", "rx", "7900") if has("xt") => Some(20),
        ("amd", "rx", "7900") if has("gre") => Some(16),
        ("amd", "rx", "7800") => Some(16),
        ("amd", "rx", "7700") => Some(12),
        ("amd", "rx", "7600") if has("xt") => Some(16),
        ("amd", "rx", "7600") => Some(8),
        ("amd", "rx", "6950") => Some(16),
        ("amd", "rx", "6900") => Some(16),
        ("amd", "rx", "6800") => Some(16),
        ("amd", "rx", "6750") => Some(12),
        ("amd", "rx", "6700") if has("xt") => Some(12),
        ("amd", "rx", "6700") => Some(10),
        ("amd", "rx", "6650") => Some(8),
        ("amd", "rx", "6600") => Some(8),
        ("amd", "rx", "6500") => Some(4),
        ("amd", "rx", "5700") => Some(8),
        ("amd", "rx", "5600") => Some(6),
        ("amd", "rx", "580") => Some(8),
        ("amd", "rx", "480") => Some(8),
        _ => None,
    }
}

fn gpu_variant_tokens(modifier: &str) -> Vec<String> {
    let compact: String = modifier
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    match compact.as_str() {
        "" => vec!["base".into()],
        "super" => vec!["super".into()],
        "tisuper" | "superti" => vec!["super".into(), "ti".into()],
        "ti" => vec!["ti".into()],
        "xtx" => vec!["xtx".into()],
        "xt" => vec!["xt".into()],
        "gre" => vec!["gre".into()],
        other => vec![other.to_string()],
    }
}

fn gpu_variant_label(variant: &str) -> String {
    let tokens: Vec<&str> = variant.split('_').collect();
    let mut parts = Vec::new();
    if tokens.contains(&"ti") {
        parts.push("Ti");
    }
    if tokens.contains(&"super") {
        parts.push("SUPER");
    }
    if tokens.contains(&"xtx") {
        parts.push("XTX");
    } else if tokens.contains(&"xt") {
        parts.push("XT");
    }
    if tokens.contains(&"gre") {
        parts.push("GRE");
    }
    parts.join(" ")
}

fn parse_gpu_identity(
    title: &str,
    attributes: &BTreeMap<String, Value>,
) -> Option<ProductIdentity> {
    let captures = GPU_MODEL_RE.captures(title)?;
    let family = captures[1].to_lowercase();
    let generation = captures[2].to_string();
    let modifier = captures
        .get(3)
        .map(|value| value.as_str().to_string())
        .unwrap_or_default();
    let brand = if family == "rx" { "amd" } else { "nvidia" };
    let variant_tokens = gpu_variant_tokens(&modifier);
    let variant = variant_from_tokens(&variant_tokens);
    let mut identity = empty_identity();
    identity.category = "gpu".into();
    identity.brand = Some(brand.into());
    identity.family = Some(family.clone());
    identity.generation = Some(generation.clone());
    identity.variant = variant.clone();
    identity.format = Some(gpu_format(title).into());
    identity.board_vendor = gpu_board_vendor(title, attributes);

    let title_values = storage_values(title);
    let mut values: std::collections::HashSet<u32> = title_values.iter().copied().collect();
    let title_ambiguous = values.len() > 1;
    let mut attr_storage = None;
    let mut attr_ambiguous = false;
    if let Some(capacity) = attribute_by_key(
        attributes,
        &[
            "видеопамят",
            "video_memory",
            "gpu_memory",
            "capacity",
            "память",
        ],
    ) {
        let (parsed, multi) = parse_capacity_attribute(&capacity);
        attr_storage = parsed;
        attr_ambiguous = multi;
        if let Some(parsed) = parsed {
            values.insert(parsed);
        }
    }
    let storage = if title_ambiguous || attr_ambiguous {
        identity.exclusion = Some("ambiguous_storage".into());
        attr_storage
    } else if values.len() == 1 {
        let value = *values.iter().next().expect("one value");
        if let (Some(attr), Some(title_value)) = (attr_storage, title_values.first().copied())
            && attr != title_value
        {
            identity.exclusion = Some("storage_conflict".into());
        }
        Some(value)
    } else {
        default_gpu_vram(brand, &family, &generation, &variant)
    };
    identity.storage_gb = storage;

    let brand_label = if brand == "amd" { "AMD" } else { "NVIDIA" };
    let family_label = match family.as_str() {
        "rtx" => "GeForce RTX",
        "gtx" => "GeForce GTX",
        "rx" => "Radeon RX",
        _ => "GPU",
    };
    let modifier_label = gpu_variant_label(&variant);
    identity.display_name = if modifier_label.is_empty() {
        format!("{brand_label} {family_label} {generation}")
    } else {
        format!("{brand_label} {family_label} {generation} {modifier_label}")
    };
    Some(identity)
}

fn parse_samsung(text: &str, token_list: &[String]) -> Option<ProductIdentity> {
    let mut identity = empty_identity();
    identity.brand = Some("samsung".into());
    identity.category = "smartphone".into();
    let normalized = normalize_model_text(text);
    let tokens = normalized_tokens(&normalized);
    let has_plus = PLUS_ATTACHED_RE.is_match(text)
        || plus_sign_variant(text)
        || token_list.iter().any(|t| t == "plus" || t == "плюс")
        || tokens.iter().any(|t| t == "plus");
    let mut generation = None;
    let mut family = None;
    let mut variant_tokens: Vec<String> = Vec::new();
    // Galaxy Z Fold/Flip
    if let Some(captures) = Regex::new(r"(?i)\b(?:z\s*)?(fold|flip)\s*(\d{1,2})\b")
        .ok()
        .and_then(|regex| regex.captures(&normalized))
    {
        family = Some(if captures[1].eq_ignore_ascii_case("fold") {
            "galaxy_z_fold".to_string()
        } else {
            "galaxy_z_flip".to_string()
        });
        generation = Some(captures[2].to_string());
    }
    // Note series
    if generation.is_none()
        && let Some(captures) = Regex::new(r"(?i)\bnote\s*(\d{1,2})\b")
            .ok()
            .and_then(|regex| regex.captures(&normalized))
    {
        family = Some("galaxy_note".into());
        generation = Some(captures[1].to_string());
    }
    // S/A/M/F series
    if generation.is_none()
        && let Some(captures) = Regex::new(r"(?i)\b([safm])\s*(\d{1,2})\b")
            .ok()
            .and_then(|regex| regex.captures(&normalized))
    {
        let series = captures[1].to_lowercase();
        family = Some(format!("galaxy_{series}"));
        generation = Some(captures[2].to_string());
    }
    let family = family?;
    let generation = generation?;
    if has_plus {
        variant_tokens.push("plus".into());
    }
    for token in &tokens {
        if matches!(token.as_str(), "ultra" | "fe" | "lite" | "pro" | "edge") {
            variant_tokens.push(token.clone());
        }
    }
    identity.family = Some(family.clone());
    identity.generation = Some(generation.clone());
    identity.variant = variant_from_tokens(&variant_tokens);
    let series = family.trim_start_matches("galaxy_").to_uppercase();
    let mut name = match family.as_str() {
        "galaxy_note" => format!("Samsung Galaxy Note {generation}"),
        "galaxy_z_fold" => format!("Samsung Galaxy Z Fold {generation}"),
        "galaxy_z_flip" => format!("Samsung Galaxy Z Flip {generation}"),
        _ => format!("Samsung Galaxy {series}{generation}"),
    };
    if has_plus && !identity.variant.contains("plus") {
        name.push('+');
    } else if identity.variant.contains("plus") {
        name.push_str(" Plus");
    }
    if identity.variant.contains("ultra") {
        name.push_str(" Ultra");
    }
    if identity.variant.contains("pro") {
        name.push_str(" Pro");
    }
    if identity.variant.contains("fe") {
        name.push_str(" FE");
    }
    if identity.variant.contains("lite") {
        name.push_str(" Lite");
    }
    if identity.variant.contains("edge") {
        name.push_str(" Edge");
    }
    identity.display_name = name;
    Some(identity)
}

fn parse_apple_phone(text: &str, token_list: &[String]) -> Option<ProductIdentity> {
    let mut identity = empty_identity();
    identity.brand = Some("apple".into());
    identity.category = "smartphone".into();
    let normalized = normalize_model_text(text);
    let tokens = normalized_tokens(&normalized);
    let compact = Regex::new(r"(?i)\b(?:iphone)\s*[-]?\s*(\d{1,2}|xr|xs|x|se)\b")
        .ok()?
        .captures(&normalized)?;
    let raw_generation = compact[1].to_lowercase();
    let generation = match raw_generation.as_str() {
        "xr" => "xr".to_string(),
        "xs" => "xs".to_string(),
        "x" => "x".to_string(),
        "se" => {
            let year = Regex::new(r"(?i)\bse\s*(20\d{2})\b")
                .ok()
                .and_then(|regex| regex.captures(&normalized))
                .map(|c| c[1].to_string());
            year.map(|year| format!("se_{year}"))
                .unwrap_or_else(|| "se".into())
        }
        other => other.to_string(),
    };
    let has_plus = PLUS_ATTACHED_RE.is_match(text)
        || plus_sign_variant(text)
        || token_list.iter().any(|t| t == "plus" || t == "плюс")
        || tokens.iter().any(|t| t == "plus");
    let mut variant_tokens = Vec::new();
    if tokens.iter().any(|t| t == "pro") {
        variant_tokens.push("pro".into());
    }
    if tokens.iter().any(|t| t == "max") {
        variant_tokens.push("max".into());
    }
    if has_plus {
        variant_tokens.push("plus".into());
    }
    if tokens.iter().any(|t| t == "mini") {
        variant_tokens.push("mini".into());
    }
    if generation.starts_with("se") {
        variant_tokens.push("se".into());
    }
    identity.family = Some("iphone".into());
    identity.generation = Some(generation.clone());
    identity.variant = variant_from_tokens(&variant_tokens);
    let mut name = format!("Apple iPhone {}", generation.to_uppercase());
    if identity.variant.contains("pro") && identity.variant.contains("max") {
        name = format!("Apple iPhone {} Pro Max", generation.to_uppercase());
    } else if identity.variant.contains("pro") {
        name = format!("Apple iPhone {} Pro", generation.to_uppercase());
    } else if identity.variant.contains("plus") {
        name = format!("Apple iPhone {} Plus", generation.to_uppercase());
    } else if identity.variant.contains("mini") {
        name = format!("Apple iPhone {} mini", generation.to_uppercase());
    }
    identity.display_name = name;
    Some(identity)
}

fn parse_xiaomi_family(text: &str, token_list: &[String]) -> Option<ProductIdentity> {
    let normalized = normalize_model_text(text);
    let tokens = normalized_tokens(&normalized);
    let is_redmi = normalized.contains("redmi");
    let is_poco = normalized.contains("poco");
    let is_xiaomi = normalized.contains("xiaomi") || normalized.contains("xiomi");
    if !(is_redmi || is_poco || is_xiaomi) {
        return None;
    }
    let mut identity = empty_identity();
    identity.category = "smartphone".into();
    let has_plus = PLUS_ATTACHED_RE.is_match(text)
        || plus_sign_variant(text)
        || token_list.iter().any(|t| t == "plus" || t == "плюс")
        || tokens.iter().any(|t| t == "plus");
    let mut variant_tokens = Vec::new();
    for token in &tokens {
        if matches!(
            token.as_str(),
            "pro" | "ultra" | "max" | "gt" | "lite" | "prime" | "4g" | "5g" | "plus"
        ) {
            variant_tokens.push(token.clone());
        }
    }
    if has_plus && !variant_tokens.iter().any(|token| token == "plus") {
        variant_tokens.push("plus".into());
    }
    if is_redmi {
        identity.brand = Some("redmi".into());
        if let Some(captures) = Regex::new(r"(?i)\bnote\s*(\d{1,2})(?:\s*([a-z])\b)?")
            .ok()
            .and_then(|regex| regex.captures(&normalized))
        {
            identity.family = Some("redmi_note".into());
            identity.generation = Some(captures[1].to_string());
            if let Some(letter) = captures.get(2) {
                variant_tokens.push(letter.as_str().to_lowercase());
            }
        } else if let Some(captures) =
            Regex::new(r"(?i)\b(?:redmi)\s*([a-z])?\s*(\d{1,2})(?:\s*([a-z])\b)?")
                .ok()
                .and_then(|regex| regex.captures(&normalized))
        {
            if let Some(prefix) = captures.get(1) {
                let prefix = prefix.as_str().to_lowercase();
                identity.family = Some(format!("redmi_{prefix}"));
            } else {
                identity.family = Some("redmi".into());
            }
            identity.generation = Some(captures[2].to_string());
            if let Some(suffix) = captures.get(3) {
                variant_tokens.push(suffix.as_str().to_lowercase());
            }
        }
    } else if is_poco {
        identity.brand = Some("poco".into());
        if let Some(captures) = Regex::new(r"(?i)\bpoco\s*([xmfc])\s*(\d{1,2})(?:\s*([a-z])\b)?")
            .ok()
            .and_then(|regex| regex.captures(&normalized))
        {
            identity.family = Some(format!("poco_{}", captures[1].to_lowercase()));
            identity.generation = Some(captures[2].to_string());
            if let Some(letter) = captures.get(3) {
                variant_tokens.push(letter.as_str().to_lowercase());
            }
        }
    } else {
        identity.brand = Some("xiaomi".into());
        let mi = tokens.iter().any(|token| token == "mi");
        if let Some(captures) =
            Regex::new(r"(?i)\b(?:xiaomi|mi)\s*([a-z])?\s*(\d{1,2})(?:\s*([a-z])\b)?")
                .ok()
                .and_then(|regex| regex.captures(&normalized))
        {
            identity.family = Some(if mi {
                "xiaomi_mi".into()
            } else {
                "xiaomi".into()
            });
            identity.generation = Some(captures[2].to_string());
            if let Some(letter) = captures.get(3) {
                variant_tokens.push(letter.as_str().to_lowercase());
            }
        }
    }
    let family = identity.family.clone()?;
    let generation = identity.generation.clone()?;
    identity.variant = variant_from_tokens(&variant_tokens);
    let brand_name = match identity.brand.as_deref() {
        Some("redmi") => "Xiaomi Redmi",
        Some("poco") => "POCO",
        _ => "Xiaomi",
    };
    let family_suffix = family
        .strip_prefix("redmi_")
        .or_else(|| family.strip_prefix("poco_"))
        .unwrap_or("");
    let mut name = if family == "redmi_note" {
        format!("Xiaomi Redmi Note {generation}")
    } else if let Some(series) = family_suffix.strip_prefix("xiaomi_") {
        format!("{brand_name} {} {generation}", series.to_uppercase())
    } else if !family_suffix.is_empty() {
        format!("{brand_name} {} {generation}", family_suffix.to_uppercase())
    } else {
        format!("{brand_name} {generation}")
    };
    if has_plus && !identity.variant.contains("plus") {
        name.push('+');
    } else if identity.variant.contains("plus") {
        name.push_str(" Plus");
    }
    if identity.variant.contains("pro") {
        name.push_str(" Pro");
    }
    if identity.variant.contains("ultra") {
        name.push_str(" Ultra");
    }
    if identity.variant.contains("gt") {
        name.push_str(" GT");
    }
    if identity.variant.contains("max") {
        name.push_str(" Max");
    }
    if identity.variant.contains("lite") {
        name.push_str(" Lite");
    }
    if identity.variant.contains("5g") {
        name.push_str(" 5G");
    } else if identity.variant.contains("4g") {
        name.push_str(" 4G");
    }
    if let Some(letter) = variant_tokens
        .iter()
        .find(|token| token.len() == 1 && token.chars().all(|c| c.is_ascii_lowercase()))
    {
        name.push_str(&format!(" {}", letter.to_uppercase()));
    }
    identity.display_name = name;
    Some(identity)
}

fn parse_google_pixel(text: &str, token_list: &[String]) -> Option<ProductIdentity> {
    let normalized = normalize_model_text(text);
    if !normalized.contains("pixel") && !normalized.contains("piksel") {
        return None;
    }
    let captures = Regex::new(r"(?i)\bpixel\s*(\d{1,2})(?:\s*([a-z])\b)?")
        .ok()?
        .captures(&normalized)?;
    let tokens = normalized_tokens(&normalized);
    let mut identity = empty_identity();
    identity.brand = Some("google".into());
    identity.category = "smartphone".into();
    identity.family = Some("pixel".into());
    identity.generation = Some(captures[1].to_string());
    let has_plus = PLUS_ATTACHED_RE.is_match(text)
        || plus_sign_variant(text)
        || token_list.iter().any(|t| t == "plus" || t == "плюс")
        || tokens.iter().any(|t| t == "plus");
    let mut variant_tokens = Vec::new();
    if has_plus {
        variant_tokens.push("plus".into());
    }
    if let Some(letter) = captures.get(2) {
        variant_tokens.push(letter.as_str().to_lowercase());
    }
    for token in &tokens {
        if matches!(token.as_str(), "pro" | "xl" | "fold" | "a") {
            variant_tokens.push(token.clone());
        }
    }
    identity.variant = variant_from_tokens(&variant_tokens);
    let mut name = format!("Google Pixel {}", &captures[1]);
    if let Some(letter) = captures.get(2) {
        name.push_str(&letter.as_str().to_lowercase());
    }
    if identity.variant.contains("pro") {
        name.push_str(" Pro");
    } else if identity.variant.contains("xl") && captures.get(2).is_none() {
        name.push_str(" XL");
    } else if identity.variant.contains("fold") {
        name.push_str(" Fold");
    }
    identity.display_name = name;
    Some(identity)
}

fn parse_laptop_identity(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    latin: &str,
    token_list: &[String],
    brand: Option<&str>,
) -> Option<ProductIdentity> {
    let mut identity = empty_identity();
    identity.category = "laptop".into();
    identity.brand = brand.map(str::to_string);
    let _ = title;
    let lower = title.to_lowercase();
    let brand = brand?;
    let mut family = String::new();
    let mut generation = String::new();
    let mut variant_tokens: Vec<String> = Vec::new();
    if brand == "apple" {
        if latin.contains("macbook") || lower.contains("макбук") {
            family = if token_list.iter().any(|t| t == "air") {
                "macbook_air".into()
            } else if token_list.iter().any(|t| t == "pro" || t == "про") {
                "macbook_pro".into()
            } else {
                "macbook".into()
            };
            if let Some(captures) = Regex::new(r"(?i)\b(m[1-4](?:\s*(?:pro|max))?)\b")
                .ok()
                .and_then(|regex| regex.captures(latin))
            {
                identity.cpu = Some(
                    captures[1]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join("")
                        .to_lowercase(),
                );
            }
            let attribute_display = attribute_text(attributes);
            if let Some(captures) = DISPLAY_RE
                .captures(title)
                .or_else(|| DISPLAY_RE.captures(&attribute_display))
            {
                generation = format!("{}\"", &captures[1]);
            }
        }
    } else if brand == "lenovo" {
        if latin.contains("thinkpad") {
            family = "thinkpad".into();
            let cleaned = latin.replace("thinkpad", " ");
            if let Some(captures) = Regex::new(r"(?i)\b([txlpe])\s*(\d{1,3})\b")
                .ok()
                .and_then(|regex| regex.captures(&cleaned))
            {
                generation = format!("{}{}", captures[1].to_lowercase(), &captures[2]);
            }
            if latin.contains("x1 carbon") {
                generation = "x1_carbon".into();
            }
            if let Some(captures) = GEN_RE.captures(latin) {
                variant_tokens.push(format!("g{}", &captures[1]));
            }
            if latin.contains("yoga") {
                variant_tokens.push("yoga".into());
            }
        } else if lower.contains("ideapad") || latin.contains("ideapad") {
            family = "ideapad".into();
        } else if lower.contains("legion") || latin.contains("legion") {
            family = "legion".into();
        } else if lower.contains("thinkbook") || latin.contains("thinkbook") {
            family = "thinkbook".into();
        } else {
            family = "lenovo".into();
        }
        if generation.is_empty()
            && let Some(captures) =
                Regex::new(r"(?i)\b(?:ideapad|legion|thinkbook|yoga|loq)\s*(\d{1,2}[a-z]?)\b")
                    .ok()
                    .and_then(|regex| regex.captures(latin))
        {
            generation = captures[1].to_lowercase();
        }
    } else {
        // Other laptop families: find a series word and model number.
        let series = [
            ("pavilion", "pavilion"),
            ("zenbook", "zenbook"),
            ("vivobook", "vivobook"),
            ("aspire", "aspire"),
            ("latitude", "latitude"),
            ("inspiron", "inspiron"),
            ("xps", "xps"),
            ("katana", "katana"),
            ("modern", "modern"),
            ("prestige", "prestige"),
            ("rog", "rog"),
            ("tuf", "tuf"),
            ("macbook", "macbook"),
        ]
        .iter()
        .find(|(needle, _)| latin.contains(needle));
        if let Some((_, name)) = series {
            family = (*name).into();
        } else {
            family = brand.to_string();
        }
        if let Some(captures) = Regex::new(r"(?i)\b(?:pavilion|zenbook|vivobook|aspire|latitude|inspiron|xps|katana|modern|prestige|rog|tuf|hp|dell|acer|asus|msi)\s*(\d{1,4}[a-z]?)\b")
            .ok()
            .and_then(|regex| regex.captures(latin))
        {
            generation = captures[1].to_lowercase();
        }
    }
    if family.is_empty() {
        family = brand.to_string();
    }
    if let Some(captures) = CPU_RE.captures(latin) {
        identity.cpu = Some(
            captures[1]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("")
                .to_lowercase(),
        );
    }
    if identity.cpu.is_none() {
        identity.cpu = attribute_by_key(attributes, &["cpu", "processor", "процессор"])
            .map(|value| value.to_lowercase().replace(' ', ""));
    }
    if let Some(captures) = GPU_RE.captures(latin) {
        identity.gpu = Some(
            captures[1]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join("")
                .to_lowercase(),
        );
    }
    if identity.gpu.is_none() {
        identity.gpu = attribute_by_key(attributes, &["gpu", "видеокарт", "graphics"])
            .map(|value| value.to_lowercase().replace(' ', ""));
    }
    if brand == "apple"
        && family.starts_with("macbook")
        && generation.is_empty()
        && let Some(cpu) = identity.cpu.as_ref()
    {
        generation = cpu.clone();
    }
    if generation.trim().is_empty() {
        // A vague "ThinkPad" or "Lenovo laptop" without an exact series is
        // too ambiguous to take part in exact-model market comparison.
        return None;
    }
    let (storage, ram, _, _) = storage_and_ram(title, attributes, true);
    identity.storage_gb = storage;
    identity.ram_gb = ram;
    identity.family = Some(family.clone());
    identity.generation = Some(generation.clone());
    identity.variant = variant_from_tokens(&variant_tokens);
    let brand_name = match brand {
        "hp" => "HP",
        "msi" => "MSI",
        "dell" => "Dell",
        "acer" => "Acer",
        "asus" => "ASUS",
        "apple" => "Apple",
        "lenovo" => "Lenovo",
        other => other,
    };
    let mut name = format!("{brand_name} {}", family.replace('_', " "));
    if !generation.is_empty() {
        name.push_str(&format!(" {}", generation.to_uppercase()));
    }
    identity.display_name = name;
    Some(identity)
}

fn parse_generic_phone(brand: Option<&str>, token_list: &[String]) -> Option<ProductIdentity> {
    let brand = brand?;
    let mut identity = empty_identity();
    identity.category = "smartphone".into();
    identity.brand = Some(brand.to_string());
    let mut model_tokens: Vec<String> = Vec::new();
    for token in token_list {
        if NOISE_TOKENS.contains(&token.as_str()) {
            continue;
        }
        if token.chars().all(|character| character.is_ascii_digit()) {
            let number: i64 = token.parse().unwrap_or(0);
            // Standalone large numbers/units were stripped by tokenization.
            if (32..=2048).contains(&number) {
                continue;
            }
        }
        if STORAGE_UNIT_RE.is_match(token) || SLASH_MEMORY_RE.is_match(token) {
            continue;
        }
        if token.starts_with('+') {
            continue;
        }
        model_tokens.push(token.clone());
    }
    // Drop brand words from model tokens.
    let brand_words: &[&str] = match brand {
        "xiaomi" => &["xiaomi", "сяоми", "mi"],
        "redmi" => &["redmi", "редми"],
        "poco" => &["poco", "поко"],
        "google" => &["google", "pixel"],
        "apple" => &["apple", "iphone", "айфон"],
        "samsung" => &["samsung", "самсунг", "galaxy"],
        _ => &[],
    };
    model_tokens.retain(|token| !brand_words.contains(&token.as_str()));
    if model_tokens.is_empty() {
        return None;
    }
    // Require at least one model code with a digit for cautious comparison.
    if !model_tokens
        .iter()
        .any(|token| token.chars().any(|c| c.is_ascii_digit()))
    {
        return None;
    }
    identity.family = Some(model_tokens.first().cloned().unwrap_or_default());
    identity.generation = model_tokens.get(1).cloned();
    identity.variant = variant_from_tokens(&model_tokens);
    identity.display_name = format!(
        "{} {}",
        match brand {
            "google" => "Google",
            "huawei" => "Huawei",
            "honor" => "Honor",
            "oppo" => "OPPO",
            "vivo" => "vivo",
            "realme" => "realme",
            "oneplus" => "OnePlus",
            "nokia" => "Nokia",
            "motorola" => "Motorola",
            "sony" => "Sony",
            "zte" => "ZTE",
            "infinix" => "Infinix",
            "tecno" => "Tecno",
            other => other,
        },
        model_tokens.join(" ").to_uppercase()
    );
    Some(identity)
}

fn finalize_identity(listing: &Listing, mut identity: ProductIdentity) -> ProductIdentity {
    let title = listing.title.as_str();
    let is_laptop = identity.category == "laptop";
    let is_gpu = identity.category == "gpu";
    let (storage, ram, conflict, ambiguous) = if is_gpu {
        (identity.storage_gb, None, false, false)
    } else {
        storage_and_ram(title, &listing.attributes, is_laptop)
    };
    identity.storage_gb = storage;
    identity.ram_gb = ram;
    identity.condition = condition_of(title, &listing.attributes);
    if conflict {
        identity.exclusion = Some("storage_conflict".into());
    } else if ambiguous {
        identity.exclusion = Some("ambiguous_storage".into());
    }
    if identity.category == "smartphone"
        && identity.storage_gb.is_none()
        && identity.exclusion.is_none()
    {
        identity.exclusion = Some("unknown_storage".into());
    }
    if identity.category == "laptop" && identity.storage_gb.is_none() {
        identity.exclusion = Some("unknown_storage".into());
    }
    if is_gpu && identity.storage_gb.is_none() && identity.exclusion.is_none() {
        identity.exclusion = Some("unknown_storage".into());
    }
    let base = identity
        .brand
        .as_ref()
        .zip(identity.family.as_ref())
        .map(|(brand, family)| {
            format!(
                "{}:{}:{}:{}",
                identity.category,
                brand,
                family,
                identity.generation.clone().unwrap_or_default()
            )
        });
    // Laptops additionally scope by CPU/RAM/storage in the exact key;
    // GPUs by form factor, VRAM and modification.
    let model = base.as_ref().map(|base| {
        let mut parts = vec![base.clone()];
        if is_laptop {
            if let Some(cpu) = &identity.cpu {
                parts.push(format!("cpu={cpu}"));
            }
            if let Some(gpu) = &identity.gpu {
                parts.push(format!("gpu={gpu}"));
            }
            if let Some(ram) = identity.ram_gb {
                parts.push(format!("ram={ram}"));
            }
            if let Some(storage) = identity.storage_gb {
                parts.push(format!("storage={storage}"));
            }
        } else if is_gpu {
            parts.push(format!(
                "format={}",
                identity.format.as_deref().unwrap_or("desktop")
            ));
            if let Some(storage) = identity.storage_gb {
                parts.push(format!("storage={storage}"));
            }
        } else if let Some(storage) = identity.storage_gb {
            parts.push(format!("storage={storage}"));
        }
        if identity.variant != "base" {
            parts.push(format!("variant={}", identity.variant));
        }
        parts.join("|")
    });
    identity.base_model_key = base;
    identity.model_key = model;
    // Multiple different products in one title cannot shape any median.
    if has_multiple_models(title, &identity) {
        identity.multiple_models = true;
        identity.exclusion = Some("multiple_models".into());
    }
    if listing.market_eligible == Some(false) && identity.exclusion.is_none() {
        identity.exclusion = Some("legacy_ineligible".into());
    }
    if let Some(reason) = crate::listing::market_candidate_exclusion(title, &listing.description)
        && identity.exclusion.is_none()
    {
        identity.exclusion = Some(reason.into());
    }
    if title.trim().is_empty() {
        identity.display_name = "Товар".into();
    }
    identity
}

fn has_multiple_models(title: &str, identity: &ProductIdentity) -> bool {
    let latin = latinize_lookalikes(title);
    let lower = title.to_lowercase();
    if identity.category == "gpu" {
        let mut models = std::collections::HashSet::new();
        for captures in GPU_MODEL_RE.captures_iter(title) {
            let family = captures[1].to_lowercase();
            let generation = captures[2].to_string();
            let modifier = captures
                .get(3)
                .map(|value| value.as_str().to_lowercase().replace(' ', ""))
                .unwrap_or_default();
            models.insert(format!("{family}{generation}{modifier}"));
        }
        if models.len() > 1 {
            return true;
        }
        let has_nvidia =
            matches!(identity.brand.as_deref(), Some("nvidia")) && lower.contains("amd");
        if has_nvidia {
            return true;
        }
    }
    let mut brands: Vec<&str> = Vec::new();
    if lower.contains("samsung") || lower.contains("самсунг") || latin.contains("galaxy") {
        brands.push("samsung");
    }
    if lower.contains("iphone") || lower.contains("айфон") {
        brands.push("apple");
    }
    if lower.contains("redmi") || lower.contains("редми") {
        brands.push("redmi");
    }
    if lower.contains("poco") || lower.contains("поко") {
        brands.push("poco");
    }
    if lower.contains("xiaomi") || lower.contains("сяоми") || lower.contains("ксяоми") {
        brands.push("xiaomi");
    }
    if lower.contains("pixel") || lower.contains("google") || lower.contains("гугл") {
        brands.push("google");
    }
    if lower.contains("huawei") || lower.contains("хуавей") {
        brands.push("huawei");
    }
    if lower.contains("honor") || lower.contains("хонор") {
        brands.push("honor");
    }
    brands.sort_unstable();
    brands.dedup();
    // Redmi/Poco/Xiaomi are the same phone family; do not treat their
    // co-occurrence as two models.
    let distinct_phone_brands: Vec<&str> = brands
        .into_iter()
        .filter(|brand| {
            !matches!(*brand, "redmi" | "poco" | "xiaomi")
                || !matches!(identity.brand.as_deref(), Some("xiaomi" | "redmi" | "poco"))
        })
        .collect();
    if distinct_phone_brands.len() > 1 {
        return true;
    }
    if identity.category == "smartphone" {
        // The same model repeated in one title with different modifiers is
        // ambiguous: "S24 и S24 Ultra" must not be treated as an Ultra.
        let segments: Vec<String> = Regex::new(r"(?i)\s+(?:и|или)\s+|/|,|;|\|")
            .expect("valid regex")
            .split(&lower)
            .map(normalize_model_text)
            .collect();
        if identity.brand.as_deref() == Some("samsung") {
            let mut signatures = std::collections::HashSet::new();
            for segment in &segments {
                if let Some(captures) = SAMSUNG_MODEL_RE.captures(segment) {
                    let series = captures[1].to_lowercase();
                    let generation = captures[2].to_string();
                    let tokens = normalized_tokens(segment);
                    let mut variants: Vec<&str> = Vec::new();
                    for token in &tokens {
                        if matches!(
                            token.as_str(),
                            "ultra" | "fe" | "lite" | "pro" | "edge" | "plus"
                        ) {
                            variants.push(token.as_str());
                        }
                    }
                    if plus_sign_variant(segment) && !variants.contains(&"plus") {
                        variants.push("plus");
                    }
                    variants.sort_unstable();
                    signatures.insert(format!("{series}{generation}|{}", variants.join("_")));
                }
            }
            if signatures.len() > 1 {
                return true;
            }
        }
        if identity.brand.as_deref() == Some("apple") {
            let mut signatures = std::collections::HashSet::new();
            for segment in &segments {
                if let Some(captures) = IPHONE_MODEL_RE.captures(segment) {
                    let generation = captures[1].to_lowercase();
                    let tokens = normalized_tokens(segment);
                    let mut variants: Vec<&str> = Vec::new();
                    for token in &tokens {
                        if matches!(token.as_str(), "pro" | "max" | "plus" | "mini") {
                            variants.push(token.as_str());
                        }
                    }
                    if plus_sign_variant(segment) && !variants.contains(&"plus") {
                        variants.push("plus");
                    }
                    variants.sort_unstable();
                    signatures.insert(format!("{generation}|{}", variants.join("_")));
                }
            }
            if signatures.len() > 1 {
                return true;
            }
        }
        // Two different Samsung series/generations, e.g. "S24 и A55".
        if identity.brand.as_deref() == Some("samsung") {
            let mut models = std::collections::HashSet::new();
            if let Ok(regex) = Regex::new(r"(?i)\b(?:galaxy\s+)?([safm])\s*(\d{1,2})\b") {
                for captures in regex.captures_iter(&latin) {
                    let series = captures[1].to_lowercase();
                    let generation = captures[2].to_string();
                    models.insert(format!("{series}{generation}"));
                }
            }
            if let Ok(regex) = Regex::new(r"(?i)\bnote\s*(\d{1,2})\b")
                && let Some(captures) = regex.captures(&latin)
            {
                models.insert(format!("note{}", &captures[1]));
            }
            if models.len() > 1 {
                return true;
            }
        }
        if identity.brand.as_deref() == Some("apple")
            && let Ok(regex) = Regex::new(r"(?i)(?:iphone|айфон)\s*(\d{1,2})")
            && regex.captures_iter(&lower).count() > 1
        {
            let mut gens = std::collections::HashSet::new();
            for captures in regex.captures_iter(&lower) {
                gens.insert(captures[1].to_string());
            }
            if gens.len() > 1 {
                return true;
            }
        }
    }
    false
}

/// Recognizes a listing into a normalized product identity.
pub fn recognize(listing: &Listing) -> ProductIdentity {
    let mut identity = empty_identity();
    identity.display_name = listing.title.trim().to_string();
    let title = listing.title.as_str();
    let (brand, category, latin) = brand_from_text_and_attrs(title, &listing.attributes);
    let token_list = tokens(title);
    if category == "laptop" {
        if let Some(parsed) = parse_laptop_identity(
            title,
            &listing.attributes,
            &latin,
            &token_list,
            brand.as_deref(),
        ) {
            identity = parsed;
        } else {
            identity.brand = brand;
            identity.category = "laptop".into();
            identity.display_name = title.trim().to_string();
        }
    } else if category == "gpu" {
        if let Some(parsed) = parse_gpu_identity(title, &listing.attributes) {
            identity = parsed;
        } else {
            identity.brand = brand;
            identity.category = "gpu".into();
            identity.display_name = title.trim().to_string();
        }
    } else if category == "smartphone" {
        let parsed = match brand.as_deref() {
            Some("samsung") => parse_samsung(title, &token_list),
            Some("apple") => parse_apple_phone(title, &token_list),
            Some("xiaomi") | Some("redmi") | Some("poco") => {
                parse_xiaomi_family(title, &token_list)
            }
            Some("google") => parse_google_pixel(title, &token_list),
            _ => None,
        };
        if let Some(mut parsed) = parsed {
            if parsed.brand.is_none() {
                parsed.brand = brand.clone();
            }
            identity = parsed;
        } else if let Some(parsed) = parse_generic_phone(brand.as_deref(), &token_list) {
            identity = parsed;
        } else {
            identity.brand = brand;
            identity.category = "smartphone".into();
            identity.display_name = title.trim().to_string();
        }
    } else {
        // Cautious exact matching for other categories.
        identity.brand = brand;
        identity.category = category;
        let mut model_tokens = Vec::new();
        for token in &token_list {
            if NOISE_TOKENS.contains(&token.as_str()) {
                continue;
            }
            if token.chars().all(|c| c.is_ascii_digit()) && token.len() >= 2 {
                continue;
            }
            model_tokens.push(token.clone());
        }
        if model_tokens.len() >= 2 {
            identity.family = model_tokens.first().cloned();
            identity.generation = Some(model_tokens[1..].join("_"));
            identity.display_name = model_tokens.join(" ");
        }
    }
    finalize_identity(listing, identity)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(title: &str, attrs: Value) -> Listing {
        Listing {
            url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
            title: title.into(),
            attributes: attrs
                .as_object()
                .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    #[test]
    fn recognizes_s24_spellings_as_one_model() {
        let samples = [
            (
                "Samsung S24 5G 8/128",
                serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
            ),
            (
                "Samsung Galaxy S24 128GB",
                serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
            ),
            (
                "Самсунг С24 128 ГБ",
                serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
            ),
            (
                "Galaxy S24 8+128GB",
                serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
            ),
        ];
        let mut keys = Vec::new();
        for (title, attrs) in samples {
            let identity = recognize(&listing(title, attrs));
            assert_eq!(identity.brand.as_deref(), Some("samsung"), "{title}");
            assert_eq!(identity.family.as_deref(), Some("galaxy_s"), "{title}");
            assert_eq!(identity.generation.as_deref(), Some("24"), "{title}");
            assert_eq!(identity.storage_gb, Some(128), "{title}");
            assert_eq!(identity.variant, "base", "{title}");
            assert_eq!(identity.exclusion, None, "{title}");
            keys.push(identity.model_key.unwrap());
        }
        assert!(keys.windows(2).all(|pair| pair[0] == pair[1]), "{keys:?}");
    }

    #[test]
    fn separates_variants_and_storage_and_other_series() {
        let base = recognize(&listing(
            "Samsung Galaxy S24 128GB",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ));
        for other in [
            "Samsung Galaxy S24 256GB",
            "Samsung Galaxy S24+ 128GB",
            "Samsung Galaxy S24 Ultra 128GB",
            "Samsung Galaxy S24 FE 128GB",
            "Samsung Galaxy S23 128GB",
            "Samsung Galaxy A55 128GB",
        ] {
            let capacity = if other.contains("256GB") {
                "256 Гб"
            } else {
                "128 Гб"
            };
            let identity = recognize(&listing(
                other,
                serde_json::json!({"state": "Б/у", "capacity": capacity}),
            ));
            assert_eq!(identity.exclusion, None, "{other}");
            assert_ne!(identity.model_key, base.model_key, "{other}");
        }
    }

    #[test]
    fn recognizes_apple_xiaomi_pixel_and_laptops() {
        let iphone = recognize(&listing(
            "Apple iPhone 15 Pro Max 256 ГБ",
            serde_json::json!({"capacity": "256 Гб", "state": "Б/у"}),
        ));
        assert_eq!(iphone.brand.as_deref(), Some("apple"));
        assert_eq!(iphone.generation.as_deref(), Some("15"));
        assert_eq!(iphone.variant, "max_pro");
        assert_eq!(iphone.storage_gb, Some(256));

        let redmi = recognize(&listing(
            "Xiaomi Redmi Note 13 Pro 8/256",
            serde_json::json!({"state": "Б/у", "capacity": "256 Гб"}),
        ));
        assert_eq!(redmi.brand.as_deref(), Some("redmi"));
        assert_eq!(redmi.family.as_deref(), Some("redmi_note"));
        assert_eq!(redmi.generation.as_deref(), Some("13"));
        assert_eq!(redmi.ram_gb, Some(8));
        assert_eq!(redmi.storage_gb, Some(256));

        let pixel = recognize(&listing(
            "Google Pixel 8a 128GB",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ));
        assert_eq!(pixel.family.as_deref(), Some("pixel"));
        assert_eq!(pixel.variant, "a");
        let pixel_pro = recognize(&listing(
            "Google Pixel 8 Pro 128GB",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ));
        assert_ne!(pixel.model_key, pixel_pro.model_key);

        let laptop = recognize(&listing(
            "Lenovo ThinkPad T14 Gen 2 i7-1165G7 16/512 SSD",
            serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"}),
        ));
        assert_eq!(laptop.category, "laptop");
        assert_eq!(laptop.family.as_deref(), Some("thinkpad"));
        assert_eq!(laptop.generation.as_deref(), Some("t14"));
        assert!(laptop.cpu.as_deref().unwrap_or_default().contains("i7"));
        assert_eq!(laptop.ram_gb, Some(16));
        assert_eq!(laptop.storage_gb, Some(512));
    }

    #[test]
    fn rejects_ambiguous_configs_and_understands_negations() {
        let attrs = serde_json::json!({"state": "Б/у", "capacity": "128 Гб"});
        let dual_series = recognize(&listing("Samsung S24 и A55 8/128", attrs.clone()));
        assert_eq!(dual_series.exclusion.as_deref(), Some("multiple_models"));
        let dual_storage = recognize(&listing("Samsung S24 8/128 12/256", attrs.clone()));
        assert_eq!(dual_storage.exclusion.as_deref(), Some("ambiguous_storage"));

        for title in [
            "Samsung Galaxy S24 128GB без трещин",
            "Samsung Galaxy S24 128GB без обмена",
            "Samsung Galaxy S24 128GB без ремонта",
        ] {
            let identity = recognize(&listing(title, attrs.clone()));
            assert_eq!(identity.exclusion, None, "{title}");
        }
        let damaged = recognize(&listing(
            "Samsung Galaxy S24 128GB с трещиной",
            attrs.clone(),
        ));
        assert_eq!(damaged.exclusion.as_deref(), Some("damaged_or_bait"));
        let installment = recognize(&listing("Samsung Galaxy S24 128GB в рассрочку 7000", attrs));
        assert_eq!(
            installment.exclusion.as_deref(),
            Some("installment_or_service")
        );
    }

    #[test]
    fn normalizes_cyrillic_iphone_and_distinguishes_laptop_generations_gpu_and_network() {
        let attrs = serde_json::json!({"state": "Б/у", "capacity": "256 Гб"});
        let latin = recognize(&listing("Apple iPhone 15 Pro Max 256GB", attrs.clone()));
        let cyrillic = recognize(&listing("Айфон 15 Про Макс 256 ГБ", attrs));
        assert_eq!(cyrillic.brand.as_deref(), Some("apple"));
        assert_eq!(latin.variant, cyrillic.variant);
        assert_eq!(latin.generation, cyrillic.generation);
        assert_eq!(latin.model_key, cyrillic.model_key);

        let laptop_attrs = serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"});
        let gen1 = recognize(&listing(
            "Lenovo ThinkPad T14 Gen 1 i5-1135G7 16/512",
            laptop_attrs.clone(),
        ));
        let gen4 = recognize(&listing(
            "Lenovo ThinkPad T14 Gen 4 i5-1135G7 16/512",
            laptop_attrs.clone(),
        ));
        assert_eq!(gen1.family.as_deref(), Some("thinkpad"));
        assert_eq!(gen1.generation.as_deref(), Some("t14"));
        assert_ne!(gen1.model_key, gen4.model_key);

        let vague = recognize(&listing("Lenovo ThinkPad i5 16/512", laptop_attrs.clone()));
        assert!(!vague.comparable(), "vague ThinkPad must not enter market");
        assert_eq!(vague.model_key, None);

        let gpu1 = recognize(&listing(
            "Lenovo Legion 5 RTX 4060 16/512",
            laptop_attrs.clone(),
        ));
        let gpu2 = recognize(&listing("Lenovo Legion 5 RTX 4070 16/512", laptop_attrs));
        assert_eq!(gpu1.gpu.as_deref(), Some("rtx4060"));
        assert_ne!(gpu1.model_key, gpu2.model_key);
        assert_eq!(gpu1.generation.as_deref(), Some("5"));

        let redmi_attrs = serde_json::json!({"state": "Б/у", "capacity": "256 Гб"});
        let redmi4 = recognize(&listing(
            "Xiaomi Redmi Note 13 Pro 4G 8/256",
            redmi_attrs.clone(),
        ));
        let redmi5 = recognize(&listing("Xiaomi Redmi Note 13 Pro 5G 8/256", redmi_attrs));
        assert_ne!(redmi4.model_key, redmi5.model_key);
        assert!(redmi4.variant.contains("4g"));
        assert!(redmi5.variant.contains("5g"));

        // A year next to "г" and "32:GB:ОЗУ" must not be read as a
        // 7/2026 GB config: the listing has no proven storage and is excluded.
        let year_listing = recognize(&listing(
            "Новый Сенсорный ThinkPad T14/ Ultra 7 / 2026г/ 32:GB:Озу",
            serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"}),
        ));
        assert_eq!(year_listing.storage_gb, None);
        assert_eq!(year_listing.ram_gb, Some(32));
        assert_eq!(year_listing.generation.as_deref(), Some("t14"));
        assert_eq!(year_listing.exclusion.as_deref(), Some("unknown_storage"));
        assert!(
            !year_listing
                .model_key
                .as_deref()
                .unwrap_or_default()
                .contains("2026")
        );
    }

    #[test]
    fn recognizes_gpu_models_vendors_vram_formats_and_spellings() {
        let attrs = serde_json::json!({"state": "Б/у", "subcategory": "Видеокарты"});
        let rtx3060 = recognize(&listing("ASUS RTX 3060 8GB", attrs.clone()));
        let rtx3070 = recognize(&listing("ASUS RTX 3070 8GB", attrs.clone()));
        let rtx4060 = recognize(&listing("ASUS RTX 4060 8GB", attrs.clone()));
        assert_eq!(rtx3060.category, "gpu");
        assert_eq!(rtx3060.brand.as_deref(), Some("nvidia"));
        assert_eq!(rtx3060.family.as_deref(), Some("rtx"));
        assert_eq!(rtx3060.generation.as_deref(), Some("3060"));
        assert_eq!(rtx3060.storage_gb, Some(8));
        assert_eq!(rtx3060.board_vendor.as_deref(), Some("ASUS"));
        assert_ne!(rtx3060.model_key, rtx3070.model_key);
        assert_ne!(rtx3070.model_key, rtx4060.model_key);
        assert_ne!(rtx3060.model_key, rtx4060.model_key);
        assert_eq!(rtx3060.base_model_key, Some("gpu:nvidia:rtx:3060".into()));
        assert!(
            !rtx3060
                .model_key
                .as_deref()
                .unwrap_or_default()
                .contains("asus"),
            "board vendor must not split comparable cards"
        );
        let palit3060 = recognize(&listing("Palit RTX 3060 8GB", attrs.clone()));
        assert_eq!(rtx3060.model_key, palit3060.model_key);
        assert!(rtx3060.display_label().contains("ASUS"));
        assert!(rtx3060.display_label().contains("RTX 3060"));
        assert!(rtx3060.display_label().contains("8 ГБ"));

        for title in [
            "RTX3080 10GB",
            "ASUS RTX 3080 OC 10 Gb",
            "Palit RTX 3080 GamingPro 10GB",
        ] {
            let identity = recognize(&listing(title, attrs.clone()));
            assert_eq!(identity.generation.as_deref(), Some("3080"), "{title}");
            assert_eq!(identity.storage_gb, Some(10), "{title}");
        }
        for title in ["RTX 3080 12GB", "Rtx3080 12 гб"] {
            let identity = recognize(&listing(title, attrs.clone()));
            assert_eq!(identity.storage_gb, Some(12), "{title}");
            assert!(identity.comparable(), "{title}: {:?}", identity.exclusion);
        }
        let bare3080 = recognize(&listing("Видеокарта Rtx3080", attrs.clone()));
        assert_eq!(bare3080.storage_gb, None);
        assert_eq!(bare3080.exclusion.as_deref(), Some("unknown_storage"));
        assert!(!bare3080.comparable());

        let rx6800xt = recognize(&listing(
            "Новая Видеокарта AMD Radeon RX 6800XT 16GB",
            serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"}),
        ));
        assert_eq!(rx6800xt.brand.as_deref(), Some("amd"));
        assert_eq!(rx6800xt.family.as_deref(), Some("rx"));
        assert_eq!(rx6800xt.generation.as_deref(), Some("6800"));
        assert_eq!(rx6800xt.variant, "xt");
        assert_eq!(rx6800xt.storage_gb, Some(16));
        assert_eq!(rx6800xt.condition.as_deref(), Some("new"));
        assert_eq!(rx6800xt.format.as_deref(), Some("desktop"));
        assert!(rx6800xt.display_label().contains("RX 6800 XT"));

        let rx6700xt = recognize(&listing(
            "Gigabyte rx 6700 xt gaming oc 12gb видеокарта",
            attrs.clone(),
        ));
        assert_eq!(rx6700xt.generation.as_deref(), Some("6700"));
        assert_eq!(rx6700xt.variant, "xt");
        assert_eq!(rx6700xt.storage_gb, Some(12));
        assert_eq!(rx6700xt.board_vendor.as_deref(), Some("Gigabyte"));
        let rx7700xt = recognize(&listing("ASUS RX 7700 XT 12GB", attrs.clone()));
        assert_ne!(rx6700xt.model_key, rx7700xt.model_key);

        let rtx4060ti = recognize(&listing(
            "Новая Игровая Видеокарта RTX 4060TI Gigabyte",
            serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"}),
        ));
        assert_eq!(rtx4060ti.variant, "ti");
        assert_eq!(rtx4060ti.generation.as_deref(), Some("4060"));
        assert_eq!(rtx4060ti.exclusion.as_deref(), Some("unknown_storage"));
        assert!(rtx4060ti.display_label().contains("RTX 4060 Ti"));
        let rtx4060ti_8 = recognize(&listing("RTX 4060 Ti 8GB", attrs.clone()));
        let rtx4060ti_16 = recognize(&listing("RTX 4060 Ti 16GB", attrs.clone()));
        assert_ne!(rtx4060ti_8.model_key, rtx4060ti_16.model_key);
        assert!(rtx4060ti_8.comparable());
        assert!(rtx4060ti_16.comparable());

        let super_ti = recognize(&listing("RTX 4070 Ti SUPER 16GB", attrs.clone()));
        assert!(super_ti.variant.contains("ti") && super_ti.variant.contains("super"));
        assert_ne!(
            super_ti.model_key,
            recognize(&listing("RTX 4070 Ti 12GB", attrs.clone())).model_key
        );

        let desktop = recognize(&listing("Gigabyte RTX 4060 8GB", attrs.clone()));
        let mobile = recognize(&listing(
            "Видеокарта для ноутбука RTX 4060 8GB",
            attrs.clone(),
        ));
        let external = recognize(&listing(
            "Внешняя видеокарта egpu RTX 4060 8GB",
            attrs.clone(),
        ));
        let prebuilt = recognize(&listing("Игровой компьютер RTX 4060 8GB", attrs.clone()));
        assert_eq!(desktop.format.as_deref(), Some("desktop"));
        assert_eq!(mobile.format.as_deref(), Some("mobile"));
        assert_eq!(external.format.as_deref(), Some("external"));
        assert_eq!(prebuilt.format.as_deref(), Some("prebuilt"));
        assert_ne!(desktop.model_key, mobile.model_key);
        assert_ne!(desktop.model_key, external.model_key);
        assert_ne!(desktop.model_key, prebuilt.model_key);

        let used = recognize(&listing(
            "Видеокарта Palit RTX 3080 GamingPro OC 12GB",
            attrs.clone(),
        ));
        assert_eq!(used.condition.as_deref(), Some("used"));
        assert_eq!(used.board_vendor.as_deref(), Some("Palit"));

        let laptop_specs = recognize(&listing(
            "Lenovo ThinkPad P1 Gen 4 | Core i7 / 16 / 512 / RTX A2000 / Экран 16\"",
            serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"}),
        ));
        assert_eq!(laptop_specs.category, "laptop");
        assert_eq!(laptop_specs.family.as_deref(), Some("thinkpad"));
        assert_eq!(laptop_specs.generation.as_deref(), Some("p1"));
        assert_eq!(laptop_specs.ram_gb, Some(16), "{laptop_specs:?}");
        assert_eq!(laptop_specs.storage_gb, Some(512), "{laptop_specs:?}");
        assert!(
            !laptop_specs
                .model_key
                .as_deref()
                .unwrap_or_default()
                .contains("ram=7"),
            "{laptop_specs:?}"
        );
    }

    #[test]
    fn recognizes_attached_phone_variants_and_excludes_mixed_versions() {
        let apple_attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Apple"
        });
        let plain = recognize(&listing("Apple iPhone 13 128GB", apple_attrs.clone()));
        for (title, expected) in [
            ("Айфон 13про 128г ёмкость 100%", "pro"),
            ("iPhone 13Pro 128GB", "pro"),
            ("iPhone 13 promax", "max_pro"),
            ("iPhone 13 Pro Max 128GB", "max_pro"),
        ] {
            let identity = recognize(&listing(title, apple_attrs.clone()));
            assert_eq!(identity.brand.as_deref(), Some("apple"), "{title}");
            assert_eq!(identity.generation.as_deref(), Some("13"), "{title}");
            assert_eq!(identity.variant, expected, "{title}");
            assert_ne!(identity.model_key, plain.model_key, "{title}");
            assert!(identity.comparable(), "{title}: {:?}", identity.exclusion);
        }
        let samsung_attrs = serde_json::json!({
            "state": "Б/у",
            "capacity": "128 Гб",
            "mobile_phone_manufacturer": "Samsung"
        });
        let s24 = recognize(&listing("Samsung Galaxy S24 128GB", samsung_attrs.clone()));
        let ultra = recognize(&listing(
            "Samsung Galaxy S24 Ultra 128GB",
            samsung_attrs.clone(),
        ));
        assert_eq!(ultra.variant, "ultra");
        assert_ne!(s24.model_key, ultra.model_key);
        let mixed = recognize(&listing(
            "Samsung Galaxy S24 и S24 Ultra 128GB",
            samsung_attrs.clone(),
        ));
        assert!(
            mixed.multiple_models,
            "mixed same-model versions must be excluded"
        );
        assert_eq!(mixed.exclusion.as_deref(), Some("multiple_models"));
        let plus = recognize(&listing("Samsung S24+ 8/128", samsung_attrs.clone()));
        assert_eq!(plus.variant, "plus");
        let memory_plus = recognize(&listing(
            "Samsung Galaxy S24 8+128GB",
            samsung_attrs.clone(),
        ));
        assert_eq!(memory_plus.variant, "base");
        let mixed_apple = recognize(&listing("iPhone 13 Pro и iPhone 13 128GB", apple_attrs));
        assert!(mixed_apple.multiple_models);
        assert_eq!(mixed_apple.exclusion.as_deref(), Some("multiple_models"));
    }

    #[test]
    fn recognizes_all_recent_production_video_card_titles() {
        type GpuCase<'a> = (
            &'a str,
            Option<&'a str>,
            Option<&'a str>,
            Option<&'a str>,
            Option<u32>,
            Option<&'a str>,
        );
        let cases: &[GpuCase<'_>] = &[
            (
                "Видеокарта NVIDIA GeForce RTX 2080 Ti PG150",
                Some("nvidia"),
                Some("rtx"),
                Some("2080"),
                Some(11),
                None,
            ),
            (
                "Видеокарта Palit GameRock GeForce RTX 3080 OC 10GB",
                Some("nvidia"),
                Some("rtx"),
                Some("3080"),
                Some(10),
                None,
            ),
            (
                "Видеокарта Palit RTX 3080 GamingPro OC 12GB, пломбы на месте",
                Some("nvidia"),
                Some("rtx"),
                Some("3080"),
                Some(12),
                None,
            ),
            (
                "Видеокарта GIGABYTE Radeon RX 7600 GAMING OC",
                Some("amd"),
                Some("rx"),
                Some("7600"),
                Some(8),
                None,
            ),
            (
                "Видеокарта Palit RTX 3070 Ti GameRock 8GB, пломбы на месте",
                Some("nvidia"),
                Some("rtx"),
                Some("3070"),
                Some(8),
                None,
            ),
            (
                "Новая Видеокарта AMD Radeon RX 6800XT 16GB",
                Some("amd"),
                Some("rx"),
                Some("6800"),
                Some(16),
                None,
            ),
            (
                "Новая Игровая Видеокарта RTX 5060 Palit",
                Some("nvidia"),
                Some("rtx"),
                Some("5060"),
                Some(8),
                None,
            ),
            (
                "Видеокарта Rtx3080",
                Some("nvidia"),
                Some("rtx"),
                Some("3080"),
                None,
                Some("unknown_storage"),
            ),
            (
                "Новая Игровая Видеокарта RTX 4060TI Gigabyte",
                Some("nvidia"),
                Some("rtx"),
                Some("4060"),
                None,
                Some("unknown_storage"),
            ),
            (
                "Gigabyte rx 6700 xt gaming oc 12gb  видеокарта",
                Some("amd"),
                Some("rx"),
                Some("6700"),
                Some(12),
                None,
            ),
        ];
        for (title, brand, family, generation, vram, exclusion) in cases {
            let identity = recognize(&listing(
                title,
                serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"}),
            ));
            assert_eq!(identity.category, "gpu", "{title}");
            assert_eq!(identity.brand.as_deref(), *brand, "{title}");
            assert_eq!(identity.family.as_deref(), *family, "{title}");
            assert_eq!(identity.generation.as_deref(), *generation, "{title}");
            assert_eq!(identity.storage_gb, *vram, "{title}");
            assert_eq!(identity.exclusion.as_deref(), *exclusion, "{title}");
            assert!(
                identity
                    .model_key
                    .as_deref()
                    .unwrap_or_default()
                    .starts_with("gpu:"),
                "{title}: {:?}",
                identity.model_key
            );
            assert!(!identity.display_name.is_empty(), "{title}");
        }
    }

    #[test]
    fn excludes_gpu_parts_faults_rentals_and_multi_device_offers_but_not_mining_mentions() {
        let attrs = serde_json::json!({"state": "Б/у"});
        for title in [
            "Видеокарта RTX 3070 8GB не работает",
            "RTX 3080 10GB плата без чипа",
            "Система охлаждения для RTX 3080 10GB",
            "Кулер для RTX 3080 10GB",
            "RTX 3080 10GB после ремонта",
            "RTX 3080 10GB перепаян",
        ] {
            let identity = recognize(&listing(title, attrs.clone()));
            assert!(
                identity.exclusion.is_some(),
                "{title} must be excluded: {:?}",
                identity.exclusion
            );
        }
        let rental = recognize(&listing("RTX 3080 10GB аренда", attrs.clone()));
        assert_eq!(rental.exclusion.as_deref(), Some("installment_or_service"));
        let multiple = recognize(&listing("RTX 3080 10GB 2 шт", attrs.clone()));
        assert_eq!(multiple.exclusion.as_deref(), Some("multiple_items"));
        let mining = recognize(&listing("RTX 3080 10GB после майнинга", attrs.clone()));
        assert_eq!(
            mining.exclusion, None,
            "mining mention is a risk, not exclusion"
        );
        assert!(mining.comparable());
    }

    #[test]
    fn detects_storage_conflict_and_multiple_models() {
        let conflict = recognize(&listing(
            "Samsung Galaxy S24 256GB",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ));
        assert_eq!(conflict.exclusion.as_deref(), Some("storage_conflict"));
        let multi = recognize(&listing(
            "Samsung S23 Samsung с23 и iphone 13 pro max",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ));
        assert_eq!(multi.exclusion.as_deref(), Some("multiple_models"));
    }
}
