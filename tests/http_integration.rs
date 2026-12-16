use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{Duration, Utc};
use olx_hunter::analysis::HttpAnalyser;
use olx_hunter::config::Config;
use olx_hunter::listing::Listing;
use olx_hunter::notify::deliver_outbox_with_client;
use olx_hunter::olx::OlxCollector;
use olx_hunter::service::{self, ScanRequest};
use olx_hunter::storage;
use olx_hunter::telegram::BotClient;
use serde_json::{Value, json};

async fn spawn(router: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    (format!("http://{addr}"), handle)
}

async fn fake_olx(Query(params): Query<HashMap<String, String>>) -> Json<Value> {
    let offset: usize = params
        .get("offset")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if offset > 0 {
        return Json(json!({"data": []}));
    }
    let now = Utc::now();
    Json(json!({
        "data": [{
            "id": 900001,
            "url": "https://www.olx.kz/d/obyavlenie/integration-s24-ID900001.html",
            "title": "Samsung Galaxy S24 128GB",
            "description": "Телефон в рабочем состоянии, полный комплект",
            "user_id": 424242,
            "created_time": (now - Duration::hours(3)).to_rfc3339(),
            "last_refresh_time": now.to_rfc3339(),
            "params": [
                {"key": "price", "value": {"value": 138000, "currency": "KZT", "label": "138 000 тг."}},
                {"key": "state", "value": {"label": "Б/у"}},
                {"key": "capacity", "value": {"label": "128 Гб"}},
                {"key": "mobile_phone_manufacturer", "value": {"label": "Samsung"}}
            ],
            "location": {"city": {"id": 1, "name": "Алматы"}}
        }]
    }))
}

type Captured = Arc<Mutex<Vec<Value>>>;
type TelegramRequests = Arc<Mutex<Vec<(String, Value)>>>;

async fn fake_ai(
    State(captured): State<Captured>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert_eq!(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
        Some("Bearer integration-key")
    );
    assert!(body.get("tools").is_none());
    assert!(body.get("functions").is_none());
    captured.lock().unwrap().push(body);
    let content = json!({
        "score": 8,
        "confidence": 8,
        "requirements_score": 9,
        "condition_score": 8,
        "trust_score": 8,
        "price_score": 5,
        "risk_score": 8,
        "summary": "Подходит по описанию и цене",
        "pros": ["Полный комплект"],
        "risks": [],
        "verdict": "inspect",
        "matched_requirements": [],
        "missing_information": ["Не указан износ аккумулятора"],
        "questions_to_seller": ["Какая ёмкость аккумулятора?"],
        "photo_findings": [],
        "confirmed_specs": [],
        "seller_claims": [],
        "assumptions": []
    });
    Json(json!({
        "choices": [{
            "finish_reason": "stop",
            "message": {"content": serde_json::to_string(&content).unwrap()}
        }]
    }))
}

#[tokio::test]
async fn real_http_collector_and_analyser_work_against_fake_servers() {
    let ai_requests: Captured = Arc::new(Mutex::new(Vec::new()));
    let ai_router = Router::new()
        .route("/v1/chat/completions", post(fake_ai))
        .with_state(ai_requests.clone());
    let (ai_base, ai_handle) = spawn(ai_router).await;
    let olx_router = Router::new().route("/api/v1/offers/", get(fake_olx));
    let (olx_base, olx_handle) = spawn(olx_router).await;

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data/hunter.sqlite3");
    service::prepare_database(db_path.clone(), false)
        .await
        .unwrap();
    let mut config = Config::from_toml(
        "query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\nmin_price_kzt = 100000\nmax_price_kzt = 200000\nrequest_delay_seconds = 0.01\n",
    )
    .unwrap();
    config.max_pages = 1;
    config.ai.workers = 1;
    olx_hunter::analysis::set_llm_api_key(Some("integration-key".into()));
    let collector = Arc::new(OlxCollector::with_api_root(format!(
        "{olx_base}/api/v1/offers/"
    )));
    let analyser = Arc::new(HttpAnalyser::with_endpoint(format!(
        "{ai_base}/v1/chat/completions"
    )));
    let mut request = ScanRequest::new(config, db_path.clone());
    request.use_ai = true;
    let outcome = service::run_scan(request, collector, analyser, None)
        .await
        .unwrap();
    olx_hunter::analysis::set_llm_api_key(None);
    assert!(!outcome.partial);
    assert_eq!(outcome.processed, 1);

    let requests = ai_requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 1);
    let user_content = format!("{:?}", requests[0]["messages"][1]["content"]);
    assert!(user_content.contains("<listing_data>"));
    assert!(user_content.contains("market_status"));
    assert!(requests[0].get("tools").is_none());

    let connection = storage::connect(&db_path).unwrap();
    let (snapshot, result, included, stale): (String, Option<String>, i64, i64) = connection
        .query_row(
            "SELECT snapshot, result, included, result_stale FROM run_items LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert!(snapshot.contains("\"seller_id\":\"424242\""), "{snapshot}");
    let result: Value = serde_json::from_str(&result.unwrap()).unwrap();
    assert_eq!(result["score"], 8);
    assert_eq!(included, 1);
    assert_eq!(stale, 0);
    let (source, seller): (String, Option<String>) = connection
        .query_row(
            "SELECT source, seller_id FROM market_observations LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(source, "search");
    assert_eq!(seller.as_deref(), Some("424242"));
    std::mem::drop((ai_handle, olx_handle));
}

