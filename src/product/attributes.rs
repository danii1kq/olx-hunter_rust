//! Structured OLX attributes and shared spec parsers.

use std::collections::BTreeMap;

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

use super::normalize::{latinize_lookalike_token, lower, value_text};

pub fn attribute_by_keys(
    attributes: &BTreeMap<String, Value>,
    candidates: &[&str],
) -> Option<String> {
    for (key, value) in attributes {
        let lowered = key.to_lowercase();
        if candidates
            .iter()
            .any(|candidate| lowered.contains(candidate))
            && let Some(text) = value_text(value)
            && text != "0"
        {
            return Some(text);
        }
    }
    None
}

pub fn attribute_text(attributes: &BTreeMap<String, Value>) -> String {
    attributes
        .iter()
        .filter_map(|(key, value)| value_text(value).map(|text| format!("{key} {text}")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Explicit manufacturer attributes take priority over title brand words.
pub fn manufacturer_attribute(attributes: &BTreeMap<String, Value>) -> Option<String> {
    attribute_by_keys(
        attributes,
        &[
            "manufacturer",
            "brand",
            "producer",
            "maker",
            "производител",
            "бренд",
            "торговая марка",
        ],
    )
    .map(|value| canonical_brand(&value).unwrap_or_else(|| lower(&value)))
}

pub fn canonical_brand(text: &str) -> Option<String> {
    let lowered = lower(text);
    let token_candidate = latinize_lookalike_token(&lowered);
    const BRANDS: &[(&str, &[&str])] = &[
        ("samsung", &["samsung", "самсунг", "galaxy"]),
        (
            "apple",
            &[
                "apple",
                "эпл",
                "апл",
                "iphone",
                "айфон",
                "ipad",
                "ipod",
                "macbook",
                "макбук",
            ],
        ),
        ("xiaomi", &["xiaomi", "сяоми", "ксяоми", "xiomi", "mi"]),
        ("redmi", &["redmi", "редми"]),
        ("poco", &["poco", "поко"]),
        ("google", &["google", "гугл"]),
        ("huawei", &["huawei", "хуавей", "huawei"]),
        ("honor", &["honor", "хонор"]),
        ("realme", &["realme", "реалми"]),
        ("oppo", &["oppo", "оппо"]),
        ("vivo", &["vivo", "виво"]),
        ("oneplus", &["oneplus", "ванплас"]),
        ("nokia", &["nokia", "нокиа"]),
        ("motorola", &["motorola", "моторола"]),
        ("sony", &["sony", "сони"]),
        ("zte", &["zte"]),
        ("infinix", &["infinix"]),
        ("tecno", &["tecno"]),
        ("nothing", &["nothing"]),
        (
            "lenovo",
            &["lenovo", "леново", "thinkpad", "ideapad", "legion"],
        ),
        ("hp", &["hp", "hewlett", "паккард", "hp"]),
        ("dell", &["dell", "делл"]),
        ("acer", &["acer", "эйсер"]),
        ("asus", &["asus", "асус", "rog", "tuf"]),
        ("msi", &["msi", "мси"]),
        ("gigabyte", &["gigabyte", "гигабайт", "aorus"]),
        ("palit", &["palit", "палит"]),
        ("sapphire", &["sapphire", "сапфир"]),
        ("gainward", &["gainward"]),
        ("zotac", &["zotac"]),
        ("evga", &["evga"]),
        ("inno3d", &["inno3d"]),
        ("colorful", &["colorful"]),
        ("powercolor", &["powercolor"]),
        ("xfx", &["xfx"]),
        ("pny", &["pny"]),
        ("intel", &["intel", "интел"]),
        ("amd", &["amd", "radeon"]),
        ("nvidia", &["nvidia", "geforce"]),
        ("lg", &["lg", "элджи"]),
        ("bosch", &["bosch", "бош"]),
        ("siemens", &["siemens", "сименс"]),
        ("philips", &["philips", "филипс"]),
        ("panasonic", &["panasonic", "панасоник"]),
        ("sharp", &["sharp"]),
        ("toshiba", &["toshiba", "тошиба"]),
        ("hisense", &["hisense", "хайсенс"]),
        ("tcl", &["tcl"]),
        ("haier", &["haier", "хайер"]),
        ("whirlpool", &["whirlpool", "вирпул"]),
        ("indesit", &["indesit", "индезит"]),
        ("candy", &["candy"]),
        ("beko", &["beko", "беко"]),
        ("gorenje", &["gorenje", "горенье"]),
        ("electrolux", &["electrolux", "электролюкс"]),
        ("miele", &["miele", "миле"]),
        ("karcher", &["karcher", "керхер"]),
        ("dyson", &["dyson", "дайсон"]),
        ("redmond", &["redmond", "редмонд"]),
        ("polaris", &["polaris", "поларис"]),
        ("tefal", &["tefal", "тефаль"]),
        ("moulinex", &["moulinex", "мулинекс"]),
        ("delonghi", &["delonghi", "делонги"]),
        ("kenwood", &["kenwood", "кенвуд"]),
        ("braun", &["braun", "браун"]),
        ("rowenta", &["rowenta", "ровента"]),
        ("canon", &["canon", "кэнон"]),
        ("nikon", &["nikon", "никон"]),
        ("fujifilm", &["fujifilm", "fuji", "фуджифильм"]),
        ("gopro", &["gopro"]),
        ("dji", &["dji"]),
        ("jbl", &["jbl", "джейбиэль"]),
        ("marshall", &["marshall", "маршалл"]),
        ("bose", &["bose", "боуз"]),
        ("sennheiser", &["sennheiser", "сенхайзер"]),
        ("logitech", &["logitech", "лоджитек"]),
        ("razer", &["razer", "рейзер"]),
        ("hyperx", &["hyperx"]),
        ("redragon", &["redragon"]),
        ("defender", &["defender"]),
        ("dEXP", &["dexp"]),
        ("aoc", &["aoc"]),
        ("benq", &["benq"]),
        ("viewsonic", &["viewsonic"]),
        ("msi", &["msi"]),
        ("irobot", &["irobot", "айробот"]),
        ("roborock", &["roborock"]),
        ("dreame", &["dreame"]),
        ("ecovacs", &["ecovacs"]),
        ("xiaomi", &["mijia"]),
        ("kingston", &["kingston", "кингстон"]),
        ("crucial", &["crucial"]),
        ("seagate", &["seagate", "сигейт"]),
        ("western digital", &["western digital", "wd"]),
        ("toshiba", &["toshiba"]),
        ("samsung", &["samsung"]),
        ("logitech", &["logitech"]),
        ("corsair", &["corsair", "корсар"]),
        ("seasonic", &["seasonic"]),
        ("be quiet", &["be quiet", "bequiet"]),
        ("deepcool", &["deepcool"]),
        ("arctic", &["arctic"]),
        ("noctua", &["noctua"]),
        ("amd", &["ryzen"]),
        ("nvidia", &["geforce"]),
    ];
    for (canonical, aliases) in BRANDS {
        for alias in *aliases {
            if alias.len() <= 3 || alias.contains(' ') {
                if lowered
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|token| token == *alias)
                    || lowered.contains(alias)
                {
                    return Some((*canonical).to_string());
                }
            } else if lowered.contains(alias) && !token_candidate.is_empty()
                || lowered.contains(alias)
            {
                return Some((*canonical).to_string());
            }
        }
    }
    None
}

pub fn brand_from_title(title: &str, attributes: &BTreeMap<String, Value>) -> Option<String> {
    manufacturer_attribute(attributes).or_else(|| canonical_brand(title))
}

pub fn explicit_model_attribute(attributes: &BTreeMap<String, Value>) -> Option<String> {
    attribute_by_keys(
        attributes,
        &["model", "модель", "article", "артикул", "part_number"],
    )
    .map(|value| lower(&value))
    .filter(|value| value.chars().count() >= 2 && value != "другое" && value != "other")
}

/// Extracts a model code such as `VG249Q`, `WW65A`, `RB34` from attributes
/// first and title second. Returns `None` for brands-only titles.
pub fn model_code_from_listing(
    title: &str,
    attributes: &BTreeMap<String, Value>,
    product_type: &str,
) -> Option<String> {
    if let Some(model) = explicit_model_attribute(attributes) {
        return Some(model.replace(' ', "_"));
    }
    let codes = super::normalize::model_codes(title);
    let filtered: Vec<String> = codes
        .into_iter()
        .filter(|code| !generic_code_noise(code, product_type))
        .collect();
    if filtered.is_empty() {
        None
    } else {
        Some(filtered.join("_"))
    }
}

fn generic_code_noise(code: &str, product_type: &str) -> bool {
    let generic = [
        "usb", "hdmi", "wifi", "nfc", "lte", "gps", "rgb", "led", "ips", "oled", "qled", "ssd",
        "hdd", "nvme", "sata", "ddr3", "ddr4", "ddr5", "pcie", "rtx", "gtx", "rx", "sx", "pro",
        "max", "plus", "mini", "ultra", "slim", "digital", "disc", "gen", "inch", "fullhd", "4k",
        "8k", "m2", "type", "ios", "android", "5g", "4g", "2023", "2024", "2025", "2026",
    ];
    if generic.contains(&code) {
        return true;
    }
    match product_type {
        "smartphone" | "tablet" => {
            code.starts_with("iphone") || code.starts_with("galaxy") || code.starts_with("pixel")
        }
        _ => false,
    }
}

pub fn parse_storage_gb(number: u32, unit: &str) -> Option<u32> {
    if number == 0 || number > 4096 {
        return None;
    }
    let unit = lower(unit);
    // "2026г" is a year, not a capacity.
    if unit == "г" && (1900..=2100).contains(&number) {
        return None;
    }
    if unit.starts_with('т') || unit == "tb" {
        Some(number.saturating_mul(1024))
    } else if number >= 8 {
        Some(number)
    } else {
        None
    }
}

static STORAGE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)\b(\d{1,4})\s*(gb|gv|гб|гв|tb|тб|g|г)\b").expect("valid regex"));

pub fn storage_values(text: &str) -> Vec<u32> {
    let mut values: Vec<u32> = STORAGE_RE
        .captures_iter(text)
        .filter_map(|captures| {
            let number: u32 = captures[1].parse().ok()?;
            parse_storage_gb(number, &captures[2])
        })
        .collect();
    values.sort_unstable();
    values.dedup();
    values
}

pub fn parse_capacity_text(text: &str) -> (Option<u32>, bool) {
    let values = storage_values(text);
    if values.len() == 1 {
        return (Some(values[0]), false);
    }
    if values.len() > 1 {
        return (None, true);
    }
    if let Ok(number) = text.trim().parse::<u32>()
        && (8..=4096).contains(&number)
    {
        return (Some(number), false);
    }
    (None, false)
}

static SLASH_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)\b(\d{1,2})\s*(?:/|\+|плюс)\s*(\d{2,4})\b").expect("valid regex")
});

