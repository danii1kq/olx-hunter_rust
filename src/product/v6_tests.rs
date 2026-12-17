//! Acceptance tests for v6 recognition across the Electronics category tree.

use std::collections::BTreeMap;

use chrono::Utc;
use serde_json::Value;

use super::compatibility::exact_match;
use super::registry::{self, CategoryRule};
use super::*;

fn attrs(pairs: &[(&str, &str)]) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    map.insert("state".into(), Value::String("Б/у".into()));
    for (key, value) in pairs {
        map.insert((*key).to_string(), Value::String((*value).to_string()));
    }
    map
}

fn listing_with(category_id: i64, title: &str, attributes: BTreeMap<String, Value>) -> Listing {
    Listing {
        url: format!(
            "https://www.olx.kz/d/obyavlenie/x-ID{}.html",
            category_id * 1000 + title.len() as i64
        ),
        title: title.into(),
        price_kzt: Some(150_000),
        city: Some("Алматы".into()),
        published_at: Some(Utc::now()),
        description: String::new(),
        attributes,
        category_id: Some(category_id),
        seller_id: Some("seller-1".into()),
        ..Default::default()
    }
}

fn bound_listing(category_id: i64, title: &str) -> Listing {
    listing_with(category_id, title, attrs(&[]))
}

#[test]
fn registry_has_explicit_rules_for_all_88_leaf_categories() {
    let rules = registry::all_rules();
    assert_eq!(rules.len(), 88, "Electronics tree has 88 leaf categories");
    let mut seen = std::collections::HashSet::new();
    let mut sections = std::collections::HashSet::new();
    for rule in &rules {
        assert!(
            seen.insert(rule.category_id),
            "duplicate rule {}",
            rule.category_id
        );
        sections.insert(format!("{:?}", rule.section));
        assert!(registry::is_electronics_leaf(rule.category_id));
        assert!(
            !rule.required_specs.is_empty()
                || rule.product_type == "sim_tariff"
                || rule.product_type == "game_account",
            "leaf {} ({}) must declare mandatory specs or non-comparable status",
            rule.category_id,
            rule.product_type
        );
    }
    assert_eq!(
        sections.len(),
        14,
        "all Electronics sections are represented"
    );
    for leaf in crate::categories::all()
        .iter()
        .filter(|category| registry::is_electronics_leaf(category.id))
    {
        assert!(
            registry::rule(leaf.id).is_some(),
            "missing explicit rule for leaf {} {}",
            leaf.id,
            leaf.name
        );
    }
}

#[test]
fn critical_cross_category_comparisons_are_impossible() {
    // Galaxy Tab S9 must never match Galaxy S9.
    let tablet = recognize(&bound_listing(81, "Samsung Galaxy Tab S9 128GB"));
    let phone = recognize(&bound_listing(85, "Samsung Galaxy S9 128GB"));
    assert_eq!(tablet.product_type, "tablet");
    assert_eq!(phone.product_type, "smartphone");
    assert_ne!(tablet.base_model_key, phone.base_model_key);
    assert_ne!(tablet.model_key, phone.model_key);
    assert_ne!(tablet.model_key.as_deref(), phone.model_key.as_deref());
    assert!(exact_match(&tablet, &phone).is_err());

    // A prebuilt gaming PC is not a standalone graphics card.
    let pc = recognize(&bound_listing(
        78,
        "Игровой компьютер RTX 4060 i5-12400F 16/512 SSD",
    ));
    let gpu = recognize(&bound_listing(458, "Видеокарта RTX 4060 8GB"));
    assert_eq!(pc.product_type, "desktop_pc");
    assert_eq!(gpu.product_type, "gpu");
    assert_ne!(pc.model_key, gpu.model_key);
    assert!(exact_match(&pc, &gpu).is_err());

    // Monitors with different diagonal and refresh rate never share a median.
    let monitor_24 = recognize(&bound_listing(83, "Монитор ASUS 24\" 144 Гц"));
    let monitor_32 = recognize(&bound_listing(83, "Монитор ASUS 32\" 240 Гц"));
    assert_eq!(monitor_24.product_type, "monitor");
    assert_eq!(monitor_32.product_type, "monitor");
    assert!(monitor_24.comparable(), "{:?}", monitor_24.exclusion);
    assert!(monitor_32.comparable(), "{:?}", monitor_32.exclusion);
    assert_ne!(monitor_24.model_key, monitor_32.model_key);
    assert!(exact_match(&monitor_24, &monitor_32).is_err());

    // PS5 1TB and PS4 1TB are different platforms/generations.
    let ps5 = recognize(&bound_listing(101, "Sony PlayStation 5 1TB"));
    let ps4 = recognize(&bound_listing(101, "Sony PlayStation 4 1TB"));
    assert_eq!(ps5.product_type, "console");
    assert_eq!(ps4.product_type, "console");
    assert!(ps5.comparable(), "{:?}", ps5.exclusion);
    assert!(ps4.comparable(), "{:?}", ps4.exclusion);
    assert_ne!(ps5.base_model_key, ps4.base_model_key);
    assert_ne!(ps5.model_key, ps4.model_key);
    assert!(exact_match(&ps5, &ps4).is_err());

    // Multi-product manufacturers are never auto-classified as phones.
    for (category, title) in [
        (75, "Телевизор Samsung 55\" 4K QLED"),
        (370, "Холодильник Samsung RB34T6520 350 л"),
        (386, "Стиральная машина Samsung WW65A 6 кг"),
        (370, "Холодильник Sony 400 л"),
        (75, "Телевизор Xiaomi 43\" 4K"),
        (386, "Стиральная машина LG 7 кг"),
    ] {
        let listing = if title.contains("LG") {
            listing_with(category, title, attrs(&[("model", "f2j3")]))
        } else if title.contains("Sony 400") {
            listing_with(category, title, attrs(&[("model", "rb400")]))
        } else if title.contains("Xiaomi 43") {
            listing_with(category, title, attrs(&[("model", "tv43")]))
        } else {
            bound_listing(category, title)
        };
        let identity = recognize(&listing);
        assert_ne!(
            identity.product_type, "smartphone",
            "{title} must not be a smartphone"
        );
        assert!(
            !identity
                .model_key
                .as_deref()
                .unwrap_or_default()
                .starts_with("smartphone:"),
            "{title}: {:?}",
            identity.model_key
        );
    }
}

