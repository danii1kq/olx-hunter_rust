use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use chrono::Utc;
use olx_hunter::analysis::{AnalyseFuture, Analyser, Analysis, Verdict};
use olx_hunter::config::Config;
use olx_hunter::listing::Listing;
use olx_hunter::market;
use olx_hunter::olx::{CollectOptions, Collected, Collector, OlxCollector, SearchResult};
use olx_hunter::service::{self, ScanRequest};
use olx_hunter::storage;
use serde_json::{Value, json};
use tokio::sync::mpsc;

async fn spawn(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}")
}

fn listing(id: usize) -> Listing {
    let attrs: BTreeMap<String, Value> = json!({
        "state": "Б/у",
        "capacity": "128 Гб",
        "mobile_phone_manufacturer": "Samsung"
    })
    .as_object()
    .unwrap()
    .iter()
    .map(|(key, value)| (key.clone(), value.clone()))
    .collect();
    Listing {
        url: format!("https://www.olx.kz/d/obyavlenie/watch-ID{}00.html", id),
        title: "Samsung Galaxy S24 128GB".into(),
        price_kzt: Some(145_000 + id as i64 * 1_000),
        city: Some("Алматы".into()),
        published_at: Some(Utc::now()),
        attributes: attrs,
        category_id: Some(85),
        seller_id: Some(format!("seller-{id}")),
        ..Default::default()
    }
}

struct EmptyCollector;

impl Collector for EmptyCollector {
    fn collect(
        &self,
        _config: Config,
        _options: CollectOptions,
        _sink: mpsc::UnboundedSender<Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
        Box::pin(async { SearchResult::default() })
    }
}

struct CountingAnalyser {
    calls: Arc<AtomicUsize>,
}

impl Analyser for CountingAnalyser {
    fn analyse(&self, _payload: Value, _model: String, _with_images: bool) -> AnalyseFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {
            Ok(Analysis {
                score: 8,
                confidence: Some(8),
                requirements_score: Some(8),
                condition_score: Some(8),
                trust_score: Some(8),
                price_score: Some(5),
                risk_score: Some(8),
                summary: "Подходит".into(),
                pros: vec!["Цена в рынке".into()],
                risks: vec![],
                verdict: Verdict::Inspect,
                matched_requirements: vec![],
                missing_information: vec![],
                questions_to_seller: vec![],
                photo_findings: vec![],
                confirmed_specs: vec![],
                seller_claims: vec![],
                assumptions: vec![],
            })
        })
    }
}

