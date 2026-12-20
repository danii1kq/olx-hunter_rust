use super::*;
use chrono::Utc;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn used_attrs() -> BTreeMap<String, Value> {
    let value = json!({
        "state": "Б/у",
        "capacity": "128 Гб",
        "mobile_phone_manufacturer": "Samsung"
    });
    value
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn simple_attrs() -> BTreeMap<String, Value> {
    let value = json!({"state": "Б/у"});
    value
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn make_listing(
    id: usize,
    title: &str,
    price: i64,
    category_id: Option<i64>,
    attributes: BTreeMap<String, Value>,
) -> Listing {
    Listing {
        url: format!("https://www.olx.kz/d/obyavlenie/item-ID{id}.html"),
        title: title.into(),
        price_kzt: Some(price),
        city: Some("Алматы".into()),
        published_at: Some(Utc::now()),
        description: String::new(),
        attributes,
        category_id,
        seller_id: Some(format!("seller-{id}")),
        ..Default::default()
    }
}

fn s24(id: usize, price: i64) -> Listing {
    make_listing(
        id,
        "Samsung Galaxy S24 128GB",
        price,
        Some(85),
        used_attrs(),
    )
}

#[test]
fn similar_products_are_shown_separately_and_never_shape_the_median() {
    let mut snapshots = Vec::new();
    for index in 0..8 {
        snapshots.push(
            serde_json::to_string(&make_listing(
                100 + index,
                "Монитор ASUS 24\" 144 Гц",
                190_000 + index as i64 * 1_000,
                Some(83),
                simple_attrs(),
            ))
            .unwrap(),
        );
    }
    let different = make_listing(
        500,
        "Монитор ASUS 32\" 240 Гц",
        300_000,
        Some(83),
        simple_attrs(),
    );
    snapshots.push(serde_json::to_string(&different).unwrap());
    let target = make_listing(
        999,
        "Монитор ASUS 24\" 144 Гц",
        180_000,
        Some(83),
        simple_attrs(),
    );
    let index = MarketIndex::from_snapshots(&snapshots);
    let assessment = index.assess(&target, "Алматы", Some(180_000), "observations");
    assert_eq!(assessment.status, "ok");
    let stats = assessment.stats.as_ref().unwrap();
    assert_eq!(stats.count, 8);
    assert_eq!(stats.median, 193_500);
    assert!(
        assessment
            .samples
            .iter()
            .all(|sample| sample.title.contains("24"))
    );
    assert!(assessment.excluded_reasons.contains_key("display_mismatch"));
    assert_eq!(
        assessment.similar_products.len(),
        1,
        "{:?}",
        assessment.similar_products
    );
    let similar = &assessment.similar_products[0];
    assert_eq!(similar.price_kzt, 300_000);
    assert!(
        similar
            .differences
            .iter()
            .any(|difference| difference.contains("диагональ")),
        "{:?}",
        similar.differences
    );
    assert!(
        similar
            .differences
            .iter()
            .any(|difference| difference.contains("частота")),
        "{:?}",
        similar.differences
    );
}

#[test]
fn prebuilt_pc_gets_component_reference_sum_not_a_gpu_median() {
    let mut snapshots = Vec::new();
    for (index, price) in [100_000, 110_000, 120_000].into_iter().enumerate() {
        snapshots.push(
            serde_json::to_string(&make_listing(
                10 + index,
                "Видеокарта Gigabyte RTX 4060 8GB",
                price,
                Some(458),
                simple_attrs(),
            ))
            .unwrap(),
        );
    }
    for (index, price) in [40_000, 45_000, 50_000].into_iter().enumerate() {
        snapshots.push(
            serde_json::to_string(&make_listing(
                20 + index,
                "Процессор Intel Core i5-12400F",
                price,
                Some(458),
                simple_attrs(),
            ))
            .unwrap(),
        );
    }
    for (index, price) in [15_000, 16_000, 17_000].into_iter().enumerate() {
        snapshots.push(
            serde_json::to_string(&make_listing(
                30 + index,
                "Оперативная память Kingston 16GB DDR4 3200MHz",
                price,
                Some(458),
                simple_attrs(),
            ))
            .unwrap(),
        );
    }
    for (index, price) in [25_000, 30_000, 35_000].into_iter().enumerate() {
        snapshots.push(
            serde_json::to_string(&make_listing(
                40 + index,
                "SSD Samsung 980 PRO 512GB NVMe M.2",
                price,
                Some(458),
                simple_attrs(),
            ))
            .unwrap(),
        );
    }
    let target = make_listing(
        999,
        "Игровой компьютер RTX 4060 i5-12400F DDR4 16/512 SSD",
        180_000,
        Some(78),
        simple_attrs(),
    );
    let identity = recognize(&target);
    assert_eq!(identity.product_type, "desktop_pc");
    assert!(identity.comparable(), "{:?}", identity.exclusion);
    let index = MarketIndex::from_snapshots(&snapshots);
    let assessment = index.assess(&target, "Алматы", Some(180_000), "observations");
    assert_eq!(assessment.status, "insufficient");
    assert!(assessment.stats.is_none());
    assert!(assessment.samples.is_empty());
    let estimate = assessment
        .component_estimate
        .as_ref()
        .expect("component reference estimate");
    assert_eq!(estimate.total_known_kzt, 201_000);
    assert_eq!(estimate.priced.len(), 4, "{:?}", estimate.priced);
    assert!(estimate.unpriced.is_empty(), "{:?}", estimate.unpriced);
    assert!(estimate.note.contains("не медиана"));
}

struct FailingCollector {
    message: String,
    calls: Arc<AtomicUsize>,
}

impl Collector for FailingCollector {
    fn collect(
        &self,
        _config: Config,
        _options: CollectOptions,
        _sink: mpsc::UnboundedSender<crate::olx::Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::olx::SearchResult> + Send>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let message = self.message.clone();
        Box::pin(async move {
            crate::olx::SearchResult {
                errors: 1,
                error: Some(message),
                ..Default::default()
            }
        })
    }
}

async fn latest_job(db: &Path) -> Option<storage::MarketJob> {
    let db = db.to_path_buf();
    crate::service::db_call(&db, move |connection| {
        let id: Option<i64> = connection
            .query_row("SELECT max(id) FROM market_jobs", [], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .unwrap_or(None);
        Ok(id.and_then(|id| storage::full_market_job(connection, id).unwrap_or(None)))
    })
    .await
    .ok()
    .flatten()
}

async fn wait_job_where(
    db: &Path,
    predicate: impl Fn(&storage::MarketJob) -> bool,
) -> storage::MarketJob {
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Some(job) = latest_job(db).await
            && predicate(&job)
        {
            return job;
        }
        assert!(
            Instant::now() < deadline,
            "job did not reach expected state; last={:?}",
            latest_job(db).await
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn market_worker_records_503_429_timeouts_and_reschedules_retries() {
    for (id, message, expected_status, fragment) in [
        (
            1,
            "OLX вернул HTTP 503 Service Unavailable",
            Some(503),
            "503",
        ),
        (2, "OLX вернул HTTP 429 Too Many Requests", Some(429), "429"),
        (3, "Таймаут запроса OLX через 30 секунд", None, "Таймаут"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("data/hunter.sqlite3");
        storage::initialize(&db).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let collector = Arc::new(FailingCollector {
            message: message.into(),
            calls: calls.clone(),
        });
        let target = s24(300 + id, 150_000);
        enqueue_market_refresh(db.clone(), collector, target, "Алматы".into(), None, None)
            .await
            .unwrap();
        let job = wait_job_where(&db, |job| job.status == "retry" && job.attempts >= 1).await;
        assert_eq!(job.last_http_status, expected_status, "{message}");
        assert!(
            job.last_error
                .as_deref()
                .is_some_and(|error| error.contains(fragment)),
            "{message}: {:?}",
            job.last_error
        );
        assert!(job.finished_at.is_none());
        assert!(job.next_attempt_at.is_some());
        assert!(calls.load(Ordering::SeqCst) >= 1);
        assert!(job.status != "done");
        let next = job.next_attempt_at.as_deref().unwrap();
        assert!(
            chrono::DateTime::parse_from_rfc3339(next)
                .unwrap()
                .with_timezone(&Utc)
                > Utc::now()
        );
    }
}

#[tokio::test]
async fn rate_limit_reschedules_queued_job_without_burning_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    crate::service::db_call(&db, |connection| {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
        for index in 0..10 {
            connection.execute(
                "INSERT INTO market_refresh_log(model_key, base_model_key, city, created_at)
                 VALUES (?,?,?,?)",
                rusqlite::params![format!("m{index}"), format!("b{index}"), "алматы", now],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let collector = Arc::new(FailingCollector {
        message: "должен быть остановлен лимитом".into(),
        calls: calls.clone(),
    });
    enqueue_market_refresh(
        db.clone(),
        collector,
        s24(777, 150_000),
        "Алматы".into(),
        None,
        None,
    )
    .await
    .unwrap();
    let job = wait_job_where(&db, |job| {
        job.status == "retry"
            && job.last_http_status == Some(429)
            && job
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("лимит"))
    })
    .await;
    assert_eq!(job.attempts, 0, "rate limit must not consume attempts");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(job.finished_at.is_none());
    assert!(job.next_attempt_at.is_some());
}

struct ConfigCollector {
    configs: Mutex<Vec<Config>>,
}

impl Collector for ConfigCollector {
    fn collect(
        &self,
        config: Config,
        options: CollectOptions,
        _sink: mpsc::UnboundedSender<crate::olx::Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::olx::SearchResult> + Send>> {
        assert!(options.market_mode);
        self.configs.lock().unwrap().push(config);
        Box::pin(async { crate::olx::SearchResult::default() })
    }
}

struct PartialCollector {
    listing: Listing,
}

impl Collector for PartialCollector {
    fn collect(
        &self,
        _config: Config,
        _options: CollectOptions,
        sink: mpsc::UnboundedSender<crate::olx::Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::olx::SearchResult> + Send>> {
        let _ = sink.send(crate::olx::Collected {
            listing: self.listing.clone(),
            reason: None,
        });
        Box::pin(async {
            crate::olx::SearchResult {
                errors: 1,
                error: Some("OLX вернул неполную страницу".into()),
                ..Default::default()
            }
        })
    }
}

#[tokio::test]
async fn partial_olx_response_saves_observations_but_still_requests_retry() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let observation = s24(910, 140_000);
    let collector = Arc::new(PartialCollector {
        listing: observation.clone(),
    });
    let target = s24(911, 145_000);
    let result =
        refresh_market_for_listing(db.clone(), collector, target, "Алматы".into(), true).await;
    assert!(matches!(result, Err(MarketRefreshError::Partial(_))));
    let observation_url = observation.url.clone();
    let count: i64 = crate::service::db_call(&db, move |connection| {
        Ok(connection.query_row(
            "SELECT count(*) FROM market_observations WHERE url=?",
            [&observation_url],
            |row| row.get(0),
        )?)
    })
    .await
    .unwrap();
    assert_eq!(count, 1, "partial results are still persisted");
    let cache_count: i64 = crate::service::db_call(&db, |connection| {
        Ok(connection.query_row("SELECT count(*) FROM market_cache", [], |row| row.get(0))?)
    })
    .await
    .unwrap();
    assert_eq!(
        cache_count, 0,
        "partial response must not be cached as success"
    );
}

struct FlakyPartialCollector {
    listing: Listing,
    calls: Arc<AtomicUsize>,
}

impl Collector for FlakyPartialCollector {
    fn collect(
        &self,
        _config: Config,
        _options: CollectOptions,
        sink: mpsc::UnboundedSender<crate::olx::Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::olx::SearchResult> + Send>> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        let _ = sink.send(crate::olx::Collected {
            listing: self.listing.clone(),
            reason: None,
        });
        let partial = call == 0;
        Box::pin(async move {
            if partial {
                crate::olx::SearchResult {
                    errors: 1,
                    error: Some("OLX вернул HTTP 503.".into()),
                    ..Default::default()
                }
            } else {
                crate::olx::SearchResult::default()
            }
        })
    }
}

#[tokio::test]
async fn retry_after_partial_or_503_issues_a_fresh_olx_request() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let collector = Arc::new(FlakyPartialCollector {
        listing: s24(930, 140_000),
        calls: calls.clone(),
    });
    let target = s24(931, 145_000);
    let first = refresh_market_for_listing(
        db.clone(),
        collector.clone(),
        target.clone(),
        "Алматы".into(),
        false,
    )
    .await;
    assert!(
        matches!(first, Err(MarketRefreshError::Partial(_))),
        "{first:?}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let second = refresh_market_for_listing(
        db.clone(),
        collector.clone(),
        target,
        "Алматы".into(),
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "retry must not skip the request"
    );
    assert_eq!(second.status, "insufficient");
}

struct ScopeCollector {
    configs: Mutex<Vec<Config>>,
}

impl Collector for ScopeCollector {
    fn collect(
        &self,
        config: Config,
        _options: CollectOptions,
        _sink: mpsc::UnboundedSender<crate::olx::Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::olx::SearchResult> + Send>> {
        self.configs.lock().unwrap().push(config);
        Box::pin(async { crate::olx::SearchResult::default() })
    }
}

#[tokio::test]
async fn fresh_market_search_skips_queue_until_expiry_and_keeps_other_cities() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let collector = Arc::new(ScopeCollector {
        configs: Mutex::new(Vec::new()),
    });
    let target = s24(1200, 140_000);
    for city in ["Алматы", "Астана"] {
        refresh_market_for_listing(
            db.clone(),
            collector.clone(),
            target.clone(),
            city.into(),
            false,
        )
        .await
        .unwrap();
    }
    let enqueue = |city: &str| {
        enqueue_market_refresh(
            db.clone(),
            collector.clone(),
            target.clone(),
            city.into(),
            None,
            None,
        )
    };
    for city in ["Алматы", " АЛМАТЫ ", "Астана"] {
        enqueue(city).await.unwrap();
    }
    let conn = storage::connect(&db).unwrap();
    let jobs = || {
        conn.query_row("SELECT count(*) FROM market_jobs", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(jobs(), 0);
    assert_eq!(collector.configs.lock().unwrap().len(), 2);
    conn.execute(
        "UPDATE market_cache SET expires_at='2000-01-01' WHERE city='алматы'",
        [],
    )
    .unwrap();
    enqueue("Алматы").await.unwrap();
    wait_market_refresh_queue_idle(&db).await;
    enqueue("Астана").await.unwrap();
    enqueue("Алматы").await.unwrap();
    assert_eq!(jobs(), 1);
    assert_eq!(collector.configs.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn base_model_siblings_with_different_queries_do_not_share_cache_or_lock() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let s24_target = s24(940, 140_000);
    let mut fe = s24(941, 120_000);
    fe.title = "Samsung Galaxy S24 FE 128GB".into();
    let s24_identity = recognize(&s24_target);
    let fe_identity = recognize(&fe);
    assert_eq!(s24_identity.base_model_key, fe_identity.base_model_key);
    assert_ne!(s24_identity.model_key, fe_identity.model_key);
    let collector = Arc::new(ScopeCollector {
        configs: Mutex::new(Vec::new()),
    });
    refresh_market_for_listing(
        db.clone(),
        collector.clone(),
        s24_target,
        "Алматы".into(),
        false,
    )
    .await
    .unwrap();
    refresh_market_for_listing(db.clone(), collector.clone(), fe, "Алматы".into(), false)
        .await
        .unwrap();
    {
        let configs = collector.configs.lock().unwrap();
        assert_eq!(configs.len(), 2, "both queries must reach OLX");
        assert_ne!(configs[0].query, configs[1].query);
    }
    let cache_count: i64 = crate::service::db_call(&db, |connection| {
        Ok(connection.query_row("SELECT count(*) FROM market_cache", [], |row| row.get(0))?)
    })
    .await
    .unwrap();
    assert_eq!(cache_count, 2);
}

#[test]
fn unrecognized_observations_are_stored_without_becoming_comparable() {
    let listing = make_listing(
        920,
        "Неизвестное электронное устройство без модели",
        10_000,
        Some(408),
        simple_attrs(),
    );
    let row = observation_row_from_listing(&listing, "search").expect("raw observation kept");
    assert!(
        row.model_key.starts_with("unrecognized:"),
        "{}",
        row.model_key
    );
    assert!(row.base_model_key.is_none());
    assert_eq!(row.product_type, "other");
    let stored: Listing = serde_json::from_str(&row.snapshot).unwrap();
    let identity = recognize(&stored);
    assert!(!identity.comparable());
    assert!(identity.model_key.is_none());
}

#[tokio::test]
async fn independent_search_uses_resolved_olx_category_and_server_page_limit() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let collector = Arc::new(ConfigCollector {
        configs: Mutex::new(Vec::new()),
    });
    let phone = s24(800, 150_000);
    refresh_market_for_listing(db.clone(), collector.clone(), phone, "Алматы".into(), true)
        .await
        .unwrap();
    let mut gpu = make_listing(
        801,
        "Видеокарта Gigabyte RTX 4060 8GB",
        180_000,
        None,
        simple_attrs(),
    );
    gpu.attributes.remove("capacity");
    gpu.attributes.remove("mobile_phone_manufacturer");
    refresh_market_for_listing(db.clone(), collector.clone(), gpu, "Алматы".into(), true)
        .await
        .unwrap();
    let configs = collector.configs.lock().unwrap();
    assert_eq!(configs.len(), 2);
    assert_eq!(configs[0].category_id, Some(85));
    assert_eq!(configs[1].category_id, Some(458));
    for config in configs.iter() {
        assert_eq!(config.max_pages, refresh_pages_limit());
        assert_eq!(config.max_navigations, refresh_pages_limit());
        assert_eq!(config.min_price_kzt, None);
        assert_eq!(config.max_price_kzt, None);
        assert!(config.required_keywords.is_empty());
        assert!(!config.query.trim().is_empty());
    }
    assert!(refresh_pages_limit() >= 1);
    assert!(refresh_limit_per_hour() >= 1);
    assert!(max_job_attempts() >= 1);
}
