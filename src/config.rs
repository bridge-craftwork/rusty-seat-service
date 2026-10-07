use anyhow::{Context, Result};

pub struct Config {
    pub port: u16,
    pub log_level: String,
    pub log_format: String,
    pub database_path: String,
    pub dashboard_secret: String,
    /// The stock card every seat plays unless a request names another.
    pub rbb_card: String,
    /// BEN's gameapi.py, which answers /lead and /play.
    pub ben_url: String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        Ok(Self {
            port: env_or("PORT", "8006").parse().context("PORT")?,
            log_level: env_or("LOG_LEVEL", "info"),
            log_format: env_or("LOG_FORMAT", "json"),
            database_path: env_or("DATABASE_PATH", "./data/rusty-seat-service.db"),
            dashboard_secret: std::env::var("DASHBOARD_SECRET")
                .context("DASHBOARD_SECRET is required")?,
            rbb_card: env_or("RBB_CARD", "21GF-GIB"),
            ben_url: env_or("BEN_URL", "http://localhost:8085")
                .trim_end_matches('/')
                .to_string(),
        })
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}
