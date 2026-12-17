//! Smartwatches, network equipment, UPS, other electronics and
//! non-comparable digital offers (SIM cards, tariffs, accounts).

use std::collections::BTreeMap;

use regex::Regex;
use serde_json::Value;

use super::attributes::{
    attribute_by_keys, brand_from_title, branded_model_parts, model_code_from_listing,
    parse_wifi_cellular,
};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{
    join_variant, latin_text, lower, model_tokens, parse_resolution, variant_token_list,
};

fn parse_watch(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = latin_text(title);
    let lower_text = lower(title);
    let size_mm = Regex::new(r"(?i)\b(\d{2})\s*mm\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_string())
        .or_else(|| {
            attribute_by_keys(attributes, &["size", "диаметр", "ширина"]).and_then(|value| {
                Regex::new(r"(\d{2})")
                    .ok()?
                    .captures(&value)
                    .map(|c| c[1].to_string())
            })
        });
    let tokens = model_tokens(title);
    let (brand, series, generation, model) =
        if lower_text.contains("apple watch") || brand.as_deref() == Some("apple") {
            let (series, generation) = if text.contains("ultra") {
                ("apple_watch_ultra", "ultra".to_string())
            } else if text.contains("se") {
                ("apple_watch_se", "se".to_string())
            } else {
                let number = Regex::new(r"(?i)\b(?:series|watch)\s*(\d{1,2})\b")
                    .ok()
                    .and_then(|regex| regex.captures(&text))
                    .map(|captures| captures[1].to_string())
                    .unwrap_or_else(|| "generic".into());
                ("apple_watch", number)
            };
            (
                Some("apple".to_string()),
                series.to_string(),
                generation.clone(),
                format!("{series}_{generation}"),
            )
        } else if lower_text.contains("galaxy watch") || lower_text.contains("galaxy fit") {
            let (series, generation) = if Regex::new(r"(?i)\bwatch\s*(\d)\b")
                .ok()
                .and_then(|regex| regex.captures(&text))
                .is_some()
            {
                let number = Regex::new(r"(?i)\bwatch\s*(\d)\b")
                    .ok()
                    .and_then(|regex| regex.captures(&text))
                    .map(|captures| captures[1].to_string())?;
                ("galaxy_watch", number)
            } else if text.contains("watch active") {
                let number = Regex::new(r"(?i)active\s*(\d)")
                    .ok()
                    .and_then(|regex| regex.captures(&text))
                    .map(|captures| captures[1].to_string())
                    .unwrap_or_else(|| "1".into());
                ("galaxy_watch_active", number)
            } else if text.contains("watch fe") {
                ("galaxy_watch", "fe".into())
            } else if text.contains("watch ultra") {
                ("galaxy_watch", "ultra".into())
            } else if text.contains("fit") {
                let number = Regex::new(r"(?i)fit\s*(\d)")
                    .ok()
                    .and_then(|regex| regex.captures(&text))
                    .map(|captures| captures[1].to_string())
                    .unwrap_or_else(|| "3".into());
                ("galaxy_fit", number)
            } else {
                return None;
            };
            (
                brand.or_else(|| Some("samsung".into())),
                series.to_string(),
                generation.clone(),
                format!("{series}_{generation}"),
            )
        } else {
            let brand_value = brand.clone()?;
            let (series, generation, model) =
                branded_model_parts(title, Some(&brand_value), "smartwatch")?;
            (Some(brand_value), series, generation, model)
        };
    let mut parsed = ParsedProduct::new("smartwatch");
    parsed.brand = brand;
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(model.clone());
    let variants = variant_token_list(
        &tokens,
        &[
            "pro",
            "ultra",
            "se",
            "classic",
            "lte",
            "cellular",
            "gps",
            "wifi",
            "bluetooth",
            "max",
            "mini",
        ],
    );
    parsed.variant = join_variant(&variants);
    if let Some(size) = size_mm {
        parsed.specs.extra.insert("size_mm".into(), size);
    }
    parsed.specs.connectivity = parse_wifi_cellular(title).or_else(|| {
        if lower_text.contains("lte") || lower_text.contains("cellular") {
            Some("cellular".into())
        } else if lower_text.contains("gps") && !lower_text.contains("wifi") {
            Some("gps".into())
        } else if lower_text.contains("wifi") || lower_text.contains("wi-fi") {
            Some("wifi".into())
        } else {
            None
        }
    });
    parsed.specs.display_inches = Regex::new(r"(?i)\b(\d{1,2}(?:[.,]\d)?)\s*(?:inch|дюйм)")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .and_then(|captures| captures[1].replace(',', ".").parse::<f32>().ok());
    let mut name = format!(
        "{} {}",
        parsed.brand.as_deref().map(title_case).unwrap_or_default(),
        model.replace('_', " ")
    );
    if let Some(size) = parsed.specs.extra.get("size_mm") {
        name.push_str(&format!(" {size} мм"));
    }
    parsed.display_name = Some(name);
    Some(parsed)
}

fn parse_router(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes)
        .or_else(|| {
            let text = lower(title);
            if text.contains("tp-link") || text.contains("tp link") {
                Some("tp_link".into())
            } else if text.contains("keenetic") {
                Some("keenetic".into())
            } else if text.contains("mikrotik") {
                Some("mikrotik".into())
            } else if text.contains("tenda") {
                Some("tenda".into())
            } else if text.contains("asus") {
                Some("asus".into())
            } else {
                None
            }
        })
        .or_else(|| Some("router".into()));
    let model = model_code_from_listing(title, attributes, "router").or_else(|| {
        branded_model_parts(title, brand.as_deref(), "router").map(|(_, _, model)| model)
    })?;
    let text = latin_text(title);
    let mut parsed = ParsedProduct::new("router");
    parsed.brand = brand.clone();
    parsed.series = Some("router".into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    if let Some(captures) = Regex::new(r"(?i)\bwi-?fi\s*([4-7])\b|\bax(\d{2,4})\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
    {
        let standard = captures
            .get(1)
            .map(|m| format!("wifi{}", m.as_str()))
            .or_else(|| captures.get(2).map(|_| "wifi6".to_string()));
        if let Some(standard) = standard {
            parsed.specs.extra.insert("wifi".into(), standard);
        }
    }
    let ports = Regex::new(r"(?i)\b(\d)\s*(?:lan|порт)")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_string());
    if let Some(ports) = ports {
        parsed.specs.extra.insert("lan_ports".into(), ports);
    }
    parsed.display_name = Some(format!(
        "{} Роутер {}",
        brand.as_deref().map(title_case).unwrap_or_default(),
        model.to_uppercase()
    ));
    Some(parsed)
}

fn parse_ups(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let code = model_code_from_listing(title, attributes, "ups");
    let fallback = if code.is_none() {
        branded_model_parts(title, brand.as_deref(), "ups")
    } else {
        None
    };
    let (series, generation, model) = if let Some(code) = code {
        let prefix: String = code
            .chars()
            .take_while(|ch| ch.is_ascii_alphabetic())
            .collect();
        (
            if prefix.len() >= 2 {
                prefix
            } else {
                brand.clone().unwrap_or_else(|| "ups".into())
            },
            code.clone(),
            code,
        )
    } else if let Some((series, generation, model)) = fallback {
        (series, generation, model)
    } else {
        ("ups".into(), "generic".into(), String::new())
    };
    let text = latin_text(title);
    let va = Regex::new(r"(?i)\b(\d{3,4})\s*(?:va|ва|вa)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_string());
    let watts = Regex::new(r"(?i)\b(\d{3,4})\s*(?:w|вт)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .and_then(|captures| captures[1].parse::<u32>().ok());
    let mut parsed = ParsedProduct::new("ups");
    parsed.brand = brand.clone();
    parsed.series = Some(series);
    parsed.generation = Some(generation);
    parsed.model = if model.is_empty() {
        None
    } else {
        Some(model.clone())
    };
    parsed.specs.wattage_w = watts;
    if let Some(va) = va {
        parsed.specs.extra.insert("capacity_va".into(), va);
    }
    parsed.display_name = Some(format!(
        "{} ИБП {}",
        brand.as_deref().map(title_case).unwrap_or_default(),
        model.to_uppercase()
    ));
    Some(parsed)
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    match product_type {
        "sim_tariff" | "game_account" | "non_comparable" => {
            let mut parsed = ParsedProduct::new(product_type);
            parsed.exclusion = Some("non_comparable".into());
            parsed.product_type = if product_type == "non_comparable" {
                "sim_tariff".into()
            } else {
                product_type.into()
            };
            parsed.display_name = Some(title.trim().to_string());
            Some(parsed)
        }
        "smartwatch" => parse_watch(title, attributes),
        "router" => parse_router(title, attributes),
        "ups" => parse_ups(title, attributes),
        "other_electronics" => {
            let brand = brand_from_title(title, attributes);
            let (series, generation, model) =
                branded_model_parts(title, brand.as_deref(), "other_electronics")?;
            let mut parsed = ParsedProduct::new("other_electronics");
            parsed.brand = brand.clone();
            parsed.series = Some(series);
            parsed.generation = Some(generation);
            parsed.model = Some(model.clone());
            parsed.specs.resolution = parse_resolution(title);
            let _ = &mut parsed;
            parsed.display_name = Some(format!(
                "{} {}",
                brand.as_deref().map(title_case).unwrap_or_default(),
                model.replace('_', " ").to_uppercase()
            ));
            Some(parsed)
        }
        _ => None,
    }
}
