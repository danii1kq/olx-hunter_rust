//! Typed application configuration loaded from TOML.

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MODEL: &str = "hy4-flash";
const RETIRED_MODEL: &str = "muse-ember-1.1-free";

/// Legacy TOML, old clients and resumed runs can still send the former pair.
/// Preserve explicit custom choices, including a distinct fallback.
pub(crate) fn model_names<'a>(
    primary: &'a str,
    fallback: Option<&'a str>,
) -> (&'a str, Option<&'a str>) {
    let primary = match primary.trim() {
        RETIRED_MODEL => DEFAULT_MODEL,
        name => name,
    };
    let fallback = fallback.map(str::trim).filter(|&name| {
        !name.is_empty() && name != RETIRED_MODEL && !(primary == DEFAULT_MODEL && name == primary)
    });
    (primary, fallback)
}

/// Settings for the language model analysis stage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiConfig {
    #[serde(default = "default_model")]
    pub model: String,
    /// Used once when the primary model fails; `None` disables fallback.
    #[serde(default)]
    pub fallback_model: Option<String>,
    /// Analysis budget per run; `0` means unlimited.
    #[serde(default = "default_max_per_run")]
    pub max_per_run: u32,
    /// Analysis budget per UTC day; `0` means unlimited.
    #[serde(default = "default_max_per_day")]
    pub max_per_day: u32,
    #[serde(default = "default_workers")]
    pub workers: u32,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            model: default_model(),
            fallback_model: None,
            max_per_run: default_max_per_run(),
            max_per_day: default_max_per_day(),
            workers: default_workers(),
        }
    }
}

impl AiConfig {
    /// Checks the same bounds that the original Python profile enforced.
    pub fn validate(&self) -> Result<(), String> {
        if self.model.trim().is_empty() {
            return Err("ai.model не должен быть пустым".into());
        }
        if let Some(fallback) = &self.fallback_model
            && !fallback.trim().is_empty()
            && fallback.trim() == self.model.trim()
        {
            return Err("ai.fallback_model должен отличаться от ai.model".into());
        }
        if self.max_per_run > 100 {
            return Err("ai.max_per_run должен быть от 0 до 100 (0 - без лимита)".into());
        }
        if self.max_per_day > 1000 {
            return Err("ai.max_per_day должен быть от 0 до 1000 (0 - без лимита)".into());
        }
        if !(1..=16).contains(&self.workers) {
            return Err("ai.workers должен быть от 1 до 16".into());
        }
        Ok(())
    }
}

fn default_model() -> String {
    DEFAULT_MODEL.into()
}
fn default_max_per_run() -> u32 {
    20
}
fn default_max_per_day() -> u32 {
    50
}
fn default_workers() -> u32 {
    8
}

/// Top-level search mode. Goods mode keeps the existing electronics/items
/// pipeline; pet adoption mode has its own independent one-off search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    #[default]
    Goods,
    PetAdoption,
}

impl SearchMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Goods => "goods",
            Self::PetAdoption => "pet_adoption",
        }
    }
}

/// One search profile: what to look for and how much crawling is allowed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub query: String,
    pub city: String,
    /// Optional OLX city id; pets use 1 for Almaty even when the visible
    /// listing location is spelled differently.
    #[serde(default)]
    pub city_id: Option<i64>,
    /// Search mode (`goods` or `pet_adoption`). Existing profiles default to
    /// goods when the field is absent.
    #[serde(default)]
    pub mode: SearchMode,
    /// Optional upper price bound in tenge; `None` means no limit.
    #[serde(default)]
    pub max_price_kzt: Option<i64>,
    /// Optional lower price bound in tenge; `None` means no limit.
    #[serde(default)]
    pub min_price_kzt: Option<i64>,
    #[serde(default = "default_max_age_hours")]
    pub max_age_hours: u32,
    #[serde(default = "default_min_score")]
    pub min_score: u8,
    #[serde(default)]
    pub desired: Vec<String>,
    #[serde(default)]
    pub red_flags: Vec<String>,
    /// Keywords that must appear in the title or description.
    #[serde(default)]
    pub required_keywords: Vec<String>,
    /// Keywords that exclude a listing before any model call.
    #[serde(default)]
    pub excluded_keywords: Vec<String>,
    /// Condition filter: `new`, `used` or `None` for any.
    #[serde(default)]
    pub condition: Option<String>,
    #[serde(default)]
    pub reference_price_kzt: Option<i64>,
    /// OLX category id to search in (see the category picker); `None`
    /// searches across all categories.
    #[serde(default)]
    pub category_id: Option<i64>,
    #[serde(default = "default_request_delay")]
    pub request_delay_seconds: f64,
    #[serde(default = "default_max_pages")]
    pub max_pages: u32,
    #[serde(default = "default_max_navigations")]
    pub max_navigations: u32,
    #[serde(default = "default_watch_interval")]
    pub watch_interval_seconds: u64,
    #[serde(default)]
    pub ai: AiConfig,
}

