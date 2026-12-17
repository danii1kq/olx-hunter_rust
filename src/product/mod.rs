//! Product recognition for the entire OLX.kz Electronics tree.
//!
//! Order of evidence: OLX category and its ancestors, structured attributes,
//! explicit device type in the title, brand/model/generation/variant, then
//! description details for missing specifications. Multi-product brands are
//! never assumed to be smartphones.

pub mod accessories;
pub mod appliances;
pub mod attributes;
pub mod audio;
pub mod cameras;
pub mod climate;
pub mod compatibility;
pub mod components;
pub mod computers;
pub mod display;
pub mod displays;
pub mod gaming;
pub mod identity;
pub mod laptops;
pub mod normalize;
pub mod other;
pub mod personal_care;
pub mod phones;
pub mod registry;
pub mod tablets;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::listing::Listing;

use identity::ParsedProduct;
pub use identity::{ProductIdentity, ProductSpecs, RECOGNITION_VERSION};
use registry::Handler;
use registry::{CategoryRule, Section};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod v6_tests;

/// Resolves the explicit OLX leaf rule for a category id; parent categories
/// use the nearest known descendant only for generic buckets.
fn rule_for_category(category_id: Option<i64>) -> Option<CategoryRule> {
    let id = category_id?;
    if let Some(rule) = registry::rule(id) {
        return Some(rule);
    }
    // Parent nodes inside Electronics: infer the section/type from the path
    // only when the node itself has no title conflict.
    let category = crate::categories::by_id(id)?;
    if !category.path.starts_with("elektronika") {
        return None;
    }
    let path = category.path.as_str();
    let (section, handler, product_type) = if path.contains("telefony") {
        (Section::Phones, Handler::Phones, "smartphone")
    } else if path.contains("noutbuki") {
        (Section::Laptops, Handler::Laptops, "laptop")
    } else if path.contains("planshety") {
        (Section::Tablets, Handler::Tablets, "tablet")
    } else if path.contains("kompyutery") {
        (
            Section::Computers,
            Handler::Components,
            "computer_component",
        )
    } else if path.contains("igry") {
        (Section::Gaming, Handler::Gaming, "console")
    } else if path.contains("audiotehnika") {
        (Section::Audio, Handler::Audio, "headphones")
    } else if path.contains("foto-video") {
        (Section::Cameras, Handler::Cameras, "camera")
    } else if path.contains("tv-videotehnika") {
        (Section::TvVideo, Handler::Displays, "tv")
    } else if path.contains("tehnika-dlya-doma") {
        (Section::Home, Handler::Appliances, "other_home_appliance")
    } else if path.contains("tehnika-dlya-kuhni") {
        (
            Section::Kitchen,
            Handler::Appliances,
            "other_kitchen_appliance",
        )
    } else if path.contains("klimaticheskoe") {
        (Section::Climate, Handler::Climate, "other_climate")
    } else if path.contains("individualnyy") {
        (
            Section::PersonalCare,
            Handler::PersonalCare,
            "other_personal_care",
        )
    } else if path.contains("aksessuary") {
        (
            Section::Accessories,
            Handler::Accessories,
            "electronics_accessory",
        )
    } else {
        (Section::Other, Handler::Other, "other_electronics")
    };
    Some(CategoryRule {
        category_id: id,
        section,
        handler,
        product_type,
        required_specs: registry::requirements_for_type(product_type),
        exclusions: &[],
    })
}

fn is_generic_rule(rule: &CategoryRule) -> bool {
    matches!(rule.handler, Handler::Accessories | Handler::Other)
        || rule.product_type == "computer_component"
}

fn is_accessory_type(product_type: &str) -> bool {
    product_type.ends_with("_accessory")
        || product_type.ends_with("_part")
        || matches!(
            product_type,
            "electronics_accessory" | "accessory" | "part" | "consumable"
        )
}

