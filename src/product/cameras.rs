//! Cameras, lenses, camcorders, action cameras and photo accessories.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{brand_from_title, branded_model_parts, model_code_from_listing};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{
    join_variant, lower, model_tokens, parse_display_inches, variant_token_list,
};

static FOCAL_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(\d{1,3}(?:-\d{1,3})?)\s*mm\b").expect("valid regex"));
static APERTURE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(?:f|а)/?\s*(\d(?:[.,]\d)?)\b").expect("valid regex"));

fn roman_variant(tokens: &[String]) -> String {
    let variants = variant_token_list(
        tokens,
        &[
            "pro", "max", "ii", "iii", "iv", "v", "mark", "plus", "ultra", "lite", "se",
        ],
    );
    join_variant(&variants)
}

fn parse_action_camera(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = lower(title);
    let brand = brand_from_title(title, attributes).or_else(|| {
        if text.contains("gopro") {
            Some("gopro".into())
        } else if text.contains("dji") {
            Some("dji".into())
        } else if text.contains("insta360") {
            Some("insta360".into())
        } else {
            None
        }
    })?;
    let tokens = model_tokens(title);
    let (series, generation) = if text.contains("gopro") {
        let number = Regex::new(r"(?i)\b(?:hero|max)\s*(\d{1,2})\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .map(|captures| captures[1].to_string())
            .or_else(|| {
                if text.contains("max") {
                    Some("max".into())
                } else if text.contains("session") {
                    Some("session".into())
                } else {
                    None
                }
            })?;
        (
            if (text.contains("max") && number != "max") || text.contains("hero") {
                "hero".to_string()
            } else {
                "max".to_string()
            },
            number,
        )
    } else if text.contains("osmo") || text.contains("action") {
        let number = Regex::new(r"(?i)\b(?:action|osmo|pocket)\s*(\d)\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .map(|captures| captures[1].to_string())?;
        ("osmo_action".to_string(), number)
    } else if text.contains("insta360") {
        let generation = Regex::new(r"(?i)\b(x\d|go\s*\d|ace\s*pro|one\s*r)\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .map(|captures| captures[1].replace(' ', "_").to_lowercase())?;
        ("insta360".to_string(), generation)
    } else {
        let code = model_code_from_listing(title, attributes, "action_camera")?;
        ("action".to_string(), code)
    };
    let mut parsed = ParsedProduct::new("action_camera");
    parsed.brand = Some(brand);
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{series}_{generation}"));
    parsed.variant = roman_variant(&tokens);
    parsed.specs.resolution = super::normalize::parse_resolution(title);
    parsed.display_name = Some(format!(
        "{} {} {}",
        parsed.brand.as_deref().map(title_case).unwrap_or_default(),
        series.replace('_', " ").to_uppercase(),
        generation.to_uppercase()
    ));
    Some(parsed)
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    match product_type {
        "action_camera" => parse_action_camera(title, attributes),
        "lens" => parse_lens(title, attributes),
        _ => parse_camera_like(title, attributes, product_type),
    }
}

fn parse_camera_like(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = lower(title);
    let tokens = model_tokens(title);
    let (series, generation, model) =
        if let Some(code) = model_code_from_listing(title, attributes, product_type) {
            let series = if text.contains("eos") {
                "eos".to_string()
            } else if product_type == "camera" && brand.as_deref() == Some("sony") {
                if text.contains("alpha") || code.starts_with('a') {
                    "alpha".into()
                } else {
                    "cyber_shot".into()
                }
            } else {
                let prefix: String = code
                    .chars()
                    .take_while(|ch| ch.is_ascii_alphabetic())
                    .collect();
                if prefix.chars().count() >= 2 {
                    prefix
                } else {
                    brand.clone().unwrap_or_else(|| product_type.to_string())
                }
            };
            let generation = code
                .strip_prefix(&series)
                .filter(|rest| !rest.is_empty())
                .unwrap_or(&code)
                .trim_start_matches('_')
                .to_string();
            (
                series,
                generation,
                format!(
                    "{}_{}",
                    brand.clone().unwrap_or_else(|| product_type.to_string()),
                    code
                ),
            )
        } else {
            let (series, generation, model) =
                branded_model_parts(title, brand.as_deref(), product_type)?;
            (series, generation, model)
        };
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand.clone();
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(model.clone());
    parsed.variant = roman_variant(&tokens);
    if product_type == "lens" {
        parsed.specs.lens_mount = mount_of(&text);
        parsed.specs.focal_length_mm = FOCAL_RE
            .captures(&text)
            .map(|captures| captures[1].to_string());
        parsed.specs.aperture = APERTURE_RE
            .captures(&text)
            .map(|captures| captures[1].replace(',', "."));
    }
    if product_type == "camera" {
        parsed.specs.lens_mount = mount_of(&text);
        parsed.specs.display_inches = parse_display_inches(title);
    }
    parsed.display_name = Some(format!(
        "{} {} {}",
        brand.as_deref().map(title_case).unwrap_or_default(),
        if text.contains("eos") && series == "eos" {
            "EOS".into()
        } else {
            series.replace('_', " ").to_uppercase()
        },
        model.replace('_', " ").to_uppercase()
    ));
    Some(parsed)
}

fn parse_lens(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = lower(title);
    let mount = mount_of(&text);
    let focal = FOCAL_RE
        .captures(&text)
        .map(|captures| captures[1].to_string());
    let model_code = model_code_from_listing(title, attributes, "lens");
    let (series, generation, model) = if let Some(code) = model_code {
        let prefix: String = code
            .chars()
            .take_while(|ch| ch.is_ascii_alphabetic())
            .collect();
        let series = if prefix.chars().count() >= 2 {
            prefix
        } else {
            brand.clone().unwrap_or_else(|| "lens".into())
        };
        let generation = code
            .strip_prefix(&series)
            .filter(|rest| !rest.is_empty())
            .unwrap_or(&code)
            .to_string();
        (
            series,
            generation,
            format!("{code}_{}", focal.clone().unwrap_or_default()),
        )
    } else {
        // Lenses can be unambiguously identified by mount, focal range and
        // aperture when no product-line code is printed in the title.
        let focal = focal.clone()?;
        let mount = mount.clone()?;
        (
            mount.clone(),
            focal.replace('-', "_"),
            format!("{}_{}", mount, focal.replace('-', "_")),
        )
    };
    let mut parsed = ParsedProduct::new("lens");
    parsed.brand = brand.clone();
    parsed.series = Some(series);
    parsed.generation = Some(generation);
    parsed.model = Some(model);
    parsed.specs.lens_mount = mount;
    parsed.specs.focal_length_mm = focal;
    parsed.specs.aperture = APERTURE_RE
        .captures(&text)
        .map(|captures| captures[1].replace(',', "."));
    parsed.variant = roman_variant(&model_tokens(title));
    parsed.display_name = Some(format!(
        "{} Объектив {} мм",
        brand.as_deref().map(title_case).unwrap_or_default(),
        parsed.specs.focal_length_mm.clone().unwrap_or_default()
    ));
    Some(parsed)
}

fn mount_of(text: &str) -> Option<String> {
    for (marker, mount) in [
        ("canon rf", "rf"),
        ("rf mount", "rf"),
        ("canon ef", "ef"),
        ("ef mount", "ef"),
        ("e-mount", "sony_e"),
        ("sony e", "sony_e"),
        ("fe mount", "sony_e"),
        ("nikon z", "nikon_z"),
        ("z mount", "nikon_z"),
        ("f mount", "nikon_f"),
        ("m42", "m42"),
        ("micro 4/3", "mft"),
        ("micro four thirds", "mft"),
        ("mft", "mft"),
    ] {
        if text.contains(marker) {
            return Some(mount.into());
        }
    }
    None
}