async fn fake_telegram(
    State(captured): State<TelegramRequests>,
    Path((token, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    assert_eq!(token, "TEST_TOKEN");
    captured.lock().unwrap().push((method, body));
    Json(json!({"ok": true, "result": {"message_id": 777}}))
}

#[tokio::test]
async fn outbox_delivery_works_against_fake_telegram_server() {
    let captured = Arc::new(Mutex::new(Vec::new()));
    let router = Router::new()
        .route("/bot{token}/{method}", post(fake_telegram))
        .with_state(captured.clone());
    let (telegram_base, telegram_handle) = spawn(router).await;

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db_path).unwrap();
    let config = Config::from_toml("query = \"Samsung Galaxy S24\"\ncity = \"Алматы\"\n").unwrap();
    let mut connection = storage::connect(&db_path).unwrap();
    let run_id = storage::start_run(&mut connection, &config, Some(555)).unwrap();
    let listing = Listing {
        url: "https://www.olx.kz/d/obyavlenie/notify-ID555.html".into(),
        title: "Samsung Galaxy S24 128GB".into(),
        price_kzt: Some(138_000),
        city: Some("Алматы".into()),
        published_at: Some(Utc::now()),
        description: "Телефон в хорошем состоянии".into(),
        seller_id: Some("seller-1".into()),
        ..Default::default()
    };
    let result = r#"{"score":8,"summary":"Хорошее предложение","pros":["Цена"],"risks":[],"verdict":"inspect"}"#;
    let market = json!({
        "version": olx_hunter::market::MARKET_VERSION,
        "status": "insufficient",
        "found": 0,
        "required": 8,
        "city": "Алматы",
        "updated_at": Utc::now().to_rfc3339(),
        "source": "observations",
        "expires_at": "2099-01-01T00:00:00Z"
    })
    .to_string();
    let listing_id = storage::save_item_with_market(
        &mut connection,
        run_id,
        &listing,
        None,
        None,
        Some(result),
        true,
        Some(&market),
    )
    .unwrap()
    .unwrap();
    storage::upsert_telegram_user(&connection, 555, 555, Some("tester"), Some("Test"), false)
        .unwrap();
    storage::set_telegram_access(&connection, 555, true).unwrap();
    let item = storage::notify_item(&connection, run_id, listing_id)
        .unwrap()
        .unwrap();
    assert!(
        storage::enqueue_outbox(
            &connection,
            555,
            &item.analysis_key,
            run_id,
            listing_id,
            item.price_kzt,
        )
        .unwrap()
    );
    drop(connection);

    let client = BotClient::with_base_url(&telegram_base, "TEST_TOKEN").unwrap();
    let sent = deliver_outbox_with_client(&db_path, Some(run_id), "integration-worker", client)
        .await
        .unwrap();
    assert_eq!(sent, 1);
    let requests = captured.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, "sendMessage");
    assert_eq!(requests[0].1["chat_id"], 555);
    assert!(
        requests[0].1["text"]
            .as_str()
            .unwrap()
            .contains("Samsung Galaxy S24 128GB")
    );
    drop(requests);
    let connection = storage::connect(&db_path).unwrap();
    assert_eq!(
        storage::outbox_status(&connection, 555, &item.analysis_key)
            .unwrap()
            .as_deref(),
        Some("sent")
    );
    let notified: i64 = connection
        .query_row(
            "SELECT notified FROM run_items WHERE run_id=? AND listing_id=?",
            rusqlite::params![run_id, listing_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(notified, 1);
    std::mem::drop(telegram_handle);
}