#[tokio::test]
async fn active_watch_reanalyzes_stale_cards_within_budget_without_renotifying() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let config = Config::from_toml(
        "query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\nmax_price_kzt = 250000\nmax_age_hours = 168\n[ai]\nworkers = 1\nmax_per_run = 1\nmax_per_day = 0\n",
    )
    .unwrap();
    let old_result =
        r#"{"score":7,"summary":"old result","pros":[],"risks":[],"verdict":"inspect"}"#;
    let run_id = {
        let mut connection = storage::connect(&db).unwrap();
        let run_id = storage::start_run(&mut connection, &config, Some(42)).unwrap();
        storage::save_watch(
            &connection,
            42,
            Some(run_id),
            &config.to_profile_json(),
            15,
            true,
        )
        .unwrap();
        for index in 1..=2 {
            let item = listing(index);
            let item_id = storage::save_item(
                &mut connection,
                run_id,
                &item,
                Some("analysis_pending"),
                Some("{\"criteria\":{}}"),
                Some(old_result),
                false,
            )
            .unwrap()
            .unwrap();
            connection
                .execute(
                    "UPDATE run_items SET result_stale=1, result_revision=0, notified=1,
                        analysis_input='{\"criteria\":{}}', result=?, reason='analysis_pending'
                     WHERE run_id=? AND listing_id=?",
                    rusqlite::params![old_result, run_id, item_id],
                )
                .unwrap();
        }
        run_id
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let analyser = Arc::new(CountingAnalyser {
        calls: calls.clone(),
    });
    let mut request = ScanRequest::new(config.clone(), db.clone());
    request.run_id = Some(run_id);
    request.use_ai = true;
    request.keep_open = true;
    request.skip_known = true;
    let result = service::run_scan(request, Arc::new(EmptyCollector), analyser, None)
        .await
        .unwrap();
    assert_eq!(
        result.processed, 0,
        "empty cycle still rebuilds stale cards"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "per-run budget must cap AI calls"
    );
    let connection = storage::connect(&db).unwrap();
    let fresh: i64 = connection
        .query_row(
            "SELECT count(*) FROM run_items
             WHERE run_id=? AND result_revision=? AND result_stale=0 AND notified=1",
            rusqlite::params![run_id, i64::from(olx_hunter::analysis::ANALYSIS_REVISION)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(fresh, 1);
    let remaining_stale: i64 = connection
        .query_row(
            "SELECT count(*) FROM run_items WHERE run_id=? AND result_stale=1",
            [run_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        remaining_stale, 1,
        "next cycle handles the remaining stale card"
    );
    let (notified, old_count): (i64, i64) = connection
        .query_row(
            "SELECT COALESCE(sum(notified),0), count(*) FROM run_items WHERE run_id=?",
            [run_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(notified, old_count);
    let outbox: i64 = connection
        .query_row("SELECT count(*) FROM telegram_outbox", [], |row| row.get(0))
        .unwrap();
    assert_eq!(outbox, 0, "reanalysis never creates repeat notifications");
    let watching: String = connection
        .query_row("SELECT status FROM runs WHERE id=?", [run_id], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(watching, "watching");
}

async fn wait_job(
    db: &std::path::Path,
    predicate: impl Fn(&storage::MarketJob) -> bool,
) -> storage::MarketJob {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let job = service::db_call(db, |connection| {
            let id: Option<i64> = connection
                .query_row("SELECT max(id) FROM market_jobs", [], |row| {
                    row.get::<_, Option<i64>>(0)
                })
                .unwrap_or(None);
            Ok(id.and_then(|id| storage::full_market_job(connection, id).unwrap_or(None)))
        })
        .await
        .ok()
        .flatten();
        if let Some(candidate) = job.as_ref()
            && predicate(candidate)
        {
            return job.unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "background market job did not retry; last={:?}",
            job
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn real_http_503_and_429_are_retried_by_background_worker() {
    for (status, suffix) in [
        (StatusCode::SERVICE_UNAVAILABLE, "/api/v1/offers/"),
        (StatusCode::TOO_MANY_REQUESTS, "/api/v1/offers/"),
    ] {
        let base = spawn(Router::new().route(
            suffix,
            get(move || async move { (status, "temporary failure") }),
        ))
        .await;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("data/hunter.sqlite3");
        storage::initialize(&db).unwrap();
        let collector = Arc::new(OlxCollector::with_api_root(format!("{base}{suffix}")));
        // Avoid inherited slow page delays in tests; real HTTP client is used.
        let mut request = listing(1);
        request.city = Some("Алматы".into());
        market::enqueue_market_refresh(db.clone(), collector, request, "Алматы".into(), None, None)
            .await
            .unwrap();
        let expected = i64::from(status.as_u16());
        let job = wait_job(&db, |job| {
            job.status == "retry" && job.attempts >= 1 && job.last_http_status == Some(expected)
        })
        .await;
        assert!(
            job.last_error
                .as_deref()
                .is_some_and(|error| error.contains("HTTP")
                    && error.contains(match status.as_u16() {
                        503 => "503",
                        429 => "429",
                        _ => "",
                    })),
            "{:?}",
            job.last_error
        );
        assert!(job.finished_at.is_none(), "failure must not mark job done");
        assert!(job.next_attempt_at.is_some());
    }
}