fn default_max_age_hours() -> u32 {
    72
}
fn default_min_score() -> u8 {
    8
}
fn default_request_delay() -> f64 {
    0.2
}
fn default_max_pages() -> u32 {
    50
}
fn default_max_navigations() -> u32 {
    500
}
fn default_watch_interval() -> u64 {
    120
}

impl Config {
    /// Validates every field and trims free-form text.
    pub fn validate(&mut self) -> Result<(), String> {
        self.query = self.query.trim().to_string();
        self.city = self.city.trim().to_string();
        if self.query.is_empty() || self.query.chars().count() > 120 {
            return Err("query должен быть от 1 до 120 символов".into());
        }
        if self.city.is_empty() || self.city.chars().count() > 120 {
            return Err("city должен быть от 1 до 120 символов".into());
        }
        if let Some(max_price) = self.max_price_kzt
            && max_price <= 0
        {
            return Err("max_price_kzt должен быть положительным".into());
        }
        if let Some(min_price) = self.min_price_kzt
            && min_price <= 0
        {
            return Err("min_price_kzt должен быть положительным".into());
        }
        if let (Some(min_price), Some(max_price)) = (self.min_price_kzt, self.max_price_kzt)
            && min_price > max_price
        {
            return Err("min_price_kzt не должен превышать max_price_kzt".into());
        }
        if !(1..=168).contains(&self.max_age_hours) {
            return Err("max_age_hours должен быть от 1 до 168".into());
        }
        if !(1..=10).contains(&self.min_score) {
            return Err("min_score должен быть от 1 до 10".into());
        }
        if self.desired.len() > 20 {
            return Err("desired: не более 20 пунктов".into());
        }
        if self.red_flags.len() > 20 {
            return Err("red_flags: не более 20 пунктов".into());
        }
        if self.required_keywords.len() > 20 || self.excluded_keywords.len() > 20 {
            return Err("required_keywords/excluded_keywords: не более 20 пунктов".into());
        }
        if let Some(condition) = &self.condition
            && !matches!(condition.trim(), "new" | "used" | "")
        {
            return Err("condition должен быть new, used или пустым".into());
        }
        if let Some(condition) = &self.condition
            && condition.trim().is_empty()
        {
            self.condition = None;
        }
        if let Some(reference) = self.reference_price_kzt
            && reference <= 0
        {
            return Err("reference_price_kzt должен быть положительным".into());
        }
        if let Some(category_id) = self.category_id
            && category_id <= 0
        {
            return Err("category_id должен быть положительным".into());
        }
        if let Some(city_id) = self.city_id
            && city_id <= 0
        {
            return Err("city_id должен быть положительным".into());
        }
        if !(0.0..=10.0).contains(&self.request_delay_seconds) {
            return Err("request_delay_seconds должен быть от 0 до 10".into());
        }
        if !(1..=100).contains(&self.max_pages) {
            return Err("max_pages должен быть от 1 до 100".into());
        }
        if !(1..=500).contains(&self.max_navigations) {
            return Err("max_navigations должен быть от 1 до 500".into());
        }
        if !(15..=3600).contains(&self.watch_interval_seconds) {
            return Err("watch_interval_seconds должен быть от 15 до 3600".into());
        }
        let (model, fallback) = model_names(&self.ai.model, self.ai.fallback_model.as_deref());
        if model != self.ai.model || fallback != self.ai.fallback_model.as_deref() {
            (self.ai.model, self.ai.fallback_model) = (model.into(), fallback.map(String::from));
        }
        self.ai.validate()
    }