pub fn slash_memory(text: &str) -> Vec<(u32, u32)> {
    let mut found = Vec::new();
    for captures in SLASH_RE.captures_iter(text) {
        let first: u32 = captures[1].parse().unwrap_or(0);
        let second: u32 = captures[2].parse().unwrap_or(0);
        if (16..=2048).contains(&second) && first <= 64 {
            found.push((first, second));
        } else if (16..=2048).contains(&first) && second <= 64 {
            found.push((second, first));
        }
    }
    found
}

static RAM_LABEL_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)(\d{1,3})\s*[:\-]?\s*(?:gb|гб)?\s*[:\-]?\s*(?:ram|озу|оператив\w*)|(?:ram|озу|оператив\w*)\s*[:\-]?\s*(\d{1,3})\s*(?:gb|гб)?").expect("valid regex")
});

pub fn memory_specs(
    title: &str,
    attributes: &BTreeMap<String, Value>,
) -> (Option<u32>, Option<u32>, bool, bool) {
    let slash = slash_memory(title);
    let mut storage_choices = std::collections::HashSet::new();
    let mut ram_choices = std::collections::HashSet::new();
    let mut conflict = false;
    let mut ambiguous = false;
    for (ram, storage) in slash {
        storage_choices.insert(storage);
        ram_choices.insert(ram);
    }
    let without_ram = RAM_LABEL_RE.replace_all(title, " ");
    for value in storage_values(&without_ram) {
        storage_choices.insert(value);
    }
    // For laptops `16/512` means RAM/storage; for a bare title such as
    // "ThinkPad 512GB" there is only storage.
    if storage_choices.len() > 1 {
        // On laptop titles "i7 / 16 / 512" the regex already pairs 16/512.
        // Multiple distinct capacities are a true ambiguity unless one of
        // them is the RAM value repeated by slash parsing.
        let without_slash: Vec<u32> = storage_choices
            .iter()
            .copied()
            .filter(|value| !ram_choices.contains(value))
            .collect();
        if without_slash.len() > 1 || (without_slash.len() == 1 && !ram_choices.is_empty()) {
            ambiguous = true;
        }
        if !ambiguous {
            // Single storage value from explicit slash pair plus no other
            // storage capacity: remove the RAM number from the set.
            storage_choices
                .retain(|value| !ram_choices.contains(value) || without_slash.is_empty());
        }
    }
    if ram_choices.len() > 1 {
        ambiguous = true;
    }
    let title_storage = if storage_choices.len() == 1 {
        storage_choices.iter().copied().next()
    } else {
        None
    };
    let title_ram = if ram_choices.len() == 1 {
        ram_choices.iter().copied().next()
    } else {
        None
    };

    let mut attr_storage = None;
    for (key, value) in attributes {
        let key = key.to_lowercase();
        if (key == "capacity"
            || key.contains("storage")
            || key.contains("накопител")
            || key.contains("встроенн"))
            && !key.contains("ram")
            && !key.contains("озу")
            && !key.contains("оператив")
            && !key.contains("video")
            && !key.contains("видео")
            && let Some(text) = value_text(value)
        {
            let (parsed, multi) = parse_capacity_text(&text);
            attr_storage = parsed;
            ambiguous |= multi;
        }
    }
    if let (Some(attribute), Some(title_value)) = (attr_storage, title_storage)
        && attribute != title_value
    {
        conflict = true;
    }
    let storage = attr_storage.or(title_storage);
    let mut ram = None;
    if let Some(text) = attribute_by_keys(attributes, &["ram", "озу", "оператив"]) {
        if let Some(captures) = RAM_LABEL_RE.captures(&text) {
            ram = captures
                .get(1)
                .or_else(|| captures.get(2))
                .and_then(|m| m.as_str().parse::<u32>().ok());
        }
        if ram.is_none() {
            ram = text
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|value| (1..=256).contains(value));
        }
    }
    if ram.is_none() {
        ram = title_ram;
        if ram.is_none()
            && let Some(captures) = RAM_LABEL_RE.captures(title)
        {
            ram = captures
                .get(1)
                .or_else(|| captures.get(2))
                .and_then(|m| m.as_str().parse::<u32>().ok());
        }
    }
    (storage, ram, conflict, ambiguous)
}

