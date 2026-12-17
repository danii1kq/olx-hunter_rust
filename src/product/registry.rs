//! Explicit rules for all 88 leaf categories of the OLX Electronics tree.

use once_cell::sync::Lazy;
use regex::Regex;

use super::normalize::lower;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Phones,
    Computers,
    Laptops,
    Tablets,
    Gaming,
    Audio,
    Cameras,
    TvVideo,
    Home,
    Kitchen,
    Climate,
    PersonalCare,
    Accessories,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Handler {
    Phones,
    Tablets,
    Laptops,
    Computers,
    Components,
    Gaming,
    Displays,
    Audio,
    Cameras,
    Appliances,
    Climate,
    PersonalCare,
    Accessories,
    Other,
}

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CategoryRule {
    pub category_id: i64,
    pub section: Section,
    pub handler: Handler,
    pub product_type: &'static str,
    pub required_specs: &'static [&'static str],
    pub exclusions: &'static [&'static str],
}

const fn entry(
    category_id: i64,
    section: Section,
    handler: Handler,
    product_type: &'static str,
    required_specs: &'static [&'static str],
    exclusions: &'static [&'static str],
) -> CategoryRule {
    CategoryRule {
        category_id,
        section,
        handler,
        product_type,
        required_specs,
        exclusions,
    }
}

const fn reg(category_id: i64) -> &'static [&'static str] {
    match category_id {
        85 | 81 | 1501 => &["model", "storage"],
        101 => &["model", "storage"],
        75 => &["diagonal", "resolution"],
        78 => &["cpu", "gpu", "ram", "storage"],
        80 => &["model", "cpu", "ram", "storage"],
        83 => &["diagonal", "refresh"],
        458 => &["component_type"],
        476 => &["storage", "model"],
        1495 | 1473 | 1503 | 3051 | 424 | 435 | 442 | 484 | 1497 | 1505 | 401 => {
            &["accessory_type", "compatibility"]
        }
        73
        | 88
        | 430
        | 431
        | 432
        | 433
        | 434
        | 441
        | 450
        | 72
        | 404
        | 405
        | 409
        | 410
        | 413
        | 414
        | 415
        | 416
        | 419
        | 421
        | 426
        | 428
        | 466
        | 480
        | 1431
        | 1491
        | 1507
        | 84
        | 76
        | 370..=389
        | 391..=394
        | 3045
        | 3048..=3050
        | 3052..=3057 => &["model"],
        1509 => &["resolution"],
        3046 => &["btu"],
        453 => &["cpu", "ram", "storage"],
        102 | 1161 => &["model", "platform"],
        _ => &[],
    }
}

