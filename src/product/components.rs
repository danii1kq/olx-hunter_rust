//! Computer components: GPUs, CPUs, motherboards, memory, drives, PSUs,
//! cooling, peripherals, external drives and consumables.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::attributes::{
    attribute_by_keys, brand_from_title, model_code_from_listing, parse_capacity_text,
    storage_values,
};
use super::identity::ParsedProduct;
use super::normalize::{
    join_variant, latin_text, lower, model_tokens, parse_wattage, raw_tokens, variant_token_list,
};

pub(super) static GPU_MODEL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(rtx|gtx|rx)\s*[-]?\s*(\d{3,4})\s*(ti\s*super|super\s*ti|ti|super|xtx|xt|gre)?\b",
    )
    .expect("valid regex")
});

static SPEC_VALUE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\d+(gb|tb|g|hz|mhz|w|wt|v|mm|cm|bit|ddr[345]|x)$").expect("valid regex")
});

static CPU_MODEL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)\b(ryzen)\s*([3579])\s*(\d{3,4}[a-z0-9]{0,3})?\b|\b(i[3579])[-\s]?(\d{4,5}[a-z]{0,2})?\b",
    )
    .expect("valid regex")
});

pub fn detect_component_type(title: &str) -> &'static str {
    static RAM_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\bram\b").expect("valid regex"));
    let text = lower(title);
    if text.contains("видеокарт")
        || text.contains("graphics card")
        || text.contains("geforce")
        || text.contains("radeon rx")
        || GPU_MODEL_RE.is_match(&text)
        || text.contains(" gpu")
    {
        // A laptop or prebuilt PC is resolved before component dispatch.
        "gpu"
    } else if text.contains("материнская плата")
        || text.contains("motherboard")
        || text.contains("материнк")
    {
        "motherboard"
    } else if text.contains("оперативная память")
        || text.contains("озу")
        || text.contains("ddr3")
        || text.contains("ddr4")
        || text.contains("ddr5")
        || RAM_RE.is_match(&text)
    {
        "ram"
    } else if text.contains("процессор") || text.contains(" cpu") || CPU_MODEL_RE.is_match(&text)
    {
        "cpu"
    } else if text.contains("блок питания") || text.contains("psu") {
        "psu"
    } else if text.contains("система охлаждения")
        || text.contains("кулер")
        || text.contains("водянка")
        || text.contains("охлаждение")
    {
        "cooling"
    } else if text.contains("ssd") || text.contains("nvme") || text.contains("твердотельн")
    {
        "ssd"
    } else if text.contains("hdd") || text.contains("жесткий диск") || text.contains("жёсткий диск")
    {
        "hdd"
    } else if text.contains("внешний диск") || text.contains("внешний ssd") {
        "external_storage"
    } else if text.contains("картридж")
        || text.contains("тонер")
        || text.contains("чернила")
        || text.contains("бумага")
    {
        "consumable"
    } else if text.contains("клавиатур")
        || text.contains("мышь")
        || text.contains("мышка")
        || text.contains("микрофон")
        || text.contains("веб-камер")
        || text.contains("веб камер")
        || text.contains("коврик")
    {
        "peripheral"
    } else {
        "computer_component"
    }
}

fn gpu_board_vendor(title: &str, attributes: &BTreeMap<String, Value>) -> Option<String> {
    let text = format!(
        "{} {}",
        lower(title),
        super::attributes::attribute_text(attributes).to_lowercase()
    );
    const VENDORS: &[(&str, &str)] = &[
        ("aorus", "Aorus"),
        ("asus", "ASUS"),
        ("gigabyte", "Gigabyte"),
        ("msi", "MSI"),
        ("palit", "Palit"),
        ("gainward", "Gainward"),
        ("zotac", "Zotac"),
        ("evga", "EVGA"),
        ("inno3d", "Inno3D"),
        ("colorful", "Colorful"),
        ("sapphire", "Sapphire"),
        ("powercolor", "PowerColor"),
        ("xfx", "XFX"),
        ("pny", "PNY"),
        ("manli", "Manli"),
        ("emtek", "Emtek"),
        ("biostar", "Biostar"),
        ("founders edition", "Founders Edition"),
    ];
    VENDORS
        .iter()
        .find(|(needle, _)| text.contains(needle))
        .map(|(_, label)| (*label).to_string())
}

