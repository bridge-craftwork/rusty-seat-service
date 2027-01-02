//! The router end to end: the §8 board bid through `/bid`, known calls
//! (checked against `rbb call`), the BEN forwarding (against a stand-in BEN),
//! CORS, and the §6 errors.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use axum::{
    body::Body,
    extract::RawQuery,
    http::{Request, StatusCode},
    routing::get,
    Json, Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use rusty_seat_service::{
    app,
    bidder::{Bidder, Explanations},
    db,
    version::Versions,
    AppState,
};

/// The bidder most tests use: Brill's free text (the default), which their
/// assertions on the wording read. The standard's line has its own tests below.
fn bidder() -> Arc<Bidder> {
    static BIDDER: OnceLock<Arc<Bidder>> = OnceLock::new();
    BIDDER
        .get_or_init(|| Arc::new(Bidder::new("21GF-GIB").unwrap()))
        .clone()
}

/// The service as it is switched to the robot explanation standard
/// (`RUSTY_EXPLANATIONS=standard`).
fn standard_bidder() -> Arc<Bidder> {
    static BIDDER: OnceLock<Arc<Bidder>> = OnceLock::new();
    BIDDER
        .get_or_init(|| {
            Arc::new(Bidder::with_explanations("21GF-GIB", Explanations::Standard).unwrap())
        })
        .clone()
}

/// A stand-in BEN: answers /lead and /play with the query it was sent.
async fn fake_ben() -> String {
    async fn echo(RawQuery(q): RawQuery) -> Json<Value> {
        Json(json!({ "card": "SA", "who": "fake", "query": q }))
    }
    let ben = Router::new()
        .route("/lead", get(echo))
        .route("/play", get(echo));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, ben).await.unwrap() });
    format!("http://{addr}")
}

/// A fresh database file for one test.
fn db_path(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "rusty-seat-test-{tag}-{}-{:?}.db",
        std::process::id(),
        std::thread::current().id()
    ))
}

fn test_versions() -> Versions {
    Versions::new("21GF-GIB", |k| match k {
        "PLAYER_IMAGE" => Some("ghcr.io/lorserker/ben-play:0.8.8.7".into()),
        "IMAGE_TAG" => Some("main".into()),
        _ => None,
    })
}

async fn router() -> Router {
    router_on(db_path("router")).await
}

/// The router on the database at `path`.
async fn router_on(path: std::path::PathBuf) -> Router {
    router_with(path, bidder()).await
}

async fn router_with(path: std::path::PathBuf, bidder: Arc<Bidder>) -> Router {
    let state = Arc::new(AppState {
        started_at: Instant::now(),
        version: "test",
        dashboard_secret: Some("test".into()),
        db: db::open(path.to_str().unwrap()).await.unwrap(),
        bidder,
        http: reqwest::Client::new(),
        ben_url: fake_ben().await,
        versions: test_versions(),
    });
    app(state)
}

/// GET `uri` with Brill's Origin: status, the CORS header, the JSON body.
async fn get_json(app: &Router, uri: &str) -> (StatusCode, Option<String>, Value) {
    let req = Request::get(uri)
        .header("Origin", "https://brill.aalborgdata.dk")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let cors = res
        .headers()
        .get("access-control-allow-origin")
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, cors, body)
}

fn enc(s: &str) -> String {
    s.replace('"', "%22")
        .replace(' ', "%20")
        .replace(',', "%2C")
        .replace('[', "%5B")
        .replace(']', "%5D")
}

/// `/bid` for one seat of §8's board 7 (dealer N, N/S vulnerable, IMPs).
fn s8_bid(seat: char, ctx: &str) -> String {
    let hand = match seat {
        'N' => "AKQ82.AJ4.KT9.76",
        'E' => "J9.KQ98.876.J432",
        'S' => "T73.762.A54.Q985",
        _ => "654.T53.QJ32.AKT",
    };
    format!("/bid?seat={seat}&dealer=N&vul=NS&matchtype=IMP&board=7&ctx={ctx}&hand={hand}")
}

fn auction_over(ctx: &str) -> bool {
    let tokens: Vec<&str> = (0..ctx.len() / 2).map(|i| &ctx[2 * i..2 * i + 2]).collect();
    let n = tokens.len();
    let any_bid = tokens.iter().any(|t| *t != "--");
    (any_bid && n >= 4 && tokens[n - 3..].iter().all(|t| *t == "--")) || (!any_bid && n == 4)
}

