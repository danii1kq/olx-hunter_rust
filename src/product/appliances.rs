//! Home and kitchen appliances.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{
    attribute_by_keys, attribute_text, brand_from_title, branded_model_parts,
    model_code_from_listing,
};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{
    lower, model_tokens, parse_load_kg, parse_power_w, parse_volume_liters, variant_token_list,
};

static LOAD_ATTR_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\d{1,2}(?:[.,]\d)?)").expect("valid regex"));

fn product_label(product_type: &str) -> &'static str {
    match product_type {
        "refrigerator" => "Холодильник",
        "washing_machine" => "Стиральная машина",
        "vacuum_cleaner" => "Пылесос",
        "iron" => "Утюг",
        "sewing_machine" => "Швейная машина",
        "knitting_machine" => "Вязальная машина",
        "water_filter" => "Фильтр для воды",
        "microwave" => "Микроволновая печь",
        "stove" => "Плита",
        "kettle" => "Чайник",
        "coffee_machine" => "Кофемашина",
        "food_processor" => "Кухонный комбайн",
        "multicooker" => "Мультиварка",
        "bread_maker" => "Хлебопечка",
        "dishwasher" => "Посудомоечная машина",
        "range_hood" => "Вытяжка",
        _ => "Техника",
    }
}

fn load_from_attrs(attributes: &BTreeMap<String, Value>) -> Option<f32> {
    let text = attribute_by_keys(attributes, &["load", "загрузк"])?;
    let captures = LOAD_ATTR_RE.captures(&text)?;
    let value: f32 = captures[1].replace(',', ".").parse().ok()?;
    (3.0..=20.0).contains(&value).then_some(value)
}

fn volume_from_attrs(attributes: &BTreeMap<String, Value>) -> Option<u32> {
    let text = attribute_by_keys(attributes, &["volume", "объем", "объём", "литраж"])?;
    parse_volume_liters(&format!("{text} л")).or_else(|| {
        text.trim()
            .parse::<u32>()
            .ok()
            .filter(|value| (50..=1500).contains(value))
    })
}

fn place_settings(title: &str, attributes: &BTreeMap<String, Value>) -> Option<u32> {
    let text = format!("{} {}", title, attribute_text(attributes));
    Regex::new(r"(?i)\b(\d{1,2})\s*(?:комплект|персон|предмет|sets|place)")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .and_then(|captures| captures[1].parse::<u32>().ok())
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
    // A model code that is only a capacity/unit word is not a model.
    if matches!(model.as_str(), "gb" | "kg" | "w" | "vt" | "btu" | "l") {
        return None;
    }
    let text = lower(title);
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand.clone();
    let series = match product_type {
        "vacuum_cleaner"
            if text.contains("робот") || text.contains("robot") || text.contains("roomba") =>
        {
            "robot".to_string()
        }
        "washing_machine" if text.contains("сушильн") || text.contains("washer dryer") => {
            "washer_dryer".to_string()
        }
        _ => series,
    };
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(model.clone());
    parsed.variant = {
        let variants = variant_token_list(
            &model_tokens(title),
            &[
                "pro", "plus", "max", "ultra", "mini", "inverter", "steam", "smart",
            ],
        );
        if variants.is_empty() {
            "base".into()
        } else {
            variants.join("_")
        }
    };

    match product_type {
        "refrigerator" => {
            parsed.specs.volume_l =
                parse_volume_liters(title).or_else(|| volume_from_attrs(attributes));
        }
        "washing_machine" => {
            parsed.specs.load_kg = parse_load_kg(title).or_else(|| load_from_attrs(attributes));
            parsed.specs.power_w = parse_power_w(title);
        }
        "dishwasher" => {
            parsed.specs.extra.insert(
                "place_settings".into(),
                place_settings(title, attributes)
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
            );
        }
        "vacuum_cleaner"
        | "iron"
        | "kettle"
        | "coffee_machine"
        | "food_processor"
        | "multicooker"
        | "bread_maker"
        | "range_hood"
        | "sewing_machine"
        | "knitting_machine"
        | "water_filter"
        | "other_home_appliance"
        | "other_kitchen_appliance" => {
            parsed.specs.power_w = parse_power_w(title);
            if product_type == "kettle" {
                parsed.specs.volume_l = Regex::new(r"(?i)\b(\d(?:[.,]\d)?)\s*л\b")
                    .ok()
                    .and_then(|regex| regex.captures(title))
                    .and_then(|captures| captures[1].replace(',', ".").parse::<f32>().ok())
                    .map(|value| (value * 10.0).round() as u32);
            }
        }
        "microwave" | "stove" => {
            parsed.specs.volume_l =
                parse_volume_liters(title).or_else(|| volume_from_attrs(attributes));
            parsed.specs.power_w = parse_power_w(title);
        }
        _ => {}
    }

    let brand_label = brand.as_deref().map(title_case).unwrap_or_default();
    let mut name = format!(
        "{} {} {}",
        brand_label,
        product_label(product_type),
        model.to_uppercase()
    );
    if let Some(volume) = parsed.specs.volume_l {
        if product_type == "kettle" {
            name.push_str(&format!(" {:.1} л", volume as f32 / 10.0));
        } else {
            name.push_str(&format!(" {volume} л"));
        }
    }
    if let Some(load) = parsed.specs.load_kg {
        name.push_str(&format!(" {:.1} кг", (load * 10.0).round() / 10.0));
    }
    parsed.display_name = Some(name);
    Some(parsed)
}
