//! Headphones, speakers, amplifiers, turntables and other audio equipment.

use std::collections::BTreeMap;

use regex::Regex;
use serde_json::Value;

use super::attributes::{brand_from_title, branded_model_parts, model_code_from_listing};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{join_variant, lower, model_tokens, variant_token_list};

const AUDIO_VARIANTS: &[&str] = &[
    "pro", "max", "ultra", "plus", "mini", "anc", "se", "fe", "air", "lite", "rgb", "tws",
    "portable", "oled",
];

fn generic_audio(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
    default_series: &str,
) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let (series, generation, model) = branded_model_parts(title, brand.as_deref(), product_type)?;
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand;
    parsed.series = Some(if series.is_empty() || series.len() < 2 {
        default_series.to_string()
    } else {
        series
    });
    parsed.generation = Some(generation);
    parsed.model = Some(model.clone());
    let tokens = model_tokens(title);
    let variants = variant_token_list(&tokens, AUDIO_VARIANTS);
    parsed.variant = join_variant(&variants);
    parsed.display_name = Some(format!(
        "{} {}",
        parsed
            .brand
            .as_deref()
            .map(title_case)
            .unwrap_or_else(|| title_case(default_series)),
        model.replace('_', " ").to_uppercase()
    ));
    Some(parsed)
}

fn parse_apple_audio(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = lower(title);
    if !text.contains("airpods") {
        return None;
    }
    let brand = brand_from_title(title, attributes).or_else(|| Some("apple".into()));
    let brand_value = brand.clone().unwrap_or_else(|| "apple".into());
    let (series, generation, model) = if text.contains("max") {
        (
            "airpods_max".to_string(),
            "max".to_string(),
            "airpods_max".to_string(),
        )
    } else if text.contains("pro") {
        let number = Regex::new(r"(?i)\bpro\s*(\d)\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .map(|captures| captures[1].to_string())
            .unwrap_or_else(|| "1".into());
        (
            "airpods_pro".to_string(),
            format!("pro_{number}"),
            format!("airpods_pro_{number}"),
        )
    } else {
        let number = Regex::new(r"(?i)\bairpods\s*(\d)\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .map(|captures| captures[1].to_string())
            .unwrap_or_else(|| "2".into());
        (
            "airpods".to_string(),
            number.clone(),
            format!("airpods_{number}"),
        )
    };
    let mut parsed = ParsedProduct::new("headphones");
    parsed.brand = Some(brand_value);
    parsed.series = Some(series);
    parsed.generation = Some(generation);
    parsed.model = Some(model.clone());
    let words = variant_token_list(&model_tokens(title), AUDIO_VARIANTS);
    let mut words = words;
    let compact: String = text
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect();
    if compact.contains("usbc") || compact.contains("typec") || compact.contains("usbtypec") {
        words.push("usb_c".into());
    }
    if compact.contains("lightning") {
        words.push("lightning".into());
    }
    words.sort();
    words.dedup();
    parsed.variant = join_variant(&words);
    parsed.display_name = Some(format!("Apple {}", model.replace('_', " ")));
    Some(parsed)
}

fn parse_galaxy_buds(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = lower(title);
    if !text.contains("galaxy buds") && !text.contains("galaxy buds") {
        return None;
    }
    let brand = brand_from_title(title, attributes).or_else(|| Some("samsung".into()));
    let generation = Regex::new(r"(?i)\b(?:galaxy\s+)?buds\s*(\d)?(?:\s+(pro|live|fe|plus))?")
        .ok()
        .and_then(|regex| regex.captures(&text))?;
    let number = generation.get(1).map(|m| m.as_str().to_string());
    let suffix = generation.get(2).map(|m| m.as_str().to_lowercase());
    let has_suffix = suffix.is_some();
    let generation_key = match (number, suffix.clone()) {
        (Some(number), Some(suffix)) => format!("{number}_{suffix}"),
        (Some(number), None) => number,
        (None, Some(suffix)) => suffix,
        _ => "generic".into(),
    };
    let mut parsed = ParsedProduct::new("headphones");
    parsed.brand = brand.or_else(|| Some("samsung".into()));
    parsed.series = Some("galaxy_buds".into());
    parsed.generation = Some(generation_key.clone());
    parsed.model = Some(format!("galaxy_buds_{generation_key}"));
    parsed.variant = if has_suffix || generation_key.contains('_') {
        generation_key.clone()
    } else {
        "base".into()
    };
    parsed.display_name = Some(format!(
        "Samsung Galaxy Buds {}",
        generation_key.replace('_', " ")
    ));
    Some(parsed)
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let parsed = match product_type {
        "headphones" => parse_apple_audio(title, attributes)
            .or_else(|| parse_galaxy_buds(title, attributes))
            .or_else(|| generic_audio(title, attributes, "headphones", "headphones")),
        "portable_speaker" => generic_audio(title, attributes, "portable_speaker", "speaker"),
        "speakers" => generic_audio(title, attributes, "speakers", "speakers"),
        "amplifier" => generic_audio(title, attributes, "amplifier", "amplifier"),
        "turntable" => generic_audio(title, attributes, "turntable", "turntable"),
        "car_stereo" => generic_audio(title, attributes, "car_stereo", "car_stereo"),
        "music_center" => generic_audio(title, attributes, "music_center", "music_center"),
        "mp3_player" => generic_audio(title, attributes, "mp3_player", "mp3_player"),
        "radio_receiver" | "other_audio" => generic_audio(title, attributes, product_type, "audio"),
        _ => None,
    }?;
    let mut parsed = parsed;
    if parsed.model.is_none() {
        parsed.model = model_code_from_listing(title, attributes, product_type);
    }
    Some(parsed)
}