pub fn rule(category_id: i64) -> Option<CategoryRule> {
    Some(match category_id {
        72 => entry(
            72,
            Section::Audio,
            Handler::Audio,
            "mp3_player",
            reg(72),
            &["accessory_or_parts"],
        ),
        73 => entry(
            73,
            Section::Cameras,
            Handler::Cameras,
            "camera",
            reg(73),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        75 => entry(
            75,
            Section::TvVideo,
            Handler::Displays,
            "tv",
            reg(75),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        76 => entry(
            76,
            Section::Home,
            Handler::Appliances,
            "other_home_appliance",
            reg(76),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        78 => entry(
            78,
            Section::Computers,
            Handler::Computers,
            "desktop_pc",
            reg(78),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        80 => entry(
            80,
            Section::Laptops,
            Handler::Laptops,
            "laptop",
            reg(80),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        81 => entry(
            81,
            Section::Tablets,
            Handler::Tablets,
            "tablet",
            reg(81),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        83 => entry(
            83,
            Section::Computers,
            Handler::Displays,
            "monitor",
            reg(83),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        84 => entry(
            84,
            Section::Computers,
            Handler::Computers,
            "other_computer",
            reg(84),
            &["accessory_or_parts"],
        ),
        85 => entry(
            85,
            Section::Phones,
            Handler::Phones,
            "smartphone",
            reg(85),
            &["accessory_or_parts", "damaged_or_bait", "replica"],
        ),
        86 => entry(
            86,
            Section::Phones,
            Handler::Other,
            "sim_tariff",
            reg(86),
            &["non_comparable"],
        ),
        88 => entry(
            88,
            Section::Phones,
            Handler::Phones,
            "radio",
            reg(88),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        101 => entry(
            101,
            Section::Gaming,
            Handler::Gaming,
            "console",
            reg(101),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        102 => entry(
            102,
            Section::Gaming,
            Handler::Gaming,
            "game",
            reg(102),
            &["accessory_or_parts"],
        ),
        103 => entry(
            103,
            Section::Gaming,
            Handler::Other,
            "game_account",
            reg(103),
            &["non_comparable"],
        ),
        370 => entry(
            370,
            Section::Kitchen,
            Handler::Appliances,
            "refrigerator",
            reg(370),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        371 => entry(
            371,
            Section::Kitchen,
            Handler::Appliances,
            "microwave",
            reg(371),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        372 => entry(
            372,
            Section::Kitchen,
            Handler::Appliances,
            "stove",
            reg(372),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        373 => entry(
            373,
            Section::Kitchen,
            Handler::Appliances,
            "kettle",
            reg(373),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        374 => entry(
            374,
            Section::Kitchen,
            Handler::Appliances,
            "coffee_machine",
            reg(374),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        375 => entry(
            375,
            Section::Kitchen,
            Handler::Appliances,
            "food_processor",
            reg(375),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        376 => entry(
            376,
            Section::Kitchen,
            Handler::Appliances,
            "multicooker",
            reg(376),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        378 => entry(
            378,
            Section::Kitchen,
            Handler::Appliances,
            "bread_maker",
            reg(378),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        380 => entry(
            380,
            Section::Kitchen,
            Handler::Appliances,
            "dishwasher",
            reg(380),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        381 => entry(
            381,
            Section::Kitchen,
            Handler::Appliances,
            "range_hood",
            reg(381),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        382 => entry(
            382,
            Section::Kitchen,
            Handler::Appliances,
            "other_kitchen_appliance",
            reg(382),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        384 => entry(
            384,
            Section::Home,
            Handler::Appliances,
            "vacuum_cleaner",
            reg(384),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        385 => entry(
            385,
            Section::Home,
            Handler::Appliances,
            "iron",
            reg(385),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        386 => entry(
            386,
            Section::Home,
            Handler::Appliances,
            "washing_machine",
            reg(386),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        387 => entry(
            387,
            Section::Home,
            Handler::Appliances,
            "sewing_machine",
            reg(387),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        388 => entry(
            388,
            Section::Home,
            Handler::Appliances,
            "knitting_machine",
            reg(388),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        389 => entry(
            389,
            Section::Home,
            Handler::Appliances,
            "water_filter",
            reg(389),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        391 => entry(
            391,
            Section::PersonalCare,
            Handler::PersonalCare,
            "shaver_trimmer",
            reg(391),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        392 => entry(
            392,
            Section::PersonalCare,
            Handler::PersonalCare,
            "hair_dryer",
            reg(392),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        393 => entry(
            393,
            Section::PersonalCare,
            Handler::PersonalCare,
            "scales",
            reg(393),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        394 => entry(
            394,
            Section::PersonalCare,
            Handler::PersonalCare,
            "other_personal_care",
            reg(394),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        401 => entry(
            401,
            Section::Accessories,
            Handler::Accessories,
            "electronics_accessory",
            reg(401),
            &["damaged_or_bait", "replica"],
        ),
        404 => entry(
            404,
            Section::Audio,
            Handler::Audio,
            "headphones",
            reg(404),
            &["accessory_or_parts", "damaged_or_bait", "replica"],
        ),
        405 => entry(
            405,
            Section::Audio,
            Handler::Audio,
            "portable_speaker",
            reg(405),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        409 => entry(
            409,
            Section::Audio,
            Handler::Audio,
            "car_stereo",
            reg(409),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        410 => entry(
            410,
            Section::Audio,
            Handler::Audio,
            "radio_receiver",
            reg(410),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        413 => entry(
            413,
            Section::Audio,
            Handler::Audio,
            "music_center",
            reg(413),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        414 => entry(
            414,
            Section::Audio,
            Handler::Audio,
            "speakers",
            reg(414),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        415 => entry(
            415,
            Section::Audio,
            Handler::Audio,
            "amplifier",
            reg(415),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        416 => entry(
            416,
            Section::Audio,
            Handler::Audio,
            "turntable",
            reg(416),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        419 => entry(
            419,
            Section::Audio,
            Handler::Audio,
            "other_audio",
            reg(419),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        421 => entry(
            421,
            Section::TvVideo,
            Handler::Displays,
            "media_player",
            reg(421),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        424 => entry(
            424,
            Section::TvVideo,
            Handler::Accessories,
            "tv_accessory",
            reg(424),
            &["damaged_or_bait"],
        ),
        426 => entry(
            426,
            Section::TvVideo,
            Handler::Displays,
            "satellite_tv",
            reg(426),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        428 => entry(
            428,
            Section::TvVideo,
            Handler::Displays,
            "other_tv",
            reg(428),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        430 => entry(
            430,
            Section::Cameras,
            Handler::Cameras,
            "film_camera",
            reg(430),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        431 => entry(
            431,
            Section::Cameras,
            Handler::Cameras,
            "camcorder",
            reg(431),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        432 => entry(
            432,
            Section::Cameras,
            Handler::Cameras,
            "lens",
            reg(432),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        433 => entry(
            433,
            Section::Cameras,
            Handler::Cameras,
            "tripod",
            reg(433),
            &["accessory_or_parts"],
        ),
        434 => entry(
            434,
            Section::Cameras,
            Handler::Cameras,
            "flash",
            reg(434),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        435 => entry(
            435,
            Section::Cameras,
            Handler::Accessories,
            "camera_accessory",
            reg(435),
            &["damaged_or_bait"],
        ),
        441 => entry(
            441,
            Section::Cameras,
            Handler::Cameras,
            "optics",
            reg(441),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        442 => entry(
            442,
            Section::Phones,
            Handler::Accessories,
            "phone_accessory",
            reg(442),
            &["damaged_or_bait"],
        ),
        450 => entry(
            450,
            Section::Phones,
            Handler::Phones,
            "landline_phone",
            reg(450),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        453 => entry(
            453,
            Section::Computers,
            Handler::Computers,
            "server",
            reg(453),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        458 => entry(
            458,
            Section::Computers,
            Handler::Components,
            "computer_component",
            reg(458),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        466 => entry(
            466,
            Section::Computers,
            Handler::Components,
            "peripheral",
            reg(466),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        476 => entry(
            476,
            Section::Computers,
            Handler::Components,
            "external_storage",
            reg(476),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        480 => entry(
            480,
            Section::Computers,
            Handler::Components,
            "consumable",
            reg(480),
            &["accessory_or_parts"],
        ),
        484 => entry(
            484,
            Section::Gaming,
            Handler::Accessories,
            "gaming_accessory",
            reg(484),
            &["damaged_or_bait"],
        ),
        1161 => entry(
            1161,
            Section::Gaming,
            Handler::Gaming,
            "game",
            reg(1161),
            &["accessory_or_parts"],
        ),
        1431 => entry(
            1431,
            Section::Other,
            Handler::Other,
            "other_electronics",
            reg(1431),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        1473 => entry(
            1473,
            Section::Phones,
            Handler::Accessories,
            "phone_part",
            reg(1473),
            &["damaged_or_bait"],
        ),
        1491 => entry(
            1491,
            Section::Cameras,
            Handler::Cameras,
            "action_camera",
            reg(1491),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        1495 => entry(
            1495,
            Section::Laptops,
            Handler::Accessories,
            "laptop_part",
            reg(1495),
            &["damaged_or_bait"],
        ),
        1497 => entry(
            1497,
            Section::Laptops,
            Handler::Accessories,
            "laptop_accessory",
            reg(1497),
            &["damaged_or_bait"],
        ),
        1501 => entry(
            1501,
            Section::Tablets,
            Handler::Tablets,
            "ebook",
            reg(1501),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        1503 => entry(
            1503,
            Section::Tablets,
            Handler::Accessories,
            "tablet_part",
            reg(1503),
            &["damaged_or_bait"],
        ),
        1505 => entry(
            1505,
            Section::Tablets,
            Handler::Accessories,
            "tablet_accessory",
            reg(1505),
            &["damaged_or_bait"],
        ),
        1507 => entry(
            1507,
            Section::Tablets,
            Handler::Tablets,
            "graphics_tablet",
            reg(1507),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        1509 => entry(
            1509,
            Section::TvVideo,
            Handler::Displays,
            "projector",
            reg(1509),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3045 => entry(
            3045,
            Section::Climate,
            Handler::Climate,
            "fan",
            reg(3045),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3046 => entry(
            3046,
            Section::Climate,
            Handler::Climate,
            "air_conditioner",
            reg(3046),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3048 => entry(
            3048,
            Section::Climate,
            Handler::Climate,
            "air_purifier",
            reg(3048),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3049 => entry(
            3049,
            Section::Climate,
            Handler::Climate,
            "humidifier",
            reg(3049),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3050 => entry(
            3050,
            Section::Climate,
            Handler::Climate,
            "thermometer",
            reg(3050),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3051 => entry(
            3051,
            Section::Climate,
            Handler::Accessories,
            "climate_part",
            reg(3051),
            &["damaged_or_bait"],
        ),
        3052 => entry(
            3052,
            Section::Climate,
            Handler::Climate,
            "other_climate",
            reg(3052),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3053 => entry(
            3053,
            Section::Climate,
            Handler::Climate,
            "heater",
            reg(3053),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3054 => entry(
            3054,
            Section::Climate,
            Handler::Climate,
            "heater",
            reg(3054),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3055 => entry(
            3055,
            Section::Climate,
            Handler::Climate,
            "heater",
            reg(3055),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3056 => entry(
            3056,
            Section::Climate,
            Handler::Climate,
            "heater",
            reg(3056),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        3057 => entry(
            3057,
            Section::Climate,
            Handler::Climate,
            "heater",
            reg(3057),
            &["accessory_or_parts", "damaged_or_bait"],
        ),
        _ => return None,
    })
}

pub fn is_electronics_leaf(id: i64) -> bool {
    let Some(category) = crate::categories::by_id(id) else {
        return false;
    };
    if !category.path.starts_with("elektronika") {
        return false;
    }
    !crate::categories::all()
        .iter()
        .any(|other| other.parent_id == id)
}

/// All 88 explicit rules in the Electronics subtree.
pub fn all_rules() -> Vec<CategoryRule> {
    crate::categories::all()
        .iter()
        .filter(|category| is_electronics_leaf(category.id))
        .filter_map(|category| rule(category.id))
        .collect()
}

pub fn handler_for_type(product_type: &str) -> Handler {
    match product_type {
        "smartphone" | "feature_phone" | "radio" | "landline_phone" => Handler::Phones,
        "tablet" | "ebook" | "graphics_tablet" => Handler::Tablets,
        "laptop" => Handler::Laptops,
        "desktop_pc" | "server" | "other_computer" => Handler::Computers,
        "gpu" | "cpu" | "motherboard" | "ram" | "ssd" | "hdd" | "psu" | "cooling"
        | "external_storage" | "peripheral" | "consumable" | "computer_component" | "storage" => {
            Handler::Components
        }
        "console" | "game" => Handler::Gaming,
        "monitor" | "tv" | "projector" | "media_player" | "satellite_tv" | "other_tv" => {
            Handler::Displays
        }
        "headphones" | "portable_speaker" | "car_stereo" | "radio_receiver" | "music_center"
        | "speakers" | "amplifier" | "turntable" | "mp3_player" | "other_audio" => Handler::Audio,
        "camera" | "film_camera" | "camcorder" | "lens" | "flash" | "tripod" | "optics"
        | "action_camera" => Handler::Cameras,
        "refrigerator"
        | "washing_machine"
        | "vacuum_cleaner"
        | "iron"
        | "sewing_machine"
        | "knitting_machine"
        | "water_filter"
        | "other_home_appliance"
        | "microwave"
        | "stove"
        | "kettle"
        | "coffee_machine"
        | "food_processor"
        | "multicooker"
        | "bread_maker"
        | "dishwasher"
        | "range_hood"
        | "other_kitchen_appliance" => Handler::Appliances,
        "air_conditioner" | "heater" | "fan" | "air_purifier" | "humidifier" | "thermometer"
        | "other_climate" => Handler::Climate,
        "shaver_trimmer" | "hair_dryer" | "scales" | "other_personal_care" => Handler::PersonalCare,
        "electronics_accessory"
        | "phone_accessory"
        | "phone_part"
        | "laptop_accessory"
        | "laptop_part"
        | "tablet_accessory"
        | "tablet_part"
        | "tv_accessory"
        | "gaming_accessory"
        | "camera_accessory"
        | "climate_part"
        | "accessory"
        | "part" => Handler::Accessories,
        _ => Handler::Other,
    }
}

pub fn requirements_for_type(product_type: &str) -> &'static [&'static str] {
    for category in crate::categories::all() {
        if is_electronics_leaf(category.id)
            && let Some(rule) = rule(category.id)
            && rule.product_type == product_type
        {
            return rule.required_specs;
        }
    }
    match product_type {
        "gpu" => &["model", "vram"],
        "cpu" => &["model"],
        "monitor" | "tv" => &["diagonal"],
        "console" => &["model", "storage"],
        "game" => &["model", "platform"],
        "sim_tariff" | "game_account" | "non_comparable" => &[],
        _ => &["model"],
    }
}

/// A concrete OLX leaf used for a background market search when the original
/// listing had no category_id. Category 458 is the shared components node.
pub fn default_category_id(product_type: &str) -> Option<i64> {
    Some(match product_type {
        "smartphone" | "feature_phone" => 85,
        "radio" => 88,
        "landline_phone" => 450,
        "tablet" => 81,
        "ebook" => 1501,
        "graphics_tablet" => 1507,
        "laptop" => 80,
        "desktop_pc" => 78,
        "server" => 453,
        "other_computer" => 84,
        "gpu" | "cpu" | "motherboard" | "ram" | "ssd" | "hdd" | "psu" | "cooling"
        | "computer_component" | "storage" => 458,
        "external_storage" => 476,
        "peripheral" => 466,
        "consumable" => 480,
        "monitor" => 83,
        "console" => 101,
        "game" => 102,
        "tv" => 75,
        "projector" => 1509,
        "media_player" => 421,
        "satellite_tv" => 426,
        "other_tv" => 428,
        "headphones" => 404,
        "portable_speaker" => 405,
        "car_stereo" => 409,
        "radio_receiver" => 410,
        "music_center" => 413,
        "speakers" => 414,
        "amplifier" => 415,
        "turntable" => 416,
        "mp3_player" => 72,
        "other_audio" => 419,
        "camera" => 73,
        "film_camera" => 430,
        "camcorder" => 431,
        "lens" => 432,
        "flash" => 434,
        "tripod" => 433,
        "optics" => 441,
        "action_camera" => 1491,
        "refrigerator" => 370,
        "washing_machine" => 386,
        "vacuum_cleaner" => 384,
        "iron" => 385,
        "sewing_machine" => 387,
        "knitting_machine" => 388,
        "water_filter" => 389,
        "other_home_appliance" => 76,
        "microwave" => 371,
        "stove" => 372,
        "kettle" => 373,
        "coffee_machine" => 374,
        "food_processor" => 375,
        "multicooker" => 376,
        "bread_maker" => 378,
        "dishwasher" => 380,
        "range_hood" => 381,
        "other_kitchen_appliance" => 382,
        "air_conditioner" => 3046,
        "heater" => 3057,
        "fan" => 3045,
        "air_purifier" => 3048,
        "humidifier" => 3049,
        "thermometer" => 3050,
        "other_climate" => 3052,
        "shaver_trimmer" => 391,
        "hair_dryer" => 392,
        "scales" => 393,
        "other_personal_care" => 394,
        "electronics_accessory" | "phone_accessory" | "accessory" => 442,
        "phone_part" => 1473,
        "laptop_accessory" => 1497,
        "laptop_part" => 1495,
        "tablet_accessory" => 1505,
        "tablet_part" => 1503,
        "tv_accessory" => 424,
        "gaming_accessory" => 484,
        "camera_accessory" => 435,
        "climate_part" => 3051,
        "part" => 1473,
        "other_electronics" => 1431,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleHint {
    pub product_type: &'static str,
    /// True when the title explicitly names the object type, not merely a
    /// brand or a model pattern. Only explicit hints may override a non-generic
    /// OLX category.
    pub explicit: bool,
}

fn has(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

fn word(text: &str, words: &[&str]) -> bool {
    text.split(|character: char| !character.is_alphanumeric())
        .any(|token| words.contains(&token))
}

/// Resolves the product type from the title alone. Deliberately avoids
/// mapping multi-product brands such as Samsung, Sony or Xiaomi to phones.
pub fn title_hint(title: &str) -> Option<TitleHint> {
    let text = lower(title);
    let hint = |product_type: &'static str, explicit: bool| {
        Some(TitleHint {
            product_type,
            explicit,
        })
    };

    // Digital goods that have no comparable second-hand market.
    if has(
        &text,
        &[
            "сим-карт",
            "сим карт",
            "sim-карт",
            "sim карт",
            "тариф",
            "игровой аккаунт",
            "аккаунт",
            "персонаж",
            "прокачк",
            "буст",
        ],
    ) {
        return hint("sim_tariff", true);
    }
    // Explicit accessories before phones: "чехол для iPhone 15" is a case.
    let bonus_context = has(&text, &["в подарок", "в комплекте", "подарок"]);
    if !bonus_context
        && has(
            &text,
            &[
                "чехол",
                "защитное стекло",
                "пленка для",
                "плё́нка для",
                "кабель для",
                "переходник",
                "док-станц",
                "док станц",
                "зарядное устройство",
                "аккумулятор для",
                "батарея для",
                "дисплей для",
                "экран для",
                "дисплей на",
                "экран на",
            ],
        )
    {
        return hint("phone_accessory", true);
    }
    if !bonus_context
        && has(
            &text,
            &[
                "запчаст",
                "аксессуар",
                "рюкзак для ноутбука",
                "сумка для ноутбука",
                "блок питания для ноутбука",
                "клавиатура для ноутбука",
                "матрица для ноутбука",
            ],
        )
    {
        return hint("phone_part", true);
    }
    if has(
        &text,
        &[
            "графический планшет",
            "графический планшет",
            "wacom",
            "huion",
            "xp-pen",
            "gaomon",
        ],
    ) {
        return hint("graphics_tablet", true);
    }
    if has(
        &text,
        &[
            "электронная книга",
            "электронная книжка",
            "kindle",
            "pocketbook",
            "onyx boox",
            "boox",
            "kobo",
        ],
    ) {
        return hint("ebook", true);
    }
    if (text.contains("galaxy tab")
        || has(
            &text,
            &[
                "ipad",
                "планшет",
                "tablet",
                "xiaomi pad",
                "matepad",
                "honor pad",
            ],
        ))
        && !has(&text, &["планшет для рисования", "графический"])
    {
        return hint("tablet", true);
    }
    if has(&text, &["сервер", "server"]) {
        return hint("server", true);
    }
    // Prebuilt computers before laptops/GPUs: "Игровой компьютер RTX 4060"
    // and "Системный блок" are complete computers, not GPUs or laptops.
    if has(
        &text,
        &[
            "игровой компьютер",
            "системный блок",
            "готовый пк",
            "готовый компьютер",
            "сборка пк",
            "компьютер игровой",
            "моноблок",
        ],
    ) || word(&text, &["пк", "компьютер"])
    {
        return hint("desktop_pc", true);
    }
    // A component explicitly titled "Видеокарта для ноутбука ..." is a GPU,
    // not a laptop. Other mentions of "видеокарта" inside a laptop title are
    // left to the laptop parser through the non-explicit hint.
    if has(&text, &["видеокарта", "graphics card"]) || text.contains(" gpu") {
        let mobile_or_pc = has(
            &text,
            &[
                "для ноутбук",
                "ноутбуч",
                "mobile",
                "для пк",
                "в системный блок",
            ],
        );
        return hint("gpu", !mobile_or_pc);
    }
    // Controllers are accessories even when the title mentions PlayStation.
    if has(
        &text,
        &[
            "геймпад",
            "джойстик",
            "контроллер для",
            "руль для",
            "dualsense",
            "dualshock",
        ],
    ) {
        return hint("gaming_accessory", true);
    }
    // A game explicitly titled "Игра для PlayStation 5" is a game, not a
    // console; the platform belongs in its specs.
    if has(
        &text,
        &[
            "игра для",
            "игры для",
            "игровая кассета",
            "диск для",
            "game for",
        ],
    ) {
        return hint("game", true);
    }
    // Consoles and games.
    if has(
        &text,
        &[
            "playstation",
            "ps5",
            "ps4",
            "ps3",
            "ps2",
            "psp",
            "xbox",
            "nintendo",
            "steam deck",
            "приставка",
            "игровая консоль",
            "консоль",
        ],
    ) {
        return hint("console", true);
    }
    // Laptops before GPUs/components: "Lenovo Legion 5 RTX 4060 16/512"
    // is a laptop unless the title explicitly named a desktop above.
    if has(
        &text,
        &[
            "ноутбук",
            "ультрабук",
            "ultrabook",
            "macbook",
            "thinkpad",
            "ideapad",
            "legion",
            "zenbook",
            "vivobook",
            "aspire",
            "pavilion",
            "latitude",
            "inspiron",
            "thinkbook",
            "redmibook",
            "huawei matebook",
            "matebook",
        ],
    ) {
        return hint("laptop", true);
    }
    // Cameras before phone: "камера" / "экшн-камера".
    if has(
        &text,
        &[
            "экшн-камера",
            "экшн камера",
            "gopro",
            "dji osmo",
            "insta360",
        ],
    ) {
        return hint("action_camera", true);
    }
    if has(&text, &["видеокамера", "камкордер", "camcorder"]) {
        return hint("camcorder", true);
    }
    if has(&text, &["объектив", "lens "]) || text.starts_with("lens") {
        return hint("lens", true);
    }
    if has(
        &text,
        &[
            "пленочный фотоаппарат",
            "пленочная камера",
            "пленочный canon",
            "пленочный nikon",
        ],
    ) {
        return hint("film_camera", true);
    }
    if has(
        &text,
        &["бинокль", "телескоп", "монокуляр", "подзорная труба"],
    ) {
        return hint("optics", true);
    }
    if has(
        &text,
        &[
            "фотоаппарат",
            "зеркальный",
            "беззеркальн",
            "canon eos",
            "nikon ",
            "sony a7",
            "sony a6000",
            "fujifilm x",
        ],
    ) {
        return hint("camera", true);
    }
    // TV / video.
    if has(&text, &["монитор", "monitor"]) {
        return hint("monitor", true);
    }
    if has(
        &text,
        &["телевизор", "smart tv", "smart-tv", "oled tv", "qled tv"],
    ) || word(&text, &["tv"])
    {
        return hint("tv", true);
    }
    if has(&text, &["проектор", "projector"]) {
        return hint("projector", true);
    }
    if has(
        &text,
        &[
            "dvd плеер",
            "dvd-плеер",
            "медиаплеер",
            "медиа плеер",
            "tv box",
            "тв приставка",
            "тв-приставка",
        ],
    ) {
        return hint("media_player", true);
    }
    if has(&text, &["спутников", "satellite", "тюнер"]) {
        return hint("satellite_tv", true);
    }
    // Audio.
    if has(
        &text,
        &[
            "наушники",
            "airpods",
            "headphones",
            "earbuds",
            "tws",
            "гарнитура",
        ],
    ) {
        return hint("headphones", true);
    }
    if has(
        &text,
        &[
            "портативная колонка",
            "колонка",
            "jbl",
            "marshall",
            "саундбар",
            "soundbar",
            "speaker",
            "бо́чка",
            "бочка",
        ],
    ) {
        return hint("portable_speaker", true);
    }
    if has(
        &text,
        &["акустическая система", "акустика", "колонки", "speakers"],
    ) {
        return hint("speakers", true);
    }
    if has(&text, &["усилитель", "ресивер", "amplifier", "receiver"]) {
        return hint("amplifier", true);
    }
    if has(&text, &["проигрыватель", "вертушка", "turntable", "винил"]) {
        return hint("turntable", true);
    }
    if has(&text, &["магнитола", "автомагнитола", "car stereo"]) {
        return hint("car_stereo", true);
    }
    if has(&text, &["музыкальный центр", "music center"]) {
        return hint("music_center", true);
    }
    if has(&text, &["радиоприемник", "радиоприёмник", "радио "]) {
        return hint("radio", true);
    }
    if has(&text, &["mp3", "mp3-плеер"]) {
        return hint("mp3_player", true);
    }
    // Smartphones and phones: explicit words or phone-specific model lines.
    static PHONE_MODEL_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r"(?i)(?:\biphone\b|\b(?:galaxy|samsung)\s+[safmz]\s*\d|\bgalaxy\s+note\b|\bredmi\b|\bpoco\b|\bpixel\s+\d|\bgoogle\s+pixel\b|\bhonor\s+\d|\bhuawei\s+p\d|\boppo\s+[a-z]?\d|\bvivo\s+[a-z]?\d|\brealme\b)").expect("valid regex")
    });
    if has(&text, &["рация", "радиостанция", "walkie"]) {
        return hint("radio", true);
    }
    if has(
        &text,
        &["стационарный телефон", "проводной телефон", "landline"],
    ) {
        return hint("landline_phone", true);
    }
    let latin_model = super::normalize::latin_text(title);
    if has(&text, &["смартфон", "мобильный телефон", "телефон"])
        || PHONE_MODEL_RE.is_match(&latin_model)
    {
        return hint("smartphone", true);
    }
    // Computer components.
    if has(
        &text,
        &[
            "видеокарта",
            "graphics card",
            "geforce",
            "radeon rx",
            "nvidia rtx",
            " gpu",
        ],
    ) {
        return hint("gpu", true);
    }
    static GPU_MODEL_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)\b(?:rtx|gtx|rx)\s*[-]?\s*\d{3,4}\b").expect("valid regex"));
    if GPU_MODEL_RE.is_match(&text) {
        return hint("gpu", false);
    }
    if has(&text, &["материнская плата", "motherboard", "материнка"]) {
        return hint("motherboard", true);
    }
    if has(&text, &["оперативная память", "озу", "ram"]) {
        return hint("ram", true);
    }
    if has(&text, &["процессор", "cpu", "ryzen", "core i"]) {
        return hint("cpu", true);
    }
    if has(&text, &["блок питания", "psu"]) {
        return hint("psu", true);
    }
    if has(&text, &["жесткий диск", "жёсткий диск", "hdd"]) {
        return hint("hdd", true);
    }
    if has(&text, &["ssd", "nvme", "твердотельн"]) {
        return hint("ssd", true);
    }
    if has(
        &text,
        &["система охлаждения", "кулер", "водянка", "охлаждение"],
    ) {
        return hint("cooling", true);
    }
    if has(
        &text,
        &["внешний диск", "внешний ssd", "флешка", "flash drive"],
    ) {
        return hint("external_storage", true);
    }
    if has(
        &text,
        &[
            "клавиатура",
            "мышь",
            "мышка",
            "микрофон",
            "веб-камера",
            "веб камера",
            "коврик",
        ],
    ) {
        return hint("peripheral", true);
    }
    if has(
        &text,
        &["картридж", "тонер", "чернила", "бумага для принтера"],
    ) {
        return hint("consumable", true);
    }
    // Appliances.
    if has(&text, &["холодильник", "fridge", "refrigerator"]) {
        return hint("refrigerator", true);
    }
    if has(&text, &["стиральная машина", "стиральн", "washer"]) {
        return hint("washing_machine", true);
    }
    if has(&text, &["пылесос", "vacuum", "roomba"]) {
        return hint("vacuum_cleaner", true);
    }
    if has(&text, &["посудомоечн", "dishwasher"]) {
        return hint("dishwasher", true);
    }
    if has(&text, &["микроволнов", "microwave"]) {
        return hint("microwave", true);
    }
    if has(&text, &["хлебопечк", "bread maker"]) {
        return hint("bread_maker", true);
    }
    if has(&text, &["мультиварк", "пароварк", "multicooker"]) {
        return hint("multicooker", true);
    }
    if has(&text, &["кофеварк", "кофемашин", "кофемолк", "coffee"]) {
        return hint("coffee_machine", true);
    }
    if has(&text, &["электрочайник", "чайник", "kettle"]) {
        return hint("kettle", true);
    }
    if has(&text, &["утюг", "iron "]) {
        return hint("iron", true);
    }
    if has(&text, &["вытяжк", "range hood"]) {
        return hint("range_hood", true);
    }
    if has(&text, &["плита", "духовк", "stove", "oven"]) {
        return hint("stove", true);
    }
    if has(&text, &["швейная", "оверлок", "sewing"]) {
        return hint("sewing_machine", true);
    }
    if has(&text, &["вязальн", "knitting"]) {
        return hint("knitting_machine", true);
    }
    if has(&text, &["фильтр для воды", "водоочистител", "water filter"]) {
        return hint("water_filter", true);
    }
    if has(&text, &["кухонный комбайн", "блендер", "food processor"]) {
        return hint("food_processor", true);
    }
    // Climate.
    if has(
        &text,
        &[
            "кондиционер",
            "сплит-систем",
            "сплит систем",
            "air conditioner",
        ],
    ) {
        return hint("air_conditioner", true);
    }
    if has(
        &text,
        &[
            "обогреватель",
            "конвектор",
            "масляный радиатор",
            "тепловентилятор",
            "тепловая пушка",
            "тепловая завеса",
            "heater",
        ],
    ) {
        return hint("heater", true);
    }
    if has(&text, &["вентилятор", "fan "]) || text.starts_with("fan") {
        return hint("fan", true);
    }
    if has(&text, &["очиститель воздуха", "озонатор", "air purifier"]) {
        return hint("air_purifier", true);
    }
    if has(&text, &["увлажнитель", "humidifier"]) {
        return hint("humidifier", true);
    }
    if has(&text, &["термометр", "гигрометр", "thermometer"]) {
        return hint("thermometer", true);
    }
    // Personal care.
    if has(
        &text,
        &[
            "бритва",
            "электробритва",
            "триммер",
            "машинка для стрижки",
            "эпилятор",
            "shaver",
            "trimmer",
        ],
    ) {
        return hint("shaver_trimmer", true);
    }
    if has(&text, &["фен", "стайлер", "hair dryer", "hairdryer"]) {
        return hint("hair_dryer", true);
    }
    if has(&text, &["весы", "scales"]) {
        return hint("scales", true);
    }
    // Other electronics.
    if has(
        &text,
        &[
            "смарт-час",
            "smart watch",
            "smartwatch",
            "apple watch",
            "galaxy watch",
            "фитнес-браслет",
            "mi band",
            "huawei watch",
        ],
    ) {
        return hint("smartwatch", true);
    }
    if has(
        &text,
        &[
            "роутер",
            "маршрутизатор",
            "wi-fi роутер",
            "wifi роутер",
            "модем",
            "router",
        ],
    ) {
        return hint("router", true);
    }
    if has(&text, &["ибп", "ups", "бесперебойник"]) {
        return hint("ups", true);
    }
    None
}
