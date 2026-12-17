//! Smartphones, feature phones, radios and landline phones.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{
    brand_from_title, memory_specs, model_code_from_listing, parse_wifi_cellular,
};
use super::identity::{ParsedProduct, ProductSpecs};
use super::normalize::{
    join_variant, lower, model_text, model_tokens, raw_tokens, variant_token_list,
};

static SLASH_PLUS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^\d{1,3}\+$").expect("valid regex"));

pub fn plus_variant(text: &str) -> bool {
    for (index, _character) in text.char_indices().filter(|(_, ch)| *ch == '+') {
        let before = &text[..index];
        let digits = before
            .chars()
            .rev()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        if digits == 0 || digits > 2 {
            continue;
        }
        let next = text[index + 1..].chars().next();
        if !next.is_some_and(|ch| ch.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn has_plus(text: &str, tokens: &[String]) -> bool {
    plus_variant(text)
        || SLASH_PLUS_RE.is_match(text.trim())
        || tokens.iter().any(|token| token == "plus")
}

fn apply_memory(parsed: &mut ParsedProduct, title: &str, attributes: &BTreeMap<String, Value>) {
    let (storage, ram, conflict, ambiguous) = memory_specs(title, attributes);
    parsed.specs.storage_gb = storage;
    parsed.specs.ram_gb = ram;
    if conflict {
        parsed.conflicts.push("storage_conflict".into());
    }
    if ambiguous {
        parsed.conflicts.push("ambiguous_storage".into());
    }
}

fn phone_variant(tokens: &[String], title: &str, include_network: bool) -> String {
    let mut list = variant_token_list(
        tokens,
        &[
            "ultra", "pro", "max", "plus", "mini", "fe", "lite", "edge", "note", "fold", "flip",
            "xl", "gt", "se", "air", "prime",
        ],
    );
    if include_network {
        for token in tokens {
            if matches!(token.as_str(), "4g" | "5g" | "lte") {
                let normalized = if token == "lte" { "4g" } else { token.as_str() };
                if !list.iter().any(|existing| existing == normalized) {
                    list.push(normalized.to_string());
                }
            }
        }
    }
    if has_plus(title, tokens) && !list.iter().any(|token| token == "plus") {
        list.push("plus".into());
    }
    if list.is_empty() && title.contains('+') && plus_variant(title) {
        list.push("plus".into());
    }
    list.sort();
    list.dedup();
    join_variant(&list)
}

pub fn parse_phone(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
    brand_hint: Option<&str>,
) -> Option<ParsedProduct> {
    if product_type != "smartphone" {
        return parse_other_phone(title, attributes, product_type, brand_hint);
    }
    let brand = brand_hint
        .map(str::to_string)
        .or_else(|| brand_from_title(title, attributes));
    let normalized = model_text(title);
    let tokens = model_tokens(title);
    let raw = raw_tokens(title);
    let mut parsed = match brand.as_deref() {
        Some("samsung") => parse_samsung(&normalized, &tokens, title),
        Some("apple") => parse_apple(&normalized, &tokens, title),
        Some("xiaomi") | Some("redmi") | Some("poco") => parse_xiaomi(
            &normalized,
            &tokens,
            title,
            brand.as_deref().unwrap_or("xiaomi"),
        ),
        Some("google") => parse_pixel(&normalized, &tokens, title),
        _ => None,
    }
    .or_else(|| parse_generic_phone(brand.as_deref(), &normalized, &tokens, &raw))
    .unwrap_or_else(|| {
        let mut fallback = ParsedProduct::new("smartphone");
        fallback.brand = brand.clone();
        fallback.display_name = Some(title.trim().to_string());
        fallback.series = Some("generic".into());
        fallback
    });
    parsed.product_type = "smartphone".into();
    if parsed.brand.is_none() {
        parsed.brand = brand;
    }
    if parsed
        .display_name
        .as_deref()
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        parsed.display_name = Some(title.trim().to_string());
    }
    apply_memory(&mut parsed, title, attributes);
    let connectivity = parse_wifi_cellular(title).or_else(|| {
        attributes
            .iter()
            .find(|(key, _)| {
                key.to_lowercase().contains("sim") || key.to_lowercase().contains("network")
            })
            .and_then(|(_, value)| match value {
                Value::String(text) => Some(text.to_lowercase()),
                _ => None,
            })
            .map(|text| {
                if text.contains("5g") {
                    "5g".to_string()
                } else if text.contains("4g") {
                    "4g".to_string()
                } else {
                    text
                }
            })
    });
    parsed.specs.connectivity = connectivity;
    Some(parsed)
}

fn parse_samsung(normalized: &str, tokens: &[String], title: &str) -> Option<ParsedProduct> {
    let mut parsed = ParsedProduct::new("smartphone");
    parsed.brand = Some("samsung".into());
    if normalized.contains("tab ") {
        return None;
    }
    let mut family = None;
    let mut generation = None;
    if let Some(captures) = Regex::new(r"(?i)\b(?:galaxy\s+)?z\s*(fold|flip)\s*(\d{1,2})\b")
        .ok()
        .and_then(|regex| regex.captures(normalized))
    {
        family = Some(format!("galaxy_z_{}", captures[1].to_lowercase()));
        generation = Some(captures[2].to_string());
    }
    if family.is_none()
        && let Some(captures) = Regex::new(r"(?i)\bnote\s*(\d{1,2})\b")
            .ok()
            .and_then(|regex| regex.captures(normalized))
    {
        family = Some("galaxy_note".into());
        generation = Some(captures[1].to_string());
    }
    if family.is_none()
        && let Some(captures) = Regex::new(r"(?i)\b(?:galaxy\s+)?([safm])\s*(\d{1,2})\b")
            .ok()
            .and_then(|regex| regex.captures(normalized))
    {
        let series = captures[1].to_lowercase();
        family = Some(format!("galaxy_{series}"));
        generation = Some(captures[2].to_string());
    }
    let family = family?;
    let generation = generation?;
    parsed.series = Some(family.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{family}_{generation}"));
    parsed.variant = phone_variant(tokens, title, false);
    let series = family.trim_start_matches("galaxy_").to_uppercase();
    let mut name = match family.as_str() {
        "galaxy_note" => format!("Samsung Galaxy Note {generation}"),
        "galaxy_z_fold" => format!("Samsung Galaxy Z Fold {generation}"),
        "galaxy_z_flip" => format!("Samsung Galaxy Z Flip {generation}"),
        _ => format!("Samsung Galaxy {series}{generation}"),
    };
    if parsed.variant.contains("plus") {
        name.push_str(" Plus");
    }
    for (marker, label) in [
        ("ultra", " Ultra"),
        ("pro", " Pro"),
        ("fe", " FE"),
        ("lite", " Lite"),
        ("edge", " Edge"),
    ] {
        if parsed.variant.split('_').any(|part| part == marker) {
            name.push_str(label);
        }
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_apple(normalized: &str, tokens: &[String], title: &str) -> Option<ParsedProduct> {
    if !normalized.contains("iphone") {
        return None;
    }
    let captures = Regex::new(r"(?i)\biphone\s*[-]?\s*(\d{1,2}|xr|xs|x|se)\b")
        .ok()?
        .captures(normalized)?;
    let generation = captures[1].to_lowercase();
    let generation = if generation == "se" {
        Regex::new(r"(?i)\bse\s*(20\d{2})\b")
            .ok()
            .and_then(|regex| regex.captures(normalized))
            .map(|c| format!("se_{}", &c[1]))
            .unwrap_or_else(|| "se".into())
    } else {
        generation
    };
    let mut parsed = ParsedProduct::new("smartphone");
    parsed.brand = Some("apple".into());
    parsed.series = Some("iphone".into());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("iphone_{generation}"));
    let mut variant = phone_variant(tokens, title, false);
    if generation.starts_with("se") && !variant.split('_').any(|part| part == "se") {
        let mut parts: Vec<String> = variant
            .split('_')
            .filter(|part| *part != "base")
            .map(str::to_string)
            .collect();
        parts.push("se".into());
        parts.sort();
        parts.dedup();
        variant = join_variant(&parts);
    }
    parsed.variant = variant;
    let mut name = format!("Apple iPhone {}", generation.to_uppercase());
    for (marker, label) in [
        ("pro", " Pro"),
        ("max", " Max"),
        ("plus", " Plus"),
        ("mini", " mini"),
    ] {
        if parsed.variant.split('_').any(|part| part == marker) {
            name.push_str(label);
        }
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_xiaomi(
    normalized: &str,
    tokens: &[String],
    title: &str,
    brand: &str,
) -> Option<ParsedProduct> {
    let is_redmi = normalized.contains("redmi");
    let is_poco = normalized.contains("poco");
    let is_xiaomi = normalized.contains("xiaomi") || normalized.contains("mi ");
    if !(is_redmi || is_poco || is_xiaomi) {
        return None;
    }
    let mut parsed = ParsedProduct::new("smartphone");
    let brand = if is_redmi {
        "redmi"
    } else if is_poco {
        "poco"
    } else {
        brand
    };
    parsed.brand = Some(brand.into());
    let mut variant = phone_variant(tokens, title, true);
    let (family, generation) = if is_redmi {
        if normalized.contains("redmi note") {
            let captures = Regex::new(r"(?i)\bnote\s*(\d{1,2})(?:\s+([a-z])\b)?")
                .ok()?
                .captures(normalized)?;
            let generation = captures[1].to_string();
            if let Some(letter) = captures.get(2) {
                let suffix = letter.as_str().to_lowercase();
                if !variant.contains(&suffix) {
                    variant = if variant == "base" {
                        suffix
                    } else {
                        let mut parts: Vec<String> =
                            variant.split('_').map(str::to_string).collect();
                        parts.push(suffix);
                        parts.sort();
                        parts.dedup();
                        parts.join("_")
                    };
                }
            }
            ("redmi_note".to_string(), generation)
        } else {
            let captures = Regex::new(r"(?i)\b(?:redmi)\s*([a-z])?\s*(\d{1,2})(?:\s+([a-z])\b)?")
                .ok()?
                .captures(normalized)?;
            let family = captures
                .get(1)
                .map(|m| format!("redmi_{}", m.as_str().to_lowercase()))
                .unwrap_or_else(|| "redmi".into());
            (family, captures[2].to_string())
        }
    } else if is_poco {
        let captures = Regex::new(r"(?i)\bpoco\s*([xmfc])\s*(\d{1,2})(?:\s+([a-z])\b)?")
            .ok()?
            .captures(normalized)?;
        (
            format!("poco_{}", captures[1].to_lowercase()),
            captures[2].to_string(),
        )
    } else {
        let mi = tokens.iter().any(|token| token == "mi");
        let captures = Regex::new(r"(?i)\b(?:xiaomi|mi)\s*([a-z])?\s*(\d{1,2})(?:\s+([a-z])\b)?")
            .ok()?
            .captures(normalized)?;
        (
            if mi {
                "xiaomi_mi".into()
            } else {
                "xiaomi".into()
            },
            captures[2].to_string(),
        )
    };
    parsed.series = Some(family.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{family}_{generation}"));
    parsed.variant = variant;
    let brand_name = match parsed.brand.as_deref() {
        Some("redmi") => "Xiaomi Redmi",
        Some("poco") => "POCO",
        _ => "Xiaomi",
    };
    let mut name = if family == "redmi_note" {
        format!("{brand_name} Note {generation}")
    } else if family.starts_with("redmi_") || family.starts_with("poco_") {
        format!(
            "{brand_name} {} {generation}",
            family.split('_').nth(1).unwrap_or_default().to_uppercase()
        )
    } else if let Some(series) = family.strip_prefix("xiaomi_") {
        format!("{brand_name} {} {generation}", series.to_uppercase())
    } else {
        format!("{brand_name} {generation}")
    };
    for (marker, label) in [
        ("pro", " Pro"),
        ("ultra", " Ultra"),
        ("gt", " GT"),
        ("max", " Max"),
        ("lite", " Lite"),
        ("4g", " 4G"),
        ("5g", " 5G"),
        ("plus", " Plus"),
    ] {
        if parsed.variant.split('_').any(|part| part == marker) {
            name.push_str(label);
        }
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_pixel(normalized: &str, tokens: &[String], title: &str) -> Option<ParsedProduct> {
    if !normalized.contains("pixel") {
        return None;
    }
    let captures = Regex::new(r"(?i)\bpixel\s*(\d{1,2})(?:\s+([a-z])\b)?")
        .ok()?
        .captures(normalized)?;
    let mut parsed = ParsedProduct::new("smartphone");
    parsed.brand = Some("google".into());
    parsed.series = Some("pixel".into());
    parsed.generation = Some(captures[1].to_string());
    parsed.model = Some(format!("pixel_{}", &captures[1]));
    let mut variant_tokens: Vec<String> =
        variant_token_list(tokens, &["pro", "xl", "fold", "a", "plus", "max"]);
    if has_plus(title, tokens) && !variant_tokens.iter().any(|token| token == "plus") {
        variant_tokens.push("plus".into());
    }
    if let Some(letter) = captures.get(2) {
        let letter = letter.as_str().to_lowercase();
        if !variant_tokens.contains(&letter) {
            variant_tokens.push(letter);
        }
    }
    variant_tokens.sort();
    variant_tokens.dedup();
    parsed.variant = join_variant(&variant_tokens);
    let mut name = format!("Google Pixel {}", &captures[1]);
    if let Some(letter) = captures.get(2) {
        name.push_str(&letter.as_str().to_lowercase());
    }
    if parsed.variant.split('_').any(|part| part == "pro") {
        name.push_str(" Pro");
    }
    if parsed.variant.split('_').any(|part| part == "xl") && captures.get(2).is_none() {
        name.push_str(" XL");
    }
    if parsed.variant.split('_').any(|part| part == "fold") {
        name.push_str(" Fold");
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_generic_phone(
    brand: Option<&str>,
    _normalized: &str,
    tokens: &[String],
    raw: &[String],
) -> Option<ParsedProduct> {
    let brand = brand?;
    let mut model_tokens: Vec<String> = Vec::new();
    for token in tokens {
        if matches!(
            token.as_str(),
            "smartphone"
                | "phone"
                | "mobile"
                | "dual"
                | "sim"
                | "nfc"
                | "lte"
                | "4g"
                | "5g"
                | "new"
                | "used"
                | "original"
                | "global"
        ) {
            continue;
        }
        if token.chars().all(|c| c.is_ascii_digit()) {
            let number: u32 = token.parse().unwrap_or(0);
            if (32..=2048).contains(&number) {
                continue;
            }
        }
        if token.starts_with('+') {
            continue;
        }
        model_tokens.push(token.clone());
    }
    let brand_words: &[&str] = match brand {
        "xiaomi" => &["xiaomi", "mi"],
        "redmi" => &["redmi"],
        "poco" => &["poco"],
        "google" => &["google", "pixel"],
        "apple" => &["apple", "iphone"],
        "samsung" => &["samsung", "galaxy"],
        _ => &[],
    };
    model_tokens.retain(|token| !brand_words.contains(&token.as_str()));
    if model_tokens.is_empty()
        || !model_tokens
            .iter()
            .any(|token| token.chars().any(|c| c.is_ascii_digit()))
    {
        // Fall back to a raw model code such as "Nothing Phone (2)" -> "2"
        // is a pure digit and deliberately not promoted without a series.
        let codes = model_code_from_listing(&raw.join(" "), &BTreeMap::new(), "smartphone");
        {
            let code = codes?;
            model_tokens.push(code);
        }
    }
    let mut parsed = ParsedProduct::new("smartphone");
    parsed.brand = Some(brand.to_string());
    let series = model_tokens
        .iter()
        .find(|token| token.chars().any(|c| c.is_ascii_alphabetic()))
        .cloned()
        .unwrap_or_else(|| brand.to_string());
    let generation = model_tokens
        .iter()
        .find(|token| token.chars().any(|c| c.is_ascii_digit()))
        .cloned()
        .unwrap_or_else(|| series.clone());
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{series}_{generation}"));
    parsed.variant = "base".into();
    let brand_label = match brand {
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
    };
    parsed.display_name = Some(format!(
        "{brand_label} {}",
        model_tokens.join(" ").to_uppercase()
    ));
    Some(parsed)
}

fn parse_other_phone(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
    brand_hint: Option<&str>,
) -> Option<ParsedProduct> {
    let brand = brand_hint
        .map(str::to_string)
        .or_else(|| brand_from_title(title, attributes));
    let model = model_code_from_listing(title, attributes, product_type)?;
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand;
    parsed.series = Some(product_type.into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.display_name = Some(format!(
        "{} {}",
        parsed.brand.as_deref().unwrap_or(""),
        model
    ));
    parsed.specs = ProductSpecs::default();
    Some(parsed)
}

/// Detects whether the listing title is clearly a feature phone/radio rather
/// than a smartphone model line.
pub fn is_non_smartphone_phone(title: &str) -> Option<&'static str> {
    let text = lower(title);
    if text.contains("рация") || text.contains("радиостанция") || text.contains("walkie")
    {
        Some("radio")
    } else if text.contains("стационарный телефон") || text.contains("проводной телефон")
    {
        Some("landline_phone")
    } else {
        None
    }
}
