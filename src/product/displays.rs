//! Monitors, televisions, projectors and TV/video players.

use std::collections::BTreeMap;

use serde_json::Value;

use super::attributes::{brand_from_title, model_code_from_listing, parse_wifi_cellular};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{
    display_from_attributes, latin_text, lower, parse_display_inches, parse_panel,
    parse_refresh_hz, parse_resolution,
};

fn brand_label(brand: Option<&str>) -> String {
    brand.map(title_case).unwrap_or_else(|| "Телевизор".into())
}

fn display_size(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<f32> {
    let _ = product_type;
    display_from_attributes(attributes).or_else(|| parse_display_inches(title))
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    match product_type {
        "monitor" => parse_monitor(title, attributes),
        "tv" => parse_tv(title, attributes),
        "projector" => parse_projector(title, attributes),
        "media_player" => parse_simple(title, attributes, "media_player", "Медиаплеер"),
        "satellite_tv" => parse_simple(title, attributes, "satellite_tv", "Спутниковый ресивер"),
        "other_tv" => parse_simple(title, attributes, "other_tv", "ТВ-оборудование"),
        _ => None,
    }
}

fn parse_monitor(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, "monitor");
    let display = display_size(title, attributes, "monitor");
    let resolution = parse_resolution(title);
    let refresh = parse_refresh_hz(title);
    let panel = parse_panel(title);
    let text = lower(title);
    let mut parsed = ParsedProduct::new("monitor");
    parsed.brand = brand.clone();
    parsed.series = Some("monitor".into());
    parsed.generation = Some(model.clone().unwrap_or_else(|| "generic".into()));
    parsed.model = model.clone();
    parsed.specs.display_inches = display;
    parsed.specs.resolution = resolution.clone();
    parsed.specs.refresh_hz = refresh;
    parsed.specs.panel = panel.clone();
    parsed.specs.form_factor = if text.contains("портатив") || text.contains("portable") {
        Some("portable".into())
    } else {
        None
    };
    let mut name = format!("{} Монитор", brand_label(brand.as_deref()));
    if let Some(model) = &model {
        name.push_str(&format!(" {}", model.to_uppercase()));
    }
    if let Some(display) = display {
        name.push_str(&format!(" {display}\""));
    }
    if let Some(resolution) = &resolution {
        name.push_str(&format!(" {resolution}"));
    }
    if let Some(hz) = refresh {
        name.push_str(&format!(" {hz} Гц"));
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_tv(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, "tv");
    let display = display_size(title, attributes, "tv");
    let resolution = parse_resolution(title);
    let refresh = parse_refresh_hz(title);
    let panel = parse_panel(title);
    let text = lower(title);
    let mut parsed = ParsedProduct::new("tv");
    parsed.brand = brand.clone();
    parsed.series = Some("tv".into());
    parsed.generation = Some(model.clone().unwrap_or_else(|| "generic".into()));
    parsed.model = model.clone();
    parsed.specs.display_inches = display;
    parsed.specs.resolution = resolution.clone();
    parsed.specs.refresh_hz = refresh;
    parsed.specs.panel = panel.clone();
    parsed.specs.connectivity = parse_wifi_cellular(title).or_else(|| {
        if text.contains("smart") || text.contains("смарт") {
            Some("smart".into())
        } else {
            None
        }
    });
    let mut name = format!("{} Телевизор", brand_label(brand.as_deref()));
    if let Some(model) = &model {
        name.push_str(&format!(" {}", model.to_uppercase()));
    }
    if let Some(display) = display {
        name.push_str(&format!(" {display}\""));
    }
    if let Some(resolution) = &resolution {
        name.push_str(&format!(" {resolution}"));
    }
    if let Some(panel) = &panel {
        name.push_str(&format!(" {}", panel.to_uppercase()));
    }
    if let Some(hz) = refresh {
        name.push_str(&format!(" {hz} Гц"));
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_projector(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, "projector");
    let text = latin_text(title);
    let resolution = parse_resolution(&text);
    let refresh = parse_refresh_hz(&text);
    let mut parsed = ParsedProduct::new("projector");
    parsed.brand = brand.clone();
    parsed.series = Some("projector".into());
    parsed.generation = Some(model.clone().unwrap_or_else(|| "generic".into()));
    parsed.model = model.clone();
    parsed.specs.resolution = resolution.clone();
    parsed.specs.refresh_hz = refresh;
    parsed.specs.extra.insert(
        "brightness".into(),
        regex_first(r"(?i)\b(\d{3,5})\s*(?:lm|лм|люмен\w*)\b", title).unwrap_or_default(),
    );
    let mut name = format!("{} Проектор", brand_label(brand.as_deref()));
    if let Some(model) = &model {
        name.push_str(&format!(" {}", model.to_uppercase()));
    }
    if let Some(resolution) = resolution {
        name.push_str(&format!(" {resolution}"));
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn regex_first(pattern: &str, text: &str) -> Option<String> {
    regex::Regex::new(pattern)
        .ok()
        .and_then(|regex| regex.captures(text))
        .map(|captures| captures[1].to_string())
}

fn parse_simple(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
    label: &str,
) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, product_type)?;
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand;
    parsed.series = Some(product_type.into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.display_name = Some(format!(
        "{} {} {}",
        parsed
            .brand
            .clone()
            .map(|value| title_case(&value))
            .unwrap_or_default(),
        label,
        model.to_uppercase()
    ));
    Some(parsed)
}