    /// Parses and validates a TOML document.
    pub fn from_toml(text: &str) -> Result<Self, String> {
        let mut config: Config = toml::from_str(text).map_err(|error| error.to_string())?;
        config.validate()?;
        Ok(config)
    }

    /// Reads and validates `path`.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Self::from_toml(&text)
    }

    /// Serializes the profile as compact JSON for the `runs.profile` column.
    pub fn to_profile_json(&self) -> String {
        serde_json::to_string(self).expect("configuration is always serializable")
    }

    /// Parses a stored profile back into a configuration.
    pub fn from_profile_json(text: &str) -> Result<Self, String> {
        let mut config: Config = serde_json::from_str(text).map_err(|error| error.to_string())?;
        config.validate()?;
        Ok(config)
    }

    /// Profile for an independent market observation query: no user budget,
    /// no user keyword filters and at most three OLX pages.
    pub fn market_search(query: &str, city: &str) -> Self {
        Self::market_search_for(query, city, None)
    }

    /// Profile for an independent market observation query including the
    /// resolved OLX category so the background search stays inside the right
    /// category branch. Page limit is configurable on the server.
    pub fn market_search_for(query: &str, city: &str, category_id: Option<i64>) -> Self {
        let mut config = Config::from_toml("query = \"market\"\ncity = \"market\"\n")
            .expect("minimal market profile is valid");
        config.query = query.to_string();
        config.city = city.to_string();
        config.max_price_kzt = None;
        config.min_price_kzt = None;
        config.max_age_hours = 720;
        config.min_score = 1;
        config.desired.clear();
        config.red_flags.clear();
        config.required_keywords.clear();
        config.excluded_keywords.clear();
        config.condition = None;
        config.reference_price_kzt = None;
        config.category_id = category_id.filter(|id| *id > 0);
        config.city_id = None;
        config.mode = SearchMode::Goods;
        config.request_delay_seconds = 0.3;
        let pages = crate::market::refresh_pages_limit();
        config.max_pages = pages;
        config.max_navigations = pages;
        config.watch_interval_seconds = 120;
        config
    }

    /// Category-only OLX collection profile for one pet-adoption source:
    /// Almaty city id 1, at most four pages, no user price/keyword filters.
    pub fn pet_category_search(category_id: i64, category_name: &str) -> Self {
        let mut config = Config::from_toml("query = \"pets\"\ncity = \"Алматы\"\n")
            .expect("minimal pet profile is valid");
        config.query = category_name.to_string();
        config.city = "Алматы".into();
        config.city_id = Some(1);
        config.mode = SearchMode::PetAdoption;
        config.max_price_kzt = None;
        config.min_price_kzt = None;
        config.max_age_hours = 168;
        config.min_score = 1;
        config.desired.clear();
        config.red_flags.clear();
        config.required_keywords.clear();
        config.excluded_keywords.clear();
        config.condition = None;
        config.reference_price_kzt = None;
        config.category_id = Some(category_id);
        config.request_delay_seconds = 0.2;
        config.max_pages = crate::pet::PET_PAGE_LIMIT;
        config.max_navigations = crate::pet::PET_PAGE_LIMIT;
        config.watch_interval_seconds = 120;
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
        query = "ThinkPad T14"
        city = "Алматы"
        max_price_kzt = 200000
    "#;

    #[test]
    fn defaults_fill_optional_fields() {
        let config = Config::from_toml(MINIMAL).unwrap();
        assert_eq!(config.max_age_hours, 72);
        assert_eq!(config.min_score, 8);
        assert_eq!(config.max_pages, 50);
        assert_eq!(config.ai.model, "hy4-flash");
        assert_eq!(config.ai.fallback_model, None);
        assert_eq!(config.ai.workers, 8);
    }

    #[test]
    fn retired_model_is_replaced_without_reenabling_fallback() {
        let old =
            format!("{MINIMAL}\n[ai]\nmodel=' muse-ember-1.1-free '\nfallback_model='hy4-flash'\n");
        let config = Config::from_toml(&old).unwrap();
        assert_eq!(config.ai, AiConfig::default());
        let toml = toml::to_string(&config).unwrap();
        assert!(!toml.contains("fallback_model"));
        assert_eq!(Config::from_toml(&toml).unwrap().ai.fallback_model, None);
        let archived = config
            .to_profile_json()
            .replace(DEFAULT_MODEL, RETIRED_MODEL);
        assert_eq!(Config::from_profile_json(&archived).unwrap(), config);
        assert_eq!(
            model_names(RETIRED_MODEL, Some(" second ")),
            (DEFAULT_MODEL, Some("second"))
        );
        assert_eq!(
            model_names(" custom ", Some(RETIRED_MODEL)),
            ("custom", None)
        );
        assert_eq!(
            model_names("custom", Some(DEFAULT_MODEL)),
            ("custom", Some(DEFAULT_MODEL))
        );
        assert!(
            Config::from_toml(&format!("{MINIMAL}\n[ai]\nmodel='a'\nfallback_model='a'")).is_err()
        );
    }

    #[test]
    fn zero_limits_mean_unlimited_and_round_trip() {
        let text = format!("{MINIMAL}\n[ai]\nmax_per_run = 0\nmax_per_day = 0\n");
        let config = Config::from_toml(&text).unwrap();
        assert_eq!(config.ai.max_per_run, 0);
        assert_eq!(config.ai.max_per_day, 0);
        assert_eq!(
            Config::from_profile_json(&config.to_profile_json()).unwrap(),
            config
        );
        let over = format!("{MINIMAL}\n[ai]\nmax_per_run = 101\n");
        assert!(Config::from_toml(&over).is_err());
    }

    #[test]
    fn category_id_round_trips_and_is_validated() {
        let text = format!("{MINIMAL}\ncategory_id = 85\n");
        let config = Config::from_toml(&text).unwrap();
        assert_eq!(config.category_id, Some(85));
        assert_eq!(
            Config::from_profile_json(&config.to_profile_json()).unwrap(),
            config
        );
        assert_eq!(Config::from_toml(MINIMAL).unwrap().category_id, None);
        let bad = format!("{MINIMAL}\ncategory_id = 0\n");
        assert!(Config::from_toml(&bad).is_err());
    }

    #[test]
    fn price_bounds_are_optional_and_ordered() {
        let both_missing = Config::from_toml("query = \"X\"\ncity = \"Y\"\n").unwrap();
        assert_eq!(both_missing.max_price_kzt, None);
        assert_eq!(both_missing.min_price_kzt, None);
        let range = format!("{MINIMAL}\nmin_price_kzt = 50000\n");
        let config = Config::from_toml(&range).unwrap();
        assert_eq!(config.min_price_kzt, Some(50_000));
        assert_eq!(config.max_price_kzt, Some(200_000));
        assert_eq!(
            Config::from_profile_json(&config.to_profile_json()).unwrap(),
            config
        );
        let inverted = format!("{MINIMAL}\nmin_price_kzt = 300000\n");
        assert!(Config::from_toml(&inverted).is_err());
    }

    #[test]
    fn rejects_unknown_fields() {
        let text = format!("{MINIMAL}\nsurprise = 1\n");
        assert!(Config::from_toml(&text).is_err());
    }

    #[test]
    fn rejects_out_of_range_values() {
        let text = format!("{MINIMAL}\nmin_score = 11\n");
        assert!(Config::from_toml(&text).is_err());
        let text = format!("{MINIMAL}\nmax_price_kzt = 0\n");
        assert!(Config::from_toml(&text).is_err());
    }

    #[test]
    fn profile_json_round_trips() {
        let config = Config::from_toml(MINIMAL).unwrap();
        let restored = Config::from_profile_json(&config.to_profile_json()).unwrap();
        assert_eq!(config, restored);
    }

    #[test]
    fn pet_category_config_uses_almaty_city_id_and_four_pages() {
        let config = Config::pet_category_search(256, "Животные даром");
        assert_eq!(config.city_id, Some(1));
        assert_eq!(config.city, "Алматы");
        assert_eq!(config.mode, SearchMode::PetAdoption);
        assert_eq!(config.category_id, Some(256));
        assert_eq!(config.max_pages, crate::pet::PET_PAGE_LIMIT);
        assert_eq!(config.max_navigations, crate::pet::PET_PAGE_LIMIT);
        assert!(crate::categories::is_generic_query(&config.query, 256));
        config.clone().validate().unwrap();
        assert_eq!(Config::from_toml(MINIMAL).unwrap().mode, SearchMode::Goods);
        assert_eq!(Config::from_toml(MINIMAL).unwrap().city_id, None);
    }
}