fn resolve_product_type(
    rule: Option<CategoryRule>,
    hint: Option<registry::TitleHint>,
) -> (String, Option<CategoryRule>) {
    match (rule, hint) {
        (Some(rule), Some(hint)) => {
            let hint_type = hint.product_type;
            if hint_type == rule.product_type {
                return (rule.product_type.to_string(), Some(rule));
            }
            if matches!(rule.product_type, "sim_tariff" | "game_account")
                && matches!(hint_type, "sim_tariff" | "game_account" | "non_comparable")
            {
                return (rule.product_type.to_string(), Some(rule));
            }
            // Accessory/part leaf rules are resolved from the OLX leaf
            // category: the target device named in the title ("чехол для
            // iPhone", "фильтр для кондиционера") is compatibility data, not
            // the product being sold.
            if matches!(rule.handler, Handler::Accessories) {
                return (rule.product_type.to_string(), Some(rule));
            }
            if hint.explicit || is_generic_rule(&rule) {
                return (hint_type.to_string(), Some(rule));
            }
            (rule.product_type.to_string(), Some(rule))
        }
        (Some(rule), None) => (rule.product_type.to_string(), Some(rule)),
        (None, Some(hint)) => (hint.product_type.to_string(), None),
        (None, None) => ("other".to_string(), None),
    }
}

fn dispatch(listing: &Listing, product_type: &str) -> Option<ParsedProduct> {
    let title = listing.title.as_str();
    let attrs = &listing.attributes;
    let brand = attributes::brand_from_title(title, attrs);
    match registry::handler_for_type(product_type) {
        Handler::Phones => phones::parse_phone(title, attrs, product_type, brand.as_deref()),
        Handler::Tablets => tablets::parse(title, attrs, product_type),
        Handler::Laptops => {
            if product_type == "laptop" {
                laptops::parse(title, attrs, product_type)
            } else {
                None
            }
        }
        Handler::Computers => computers::parse(title, attrs, product_type),
        Handler::Components => components::parse(title, attrs, product_type),
        Handler::Gaming => gaming::parse(title, attrs, product_type),
        Handler::Displays => displays::parse(title, attrs, product_type),
        Handler::Audio => audio::parse(title, attrs, product_type),
        Handler::Cameras => cameras::parse(title, attrs, product_type),
        Handler::Appliances => appliances::parse(title, attrs, product_type),
        Handler::Climate => climate::parse(title, attrs, product_type),
        Handler::PersonalCare => personal_care::parse(title, attrs, product_type),
        Handler::Accessories => accessories::parse(title, attrs, product_type),
        Handler::Other => other::parse(title, attrs, product_type),
    }
}

fn has_required(
    requirement: &str,
    parsed: &ParsedProduct,
    specs: &ProductSpecs,
    product_type: &str,
) -> bool {
    match requirement {
        "model" => parsed.model.is_some(),
        "storage" => specs.storage_gb.is_some(),
        "vram" => specs.vram_gb.or(specs.storage_gb).is_some(),
        "ram" => specs.ram_gb.is_some(),
        "cpu" => specs.cpu.is_some(),
        "gpu" => specs.gpu.is_some(),
        "diagonal" => specs.display_inches.is_some(),
        "resolution" => specs.resolution.is_some(),
        "refresh" => specs.refresh_hz.is_some(),
        "btu" => specs.btu.is_some(),
        "platform" => specs.platform.is_some(),
        "component_type" => !matches!(
            product_type,
            "computer_component" | "other" | "other_computer" | ""
        ),
        "accessory_type" | "part_type" => parsed.series.is_some(),
        "compatibility" => !specs.compatibility.is_empty(),
        _ => true,
    }
}

fn build_keys(identity: &ProductIdentity) -> (Option<String>, Option<String>) {
    let brand = identity.brand.as_deref().unwrap_or("unknown");
    let series = identity.series.as_deref().unwrap_or("generic");
    if identity.brand.is_none() && identity.model.is_none() {
        return (None, None);
    }
    if identity.model.is_none()
        && !matches!(
            identity.product_type.as_str(),
            "monitor"
                | "tv"
                | "projector"
                | "air_conditioner"
                | "heater"
                | "fan"
                | "air_purifier"
                | "humidifier"
                | "thermometer"
                | "other_climate"
        )
        && identity.generation.is_none()
    {
        return (None, None);
    }
    let mut base_parts = vec![
        identity.product_type.clone(),
        brand.to_string(),
        series.to_string(),
    ];
    if let Some(generation) = identity
        .generation
        .as_deref()
        .map(str::trim)
        .filter(|generation| !generation.is_empty())
    {
        base_parts.push(generation.to_string());
    }
    let base = base_parts.join(":");
    let mut exact = base.clone();
    for (key, value) in identity.specs.key_parts(&identity.product_type) {
        if !value.is_empty() {
            exact.push_str(&format!("|{key}={value}"));
        }
    }
    if identity.variant != "base" && !identity.variant.is_empty() {
        exact.push_str(&format!("|variant={}", identity.variant));
    }
    (Some(base), Some(exact))
}

