//! Normalized product identity shared by every electronics category.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const RECOGNITION_VERSION: u32 = 1;

/// Typed characteristics. Equipment-specific values never share a field:
/// refrigerator volume is not phone storage, and monitor diagonal is not a
/// video-card memory size.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ProductSpecs {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_gb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ram_gb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_gb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_inches: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_hz: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form_factor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_mhz: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wattage_w: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_kg: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_l: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_w: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub btu: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_m2: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inverter: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens_mount: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focal_length_mm: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aperture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connectivity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub socket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charging_w: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compatibility: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, String>,
}

impl ProductSpecs {
    pub fn key_parts(&self, product_type: &str) -> Vec<(String, String)> {
        let mut parts = Vec::new();
        let mut push = |key: &str, value: Option<String>| {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                parts.push((key.to_string(), value));
            }
        };
        let gb = |value: Option<u32>| value.map(|number| number.to_string());
        match product_type {
            "gpu" => {
                push("format", self.form_factor.clone());
                push("storage", gb(self.vram_gb.or(self.storage_gb)));
            }
            "laptop" | "desktop_pc" | "server" => {
                push("cpu", self.cpu.clone());
                push("gpu", self.gpu.clone());
                push("ram", gb(self.ram_gb));
                push("storage", gb(self.storage_gb));
                if product_type == "laptop" {
                    push("display", self.display_inches.map(format_inches));
                }
            }
            "smartphone" => {
                push("storage", gb(self.storage_gb));
            }
            "tablet" | "ebook" => {
                push("storage", gb(self.storage_gb));
                push("conn", self.connectivity.clone());
            }
            "smartwatch" => {
                push("size", self.display_inches.map(format_inches));
                push("conn", self.connectivity.clone());
            }
            "console" => {
                push("storage", gb(self.storage_gb));
                push("media", self.media_type.clone());
                push("revision", self.revision.clone());
            }
            "monitor" | "tv" => {
                push("display", self.display_inches.map(format_inches));
                push("resolution", self.resolution.clone());
                push("hz", self.refresh_hz.map(|hz| hz.to_string()));
                push("panel", self.panel.clone());
            }
            "projector" => {
                push("resolution", self.resolution.clone());
                push("hz", self.refresh_hz.map(|hz| hz.to_string()));
            }
            "refrigerator" => {
                push("volume", gb(self.volume_l));
            }
            "washing_machine" | "dishwasher" => {
                push("load", self.load_kg.map(format_decimal));
            }
            "air_conditioner" => {
                push("btu", self.btu.map(|value| value.to_string()));
                push("area", self.area_m2.map(|value| value.to_string()));
                push("inverter", self.inverter.map(|value| value.to_string()));
            }
            "heater" | "fan" | "kettle" | "microwave" | "iron" | "hair_dryer"
            | "vacuum_cleaner" => {
                push("power", self.power_w.map(|value| value.to_string()));
            }
            "cpu" => {
                push("socket", self.socket.clone());
                push("cores", self.extra.get("cores").cloned());
            }
            "ram" => {
                push("type", self.memory_type.clone());
                push("capacity", gb(self.storage_gb.or(self.ram_gb)));
                push("modules", self.modules.map(|value| value.to_string()));
                push(
                    "frequency",
                    self.frequency_mhz.map(|value| value.to_string()),
                );
                push("form", self.form_factor.clone());
            }
            "ssd" | "hdd" | "external_storage" | "storage" => {
                push("type", self.storage_type.clone());
                push("capacity", gb(self.storage_gb));
                push("interface", self.interface.clone());
                push("form", self.form_factor.clone());
            }
            "motherboard" => {
                push("socket", self.socket.clone());
                push("memory", self.memory_type.clone());
                push("form", self.form_factor.clone());
                push("revision", self.revision.clone());
            }
            "psu" => {
                push("power", self.wattage_w.map(|value| value.to_string()));
            }
            "lens" => {
                push("mount", self.lens_mount.clone());
                push("focal", self.focal_length_mm.clone());
                push("aperture", self.aperture.clone());
            }
            "camera" => {
                push("mount", self.lens_mount.clone());
            }
            "game" => {
                push("platform", self.platform.clone());
                push("edition", self.revision.clone());
            }
            _ => {
                if let Some(storage) = self.storage_gb {
                    push("storage", Some(storage.to_string()));
                }
            }
        }
        for (key, value) in &self.extra {
            if !parts.iter().any(|(existing, _)| existing == key) && !value.is_empty() {
                parts.push((key.clone(), value.clone()));
            }
        }
        parts.sort_by(|left, right| left.0.cmp(&right.0));
        parts
    }
}

