//! Accessories, spare parts and consumables.

use std::collections::BTreeMap;

use regex::Regex;
use serde_json::Value;

use super::attributes::{brand_from_title, model_code_from_listing, parse_capacity_text};
use super::display::title_case;
use super::identity::ParsedProduct;
use super::normalize::{
    join_variant, latin_text, lower, model_tokens, raw_tokens, variant_token_list,
};

const PART_TYPES: &[&str] = &[
    "phone_part",
    "laptop_part",
    "tablet_part",
    "climate_part",
    "part",
];

fn has(text: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| text.contains(marker))
}

fn accessory_kind(product_type: &str, text: &str) -> &'static str {
    let _ = product_type;
    if has(text, &["чехол", "кейс", "бампер", "книжка"]) {
        "case"
    } else if has(
        text,
        &[
            "защитное стекло",
            "стекло защит",
            "пленка",
            "плё́нка",
            "гидрогель",
        ],
    ) {
        "glass"
    } else if has(
        text,
        &[
            "зарядное устройство",
            "зарядка",
            "блок питания",
            "адаптер питания",
            "charger",
        ],
    ) {
        "charger"
    } else if has(text, &["кабель", "шнур", "провод"]) {
        "cable"
    } else if has(text, &["аккумулятор", "батарея"]) {
        "battery"
    } else if has(text, &["док-станц", "док станц", "док станция"]) {
        "dock"
    } else if has(text, &["переходник", "адаптер"]) {
        "adapter"
    } else if has(text, &["кронштейн"]) {
        "bracket"
    } else if has(text, &["пульт"]) {
        "remote"
    } else if has(text, &["антенн"]) {
        "antenna"
    } else if has(text, &["сумка", "рюкзак"]) {
        "bag"
    } else if has(text, &["ремень", "ремешок", "браслет", "стреп"]) {
        "strap"
    } else if has(text, &["подставка", "держатель", "штатив для"]) {
        "stand"
    } else if has(text, &["клавиатура", "keyboard"]) {
        "keyboard"
    } else if has(text, &["мышь", "мышка"]) {
        "mouse"
    } else if has(text, &["фильтр"]) {
        "filter"
    } else if has(
        text,
        &["плата", "модуль", "шлейф", "разъем", "гнездо", "плат"],
    ) {
        "board"
    } else if has(text, &["дисплей", "экран"]) {
        "display"
    } else if has(text, &["камера", "камеры", "объектив"]) {
        "camera_module"
    } else if has(text, &["корпус", "крышка", "рамка"]) {
        "housing"
    } else if has(text, &["петл", "hinge"]) {
        "hinges"
    } else if has(text, &["кулер", "вентилятор", "охлажден"]) {
        "cooling"
    } else if has(text, &["матрица"]) {
        "matrix"
    } else if has(
        text,
        &[
            "геймпад",
            "джойстик",
            "контроллер",
            "dualsense",
            "dualshock",
            "руль",
        ],
    ) {
        "gamepad"
    } else if has(text, &["гарнитура", "наушники для"]) {
        "headset"
    } else if has(
        text,
        &["память", "карта памяти", "microsd", "sd карта", "флешка"],
    ) {
        "memory_card"
    } else if has(text, &["компрессор"]) {
        "compressor"
    } else if has(text, &["аксессуар"]) {
        "accessory"
    } else {
        "part"
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "case" => "Чехол",
        "glass" => "Защитное стекло",
        "charger" => "Зарядное устройство",
        "cable" => "Кабель",
        "battery" => "Аккумулятор",
        "dock" => "Док-станция",
        "adapter" => "Переходник",
        "bracket" => "Кронштейн",
        "remote" => "Пульт",
        "antenna" => "Антенна",
        "bag" => "Сумка",
        "strap" => "Ремешок",
        "stand" => "Подставка",
        "keyboard" => "Клавиатура",
        "mouse" => "Мышь",
        "filter" => "Фильтр",
        "board" => "Плата / модуль",
        "display" => "Дисплей",
        "camera_module" => "Модуль камеры",
        "housing" => "Корпус",
        "hinges" => "Петли",
        "cooling" => "Охлаждение",
        "matrix" => "Матрица",
        "gamepad" => "Геймпад",
        "headset" => "Гарнитура",
        "memory_card" => "Карта памяти",
        "compressor" => "Компрессор",
        _ => "Запчасть / аксессуар",
    }
}

