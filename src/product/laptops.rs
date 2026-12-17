//! Laptops and ultrabooks.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{
    attribute_by_keys, attribute_text, brand_from_title, memory_specs, model_code_from_listing,
};
use super::identity::ParsedProduct;
use super::normalize::{
    display_from_attributes, join_variant, lower, model_tokens, parse_display_inches,
    parse_resolution, variant_token_list,
};

static CPU_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)(?:intel\s+)?(?:core\s+)?(i\s*[3579](?:[-\s]?\d{4,5}[a-z]{0,2})?|ryzen\s*[3579](?:\s*\d{4}[a-z]{0,2})?|celeron|pentium|athlon|ultra\s*[579](?:\s*\d{3}[a-z]?)?|m\s*[1-4](?:\s*(?:pro|max))?)",
    )
    .expect("valid regex")
});

static GPU_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(rtx|gtx|rx)\s*[-]?\s*(\d{3,4})\s*(ti\s*super|super\s*ti|ti|super|xtx|xt|gre)?\b",
    )
    .expect("valid regex")
});

static GEN_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(?:gen|поколение)\s*(\d{1,2})").expect("valid regex"));

pub fn canonical_cpu(text: &str) -> String {
    let lowered = lower(text);
    let cleaned: String = lowered
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect();
    cleaned
}