pub fn format_inches(value: f32) -> String {
    if (value.fract()).abs() < 0.05 {
        format!("{}", value.round() as i32)
    } else {
        format!("{value:.1}").replace('.', "_")
    }
}

pub fn format_decimal(value: f32) -> String {
    if (value.fract()).abs() < 0.05 {
        format!("{}", value.round() as i32)
    } else {
        format!("{value:.1}").replace('.', "_")
    }
}

/// Intermediate result produced by a category parser before common key
/// construction, exclusions and confidence scoring.
#[derive(Debug, Clone, Default)]
pub struct ParsedProduct {
    pub product_type: String,
    pub brand: Option<String>,
    pub series: Option<String>,
    pub model: Option<String>,
    pub generation: Option<String>,
    pub variant: String,
    pub specs: ProductSpecs,
    pub condition: Option<String>,
    pub bundle_type: String,
    pub format: Option<String>,
    pub board_vendor: Option<String>,
    pub display_name: Option<String>,
    pub confidence: Option<u8>,
    pub exclusion: Option<String>,
    pub missing_specs: Vec<String>,
    pub conflicts: Vec<String>,
    pub multiple_models: bool,
}

impl ParsedProduct {
    pub fn new(product_type: &str) -> Self {
        Self {
            product_type: product_type.to_string(),
            variant: "base".into(),
            bundle_type: "single".into(),
            ..Default::default()
        }
    }

    pub fn series(mut self, series: impl Into<String>) -> Self {
        self.series = Some(series.into());
        self
    }

    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    pub fn generation(mut self, generation: impl Into<String>) -> Self {
        self.generation = Some(generation.into());
        self
    }

    pub fn variant(mut self, variant: impl Into<String>) -> Self {
        self.variant = variant.into();
        self
    }

