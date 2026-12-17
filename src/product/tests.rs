//! Recognition regression tests (migrated from the v5 module).

use super::*;
use serde_json::Value;

fn listing(title: &str, attrs: Value) -> Listing {
    Listing {
        url: "https://www.olx.kz/d/obyavlenie/x-ID1.html".into(),
        title: title.into(),
        attributes: attrs
            .as_object()
            .map(|map| map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default(),
        ..Default::default()
    }
}

#[test]
fn recognizes_s24_spellings_as_one_model() {
    let samples = [
        (
            "Samsung S24 5G 8/128",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ),
        (
            "Samsung Galaxy S24 128GB",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ),
        (
            "Самсунг С24 128 ГБ",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ),
        (
            "Galaxy S24 8+128GB",
            serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
        ),
    ];
    let mut keys = Vec::new();
    for (title, attrs) in samples {
        let identity = recognize(&listing(title, attrs));
        assert_eq!(identity.brand.as_deref(), Some("samsung"), "{title}");
        assert_eq!(identity.family.as_deref(), Some("galaxy_s"), "{title}");
        assert_eq!(identity.generation.as_deref(), Some("24"), "{title}");
        assert_eq!(identity.storage_gb, Some(128), "{title}");
        assert_eq!(identity.variant, "base", "{title}");
        assert_eq!(identity.exclusion, None, "{title}");
        keys.push(identity.model_key.unwrap());
    }
    assert!(keys.windows(2).all(|pair| pair[0] == pair[1]), "{keys:?}");
}

#[test]
fn separates_variants_and_storage_and_other_series() {
    let base = recognize(&listing(
        "Samsung Galaxy S24 128GB",
        serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
    ));
    for other in [
        "Samsung Galaxy S24 256GB",
        "Samsung Galaxy S24+ 128GB",
        "Samsung Galaxy S24 Ultra 128GB",
        "Samsung Galaxy S24 FE 128GB",
        "Samsung Galaxy S23 128GB",
        "Samsung Galaxy A55 128GB",
    ] {
        let capacity = if other.contains("256GB") {
            "256 Гб"
        } else {
            "128 Гб"
        };
        let identity = recognize(&listing(
            other,
            serde_json::json!({"state": "Б/у", "capacity": capacity}),
        ));
        assert_eq!(identity.exclusion, None, "{other}");
        assert_ne!(identity.model_key, base.model_key, "{other}");
    }
}

#[test]
fn recognizes_apple_xiaomi_pixel_and_laptops() {
    let iphone = recognize(&listing(
        "Apple iPhone 15 Pro Max 256 ГБ",
        serde_json::json!({"capacity": "256 Гб", "state": "Б/у"}),
    ));
    assert_eq!(iphone.brand.as_deref(), Some("apple"));
    assert_eq!(iphone.generation.as_deref(), Some("15"));
    assert_eq!(iphone.variant, "max_pro");
    assert_eq!(iphone.storage_gb, Some(256));

    let redmi = recognize(&listing(
        "Xiaomi Redmi Note 13 Pro 8/256",
        serde_json::json!({"state": "Б/у", "capacity": "256 Гб"}),
    ));
    assert_eq!(redmi.brand.as_deref(), Some("redmi"));
    assert_eq!(redmi.family.as_deref(), Some("redmi_note"));
    assert_eq!(redmi.generation.as_deref(), Some("13"));
    assert_eq!(redmi.ram_gb, Some(8));
    assert_eq!(redmi.storage_gb, Some(256));

    let pixel = recognize(&listing(
        "Google Pixel 8a 128GB",
        serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
    ));
    assert_eq!(pixel.family.as_deref(), Some("pixel"));
    assert_eq!(pixel.variant, "a");
    let pixel_pro = recognize(&listing(
        "Google Pixel 8 Pro 128GB",
        serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
    ));
    assert_ne!(pixel.model_key, pixel_pro.model_key);

    let laptop = recognize(&listing(
        "Lenovo ThinkPad T14 Gen 2 i7-1165G7 16/512 SSD",
        serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"}),
    ));
    assert_eq!(laptop.category, "laptop");
    assert_eq!(laptop.family.as_deref(), Some("thinkpad"));
    assert_eq!(laptop.generation.as_deref(), Some("t14"));
    assert!(laptop.cpu.as_deref().unwrap_or_default().contains("i7"));
    assert_eq!(laptop.ram_gb, Some(16));
    assert_eq!(laptop.storage_gb, Some(512));
}

#[test]
fn rejects_ambiguous_configs_and_understands_negations() {
    let attrs = serde_json::json!({"state": "Б/у", "capacity": "128 Гб"});
    let dual_series = recognize(&listing("Samsung S24 и A55 8/128", attrs.clone()));
    assert_eq!(dual_series.exclusion.as_deref(), Some("multiple_models"));
    let dual_storage = recognize(&listing("Samsung S24 8/128 12/256", attrs.clone()));
    assert_eq!(dual_storage.exclusion.as_deref(), Some("ambiguous_storage"));

    for title in [
        "Samsung Galaxy S24 128GB без трещин",
        "Samsung Galaxy S24 128GB без обмена",
        "Samsung Galaxy S24 128GB без ремонта",
    ] {
        let identity = recognize(&listing(title, attrs.clone()));
        assert_eq!(identity.exclusion, None, "{title}");
    }
    let damaged = recognize(&listing(
        "Samsung Galaxy S24 128GB с трещиной",
        attrs.clone(),
    ));
    assert_eq!(damaged.exclusion.as_deref(), Some("damaged_or_bait"));
    let installment = recognize(&listing("Samsung Galaxy S24 128GB в рассрочку 7000", attrs));
    assert_eq!(
        installment.exclusion.as_deref(),
        Some("installment_or_service")
    );
}

#[test]
fn normalizes_cyrillic_iphone_and_distinguishes_laptop_generations_gpu_and_network() {
    let attrs = serde_json::json!({"state": "Б/у", "capacity": "256 Гб"});
    let latin = recognize(&listing("Apple iPhone 15 Pro Max 256GB", attrs.clone()));
    let cyrillic = recognize(&listing("Айфон 15 Про Макс 256 ГБ", attrs));
    assert_eq!(cyrillic.brand.as_deref(), Some("apple"));
    assert_eq!(latin.variant, cyrillic.variant);
    assert_eq!(latin.generation, cyrillic.generation);
    assert_eq!(latin.model_key, cyrillic.model_key);

    let laptop_attrs = serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"});
    let gen1 = recognize(&listing(
        "Lenovo ThinkPad T14 Gen 1 i5-1135G7 16/512",
        laptop_attrs.clone(),
    ));
    let gen4 = recognize(&listing(
        "Lenovo ThinkPad T14 Gen 4 i5-1135G7 16/512",
        laptop_attrs.clone(),
    ));
    assert_eq!(gen1.family.as_deref(), Some("thinkpad"));
    assert_eq!(gen1.generation.as_deref(), Some("t14"));
    assert_ne!(gen1.model_key, gen4.model_key);

    let vague = recognize(&listing("Lenovo ThinkPad i5 16/512", laptop_attrs.clone()));
    assert!(!vague.comparable(), "vague ThinkPad must not enter market");
    assert_eq!(vague.model_key, None);

    let gpu1 = recognize(&listing(
        "Lenovo Legion 5 RTX 4060 16/512",
        laptop_attrs.clone(),
    ));
    let gpu2 = recognize(&listing("Lenovo Legion 5 RTX 4070 16/512", laptop_attrs));
    assert_eq!(gpu1.gpu.as_deref(), Some("rtx4060"));
    assert_ne!(gpu1.model_key, gpu2.model_key);
    assert_eq!(gpu1.generation.as_deref(), Some("5"));

    let redmi_attrs = serde_json::json!({"state": "Б/у", "capacity": "256 Гб"});
    let redmi4 = recognize(&listing(
        "Xiaomi Redmi Note 13 Pro 4G 8/256",
        redmi_attrs.clone(),
    ));
    let redmi5 = recognize(&listing("Xiaomi Redmi Note 13 Pro 5G 8/256", redmi_attrs));
    assert_ne!(redmi4.model_key, redmi5.model_key);
    assert!(redmi4.variant.contains("4g"));
    assert!(redmi5.variant.contains("5g"));

    // A year next to "г" and "32:GB:ОЗУ" must not be read as a
    // 7/2026 GB config: the listing has no proven storage and is excluded.
    let year_listing = recognize(&listing(
        "Новый Сенсорный ThinkPad T14/ Ultra 7 / 2026г/ 32:GB:Озу",
        serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"}),
    ));
    assert_eq!(year_listing.storage_gb, None);
    assert_eq!(year_listing.ram_gb, Some(32));
    assert_eq!(year_listing.generation.as_deref(), Some("t14"));
    assert_eq!(year_listing.exclusion.as_deref(), Some("unknown_storage"));
    assert!(
        !year_listing
            .model_key
            .as_deref()
            .unwrap_or_default()
            .contains("2026")
    );
}

#[test]
fn recognizes_gpu_models_vendors_vram_formats_and_spellings() {
    let attrs = serde_json::json!({"state": "Б/у", "subcategory": "Видеокарты"});
    let rtx3060 = recognize(&listing("ASUS RTX 3060 8GB", attrs.clone()));
    let rtx3070 = recognize(&listing("ASUS RTX 3070 8GB", attrs.clone()));
    let rtx4060 = recognize(&listing("ASUS RTX 4060 8GB", attrs.clone()));
    assert_eq!(rtx3060.category, "gpu");
    assert_eq!(rtx3060.brand.as_deref(), Some("nvidia"));
    assert_eq!(rtx3060.family.as_deref(), Some("rtx"));
    assert_eq!(rtx3060.generation.as_deref(), Some("3060"));
    assert_eq!(rtx3060.storage_gb, Some(8));
    assert_eq!(rtx3060.board_vendor.as_deref(), Some("ASUS"));
    assert_ne!(rtx3060.model_key, rtx3070.model_key);
    assert_ne!(rtx3070.model_key, rtx4060.model_key);
    assert_ne!(rtx3060.model_key, rtx4060.model_key);
    assert_eq!(rtx3060.base_model_key, Some("gpu:nvidia:rtx:3060".into()));
    assert!(
        !rtx3060
            .model_key
            .as_deref()
            .unwrap_or_default()
            .contains("asus"),
        "board vendor must not split comparable cards"
    );
    let palit3060 = recognize(&listing("Palit RTX 3060 8GB", attrs.clone()));
    assert_eq!(rtx3060.model_key, palit3060.model_key);
    assert!(rtx3060.display_label().contains("ASUS"));
    assert!(rtx3060.display_label().contains("RTX 3060"));
    assert!(rtx3060.display_label().contains("8 ГБ"));

    for title in [
        "RTX3080 10GB",
        "ASUS RTX 3080 OC 10 Gb",
        "Palit RTX 3080 GamingPro 10GB",
    ] {
        let identity = recognize(&listing(title, attrs.clone()));
        assert_eq!(identity.generation.as_deref(), Some("3080"), "{title}");
        assert_eq!(identity.storage_gb, Some(10), "{title}");
    }
    for title in ["RTX 3080 12GB", "Rtx3080 12 гб"] {
        let identity = recognize(&listing(title, attrs.clone()));
        assert_eq!(identity.storage_gb, Some(12), "{title}");
        assert!(identity.comparable(), "{title}: {:?}", identity.exclusion);
    }
    let bare3080 = recognize(&listing("Видеокарта Rtx3080", attrs.clone()));
    assert_eq!(bare3080.storage_gb, None);
    assert_eq!(bare3080.exclusion.as_deref(), Some("unknown_storage"));
    assert!(!bare3080.comparable());

    let rx6800xt = recognize(&listing(
        "Новая Видеокарта AMD Radeon RX 6800XT 16GB",
        serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"}),
    ));
    assert_eq!(rx6800xt.brand.as_deref(), Some("amd"));
    assert_eq!(rx6800xt.family.as_deref(), Some("rx"));
    assert_eq!(rx6800xt.generation.as_deref(), Some("6800"));
    assert_eq!(rx6800xt.variant, "xt");
    assert_eq!(rx6800xt.storage_gb, Some(16));
    assert_eq!(rx6800xt.condition.as_deref(), Some("new"));
    assert_eq!(rx6800xt.format.as_deref(), Some("desktop"));
    assert!(rx6800xt.display_label().contains("RX 6800 XT"));

    let rx6700xt = recognize(&listing(
        "Gigabyte rx 6700 xt gaming oc 12gb видеокарта",
        attrs.clone(),
    ));
    assert_eq!(rx6700xt.generation.as_deref(), Some("6700"));
    assert_eq!(rx6700xt.variant, "xt");
    assert_eq!(rx6700xt.storage_gb, Some(12));
    assert_eq!(rx6700xt.board_vendor.as_deref(), Some("Gigabyte"));
    let rx7700xt = recognize(&listing("ASUS RX 7700 XT 12GB", attrs.clone()));
    assert_ne!(rx6700xt.model_key, rx7700xt.model_key);

    let rtx4060ti = recognize(&listing(
        "Новая Игровая Видеокарта RTX 4060TI Gigabyte",
        serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"}),
    ));
    assert_eq!(rtx4060ti.variant, "ti");
    assert_eq!(rtx4060ti.generation.as_deref(), Some("4060"));
    assert_eq!(rtx4060ti.exclusion.as_deref(), Some("unknown_storage"));
    assert!(rtx4060ti.display_label().contains("RTX 4060 Ti"));
    let rtx4060ti_8 = recognize(&listing("RTX 4060 Ti 8GB", attrs.clone()));
    let rtx4060ti_16 = recognize(&listing("RTX 4060 Ti 16GB", attrs.clone()));
    assert_ne!(rtx4060ti_8.model_key, rtx4060ti_16.model_key);
    assert!(rtx4060ti_8.comparable());
    assert!(rtx4060ti_16.comparable());

    let super_ti = recognize(&listing("RTX 4070 Ti SUPER 16GB", attrs.clone()));
    assert!(super_ti.variant.contains("ti") && super_ti.variant.contains("super"));
    assert_ne!(
        super_ti.model_key,
        recognize(&listing("RTX 4070 Ti 12GB", attrs.clone())).model_key
    );

    let desktop = recognize(&listing("Gigabyte RTX 4060 8GB", attrs.clone()));
    let mobile = recognize(&listing(
        "Видеокарта для ноутбука RTX 4060 8GB",
        attrs.clone(),
    ));
    let external = recognize(&listing(
        "Внешняя видеокарта egpu RTX 4060 8GB",
        attrs.clone(),
    ));
    let prebuilt = recognize(&listing("Игровой компьютер RTX 4060 8GB", attrs.clone()));
    assert_eq!(desktop.format.as_deref(), Some("desktop"));
    assert_eq!(mobile.format.as_deref(), Some("mobile"));
    assert_eq!(external.format.as_deref(), Some("external"));
    // A prebuilt gaming PC is a distinct product type and never a GPU.
    assert_eq!(prebuilt.product_type, "desktop_pc");
    assert_eq!(prebuilt.format, None);
    assert_ne!(desktop.model_key, mobile.model_key);
    assert_ne!(desktop.model_key, external.model_key);
    assert_ne!(desktop.model_key, prebuilt.model_key);

    let used = recognize(&listing(
        "Видеокарта Palit RTX 3080 GamingPro OC 12GB",
        attrs.clone(),
    ));
    assert_eq!(used.condition.as_deref(), Some("used"));
    assert_eq!(used.board_vendor.as_deref(), Some("Palit"));

    let laptop_specs = recognize(&listing(
        "Lenovo ThinkPad P1 Gen 4 | Core i7 / 16 / 512 / RTX A2000 / Экран 16\"",
        serde_json::json!({"laptop_manufacturer": "Lenovo", "state": "Б/у"}),
    ));
    assert_eq!(laptop_specs.category, "laptop");
    assert_eq!(laptop_specs.family.as_deref(), Some("thinkpad"));
    assert_eq!(laptop_specs.generation.as_deref(), Some("p1"));
    assert_eq!(laptop_specs.ram_gb, Some(16), "{laptop_specs:?}");
    assert_eq!(laptop_specs.storage_gb, Some(512), "{laptop_specs:?}");
    assert!(
        !laptop_specs
            .model_key
            .as_deref()
            .unwrap_or_default()
            .contains("ram=7"),
        "{laptop_specs:?}"
    );
}

#[test]
fn recognizes_attached_phone_variants_and_excludes_mixed_versions() {
    let apple_attrs = serde_json::json!({
        "state": "Б/у",
        "capacity": "128 Гб",
        "mobile_phone_manufacturer": "Apple"
    });
    let plain = recognize(&listing("Apple iPhone 13 128GB", apple_attrs.clone()));
    for (title, expected) in [
        ("Айфон 13про 128г ёмкость 100%", "pro"),
        ("iPhone 13Pro 128GB", "pro"),
        ("iPhone 13 promax", "max_pro"),
        ("iPhone 13 Pro Max 128GB", "max_pro"),
    ] {
        let identity = recognize(&listing(title, apple_attrs.clone()));
        assert_eq!(identity.brand.as_deref(), Some("apple"), "{title}");
        assert_eq!(identity.generation.as_deref(), Some("13"), "{title}");
        assert_eq!(identity.variant, expected, "{title}");
        assert_ne!(identity.model_key, plain.model_key, "{title}");
        assert!(identity.comparable(), "{title}: {:?}", identity.exclusion);
    }
    let samsung_attrs = serde_json::json!({
        "state": "Б/у",
        "capacity": "128 Гб",
        "mobile_phone_manufacturer": "Samsung"
    });
    let s24 = recognize(&listing("Samsung Galaxy S24 128GB", samsung_attrs.clone()));
    let ultra = recognize(&listing(
        "Samsung Galaxy S24 Ultra 128GB",
        samsung_attrs.clone(),
    ));
    assert_eq!(ultra.variant, "ultra");
    assert_ne!(s24.model_key, ultra.model_key);
    let mixed = recognize(&listing(
        "Samsung Galaxy S24 и S24 Ultra 128GB",
        samsung_attrs.clone(),
    ));
    assert!(
        mixed.multiple_models,
        "mixed same-model versions must be excluded"
    );
    assert_eq!(mixed.exclusion.as_deref(), Some("multiple_models"));
    let plus = recognize(&listing("Samsung S24+ 8/128", samsung_attrs.clone()));
    assert_eq!(plus.variant, "plus");
    let memory_plus = recognize(&listing(
        "Samsung Galaxy S24 8+128GB",
        samsung_attrs.clone(),
    ));
    assert_eq!(memory_plus.variant, "base");
    let mixed_apple = recognize(&listing("iPhone 13 Pro и iPhone 13 128GB", apple_attrs));
    assert!(mixed_apple.multiple_models);
    assert_eq!(mixed_apple.exclusion.as_deref(), Some("multiple_models"));
}

#[test]
fn recognizes_all_recent_production_video_card_titles() {
    type GpuCase<'a> = (
        &'a str,
        Option<&'a str>,
        Option<&'a str>,
        Option<&'a str>,
        Option<u32>,
        Option<&'a str>,
    );
    let cases: &[GpuCase<'_>] = &[
        (
            "Видеокарта NVIDIA GeForce RTX 2080 Ti PG150",
            Some("nvidia"),
            Some("rtx"),
            Some("2080"),
            Some(11),
            None,
        ),
        (
            "Видеокарта Palit GameRock GeForce RTX 3080 OC 10GB",
            Some("nvidia"),
            Some("rtx"),
            Some("3080"),
            Some(10),
            None,
        ),
        (
            "Видеокарта Palit RTX 3080 GamingPro OC 12GB, пломбы на месте",
            Some("nvidia"),
            Some("rtx"),
            Some("3080"),
            Some(12),
            None,
        ),
        (
            "Видеокарта GIGABYTE Radeon RX 7600 GAMING OC",
            Some("amd"),
            Some("rx"),
            Some("7600"),
            Some(8),
            None,
        ),
        (
            "Видеокарта Palit RTX 3070 Ti GameRock 8GB, пломбы на месте",
            Some("nvidia"),
            Some("rtx"),
            Some("3070"),
            Some(8),
            None,
        ),
        (
            "Новая Видеокарта AMD Radeon RX 6800XT 16GB",
            Some("amd"),
            Some("rx"),
            Some("6800"),
            Some(16),
            None,
        ),
        (
            "Новая Игровая Видеокарта RTX 5060 Palit",
            Some("nvidia"),
            Some("rtx"),
            Some("5060"),
            Some(8),
            None,
        ),
        (
            "Видеокарта Rtx3080",
            Some("nvidia"),
            Some("rtx"),
            Some("3080"),
            None,
            Some("unknown_storage"),
        ),
        (
            "Новая Игровая Видеокарта RTX 4060TI Gigabyte",
            Some("nvidia"),
            Some("rtx"),
            Some("4060"),
            None,
            Some("unknown_storage"),
        ),
        (
            "Gigabyte rx 6700 xt gaming oc 12gb  видеокарта",
            Some("amd"),
            Some("rx"),
            Some("6700"),
            Some(12),
            None,
        ),
    ];
    for (title, brand, family, generation, vram, exclusion) in cases {
        let identity = recognize(&listing(
            title,
            serde_json::json!({"state": "Новый", "subcategory": "Видеокарты"}),
        ));
        assert_eq!(identity.category, "gpu", "{title}");
        assert_eq!(identity.brand.as_deref(), *brand, "{title}");
        assert_eq!(identity.family.as_deref(), *family, "{title}");
        assert_eq!(identity.generation.as_deref(), *generation, "{title}");
        assert_eq!(identity.storage_gb, *vram, "{title}");
        assert_eq!(identity.exclusion.as_deref(), *exclusion, "{title}");
        assert!(
            identity
                .model_key
                .as_deref()
                .unwrap_or_default()
                .starts_with("gpu:"),
            "{title}: {:?}",
            identity.model_key
        );
        assert!(!identity.display_name.is_empty(), "{title}");
    }
}

