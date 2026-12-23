use sqlx::SqlitePool;
use std::time::Duration;

fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// Fixed-window rate limit. Returns `true` when the action is allowed.
/// Fails closed on storage errors.
pub async fn check(pool: &SqlitePool, key: &str, max: u32, window: Duration) -> bool {
    let now = now_unix();
    let window_secs = window.as_secs() as i64;
    let res = async {
        // Opportunistic prune of old buckets (bounded impact; cheap index scan).
        let cutoff = now - window_secs.saturating_mul(2);
        let _ = sqlx::query("DELETE FROM rate_limits WHERE window_start_unix < ?1")
            .bind(cutoff)
            .execute(pool)
            .await;

        let row: Option<(i64, i64)> =
            sqlx::query_as("SELECT window_start_unix, count FROM rate_limits WHERE key = ?1")
                .bind(key)
                .fetch_optional(pool)
                .await?;

        let (window_start, count) = match row {
            Some((start, count)) if now - start < window_secs => (start, count),
            _ => (now, 0),
        };

        if count >= max as i64 {
            // Keep the current window record.
            sqlx::query(
                "INSERT INTO rate_limits(key, window_start_unix, count) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET window_start_unix=excluded.window_start_unix, count=excluded.count",
            )
            .bind(key)
            .bind(window_start)
            .bind(count)
            .execute(pool)
            .await?;
            return Ok::<bool, sqlx::Error>(false);
        }

        let new_count = count + 1;
        sqlx::query(
            "INSERT INTO rate_limits(key, window_start_unix, count) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET window_start_unix=excluded.window_start_unix, count=excluded.count",
        )
        .bind(key)
        .bind(window_start)
        .bind(new_count)
        .execute(pool)
        .await?;
        Ok(true)
    }
    .await;

    match res {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(%e, key, "rate limit check failed; denying request");
            false
        }
    }
}

pub async fn clear(pool: &SqlitePool, key: &str) {
    let _ = sqlx::query("DELETE FROM rate_limits WHERE key = ?1")
        .bind(key)
        .execute(pool)
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    async fn test_pool() -> SqlitePool {
        let opts = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(opts)
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn enforces_limit_and_separates_keys() {
        let pool = test_pool().await;
        let window = Duration::from_secs(60);
        for _ in 0..3 {
            assert!(check(&pool, "a", 3, window).await);
        }
        assert!(!check(&pool, "a", 3, window).await);
        assert!(check(&pool, "b", 3, window).await);
        clear(&pool, "a").await;
        assert!(check(&pool, "a", 3, window).await);
    }
}