fn phone_brand_mentions(text: &str) -> Vec<&'static str> {
    let mut brands = Vec::new();
    if text.contains("samsung") || text.contains("самсунг") || text.contains("galaxy") {
        brands.push("samsung");
    }
    if text.contains("iphone") || text.contains("айфон") {
        brands.push("apple");
    }
    if text.contains("redmi")
        || text.contains("редми")
        || text.contains("xiaomi")
        || text.contains("сяоми")
        || text.contains("poco")
        || text.contains("поко")
    {
        brands.push("xiaomi_family");
    }
    if text.contains("pixel") || text.contains("google") {
        brands.push("google");
    }
    if text.contains("huawei") || text.contains("хуавей") {
        brands.push("huawei");
    }
    if text.contains("honor") || text.contains("хонор") {
        brands.push("honor");
    }
    if text.contains("oneplus") {
        brands.push("oneplus");
    }
    if text.contains("realme") {
        brands.push("realme");
    }
    if text.contains("oppo") {
        brands.push("oppo");
    }
    if text.contains("vivo") {
        brands.push("vivo");
    }
    brands.sort();
    brands.dedup();
    brands
}

fn variant_signature(text: &str) -> String {
    let tokens = normalize::model_tokens(text);
    let mut variants: Vec<&str> = tokens
        .iter()
        .filter_map(|token| match token.as_str() {
            "ultra" => Some("ultra"),
            "pro" => Some("pro"),
            "max" => Some("max"),
            "plus" => Some("plus"),
            "mini" => Some("mini"),
            "fe" => Some("fe"),
            "lite" => Some("lite"),
            "fold" => Some("fold"),
            "flip" => Some("flip"),
            _ => None,
        })
        .collect();
    if phones::plus_variant(text) && !variants.contains(&"plus") {
        variants.push("plus");
    }
    variants.sort();
    variants.dedup();
    variants.join("_")
}

fn has_multiple_models(title: &str, identity: &ProductIdentity) -> bool {
    let lowered = normalize::lower(title);
    if identity.product_type == "gpu" {
        let mut models = std::collections::HashSet::new();
        for captures in Regex::new(r"(?i)\b(rtx|gtx|rx)\s*[-]?\s*(\d{3,4})\s*(ti\s*super|super\s*ti|ti|super|xtx|xt|gre)?\b")
            .ok()
            .into_iter()
            .flat_map(|regex| {
                regex
                    .captures_iter(title)
                    .map(|captures| {
                        format!(
                            "{}{}{}",
                            captures[1].to_lowercase(),
                            &captures[2],
                            captures
                                .get(3)
                                .map(|m| m.as_str().to_lowercase().replace(' ', ""))
                                .unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>()
            })
        {
            models.insert(captures);
        }
        if models.len() > 1 {
            return true;
        }
        if matches!(identity.brand.as_deref(), Some("nvidia")) && lowered.contains("amd") {
            return true;
        }
    }
    if identity.product_type == "smartphone" {
        let brands = phone_brand_mentions(&lowered);
        if brands.len() > 1 {
            return true;
        }
        let segments: Vec<&str> = lowered
            .split([',', ';', '|', '/'])
            .flat_map(|part| part.split(" и ").flat_map(|part| part.split(" или ")))
            .collect();
        let mut signatures = std::collections::HashSet::new();
        static NOTE_MODEL_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"(?i)\bnote\s*(\d{1,2})\b").expect("valid regex"));
        static SAMSUNG_MODEL_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"(?i)\b([safmz])\s*(\d{1,2})\b").expect("valid regex"));
        static IPHONE_MODEL_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?i)\biphone\s*(\d{1,2}|xr|xs|x|se)\b").expect("valid regex")
        });
        if identity.brand.as_deref() == Some("samsung") {
            for segment in &segments {
                if lowered.contains(segment) {
                    let segment_lower = *segment;
                    if let Some(captures) = NOTE_MODEL_RE.captures(segment_lower) {
                        signatures.insert(format!(
                            "note{}|{}",
                            &captures[1],
                            variant_signature(segment_lower)
                        ));
                    }
                    if let Some(captures) = SAMSUNG_MODEL_RE.captures(segment_lower) {
                        signatures.insert(format!(
                            "{}{}|{}",
                            captures[1].to_lowercase(),
                            &captures[2],
                            variant_signature(segment_lower)
                        ));
                    }
                }
            }
        }
        if identity.brand.as_deref() == Some("apple") {
            for segment in &segments {
                if let Some(captures) = IPHONE_MODEL_RE.captures(segment) {
                    signatures.insert(format!(
                        "{}|{}",
                        captures[1].to_lowercase(),
                        variant_signature(segment)
                    ));
                }
            }
        }
        if signatures.len() > 1 {
            return true;
        }
        // Mixed Apple generations without repeated "iPhone" words.
        if identity.brand.as_deref() == Some("apple") {
            let gens: std::collections::HashSet<String> = Regex::new(r"(?i)\biphone\s*(\d{1,2})\b")
                .ok()
                .map(|regex| {
                    regex
                        .captures_iter(&lowered)
                        .map(|captures| captures[1].to_string())
                        .collect()
                })
                .unwrap_or_default();
            if gens.len() > 1 {
                return true;
            }
        }
    }
    false
}

