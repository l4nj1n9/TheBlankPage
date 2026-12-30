use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::str::FromStr;
use std::time::Duration;

pub async fn connect(database_url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        // Enforce referential integrity explicitly on every pooled connection
        // (revisions -> texts/performances, texts -> works, performances -> texts).
        .foreign_keys(true)
        // Allow readers and the single writer to proceed without blocking each other.
        .journal_mode(SqliteJournalMode::Wal)
        // Wait briefly for the write lock instead of failing immediately on contention.
        .busy_timeout(Duration::from_secs(10));
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;
    Ok(pool)
}

pub async fn migrate(pool: &SqlitePool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn connect_enables_foreign_keys_and_rejects_orphan_rows() {
        let pool = connect("sqlite::memory:").await.unwrap();
        migrate(&pool).await.unwrap();
        let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            fk, 1,
            "PRAGMA foreign_keys must be ON on pooled connections"
        );

        sqlx::query("INSERT INTO works (id, title) VALUES ('w0', 'W0')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO texts (id, work_id, title) VALUES ('t0', 'w0', 'T0')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO revisions (id, text_id, content_text, source) VALUES ('r-ok', 't0', 'ok', 'manual')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Orphan revision pointing to a nonexistent text must fail FK enforcement.
        let orphan = sqlx::query(
            "INSERT INTO revisions (id, text_id, content_text, source) VALUES ('r-orphan', 'no-such-text', 'hi', 'manual')",
        )
        .execute(&pool)
        .await;
        assert!(orphan.is_err(), "foreign key violation must be rejected");

        // Positive control: valid work, text and linked performance succeed.
        sqlx::query("INSERT INTO works (id, title) VALUES ('w1', 'W')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO texts (id, work_id, title) VALUES ('t1', 'w1', 'T')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO performances (id, title, status, log_id, text_id) VALUES ('p-ok', 'P', 'draft', 'log-ok', 't1')",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Orphan performance text_id pointing to a nonexistent text must fail on FK.
        let orphan_perf = sqlx::query(
            "INSERT INTO performances (id, title, status, log_id, text_id) VALUES ('p-orphan', 'P', 'draft', 'log-orphan', 'no-such-text')",
        )
        .execute(&pool)
        .await;
        assert!(
            orphan_perf.is_err(),
            "performance.text_id FK must be enforced"
        );
    }
}