pub fn parse_ram_capacity(text: &str) -> Option<u32> {
    storage_values(text).into_iter().next().or_else(|| {
        text.trim()
            .parse::<u32>()
            .ok()
            .filter(|value| (1..=512).contains(value))
    })
}

pub fn parse_wifi_cellular(text: &str) -> Option<String> {
    let lowered = lower(text);
    if lowered.contains("cellular")
        || lowered.contains("3g")
        || lowered.contains("4g")
        || lowered.contains("5g")
        || lowered.contains("lte")
    {
        Some(if lowered.contains("5g") {
            "5g".into()
        } else {
            "cellular".into()
        })
    } else if lowered.contains("wi-fi")
        || lowered.contains("wifi")
        || lowered.contains("wi fi")
        || lowered.contains("wlan")
    {
        Some("wifi".into())
    } else {
        None
    }
}

pub fn contains_word(text: &str, word: &str) -> bool {
    lower(text)
        .split(|character: char| !character.is_alphanumeric())
        .any(|token| token == word)
}

fn roman_number(token: &str) -> Option<String> {
    match token {
        "ii" => Some("2".into()),
        "iii" => Some("3".into()),
        "iv" => Some("4".into()),
        "v" => Some("5".into()),
        "vi" => Some("6".into()),
        _ => None,
    }
}