#[test]
fn non_comparable_digital_offers_have_explicit_status() {
    for (category, title) in [
        (86, "Сим-карта Билайн тариф 3000"),
        (103, "Игровой аккаунт персонаж 90 уровня"),
    ] {
        let identity = recognize(&bound_listing(category, title));
        assert_eq!(identity.exclusion.as_deref(), Some("non_comparable"));
        assert!(identity.model_key.is_none());
        assert!(!identity.comparable());
        let assessment = crate::market::MarketIndex::default().assess(
            &bound_listing(category, title),
            "Алматы",
            Some(150_000),
            "observations",
        );
        assert_eq!(assessment.status, "non_comparable");
    }
}

fn sample_for(rule: &CategoryRule, index: usize) -> Listing {
    let category_id = rule.category_id;
    let i = index % 20;
    let (title, attributes): (String, BTreeMap<String, Value>) = match rule.product_type {
        "smartphone" => (
            format!("Samsung Galaxy S{} 128GB", 10 + i),
            attrs(&[
                ("capacity", "128 Гб"),
                ("mobile_phone_manufacturer", "Samsung"),
            ]),
        ),
        "radio" => (
            format!("Рация Motorola T{}", 80 + i),
            attrs(&[("model", &format!("t{}", 80 + i))]),
        ),
        "landline_phone" => (
            format!("Стационарный телефон Panasonic KX-TS{}", 500 + i),
            attrs(&[]),
        ),
        "tablet" => (
            format!("Samsung Galaxy Tab S{} 128GB", 1 + i % 9),
            attrs(&[("capacity", "128 Гб")]),
        ),
        "ebook" => (
            format!("Kindle Paperwhite {} 8GB", 10 + i % 5),
            attrs(&[("capacity", "8 Гб")]),
        ),
        "graphics_tablet" => (format!("Wacom Intuos CTL{}", 4100 + i), attrs(&[])),
        "laptop" => (
            format!(
                "Lenovo ThinkPad T{} Gen {} i5-1135G7 16/512",
                14 + i % 3,
                1 + i % 5
            ),
            attrs(&[("laptop_manufacturer", "Lenovo")]),
        ),
        "desktop_pc" => (
            format!("Игровой компьютер RTX 4060 i5-12400F 16/512 SSD 1{}", i),
            attrs(&[]),
        ),
        "server" => (
            format!("Сервер Dell PowerEdge R{} i7-9700 16/512 SSD", 700 + i),
            attrs(&[]),
        ),
        "other_computer" => (
            format!("Компьютерный блок ASUS ExpertCenter D{}", 500 + i),
            attrs(&[("model", &format!("d{}", 500 + i))]),
        ),
        "computer_component" => (
            format!("Видеокарта Gigabyte RTX 4060 8GB {}", i),
            attrs(&[("model", &format!("rtx4060_{i}"))]),
        ),
        "gpu" => (format!("Gigabyte RTX 4060 8GB {}", i), attrs(&[])),
        "cpu" => (format!("AMD Ryzen 5 560{}X", i % 4), attrs(&[])),
        "motherboard" => (
            format!("ASUS TUF B650M-PLUS {}", i),
            attrs(&[("model", &format!("b650m{i}"))]),
        ),
        "ram" => (format!("Kingston 16GB DDR4 3200MHz {}", i), attrs(&[])),
        "ssd" => (
            format!("Samsung 980 PRO 1TB NVMe M.2 {}", i),
            attrs(&[("model", &format!("980pro{i}"))]),
        ),
        "hdd" => (
            format!("Seagate ST2000DM008 2TB SATA 3.5 {}", i),
            attrs(&[]),
        ),
        "external_storage" => (
            format!("Samsung T7 1TB USB-C {}", i),
            attrs(&[("model", &format!("t7_{i}"))]),
        ),
        "psu" => (format!("Corsair RM750 750W {}", i), attrs(&[])),
        "cooling" => (format!("DeepCool AK620 {}", i), attrs(&[])),
        "peripheral" => (format!("Logitech G102 {}", i), attrs(&[])),
        "consumable" => (format!("Картридж HP CF259A {}", i), attrs(&[])),
        "monitor" => (
            format!("Монитор ASUS VG249Q 24\" 1080p 144Hz IPS {}", i),
            attrs(&[("diagonal", "24")]),
        ),
        "tv" => (
            format!("Телевизор Samsung QE55Q80 55\" 4K QLED 120Hz {}", i),
            attrs(&[("diagonal", "55")]),
        ),
        "projector" => (format!("Проектор Epson EH-TW7100 4K {}", i), attrs(&[])),
        "media_player" | "satellite_tv" | "other_tv" => (
            format!("Устройство Sony Media {}", i),
            attrs(&[("model", &format!("media{}", 100 + i))]),
        ),
        "console" => (format!("Sony PlayStation 5 Slim 1TB {}", i), attrs(&[])),
        "game" => (format!("Игра для PS5 Spider-Man {}", 10 + i), attrs(&[])),
        "sim_tariff" | "game_account" => (
            if rule.product_type == "sim_tariff" {
                format!("Сим-карта тариф {}", i)
            } else {
                format!("Игровой аккаунт персонаж {}", i)
            },
            attrs(&[]),
        ),
        "refrigerator" => (
            format!("Холодильник Samsung RB34T6520 350 л {}", i),
            attrs(&[("volume", "350")]),
        ),
        "washing_machine" => (
            format!("Стиральная машина Samsung WW65A 6 кг {}", i),
            attrs(&[("load", "6")]),
        ),
        "vacuum_cleaner" => (
            format!("Пылесос Samsung VC21 2000W {}", i),
            attrs(&[("model", &format!("vc{}", 20 + i))]),
        ),
        "air_conditioner" => (
            format!("Кондиционер Samsung 12000 BTU 25 м2 инвертор {}", i),
            attrs(&[("model", &format!("ac{}", 100 + i))]),
        ),
        "headphones" => (format!("Sony WH-1000XM{}", 3 + i % 3), attrs(&[])),
        "camera" => (format!("Canon EOS R{}", 5 + i % 3), attrs(&[])),
        "film_camera" => (
            format!("Пленочный фотоаппарат Canon EOS {}D", 5 + i % 3),
            attrs(&[]),
        ),
        "camcorder" => (format!("Видеокамера Sony FDR-AX{}", 50 + i % 4), attrs(&[])),
        "action_camera" => (
            format!("Экшн-камера GoPro Hero {} Black", 8 + i % 5),
            attrs(&[]),
        ),
        "lens" => (
            format!("Объектив Canon RF 24-70mm F2.8 L {}", i),
            attrs(&[]),
        ),
        "flash" => (
            format!("Фотовспышка Canon Speedlite 600EX {}", i),
            attrs(&[]),
        ),
        "tripod" => (
            format!("Штатив Manfrotto MT{}", 55 + i),
            attrs(&[("model", &format!("mt{}", 55 + i))]),
        ),
        "optics" => (format!("Бинокль Nikon 10x{}", 42 + i % 4), attrs(&[])),
        "phone_accessory" => (
            format!("Чехол для iPhone {} Pro Max", 12 + i % 4),
            attrs(&[]),
        ),
        "phone_part" => (format!("Дисплей для iPhone {} Pro", 11 + i % 4), attrs(&[])),
        "laptop_accessory" => (
            format!("Зарядное устройство для ноутбука ThinkPad T{}", 14 + i % 3),
            attrs(&[]),
        ),
        "laptop_part" => (
            format!("Аккумулятор для ноутбука ThinkPad T{}", 14 + i % 3),
            attrs(&[]),
        ),
        "tablet_accessory" => (format!("Чехол для iPad Air {}", 3 + i % 4), attrs(&[])),
        "tablet_part" => (format!("Дисплей для iPad Pro {}", 9 + i % 4), attrs(&[])),
        "tv_accessory" => (
            format!("Кронштейн для телевизора Samsung 55 {}", i),
            attrs(&[]),
        ),
        "gaming_accessory" => (format!("Геймпад для PlayStation 5 {}", i), attrs(&[])),
        "camera_accessory" => (
            format!("Аксессуар для iPhone {} Pro", 13 + i % 3),
            attrs(&[]),
        ),
        "climate_part" => (
            format!("Фильтр для кондиционера Samsung {}", 10 + i),
            attrs(&[]),
        ),
        "electronics_accessory" => (
            format!("Аксессуар для iPhone {} Pro Max", 12 + i % 4),
            attrs(&[]),
        ),
        "other_electronics" => (
            format!("Устройство Samsung Device{}", 100 + i),
            attrs(&[("model", &format!("d{}", 100 + i))]),
        ),
        other => {
            let _ = other;
            (
                format!("Устройство Samsung X{}", 100 + i),
                attrs(&[("model", &format!("m{}", 100 + i))]),
            )
        }
    };
    listing_with(category_id, &title, attributes)
}

