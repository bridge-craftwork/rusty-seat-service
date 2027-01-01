//! The deployment history: one row per start-up whose versions differ from
//! the last row's (`crate::version::Versions`), so a restart of the same
//! image adds nothing and a new image, rule pack, card or card player adds a
//! row.

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use sqlx::SqlitePool;

use crate::version::Versions;

/// The card player's columns keep their names from before the rename
/// (`ben_image`, `ben_version`; `Versions::player_image` maps to them), so
/// an older image rolled back to reads and writes the same table.
const COLUMNS: &str = "git_describe, git_sha, image_tag, rbb_version, rbb_tag, rbb_commit, \
     convention_card_tag, convention_card_commit, pack_id, pack_source_commit, pack_origin, pack_rules_number, card, \
     ben_image, ben_version";

/// A row of the history: when it started (UTC) and the versions.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Deployment {
    pub id: i64,
    pub started_at: String,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub versions: Versions,
}

/// The last row, if any.
pub async fn latest(db: &SqlitePool) -> Result<Option<Deployment>> {
    let sql = format!("SELECT id, started_at, {COLUMNS} FROM deployments ORDER BY id DESC LIMIT 1");
    Ok(sqlx::query_as(&sql).fetch_optional(db).await?)
}

/// Every row, oldest first.
pub async fn all(db: &SqlitePool) -> Result<Vec<Deployment>> {
    let sql = format!("SELECT id, started_at, {COLUMNS} FROM deployments ORDER BY id");
    Ok(sqlx::query_as(&sql).fetch_all(db).await?)
}

/// Records `versions` as started at `now` unless the last row has the same
/// versions. Returns the new row, or `None` when nothing changed.
pub async fn record_if_changed(
    db: &SqlitePool,
    versions: &Versions,
    now: DateTime<Utc>,
) -> Result<Option<Deployment>> {
    if let Some(last) = latest(db).await? {
        if &last.versions == versions {
            return Ok(None);
        }
    }
    let started_at = now.to_rfc3339_opts(SecondsFormat::Secs, true);
    let v = versions;
    let id = sqlx::query(&format!(
        "INSERT INTO deployments (started_at, {COLUMNS}) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
    ))
    .bind(&started_at)
    .bind(&v.git_describe)
    .bind(&v.git_sha)
    .bind(&v.image_tag)
    .bind(&v.rbb_version)
    .bind(&v.rbb_tag)
    .bind(&v.rbb_commit)
    .bind(&v.convention_card_tag)
    .bind(&v.convention_card_commit)
    .bind(&v.pack_id)
    .bind(&v.pack_source_commit)
    .bind(&v.pack_origin)
    .bind(v.pack_rules_number)
    .bind(&v.card)
    .bind(&v.player_image)
    .bind(&v.player_version)
    .execute(db)
    .await?
    .last_insert_rowid();
    Ok(Some(Deployment {
        id,
        started_at,
        versions: versions.clone(),
    }))
}
