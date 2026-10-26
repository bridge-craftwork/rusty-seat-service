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

use crate::bidder::{Answer, BidError};
use crate::observability::events::record_event;
use crate::query::{parse_matchtype, BidQuery, Params};
use crate::SharedState;

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/", get(root))
        .route("/bid", get(bid))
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

async fn root(State(state): State<SharedState>) -> Json<serde_json::Value> {
    Json(json!({
        "service": "rusty-seat-service",
        "version": state.version,
        "card": state.bidder.default_card(),
    }))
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

/// BEN's answer to the same request, as BEN gave it. BEN (up to 0.8.8.7)
/// reads the scoring from `tournament` only, and keeps it for later requests
/// that send none, so every request without a `tournament` gets one: from
/// `matchtype` or `scoring`, and IMP (the seat API's default) without them.
async fn forward(
    state: &SharedState,
    endpoint: &str,
    params: &Params,
    raw: Option<String>,
) -> Response {
    let mut query = raw.unwrap_or_default();
    if !params.contains_key("tournament") {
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
    );
    (status, [(header::CONTENT_TYPE, content_type)], body).into_response()
}
