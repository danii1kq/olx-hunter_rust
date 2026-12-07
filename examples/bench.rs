//! Local pipeline micro-benchmark used for the Python/Rust comparison in the README.
//!
//! Run with: `cargo run --release --example bench`

use std::time::Instant;

use chrono::{Duration, Utc};
use olx_hunter::analysis::{cache_key, payload_for};
use olx_hunter::config::Config;
use olx_hunter::listing::{Listing, filter_reason};
use serde_json::{Value, json};

const ITEMS: usize = 20_000;

fn main() {
    let config = Config::from_toml(
        "query = \"ThinkPad T14\"\ncity = \"Алматы\"\nmax_price_kzt = 200000\nreference_price_kzt = 230000\n",
    )
    .expect("benchmark config is valid");
    let now = Utc::now();
    let items: Vec<Value> = (0..ITEMS)
        .map(|index| {
            json!({
                "url": format!("https://www.olx.kz/d/obyavlenie/thinkpad-t14-ID{index}.html"),
                "title": format!("Lenovo ThinkPad T14 16GB SSD 512 #{index}"),
                "price_kzt": 150_000 + (index as i64 % 50) * 1000,
                "city": "Алматы",
                "published_at": (now - Duration::hours(index as i64 % 10)).to_rfc3339(),
                "description": "Рабочий ноутбук, звоните +7 777 123 45 67, почта seller@example.com ".repeat(3),
                "attributes": {"ram_gb": 16, "ssd_gb": 512, "state": "used"},
            })
        })
        .collect();

    let process = || {
        let mut kept = 0usize;
        for raw in &items {
            let listing = Listing::from_value(raw).expect("generated listing is valid");
            if filter_reason(&listing, &config, now, Some(now), false).is_none() {
                let payload = payload_for(&listing, &config);
                let _ = cache_key(&payload, &config.ai.model);
                kept += 1;
            }
        }
        kept
    };
    for raw in items.iter().take(200) {
        let listing = Listing::from_value(raw).expect("generated listing is valid");
        if filter_reason(&listing, &config, now, Some(now), false).is_none() {
            let payload = payload_for(&listing, &config);
            let _ = cache_key(&payload, &config.ai.model);
        }
    }
    let started = Instant::now();
    let kept = process();
    let seconds = started.elapsed().as_secs_f64();
    println!(
        "{}",
        json!({
            "items": ITEMS,
            "kept": kept,
            "seconds": seconds,
            "per_second": ITEMS as f64 / seconds,
        })
    );
}
