//! Text normalization for Russian, Kazakh and English titles.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

pub fn lower(text: &str) -> String {
    text.to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn transliterate_cyrillic(text: &str) -> String {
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
            'ә' => "a",
            'ғ' => "g",
            'қ' => "k",
            'ң' => "n",
            'ө' => "o",
            'ұ' => "u",
            'ү' => "u",
            'һ' => "h",
            other => {
                out.push(other);
                continue;
            }
        };
        out.push_str(latin);
    }
    out
}

pub fn latinize_lookalike_token(token: &str) -> String {
    token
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

/// Normalized token stream used by model parsers. Known Russian model words
/// are replaced first, mixed Cyrillic lookalikes are fixed inside tokens with
/// digits, and compact variants such as `13про`, `13Pro`, `promax` become
/// separate tokens. Attached digit-letter boundaries do not destroy model
/// codes because model extraction uses `raw_model_codes` on the raw title.
pub fn model_tokens(text: &str) -> Vec<String> {
    let mut replaced = lower(text);
    for (from, to) in [
        ("промакс", "pro max"),
        ("promax", "pro max"),
        ("айфон", "iphone"),
        ("самсунг", "samsung"),
        ("редми", "redmi"),
        ("поко", "poco"),
        ("сяоми", "xiaomi"),
        ("ксяоми", "xiaomi"),
        ("гугл", "google"),
        ("пиксель", "pixel"),
        ("про", "pro"),
        ("макс", "max"),
        ("плюс", "plus"),
        ("мини", "mini"),
        ("ультра", "ultra"),
        ("ноутбук", "laptop"),
        ("телевизор", "tv"),
        ("холодильник", "refrigerator"),
        ("стиральная машина", "washing machine"),
        ("пылесос", "vacuum cleaner"),
        ("наушники", "headphones"),
        ("колонка", "speaker"),
        ("монитор", "monitor"),
        ("приставка", "console"),
        ("консоль", "console"),
    ] {
        replaced = replaced.replace(from, to);
    }
    let mut tokens = Vec::new();
    for raw in replaced.split(|character: char| !character.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let fixed = if raw.chars().any(|character| character.is_ascii_digit()) {
            latinize_lookalike_token(raw)
        } else {
            raw.to_string()
        };
        let chars: Vec<char> = fixed.chars().collect();
        let mut current = String::new();
        for (index, character) in chars.iter().copied().enumerate() {
            let previous = index.checked_sub(1).and_then(|i| chars.get(i).copied());
            let next = chars.get(index + 1).copied();
            if let Some(previous) = previous
                && !current.is_empty()
                && previous.is_ascii_alphanumeric()
                && character.is_ascii_alphanumeric()
                && previous.is_ascii_digit() != character.is_ascii_digit()
            {
                let compact_network = previous.is_ascii_digit()
                    && character == 'g'
                    && matches!(previous, '4' | '5')
                    && !next.is_some_and(|value| value.is_ascii_alphanumeric());
                let compact_suffix = previous.is_ascii_digit()
                    && current.chars().count() == 1
                    && matches!(character, 's' | 'a' | 'c' | 'm');
                if !compact_network && !compact_suffix {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            current.push(character);
        }
        if !current.is_empty() {
            tokens.push(current);
        }
    }
    tokens
}

pub fn raw_tokens(text: &str) -> Vec<String> {
    lower(text)
        .split(|character: char| !character.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// Model-code candidates from the original spelling without splitting
/// letter-number boundaries. `VG249Q`, `WW65A`, `RB34` and `WH-1000XM5`
/// survive intact; units and memory configurations are filtered separately.
pub fn model_codes(text: &str) -> Vec<String> {
    let lowered = lower(text);
    let fixed: String = lowered
        .split(|character: char| !character.is_alphanumeric() && character != '-')
        .filter(|token| !token.is_empty())
        .map(|token| {
            let token = latinize_lookalike_token(token);
            format!("{token} ")
        })
        .collect();
    let mut found = Vec::new();
    for token in fixed.split_whitespace() {
        let compact: String = token
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        if compact.len() < 2 || compact.len() > 24 {
            continue;
        }
        if compact.chars().all(|character| character.is_ascii_digit()) {
            continue;
        }
        if regex_spec_token(&compact) {
            continue;
        }
        let has_digit = compact.chars().any(|character| character.is_ascii_digit());
        let has_letter = compact
            .chars()
            .any(|character| character.is_ascii_alphabetic());
        if has_digit && has_letter && !is_reserved_word(&compact) {
            found.push(compact);
        }
    }
    found
}

static SPEC_TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(?:\d+(?:gb|gv|tb|g|kg|hz|w|kw|btu|l|ml|mm|cm|inch|in|m2|mah|bit|core|th|gen|g)|ddr[345]|pcie\d*|usb\d*|wifi|wi|fi|4g|5g|lte|nfc|ip\d+|rtx|gtx|rx|i[3579]|m[1-4]|ultra\d*)$",
    )
    .expect("valid regex")
});

fn regex_spec_token(compact: &str) -> bool {
    SPEC_TOKEN_RE.is_match(compact)
}

fn is_reserved_word(token: &str) -> bool {
    matches!(
        token,
        "fullhd"
            | "ultrahd"
            | "qhd"
            | "uhd"
            | "fhd"
            | "oled"
            | "qled"
            | "ips"
            | "nvidia"
            | "radeon"
            | "geforce"
            | "intel"
            | "amd"
            | "ryzen"
            | "core"
            | "snapdragon"
            | "apple"
            | "samsung"
            | "xiaomi"
            | "redmi"
            | "poco"
            | "iphone"
            | "galaxy"
            | "pixel"
            | "thinkpad"
            | "playstation"
            | "xbox"
            | "nintendo"
            | "series"
            | "digital"
            | "slim"
            | "pro"
            | "max"
            | "plus"
            | "ultra"
            | "mini"
            | "se"
            | "fe"
            | "ti"
            | "super"
            | "xt"
            | "xtx"
            | "gre"
            | "gaming"
            | "game"
            | "oc"
            | "lte"
            | "5g"
            | "4g"
            | "wifi"
            | "cellular"
            | "ssd"
            | "hdd"
            | "nvme"
            | "sata"
            | "usb"
            | "type"
            | "c"
    )
}

/// Transliterates Cyrillic to Latin without splitting compact model codes.
/// Used for laptops, monitors, appliances and components where `T14`,
/// `VG249Q`, `WW65A` and `i7-1165G7` must stay intact.
pub fn latin_text(text: &str) -> String {
    let mut lowered = lower(text);
    for (from, to) in [
        ("самсунг", "samsung"),
        ("айфон", "iphone"),
        ("сяоми", "xiaomi"),
        ("редми", "redmi"),
        ("поко", "poco"),
        ("про", "pro"),
        ("макс", "max"),
        ("плюс", "plus"),
        ("мини", "mini"),
        ("ультра", "ultra"),
    ] {
        lowered = lowered.replace(from, to);
    }
    transliterate_cyrillic(&lowered)
}

pub fn model_text(text: &str) -> String {
    let mut lowered = lower(text);
    for (from, to) in [
        ("промакс", "pro max"),
        ("promax", "pro max"),
        ("айфон", "iphone"),
        ("самсунг", "samsung"),
        ("редми", "redmi"),
        ("поко", "poco"),
        ("сяоми", "xiaomi"),
        ("ксяоми", "xiaomi"),
        ("про", "pro"),
        ("макс", "max"),
        ("плюс", "plus"),
        ("мини", "mini"),
        ("ультра", "ultra"),
    ] {
        lowered = lowered.replace(from, to);
    }
    let transliterated = transliterate_cyrillic(&lowered);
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

pub fn condition_of(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    description: &str,
) -> Option<String> {
    for (key, value) in attributes {
        let lowered_key = key.to_lowercase();
        if (lowered_key.contains("state") || lowered_key.contains("состояни"))
            && let Some(text) = value_text(value)
        {
            let lowered = text.to_lowercase();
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
    }
    for text in [title, description] {
        let lowered = lower(text);
        if lowered.contains("б/у")
            || lowered.contains("б у")
            || lowered.contains("подерж")
            || lowered.contains("used")
            || lowered.contains("восстановлен")
            || lowered.contains("как новый")
            || lowered.contains("как новая")
        {
            return Some("used".into());
        }
        if lowered.contains("новый")
            || lowered.contains("новая")
            || lowered.contains("новое")
            || lowered.contains("новые")
            || lowered.contains("новые ")
            || lowered.contains("new sealed")
            || lowered.contains(" sealed")
            || lowered.starts_with("нов ")
        {
            return Some("new".into());
        }
        static STATE_LABEL_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?i)(?:состояние|state)\s*[:\-]\s*(нов|б/у|бу|used)").expect("valid regex")
        });
        if let Some(captures) = STATE_LABEL_RE.captures(&lowered) {
            return Some(if captures[1].starts_with("нов") {
                "new".into()
            } else {
                "used".into()
            });
        }
    }
    None
}

pub fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

pub fn parse_display_inches(text: &str) -> Option<f32> {
    static ATTR_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r"(?i)(?:диагональ|экран|матрица|screen|display)[^0-9]{0,18}(\d{1,2}(?:[.,]\d)?)",
        )
        .expect("valid regex")
    });
    static QUOTE_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"(?i)(\d{1,2}(?:[.,]\d)?)\s*(?:["″»”]|дюйм|inch|in\b)"#).expect("valid regex")
    });
    static INCH_WORD_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"(?i)(\d{1,2}(?:[.,]\d)?)\s*(?:дюйм(?:а|ов)?|inch(?:es)?)\b"#)
            .expect("valid regex")
    });
    let lowered = lower(text);
    for regex in [&*QUOTE_RE, &*INCH_WORD_RE, &*ATTR_RE] {
        if let Some(captures) = regex.captures(&lowered)
            && let Ok(value) = captures[1].replace(',', ".").parse::<f32>()
            && (5.0..=120.0).contains(&value)
        {
            return Some((value * 10.0).round() / 10.0);
        }
    }
    None
}