pub fn canonical_gpu(text: &str) -> Option<String> {
    let lowered = lower(text);
    if let Some(captures) = GPU_RE.captures(&lowered) {
        let family = captures[1].to_lowercase();
        let number = &captures[2];
        let modifier = captures
            .get(3)
            .map(|m| m.as_str().to_lowercase().replace(' ', ""))
            .unwrap_or_default();
        return Some(format!("{family}{number}{modifier}"));
    }
    if let Some(captures) = Regex::new(r"(?i)\b(?:rtx|quadro)\s*(a\d{3,4})\b")
        .ok()
        .and_then(|regex| regex.captures(&lowered))
    {
        return Some(format!("rtxa{}", &captures[1]));
    }
    if let Some(captures) = Regex::new(r"(?i)\b(arc\s*a\d{3})\b")
        .ok()
        .and_then(|regex| regex.captures(&lowered))
    {
        return Some(captures[1].replace(' ', "").to_lowercase());
    }
    None
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    _product_type: &str,
) -> Option<ParsedProduct> {
    let brand = attribute_by_keys(attributes, &["laptop_manufacturer", "manufacturer"])
        .map(|value| super::attributes::canonical_brand(&value).unwrap_or_else(|| lower(&value)))
        .or_else(|| brand_from_title(title, attributes));
    let brand = brand?;
    let text = lower(title);
    let latin = super::normalize::latin_text(title);
    let tokens = model_tokens(title);
    let series: String;
    let mut generation = String::new();
    let mut variant_tokens: Vec<String> = variant_token_list(
        &tokens,
        &[
            "pro", "air", "max", "plus", "ultra", "yoga", "2in1", "touch", "gaming",
        ],
    );
    if let Some(captures) = GEN_RE.captures(&latin) {
        variant_tokens.push(format!("g{}", &captures[1]));
    }

    if brand == "apple" {
        if latin.contains("macbook") || text.contains("макбук") || text.contains("macbook") {
            let family = if tokens.iter().any(|token| token == "air") || text.contains("air") {
                "macbook_air"
            } else if tokens.iter().any(|token| token == "pro") || text.contains("pro") {
                "macbook_pro"
            } else {
                "macbook"
            };
            series = family.into();
            if let Some(captures) = Regex::new(r"(?i)\b(m[1-4](?:\s*(?:pro|max))?)\b")
                .ok()?
                .captures(&latin)
            {
                generation = captures[1].replace(' ', "").to_lowercase();
            }
        } else {
            return None;
        }
    } else if brand == "lenovo" {
        if latin.contains("thinkpad") {
            series = "thinkpad".into();
            if latin.contains("x1 carbon") || latin.contains("x1carbon") {
                generation = "x1_carbon".into();
            } else {
                let cleaned = latin.replace("thinkpad", " ");
                if let Some(captures) = Regex::new(r"(?i)\b([txlpe])\s*(\d{1,3})\b")
                    .ok()?
                    .captures(&cleaned)
                {
                    generation = format!("{}{}", captures[1].to_lowercase(), &captures[2]);
                }
            }
            if latin.contains("yoga") {
                variant_tokens.push("yoga".into());
            }
        } else if latin.contains("ideapad") {
            series = "ideapad".into();
        } else if latin.contains("legion") {
            series = "legion".into();
        } else if latin.contains("thinkbook") {
            series = "thinkbook".into();
        } else if latin.contains("yoga") {
            series = "yoga".into();
        } else if latin.contains("loq") {
            series = "loq".into();
        } else {
            series = "lenovo".into();
        }
        if generation.is_empty()
            && let Some(captures) = Regex::new(
                r"(?i)\b(?:ideapad|legion|thinkbook|yoga|loq|thinkpad)\s*(\d{1,3}[a-z]?)\b",
            )
            .ok()?
            .captures(&latin)
        {
            generation = captures[1].to_lowercase();
        }
    } else {
        let series_words = [
            ("redmibook", "redmibook"),
            ("matebook", "matebook"),
            ("magicbook", "magicbook"),
            ("zenbook", "zenbook"),
            ("vivobook", "vivobook"),
            ("aspire", "aspire"),
            ("pavilion", "pavilion"),
            ("latitude", "latitude"),
            ("inspiron", "inspiron"),
            ("xps", "xps"),
            ("katana", "katana"),
            ("modern", "modern"),
            ("prestige", "prestige"),
            ("rog", "rog"),
            ("tuf", "tuf"),
            ("nitro", "nitro"),
            ("predator", "predator"),
            ("swift", "swift"),
            ("macbook", "macbook"),
        ];
        series = series_words
            .iter()
            .find(|(needle, _)| latin.contains(needle))
            .map(|(_, name)| (*name).to_string())
            .unwrap_or_else(|| brand.clone());
        if let Some(captures) = Regex::new(
            r"(?i)\b(?:pavilion|zenbook|vivobook|aspire|latitude|inspiron|xps|katana|modern|prestige|rog|tuf|nitro|predator|swift|redmibook|matebook|magicbook|hp|dell|acer|asus|msi|xiaomi|huawei|honor)\s*(\d{1,4}[a-z]?)\b",
        )
        .ok()?
        .captures(&latin)
        {
            generation = captures[1].to_lowercase();
        }
    }
    if generation.is_empty() {
        // A vague "ThinkPad" or brand-only laptop is not a comparable model.
        return None;
    }
    let cpu = CPU_RE
        .captures(&latin)
        .map(|captures| canonical_cpu(&captures[1]))
        .or_else(|| {
            attribute_by_keys(attributes, &["cpu", "processor", "процессор"])
                .map(|value| canonical_cpu(&value))
        });
    let gpu = canonical_gpu(&latin).or_else(|| {
        attribute_by_keys(attributes, &["gpu", "видеокарт", "graphics"])
            .and_then(|value| canonical_gpu(&value))
    });
    let (storage, ram, conflict, ambiguous) = memory_specs(title, attributes);
    let display = display_from_attributes(attributes).or_else(|| parse_display_inches(title));
    let resolution =
        parse_resolution(title).or_else(|| parse_resolution(&attribute_text(attributes)));
    let mut parsed = ParsedProduct::new("laptop");
    parsed.brand = Some(brand);
    parsed.series = Some(series.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{series}_{generation}"));
    variant_tokens.sort();
    variant_tokens.dedup();
    parsed.variant = join_variant(&variant_tokens);
    parsed.specs.cpu = cpu;
    parsed.specs.gpu = gpu;
    parsed.specs.ram_gb = ram;
    parsed.specs.storage_gb = storage;
    parsed.specs.display_inches = display;
    parsed.specs.resolution = resolution;
    if conflict {
        parsed.conflicts.push("storage_conflict".into());
    }
    if ambiguous {
        parsed.conflicts.push("ambiguous_storage".into());
    }
    let brand_label = match parsed.brand.as_deref() {
        Some("hp") => "HP".to_string(),
        Some("msi") => "MSI".to_string(),
        Some("dell") => "Dell".to_string(),
        Some("acer") => "Acer".to_string(),
        Some("asus") => "ASUS".to_string(),
        Some("apple") => "Apple".to_string(),
        Some("lenovo") => "Lenovo".to_string(),
        Some(other) => {
            let mut chars = other.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        }
        None => String::new(),
    };
    let mut name = format!("{brand_label} {}", series.replace('_', " ").to_uppercase());
    name.push_str(&format!(" {}", generation.to_uppercase()));
    parsed.display_name = Some(name);
    Some(parsed)
}

/// Recognizes laptop accessories/parts even when the category is generic.
pub fn looks_like_part(title: &str) -> bool {
    let text = lower(title);
    [
        "зарядн",
        "блок питания",
        "аккумулятор",
        "батарея",
        "матрица",
        "экран",
        "клавиатура",
        "кулер",
        "петл",
        "корпус",
    ]
    .iter()
    .any(|marker| text.contains(marker))
        && (text.contains("ноутбук") || text.contains("laptop") || text.contains("для "))
        || model_code_from_listing(title, &BTreeMap::new(), "laptop_part").is_some()
            && text.contains("ноутбук")
}