#[test]
fn real_olx_labeled_fixture_has_full_recognition_and_exact_inclusion_precision() {
    let raw = include_str!("../../tests/fixtures/olx_electronics_labeled.json");
    let entries: Vec<Value> = serde_json::from_str(raw).unwrap();
    assert!(entries.len() >= 30);
    let mut recognized = Vec::new();
    for entry in &entries {
        let attrs_map: BTreeMap<String, Value> = entry["attrs"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let listing = Listing {
            url: format!(
                "https://www.olx.kz/d/obyavlenie/fixture-ID{}0.html",
                recognized.len() + 1
            ),
            title: entry["title"].as_str().unwrap().into(),
            price_kzt: Some(150_000),
            city: Some("Алматы".into()),
            published_at: Some(Utc::now()),
            description: String::new(),
            attributes: attrs_map,
            category_id: entry["category_id"].as_i64(),
            seller_id: Some(format!("seller-{}", recognized.len() + 1)),
            ..Default::default()
        };
        let identity = recognize(&listing);
        assert_eq!(
            identity.product_type,
            entry["product_type"].as_str().unwrap(),
            "title={} identity={:?}",
            entry["title"].as_str().unwrap(),
            identity
        );
        if entry["product_type"].as_str() != Some("smartphone") {
            assert_ne!(
                identity.product_type,
                "smartphone",
                "{}",
                entry["title"].as_str().unwrap()
            );
        }
        assert!(
            identity.comparable(),
            "{}: {:?}",
            entry["title"].as_str().unwrap(),
            identity.exclusion
        );
        recognized.push((
            identity,
            entry["group"].as_str().unwrap().to_string(),
            entry["product_type"].as_str().unwrap().to_string(),
        ));
    }
    let mut predicted_same = 0usize;
    let mut true_same = 0usize;
    let mut correct_same = 0usize;
    let mut cross_category_matches = 0usize;
    for left in 0..recognized.len() {
        for right in (left + 1)..recognized.len() {
            let same_group = recognized[left].1 == recognized[right].1;
            let same_type = recognized[left].2 == recognized[right].2;
            let predicted = exact_match(&recognized[left].0, &recognized[right].0).is_ok();
            if same_group {
                true_same += 1;
                assert!(
                    predicted,
                    "same labeled group not matched: {} vs {} ({:?})",
                    recognized[left].1,
                    recognized[right].1,
                    exact_match(&recognized[left].0, &recognized[right].0)
                );
            }
            if predicted {
                predicted_same += 1;
                if same_group {
                    correct_same += 1;
                    if !same_type {
                        cross_category_matches += 1;
                    }
                }
            }
        }
    }
    let precision = correct_same as f64 / predicted_same.max(1) as f64;
    let recall = correct_same as f64 / true_same.max(1) as f64;
    assert!(precision >= 0.98, "exact inclusion precision {precision}");
    assert!(recall >= 0.98, "exact inclusion recall {recall}");
    assert_eq!(cross_category_matches, 0);
}

#[test]
fn all_88_categories_have_twenty_verified_examples_each() {
    let rules = registry::all_rules();
    assert_eq!(rules.len(), 88);
    let mut total = 0usize;
    let mut false_cross_category = 0usize;
    for rule in &rules {
        for index in 0..20 {
            total += 1;
            let listing = sample_for(rule, index);
            let identity = recognize(&listing);
            let expected = if rule.product_type == "computer_component" {
                "gpu"
            } else {
                rule.product_type
            };
            assert_eq!(
                identity.product_type,
                expected,
                "category {} ({}) example {} title={} identity={:?}",
                rule.category_id,
                crate::categories::by_id(rule.category_id)
                    .map(|category| category.name.as_str())
                    .unwrap_or(""),
                index,
                listing.title,
                identity
            );
            if rule.category_id != 85 && identity.product_type == "smartphone" {
                false_cross_category += 1;
            }
            let non_comparable = matches!(rule.product_type, "sim_tariff" | "game_account");
            if non_comparable {
                assert_eq!(identity.exclusion.as_deref(), Some("non_comparable"));
            } else {
                assert!(
                    identity.comparable(),
                    "category {} example {} title={} is not comparable: exclusion={:?} missing={:?} model_key={:?}",
                    rule.category_id,
                    index,
                    listing.title,
                    identity.exclusion,
                    identity.missing_specs,
                    identity.model_key
                );
            }
        }
    }
    assert_eq!(total, 1760);
    assert_eq!(false_cross_category, 0);
}

#[test]
fn airpods_pro_two_connector_revisions_are_distinct() {
    let usb_c = recognize(&bound_listing(404, "Apple AirPods Pro 2 USB-C"));
    let lightning = recognize(&bound_listing(404, "Apple AirPods Pro 2 Lightning"));
    let unknown = recognize(&bound_listing(404, "Apple AirPods Pro 2"));
    assert_eq!(usb_c.product_type, "headphones");
    assert_eq!(lightning.product_type, "headphones");
    assert!(usb_c.comparable(), "{:?}", usb_c.exclusion);
    assert!(lightning.comparable(), "{:?}", lightning.exclusion);
    assert_ne!(usb_c.variant, lightning.variant);
    assert_ne!(usb_c.model_key, lightning.model_key);
    assert!(exact_match(&usb_c, &lightning).is_err());
    assert!(exact_match(&usb_c, &usb_c).is_ok());
    assert!(exact_match(&lightning, &lightning).is_ok());
    assert_ne!(unknown.variant, usb_c.variant);
    assert_ne!(unknown.variant, lightning.variant);
    assert!(exact_match(&unknown, &usb_c).is_err());
}

#[test]
fn ipad_pro_m1_m2_and_ipad_10_are_recognized_and_distinct() {
    let pro_m1_11 = recognize(&bound_listing(81, "Apple iPad Pro 11 M1 128GB Wi-Fi"));
    let pro_m2_11 = recognize(&bound_listing(81, "Apple iPad Pro 11 M2 128GB Wi-Fi"));
    let pro_m1_129 = recognize(&bound_listing(81, "Apple iPad Pro 12.9 M1 128GB Wi-Fi"));
    let ipad_10 = recognize(&bound_listing(81, "Apple iPad 10 64GB Wi-Fi"));
    let ipad_10_9 = recognize(&bound_listing(81, "iPad 10.9 64GB Wi-Fi"));
    for (name, identity) in [
        ("pro m1 11", &pro_m1_11),
        ("pro m2 11", &pro_m2_11),
        ("pro m1 12.9", &pro_m1_129),
        ("ipad 10", &ipad_10),
        ("ipad 10.9", &ipad_10_9),
    ] {
        assert_eq!(identity.product_type, "tablet", "{name}: {:?}", identity);
        assert!(identity.comparable(), "{name}: {:?}", identity.exclusion);
        assert!(identity.model_key.is_some(), "{name}: {:?}", identity);
    }
    assert_ne!(pro_m1_11.model_key, pro_m2_11.model_key);
    assert_ne!(pro_m1_11.model_key, pro_m1_129.model_key);
    assert_eq!(ipad_10.model_key, ipad_10_9.model_key);
    assert!(exact_match(&pro_m1_11, &pro_m2_11).is_err());
    assert!(exact_match(&pro_m1_11, &pro_m1_129).is_err());
    assert!(exact_match(&pro_m1_11, &pro_m1_11).is_ok());
}
