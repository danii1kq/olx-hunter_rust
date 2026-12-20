use olx_hunter::{config::Config, storage};
use serde_json::{Value, json};

#[test]
fn v18_updates_live_models_once_and_preserves_history_limits_and_custom_choices() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hunter.sqlite3");
    storage::initialize(&path).unwrap();
    let legacy = json!({
        "query":"RX 6700 XT","city":"Алматы","watch_interval_seconds":15,
        "ai":{"model":"muse-ember-1.1-free","fallback_model":"hy4-flash","max_per_day":9}
    });
    let old = legacy.to_string();
    let custom = json!({"ai":{"model":"custom","fallback_model":"backup"},"extra":42}).to_string();
    let db = storage::connect(&path).unwrap();
    db.execute_batch("PRAGMA user_version=17;").unwrap();
    db.execute(
        "INSERT INTO runs(id,started_at,status,profile,owner_user_id)
         VALUES(1,'now','completed',?1,7),(2,'now','watching',?1,7)",
        [&old],
    )
    .unwrap();
    db.execute("INSERT INTO watches(owner_user_id,run_id,profile,interval_seconds,active,created_at,updated_at)
                VALUES(7,2,?,15,1,'now','now')", [&old]).unwrap();
    storage::save_user_config(&db, 7, &old, true).unwrap();
    storage::save_user_config(&db, 8, &custom, true).unwrap();
    db.execute(
        "INSERT INTO saved_profiles(owner_user_id,name,profile,created_at,updated_at)
                VALUES(7,'test',?,'now','now')",
        [&old],
    )
    .unwrap();
    drop(db);
    storage::initialize(&path).unwrap();
    storage::initialize(&path).unwrap();
    let db = storage::connect(&path).unwrap();
    assert_eq!(
        storage::schema_version(&db).unwrap(),
        storage::SCHEMA_VERSION
    );
    let mut expected = legacy;
    expected["ai"]["model"] = json!("hy4-flash");
    expected["ai"]["fallback_model"] = Value::Null;
    for sql in [
        "SELECT profile FROM user_configs WHERE telegram_user_id=7 AND setup_completed=1",
        "SELECT profile FROM saved_profiles WHERE owner_user_id=7 AND name='test'",
        "SELECT profile FROM watches WHERE run_id=2 AND active=1 AND interval_seconds=15",
        "SELECT profile FROM runs WHERE id=2 AND status='watching'",
    ] {
        let raw: String = db.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw).unwrap(),
            expected,
            "{sql}"
        );
    }
    assert_eq!(storage::user_config(&db, 8).unwrap().unwrap().0, custom);
    let archive = storage::find_run(&db, 1).unwrap().unwrap().profile;
    assert_eq!(archive, old);
    assert_eq!(
        Config::from_profile_json(&archive).unwrap().ai.model,
        "hy4-flash"
    );
    assert!(dir.path().join("hunter.sqlite3.v17.bak").is_file());
}