pub fn parse_resolution(text: &str) -> Option<String> {
    let lowered = lower(text);
    static DIM_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(\d{3,4})\s*[xх×]\s*(\d{3,4})").expect("valid regex"));
    if let Some(captures) = DIM_RE.captures(&lowered) {
        return Some(format!("{}x{}", &captures[1], &captures[2]));
    }
    if lowered.contains("8k") || lowered.contains("7680") {
        return Some("7680x4320".into());
    }
    if lowered.contains("4k") || lowered.contains("uhd") || lowered.contains("2160p") {
        return Some("3840x2160".into());
    }
    if lowered.contains("2k")
        || lowered.contains("qhd")
        || lowered.contains("wqhd")
        || lowered.contains("1440p")
        || lowered.contains("1440")
    {
        return Some("2560x1440".into());
    }
    if lowered.contains("full hd")
        || lowered.contains("fullhd")
        || lowered.contains("fhd")
        || lowered.contains("1080p")
        || lowered.contains("1080")
    {
        return Some("1920x1080".into());
    }
    if lowered.contains("hd ready")
        || lowered.contains("720p")
        || regex_contains(&lowered, r"\bhd\b")
    {
        return Some("1280x720".into());
    }
    None
}

fn regex_contains(text: &str, pattern: &str) -> bool {
    Regex::new(pattern)
        .ok()
        .is_some_and(|regex| regex.is_match(text))
}