fn interface_of(text: &str) -> Option<String> {
    for (marker, value) in [
        ("usb-c", "usb_c"),
        ("type-c", "usb_c"),
        ("type c", "usb_c"),
        ("usb c", "usb_c"),
        ("lightning", "lightning"),
        ("micro-usb", "micro_usb"),
        ("micro usb", "micro_usb"),
        ("usb-a", "usb_a"),
        ("usb 3", "usb_3"),
        ("usb 2", "usb_2"),
        ("hdmi", "hdmi"),
        ("displayport", "displayport"),
        ("display port", "displayport"),
        ("rj45", "ethernet"),
        ("ethernet", "ethernet"),
        ("magsafe", "magsafe"),
        ("qi ", "qi"),
        ("wi-fi", "wifi"),
        ("wifi", "wifi"),
        ("bluetooth", "bluetooth"),
        ("sata", "sata"),
        ("nvme", "nvme"),
        ("m.2", "m2"),
    ] {
        if text.contains(marker) {
            return Some(value.into());
        }
    }
    None
}

fn compatibility_of(title: &str, text: &str) -> Option<String> {
    if let Some(captures) =
        Regex::new(r"(?i)\biphone\s*(\d{1,2})\s*(pro\s*max|pro|plus|max|mini)?\b")
            .ok()
            .and_then(|regex| regex.captures(text))
    {
        let number = &captures[1];
        let variant = captures
            .get(2)
            .map(|m| format!("_{}", m.as_str().to_lowercase().replace(' ', "_")))
            .unwrap_or_default();
        return Some(format!("iphone_{number}{variant}"));
    }
    if let Some(captures) = Regex::new(r"(?i)\bgalaxy\s*tab\s*([sa])\s*(\d{1,2})")
        .ok()
        .and_then(|regex| regex.captures(text))
    {
        return Some(format!(
            "galaxy_tab_{}{}{}",
            captures[1].to_lowercase(),
            &captures[2],
            if text.contains("ultra") {
                "_ultra"
            } else if text.contains("plus") {
                "_plus"
            } else if text.contains("fe") {
                "_fe"
            } else {
                ""
            }
        ));
    }
    if let Some(captures) = Regex::new(r"(?i)\bgalaxy\s+([safmz])\s*(\d{1,2})")
        .ok()
        .and_then(|regex| regex.captures(text))
    {
        let suffix = if text.contains("ultra") {
            "_ultra"
        } else if text.contains("plus") {
            "_plus"
        } else if text.contains("fe") {
            "_fe"
        } else if text.contains("lite") {
            "_lite"
        } else {
            ""
        };
        return Some(format!(
            "galaxy_{}{}{}",
            captures[1].to_lowercase(),
            &captures[2],
            suffix
        ));
    }
    if let Some(captures) = Regex::new(r"(?i)\bipad\s+(pro|air|mini)?\s*(\d{1,2})?")
        .ok()
        .and_then(|regex| regex.captures(text))
        && (captures.get(1).is_some() || captures.get(2).is_some())
    {
        return Some(format!(
            "ipad_{}_{}",
            captures.get(1).map(|m| m.as_str()).unwrap_or("base"),
            captures.get(2).map(|m| m.as_str()).unwrap_or("")
        ));
    }
    if let Some(captures) =
        Regex::new(r"(?i)\b(redmi|poco|xiaomi|pixel|honor|huawei|galaxy)\s+([a-z0-9 ]{1,24})")
            .ok()
            .and_then(|regex| regex.captures(text))
    {
        let slug = raw_tokens(&captures[0])
            .into_iter()
            .take(5)
            .collect::<Vec<_>>()
            .join("_");
        if !slug.is_empty() {
            return Some(slug);
        }
    }
    if let Some(captures) = Regex::new(
        r"(?i)\b(macbook|thinkpad|ipad|kindle|playstation|ps5|xbox|switch)\s*([a-z0-9]{1,12})?",
    )
    .ok()
    .and_then(|regex| regex.captures(text))
    {
        return Some(format!(
            "{}{}",
            captures[1].to_lowercase(),
            captures
                .get(2)
                .map(|m| format!("_{}", m.as_str().to_lowercase()))
                .unwrap_or_default()
        ));
    }
    let lowered = lower(title);
    for marker in [" для ", " на ", " к "] {
        if let Some(index) = lowered.find(marker) {
            let tail = &lowered[index + marker.len()..];
            let tokens: Vec<String> = raw_tokens(tail)
                .into_iter()
                .filter(|token| {
                    !matches!(
                        token.as_str(),
                        "и" | "с"
                            | "в"
                            | "на"
                            | "для"
                            | "новый"
                            | "новая"
                            | "черный"
                            | "белый"
                            | "прозрачный"
                            | "силиконовый"
                    )
                })
                .take(4)
                .collect();
            if !tokens.is_empty() {
                return Some(tokens.join("_"));
            }
        }
    }
    None
}