fn finalized_identity(
    listing: &Listing,
    parsed: ParsedProduct,
    rule: Option<CategoryRule>,
) -> ProductIdentity {
    let title = listing.title.as_str();
    let lower_title = normalize::lower(title);
    let product_type = if parsed.product_type.is_empty() {
        "other".to_string()
    } else {
        parsed.product_type.clone()
    };
    let specs = parsed.specs.clone();
    let mut identity = ProductIdentity {
        category: product_type.clone(),
        product_type: product_type.clone(),
        category_id: listing.category_id,
        olx_category: listing
            .category_id
            .and_then(crate::categories::by_id)
            .map(|category| category.path.clone()),
        brand: parsed.brand.clone(),
        series: parsed.series.clone(),
        model: parsed.model.clone(),
        family: parsed.series.clone(),
        generation: parsed.generation.clone(),
        variant: parsed.variant.clone(),
        specs: specs.clone(),
        storage_gb: specs.storage_gb,
        ram_gb: specs.ram_gb,
        cpu: specs.cpu.clone(),
        gpu: specs.gpu.clone(),
        format: if product_type == "gpu" {
            parsed.format.clone().or_else(|| specs.form_factor.clone())
        } else {
            None
        },
        board_vendor: parsed.board_vendor.clone(),
        condition: parsed
            .condition
            .clone()
            .or_else(|| normalize::condition_of(title, &listing.attributes, &listing.description)),
        bundle_type: if parsed.bundle_type.trim().is_empty() {
            if is_accessory_type(&product_type) {
                "part".into()
            } else if lower_title.contains("комплект") || lower_title.contains("набор ")
            {
                "kit".into()
            } else {
                "single".into()
            }
        } else if parsed.bundle_type == "single"
            && (lower_title.contains("полный комплект") || lower_title.contains("набор "))
            && !is_accessory_type(&product_type)
        {
            "kit".into()
        } else {
            parsed.bundle_type.clone()
        },
        identity_confidence: 0,
        missing_specs: Vec::new(),
        conflicts: parsed.conflicts.clone(),
        model_key: None,
        base_model_key: None,
        display_name: parsed
            .display_name
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| title.trim().to_string()),
        exclusion: parsed.exclusion.clone(),
        multiple_models: parsed.multiple_models,
        recognition_version: RECOGNITION_VERSION,
    };
    if is_accessory_type(&product_type) && identity.bundle_type == "single" {
        identity.bundle_type = "part".into();
    }

    let requirements = registry::requirements_for_type(&product_type);
    let mut missing: Vec<String> = parsed.missing_specs.clone();
    for requirement in requirements {
        if !has_required(requirement, &parsed, &specs, &product_type) {
            missing.push((*requirement).to_string());
        }
    }
    // A category-specific rule can add requirements that the global type
    // table does not know (for example graphic tablets or consumables).
    if let Some(rule) = rule
        && rule.product_type == product_type
    {
        for requirement in rule.required_specs {
            if !has_required(requirement, &parsed, &specs, &product_type) {
                missing.push((*requirement).to_string());
            }
        }
    }
    if identity.brand.is_none() && parsed.model.is_none() {
        missing.push("model".into());
    }
    missing.sort();
    missing.dedup();
    identity.missing_specs = missing.clone();

    let storage_related = parsed
        .conflicts
        .iter()
        .any(|conflict| conflict == "storage_conflict")
        || parsed
            .conflicts
            .iter()
            .any(|conflict| conflict == "ambiguous_storage");
    if identity.exclusion.is_none() && storage_related {
        identity.exclusion = Some(
            if parsed
                .conflicts
                .iter()
                .any(|conflict| conflict == "storage_conflict")
            {
                "storage_conflict".into()
            } else {
                "ambiguous_storage".into()
            },
        );
    }
    if identity.exclusion.is_none() && !missing.is_empty() {
        let storage_like = missing
            .iter()
            .any(|item| item == "storage" || item == "vram");
        let model_missing = missing.iter().any(|item| item == "model");
        let has_other = missing
            .iter()
            .any(|item| item != "storage" && item != "vram");
        identity.exclusion = Some(if model_missing {
            "missing_model".into()
        } else if storage_like
            && (!has_other
                || matches!(
                    product_type.as_str(),
                    "smartphone" | "tablet" | "ebook" | "laptop" | "gpu"
                ))
        {
            "unknown_storage".into()
        } else {
            "missing_specs".into()
        });
    }
    if matches!(
        product_type.as_str(),
        "sim_tariff" | "game_account" | "non_comparable"
    ) {
        identity.exclusion = Some("non_comparable".into());
    }

    let (base, model) = build_keys(&identity);
    identity.base_model_key = base;
    identity.model_key = model;

    if identity.exclusion.is_none() && has_multiple_models(title, &identity) {
        identity.multiple_models = true;
        identity.exclusion = Some("multiple_models".into());
    }
    if identity.exclusion.is_none() && listing.market_eligible == Some(false) {
        identity.exclusion = Some("legacy_ineligible".into());
    }
    if identity.exclusion.is_none()
        && let Some(reason) =
            crate::listing::market_candidate_exclusion(title, &listing.description)
        && !(is_accessory_type(&product_type) && reason == "accessory_or_parts")
    {
        identity.exclusion = Some(reason.into());
    }
    if identity.display_name.trim().is_empty() {
        identity.display_name = "Товар".into();
    }

    let mut confidence: i32 = parsed.confidence.unwrap_or(90) as i32;
    if missing.is_empty() {
        confidence += 5;
    } else {
        confidence -= 12 * missing.len() as i32;
    }
    if identity.model_key.is_none() {
        confidence -= 35;
    }
    if identity.exclusion.is_some() {
        confidence -= 15;
    }
    if identity.conflicts.iter().any(|c| c.contains("conflict")) {
        confidence -= 10;
    }
    identity.identity_confidence = confidence.clamp(0, 100) as u8;
    identity
}

