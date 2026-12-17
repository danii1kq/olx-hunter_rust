//! Exact-match and similarity rules between two product identities.

use super::identity::ProductIdentity;

fn optional_equal(left: &Option<String>, right: &Option<String>) -> bool {
    left == right
}

fn u32_equal(left: Option<u32>, right: Option<u32>) -> bool {
    left == right
}

fn f32_equal(left: Option<f32>, right: Option<f32>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => (a - b).abs() < 0.05,
        (None, None) => true,
        _ => false,
    }
}

/// Compares a candidate with the target for exact-sample inclusion.
/// Returns the exclusion reason when the candidate must not shape the median.
pub fn exact_match(
    target: &ProductIdentity,
    candidate: &ProductIdentity,
) -> Result<(), &'static str> {
    if target.product_type != candidate.product_type {
        return Err("type_mismatch");
    }
    if target.base_model_key != candidate.base_model_key {
        return Err("model_mismatch");
    }
    // Condition is mandatory for a reliable sample: new and used goods are
    // never mixed and an unknown state cannot be verified.
    if target.condition.is_none() || candidate.condition.is_none() {
        return Err("unknown_condition");
    }
    if target.condition != candidate.condition {
        return Err("condition_mismatch");
    }
    if target.variant != candidate.variant {
        return Err("variant_mismatch");
    }
    if target.bundle_type != candidate.bundle_type {
        return Err("bundle_mismatch");
    }
    let t = &target.specs;
    let c = &candidate.specs;
    match target.product_type.as_str() {
        "gpu" => {
            if target.format != candidate.format {
                return Err("format_mismatch");
            }
            if t.vram_gb.or(t.storage_gb) != c.vram_gb.or(c.storage_gb) {
                return Err("storage_mismatch");
            }
        }
        "smartphone" | "tablet" | "ebook" => {
            if t.storage_gb != c.storage_gb {
                return Err("storage_mismatch");
            }
            if matches!(target.product_type.as_str(), "tablet" | "ebook")
                && t.connectivity != c.connectivity
            {
                return Err("connectivity_mismatch");
            }
            if t.ram_gb.is_some() && c.ram_gb.is_some() && t.ram_gb != c.ram_gb {
                return Err("ram_mismatch");
            }
        }
        "laptop" => {
            if t.cpu != c.cpu {
                return Err("cpu_mismatch");
            }
            if t.gpu != c.gpu {
                return Err("gpu_mismatch");
            }
            if t.ram_gb != c.ram_gb {
                return Err("ram_mismatch");
            }
            if t.storage_gb != c.storage_gb {
                return Err("storage_mismatch");
            }
            if !f32_equal(t.display_inches, c.display_inches) {
                return Err("display_mismatch");
            }
        }
        "desktop_pc" | "server" => {
            if t.cpu != c.cpu {
                return Err("cpu_mismatch");
            }
            if t.gpu != c.gpu {
                return Err("gpu_mismatch");
            }
            if t.ram_gb != c.ram_gb {
                return Err("ram_mismatch");
            }
            if t.storage_gb != c.storage_gb {
                return Err("storage_mismatch");
            }
            if t.storage_type != c.storage_type || t.kit != c.kit {
                return Err("kit_mismatch");
            }
        }
        "monitor" | "tv" => {
            if !f32_equal(t.display_inches, c.display_inches) {
                return Err("display_mismatch");
            }
            if t.resolution != c.resolution {
                return Err("resolution_mismatch");
            }
            if t.refresh_hz != c.refresh_hz {
                return Err("refresh_mismatch");
            }
            if t.panel != c.panel {
                return Err("panel_mismatch");
            }
        }
        "projector" => {
            if t.resolution != c.resolution {
                return Err("resolution_mismatch");
            }
            if t.refresh_hz != c.refresh_hz {
                return Err("refresh_mismatch");
            }
        }
        "console" => {
            if t.storage_gb != c.storage_gb {
                return Err("storage_mismatch");
            }
            if t.media_type != c.media_type {
                return Err("media_mismatch");
            }
            if t.revision != c.revision {
                return Err("revision_mismatch");
            }
        }
        "game" => {
            if t.platform != c.platform {
                return Err("platform_mismatch");
            }
            if t.revision != c.revision {
                return Err("edition_mismatch");
            }
        }
        "refrigerator" => {
            if t.volume_l != c.volume_l {
                return Err("volume_mismatch");
            }
        }
        "washing_machine" | "dishwasher" => {
            if t.load_kg.is_some() != c.load_kg.is_some()
                || (t.load_kg.is_some()
                    && ((t.load_kg.unwrap_or(0.0) - c.load_kg.unwrap_or(0.0)).abs() >= 0.05))
            {
                return Err("load_mismatch");
            }
        }
        "air_conditioner" => {
            if t.btu != c.btu {
                return Err("btu_mismatch");
            }
            if t.inverter != c.inverter {
                return Err("inverter_mismatch");
            }
            if t.area_m2 != c.area_m2 {
                return Err("area_mismatch");
            }
        }
        "heater" | "fan" | "kettle" | "microwave" | "iron" | "hair_dryer" | "vacuum_cleaner" => {
            if t.power_w != c.power_w {
                return Err("power_mismatch");
            }
        }
        "lens" => {
            if !optional_equal(&t.lens_mount, &c.lens_mount) {
                return Err("mount_mismatch");
            }
            if !optional_equal(&t.focal_length_mm, &c.focal_length_mm) {
                return Err("focal_mismatch");
            }
            if !optional_equal(&t.aperture, &c.aperture) {
                return Err("aperture_mismatch");
            }
        }
        "camera" => {
            if !optional_equal(&t.lens_mount, &c.lens_mount) {
                return Err("mount_mismatch");
            }
        }
        "cpu" => {
            if !optional_equal(&t.socket, &c.socket) {
                return Err("socket_mismatch");
            }
        }
        "ram" => {
            if !optional_equal(&t.memory_type, &c.memory_type) {
                return Err("memory_type_mismatch");
            }
            if !u32_equal(t.storage_gb.or(t.ram_gb), c.storage_gb.or(c.ram_gb)) {
                return Err("capacity_mismatch");
            }
            if t.modules != c.modules || t.frequency_mhz != c.frequency_mhz {
                return Err("ram_spec_mismatch");
            }
            if !optional_equal(&t.form_factor, &c.form_factor) {
                return Err("form_factor_mismatch");
            }
        }
        "ssd" | "hdd" | "external_storage" | "storage" => {
            if !optional_equal(&t.storage_type, &c.storage_type) {
                return Err("storage_type_mismatch");
            }
            if !u32_equal(t.storage_gb, c.storage_gb) {
                return Err("storage_mismatch");
            }
            if !optional_equal(&t.interface, &c.interface) {
                return Err("interface_mismatch");
            }
            if !optional_equal(&t.form_factor, &c.form_factor) {
                return Err("form_factor_mismatch");
            }
        }
        "motherboard" => {
            if !optional_equal(&t.socket, &c.socket) {
                return Err("socket_mismatch");
            }
            if !optional_equal(&t.memory_type, &c.memory_type) {
                return Err("memory_type_mismatch");
            }
            if t.revision != c.revision {
                return Err("revision_mismatch");
            }
        }
        "psu" => {
            if !u32_equal(t.wattage_w, c.wattage_w) {
                return Err("power_mismatch");
            }
        }
        "smartwatch" | "router" | "ups" | "other_electronics" => {
            if !f32_equal(t.display_inches, c.display_inches) {
                return Err("display_mismatch");
            }
            if t.connectivity != c.connectivity {
                return Err("connectivity_mismatch");
            }
            if !u32_equal(t.wattage_w, c.wattage_w) {
                return Err("power_mismatch");
            }
            if t.extra != c.extra {
                return Err("spec_mismatch");
            }
        }
        _ => {
            if !u32_equal(t.storage_gb, c.storage_gb) {
                return Err("storage_mismatch");
            }
            if !t.compatibility.is_empty() && t.compatibility != c.compatibility {
                return Err("compatibility_mismatch");
            }
        }
    }
    Ok(())
}

