//! The runtime rule pack (`RBB_PACK`, src/pack.rs): loaded from a file it
//! bids and reports itself, and a pack this engine cannot read is refused.
//! The pack used is the compiled-in snapshot written to a temp file, so the
//! answers can be compared with the compiled-in bidder's.

use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use rusty_seat_service::bidder::{Bidder, Explanations};
use rusty_seat_service::pack::{self, PackOrigin};
use rusty_seat_service::version::Versions;
use rusty_seat_service::{app, db, AppState};

const BID: &str = "/bid?seat=N&dealer=N&vul=NS&matchtype=IMP&board=7&ctx=&hand=AKQ82.AJ4.KT9.76";

/// A fresh file in the temp dir holding `text`.
fn temp_pack(tag: &str, text: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "rusty-seat-pack-{tag}-{}-{:?}.json",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, text).unwrap();
    path
}

/// The compiled-in snapshot with `edit` applied to its JSON.
fn edited_pack(edit: impl FnOnce(&mut Value)) -> String {
    let mut doc: Value = serde_json::from_str(rbb_assets::PACK.1).unwrap();
    edit(&mut doc);
    serde_json::to_string(&doc).unwrap()
}

async fn router(bidder: Bidder) -> Router {
    let versions = Versions::new("21GF-GIB", |_| None).with_pack(bidder.pack());
    let path = std::env::temp_dir().join(format!(
        "rusty-seat-pack-db-{}-{:?}.db",
        std::process::id(),
        std::thread::current().id()
    ));
    app(Arc::new(AppState {
        started_at: Instant::now(),
        version: "test",
        dashboard_secret: None,
        db: db::open(path.to_str().unwrap()).await.unwrap(),
        bidder: Arc::new(bidder),
        http: reqwest::Client::new(),
        ben_url: "http://127.0.0.1:9".into(),
        versions,
    }))
}

async fn get(app: &Router, uri: &str) -> (StatusCode, Value) {
    let res = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn runtime_bidder(pack_text: &str, tag: &str) -> Bidder {
    let path = temp_pack(tag, pack_text);
    let loaded = pack::from_file(&path).unwrap();
    Bidder::with_pack("21GF-GIB", Explanations::Standard, loaded).unwrap()
}

/// The pack read from a file bids as the compiled-in one does, and
/// `/version` says where the rules came from.
#[tokio::test]
async fn runtime_pack_bids_and_is_reported() {
    let compiled =
        router(Bidder::with_explanations("21GF-GIB", Explanations::Standard).unwrap()).await;
    let runtime = router(runtime_bidder(rbb_assets::PACK.1, "same")).await;

    let (status, a) = get(&compiled, BID).await;
    assert_eq!(status, StatusCode::OK, "{a}");
    let (status, b) = get(&runtime, BID).await;
    assert_eq!(status, StatusCode::OK, "{b}");
    assert_eq!(a["bid"], b["bid"]);
    assert_eq!(a["explanation"], b["explanation"]);

    let (_, v) = get(&compiled, "/version").await;
    assert_eq!(v["pack_origin"], "compiled-in");
    let (_, v) = get(&runtime, "/version").await;
    assert_eq!(v["pack_origin"], "runtime");
    // The same text has the same id and rules number either way.
    assert_eq!(v["pack_id"], rbb_assets::PACK_ID);
    assert_eq!(v["pack_rules_number"], rbb_assets::PACK_RULES_NUMBER);
    assert_eq!(v["pack_source_commit"].as_str().unwrap().len(), 40);
    let (_, root) = get(&runtime, "/").await;
    assert!(
        root["build"].as_str().unwrap().contains("runtime"),
        "{root}"
    );
}

/// A pack that differs from the compiled-in one is the one in force: its
/// stock cards are offered and played ahead of the compiled-in copies.
#[tokio::test]
async fn runtime_pack_brings_its_own_stock_cards() {
    let text = edited_pack(|doc| {
        let card = doc["stock_cards"]["21GF-GIB"].clone();
        doc["stock_cards"]["Zz-Runtime-Only"] = card;
        doc["rules_number"] = json!(9999);
    });
    let runtime = router(runtime_bidder(&text, "cards")).await;
    let compiled =
        router(Bidder::with_explanations("21GF-GIB", Explanations::Standard).unwrap()).await;

    let uri = format!("{BID}&card=Zz-Runtime-Only");
    let (status, body) = get(&runtime, &uri).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["card"], "Zz-Runtime-Only");
    let (status, _) = get(&compiled, &uri).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, v) = get(&runtime, "/version").await;
    assert_eq!(v["pack_rules_number"], 9999);
    assert_ne!(v["pack_id"], rbb_assets::PACK_ID);
    // A name only the compiled-in copies have still plays.
    let (status, _) = get(&runtime, &format!("{BID}&card=21GF-DEFAULT")).await;
    assert_eq!(status, StatusCode::OK);
}