pub fn parse_refresh_hz(text: &str) -> Option<u16> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(\d{2,3})\s*(?:hz|гц)").expect("valid regex"));
    RE.captures_iter(text).find_map(|captures| {
        let value: u16 = captures[1].parse().ok()?;
        (24..=1000).contains(&value).then_some(value)
    })
}

pub fn parse_panel(text: &str) -> Option<String> {
    let lowered = lower(text);
    for (marker, normalized) in [
        ("qd-oled", "qd_oled"),
        ("qled", "qled"),
        ("oled", "oled"),
        ("mini led", "miniled"),
        ("miniled", "miniled"),
        ("ips", "ips"),
        ("va", "va"),
        ("tn", "tn"),
        ("pls", "pls"),
    ] {
        if regex_contains(&lowered, &format!(r"\b{}\b", regex::escape(marker))) {
            return Some(normalized.into());
        }
    }
    None
}

pub fn parse_volume_liters(text: &str) -> Option<u32> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(\d{2,4})\s*(?:л\b|литр)").expect("valid regex"));
    RE.captures_iter(text).find_map(|captures| {
        let value: u32 = captures[1].parse().ok()?;
        (50..=1500).contains(&value).then_some(value)
    })
}

pub fn parse_load_kg(text: &str) -> Option<f32> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(\d{1,2}(?:[.,]\d)?)\s*(?:кг|kg)\b").expect("valid regex"));
    RE.captures_iter(text).find_map(|captures| {
        let value: f32 = captures[1].replace(',', ".").parse().ok()?;
        (3.0..=20.0).contains(&value).then_some(value)
    })
}

