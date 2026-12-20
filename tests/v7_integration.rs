use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::Utc;
use olx_hunter::analysis::{AnalyseFuture, Analyser, AnalysisError};
use olx_hunter::api::{AppOptions, RuntimeMode, create_app};
use olx_hunter::config::{Config, SearchMode};
use olx_hunter::listing::{Listing, PriceType};
use olx_hunter::olx::{CollectOptions, Collected, Collector, SearchResult};
use olx_hunter::pet::PetFilters;
use olx_hunter::pet_search::{
    PetMarkKind, get_pet_card, get_pet_search, search_pets, set_pet_mark,
};
use olx_hunter::storage;
use serde_json::{Value, json};
use tokio::sync::mpsc;

fn pet_listing(id: &str, title: &str, description: &str) -> Listing {
    Listing {
        url: format!("https://www.olx.kz/d/obyavlenie/{id}-ID{id}.html"),
        title: title.into(),
        price_kzt: Some(0),
        price_type: PriceType::Free,
        city: Some("Алматы".into()),
        district: Some("Бостандыкский район".into()),
        published_at: Some(Utc::now()),
        created_at: Some(Utc::now()),
        bumped_at: Some(Utc::now()),
        description: description.into(),
        attributes: BTreeMap::from([("cat_breed".to_string(), json!("Домашняя"))]),
        category_id: Some(65),
        seller_id: Some(format!("seller-{id}")),
        ..Default::default()
    }
}

struct PetMockCollector {
    configs: Mutex<Vec<Config>>,
    market_calls: AtomicUsize,
    calls: AtomicUsize,
}

impl PetMockCollector {
    fn new() -> Self {
        Self {
            configs: Mutex::new(Vec::new()),
            market_calls: AtomicUsize::new(0),
            calls: AtomicUsize::new(0),
        }
    }
}

impl Collector for PetMockCollector {
    fn collect(
        &self,
        config: Config,
        options: CollectOptions,
        sink: mpsc::UnboundedSender<Collected>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = SearchResult> + Send>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(!options.market_mode);
        assert!(options.observation_sink.is_none());
        let category = config.category_id.expect("pet config has category");
        self.configs.lock().unwrap().push(config);
        if category == 65 {
            let suitable = pet_listing(
                "1001",
                "Кошечка ищет дом",
                "Отдадим в добрые руки, к лотку приучена, стерилизована, 2 года. Алматы",
            );
            let clarify = pet_listing(
                "1002",
                "Котик ищет семью",
                "Отдам в хорошие руки, ласковый, 1 год. Алматы",
            );
            let paid = Listing {
                title: "Британские котята".into(),
                price_type: PriceType::Fixed,
                price_kzt: Some(50_000),
                description: "Продаются котята, к лотку приучены".into(),
                ..pet_listing(
                    "1003",
                    "Британские котята",
                    "Продаются котята, к лотку приучены",
                )
            };
            let untrained = pet_listing(
                "1004",
                "Котенок в добрые руки",
                "Отдам бесплатно, к лотку не приучен, ходит мимо лотка",
            );
            for listing in [suitable.clone(), clarify, paid, untrained] {
                let _ = sink.send(Collected {
                    listing,
                    reason: None,
                });
            }
        } else if category == 256 {
            // Duplicate of 1001 plus one more cat suitable listing merged from
            // the free-animals source.
            let duplicate = pet_listing(
                "1001",
                "Кошечка ищет дом",
                "Отдадим в добрые руки, к лотку приучена, стерилизована, 2 года. Алматы. Подробнее о характере: очень ласковая",
            );
            let second = pet_listing(
                "1005",
                "Котик в дар",
                "Отдам в хорошие руки, знает лоток, обработан от блох. Алматы",
            );
            for listing in [duplicate, second] {
                let _ = sink.send(Collected {
                    listing,
                    reason: None,
                });
            }
        }
        Box::pin(async { SearchResult::default() })
    }
}