fn gpu_format(title: &str) -> &'static str {
    let text = lower(title);
    if text.contains("для ноутбук")
        || text.contains("ноутбуч")
        || text.contains("laptop")
        || text.contains("mobile")
        || text.contains("мобильн")
    {
        "mobile"
    } else if text.contains("внешн") || text.contains("egpu") || text.contains("thunderbolt") {
        "external"
    } else {
        "desktop"
    }
}

fn gpu_variant_tokens(modifier: &str) -> Vec<String> {
    let compact: String = modifier
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    match compact.as_str() {
        "" => vec!["base".into()],
        "super" => vec!["super".into()],
        "tisuper" | "superti" => vec!["super".into(), "ti".into()],
        "ti" => vec!["ti".into()],
        "xtx" => vec!["xtx".into()],
        "xt" => vec!["xt".into()],
        "gre" => vec!["gre".into()],
        other => vec![other.to_string()],
    }
}

fn gpu_variant_label(variant: &str) -> String {
    let tokens: Vec<&str> = variant.split('_').collect();
    let mut parts = Vec::new();
    if tokens.contains(&"ti") {
        parts.push("Ti");
    }
    if tokens.contains(&"super") {
        parts.push("SUPER");
    }
    if tokens.contains(&"xtx") {
        parts.push("XTX");
    } else if tokens.contains(&"xt") {
        parts.push("XT");
    }
    if tokens.contains(&"gre") {
        parts.push("GRE");
    }
    parts.join(" ")
}

fn default_gpu_vram(brand: &str, family: &str, generation: &str, variant: &str) -> Option<u32> {
    let has = |part: &str| variant.split('_').any(|value| value == part);
    match (brand, family, generation) {
        ("nvidia", "rtx", "5090") => Some(32),
        ("nvidia", "rtx", "5080") => Some(16),
        ("nvidia", "rtx", "5070") if has("ti") => Some(16),
        ("nvidia", "rtx", "5070") => Some(12),
        ("nvidia", "rtx", "5060") if has("ti") => None,
        ("nvidia", "rtx", "5060") => Some(8),
        ("nvidia", "rtx", "4090") => Some(24),
        ("nvidia", "rtx", "4080") => Some(16),
        ("nvidia", "rtx", "4070") if has("ti") && has("super") => Some(16),
        ("nvidia", "rtx", "4070") if has("ti") => Some(12),
        ("nvidia", "rtx", "4070") => Some(12),
        ("nvidia", "rtx", "4060") if has("ti") => None,
        ("nvidia", "rtx", "4060") => Some(8),
        ("nvidia", "rtx", "3090") => Some(24),
        ("nvidia", "rtx", "3080") if has("ti") => Some(12),
        ("nvidia", "rtx", "3080") => None,
        ("nvidia", "rtx", "3070") => Some(8),
        ("nvidia", "rtx", "3060") if has("ti") => Some(8),
        ("nvidia", "rtx", "3060") => None,
        ("nvidia", "rtx", "2080") if has("ti") => Some(11),
        ("nvidia", "rtx", "2080") => Some(8),
        ("nvidia", "rtx", "2070") => Some(8),
        ("nvidia", "rtx", "2060") if has("super") => Some(8),
        ("nvidia", "rtx", "2060") => None,
        ("nvidia", "gtx", "1660") => Some(6),
        ("nvidia", "gtx", "1650") => Some(4),
        ("nvidia", "gtx", "1630") => Some(4),
        ("nvidia", "gtx", "1080") if has("ti") => Some(11),
        ("nvidia", "gtx", "1080") => Some(8),
        ("nvidia", "gtx", "1070") => Some(8),
        ("nvidia", "gtx", "1060") => None,
        ("nvidia", "gtx", "1050") if has("ti") => Some(4),
        ("nvidia", "gtx", "1050") => Some(2),
        ("amd", "rx", "7900") if has("xtx") => Some(24),
        ("amd", "rx", "7900") if has("xt") => Some(20),
        ("amd", "rx", "7900") => Some(16),
        ("amd", "rx", "7800") => Some(16),
        ("amd", "rx", "7700") => Some(12),
        ("amd", "rx", "7600") if has("xt") => Some(16),
        ("amd", "rx", "7600") => Some(8),
        ("amd", "rx", "6950") => Some(16),
        ("amd", "rx", "6900") => Some(16),
        ("amd", "rx", "6800") => Some(16),
        ("amd", "rx", "6750") => Some(12),
        ("amd", "rx", "6700") if has("xt") => Some(12),
        ("amd", "rx", "6700") => Some(10),
        ("amd", "rx", "6650") => Some(8),
        ("amd", "rx", "6600") => Some(8),
        ("amd", "rx", "6500") => Some(4),
        ("amd", "rx", "5700") => Some(8),
        ("amd", "rx", "5600") => Some(6),
        ("amd", "rx", "580") => Some(8),
        ("amd", "rx", "480") => Some(8),
        _ => None,
    }
}

