use super::*;
use chrono::Utc;
use serde_json::json;
use std::collections::BTreeMap;

fn temp_db() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hunter.sqlite3");
    (dir, path)
}

fn s24_listing(id: i64, price: i64) -> Listing {
    let mut attributes = BTreeMap::new();
    attributes.insert("state".into(), json!("Б/у"));
    attributes.insert("capacity".into(), json!("128 Гб"));
    attributes.insert("mobile_phone_manufacturer".into(), json!("Samsung"));
    Listing {
        url: format!("https://www.olx.kz/d/obyavlenie/offer-ID{id}.html"),
        title: "Samsung Galaxy S24 128GB".into(),
        price_kzt: Some(price),
        city: Some("Алматы".into()),
        published_at: Some(Utc::now()),
        description: String::new(),
        attributes,
        category_id: Some(85),
        seller_id: Some(format!("seller-{id}")),
        ..Default::default()
    }
}

fn assessment_json(status: &str, median: Option<i64>, expires_at: &str) -> String {
    let market = crate::market::MarketAssessment {
        version: crate::market::MARKET_VERSION,
        status: status.into(),
        stats: median.map(|median| crate::market::MarketStats {
            median,
            low: median - 10_000,
            high: median + 10_000,
            count: 9,
            scope: "model_memory_city".into(),
            comparability: "medium".into(),
        }),
        found: if status == "ok" { 9 } else { 0 },
        required: 8,
        model_key: Some("smartphone:samsung:galaxy_s:24|storage=128".into()),
        model_label: Some("Samsung Galaxy S24 · 128 ГБ".into()),
        city: "Алматы".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        source: "observations".into(),
        samples: Vec::new(),
        excluded_count: 0,
        excluded_reasons: BTreeMap::new(),
        message: None,
        target_price_kzt: None,
        delta_kzt: None,
        delta_percent: None,
        city_bucket: None,
        country_bucket: None,
        expires_at: Some(expires_at.into()),
        product_type: Some("smartphone".into()),
        identity: None,
        similar_products: Vec::new(),
        component_estimate: None,
    };
    serde_json::to_string(&market).unwrap()
}

