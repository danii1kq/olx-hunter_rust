//! Consoles and games.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::memory_specs;
use super::identity::ParsedProduct;
use super::normalize::{
    join_variant, latin_text, lower, model_tokens, raw_tokens, variant_token_list,
};

static PS_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(?:playstation|\bps)\s*([1-5])\b").expect("valid regex"));
static XBOX_SERIES_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bseries\s+([xs])\b").expect("valid regex"));
static XBOX_ONE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\bxbox\s+one(?:\s+([xs])\b)?").expect("valid regex"));
static STORAGE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(\d{1,4})\s*(?:gb|гб|tb|тб)\b").expect("valid regex"));

fn console_storage(title: &str) -> Option<u32> {
    let (storage, _, _, _) = memory_specs(title, &BTreeMap::new());
    if storage.is_some() {
        return storage;
    }
    // Keep explicit numbers meaningful even when written without a space.
    STORAGE_RE.captures_iter(title).find_map(|captures| {
        let number: u32 = captures[1].parse().ok()?;
        let unit = captures[0].to_lowercase();
        if unit.contains('т') || unit.contains("tb") {
            Some(number * 1024)
        } else if number >= 8 {
            Some(number)
        } else {
            None
        }
    })
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    match product_type {
        "console" => parse_console(title, attributes),
        "game" => parse_game(title, attributes),
        _ => None,
    }
}

fn parse_console(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = latin_text(title);
    let tokens = model_tokens(title);
    let storage = console_storage(title);
    let mut parsed = ParsedProduct::new("console");
    if let Some(captures) = PS_RE.captures(&text) {
        let generation = captures[1].to_string();
        parsed.brand = Some("sony".into());
        parsed.series = Some("playstation".into());
        parsed.generation = Some(generation.clone());
        parsed.model = Some(format!("playstation_{generation}"));
        let mut variants = variant_token_list(&tokens, &["pro", "slim", "digital", "fat"]);
        if text.contains("digital") || text.contains("без дисковод") {
            if !variants.iter().any(|token| token == "digital") {
                variants.push("digital".into());
            }
            parsed.specs.media_type = Some("digital".into());
        } else if text.contains("disc") || text.contains("дисковод") || text.contains("blu-ray")
        {
            parsed.specs.media_type = Some("disc".into());
        }
        variants.sort();
        variants.dedup();
        parsed.variant = join_variant(&variants);
        parsed.display_name = Some(format!("Sony PlayStation {generation}"));
    } else if text.contains("xbox") || text.contains("иксбокс") {
        let (generation, default_digital) = if let Some(captures) = XBOX_SERIES_RE.captures(&text) {
            (
                format!("series_{}", captures[1].to_lowercase()),
                captures[1].eq_ignore_ascii_case("s"),
            )
        } else if let Some(captures) = XBOX_ONE_RE.captures(&text) {
            let suffix = captures
                .get(1)
                .map(|m| format!("_{}", m.as_str().to_lowercase()))
                .unwrap_or_default();
            (format!("one{suffix}"), false)
        } else if text.contains("360") {
            ("360".into(), false)
        } else {
            ("original".into(), false)
        };
        parsed.brand = Some("microsoft".into());
        parsed.series = Some("xbox".into());
        parsed.generation = Some(generation.clone());
        parsed.model = Some(format!("xbox_{generation}"));
        let mut variants = variant_token_list(&tokens, &["digital", "slim"]);
        let is_digital =
            default_digital || text.contains("digital") || text.contains("all-digital");
        if is_digital {
            if !variants.iter().any(|token| token == "digital") {
                variants.push("digital".into());
            }
            parsed.specs.media_type = Some("digital".into());
        } else if text.contains("disc") || text.contains("дисковод") {
            parsed.specs.media_type = Some("disc".into());
        }
        variants.sort();
        variants.dedup();
        parsed.variant = join_variant(&variants);
        parsed.display_name = Some(format!(
            "Microsoft Xbox {}",
            generation.replace('_', " ").to_uppercase()
        ));
    } else if text.contains("steam deck") {
        let oled = text.contains("oled");
        parsed.brand = Some("valve".into());
        parsed.series = Some("steam_deck".into());
        parsed.generation = Some(if oled { "oled" } else { "lcd" }.into());
        parsed.model = Some(if oled {
            "steam_deck_oled".into()
        } else {
            "steam_deck".into()
        });
        parsed.variant = if oled { "oled".into() } else { "base".into() };
        parsed.specs.media_type = Some("digital".into());
        parsed.display_name = Some(if oled {
            "Valve Steam Deck OLED".into()
        } else {
            "Valve Steam Deck".into()
        });
    } else if text.contains("nintendo") || text.contains("switch") {
        let generation = if Regex::new(r"(?i)\bswitch\s*2\b").is_ok_and(|r| r.is_match(&text)) {
            "2"
        } else {
            "1"
        };
        parsed.brand = Some("nintendo".into());
        parsed.series = Some("switch".into());
        parsed.generation = Some(generation.into());
        parsed.model = Some(format!("nintendo_switch_{generation}"));
        let variants = variant_token_list(&tokens, &["oled", "lite", "v2"]);
        parsed.variant = join_variant(&variants);
        parsed.specs.media_type = Some("cartridge".into());
        parsed.display_name = Some(format!(
            "Nintendo Switch {}{}",
            if generation == "2" { "2" } else { "" },
            if parsed.variant.contains("oled") {
                " OLED"
            } else if parsed.variant.contains("lite") {
                " Lite"
            } else {
                ""
            }
        ));
    } else {
        return None;
    }
    parsed.product_type = "console".into();
    parsed.specs.storage_gb = storage;
    parsed.specs.platform = parsed.series.clone();
    let _ = attributes;
    Some(parsed)
}