/// A pack in a rule language this engine does not read is refused, and says so.
#[test]
fn a_pack_in_a_newer_language_is_refused() {
    let too_new = rbb_engine::LANGUAGE_VERSION + 1;
    let text = edited_pack(|doc| doc["pack"]["rule_language_version"] = json!(too_new));
    let err = pack::from_file(&temp_pack("lang", &text))
        .err()
        .expect("refused");
    let shown = format!("{err:#}");
    assert!(shown.contains("RBB_PACK="), "{shown}");
    assert!(shown.contains("language"), "{shown}");
    assert!(shown.contains(&too_new.to_string()), "{shown}");
}

#[test]
fn a_missing_or_malformed_pack_is_refused() {
    let err = pack::from_file(std::path::Path::new("/nonexistent/pack.json"))
        .err()
        .expect("refused");
    assert!(format!("{err:#}").contains("cannot read"), "{err:#}");
    assert!(pack::from_file(&temp_pack("junk", "not json")).is_err());
    // The published pack.json (no rules_number / source_commit: the fetch
    // script adds them) is refused with a pointer to the script.
    let text = edited_pack(|doc| {
        doc.as_object_mut().unwrap().remove("rules_number");
    });
    let err = pack::from_file(&temp_pack("nonum", &text))
        .err()
        .expect("refused");
    assert!(format!("{err:#}").contains("fetch_pack.py"), "{err:#}");
}

/// The deployment history records where the pack came from, and a table
/// made before those columns existed is upgraded in place.
#[tokio::test]
async fn deployments_record_the_pack_origin() {
    let path = std::env::temp_dir().join(format!("rusty-seat-pack-mig-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    // A table as the service made it before the pack columns existed.
    {
        use sqlx::{sqlite::SqliteConnectOptions, ConnectOptions};
        let mut conn = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE deployments (id INTEGER PRIMARY KEY AUTOINCREMENT, \
             started_at TEXT NOT NULL, git_describe TEXT NOT NULL, git_sha TEXT NOT NULL, \
             image_tag TEXT NOT NULL, rbb_version TEXT NOT NULL, rbb_tag TEXT NOT NULL, \
             rbb_commit TEXT NOT NULL, convention_card_tag TEXT NOT NULL, \
             convention_card_commit TEXT NOT NULL, pack_id TEXT NOT NULL, \
             pack_source_commit TEXT NOT NULL, card TEXT NOT NULL, \
             ben_image TEXT NOT NULL, ben_version TEXT NOT NULL)",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO deployments (started_at, git_describe, git_sha, image_tag, rbb_version, \
             rbb_tag, rbb_commit, convention_card_tag, convention_card_commit, pack_id, \
             pack_source_commit, card, ben_image, ben_version) \
             VALUES ('2026-12-01T00:00:00Z','v0','s','t','0','v0','c','v0','c','1-x','u','Brill','i','v')",
        )
        .execute(&mut conn)
        .await
        .unwrap();
    }

    let pool = db::open(path.to_str().unwrap()).await.unwrap();
    let info = pack::from_text(rbb_assets::PACK.1, "x").unwrap().info;
    assert_eq!(info.origin, PackOrigin::Runtime);
    let v = Versions::new("21GF-GIB", |_| None).with_pack(&info);
    let now = chrono::Utc::now();
    let row = db::deployments::record_if_changed(&pool, &v, now)
        .await
        .unwrap();
    assert!(row.is_some());
    let rows = db::deployments::all(&pool).await.unwrap();
    // The old row reads as unknown; the new one names its pack.
    assert_eq!(rows[0].versions.pack_origin, "");
    assert_eq!(rows[0].versions.pack_rules_number, 0);
    assert_eq!(rows[1].versions.pack_origin, "runtime");
    assert_eq!(
        rows[1].versions.pack_rules_number,
        rbb_assets::PACK_RULES_NUMBER as i64
    );
    // The compiled-in pack of the same text is a different deployment.
    let c = Versions::new("21GF-GIB", |_| None);
    assert!(db::deployments::record_if_changed(&pool, &c, now)
        .await
        .unwrap()
        .is_some());
}

/// CI: the pack pinned in pack.ref (fetched by scripts/fetch_pack.py into
/// `RBB_PACK_FILE`) loads with this engine and bids. Skipped when unset.
#[tokio::test]
async fn the_pinned_pack_loads_and_bids() {
    let Ok(path) = std::env::var("RBB_PACK_FILE") else {
        eprintln!("RBB_PACK_FILE not set: skipped");
        return;
    };
    let loaded = pack::from_file(std::path::Path::new(&path)).unwrap();
    let bidder = Bidder::with_pack("Brill-GIB-BBO", Explanations::Standard, loaded).unwrap();
    let app = router(bidder).await;
    let (status, body) = get(&app, BID).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, v) = get(&app, "/version").await;
    assert_eq!(v["pack_origin"], "runtime");
}