fn parse_gpu(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let captures = GPU_MODEL_RE.captures(title)?;
    let family = captures[1].to_lowercase();
    let generation = captures[2].to_string();
    let modifier = captures
        .get(3)
        .map(|value| value.as_str().to_string())
        .unwrap_or_default();
    let brand = if family == "rx" { "amd" } else { "nvidia" };
    let variant = join_variant(&gpu_variant_tokens(&modifier));
    let mut parsed = ParsedProduct::new("gpu");
    parsed.brand = Some(brand.into());
    parsed.series = Some(family.clone());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(format!("{family}{generation}"));
    parsed.variant = variant.clone();
    parsed.format = Some(gpu_format(title).into());
    parsed.board_vendor = gpu_board_vendor(title, attributes);

    let title_values = storage_values(title);
    let mut values: std::collections::HashSet<u32> = title_values.iter().copied().collect();
    let title_ambiguous = values.len() > 1;
    let mut attr_value = None;
    let mut attr_ambiguous = false;
    if let Some(capacity) = attribute_by_keys(
        attributes,
        &[
            "видеопамят",
            "video_memory",
            "gpu_memory",
            "capacity",
            "память",
        ],
    ) {
        let (parsed_capacity, multi) = parse_capacity_text(&capacity);
        attr_value = parsed_capacity;
        attr_ambiguous = multi;
        if let Some(value) = parsed_capacity {
            values.insert(value);
        }
    }
    let vram = if title_ambiguous || attr_ambiguous {
        parsed.exclusion = Some("ambiguous_storage".into());
        attr_value
    } else if values.len() == 1 {
        let value = *values.iter().next()?;
        if let (Some(attribute), Some(title_value)) = (attr_value, title_values.first().copied())
            && attribute != title_value
        {
            parsed.exclusion = Some("storage_conflict".into());
        }
        Some(value)
    } else {
        default_gpu_vram(brand, &family, &generation, &variant)
    };
    parsed.specs.vram_gb = vram;
    parsed.specs.storage_gb = vram;
    parsed.specs.form_factor = parsed.format.clone();
    let brand_label = if brand == "amd" { "AMD" } else { "NVIDIA" };
    let family_label = match family.as_str() {
        "rtx" => "GeForce RTX",
        "gtx" => "GeForce GTX",
        "rx" => "Radeon RX",
        _ => "GPU",
    };
    let modifier_label = gpu_variant_label(&variant);
    parsed.display_name = Some(if modifier_label.is_empty() {
        format!("{brand_label} {family_label} {generation}")
    } else {
        format!("{brand_label} {family_label} {generation} {modifier_label}")
    });
    Some(parsed)
}