pub fn parse_btu(text: &str) -> Option<u32> {
    static RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(\d{1,2}(?:[.,]\d+)?|\d{4,5})\s*(?:к)?(?:btu|бте|бту)")
            .expect("valid regex")
    });
    if let Some(captures) = RE.captures(text) {
        let raw: f32 = captures[1].replace(',', ".").parse().ok()?;
        let value = if raw < 100.0 { raw * 1000.0 } else { raw };
        let rounded = (value / 1000.0).round() as u32 * 1000;
        if (5000..=40000).contains(&rounded) {
            return Some(rounded);
        }
    }
    // Titles often write "сплит система 12" meaning 12 000 BTU.
    if (lower(text).contains("сплит") || lower(text).contains("кондиционер"))
        && let Some(area) = Regex::new(r"(?i)\b(7|9|12|18|24)\b")
            .ok()
            .and_then(|regex| regex.captures(text))
        && let Ok(raw) = area[1].parse::<u32>()
    {
        return Some(raw * 1000);
    }
    None
}

pub fn parse_power_w(text: &str) -> Option<u32> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(\d{1,4})\s*(?:вт|w)\b").expect("valid regex"));
    RE.captures_iter(text).find_map(|captures| {
        let value: u32 = captures[1].parse().ok()?;
        (50..=12000).contains(&value).then_some(value)
    })
}

pub fn parse_wattage(text: &str) -> Option<u32> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(\d{3,4})\s*(?:w|вт)\b").expect("valid regex"));
    RE.captures_iter(text).find_map(|captures| {
        let value: u32 = captures[1].parse().ok()?;
        (200..=3000).contains(&value).then_some(value)
    })
}

pub fn parse_area_m2(text: &str) -> Option<u32> {
    static RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(\d{1,3})\s*(?:м2|м²|кв\.?\s*м|m2)\b").expect("valid regex"));
    RE.captures(text).and_then(|captures| {
        let value: u32 = captures[1].parse().ok()?;
        (5..=500).contains(&value).then_some(value)
    })
}

/// Extracts panel/screen diagonal from OLX attributes such as
/// `diagonal`, `display_size`, `screen_size`, `diagonal_inch`.
pub fn display_from_attributes(attributes: &BTreeMap<String, Value>) -> Option<f32> {
    for (key, value) in attributes {
        let key = key.to_lowercase();
        if (key.contains("diagonal")
            || key.contains("display")
            || key.contains("screen")
            || key.contains("диагонал")
            || key.contains("экран"))
            && let Some(text) = value_text(value)
        {
            let lowered = lower(&text);
            let numeric = lowered
                .split(|character: char| {
                    !character.is_ascii_digit() && character != '.' && character != ','
                })
                .find(|part| !part.is_empty())
                .and_then(|part| part.replace(',', ".").parse::<f32>().ok());
            if let Some(value) = numeric
                && (5.0..=120.0).contains(&value)
            {
                return Some((value * 10.0).round() / 10.0);
            }
            if let Some(parsed) = parse_display_inches(&text) {
                return Some(parsed);
            }
        }
    }
    None
}

pub fn clean_slug(text: &str) -> String {
    let tokens = raw_tokens(text);
    let joined = tokens.join("_");
    let cleaned: String = joined
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric() || *character == '_' || *character == '-'
        })
        .collect();
    cleaned.trim_matches('_').to_string()
}

pub fn variant_token_list(tokens: &[String], allowed: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = tokens
        .iter()
        .filter(|token| allowed.contains(&token.as_str()))
        .cloned()
        .collect();
    found.sort();
    found.dedup();
    found
}

pub fn join_variant(tokens: &[String]) -> String {
    if tokens.is_empty() {
        "base".into()
    } else {
        tokens.join("_")
    }
}
