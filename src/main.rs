use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;

use rusty_seat_service::{
    app,
    bidder::{Bidder, Explanations},
    config, db, observability,
    version::Versions,
    AppState,
};

/// Longest wait for BEN; Brill allows 5 minutes a request (§6).
const BEN_TIMEOUT: Duration = Duration::from_secs(290);

#[tokio::main]
async fn main() -> Result<()> {
    let cfg = config::Config::from_env()?;

    observability::logging::init(&cfg.log_level, &cfg.log_format);
    observability::metrics::init();

    let db = db::open(&cfg.database_path).await?;

    let warming = Instant::now();
    let card = cfg.rbb_card.clone();
    let explanations: Explanations = cfg.explanations.parse().map_err(anyhow::Error::msg)?;
    let bidder =
        tokio::task::spawn_blocking(move || Bidder::with_explanations(&card, explanations))
            .await??;
    tracing::info!(
        event = "engine_ready",
        card = %cfg.rbb_card,
        explanations = ?explanations,
        ms = warming.elapsed().as_millis() as u64,
        "rules compiled, default engine made"
    );

    // What is running, recorded when it differs from the last start-up.
    let versions = Versions::from_env(&cfg.rbb_card);
    match db::deployments::record_if_changed(&db, &versions, chrono::Utc::now()).await? {
        Some(row) => tracing::info!(
            event = "deployment_recorded",
            started_at = %row.started_at,
            versions = %serde_json::to_string(&versions)?,
            "new versions recorded"
        ),
        None => tracing::info!(
            event = "deployment_unchanged",
            "same versions as the last start-up"
        ),
    }

    let state = Arc::new(AppState {
        started_at: Instant::now(),
        version: env!("CARGO_PKG_VERSION"),
        dashboard_secret: cfg.dashboard_secret.clone(),
        db,
        bidder: Arc::new(bidder),
        http: reqwest::Client::builder().timeout(BEN_TIMEOUT).build()?,
        ben_url: cfg.ben_url.clone(),
        versions,
    });

    let addr = format!("0.0.0.0:{}", cfg.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(event = "listening", address = %addr, ben = %cfg.ben_url, "service started");
    if cfg.dashboard_secret.is_none() {
        tracing::info!(
            event = "dashboard_off",
            "DASHBOARD_SECRET not set: /dashboard and /deployments are off"
        );
    }

    axum::serve(listener, app(state)).await?;
    Ok(())
}
