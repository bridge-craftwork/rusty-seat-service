//! rusty-seat-service: Rusty Bidding Bot as a seat robot at Brill tables
//! (docs/seat-api.txt). `/bid` is the engine's; `/lead` and `/play` are
//! BEN's, forwarded.

use std::sync::Arc;
use std::time::Instant;

use axum::{
    http::{header, Method},
    middleware, Router,
};
use tower_http::cors::{Any, CorsLayer};
use tower_http::trace::TraceLayer;

pub mod bidder;
pub mod config;
pub mod db;
pub mod observability;
pub mod pack;
pub mod query;
pub mod routes;
pub mod version;

pub struct AppState {
    pub started_at: Instant,
    pub version: &'static str,
    pub dashboard_secret: Option<String>,
    pub db: sqlx::SqlitePool,
    pub bidder: Arc<bidder::Bidder>,
    /// For forwarding /lead and /play.
    pub http: reqwest::Client,
    pub ben_url: String,
    /// What is running (`/version`, `/`, the `deployments` table).
    pub versions: version::Versions,
}

pub type SharedState = Arc<AppState>;

/// The service's routes. Every response carries
/// `Access-Control-Allow-Origin: *`: Brill's page calls us from the browser
/// (§4, CORS), and a pre-flight is answered for the day a token is added
/// (`Authorization` by name: a wildcard does not cover it).
pub fn app(state: SharedState) -> Router {
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::OPTIONS])
        .allow_headers([header::AUTHORIZATION]);
    Router::new()
        .merge(routes::seat::router())
        .merge(routes::health::router())
        .merge(routes::metrics::router())
        .merge(routes::dashboard::router())
        .merge(routes::version::router())
        .layer(middleware::from_fn(observability::metrics::track))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(state)
}

impl AppState {
    /// Whether `key` opens the dashboard: never when no secret is set.
    pub fn dashboard_key_ok(&self, key: Option<&str>) -> bool {
        matches!((self.dashboard_secret.as_deref(), key), (Some(s), Some(k)) if s == k)
    }
}