/// Recognizes a listing into a normalized, typed product identity.
pub fn recognize(listing: &Listing) -> ProductIdentity {
    let rule = rule_for_category(listing.category_id);
    let hint = registry::title_hint(&listing.title);
    let (product_type, original_rule) = resolve_product_type(rule, hint);
    let brand_fallback = attributes::brand_from_title(&listing.title, &listing.attributes);
    let mut parsed = dispatch(listing, &product_type).unwrap_or_else(|| {
        let mut fallback = ParsedProduct::new(&product_type);
        fallback.brand = brand_fallback.clone();
        fallback.display_name = Some(listing.title.trim().to_string());
        fallback
    });
    if parsed.product_type.trim().is_empty() {
        parsed.product_type = product_type.clone();
    }
    // Component bucket resolves its concrete type in components::parse.
    let concrete_rule = if parsed.product_type != product_type {
        rule_for_category(registry::default_category_id(&parsed.product_type))
    } else {
        original_rule
    };
    if parsed.brand.is_none() {
        parsed.brand = brand_fallback;
    }
    if parsed.display_name.is_none() {
        parsed.display_name = Some(listing.title.trim().to_string());
    }
    finalized_identity(listing, parsed, concrete_rule)
}

/// Extraction of named attributes used by integration tests and diagnostics.
pub fn product_type_of(listing: &Listing) -> String {
    recognize(listing).product_type
}

pub fn all_category_rules() -> Vec<CategoryRule> {
    registry::all_rules()
}