fn model_after_brand(title: &str, brand: Option<&str>) -> Option<String> {
    let tokens = raw_tokens(title);
    let brand_tokens: &[&str] = match brand {
        Some("samsung") => &["samsung"],
        Some("kingston") => &["kingston"],
        Some("seagate") => &["seagate"],
        Some("western digital") => &["wd", "western", "digital"],
        Some("asus") => &["asus", "rog", "tuf"],
        Some("msi") => &["msi"],
        Some("gigabyte") => &["gigabyte", "aorus"],
        Some("asrock") => &["asrock"],
        Some("lenovo") => &["lenovo"],
        Some("logitech") => &["logitech"],
        Some("razer") => &["razer"],
        Some("hyperx") => &["hyperx"],
        Some("corsair") => &["corsair"],
        Some("deepcool") => &["deepcool"],
        Some("arctic") => &["arctic"],
        Some("noctua") => &["noctua"],
        Some("amd") => &["amd", "ryzen"],
        Some("intel") => &["intel", "core"],
        Some("crucial") => &["crucial"],
        Some("toshiba") => &["toshiba"],
        _ => &[],
    };
    let start = if brand_tokens.is_empty() {
        0
    } else {
        tokens
            .iter()
            .position(|token| brand_tokens.contains(&token.as_str()))
            .map(|index| index + 1)
            .unwrap_or(0)
    };
    for (offset, token) in tokens.iter().enumerate().skip(start) {
        let cleaned: String = token
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .collect();
        if cleaned.len() < 2 || cleaned.len() > 16 {
            continue;
        }
        if matches!(
            cleaned.as_str(),
            "ssd" | "hdd" | "nvme" | "sata" | "pcie" | "gaming" | "wifi" | "usb" | "type"
        ) {
            continue;
        }
        if SPEC_VALUE_RE.is_match(&cleaned) {
            continue;
        }
        if cleaned.chars().any(|ch| ch.is_ascii_digit()) {
            // Skip pure diagonal/frequency-like numbers unless this is a
            // known storage model (2-4 digits) or an alphanumeric model code.
            let pure_digits = cleaned.chars().all(|ch| ch.is_ascii_digit());
            if pure_digits && (cleaned.len() == 2 || cleaned.len() > 4) {
                continue;
            }
            let next = tokens.get(offset + 1).map(String::as_str).unwrap_or("");
            if next == "гц" || next == "hz" || next == "мгц" || next == "mhz" {
                continue;
            }
            return Some(cleaned);
        }
    }
    None
}

