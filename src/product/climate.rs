//! Climate equipment: conditioners, heaters, fans, purifiers and sensors.

use std::collections::BTreeMap;

use serde_json::Value;

use super::attributes::{
    attribute_by_keys, attribute_text, brand_from_title, branded_model_parts,
    model_code_from_listing,
};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{
    lower, model_tokens, parse_area_m2, parse_btu, parse_power_w, variant_token_list,
};

fn product_label(product_type: &str) -> &'static str {
    match product_type {
        "air_conditioner" => "Кондиционер",
        "heater" => "Обогреватель",
        "fan" => "Вентилятор",
        "air_purifier" => "Очиститель воздуха",
        "humidifier" => "Увлажнитель воздуха",
        "thermometer" => "Термометр",
        _ => "Климатическая техника",
    }
}

fn heater_kind(title: &str) -> &'static str {
    let text = lower(title);
    if text.contains("маслян") {
        "oil"
    } else if text.contains("конвектор") {
        "convector"
    } else if text.contains("тепловентилятор") {
        "fan_heater"
    } else if text.contains("тепловая пушка") || text.contains("тепловую пушку")
    {
        "heat_gun"
    } else if text.contains("инфракрасн") {
        "infrared"
    } else if text.contains("завес") {
        "curtain"
    } else {
        "heater"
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
        (series, generation, Some(code))
    } else if let Some((series, generation, model)) = fallback {
        (series, generation, Some(model))
    } else {
        ("generic".to_string(), "generic".to_string(), None)
    };
    let text = lower(title);
    let attr_text = attribute_text(attributes);
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand.clone();
    parsed.series = Some(if product_type == "heater" {
        format!("heater_{}", heater_kind(title))
    } else {
        series
    });
    parsed.generation = Some(generation);
    parsed.model = model;
    parsed.variant = {
        let variants = variant_token_list(
            &model_tokens(title),
            &["pro", "plus", "max", "mini", "smart", "inverter", "wifi"],
        );
        if variants.is_empty() {
            "base".into()
        } else {
            variants.join("_")
        }
    };
    parsed.specs.power_w = parse_power_w(title);
    parsed.specs.btu = if product_type == "air_conditioner" {
        parse_btu(title)
            .or_else(|| parse_btu(&attr_text))
            .or_else(|| {
                attribute_by_keys(attributes, &["btu", "мощность охлаждения", "cooling"])
                    .and_then(|value| parse_btu(&format!("{value} btu")))
            })
    } else {
        None
    };
    parsed.specs.area_m2 = parse_area_m2(title).or_else(|| parse_area_m2(&attr_text));
    parsed.specs.inverter = if text.contains("инвертор") || text.contains("inverter") {
        Some(true)
    } else if text.contains("неинвертор") || text.contains("on/off") {
        Some(false)
    } else {
        attribute_by_keys(attributes, &["inverter", "инвертор"]).map(|value| {
            let value = lower(&value);
            value.contains("да")
                || value == "true"
                || value.contains("yes")
                || value.contains("инвертор")
        })
    };
    if product_type == "air_purifier" || product_type == "humidifier" {
        parsed.specs.extra.insert(
            "tank_ml".into(),
            regex_number(r"(?i)(\d{1,2}(?:[.,]\d)?)\s*л\b", title)
                .map(|v| v.replace(',', "."))
                .unwrap_or_default(),
        );
    }
    let brand_label = brand.as_deref().map(title_case).unwrap_or_default();
    let mut name = format!("{} {}", brand_label, product_label(product_type));
    if let Some(model) = &parsed.model {
        name.push_str(&format!(" {}", model.to_uppercase()));
    }
    if let Some(btu) = parsed.specs.btu {
        name.push_str(&format!(" {btu} BTU"));
    }
    if let Some(power) = parsed.specs.power_w {
        name.push_str(&format!(" {power} Вт"));
    }
    if let Some(area) = parsed.specs.area_m2 {
        name.push_str(&format!(" {area} м²"));
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn regex_number(pattern: &str, text: &str) -> Option<String> {
    regex::Regex::new(pattern)
        .ok()
        .and_then(|regex| regex.captures(text))
        .map(|captures| captures[1].to_string())
}