#[test]
fn market_median_filters_and_discount_sort() {
    let (_dir, path) = temp_db();
    initialize(&path).unwrap();
    let mut connection = connect(&path).unwrap();
    let config = Config::from_toml("query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n").unwrap();
    let run_id = start_run(&mut connection, &config, None).unwrap();
    let rows = [
        (1, 150_000, Some(200_000), "2099-01-01T00:00:00Z"),
        (2, 195_000, Some(200_000), "2099-01-01T00:00:00Z"),
        (3, 180_000, Some(200_000), "2000-01-01T00:00:00Z"),
        (4, 160_000, None, "2099-01-01T00:00:00Z"),
    ];
    let mut ids = Vec::new();
    for (id, price, median, expires) in rows {
        let status = if median.is_some() {
            "ok"
        } else {
            "insufficient"
        };
        let market = assessment_json(status, median, expires);
        let listing_id = save_item_with_market(
            &mut connection,
            run_id,
            &s24_listing(id, price),
            None,
            None,
            None,
            false,
            Some(&market),
        )
        .unwrap()
        .unwrap();
        ids.push(listing_id);
    }
    drop(connection);
    let connection = connect(&path).unwrap();
    let with_median = listing_rows(
        &connection,
        &ListingQuery {
            run_id: Some(run_id),
            has_median: true,
            sort: ListingSort::Discount,
            ..Default::default()
        },
    )
    .unwrap();
    let listed: Vec<i64> = with_median.iter().map(|row| row.id).collect();
    assert_eq!(
        listed,
        vec![ids[0], ids[1]],
        "fresh reliable medians ordered by discount"
    );

    let discounted = listing_rows(
        &connection,
        &ListingQuery {
            run_id: Some(run_id),
            has_median: true,
            min_discount_percent: Some(10.0),
            sort: ListingSort::Discount,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(discounted.len(), 1);
    assert_eq!(discounted[0].id, ids[0]);
    assert_eq!(
        discounted[0]
            .market
            .as_ref()
            .unwrap()
            .stats
            .as_ref()
            .unwrap()
            .median,
        200_000
    );

    let twenty = listing_rows(
        &connection,
        &ListingQuery {
            run_id: Some(run_id),
            min_discount_percent: Some(20.0),
            sort: ListingSort::Discount,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(twenty.len(), 1);
    assert_eq!(twenty[0].id, ids[0]);

    let only_reliable_discount = listing_rows(
        &connection,
        &ListingQuery {
            run_id: Some(run_id),
            min_discount_percent: Some(1.0),
            sort: ListingSort::Discount,
            ..Default::default()
        },
    )
    .unwrap();
    let ids_found: Vec<i64> = only_reliable_discount.iter().map(|row| row.id).collect();
    assert_eq!(ids_found, vec![ids[0], ids[1]]);
}

#[test]
fn median_update_marks_stale_without_repeat_notification() {
    let (_dir, path) = temp_db();
    initialize(&path).unwrap();
    let mut connection = connect(&path).unwrap();
    let config = Config::from_toml("query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n").unwrap();
    let run_id = start_run(&mut connection, &config, None).unwrap();
    let result = r#"{"score":9,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#;
    let old_market = assessment_json("ok", Some(200_000), "2099-01-01T00:00:00Z");
    let listing_id = save_item_with_market(
        &mut connection,
        run_id,
        &s24_listing(10, 150_000),
        None,
        None,
        Some(result),
        true,
        Some(&old_market),
    )
    .unwrap()
    .unwrap();
    mark_notified(&mut connection, run_id, &[listing_id]).unwrap();
    let new_market = assessment_json("ok", Some(215_000), "2099-01-01T00:00:00Z");
    update_run_item_market(&connection, run_id, listing_id, &new_market).unwrap();
    let (stale, notified): (i64, i64) = connection
        .query_row(
            "SELECT result_stale, notified FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stale, 1);
    assert_eq!(notified, 1);
    assert!(unnotified_items(&connection, run_id).unwrap().is_empty());

    let snapshot: String = connection
        .query_row(
            "SELECT snapshot FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| row.get(0),
        )
        .unwrap();
    let market_hash = crate::market::market_json_analysis_hash(Some(&new_market));
    let snapshot_hash = hex::encode(Sha256::digest(snapshot.as_bytes()));
    let fresh = set_item(
        &mut connection,
        run_id,
        listing_id,
        None,
        Some(result),
        true,
        false,
        &market_hash,
        &snapshot_hash,
    )
    .unwrap();
    assert!(fresh);
    let (stale, notified, revision): (i64, i64, i64) = connection
        .query_row(
            "SELECT result_stale, notified, result_revision
             FROM run_items WHERE run_id=? AND listing_id=?",
            params![run_id, listing_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(stale, 0);
    assert_eq!(notified, 1, "market refresh must not renotify");
    assert_eq!(revision, i64::from(crate::analysis::ANALYSIS_REVISION));
    assert!(unnotified_items(&connection, run_id).unwrap().is_empty());
}

fn new_job(
    dedupe: &str,
    priority: i64,
    run_id: Option<i64>,
    olx_id: Option<&str>,
    url: &str,
) -> NewMarketJob {
    NewMarketJob {
        dedupe_key: dedupe.into(),
        base_model_key: "smartphone:samsung:galaxy_s:24".into(),
        model_key: "smartphone:samsung:galaxy_s:24|storage=128".into(),
        product_type: "smartphone".into(),
        category_id: Some(85),
        query: "Samsung Galaxy S24".into(),
        city: "Алматы".into(),
        listing_id: None,
        run_id,
        owner_user_id: None,
        priority,
        max_attempts: 6,
        target_snapshot: "{}".into(),
        olx_id: olx_id.map(str::to_string),
        listing_url: url.into(),
    }
}

#[test]
fn persistent_market_jobs_coalesce_prioritize_and_recover() {
    let (_dir, path) = temp_db();
    initialize(&path).unwrap();
    let mut connection = connect(&path).unwrap();
    let now = timestamp();
    connection
        .execute(
            "INSERT INTO listings(url, first_seen, last_seen, olx_id, favorite)
             VALUES (?,?,?,?,1)",
            params![
                "https://www.olx.kz/d/obyavlenie/fav-ID500.html",
                now,
                now,
                "FAV1"
            ],
        )
        .unwrap();
    save_watch(&connection, 10, Some(7), "{}", 60, true).unwrap();
    let (first_id, coalesced) = enqueue_market_job(
        &mut connection,
        new_job(
            "dup",
            50,
            None,
            None,
            "https://www.olx.kz/d/obyavlenie/x-ID1.html",
        ),
    )
    .unwrap();
    assert!(!coalesced);
    let (second_id, coalesced) = enqueue_market_job(
        &mut connection,
        new_job(
            "dup",
            30,
            None,
            None,
            "https://www.olx.kz/d/obyavlenie/x-ID1.html",
        ),
    )
    .unwrap();
    assert!(coalesced);
    assert_eq!(first_id, second_id);
    let dup = full_market_job(&connection, first_id).unwrap().unwrap();
    assert_eq!(dup.priority, 30);
    assert_eq!(dup.coalesced_count, 1);
    assert_eq!(dup.category_id, Some(85));
    assert_eq!(dup.query, "Samsung Galaxy S24");
    assert_eq!(dup.status, "pending");

    let (watch_id, _) = enqueue_market_job(
        &mut connection,
        new_job(
            "watch",
            50,
            Some(7),
            None,
            "https://www.olx.kz/d/obyavlenie/w-ID2.html",
        ),
    )
    .unwrap();
    let watch = full_market_job(&connection, watch_id).unwrap().unwrap();
    assert_eq!(watch.priority, 10, "active watch job has top priority");

    let (fav_id, _) = enqueue_market_job(
        &mut connection,
        new_job(
            "fav",
            50,
            None,
            Some("FAV1"),
            "https://www.olx.kz/d/obyavlenie/fav-ID500.html",
        ),
    )
    .unwrap();
    let favorite = full_market_job(&connection, fav_id).unwrap().unwrap();
    assert_eq!(
        favorite.priority, 20,
        "favorite listing gets elevated priority"
    );

    let first = claim_next_market_job(&mut connection, "test-worker")
        .unwrap()
        .unwrap();
    assert_eq!(first.id, watch_id);
    assert_eq!(first.status, "running");
    assert_eq!(first.attempts, 1);

    let recovered = recover_market_jobs(&connection).unwrap();
    assert_eq!(recovered, 1);
    let watch = full_market_job(&connection, watch_id).unwrap().unwrap();
    assert_eq!(watch.status, "retry");
    assert!(watch.last_error.is_some());

    // Defer the recovered watch job to inspect lower priorities.
    let later = (Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    connection
        .execute(
            "UPDATE market_jobs SET next_attempt_at=? WHERE id=?",
            params![later, watch_id],
        )
        .unwrap();
    let second = claim_next_market_job(&mut connection, "test-worker")
        .unwrap()
        .unwrap();
    assert_eq!(second.id, fav_id);
    complete_market_job(&connection, fav_id).unwrap();
    assert_eq!(
        full_market_job(&connection, fav_id)
            .unwrap()
            .unwrap()
            .status,
        "done"
    );

    let third = claim_next_market_job(&mut connection, "test-worker")
        .unwrap()
        .unwrap();
    assert_eq!(third.id, first_id);
    let next = (Utc::now() + chrono::Duration::seconds(60)).to_rfc3339();
    assert_eq!(
        retry_market_job(
            &connection,
            first_id,
            &next,
            "OLX HTTP 503",
            Some(503),
            true
        )
        .unwrap(),
        "retry"
    );
    let after_retry = full_market_job(&connection, first_id).unwrap().unwrap();
    assert_eq!(after_retry.last_http_status, Some(503));
    assert!(after_retry.last_error.unwrap().contains("503"));
    assert_eq!(after_retry.attempts, 1);

    connection
        .execute("UPDATE market_jobs SET attempts=6 WHERE id=?", [first_id])
        .unwrap();
    assert_eq!(
        retry_market_job(
            &connection,
            first_id,
            &next,
            "too many failures",
            None,
            true
        )
        .unwrap(),
        "failed"
    );
    let failed = full_market_job(&connection, first_id).unwrap().unwrap();
    assert_eq!(failed.status, "failed");
    assert!(failed.finished_at.is_some());

    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Micros, false);
    connection
        .execute(
            "UPDATE market_jobs SET next_attempt_at=? WHERE id=?",
            params![now, watch_id],
        )
        .unwrap();
    let blocked = claim_next_market_job(&mut connection, "test-worker")
        .unwrap()
        .unwrap();
    assert_eq!(
        blocked.id, watch_id,
        "recovered watch job retries at top priority"
    );
}

#[test]
fn migration_v16_preserves_user_data_and_marks_old_ai_stale() {
    let (_dir, path) = temp_db();
    initialize(&path).unwrap();
    {
        let mut connection = connect(&path).unwrap();
        let config =
            Config::from_toml("query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n").unwrap();
        let run_id = start_run(&mut connection, &config, Some(42)).unwrap();
        let listing_id = save_item_with_market(
            &mut connection,
            run_id,
            &s24_listing(900, 150_000),
            None,
            None,
            Some(r#"{"score":9,"summary":"old","pros":[],"risks":[],"verdict":"inspect"}"#),
            true,
            None,
        )
        .unwrap()
        .unwrap();
        set_favorite(&mut connection, listing_id, true, Some(42)).unwrap();
        save_user_config(&connection, 42, &config.to_profile_json(), true).unwrap();
        save_saved_profile(
            &connection,
            Some(42),
            "Мой поиск",
            &config.to_profile_json(),
        )
        .unwrap();
        enqueue_outbox(
            &connection,
            42,
            "delivery-key-1",
            run_id,
            listing_id,
            Some(150_000),
        )
        .unwrap();
        let outbox_id: i64 = connection
            .query_row("SELECT id FROM telegram_outbox LIMIT 1", [], |row| {
                row.get(0)
            })
            .unwrap();
        mark_outbox_sent(&mut connection, outbox_id, 777, run_id, listing_id).unwrap();
        set_app_setting(&connection, "market_backfill_version", "5").unwrap();
        connection
            .execute(
                "UPDATE run_items SET result_revision=9, result_stale=0 WHERE run_id=? AND listing_id=?",
                params![run_id, listing_id],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO app_settings(key,value) VALUES('custom','kept')
                      ON CONFLICT(key) DO UPDATE SET value='kept'",
                [],
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 15).unwrap();
    }
    initialize(&path).unwrap();
    let connection = connect(&path).unwrap();
    assert_eq!(schema_version(&connection).unwrap(), SCHEMA_VERSION);
    for (table, expected) in [
        ("runs", 1i64),
        ("run_items", 1),
        ("listings", 1),
        ("saved_profiles", 1),
        ("user_configs", 1),
        ("telegram_outbox", 1),
    ] {
        let count: i64 = connection
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, expected, "{table}");
    }
    let (stale, revision, product_type): (i64, i64, String) = connection
        .query_row(
            "SELECT result_stale, result_revision, product_type FROM run_items LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(stale, 1);
    assert_eq!(revision, 9);
    assert_eq!(product_type, "smartphone");
    let outbox_status: String = connection
        .query_row("SELECT status FROM telegram_outbox LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(outbox_status, "sent");
    let favorite: i64 = connection
        .query_row(
            "SELECT count(*) FROM user_favorites WHERE telegram_user_id=42",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(favorite, 1);
    let custom: Option<String> = get_app_setting(&connection, "custom").unwrap();
    assert_eq!(custom.as_deref(), Some("kept"));
    let backfill: Option<String> = get_app_setting(&connection, "market_backfill_version").unwrap();
    assert_eq!(
        backfill.as_deref(),
        Some("5"),
        "migration does not silently skip reindexing"
    );
}