#[tokio::test]
async fn root_answers_with_cors() {
    let app = router().await;
    let (status, cors, body) = get_json(&app, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cors.as_deref(), Some("*"));
    assert_eq!(body["service"], "rusty-seat-service");
    assert_eq!(body["card"], "21GF-GIB");
    assert_eq!(body["player_version"], "0.8.8.7");
    // The old key, for one release (version::LEGACY_ALIASES).
    assert_eq!(body["ben_version"], "0.8.8.7");
    // What the host asks of every engine (seat-api §4): the build answering,
    // and the players by seat on every request.
    assert_eq!(body["engine"], "Rusty");
    assert_eq!(
        body["version"],
        format!("test (rbb {})", body["rbb_version"].as_str().unwrap())
    );
    assert_eq!(body["defaults"]["ourSystem"], "21GF-GIB");
    let plays: Vec<&str> = body["playsSystems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(plays[0], "21GF-GIB");
    // This test's default has no public name: it is listed as itself, then
    // the published cards (seat-api §3, Several cards).
    assert_eq!(&plays[1..], ["Rusty", "Rusty-21GF", "Rusty-Precision"]);
    for absent in ["readsSystems", "cardings"] {
        assert!(body.get(absent).is_none(), "{absent}");
    }
    assert!(
        body["build"].as_str().unwrap().starts_with("rbb "),
        "{body}"
    );
    assert_eq!(body["service_version"], "test");
    assert_eq!(body["players"], true);
}

/// The players (seat-api §3) are read and do not change the call.
#[tokio::test]
async fn players_accepted() {
    let app = router().await;
    let plain = s8_bid('S', "1S--");
    let (_, _, a) = get_json(&app, &plain).await;
    let named =
        format!("{plain}&north=Brill&east=WBridge5&south=Rusty&west=WBridge5&event=Robot%20match");
    let (status, _, b) = get_json(&app, &named).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(a["bid"], b["bid"]);
}

/// `/version` names what is running: the service's build, the engine, the
/// rule pack, the card and the card player.
#[tokio::test]
async fn version_names_what_runs() {
    let app = router().await;
    let (status, cors, body) = get_json(&app, "/version").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cors.as_deref(), Some("*"));
    for key in [
        "git_describe",
        "git_sha",
        "image_tag",
        "rbb_version",
        "rbb_tag",
        "rbb_commit",
        "convention_card_tag",
        "convention_card_commit",
        "pack_id",
        "pack_source_commit",
        "card",
        "player_image",
        "player_version",
        "ben_image",
        "ben_version",
        "uptime_seconds",
    ] {
        assert!(!body[key].is_null(), "/version lacks {key}: {body}");
    }
    assert_eq!(body["image_tag"], "main");
    assert_eq!(body["player_image"], "ghcr.io/lorserker/ben-play:0.8.8.7");
    assert_eq!(body["ben_image"], body["player_image"]);
    assert_ne!(body["rbb_version"], "unknown");
    assert_ne!(body["pack_id"], "unknown");
}

/// The history is behind the dashboard key, and a start-up records a row
/// only when the versions change.
#[tokio::test]
async fn deployments_are_recorded_on_change() {
    use chrono::{TimeZone, Utc};
    use db::deployments::{all, record_if_changed};

    let path = db_path("deployments");
    let _ = std::fs::remove_file(&path);
    let pool = db::open(path.to_str().unwrap()).await.unwrap();
    let first = test_versions();
    let day = |d| Utc.with_ymd_and_hms(2026, 11, d, 12, 0, 0).unwrap();

    let row = record_if_changed(&pool, &first, day(1)).await.unwrap();
    assert_eq!(row.unwrap().started_at, "2026-11-01T12:00:00Z");
    // A restart of the same build: nothing new.
    assert!(record_if_changed(&pool, &first, day(2))
        .await
        .unwrap()
        .is_none());
    // A new card player: a row.
    let mut second = first.clone();
    second.player_image = "ghcr.io/lorserker/ben-play:0.8.8.8".into();
    second.player_version = "0.8.8.8".into();
    assert!(record_if_changed(&pool, &second, day(3))
        .await
        .unwrap()
        .is_some());
    // Back to the first versions: a row again (a rollback is a deployment).
    assert!(record_if_changed(&pool, &first, day(4))
        .await
        .unwrap()
        .is_some());
    let rows = all(&pool).await.unwrap();
    let bens: Vec<&str> = rows
        .iter()
        .map(|r| r.versions.player_version.as_str())
        .collect();
    assert_eq!(bens, ["0.8.8.7", "0.8.8.8", "0.8.8.7"]);

    // The route: 401 without the key, the rows with it.
    let app = router_on(path).await;
    let (status, _, _) = get_json(&app, "/deployments").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, body) = get_json(&app, "/deployments?key=test").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["deployments"].is_array(), "{body}");
    let row = &body["deployments"][0];
    assert_eq!(row["player_version"], "0.8.8.7", "{body}");
    assert_eq!(row["ben_version"], row["player_version"], "{body}");
}

