//! `/version`: what is running (`crate::version::Versions`), public like
//! `/`. `/deployments?key=<DASHBOARD_SECRET>`: the history of what ran
//! (`db::deployments`), oldest first, behind the dashboard's key.

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use crate::db::deployments;
use crate::SharedState;

#[derive(Deserialize)]
pub struct KeyQuery {
    key: Option<String>,
}

pub fn router() -> Router<SharedState> {
    Router::new()
        .route("/version", get(version))
        .route("/deployments", get(history))
}

/// The versions, the service name and its Cargo version, and the uptime.
pub fn version_json(state: &SharedState) -> serde_json::Value {
    let mut v = serde_json::to_value(&state.versions).unwrap_or_else(|_| json!({}));
    crate::version::add_legacy_aliases(&mut v);
    if let Some(map) = v.as_object_mut() {
        map.insert("service".into(), json!("rusty-seat-service"));
        map.insert("version".into(), json!(state.version));
        map.insert(
            "uptime_seconds".into(),
            json!(state.started_at.elapsed().as_secs()),
        );
    }
    v
}

async fn version(State(state): State<SharedState>) -> Json<serde_json::Value> {
    Json(version_json(&state))
}

async fn history(State(state): State<SharedState>, Query(q): Query<KeyQuery>) -> Response {
    if !state.dashboard_key_ok(q.key.as_deref()) {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    match deployments::all(&state.db).await {
        Ok(rows) => {
            let rows: Vec<serde_json::Value> = rows
                .iter()
                .map(|row| {
                    let mut v = serde_json::to_value(row).unwrap_or_else(|_| json!({}));
                    crate::version::add_legacy_aliases(&mut v);
                    v
                })
                .collect();
            Json(json!({ "deployments": rows })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("deployments: {e}") })),
        )
            .into_response(),
    }
}