fn parse_cpu(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let text = latin_text(title);
    let captures = CPU_MODEL_RE.captures(&text)?;
    let mut parsed = ParsedProduct::new("cpu");
    let (brand, series, generation) = if captures.get(1).is_some() {
        (
            "amd",
            "ryzen",
            format!(
                "ryzen{}{}",
                captures.get(2).map(|m| m.as_str()).unwrap_or(""),
                captures.get(3).map(|m| m.as_str()).unwrap_or("")
            ),
        )
    } else {
        let family = captures.get(4)?.as_str().to_lowercase();
        let number = captures.get(5).map(|m| m.as_str()).unwrap_or("");
        ("intel", "core", format!("{family}{number}").to_lowercase())
    };
    parsed.brand = Some(brand.into());
    parsed.series = Some(series.into());
    parsed.generation = Some(generation.clone());
    parsed.model = Some(generation.clone());
    parsed.specs.cpu = Some(generation.clone());
    parsed.variant = "base".into();
    parsed.display_name = Some(if brand == "amd" {
        format!(
            "AMD Ryzen {}{}",
            captures.get(2).map(|m| m.as_str()).unwrap_or(""),
            captures.get(3).map(|m| m.as_str()).unwrap_or("")
        )
    } else {
        format!(
            "Intel Core {}{}",
            captures
                .get(4)
                .map(|m| m.as_str())
                .unwrap_or("")
                .to_uppercase(),
            captures
                .get(5)
                .map(|m| m.as_str())
                .unwrap_or("")
                .to_uppercase()
        )
    });
    if let Some(socket) = Regex::new(r"(?i)\b(am4|am5|lga\s*\d{3,4})\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
    {
        parsed.specs.socket = Some(captures_compact(&socket[1]));
    } else {
        parsed.specs.socket = attribute_by_keys(attributes, &["socket", "сокет"])
            .map(|value| captures_compact(&value));
    }
    if let Some(cores) = Regex::new(r"(?i)\b(\d{1,2})\s*(?:ядер|cores?)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
    {
        parsed
            .specs
            .extra
            .insert("cores".into(), cores[1].to_string());
    }
    Some(parsed)
}

fn captures_compact(text: &str) -> String {
    lower(text)
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

fn parse_motherboard(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, "motherboard")
        .or_else(|| model_after_brand(title, brand.as_deref()))?;
    let text = latin_text(title);
    let mut parsed = ParsedProduct::new("motherboard");
    parsed.brand = brand.clone();
    parsed.series = Some("motherboard".into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.specs.socket = Regex::new(r"(?i)\b(am4|am5|lga\s*\d{3,4})\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures_compact(&captures[1]));
    parsed.specs.memory_type = Regex::new(r"(?i)\b(ddr[345])\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_lowercase());
    parsed.specs.form_factor = if text.contains("mini-itx") || text.contains("mini itx") {
        Some("mini_itx".into())
    } else if text.contains("micro-atx") || text.contains("matx") || text.contains("m-atx") {
        Some("matx".into())
    } else if text.contains("atx") {
        Some("atx".into())
    } else {
        None
    };
    if let Some(revision) = Regex::new(r"(?i)\brev\.?\s*(\d(?:\.\d)?)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
    {
        parsed.specs.revision = Some(revision[1].to_string());
    }
    parsed.display_name = Some(format!(
        "{} {}",
        brand.unwrap_or_default(),
        model.to_uppercase()
    ));
    Some(parsed)
}

fn parse_memory(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = latin_text(title);
    let memory_type = Regex::new(r"(?i)\b(ddr[345])\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_lowercase());
    let capacity = storage_values(title).into_iter().next().or_else(|| {
        Regex::new(r"(?i)(?:ram|озу|оператив\w*)\s*[:\-]?\s*(\d{1,3})\b")
            .ok()
            .and_then(|regex| regex.captures(&text))
            .and_then(|captures| captures[1].parse::<u32>().ok())
    });
    let modules = Regex::new(r"(?i)\b([2-8])\s*[xх*]\s*\d{1,3}\s*gb\b")
        .ok()
        .and_then(|regex| regex.captures(title))
        .and_then(|captures| captures[1].parse::<u8>().ok())
        .or_else(|| {
            attribute_by_keys(attributes, &["modules", "количество модулей"])
                .and_then(|value| value.parse::<u8>().ok())
        });
    let frequency = Regex::new(r"(?i)\b(\d{3,4})\s*(?:mhz|мгц)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .and_then(|captures| captures[1].parse::<u32>().ok())
        .filter(|value| (1600..=12000).contains(value))
        .or_else(|| {
            Regex::new(r"(?i)\b(?:ddr[345]\s*[-/]?\s*)(\d{4})\b")
                .ok()
                .and_then(|regex| regex.captures(&text))
                .and_then(|captures| captures[1].parse::<u32>().ok())
        });
    let form_factor = if text.contains("sodimm")
        || text.contains("so-dimm")
        || text.contains("для ноутбук")
    {
        Some("sodimm".into())
    } else if text.contains("dimm") || text.contains("для пк") || text.contains("desktop") {
        Some("dimm".into())
    } else {
        None
    };
    let capacity = capacity?;
    let model = model_code_from_listing(title, attributes, "ram")
        .or_else(|| model_after_brand(title, brand.as_deref()))
        .unwrap_or_else(|| {
            format!(
                "{}_{}gb{}_{}",
                brand.clone().unwrap_or_else(|| "ram".into()),
                capacity,
                memory_type.clone().unwrap_or_else(|| "ddr".into()),
                frequency
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "generic".into())
            )
        });
    let mut parsed = ParsedProduct::new("ram");
    parsed.brand = brand;
    parsed.series = Some("ram".into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model);
    parsed.specs.ram_gb = Some(capacity);
    parsed.specs.storage_gb = Some(capacity);
    parsed.specs.memory_type = memory_type;
    parsed.specs.modules = modules;
    parsed.specs.frequency_mhz = frequency;
    parsed.specs.form_factor = form_factor;
    parsed.display_name = Some(format!(
        "{} {} ГБ {} {}",
        parsed.brand.clone().unwrap_or_default(),
        capacity,
        parsed
            .specs
            .memory_type
            .clone()
            .unwrap_or_default()
            .to_uppercase(),
        parsed.specs.form_factor.clone().unwrap_or_default()
    ));
    Some(parsed)
}

fn parse_storage_drive(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = latin_text(title);
    let storage_type = if product_type == "ssd"
        || text.contains("nvme")
        || text.contains("ssd")
        || text.contains("твердотельн")
    {
        Some("ssd".into())
    } else if product_type == "hdd"
        || text.contains("hdd")
        || text.contains("жесткий")
        || text.contains("жёсткий")
    {
        Some("hdd".into())
    } else {
        None
    };
    let capacity = storage_values(title).into_iter().next().or_else(|| {
        attribute_by_keys(
            attributes,
            &["storage", "capacity", "объем", "объём", "накопител"],
        )
        .and_then(|value| parse_capacity_text(&value).0)
    })?;
    let interface = Regex::new(r"(?i)\b(nvme|pcie\s*\d?|sata|usb\s*\d(?:\.\d)?|thunderbolt)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .map(|captures| captures[1].to_lowercase().replace(' ', ""));
    let form_factor = if text.contains("m.2") || text.contains("m2") || text.contains("2280") {
        Some("m2".into())
    } else if text.contains("2.5") {
        Some("2_5".into())
    } else if text.contains("3.5") {
        Some("3_5".into())
    } else if text.contains("portable") || text.contains("внешн") {
        Some("external".into())
    } else {
        None
    };
    let model = model_code_from_listing(title, attributes, product_type)
        .or_else(|| model_after_brand(title, brand.as_deref()));
    // A drive needs a concrete model code; a generic "SSD 512GB" is not
    // promoted to an exact model comparison.
    let model = model?;
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand;
    parsed.series = Some(product_type.into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model);
    parsed.variant = join_variant(&variant_token_list(
        &model_tokens(title),
        &["pro", "evo", "plus", "max"],
    ));
    parsed.specs.storage_gb = Some(capacity);
    parsed.specs.storage_type = storage_type;
    parsed.specs.interface = interface;
    parsed.specs.form_factor = form_factor;
    parsed.display_name = Some(format!(
        "{} {} {} {}",
        parsed.brand.clone().unwrap_or_default(),
        parsed
            .specs
            .storage_type
            .clone()
            .unwrap_or_default()
            .to_uppercase(),
        parsed.model.clone().unwrap_or_default(),
        format_capacity(capacity)
    ));
    Some(parsed)
}

fn format_capacity(gb: u32) -> String {
    if gb >= 1024 && gb.is_multiple_of(1024) {
        format!("{} ТБ", gb / 1024)
    } else {
        format!("{gb} ГБ")
    }
}

fn parse_psu(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let wattage = parse_wattage(title).or_else(|| {
        attribute_by_keys(attributes, &["wattage", "power", "мощность"])
            .and_then(|v| parse_wattage(&v))
    })?;
    let model = model_code_from_listing(title, attributes, "psu")
        .or_else(|| model_after_brand(title, brand.as_deref()))?;
    let mut parsed = ParsedProduct::new("psu");
    parsed.brand = brand;
    parsed.series = Some("psu".into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model);
    parsed.specs.wattage_w = Some(wattage);
    parsed.display_name = Some(format!(
        "{} {} {} Вт",
        parsed.brand.clone().unwrap_or_default(),
        parsed.model.clone().unwrap_or_default().to_uppercase(),
        wattage
    ));
    Some(parsed)
}

fn parse_cooling(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let model = model_code_from_listing(title, attributes, "cooling")
        .or_else(|| model_after_brand(title, brand.as_deref()))?;
    let mut parsed = ParsedProduct::new("cooling");
    parsed.brand = brand;
    parsed.series = Some("cooling".into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.specs.form_factor = if lower(title).contains("водян") || lower(title).contains("liquid")
    {
        Some("liquid".into())
    } else {
        Some("air".into())
    };
    parsed.display_name = Some(format!(
        "{} {}",
        parsed.brand.clone().unwrap_or_default(),
        model.to_uppercase()
    ));
    Some(parsed)
}

fn parse_peripheral(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = lower(title);
    let kind = if text.contains("клавиатур") {
        "keyboard"
    } else if text.contains("мыш") {
        "mouse"
    } else if text.contains("микрофон") {
        "microphone"
    } else if text.contains("веб-камер") || text.contains("веб камер") {
        "webcam"
    } else if text.contains("коврик") {
        "mousepad"
    } else {
        "peripheral"
    };
    let model = model_code_from_listing(title, attributes, "peripheral")
        .or_else(|| model_after_brand(title, brand.as_deref()))?;
    let mut parsed = ParsedProduct::new("peripheral");
    parsed.brand = brand;
    parsed.series = Some(kind.into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.display_name = Some(format!(
        "{} {} {}",
        parsed.brand.clone().unwrap_or_default(),
        kind,
        model.to_uppercase()
    ));
    Some(parsed)
}

fn parse_consumable(title: &str, attributes: &BTreeMap<String, Value>) -> Option<ParsedProduct> {
    let brand = brand_from_title(title, attributes);
    let text = lower(title);
    let kind = if text.contains("картридж") {
        "cartridge"
    } else if text.contains("тонер") {
        "toner"
    } else if text.contains("чернила") {
        "ink"
    } else {
        "consumable"
    };
    let model = model_code_from_listing(title, attributes, "consumable")
        .or_else(|| model_after_brand(title, brand.as_deref()))?;
    let mut parsed = ParsedProduct::new("consumable");
    parsed.brand = brand;
    parsed.series = Some(kind.into());
    parsed.generation = Some(model.clone());
    parsed.model = Some(model.clone());
    parsed.bundle_type = "part".into();
    parsed.display_name = Some(format!(
        "{} {} {}",
        parsed.brand.clone().unwrap_or_default(),
        kind,
        model.to_uppercase()
    ));
    Some(parsed)
}

fn parse_external_storage(
    title: &str,
    attributes: &BTreeMap<String, Value>,
) -> Option<ParsedProduct> {
    let mut parsed = parse_storage_drive(title, attributes, "external_storage")?;
    parsed.specs.form_factor = Some("external".into());
    Some(parsed)
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let resolved = if product_type == "computer_component" {
        detect_component_type(title)
    } else {
        product_type
    };
    let mut parsed = match resolved {
        "gpu" => parse_gpu(title, attributes),
        "cpu" => parse_cpu(title, attributes),
        "motherboard" => parse_motherboard(title, attributes),
        "ram" => parse_memory(title, attributes),
        "ssd" | "hdd" | "storage" => parse_storage_drive(title, attributes, resolved),
        "external_storage" => parse_external_storage(title, attributes),
        "psu" => parse_psu(title, attributes),
        "cooling" => parse_cooling(title, attributes),
        "peripheral" => parse_peripheral(title, attributes),
        "consumable" => parse_consumable(title, attributes),
        _ => None,
    }?;
    parsed.product_type = if resolved == "computer_component" {
        detect_component_type(title).to_string()
    } else {
        resolved.to_string()
    };
    Some(parsed)
}