const MODEL_NOISE: &[&str] = &[
    "new",
    "used",
    "original",
    "sealed",
    "pro",
    "max",
    "plus",
    "ultra",
    "mini",
    "lite",
    "se",
    "fe",
    "gaming",
    "game",
    "wireless",
    "wired",
    "bluetooth",
    "usb",
    "для",
    "with",
    "and",
    "the",
    "black",
    "white",
    "grey",
    "gray",
    "silver",
    "blue",
    "red",
    "green",
    "pink",
    "gold",
    "черный",
    "чёрный",
    "белый",
    "серый",
    "синий",
    "красный",
    "новый",
    "новая",
    "б/у",
    "бу",
    "комплект",
    "полный",
    "шт",
    "gb",
    "tb",
    "hz",
    "вт",
];

/// Shared model extraction for branded devices whose title contains a model
/// code (`WH1000XM5`, `EOS R6`, `Charge 5`). Returns `(series, generation, model)`.
pub fn branded_model_parts(
    title: &str,
    brand: Option<&str>,
    product_type: &str,
) -> Option<(String, String, String)> {
    if let Some(code) = model_code_from_listing(title, &BTreeMap::new(), product_type) {
        let series = code
            .chars()
            .take_while(|ch| ch.is_ascii_alphabetic())
            .collect::<String>();
        let series = if series.len() >= 2 {
            series
        } else {
            brand.unwrap_or(product_type).to_string()
        };
        let generation = code
            .strip_prefix(&series)
            .filter(|rest| !rest.is_empty())
            .unwrap_or(&code)
            .trim_start_matches('_')
            .to_string();
        return Some((series, generation, code));
    }
    let tokens = super::normalize::raw_tokens(title);
    let brand_tokens: Vec<String> = brand
        .map(|brand| brand.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    let start = tokens
        .iter()
        .position(|token| brand_tokens.iter().any(|brand| brand == token))
        .map(|index| index + 1)
        .unwrap_or(0);
    let useful: Vec<&String> = tokens
        .iter()
        .skip(start)
        .filter(|token| {
            token.len() >= 2
                && !MODEL_NOISE.contains(&token.as_str())
                && !matches!(
                    token.as_str(),
                    "laptop" | "smartphone" | "tablet" | "monitor" | "headphones" | "speaker"
                )
        })
        .collect();
    for pair in useful.windows(2) {
        let first = pair[0].as_str();
        let second = pair[1].as_str();
        if first.chars().all(|ch| ch.is_ascii_alphabetic())
            && first.len() >= 2
            && let Some(number) =
                if second.chars().all(|ch| ch.is_ascii_digit()) && second.len() <= 4 {
                    Some(second.to_string())
                } else {
                    roman_number(second)
                }
        {
            return Some((
                first.to_string(),
                number.clone(),
                format!("{first}_{number}"),
            ));
        }
    }
    let words: Vec<&str> = useful
        .iter()
        .filter(|token| token.chars().all(|ch| ch.is_ascii_alphabetic()) && token.len() >= 3)
        .map(|token| token.as_str())
        .collect();
    if let Some(first) = words.first() {
        let series = (*first).to_string();
        let generation = words.get(1).copied().unwrap_or("base").to_string();
        let model = if generation == "base" {
            series.clone()
        } else {
            format!("{series}_{generation}")
        };
        return Some((series, generation, model));
    }
    None
}