/// §8 and §9: every seat of the board is asked in turn, each answer is
/// legal (the server checks), explained, and carries the CORS header, until
/// three passes close the auction. East-West are sent the meanings, as
/// Brill sends them.
#[tokio::test]
async fn worked_example_bids_to_the_end() {
    let app = router().await;
    let seats = ['N', 'E', 'S', 'W'];
    let mut ctx = String::new();
    let mut meanings: Vec<String> = Vec::new();
    for turn in 0..40 {
        if auction_over(&ctx) {
            break;
        }
        let seat = seats[turn % 4];
        let mut uri = s8_bid(seat, &ctx);
        let opp_text: Vec<String> = meanings
            .iter()
            .enumerate()
            .map(|(i, m)| {
                // An entry for a call of this seat's own side is withheld.
                if (i % 2) == (turn % 2) {
                    String::new()
                } else {
                    m.clone()
                }
            })
            .collect();
        if opp_text.iter().any(|m| !m.is_empty()) {
            uri += &format!(
                "&meanings={}",
                enc(&serde_json::to_string(&opp_text).unwrap())
            );
        }
        let (status, cors, body) = get_json(&app, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        assert_eq!(cors.as_deref(), Some("*"));
        let bid = body["bid"].as_str().unwrap();
        assert_eq!(bid.len(), 2, "{bid}");
        let explanation = body["explanation"].as_str().unwrap();
        assert!(
            !explanation.is_empty(),
            "{seat} {ctx}+{bid}: no explanation"
        );
        assert!(body["alert"].is_boolean());
        ctx.push_str(bid);
        meanings.push(explanation.to_string());
    }
    assert!(auction_over(&ctx), "auction did not end: {ctx}");
    assert!(ctx.len() >= 8);
}

async fn call(app: &Router, seat: char, dealer: char, ctx: &str, hand: &str) -> Value {
    let uri = format!("/bid?seat={seat}&dealer={dealer}&vul=None&ctx={ctx}&hand={hand}");
    let (status, _, body) = get_json(app, &uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

/// Calls checked against `rbb call ... -c cards/bbsa/21GF-GIB.bbsa`.
#[tokio::test]
async fn known_calls() {
    let app = router().await;

    let b = call(&app, 'N', 'N', "", "AQ5.KJ3.Q984.K32").await;
    assert_eq!(b["bid"], "1N");
    let text = b["explanation"].as_str().unwrap();
    assert!(
        text.contains("15-17 HCP") && text.contains("balanced"),
        "{text}"
    );
    assert_eq!(b["alert"], false);

    let b = call(&app, 'S', 'N', "1N--", "K864.Q752.J3.A54").await;
    assert_eq!(b["bid"], "2C");
    assert_eq!(b["alert"], true);
    let text = b["explanation"].as_str().unwrap();
    assert!(text.starts_with("Stayman"), "{text}");
    assert!(
        text.contains("artificial") && text.contains("forcing"),
        "{text}"
    );

    // A transfer: announced under the ACBL, alerted under the WBF, which
    // the service follows (no announcements).
    let b = call(&app, 'S', 'N', "1N--", "865.KJ952.83.T42").await;
    assert_eq!(b["bid"], "2D");
    assert_eq!(b["alert"], true);

    let b = call(&app, 'N', 'N', "1N--2C--", "AQ5.KJ3.Q984.K32").await;
    assert_eq!(b["bid"], "2D");
    let b = call(&app, 'N', 'N', "1N--2C--", "AQ54.KJ3.Q98.K32").await;
    assert_eq!(b["bid"], "2S");
}

/// A hand no rule covers passes, and the opponents are told what the pass
/// shows as partner reads it ("No opening bid; 0-11 HCP", or "Pass" when
/// no rule reads it either), never the engine's "No rule applies". The hand is board 90000103 of Brill's round
/// robin (10 HCP and seven clubs, second seat; rusty-bidding-bot ticket
/// 2026-10-09/01). Once a rule opens it the check has nothing to test: find
/// another hand with no rule.
#[tokio::test]
async fn no_rule_pass_says_pass() {
    let app = router().await;
    let b = call(&app, 'W', 'S', "--", ".42.Q965.AKJT765").await;
    let text = b["explanation"].as_str().unwrap();
    assert!(!text.contains("No rule"), "{text}");
    if b.get("rule").is_none() {
        assert_eq!(b["bid"], "--");
        assert!(!text.is_empty(), "{text}");
    }
}

#[tokio::test]
async fn same_request_same_answer() {
    let app = router().await;
    let uri = s8_bid('S', "1S--");
    let (_, _, first) = get_json(&app, &uri).await;
    for _ in 0..3 {
        // Other seats' requests in between must not change it (§6).
        get_json(&app, &s8_bid('W', "1S--2S")).await;
        let (_, _, again) = get_json(&app, &uri).await;
        assert_eq!(first, again);
    }
}

#[tokio::test]
async fn matchtype_and_extras_accepted() {
    let app = router().await;
    for extra in [
        "&matchtype=MP",
        "&matchtype=IMP",
        "",
        "&tournament=mp",
        "&partnerMeanings=true",
        "&dealno=12",
        "&card=21GF-GIB",
    ] {
        let uri = format!("{}{extra}", s8_bid('S', "1S--"));
        let (status, _, body) = get_json(&app, &uri).await;
        assert_eq!(status, StatusCode::OK, "{extra}: {body}");
    }
}

#[tokio::test]
async fn malformed_requests_are_errors() {
    let app = router().await;
    for (uri, error) in [
        (
            "/bid?seat=N&dealer=N&vul=None&ctx=".to_string(),
            "Missing 'hand' parameter",
        ),
        (s8_bid('W', "1S--"), "seat W disagrees"),
        (s8_bid('S', "1S-"), "ctx:"),
        (s8_bid('N', "1S------"), "the auction is already over"),
        (
            "/bid?seat=N&dealer=N&vul=None&ctx=&hand=AKQ82.AJ4.KT9.7".to_string(),
            "12 cards",
        ),
        (
            format!("{}&card=NoSuchCard", s8_bid('S', "1S--")),
            "no stock card",
        ),
    ] {
        let (status, cors, body) = get_json(&app, &uri).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert_eq!(cors.as_deref(), Some("*"));
        let e = body["error"].as_str().unwrap();
        assert!(e.contains(error), "{uri}: {e}");
    }
}

/// /lead and /play reach BEN with the query as Brill sent it, plus
/// `tournament` when only `matchtype` says how the board is scored.
#[tokio::test]
async fn lead_and_play_are_forwarded() {
    let app = router().await;
    let lead = "seat=E&dealer=N&vul=NS&board=7&ctx=1S--2S--4S------&hand=J9.KQ98.876.J432";
    let (status, cors, body) = get_json(&app, &format!("/lead?{lead}")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cors.as_deref(), Some("*"));
    assert_eq!(body["card"], "SA");
    assert_eq!(body["who"], "fake");
    assert_eq!(body["query"], lead);

    let play = "seat=N&dealer=N&vul=NS&ctx=1S--2S--4S------&hand=AKQ82.AJ4.KT9.76\
                &dummy=T73.762.A54.Q985&played=HK";
    let (_, _, body) = get_json(&app, &format!("/play?{play}&matchtype=MP")).await;
    assert_eq!(body["query"], format!("{play}&matchtype=MP&tournament=MP"));
    let (_, _, body) = get_json(&app, &format!("/play?{play}&matchtype=IMP")).await;
    assert_eq!(
        body["query"],
        format!("{play}&matchtype=IMP&tournament=IMP")
    );
    // A tournament of the caller's own is left alone.
    let (_, _, body) = get_json(&app, &format!("/play?{play}&matchtype=MP&tournament=IMP")).await;
    assert_eq!(body["query"], format!("{play}&matchtype=MP&tournament=IMP"));
}

#[tokio::test]
async fn ben_down_is_an_error() {
    let state = Arc::new(AppState {
        started_at: Instant::now(),
        version: "test",
        dashboard_secret: Some("test".into()),
        db: db::open(
            std::env::temp_dir()
                .join(format!("rusty-seat-test-down-{}.db", std::process::id()))
                .to_str()
                .unwrap(),
        )
        .await
        .unwrap(),
        bidder: bidder(),
        http: reqwest::Client::new(),
        // Nothing listens on port 9 (discard).
        ben_url: "http://127.0.0.1:9".into(),
        versions: test_versions(),
    });
    let app = app(state);
    let (status, cors, body) = get_json(&app, "/lead?seat=E").await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(cors.as_deref(), Some("*"));
    assert!(body["error"].as_str().unwrap().contains("BEN /lead"));
}

/// The pre-flight a bearer token would cause: 2xx, no token needed, and
/// `Authorization` allowed.
#[tokio::test]
async fn preflight_allows_authorization() {
    let app = router().await;
    let req = Request::builder()
        .method("OPTIONS")
        .uri("/bid")
        .header("Origin", "https://brill.aalborgdata.dk")
        .header("Access-Control-Request-Method", "GET")
        .header("Access-Control-Request-Headers", "authorization")
        .body(Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert!(res.status().is_success());
    let h = res.headers();
    assert_eq!(h["access-control-allow-origin"], "*");
    assert!(h["access-control-allow-methods"]
        .to_str()
        .unwrap()
        .contains("GET"));
    assert!(h["access-control-allow-headers"]
        .to_str()
        .unwrap()
        .to_lowercase()
        .contains("authorization"));
}

/// The cards the service plays live load (`RBB_CARD` defaults to
/// Brill-GIB-BBO; v0.12.10 defaulted to Standard-Modern-Precision-KK for the
/// 2026 Brill Cup, and a request may still name it):
/// its JSON comes through the card schema migration (bridge-card 2.0).
#[test]
fn brill_card_loads() {
    Bidder::new("Standard-Modern-Precision-KK").unwrap();
    Bidder::new("Brill-GIB-BBO").unwrap();
    // `RBB_CARD=Brill`: Brill's own default system, for a host that runs it.
    Bidder::new("Brill").unwrap();
}

/// `meanings` (seat-api §3, §5): the opponents' entries are read, partner's
/// never, and an unreadable value is no error. What a meaning does to the
/// reading is the engine's (rusty-bidding-bot `tests/meanings.rs`).
#[tokio::test]
async fn meanings_read_partners_ignored() {
    let app = router().await;
    let hand = "K864.Q752.J3.A54";
    let ask = |meanings: &str| {
        format!(
            "/bid?seat=S&dealer=N&vul=None&ctx=1N2D&hand={hand}&meanings={}",
            enc(meanings)
        )
    };
    let (status, _, plain) = get_json(&app, &ask(r#"["",""]"#)).await;
    assert_eq!(status, StatusCode::OK, "{plain}");

    // Partner's 1NT described differently: nothing changes.
    let (_, _, partner) = get_json(&app, &ask(r#"["Natural, 10-12 HCP",""]"#)).await;
    assert_eq!(partner["bid"], plain["bid"]);
    assert_eq!(partner["explanation"], plain["explanation"]);

    // The opponents' 2D announced: accepted and answered.
    let (status, _, heard) = get_json(&app, &ask(r#"["","Cappelletti: both majors"]"#)).await;
    assert_eq!(status, StatusCode::OK, "{heard}");
    assert!(heard["bid"].is_string());

    let (status, _, bad) = get_json(&app, &ask("not json")).await;
    assert_eq!(status, StatusCode::OK, "{bad}");
    assert_eq!(bad["bid"], plain["bid"]);
}

/// With no DASHBOARD_SECRET the dashboard and the history stay shut, whatever
/// key is sent, and the seat API still answers (the image starts with no
/// configuration).
#[tokio::test]
async fn no_secret_shuts_the_dashboard() {
    let path = db_path("no-secret");
    let state = Arc::new(AppState {
        started_at: Instant::now(),
        version: "test",
        dashboard_secret: None,
        db: db::open(path.to_str().unwrap()).await.unwrap(),
        bidder: bidder(),
        http: reqwest::Client::new(),
        ben_url: fake_ben().await,
        versions: test_versions(),
    });
    let app = app(state);
    for uri in [
        "/dashboard",
        "/dashboard?key=",
        "/dashboard?key=test",
        "/deployments?key=test",
    ] {
        let res = app
            .clone()
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
    let (status, _, _) = get_json(&app, "/healthz").await;
    assert_eq!(status, StatusCode::OK);
}

// ── The robot explanation standard (RUSTY_EXPLANATIONS) ──────────────────

/// A line of the standard: the six keys first, in order, then flags, then
/// perhaps ` :: ` and a text. A small reader of draft 4.1 and 4.4 (the
/// engine's tests hold the full grammar).
fn assert_standard_line(line: &str) {
    assert!(!line.contains('\n'), "{line:?}");
    assert!(
        !line.starts_with("Infos.") && !line.starts_with("Alert."),
        "the seat API carries the bare line (§5): {line:?}"
    );
    let (ranges, text) = match line.split_once(" :: ") {
        Some((r, t)) => (r, Some(t)),
        None => (line, None),
    };
    if let Some(t) = text {
        assert!(!t.is_empty() && !t.contains(" :: "), "{line:?}");
        assert!(t.matches(": ").count() <= 1, "{line:?}");
    }
    let items: Vec<&str> = ranges.split(',').collect();
    for (item, key) in items.iter().zip(["S", "H", "D", "C", "HCP", "Total"]) {
        let (k, v) = item.split_once('=').unwrap_or_else(|| panic!("{line:?}"));
        assert_eq!(k, key, "{line:?}");
        assert!(
            v.chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '(' | ')')),
            "{line:?}"
        );
    }
    assert!(items.len() >= 6, "{line:?}");
    for flag in &items[6..] {
        assert!(
            !flag.contains('=')
                && flag
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || "/()1".contains(c)),
            "flag {flag:?} in {line:?}"
        );
    }
}

#[test]
fn explanations_setting_reads_standard_or_brill() {
    assert_eq!("standard".parse(), Ok(Explanations::Standard));
    assert_eq!("Brill".parse(), Ok(Explanations::Brill));
    assert_eq!("".parse(), Ok(Explanations::Brill));
    assert!("free".parse::<Explanations>().is_err());
    // Off by default: a deploy changes nothing until `standard` is set.
    assert_eq!(Explanations::default(), Explanations::Brill);
    assert_eq!(
        Bidder::new("21GF-GIB").unwrap().explanations(),
        Explanations::Brill
    );
    assert_eq!(standard_bidder().explanations(), Explanations::Standard);
    assert_eq!(bidder().explanations(), Explanations::Brill);
}

/// The guard: the answer's `explanation` is the bare line, the ranges come
/// first (Brill's 300-character cap cuts the text before them), `alert`
/// still follows the WBF rule flag, and the default (`brill`) writes
/// the free text.
#[tokio::test]
async fn standard_explanations_are_bare_lines_and_brill_is_the_rollback() {
    let app = router_with(db_path("standard"), standard_bidder()).await;
    let b = call(&app, 'N', 'N', "", "AQ5.KJ3.Q984.K32").await;
    assert_eq!(b["bid"], "1N");
    let line = b["explanation"].as_str().unwrap();
    assert_standard_line(line);
    assert!(
        line.starts_with("S=2-5,H=2-5,D=2-5,C=2-5,HCP=15-17,"),
        "{line}"
    );
    assert!(line.contains(",NAT"), "{line}");
    assert!(line.contains(" :: 15-17 HCP, balanced"), "{line}");
    assert_eq!(b["alert"], false);

    // Stayman: artificial, asking, forcing, and alerted by the WBF rule.
    let b = call(&app, 'S', 'N', "1N--", "K864.Q752.J3.A54").await;
    assert_eq!(b["bid"], "2C");
    assert_eq!(b["alert"], true);
    let line = b["explanation"].as_str().unwrap();
    assert_standard_line(line);
    assert!(line.contains(",ART,ASK,F1 :: Stayman"), "{line}");

    // A transfer and its completion: the completion adds nothing here, so
    // it is ranges alone, with no separator.
    let b = call(&app, 'S', 'N', "1N--", "865.KJ952.83.T42").await;
    assert_eq!(b["bid"], "2D");
    let line = b["explanation"].as_str().unwrap();
    assert_standard_line(line);
    assert!(line.contains(",ART,TRF,F1"), "{line}");
    assert!(line.contains("!H"), "suits as !H: {line}");

    // The rollback: the same board under `brill` is the old free text.
    let old = router().await;
    let b = call(&old, 'N', 'N', "", "AQ5.KJ3.Q984.K32").await;
    let text = b["explanation"].as_str().unwrap();
    assert!(text.starts_with("15-17 HCP, balanced"), "{text}");
    assert!(!text.contains(" :: "), "{text}");
}

/// §8's board with the standard on: every explanation is a line, none is
/// longer than Brill reads (300 characters, §5), and the lines go back to
/// the engine as the opponents' `meanings` and are read without an error.
#[tokio::test]
async fn standard_worked_example_bids_to_the_end() {
    let app = router_with(db_path("standard-example"), standard_bidder()).await;
    let seats = ['N', 'E', 'S', 'W'];
    let mut ctx = String::new();
    let mut meanings: Vec<String> = Vec::new();
    for turn in 0..40 {
        if auction_over(&ctx) {
            break;
        }
        let seat = seats[turn % 4];
        let mut uri = s8_bid(seat, &ctx);
        let opp_text: Vec<String> = meanings
            .iter()
            .enumerate()
            .map(|(i, m)| {
                if (i % 2) == (turn % 2) {
                    String::new()
                } else {
                    m.clone()
                }
            })
            .collect();
        if opp_text.iter().any(|m| !m.is_empty()) {
            uri += &format!(
                "&meanings={}",
                enc(&serde_json::to_string(&opp_text).unwrap())
            );
        }
        let (status, _, body) = get_json(&app, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        let bid = body["bid"].as_str().unwrap();
        let line = body["explanation"].as_str().unwrap();
        assert_standard_line(line);
        assert!(line.chars().count() <= 300, "{} chars: {line}", line.len());
        ctx.push_str(bid);
        meanings.push(line.to_string());
    }
    assert!(auction_over(&ctx), "auction did not end: {ctx}");
}

/// ABRA's `ourSystem`: a listed name is played, an unlisted one is a 400,
/// and `theirSystem` is ignored. The `GET /` query forms answer the same.
#[tokio::test]
async fn our_system_is_played_or_refused() {
    let app = router().await;
    let (_, _, root) = get_json(&app, "/?eventType=match&event=x&partner=a&opponents=b").await;
    assert_eq!(root["engine"], "Rusty");
    assert_eq!(root["defaults"]["ourSystem"], "21GF-GIB");
    let base = s8_bid('N', "");
    let (st, _, v) = get_json(
        &app,
        &format!("{base}&ourSystem=21GF-DEFAULT&theirSystem=SAYC"),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["card"], "21GF-DEFAULT");
    let (st, _, v) = get_json(&app, &base).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["card"], "21GF-GIB");
    let (st, _, v) = get_json(&app, &format!("{base}&ourSystem=SAYC-Nonsense")).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("ourSystem"), "{v}");
}

/// The service as it runs: the default card is Rusty's own, Brill-GIB-BBO.
async fn default_router() -> Router {
    static BIDDER: OnceLock<Arc<Bidder>> = OnceLock::new();
    let b = BIDDER
        .get_or_init(|| Arc::new(Bidder::new("Brill-GIB-BBO").unwrap()))
        .clone();
    router_with(db_path("default"), b).await
}

/// GET `uri`: status, content type and the text of the body.
async fn get_text(app: &Router, uri: &str) -> (StatusCode, Option<String>, String) {
    let res = app
        .clone()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let ct = res
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string());
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (status, ct, String::from_utf8_lossy(&bytes).into_owned())
}

/// `GET /` under the Seat Robot API rules for several cards: the three
/// published names, the default, nearest, generic systems, every flag stated.
#[tokio::test]
async fn root_lists_the_published_cards_and_states_every_flag() {
    let app = default_router().await;
    let (st, _, body) = get_json(&app, "/").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        body["playsSystems"],
        json!(["Rusty", "Rusty-21GF", "Rusty-Precision"])
    );
    assert_eq!(body["defaults"], json!({ "ourSystem": "Rusty" }));
    assert_eq!(
        body["nearest"],
        json!({
            "Rusty": ["GIB-BBO", "21GF"],
            "Rusty-21GF": ["21GF", "GIB-BBO"],
            "Rusty-Precision": ["PRECISION"],
        })
    );
    assert_eq!(
        body["genericSystems"],
        json!({
            "Rusty": "GIB-BBO",
            "Rusty-21GF": "21GF",
            "Rusty-Precision": "PRECISION",
        })
    );
    for (flag, on) in [
        ("players", true),
        ("cc", true),
        ("manualAlerts", false),
        ("dummyProgress", false),
        ("match", false),
        ("carding", false),
        ("samples", false),
        ("readings", false),
    ] {
        assert_eq!(body[flag], json!(on), "{flag}");
    }
    // Internal names are not published.
    let text = body["playsSystems"].to_string();
    assert!(
        !text.contains("21GF-GIB") && !text.contains("Brill-GIB-BBO"),
        "{text}"
    );
    // The session form answers the same.
    let (_, _, again) = get_json(
        &app,
        "/?eventType=daily&event=x&partner=Brill&opponents=Brill",
    )
    .await;
    assert_eq!(again["playsSystems"], body["playsSystems"]);
}

/// `GET /cc?system=` serves each published card as a `.bbsa`; the default
/// when `system` is missing; 404 with the names for an unknown one.
#[tokio::test]
async fn cc_serves_each_card_and_404s_an_unknown_one() {
    let app = default_router().await;
    for name in ["Rusty", "Rusty-21GF", "rusty-precision"] {
        let (st, ct, text) = get_text(&app, &format!("/cc?system={name}")).await;
        assert_eq!(st, StatusCode::OK, "{name}");
        assert!(ct.unwrap().starts_with("text/plain"), "{name}");
        assert!(
            text.starts_with("System type = "),
            "{name}: {}",
            &text[..40.min(text.len())]
        );
        assert!(text.contains("Opponent type = "), "{name}");
    }
    let (_, _, default) = get_text(&app, "/cc").await;
    let (_, _, rusty) = get_text(&app, "/cc?system=Rusty").await;
    assert_eq!(default, rusty);
    let (_, _, gen21) = get_text(&app, "/cc?system=Rusty-21GF").await;
    assert_ne!(gen21, rusty);
    let (st, _, v) = get_json(&app, "/cc?system=Nonsense").await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let err = v["error"].as_str().unwrap();
    assert!(err.contains("Rusty-Precision"), "{err}");
}

/// Published names are played; the old internal names still work but are
/// not listed; an unknown name is a 400.
#[tokio::test]
async fn our_system_takes_published_and_old_names() {
    let app = default_router().await;
    let base = s8_bid('N', "");
    for (asked, played) in [
        ("Rusty", "Brill-GIB-BBO"),
        ("Rusty-21GF", "21GF-DEFAULT"),
        ("Rusty-Precision", "Standard-Modern-Precision-KK"),
        ("rusty-21gf", "21GF-DEFAULT"),
        ("Brill-GIB-BBO", "Brill-GIB-BBO"),
        ("21GF-DEFAULT", "21GF-DEFAULT"),
        ("21GF-GIB", "21GF-GIB"),
        (
            "Standard-Modern-Precision-KK",
            "Standard-Modern-Precision-KK",
        ),
    ] {
        let (st, _, v) = get_json(&app, &format!("{base}&ourSystem={asked}")).await;
        assert_eq!(st, StatusCode::OK, "{asked}: {v}");
        assert_eq!(v["card"], played, "{asked}");
        // Required on every call since 2026-12-29 (seat-api §5).
        assert!(
            v["explanation"].is_string() && v["alert"].is_boolean(),
            "{asked}: {v}"
        );
    }
    let (st, _, v) = get_json(&app, &format!("{base}&ourSystem=SAYC")).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("Rusty-21GF"), "{v}");
}
