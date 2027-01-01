use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

pub mod deployments;

pub async fn open(path: &str) -> Result<SqlitePool> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent).ok();
    }

    let opts = SqliteConnectOptions::from_str(path)?
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .synchronous(sqlx::sqlite::SqliteSynchronous::Normal);

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(opts)
        .await?;

    migrate(&pool).await?;
    Ok(pool)
}

async fn migrate(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS events (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            ts        TEXT NOT NULL,
            event     TEXT NOT NULL,
            fields    TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts);
        CREATE INDEX IF NOT EXISTS idx_events_event ON events(event);
        CREATE TABLE IF NOT EXISTS deployments (
            id                     INTEGER PRIMARY KEY AUTOINCREMENT,
            started_at             TEXT NOT NULL,
            git_describe           TEXT NOT NULL,
            git_sha                TEXT NOT NULL,
            image_tag              TEXT NOT NULL,
            rbb_version            TEXT NOT NULL,
            rbb_tag                TEXT NOT NULL,
            rbb_commit             TEXT NOT NULL,
            convention_card_tag    TEXT NOT NULL,
            convention_card_commit TEXT NOT NULL,
            pack_id                TEXT NOT NULL,
            pack_source_commit     TEXT NOT NULL,
            card                   TEXT NOT NULL,
            -- The card player (Versions::player_image/player_version); the
            -- old names stay so an image from before the rename can read it.
            ben_image              TEXT NOT NULL,
            ben_version            TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await?;
    // Columns added after the table first shipped (an older image's INSERT
    // names its columns, so it still writes to a table that has them).
    // Old rows read '' and 0: the pack's origin was not recorded.
    // One connection for the whole upgrade: what it reads is what it changes.
    let mut conn = pool.acquire().await?;
    let have: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('deployments')")
        .fetch_all(&mut *conn)
        .await?;
    for (column, ddl) in [
        ("pack_origin", "TEXT NOT NULL DEFAULT ''"),
        ("pack_rules_number", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !have.iter().any(|c| c == column) {
            sqlx::query(&format!(
                "ALTER TABLE deployments ADD COLUMN {column} {ddl}"
            ))
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}
