use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use axum::{middleware, Router};
use tower_http::trace::TraceLayer;

mod config;
mod db;
mod observability;
// Read by /bid, which is next.
#[allow(dead_code)]
mod query;
mod routes;

pub struct AppState {
    pub started_at: Instant,
    pub version: &'static str,
    pub dashboard_secret: String,
    pub db: sqlx::SqlitePool,
}

pub type SharedState = Arc<AppState>;

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = config::Config::from_env()?;

    observability::logging::init(&cfg.log_level, &cfg.log_format);
    observability::metrics::init();

    let db = db::open(&cfg.database_path).await?;

    let state: SharedState = Arc::new(AppState {
        started_at: Instant::now(),
        version: env!("CARGO_PKG_VERSION"),
        dashboard_secret: cfg.dashboard_secret.clone(),
        db,
    });

    let app = Router::new()
        .merge(routes::health::router())
        .merge(routes::metrics::router())
        .merge(routes::dashboard::router())
        .layer(middleware::from_fn(observability::metrics::track))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    let addr = format!("0.0.0.0:{}", cfg.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(event = "listening", address = %addr, "service started");

    axum::serve(listener, app).await?;
    Ok(())
}