pub fn different_from(left: Option<u32>, right: Option<u32>) -> bool {
    left != right
}

/// Returns a human-readable list of differences for the "Similar products"
/// reference section. These items never influence the exact median.
pub fn similarity_differences(
    target: &ProductIdentity,
    candidate: &ProductIdentity,
) -> Option<Vec<String>> {
    if target.product_type != candidate.product_type {
        return None;
    }
    if target.brand.is_none() || target.brand != candidate.brand {
        return None;
    }
    let same_family = target.base_model_key == candidate.base_model_key
        || (target.series.is_some() && target.series == candidate.series)
        || target.series.as_deref() == Some("generic")
        || target.series.is_none();
    if !same_family {
        return None;
    }
    let mut differences = Vec::new();
    if target.model_key != candidate.model_key {
        differences.push(format!(
            "модель: {} вместо {}",
            candidate.model_label_short(),
            target.model_label_short()
        ));
    }
    if target.variant != candidate.variant {
        differences.push(format!(
            "модификация: {}",
            candidate.variant.replace('_', " ")
        ));
    }
    if target.format != candidate.format {
        differences.push("форм-фактор".into());
    }
    if target.specs.storage_gb != candidate.specs.storage_gb
        && let Some(storage) = candidate.specs.storage_gb
    {
        differences.push(format!("память: {storage} ГБ"));
    }
    if target.specs.vram_gb != candidate.specs.vram_gb
        && let Some(vram) = candidate.specs.vram_gb
    {
        differences.push(format!("видеопамять: {vram} ГБ"));
    }
    if target.specs.ram_gb != candidate.specs.ram_gb
        && let Some(ram) = candidate.specs.ram_gb
    {
        differences.push(format!("ОЗУ: {ram} ГБ"));
    }
    if target.specs.cpu != candidate.specs.cpu
        && let Some(cpu) = &candidate.specs.cpu
    {
        differences.push(format!("процессор: {}", cpu.to_uppercase()));
    }
    if target.specs.gpu != candidate.specs.gpu
        && let Some(gpu) = &candidate.specs.gpu
    {
        differences.push(format!("видеокарта: {}", gpu.to_uppercase()));
    }
    if (target.specs.display_inches.unwrap_or(0.0) - candidate.specs.display_inches.unwrap_or(0.0))
        .abs()
        >= 0.05
        && let Some(display) = candidate.specs.display_inches
    {
        differences.push(format!("диагональ: {display}\""));
    }
    if target.specs.resolution != candidate.specs.resolution
        && let Some(resolution) = &candidate.specs.resolution
    {
        differences.push(format!("разрешение: {resolution}"));
    }
    if target.specs.refresh_hz != candidate.specs.refresh_hz
        && let Some(hz) = candidate.specs.refresh_hz
    {
        differences.push(format!("частота: {hz} Гц"));
    }
    if target.specs.panel != candidate.specs.panel
        && let Some(panel) = &candidate.specs.panel
    {
        differences.push(format!("матрица: {}", panel.to_uppercase()));
    }
    if target.condition != candidate.condition {
        differences.push(format!(
            "состояние: {}",
            match candidate.condition.as_deref() {
                Some("new") => "новый",
                Some("used") => "б/у",
                _ => "не указано",
            }
        ));
    }
    if differences.is_empty() {
        None
    } else {
        Some(differences)
    }
}

impl ProductIdentity {
    pub fn model_label_short(&self) -> String {
        self.display_label()
    }
}
