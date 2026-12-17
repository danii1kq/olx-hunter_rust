//! Prebuilt desktop computers, servers and the generic computer bucket.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{
    attribute_by_keys, brand_from_title, memory_specs, model_code_from_listing,
};
use super::identity::ParsedProduct;
use super::laptops::{canonical_cpu, canonical_gpu};
use super::normalize::{latin_text, lower};

static CPU_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:intel\s+)?(?:core\s+)?(i[3579](?:[-\s]?\d{4,5}[a-z]{0,2})?|ryzen\s*[3579](?:\s*\d{4}[a-z]{0,2})?|celeron|pentium|athlon|ultra\s*[579](?:\s*\d{3}[a-z]?)?|m[1-4](?:\s*(?:pro|max))?)",
    )
    .expect("valid regex")
});

fn cpu_of(title: &str, attributes: &BTreeMap<String, Value>, text: &str) -> Option<String> {
    CPU_RE
        .captures(text)
        .map(|captures| canonical_cpu(&captures[1]))
        .or_else(|| {
            attribute_by_keys(attributes, &["cpu", "processor", "процессор"])
                .map(|value| canonical_cpu(&value))
        })
        .or_else(|| {
            let _ = title;
            None
        })
}

fn storage_type(title: &str) -> Option<String> {
    let text = lower(title);
    if text.contains("nvme") || text.contains("m.2") || text.contains("m2") {
        Some("nvme".into())
    } else if text.contains("ssd") || text.contains("solid state") {
        Some("ssd".into())
    } else if text.contains("hdd") || text.contains("жесткий") || text.contains("жёсткий")
    {
        Some("hdd".into())
    } else {
        None
    }
}

fn kit_of(title: &str) -> Option<String> {
    let text = lower(title);
    if text.contains("в комплекте монитор")
        || text.contains("с монитором")
        || text.contains("монитор в комплекте")
        || text.contains("клавиатура и мышь")
        || text.contains("клавиатура+мышь")
        || text.contains("полный комплект")
    {
        Some("kit".into())
    } else {
        None
    }
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    match product_type {
        "desktop_pc" => parse_desktop(title, attributes),
        "server" => parse_server(title, attributes),
        "other_computer" => parse_other(title, attributes, product_type),
        _ => None,
    }
}

fn parse_desktop(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = latin_text(title);
    let brand = brand_from_title(title, attributes);
    let cpu = cpu_of(title, attributes, &text);
    let gpu = canonical_gpu(&text).or_else(|| {
        attribute_by_keys(attributes, &["gpu", "видеокарт", "graphics"])
            .and_then(|value| canonical_gpu(&value))
    });
    let (storage, ram, conflict, ambiguous) = memory_specs(title, attributes);
    let generation =
        model_code_from_listing(title, attributes, "desktop_pc").unwrap_or_else(|| "custom".into());
    let mut parsed = ParsedProduct::new("desktop_pc");
    parsed.brand = brand;
    parsed.series = Some("prebuilt".into());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("prebuilt_{generation}"));
    parsed.variant = "base".into();
    parsed.specs.cpu = cpu;
    parsed.specs.gpu = gpu;
    parsed.specs.ram_gb = ram;
    parsed.specs.storage_gb = storage;
    parsed.specs.storage_type = storage_type(title);
    parsed.specs.memory_type = regex::Regex::new(r"(?i)\b(ddr[345])\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_lowercase());
    parsed.specs.kit = kit_of(title);
    if conflict {
        parsed.conflicts.push("storage_conflict".into());
    }
    if ambiguous {
        parsed.conflicts.push("ambiguous_storage".into());
    }
    let mut details: Vec<String> = Vec::new();
    if let Some(gpu) = &parsed.specs.gpu {
        details.push(gpu.to_uppercase());
    }
    if let Some(cpu) = &parsed.specs.cpu {
        details.push(cpu.to_uppercase());
    }
    if let (Some(ram), Some(storage)) = (parsed.specs.ram_gb, parsed.specs.storage_gb) {
        details.push(format!("{ram}/{storage} ГБ"));
    }
    parsed.display_name = Some(format!(
        "{}Игровой компьютер{}",
        parsed
            .brand
            .as_deref()
            .map(|brand| format!("{} ", super::display::title_case(brand)))
            .unwrap_or_default(),
        if details.is_empty() {
            String::new()
        } else {
            format!(" · {}", details.join(" · "))
        }
    ));
    Some(parsed)
}

fn parse_server(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = latin_text(title);
    let brand = brand_from_title(title, attributes);
    let cpu = cpu_of(title, attributes, &text);
    let (storage, ram, conflict, ambiguous) = memory_specs(title, attributes);
    let generation =
        model_code_from_listing(title, attributes, "server").unwrap_or_else(|| "custom".into());
    let mut parsed = ParsedProduct::new("server");
    parsed.brand = brand;
    parsed.series = Some("server".into());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("server_{generation}"));
    parsed.specs.cpu = cpu;
    parsed.specs.ram_gb = ram;
    parsed.specs.storage_gb = storage;
    parsed.specs.storage_type = storage_type(title);
    parsed.specs.memory_type = regex::Regex::new(r"(?i)\b(ddr[345])\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_lowercase());
    if conflict {
        parsed.conflicts.push("storage_conflict".into());
    }
    if ambiguous {
        parsed.conflicts.push("ambiguous_storage".into());
    }
    parsed.display_name = Some(format!(
        "{} Сервер {}",
        parsed.brand.clone().unwrap_or_default(),
        generation.to_uppercase()
    ));
    Some(parsed)
}

fn parse_other(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, product_type)?;
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand;
    parsed.series = Some(product_type.into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.display_name = Some(format!(
        "{} {}",
        parsed.brand.clone().unwrap_or_default(),
        model.to_uppercase()
    ));
    Some(parsed)
}
