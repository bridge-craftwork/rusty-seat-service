//! The seat API (docs/seat-api.txt §4): `GET /`, `/bid` from the engine, and
//! `/lead` and `/play` forwarded to BEN.

use std::time::Instant;

use axum::{
    extract::{Query, RawQuery, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use bridge_types::ScoringMethod;
use serde_json::json;

use crate::bidder::{Answer, BidError, PUBLIC_CARDS};
use crate::observability::events::record_event;
use crate::query::{parse_matchtype, BidQuery, Params};
use crate::SharedState;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/", get(root))
        .route("/bid", get(bid))
        .route("/cc", get(cc))
        .route("/lead", get(lead))
        .route("/play", get(play))
}

/// A non-2xx answer with `{"error": ...}` (§6).
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

/// `GET /` (§4: answers 200): the service, its card and the versions
/// running, as `/version` has them.
/// `GET /`: what is running (as `/version`), plus what the host asks every
/// engine for (§4): the build answering, as `engine` / `version` / `build`
/// (`version` is the bidding engine's, rusty-bidding-bot, since that is
/// what decides the calls; the service's own is `service_version`), and
/// `"players": true`, so that every request names who sits where (§3).
async fn root(State(state): State<SharedState>) -> Json<serde_json::Value> {
    let mut v = crate::routes::version::version_json(&state);
    if let Some(map) = v.as_object_mut() {
        let versions = &state.versions;
        map.insert("service_version".into(), json!(state.version));
        map.insert("engine".into(), json!("Rusty"));
        // The service's version and the engine's: either changes the calls.
        map.insert(
            "version".into(),
            json!(format!("{} (rbb {})", state.version, versions.rbb_version)),
        );
        // ABRA's "Say who you are" (seat-api §3, §4): the published cards
        // we can be entered with, their generic systems and nearest cards,
        // and every flag stated. No `readsSystems` (the opponents' card is
        // not chosen from their system name) or `cardings` (CardBot has no
        // named carding).
        let plays = state.bidder.plays_systems();
        let mut generic = serde_json::Map::new();
        let mut nearest = serde_json::Map::new();
        for pc in PUBLIC_CARDS {
            if plays.iter().any(|p| p == pc.public) {
                generic.insert(pc.public.into(), json!(pc.generic));
                nearest.insert(pc.public.into(), json!(pc.nearest));
            }
        }
        map.insert("playsSystems".into(), json!(plays));
        map.insert("genericSystems".into(), json!(generic));
        map.insert("nearest".into(), json!(nearest));
        map.insert(
            "defaults".into(),
            json!({ "ourSystem": state.bidder.default_system() }),
        );
        // Each part of the API we do not offer is stated false (§4).
        map.insert("cc".into(), json!(true));
        for off in [
            "manualAlerts",
            "dummyProgress",
            "match",
            "carding",
            "samples",
            "readings",
        ] {
            map.insert(off.into(), json!(false));
        }
        map.insert(
            "build".into(),
            json!(format!(
                "rbb {} {}, pack {} ({}), seat {}",
                versions.rbb_tag,
                versions.rbb_commit,
                versions.pack_id,
                versions.pack_origin,
                versions.git_describe
            )),
        );
        map.insert("players".into(), json!(true));
    }
    Json(v)
}

/// `GET /cc?system=<name>` (§4): the card behind a listed name as a `.bbsa`
/// file; the default's when `system` is missing; 404 with the names for one
/// we do not play.
async fn cc(State(state): State<SharedState>, Query(params): Query<Params>) -> Response {
    let name = params
        .get("system")
        .cloned()
        .unwrap_or_else(|| state.bidder.default_system());
    match state.bidder.card_bbsa(&name) {
        Some(text) => ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response(),
        None => ApiError(
            StatusCode::NOT_FOUND,
            format!(
                "system: no card called {name:?} (playsSystems: {})",
                state.bidder.plays_systems().join(", ")
            ),
        )
        .into_response(),
    }
}

async fn bid(
    State(state): State<SharedState>,
    Query(params): Query<Params>,
) -> Result<Json<Answer>, ApiError> {
    let q = BidQuery::parse(&params).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.0))?;
    let started = Instant::now();
    let bidder = state.bidder.clone();
    let asked = q.clone();
    let answer = tokio::task::spawn_blocking(move || bidder.bid(&asked))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("engine: {e}")))?;
    let answer = match answer {
        Ok(a) => a,
        Err(BidError::BadRequest(e)) => return Err(ApiError(StatusCode::BAD_REQUEST, e.0)),
        Err(BidError::Engine(e)) => {
            tracing::error!(event = "bid_failed", error = %e, ctx = ?params.get("ctx"));
            return Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR, e));
        }
    };
    let fields = json!({
        "board": q.board,
        "seat": q.seat.to_char().to_string(),
        "dealer": q.dealer.to_char().to_string(),
        "vul": q.vul.to_pbn(),
        "scoring": scoring_name(q.scoring),
        "ctx": params.get("ctx"),
        "card": answer.card,
        "bid": answer.bid,
        "alert": answer.alert,
        "explanation": answer.explanation,
        "rule": answer.rule,
        "ms": started.elapsed().as_millis() as u64,
        "players": q.players,
    });
    if let Err(e) = record_event(&state.db, "bid", fields).await {
        tracing::warn!(event = "record_failed", error = %e);
    }
    Ok(Json(answer))
}

fn scoring_name(s: ScoringMethod) -> &'static str {
    match s {
        ScoringMethod::Matchpoints => "MP",
        _ => "IMP",
    }
}

async fn lead(
    State(state): State<SharedState>,
    Query(params): Query<Params>,
    RawQuery(raw): RawQuery,
) -> Response {
    forward(&state, "lead", &params, raw).await
}

async fn play(
    State(state): State<SharedState>,
    Query(params): Query<Params>,
    RawQuery(raw): RawQuery,
) -> Response {
    forward(&state, "play", &params, raw).await
}

/// BEN's answer to the same request, as BEN gave it. BEN reads the scoring
/// from `tournament` only, so a `matchtype` (or `scoring`) is passed on as
/// `tournament` too when the request has none.
async fn forward(
    state: &SharedState,
    endpoint: &str,
    params: &Params,
    raw: Option<String>,
) -> Response {
    let mut query = raw.unwrap_or_default();
    if !params.contains_key("tournament")
        && (params.contains_key("matchtype") || params.contains_key("scoring"))
    {
        if !query.is_empty() {
            query.push('&');
        }
        query.push_str("tournament=");
        query.push_str(scoring_name(parse_matchtype(params)));
    }
    let url = format!("{}/{endpoint}?{query}", state.ben_url);
    let started = Instant::now();
    let reply = match state.http.get(&url).send().await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(event = "ben_unreachable", endpoint, error = %e);
            return ApiError(
                StatusCode::BAD_GATEWAY,
                format!("BEN /{endpoint} unreachable: {e}"),
            )
            .into_response();
        }
    };
    let status = StatusCode::from_u16(reply.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = reply
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    let body = match reply.bytes().await {
        Ok(b) => b,
        Err(e) => {
            return ApiError(
                StatusCode::BAD_GATEWAY,
                format!("BEN /{endpoint}: reading the answer: {e}"),
            )
            .into_response()
        }
    };
    tracing::info!(
        event = "forwarded",
        endpoint,
        status = status.as_u16(),
        ms = started.elapsed().as_millis() as u64,
        board = ?params.get("board").or(params.get("dealno")),
        seat = ?params.get("seat"),
        players = ?crate::query::Players::parse(params),
    );
    (status, [(header::CONTENT_TYPE, content_type)], body).into_response()
}
