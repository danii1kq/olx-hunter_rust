//! Personal care devices: shavers, trimmers, hair dryers, scales.

use std::collections::BTreeMap;

use serde_json::Value;

use super::attributes::{brand_from_title, branded_model_parts, model_code_from_listing};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{lower, model_tokens, parse_power_w, variant_token_list};

fn label(product_type: &str) -> &'static str {
    match product_type {
        "shaver_trimmer" => "Бритва / триммер",
        "hair_dryer" => "Фен",
        "scales" => "Весы",
        _ => "Прибор для ухода",
    }
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let code = model_code_from_listing(title, attributes, product_type);
    let fallback = if code.is_none() {
        branded_model_parts(title, brand.as_deref(), product_type)
    } else {
        None
    };
    let (series, generation, model) = if let Some(code) = code {
        let prefix: String = code
            .chars()
            .take_while(|ch| ch.is_ascii_alphabetic())
            .collect();
        let series = if prefix.len() >= 2 {
            prefix
        } else {
            brand.clone().unwrap_or_else(|| product_type.to_string())
        };
        let generation = code
            .strip_prefix(&series)
            .filter(|rest| !rest.is_empty())
            .unwrap_or(&code)
            .to_string();
        (series, generation, code)
    } else {
        fallback?
    };
    let text = lower(title);
    let series = if product_type == "shaver_trimmer" {
        if text.contains("эпилятор") || text.contains("epilator") {
            "epilator".into()
        } else if text.contains("машинка") || text.contains("trimmer") || text.contains("триммер")
        {
            "trimmer".into()
        } else {
            "shaver".into()
        }
    } else {
        series
    };
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand.clone();
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation);
    parsed.model = Some(model.clone());
    let variants = variant_token_list(
        &model_tokens(title),
        &[
            "pro", "plus", "max", "ultra", "mini", "lite", "se", "wet", "dry",
        ],
    );
    parsed.variant = if variants.is_empty() {
        "base".into()
    } else {
        variants.join("_")
    };
    parsed.specs.power_w = parse_power_w(title);
    parsed.display_name = Some(format!(
        "{} {} {}",
        brand.as_deref().map(title_case).unwrap_or_default(),
        label(product_type),
        model.to_uppercase()
    ));
    let _ = (series, &text);
    Some(parsed)
}
