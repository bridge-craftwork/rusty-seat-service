use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;

use rusty_seat_service::{
    app,
    bidder::{Bidder, Explanations},
    config, db, observability, pack,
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
    let pack_path = cfg.rbb_pack.clone();
    // A runtime pack that does not load stops the start-up (src/pack.rs):
    // never a silent fall-back to the compiled-in rules.
    let bidder = tokio::task::spawn_blocking(move || {
        let loaded = match pack_path {
            Some(path) => pack::from_file(std::path::Path::new(&path))?,
            None => pack::compiled_in()?,
        };
        Bidder::with_pack(&card, explanations, loaded)
    })
    .await??;
    let pack_info = bidder.pack().clone();
    tracing::info!(
        event = "engine_ready",
        card = %cfg.rbb_card,
        pack_origin = pack_info.origin.as_str(),
        pack_id = %pack_info.id,
        pack_rules_number = pack_info.rules_number,
        pack_source_commit = %pack_info.source_commit,
        explanations = ?explanations,
        ms = warming.elapsed().as_millis() as u64,
        "rules compiled, default engine made"
    );

    // What is running, recorded when it differs from the last start-up.
    let versions = Versions::from_env(&cfg.rbb_card).with_pack(&pack_info);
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
