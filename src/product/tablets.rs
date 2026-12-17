//! Tablets, e-readers and pen tablets.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{
    attribute_by_keys, attribute_text, brand_from_title, memory_specs, model_code_from_listing,
    parse_wifi_cellular,
};
use super::identity::ParsedProduct;
use super::normalize::{
    display_from_attributes, join_variant, lower, model_text, model_tokens, parse_display_inches,
    raw_tokens, variant_token_list,
};

static IPAD_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bipad(?:\s+(pro|air|mini))?\b").expect("valid regex"));
static GALAXY_TAB_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:samsung\s+)?galaxy\s+tab\s*([sa])?\s*(\d{1,2})?\b").expect("valid regex")
});
static XIAOMI_PAD_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(?:xiaomi\s+)?(?:redmi\s+)?pad\s*(\d{1,2})?\b").expect("valid regex")
});

fn variant(tokens: &[String], title: &str, allowed: &[&str]) -> String {
    let mut list = variant_token_list(tokens, allowed);
    if title.contains('+') && plus_sign(title) && !list.iter().any(|token| token == "plus") {
        list.push("plus".into());
    }
    list.sort();
    list.dedup();
    join_variant(&list)
}

fn plus_sign(text: &str) -> bool {
    for (index, _) in text.char_indices().filter(|(_, ch)| *ch == '+') {
        let before = &text[..index];
        let digits = before
            .chars()
            .rev()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        if digits == 0 || digits > 2 {
            continue;
        }
        if !text[index + 1..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let text = lower(title);
    let normalized = model_text(title);
    let tokens = model_tokens(title);
    let brand = brand_from_title(title, attributes);
    let mut parsed = match product_type {
        "ebook" => parse_ebook(title, attributes, brand.as_deref())?,
        "graphics_tablet" => parse_graphics_tablet(title, attributes, brand.as_deref())?,
        _ => parse_tablet(
            title,
            attributes,
            brand.as_deref(),
            &text,
            &normalized,
            &tokens,
        )?,
    };
    parsed.product_type = product_type.into();
    if parsed.brand.is_none() {
        parsed.brand = brand;
    }
    let display = display_from_attributes(attributes)
        .or_else(|| parse_display_inches(title))
        .or_else(|| parse_display_inches(&attribute_text(attributes)));
    if parsed.specs.display_inches.is_none() {
        parsed.specs.display_inches = display;
    }
    if product_type != "graphics_tablet" {
        let (storage, ram, conflict, ambiguous) = memory_specs(title, attributes);
        if parsed.specs.storage_gb.is_none() {
            parsed.specs.storage_gb = storage;
        }
        if parsed.specs.ram_gb.is_none() {
            parsed.specs.ram_gb = ram;
        }
        if conflict {
            parsed.conflicts.push("storage_conflict".into());
        }
        if ambiguous {
            parsed.conflicts.push("ambiguous_storage".into());
        }
        if parsed.specs.connectivity.is_none() {
            let attr_connectivity = attribute_by_keys(
                attributes,
                &["sim", "cellular", "connectivity", "network", "связь"],
            );
            parsed.specs.connectivity = parse_wifi_cellular(title)
                .or_else(|| attr_connectivity.and_then(|value| parse_wifi_cellular(&value)));
        }
    }
    Some(parsed)
}

fn parse_tablet(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    brand: Option<&str>,
    text: &str,
    normalized: &str,
    tokens: &[String],
) -> Option<ParsedProduct> {
    if (IPAD_RE.is_match(text) || normalized.contains("ipad") || brand == Some("apple"))
        && let Some(parsed) = parse_ipad(title, attributes, text, normalized, tokens)
    {
        return Some(parsed);
    }
    if let Some(captures) = GALAXY_TAB_RE.captures(text) {
        let letter = captures
            .get(1)
            .map(|m| m.as_str().to_lowercase())
            .unwrap_or_else(|| "s".into());
        let number = captures
            .get(2)
            .map(|m| m.as_str().to_string())
            .or_else(|| {
                Regex::new(r"(?i)tab\s*([sa])\s*(\d{1,2})")
                    .ok()
                    .and_then(|regex| regex.captures(text))
                    .map(|c| c[2].to_string())
            })
            .unwrap_or_default();
        if !number.is_empty() {
            let generation = format!("{letter}{number}");
            let mut parsed = ParsedProduct::new("tablet");
            parsed.brand = Some("samsung".into());
            parsed.series = Some("galaxy_tab".into());
            parsed.generation = Some(generation.clone());
            parsed.model = Some(format!("galaxy_tab_{generation}"));
            parsed.variant = variant(tokens, title, &["fe", "plus", "ultra", "lite", "5g", "4g"]);
            let mut name = format!("Samsung Galaxy Tab {}{}", letter.to_uppercase(), number);
            for (marker, label) in [
                ("fe", " FE"),
                ("plus", " Plus"),
                ("ultra", " Ultra"),
                ("lite", " Lite"),
            ] {
                if parsed.variant.split('_').any(|part| part == marker) {
                    name.push_str(label);
                }
            }
            parsed.display_name = Some(name);
            parsed.specs.display_inches =
                parse_display_inches(title).or_else(|| display_from_attributes(attributes));
            return Some(parsed);
        }
    }
    if text.contains("pad")
        && (brand == Some("xiaomi") || brand == Some("redmi"))
        && let Some(captures) = XIAOMI_PAD_RE.captures(text)
        && let Some(number) = captures.get(1).map(|m| m.as_str().to_string())
    {
        let variant = variant(tokens, title, &["pro", "max", "plus", "5g"]);
        let mut parsed = ParsedProduct::new("tablet");
        parsed.brand = brand.map(str::to_string);
        parsed.series = Some("xiaomi_pad".into());
        parsed.generation = Some(number.clone());
        parsed.model = Some(format!("xiaomi_pad_{number}"));
        parsed.variant = variant;
        parsed.display_name = Some(format!(
            "{} Pad {}{}",
            brand.unwrap_or("Xiaomi"),
            number,
            if parsed.variant.contains("pro") {
                " Pro"
            } else {
                ""
            }
        ));
        return Some(parsed);
    }
    if (text.contains("matepad") || text.contains("honor pad") || text.contains("huawei pad"))
        && let Some(code) =
            model_token_after_brand(title, attributes, &["matepad", "honor pad", "huawei pad"])
    {
        let brand_name = brand.unwrap_or(if text.contains("honor") {
            "honor"
        } else {
            "huawei"
        });
        let mut parsed = ParsedProduct::new("tablet");
        parsed.brand = Some(brand_name.into());
        parsed.series = Some(
            if brand_name == "honor" {
                "honor_pad"
            } else {
                "matepad"
            }
            .into(),
        );
        parsed.generation = Some(code.clone());
        parsed.model = Some(code.clone());
        parsed.variant = variant(tokens, title, &["pro", "air", "se", "lite"]);
        parsed.display_name = Some(format!(
            "{} {} {}",
            title_case(brand_name),
            parsed.series.as_deref().unwrap_or("Pad").replace('_', " "),
            code.to_uppercase()
        ));
        return Some(parsed);
    }
    // Generic tablet requires a concrete model code (or Apple model parsed above).
    let model = model_code_from_listing(title, attributes, "tablet")
        .or_else(|| model_token_after_brand(title, attributes, &["планшет", "tablet"]))?;
    let series = brand
        .map(|brand| format!("{brand}_tablet"))
        .unwrap_or_else(|| "tablet".into());
    let mut parsed = ParsedProduct::new("tablet");
    parsed.brand = brand.map(str::to_string);
    parsed.series = Some(series);
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.display_name = Some(format!(
        "{} {}",
        brand.unwrap_or("Tablet"),
        model.to_uppercase()
    ));
    Some(parsed)
}

fn parse_ipad(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    text: &str,
    _normalized: &str,
    tokens: &[String],
) -> Option<ParsedProduct> {
    let branch = IPAD_RE.captures(text).and_then(|captures| {
        captures
            .get(1)
            .map(|m| m.as_str().to_lowercase())
            .or(Some("base".to_string()))
    })?;
    let series = match branch.as_str() {
        "pro" => "ipad_pro",
        "air" => "ipad_air",
        "mini" => "ipad_mini",
        _ => "ipad",
    };
    // Keep the original spelling (with spaces intact) for chip codes: the
    // generic model_text splits "M1" into "m 1", which used to lose iPad
    // Pro M1/M2 generations. `latin_text` transliterates without splitting.
    let chip_text = super::normalize::latin_text(title);
    let mut display = parse_display_inches(title).or_else(|| display_from_attributes(attributes));
    if display.is_none()
        && branch == "base"
        && let Some(captures) = Regex::new(r"(?i)\bipad\s+(\d{1,2}[.,]\d)\b")
            .ok()
            .and_then(|regex| regex.captures(text))
        && let Ok(value) = captures[1].replace(',', ".").parse::<f32>()
        && (8.0..=15.0).contains(&value)
    {
        display = Some((value * 10.0).round() / 10.0);
    }
    if display.is_none()
        && matches!(branch.as_str(), "pro" | "air")
        && let Some(captures) =
            Regex::new(r#"(?i)\b(?:pro|air)\s+(\d{1,2}(?:[.,]\d)?)(?:\s|"|»|$)"#)
                .ok()
                .and_then(|regex| regex.captures(&chip_text))
        && let Ok(value) = captures[1].replace(',', ".").parse::<f32>()
        && (8.0..=15.0).contains(&value)
    {
        display = Some((value * 10.0).round() / 10.0);
    }
    let display_key = display.map(|value| format!("{value}").replace('.', "_"));
    let mut generation: Option<String> = None;
    let mut chip_based = false;
    if (branch == "air" || branch == "mini")
        && let Some(captures) = Regex::new(r"(?i)\b(?:air|mini)\s*(\d)\b")
            .ok()
            .and_then(|regex| regex.captures(text))
    {
        generation = Some(captures[1].to_string());
    }
    if generation.is_none()
        && let Some(captures) = Regex::new(r"(?i)\bm\s*([1-4])\b")
            .ok()
            .and_then(|regex| regex.captures(&chip_text))
    {
        generation = Some(format!("m{}", &captures[1]));
        chip_based = true;
    }
    if generation.is_none()
        && let Some(captures) = Regex::new(r"(?i)\b(a1[0-9]x?|a[0-9]{2})\b")
            .ok()
            .and_then(|regex| regex.captures(&chip_text))
    {
        generation = Some(captures[0].to_lowercase());
        chip_based = true;
    }
    if generation.is_none()
        && let Some(captures) = Regex::new(r"(?i)\b(?:ipad\s+)?(20\d{2})\b")
            .ok()
            .and_then(|regex| regex.captures(text))
    {
        generation = Some(captures[1].to_string());
    }
    if generation.is_none() && branch == "base" {
        // Explicit ordinals such as "iPad 10th Gen" / "iPad 10 gen" are
        // unambiguous even for two-digit generations.
        if let Some(captures) =
            Regex::new(r"(?i)\bipad\s*(?:\(?)(\d{1,2})(?:th|nd|rd|st|\s*(?:gen|generation))\b")
                .ok()
                .and_then(|regex| regex.captures(text))
        {
            generation = Some(captures[1].to_string());
        } else if let Some(captures) = Regex::new(r"(?i)\bipad\s*(?:\(?)(\d{1,2})")
            .ok()
            .and_then(|regex| regex.captures(text))
        {
            let end = captures.get(1).expect("digit capture exists").end();
            let rest = &text[end..];
            let mut chars = rest.chars();
            let next = chars.next();
            let decimal = matches!(next, Some('.' | ','))
                && chars
                    .next()
                    .is_some_and(|character| character.is_ascii_digit());
            let value = captures[1].to_string();
            // A bare "iPad 10" is the 10th generation; larger bare numbers
            // (11, 12.9) are ambiguous screen sizes of other iPad lines.
            if !decimal
                && !next.is_some_and(|character| character.is_ascii_digit())
                && !matches!(value.as_str(), "11" | "12" | "13" | "14" | "15" | "16")
            {
                generation = Some(value);
            }
        }
    }
    if generation.is_none() {
        // Distinguish Wi-Fi/Cellular and screen sizes via specs, but a bare
        // "iPad 64GB" without generation/size is not a reliable model.
        generation = match (branch.as_str(), display_key.as_deref()) {
            // Base iPad with a 10.9" display is the 10th generation.
            ("base", Some("10_9")) => Some("10".into()),
            (_, Some(key)) => Some(key.to_string()),
            _ => None,
        };
    }
    let mut generation = generation?;
    if chip_based && let Some(size) = &display_key {
        generation.push('_');
        generation.push_str(size);
    }
    let mut parsed = ParsedProduct::new("tablet");
    parsed.brand = Some("apple".into());
    parsed.series = Some(series.into());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{series}_{generation}"));
    parsed.variant = variant(
        tokens,
        title,
        &["pro", "max", "plus", "cellular", "wifi", "5g"],
    );
    if parsed.variant == "base" && branch == "base" {
        parsed.variant = "base".into();
    }
    parsed.display_name = Some(format!(
        "Apple iPad{} {}",
        match branch.as_str() {
            "pro" => " Pro",
            "air" => " Air",
            "mini" => " mini",
            _ => "",
        },
        generation.replace('_', " ").to_uppercase()
    ));
    parsed.specs.display_inches = display;
    Some(parsed)
}

fn parse_ebook(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    brand: Option<&str>,
) -> Option<ParsedProduct> {
    let text = lower(title);
    let brand = brand.unwrap_or_else(|| {
        if text.contains("kindle") {
            "amazon"
        } else if text.contains("pocketbook") {
            "pocketbook"
        } else if text.contains("boox") {
            "onyx"
        } else if text.contains("kobo") {
            "kobo"
        } else {
            "generic"
        }
    });
    let (series, generation): (String, Option<String>) = if text.contains("kindle") {
        let series = if text.contains("paperwhite") {
            "kindle_paperwhite"
        } else if text.contains("oasis") {
            "kindle_oasis"
        } else if text.contains("scribe") {
            "kindle_scribe"
        } else {
            "kindle"
        };
        let generation_key = Regex::new(r"(?i)\bpaperwhite\s*(\d{1,2})\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .map(|c| c[1].to_string())
            .or_else(|| {
                Regex::new(r"(?i)\bkindle\s*(\d{1,2})\b")
                    .ok()
                    .and_then(|regex| regex.captures(&text))
                    .map(|c| c[1].to_string())
            })
            .or_else(|| model_token_after_brand(title, attributes, &["kindle"]));
        (series.into(), generation_key)
    } else if text.contains("pocketbook") {
        (
            "pocketbook".into(),
            model_token_after_brand(title, attributes, &["pocketbook"])
                .or_else(|| model_code_from_listing(title, attributes, "ebook")),
        )
    } else if text.contains("boox") {
        (
            "boox".into(),
            model_token_after_brand(title, attributes, &["boox"])
                .or_else(|| model_code_from_listing(title, attributes, "ebook")),
        )
    } else if text.contains("kobo") {
        (
            "kobo".into(),
            model_token_after_brand(title, attributes, &["kobo"])
                .or_else(|| model_code_from_listing(title, attributes, "ebook")),
        )
    } else {
        (
            "ebook".into(),
            model_code_from_listing(title, attributes, "ebook"),
        )
    };
    let generation = generation?;
    let mut parsed = ParsedProduct::new("ebook");
    parsed.brand = Some(brand.to_string());
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{series}_{generation}"));
    parsed.display_name = Some(format!(
        "{} {} {}",
        title_case(brand),
        series.replace('_', " "),
        generation.to_uppercase()
    ));
    parsed.specs.display_inches =
        parse_display_inches(title).or_else(|| display_from_attributes(attributes));
    Some(parsed)
}

fn parse_graphics_tablet(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    brand: Option<&str>,
) -> Option<ParsedProduct> {
    let text = lower(title);
    let brand = brand.unwrap_or_else(|| {
        if text.contains("wacom") {
            "wacom"
        } else if text.contains("huion") {
            "huion"
        } else if text.contains("xp-pen") || text.contains("xp pen") {
            "xp_pen"
        } else {
            "generic"
        }
    });
    let series = if text.contains("intuos") {
        "intuos"
    } else if text.contains("kamvas") {
        "kamvas"
    } else if text.contains("deco") {
        "deco"
    } else if text.contains("one") && brand == "wacom" {
        "one"
    } else if text.contains("pro") && brand == "wacom" {
        "pro"
    } else {
        "tablet"
    };
    let generation = model_code_from_listing(title, attributes, "graphics_tablet")
        .or_else(|| model_token_after_brand(title, attributes, &["intuos", "kamvas", "deco"]))?;
    let mut parsed = ParsedProduct::new("graphics_tablet");
    parsed.brand = Some(brand.to_string());
    parsed.series = Some(series.into());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(generation.clone());
    parsed.display_name = Some(format!(
        "{} {} {}",
        title_case(brand),
        series,
        generation.to_uppercase()
    ));
    parsed.specs.display_inches =
        parse_display_inches(title).or_else(|| display_from_attributes(attributes));
    Some(parsed)
}

fn model_token_after_brand(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    markers: &[&str],
) -> Option<String> {
    let raw = raw_tokens(title);
    for (index, token) in raw.iter().enumerate() {
        if markers.iter().any(|marker| {
            let parts: Vec<&str> = marker.split(' ').collect();
            parts.len() == 1 && token == parts[0]
        }) {
            for next in raw.iter().skip(index + 1) {
                if next.chars().any(|ch| ch.is_ascii_digit())
                    && !matches!(next.as_str(), "gb" | "g" | "tb" | "hz" | "w" | "мм")
                    && next.len() <= 12
                {
                    return Some(next.clone());
                }
            }
        }
    }
    // Try multi-word marker in sequence.
    let joined = raw.join(" ");
    for marker in markers {
        if let Some(index) = joined.find(marker) {
            let tail = &joined[index + marker.len()..];
            if let Some(token) = tail
                .split_whitespace()
                .find(|token| token.chars().any(|ch| ch.is_ascii_digit()) && token.len() <= 12)
                && !matches!(token, "gb" | "g" | "tb" | "hz" | "w")
            {
                return Some(token.to_string());
            }
        }
    }
    let _ = attributes;
    None
}

fn title_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}