pub fn parse(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<ParsedProduct> {
    let text = latin_text(title);
    let lower_title = lower(title);
    let brand = brand_from_title(title, attributes);
    let kind = accessory_kind(product_type, &lower_title);
    if kind == "part" && !PART_TYPES.contains(&product_type) {
        return None;
    }
    if product_type == "phone_part"
        && matches!(kind, "case" | "glass" | "charger" | "cable" | "dock")
    {
        // A tempered glass is an accessory, but it is still listed under
        // phone accessories/parts; keep its concrete kind in the key.
    }
    let compatibility = compatibility_of(title, &text);
    let interface = interface_of(&text);
    let wattage = Regex::new(r"(?i)\b(\d{1,3})\s*(?:w|вт)\b")
        .ok()
        .and_then(|regex| regex.captures(&text))
        .and_then(|captures| captures[1].parse::<u32>().ok())
        .filter(|value| (1..=500).contains(value));
    let capacity = parse_capacity_text(title).0;
    let mut variants: Vec<String> = variant_token_list(
        &model_tokens(title),
        &[
            "pro", "max", "plus", "ultra", "mini", "lite", "se", "original", "copy",
        ],
    );
    if wattage.is_some() {
        variants.push(format!("{}w", wattage.unwrap_or(0)));
    }
    if let Some(interface) = &interface {
        variants.push(interface.clone());
    }
    if let Some(compatibility) = &compatibility {
        variants.push(compatibility.clone());
    }
    variants.sort();
    variants.dedup();
    let variant = join_variant(&variants);
    let model_code = model_code_from_listing(title, attributes, product_type);
    let model = match (&compatibility, &model_code) {
        (Some(compatibility), Some(code)) => format!("{kind}_{compatibility}_{code}"),
        (Some(compatibility), None) => format!("{kind}_{compatibility}"),
        (None, Some(code)) => format!("{kind}_{code}"),
        (None, None) => return None,
    };
    let series = kind.to_string();
    let mut parsed = ParsedProduct::new(product_type);
    parsed.brand = brand.clone();
    parsed.series = Some(series.clone());
    parsed.generation = Some(
        compatibility
            .clone()
            .or_else(|| model_code.clone())
            .unwrap_or_else(|| kind.to_string()),
    );
    parsed.model = Some(model.clone());
    parsed.variant = variant;
    parsed.bundle_type = if PART_TYPES.contains(&product_type) {
        "part".into()
    } else {
        "single".into()
    };
    parsed.specs.charging_w = wattage;
    parsed.specs.wattage_w = wattage;
    parsed.specs.interface = interface.clone();
    parsed.specs.storage_gb = capacity;
    if let Some(compatibility) = &compatibility {
        parsed.specs.compatibility = compatibility.split('_').map(str::to_string).collect();
    }
    parsed.display_name = Some(format!(
        "{} {} {}{}",
        brand.as_deref().map(title_case).unwrap_or_default(),
        kind_label(kind),
        compatibility
            .as_deref()
            .map(|value| value.replace('_', " "))
            .unwrap_or_default()
            .trim(),
        model_code
            .as_deref()
            .map(|code| format!(" {}", code.to_uppercase()))
            .unwrap_or_default()
    ));
    Some(parsed)
}