#[test]
fn excludes_gpu_parts_faults_rentals_and_multi_device_offers_but_not_mining_mentions() {
    let attrs = serde_json::json!({"state": "Б/у"});
    for title in [
        "Видеокарта RTX 3070 8GB не работает",
        "RTX 3080 10GB плата без чипа",
        "Система охлаждения для RTX 3080 10GB",
        "Кулер для RTX 3080 10GB",
        "RTX 3080 10GB после ремонта",
        "RTX 3080 10GB перепаян",
    ] {
        let identity = recognize(&listing(title, attrs.clone()));
        assert!(
            identity.exclusion.is_some(),
            "{title} must be excluded: {:?}",
            identity.exclusion
        );
    }
    let rental = recognize(&listing("RTX 3080 10GB аренда", attrs.clone()));
    assert_eq!(rental.exclusion.as_deref(), Some("installment_or_service"));
    let multiple = recognize(&listing("RTX 3080 10GB 2 шт", attrs.clone()));
    assert_eq!(multiple.exclusion.as_deref(), Some("multiple_items"));
    let mining = recognize(&listing("RTX 3080 10GB после майнинга", attrs.clone()));
    assert_eq!(
        mining.exclusion, None,
        "mining mention is a risk, not exclusion"
    );
    assert!(mining.comparable());
}

#[test]
fn detects_storage_conflict_and_multiple_models() {
    let conflict = recognize(&listing(
        "Samsung Galaxy S24 256GB",
        serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
    ));
    assert_eq!(conflict.exclusion.as_deref(), Some("storage_conflict"));
    let multi = recognize(&listing(
        "Samsung S23 Samsung с23 и iphone 13 pro max",
        serde_json::json!({"state": "Б/у", "capacity": "128 Гб"}),
    ));
    assert_eq!(multi.exclusion.as_deref(), Some("multiple_models"));
}