    pub fn brand(mut self, brand: impl Into<String>) -> Self {
        self.brand = Some(brand.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductIdentity {
    /// Resolved actual product type; kept under the historical `category`
    /// name for SQLite index compatibility.
    pub category: String,
    #[serde(default)]
    pub product_type: String,
    #[serde(default)]
    pub category_id: Option<i64>,
    #[serde(default)]
    pub olx_category: Option<String>,
    pub brand: Option<String>,
    #[serde(default)]
    pub series: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// Historical alias of `series`, asserted by existing market code.
    pub family: Option<String>,
    pub generation: Option<String>,
    pub variant: String,
    #[serde(default)]
    pub specs: ProductSpecs,
    pub storage_gb: Option<u32>,
    pub ram_gb: Option<u32>,
    pub cpu: Option<String>,
    #[serde(default)]
    pub gpu: Option<String>,
    /// GPU form factor: desktop, mobile, external or prebuilt.
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub board_vendor: Option<String>,
    pub condition: Option<String>,
    #[serde(default)]
    pub bundle_type: String,
    #[serde(default)]
    pub identity_confidence: u8,
    #[serde(default)]
    pub missing_specs: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    pub model_key: Option<String>,
    pub base_model_key: Option<String>,
    pub display_name: String,
    pub exclusion: Option<String>,
    #[serde(default)]
    pub multiple_models: bool,
    #[serde(default)]
    pub recognition_version: u32,
}

impl Default for ProductIdentity {
    fn default() -> Self {
        Self {
            category: "other".into(),
            product_type: "other".into(),
            category_id: None,
            olx_category: None,
            brand: None,
            series: None,
            model: None,
            family: None,
            generation: None,
            variant: "base".into(),
            specs: ProductSpecs::default(),
            storage_gb: None,
            ram_gb: None,
            cpu: None,
            gpu: None,
            format: None,
            board_vendor: None,
            condition: None,
            bundle_type: "single".into(),
            identity_confidence: 0,
            missing_specs: Vec::new(),
            conflicts: Vec::new(),
            model_key: None,
            base_model_key: None,
            display_name: String::new(),
            exclusion: None,
            multiple_models: false,
            recognition_version: RECOGNITION_VERSION,
        }
    }
}

impl ProductIdentity {
    pub fn comparable(&self) -> bool {
        self.exclusion.is_none() && self.model_key.is_some()
    }

    pub fn display_label(&self) -> String {
        let mut parts = Vec::new();
        match self.product_type.as_str() {
            "gpu" => {
                if let Some(vendor) = &self.board_vendor {
                    parts.push(vendor.clone());
                }
                parts.push(self.display_name.clone());
                if let Some(vram) = self.specs.vram_gb.or(self.storage_gb) {
                    parts.push(format!("{vram} ГБ"));
                }
                if let Some(format) = &self.format {
                    match format.as_str() {
                        "mobile" => parts.push("для ноутбука".into()),
                        "external" => parts.push("внешняя".into()),
                        "prebuilt" => parts.push("в составе ПК".into()),
                        _ => {}
                    }
                }
            }
            "laptop" => {
                parts.push(self.display_name.clone());
                if let Some(cpu) = &self.cpu {
                    parts.push(cpu.to_uppercase());
                }
                if let Some(gpu) = &self.gpu {
                    parts.push(gpu.to_uppercase());
                }
                if let (Some(ram), Some(storage)) = (self.ram_gb, self.storage_gb) {
                    parts.push(format!("{ram}/{storage} ГБ"));
                } else if let Some(storage) = self.storage_gb {
                    parts.push(format!("{storage} ГБ"));
                }
            }
            "smartphone" | "tablet" | "ebook" | "console" => {
                parts.push(self.display_name.clone());
                if self.variant != "base" {
                    let label = self.variant.replace('_', " ").to_uppercase();
                    if !self
                        .display_name
                        .to_lowercase()
                        .contains(&label.to_lowercase())
                    {
                        parts.push(label);
                    }
                }
                if let Some(storage) = self.storage_gb {
                    parts.push(format!("{storage} ГБ"));
                }
                if let Some(connectivity) = &self.specs.connectivity {
                    match connectivity.as_str() {
                        "wifi" => parts.push("Wi-Fi".into()),
                        "cellular" => parts.push("Cellular".into()),
                        other => parts.push(other.to_uppercase()),
                    }
                }
            }
            _ => {
                parts.push(self.display_name.clone());
                if let Some(storage) = self.storage_gb
                    && !matches!(
                        self.product_type.as_str(),
                        "monitor" | "tv" | "projector" | "ram" | "refrigerator"
                    )
                {
                    parts.push(format!("{storage} ГБ"));
                }
                if let Some(display) = self.specs.display_inches
                    && matches!(self.product_type.as_str(), "monitor" | "tv")
                {
                    parts.push(format!("{display}\""));
                }
                if let Some(volume) = self.specs.volume_l {
                    parts.push(format!("{volume} л"));
                }
                if let Some(load) = self.specs.load_kg {
                    parts.push(format!("{load} кг"));
                }
            }
        }
        if let Some(condition) = &self.condition {
            parts.push(match condition.as_str() {
                "new" => "Новый".into(),
                "used" => "Б/у".into(),
                other => other.to_string(),
            });
        }
        parts.join(" · ")
    }

    /// Search phrase for an independent OLX market refresh.
    pub fn search_query(&self) -> String {
        self.display_name.clone()
    }
}