fn count(db: &std::path::Path, table: &str) -> i64 {
    let connection = storage::connect(db).unwrap();
    connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[tokio::test]
async fn pet_search_is_independent_owner_scoped_and_never_touches_watch_or_market() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    // Seed an active watch and a goods row; the pet search must preserve
    // every one of them byte-for-byte and create no market/Telegram work.
    {
        let connection = storage::connect(&db).unwrap();
        connection
            .execute(
                "INSERT INTO runs(id, started_at, status, profile, owner_user_id)
                 VALUES (39, '2026-12-17T00:00:00Z', 'watching', '{}', 39)",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO watches(owner_user_id, run_id, profile, interval_seconds, active,
                    last_cycle_at, next_cycle_at, created_at, updated_at)
                 VALUES (39, 39, '{}', 15, 1, '2026-12-17T00:00:00Z',
                    '2099-01-01T00:00:00Z', '2026-12-17T00:00:00Z', '2026-12-17T00:00:00Z')",
                [],
            )
            .unwrap();
    }
    let watch_before: (i64, i64, String) = {
        let connection = storage::connect(&db).unwrap();
        connection
            .query_row(
                "SELECT owner_user_id, run_id, profile FROM watches WHERE owner_user_id=39",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    };

    let collector = Arc::new(PetMockCollector::new());
    let filters = PetFilters::default();
    let response = search_pets(db.clone(), collector.clone(), 39, filters.clone())
        .await
        .unwrap();

    assert_eq!(collector.calls.load(Ordering::SeqCst), 2);
    assert_eq!(collector.market_calls.load(Ordering::SeqCst), 0);
    let configs = collector.configs.lock().unwrap().clone();
    assert_eq!(configs.len(), 2);
    let categories: Vec<i64> = configs
        .iter()
        .map(|config| config.category_id.unwrap())
        .collect();
    assert_eq!(categories, vec![65, 256]);
    for config in &configs {
        assert_eq!(config.mode, SearchMode::PetAdoption);
        assert_eq!(config.city_id, Some(1));
        assert_eq!(config.max_pages, 4);
        assert_eq!(config.max_navigations, 4);
        assert!(olx_hunter::categories::is_generic_query(
            &config.query,
            config.category_id.unwrap()
        ));
        assert_eq!(config.city, "Алматы");
    }

    // Six emitted listings (4 + 2), one OLX id duplicate -> five unique.
    assert_eq!(response.counts.found, 5);
    assert_eq!(response.counts.duplicates, 1);
    assert_eq!(response.counts.suitable, 2);
    assert_eq!(response.counts.clarify, 1);
    assert_eq!(response.counts.excluded, 2);
    assert_eq!(response.cards.len(), 3);
    assert!(
        response.cards.iter().all(|card| {
            card.decision != "excluded" && card.listing.price_type == PriceType::Free
        })
    );
    let suitable = response
        .cards
        .iter()
        .find(|card| card.decision == "suitable")
        .unwrap();
    assert!(
        suitable
            .profile
            .litter_trained
            .value
            .as_deref()
            .unwrap_or_default()
            .contains("лотку")
    );
    assert!(
        suitable.listing.description.contains("Подробнее"),
        "duplicate sources are merged preferring richer text"
    );

    // No watch/market/Telegram mutation.
    let watch_after: (i64, i64, String) = {
        let connection = storage::connect(&db).unwrap();
        connection
            .query_row(
                "SELECT owner_user_id, run_id, profile FROM watches WHERE owner_user_id=39",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
    };
    assert_eq!(watch_before, watch_after);
    assert_eq!(count(&db, "runs"), 1);
    assert_eq!(count(&db, "market_observations"), 0);
    assert_eq!(count(&db, "market_jobs"), 0);
    assert_eq!(count(&db, "market_cache"), 0);
    assert_eq!(count(&db, "market_refresh_log"), 0);
    assert_eq!(count(&db, "telegram_outbox"), 0);
    assert_eq!(count(&db, "listings"), 0);
    assert_eq!(count(&db, "pet_searches"), 1);
    assert_eq!(count(&db, "pet_cards"), 3);

    // Owner isolation: another Telegram user cannot read or mark the search/card.
    assert!(get_pet_search(&db, 7, response.id).await.unwrap().is_none());
    let card_id = response.cards[0].id;
    assert!(get_pet_card(&db, 7, card_id).await.unwrap().is_none());
    assert!(
        set_pet_mark(&db, 7, card_id, PetMarkKind::Favorite, Some(true))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(count(&db, "pet_marks"), 0);

    // Hide removes the card from the search list but keeps card details.
    let hidden_id = response
        .cards
        .iter()
        .find(|card| card.decision == "clarify")
        .unwrap()
        .id;
    assert_eq!(
        set_pet_mark(&db, 39, hidden_id, PetMarkKind::Hidden, Some(true))
            .await
            .unwrap(),
        Some(true)
    );
    let after_hide = get_pet_search(&db, 39, response.id).await.unwrap().unwrap();
    assert!(after_hide.cards.iter().all(|card| card.id != hidden_id));
    assert!(get_pet_card(&db, 39, hidden_id).await.unwrap().is_some());
    let library = olx_hunter::pet_search::pet_library(&db, 39).await.unwrap();
    assert_eq!(library.latest.unwrap().id, response.id);
    assert_eq!(library.marked.len(), 1);
    assert_eq!(library.marked[0].id, hidden_id);
    let other = olx_hunter::pet_search::pet_library(&db, 7).await.unwrap();
    assert!(other.marked.is_empty() && other.latest.is_none());
    assert_eq!(
        set_pet_mark(&db, 39, hidden_id, PetMarkKind::Hidden, Some(false))
            .await
            .unwrap(),
        Some(false)
    );
    let after_unhide = get_pet_search(&db, 39, response.id).await.unwrap().unwrap();
    assert!(after_unhide.cards.iter().any(|card| card.id == hidden_id));

    // Favorites survive 30-day result expiry; removing favorite allows cleanup.
    assert_eq!(
        set_pet_mark(&db, 39, card_id, PetMarkKind::Favorite, Some(true))
            .await
            .unwrap(),
        Some(true)
    );
    {
        let connection = storage::connect(&db).unwrap();
        connection
            .execute(
                "UPDATE pet_cards SET expires_at='2000-01-01T00:00:00+00:00' WHERE id=?",
                [card_id],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE pet_searches SET expires_at='2000-01-01T00:00:00+00:00'",
                [],
            )
            .unwrap();
    }
    assert!(
        get_pet_search(&db, 39, response.id)
            .await
            .unwrap()
            .is_none()
    );
    let favorite_card = get_pet_card(&db, 39, card_id).await.unwrap().unwrap();
    assert!(favorite_card.favorite);
    let library = olx_hunter::pet_search::pet_library(&db, 39).await.unwrap();
    assert!(library.latest.is_none());
    assert_eq!(library.marked[0].id, card_id);
    assert_eq!(
        set_pet_mark(&db, 39, card_id, PetMarkKind::Favorite, Some(false))
            .await
            .unwrap(),
        Some(false)
    );
    assert!(get_pet_card(&db, 39, card_id).await.unwrap().is_none());
    assert_eq!(count(&db, "pet_searches"), 0);
    assert_eq!(count(&db, "telegram_outbox"), 0);
    assert_eq!(count(&db, "market_observations"), 0);
    assert_eq!(count(&db, "market_jobs"), 0);
}

#[test]
fn schema_v17_migration_preserves_v16_user_data_and_watch() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("hunter.sqlite3");
    storage::initialize(&db).unwrap();
    assert_eq!(
        storage::schema_version(&storage::connect(&db).unwrap()).unwrap(),
        storage::SCHEMA_VERSION
    );
    {
        let connection = storage::connect(&db).unwrap();
        connection
            .execute_batch(
                "DROP TABLE pet_marks;
                 DROP TABLE pet_search_cards;
                 DROP TABLE pet_cards;
                 DROP TABLE pet_searches;
                 PRAGMA user_version=16;
                 INSERT INTO runs(id, started_at, status, profile, owner_user_id)
                 VALUES (39, '2026-12-17T00:00:00Z', 'watching', '{\"query\":\"Samsung Galaxy S24\"}', 39);
                 INSERT INTO listings(id, url, first_seen, last_seen, favorite, olx_id)
                 VALUES (1, 'https://www.olx.kz/d/obyavlenie/x-ID1.html', '2026-01-01', '2026-01-01', 1, '1');
                 INSERT INTO watches(owner_user_id, run_id, profile, interval_seconds, active,
                     last_cycle_at, next_cycle_at, created_at, updated_at)
                 VALUES (39, 39, '{\"query\":\"Samsung Galaxy S24\"}', 15, 1,
                     '2026-12-17T00:00:00Z', '2099-01-01T00:00:00Z',
                     '2026-12-17T00:00:00Z', '2026-12-17T00:00:00Z');
                 INSERT INTO user_configs(telegram_user_id, profile, setup_completed, updated_at)
                 VALUES (39, '{}', 1, '2026-12-17T00:00:00Z');
                 INSERT INTO market_observations(model_key, base_model_key, url, olx_id, city, price_kzt,
                     snapshot, source, observed_at, last_seen_at, expires_at)
                 VALUES ('smartphone:samsung', 'smartphone:samsung', 'https://www.olx.kz/d/x-ID1.html',
                     '1', 'Алматы', 150000, '{}', 'search', '2026-12-17T00:00:00Z',
                     '2026-12-17T00:00:00Z', '2099-01-01T00:00:00Z');",
            )
            .unwrap();
    }
    storage::initialize(&db).unwrap();
    let connection = storage::connect(&db).unwrap();
    assert_eq!(
        storage::schema_version(&connection).unwrap(),
        storage::SCHEMA_VERSION
    );
    for table in [
        "runs",
        "listings",
        "watches",
        "user_configs",
        "market_observations",
    ] {
        assert_eq!(
            connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            1,
            "{table}"
        );
    }
    let watch_run: i64 = connection
        .query_row(
            "SELECT run_id FROM watches WHERE owner_user_id=39",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(watch_run, 39);
    for table in ["pet_searches", "pet_cards", "pet_search_cards", "pet_marks"] {
        assert_eq!(
            connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            0,
            "{table}"
        );
    }
    let favorite: i64 = connection
        .query_row("SELECT favorite FROM listings WHERE id=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(favorite, 1);
}

struct DummyAnalyser;

impl Analyser for DummyAnalyser {
    fn analyse(&self, _payload: Value, _model: String, _with_images: bool) -> AnalyseFuture {
        Box::pin(async {
            Err(AnalysisError::InvalidResponse(
                "pet mode never calls the analyser".into(),
            ))
        })
    }
}

async fn response_json(response: axum::response::Response) -> Value {
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn pet_http_api_search_detail_favorite_hide_work_and_isolate_owner() {
    use tower::ServiceExt;

    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("data/hunter.sqlite3");
    storage::initialize(&db).unwrap();
    let collector = Arc::new(PetMockCollector::new());
    let app: Router = create_app(AppOptions {
        root: dir.path().to_path_buf(),
        host: "127.0.0.1:8765".into(),
        collector,
        analyser: Arc::new(DummyAnalyser),
        mode: RuntimeMode::Local,
        telegram: None,
    });
    let token = {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/bootstrap")
                    .header("Host", "127.0.0.1:8765")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response_json(response).await["token"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let origin = "http://127.0.0.1:8765";
    let request = |method: &str, path: &str, body: Value| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("Host", "127.0.0.1:8765")
            .header("Origin", origin)
            .header("X-Local-Token", &token)
            .header("Content-Type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };

    let response = app
        .clone()
        .oneshot(request("POST", "/api/pets/search", json!({})))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let search = response_json(response).await;
    let search_id = search["id"].as_i64().unwrap();
    assert_eq!(search["filters"]["city"], "Алматы");
    assert_eq!(search["filters"]["price"], "free");
    assert_eq!(search["filters"]["notifications"], false);
    assert_eq!(search["counts"]["suitable"], 2);
    assert_eq!(search["counts"]["clarify"], 1);
    assert!(search["cards"].as_array().unwrap().len() == 3);
    let first_card_id = search["cards"][0]["id"].as_i64().unwrap();
    assert_eq!(search["cards"][0]["listing"]["price_type"], "free");
    assert_eq!(
        search["cards"][0]["profile"]["litter_trained"]["state"],
        "confirmed"
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/pets/search/{search_id}"))
                .header("Host", "127.0.0.1:8765")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let fetched = response_json(response).await;
    assert_eq!(fetched["id"], search_id);
    assert_eq!(fetched["cards"].as_array().unwrap().len(), 3);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/pets/{first_card_id}"))
                .header("Host", "127.0.0.1:8765")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let card = response_json(response).await;
    assert_eq!(card["id"], first_card_id);
    assert_eq!(card["favorite"], false);

    let response = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/pets/{first_card_id}/favorite"),
            json!({"favorite": true}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_json(response).await["favorite"], true);

    let response = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/pets/{first_card_id}/hide"),
            json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response_json(response).await["hidden"], true);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/pets/search/{search_id}"))
                .header("Host", "127.0.0.1:8765")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let after_hide = response_json(response).await;
    assert!(
        after_hide["cards"]
            .as_array()
            .unwrap()
            .iter()
            .all(|card| card["id"] != first_card_id)
    );

    // Invalid preferences are rejected before touching OLX.
    let response = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/pets/search",
            json!({"price": "fixed", "city": "Алматы"}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn default_pet_filters_json_matches_brief() {
    let value = serde_json::to_value(PetFilters::default()).unwrap();
    assert_eq!(value["city"], json!("Алматы"));
    assert_eq!(value["include_suburbs"], json!(false));
    assert_eq!(value["species"], json!("cat"));
    assert_eq!(value["sex"], Value::Null);
    assert_eq!(value["age_group"], Value::Null);
    assert_eq!(value["breed"], Value::Null);
    assert_eq!(value["price"], json!("free"));
    assert_eq!(value["require_litter_trained"], json!(true));
    assert_eq!(value["require_neutered"], json!(false));
    assert_eq!(value["require_vaccinated"], json!(false));
    assert_eq!(value["max_age_days"], json!(7));
    assert_eq!(value["notifications"], json!(false));
}
