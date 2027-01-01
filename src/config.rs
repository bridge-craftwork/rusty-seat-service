use anyhow::{Context, Result};

pub struct Config {
    pub port: u16,
    pub log_level: String,
    pub log_format: String,
    pub database_path: String,
    /// The dashboard key; unset turns the dashboard and the deployment
    /// history off, so the image starts with no configuration.
    pub dashboard_secret: Option<String>,
    /// The stock card every seat plays unless a request names another.
    pub rbb_card: String,
    /// BEN's gameapi.py, which answers /lead and /play.
    pub ben_url: String,
    /// How explanations are written: `standard` (the robot explanation
    /// standard, the service's default since v0.12.2, Rick 2026-12-16) or
    /// `brill` (the free text of before, the rollback).
    pub explanations: String,
    /// A rule pack snapshot to bid with instead of the one compiled in
    /// (`RBB_PACK=/app/pack/pack.json`); unset or empty: the compiled-in
    /// pack. A set path that cannot be loaded stops the start-up.
    pub rbb_pack: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            port: env_or("PORT", "8006").parse().context("PORT")?,
            log_level: env_or("LOG_LEVEL", "info"),
            log_format: env_or("LOG_FORMAT", "json"),
            database_path: env_or("DATABASE_PATH", "./data/rusty-seat-service.db"),
            dashboard_secret: std::env::var("DASHBOARD_SECRET")
                .ok()
                .filter(|s| !s.is_empty()),
            rbb_card: env_or("RBB_CARD", "Brill-GIB-BBO"),
            ben_url: env_or("BEN_URL", "http://localhost:8085")
                .trim_end_matches('/')
                .to_string(),
            explanations: env_or("RUSTY_EXPLANATIONS", "standard"),
            rbb_pack: std::env::var("RBB_PACK")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        })
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}