fn parse_game(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = latin_text(title);
    let lower_title = lower(title);
    let platform = if PS_RE.is_match(&text) && !text.contains("xbox") {
        let ps = PS_RE.captures(&text)?;
        if &ps[1] == "5" {
            "ps5"
        } else if &ps[1] == "4" {
            "ps4"
        } else if &ps[1] == "3" {
            "ps3"
        } else {
            "playstation"
        }
    } else if text.contains("xbox") {
        if lower_title.contains("series") {
            "xbox_series"
        } else {
            "xbox_one"
        }
    } else if text.contains("switch") || text.contains("nintendo") {
        "switch"
    } else if lower_title.contains("pc")
        || lower_title.contains("steam")
        || lower_title.contains("windows")
        || attributes
            .keys()
            .any(|key| key.to_lowercase().contains("platform"))
    {
        "pc"
    } else {
        return None;
    };
    let noise = [
        "игра",
        "игры",
        "диск",
        "для",
        "playstation",
        "ps5",
        "ps4",
        "ps3",
        "sony",
        "xbox",
        "one",
        "series",
        "x",
        "s",
        "nintendo",
        "switch",
        "pc",
        "steam",
        "windows",
        "game",
        "новый",
        "новая",
        "б/у",
        "бу",
        "лицензия",
        "лицензионный",
        "edition",
        "издание",
        "версия",
    ];
    let tokens = raw_tokens(title)
        .into_iter()
        .filter(|token| !noise.contains(&token.as_str()))
        .filter(|token| !matches!(token.as_str(), "1" | "2" | "3" | "4" | "5"))
        .collect::<Vec<_>>();
    if tokens.is_empty() {
        return None;
    }
    let slug = tokens.join("_");
    let variants = variant_token_list(
        &model_tokens(title),
        &[
            "deluxe",
            "ultimate",
            "standard",
            "collector",
            "goty",
            "premium",
            "complete",
        ],
    );
    let mut parsed = ParsedProduct::new("game");
    parsed.brand = None;
    parsed.series = Some(platform.into());
    parsed.generation = Some(slug.clone());
    parsed.model = Some(slug.clone());
    parsed.variant = join_variant(&variants);
    parsed.specs.platform = Some(platform.into());
    parsed.specs.revision = Some(parsed.variant.clone());
    parsed.display_name = Some(title.trim().to_string());
    let _ = attributes;
    Some(parsed)
}
