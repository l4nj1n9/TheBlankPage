//! Durable SQLite-backed rate limiting (survives server restarts).

use axum::http::HeaderMap;
use sqlx::SqlitePool;
use std::time::Duration;

/// Client identifier for rate-limit keys. Only trust forwarding headers when
/// explicitly enabled; otherwise all requests share the local bucket.
pub fn client_ip(headers: &HeaderMap, trust_proxy: bool) -> String {
    if trust_proxy {
        for name in ["x-forwarded-for", "x-real-ip"] {
            if let Some(raw) = headers.get(name).and_then(|v| v.to_str().ok()) {
                let first = raw.split(',').next().unwrap_or("").trim();
                if first.parse::<std::net::IpAddr>().is_ok() {
                    return first.to_string();
                }
            }
        }
    }
    "local".to_string()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// Atomically record one attempt in the `key` bucket and report whether it is
/// still within `max` attempts for the current `window`.
pub async fn check_rate(
    pool: &SqlitePool,
    key: &str,
    max: u32,
    window: Duration,
) -> Result<bool, sqlx::Error> {
    let now = now_ms();
    let window_ms = window.as_millis() as i64;
    let hits: i64 = sqlx::query_scalar(
        "INSERT INTO rate_limits (bucket, hits, window_started_at) VALUES (?1, 1, ?2) \
         ON CONFLICT(bucket) DO UPDATE SET \
             hits = CASE WHEN ?2 - rate_limits.window_started_at > ?3 THEN 1 ELSE rate_limits.hits + 1 END, \
             window_started_at = CASE WHEN ?2 - rate_limits.window_started_at > ?3 THEN ?2 ELSE rate_limits.window_started_at END \
         RETURNING hits",
    )
    .bind(key)
    .bind(now)
    .bind(window_ms)
    .fetch_one(pool)
    .await?;
    Ok(hits <= max as i64)
}

pub async fn clear_rate(pool: &SqlitePool, key: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM rate_limits WHERE bucket=?1")
        .bind(key)
        .execute(pool)
        .await?;
    Ok(())
}

/// Remove expired buckets older than `max_age`.
pub async fn prune(pool: &SqlitePool, max_age: Duration) -> Result<u64, sqlx::Error> {
    let cutoff = now_ms() - max_age.as_millis() as i64;
    let res = sqlx::query("DELETE FROM rate_limits WHERE window_started_at < ?1")
        .bind(cutoff)
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[test]
    fn client_ip_requires_trust_proxy_and_validates_header() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "203.0.113.5, 10.0.0.1".parse().unwrap());
        assert_eq!(client_ip(&h, false), "local");
        assert_eq!(client_ip(&h, true), "203.0.113.5");
        h.insert("x-forwarded-for", "not-an-ip".parse().unwrap());
        assert_eq!(client_ip(&h, true), "local");
    }

    #[tokio::test]
    async fn enforces_max_and_separates_keys() {
        let pool = test_pool().await;
        let window = Duration::from_secs(60);
        assert!(check_rate(&pool, "a", 3, window).await.unwrap());
        assert!(check_rate(&pool, "a", 3, window).await.unwrap());
        assert!(check_rate(&pool, "a", 3, window).await.unwrap());
        assert!(!check_rate(&pool, "a", 3, window).await.unwrap());
        assert!(check_rate(&pool, "b", 3, window).await.unwrap());
        clear_rate(&pool, "a").await.unwrap();
        assert!(check_rate(&pool, "a", 3, window).await.unwrap());
    }

    #[tokio::test]
    async fn expires_window_and_prunes_old_buckets() {
        let pool = test_pool().await;
        let window = Duration::from_millis(20);
        assert!(check_rate(&pool, "a", 1, window).await.unwrap());
        assert!(!check_rate(&pool, "a", 1, window).await.unwrap());
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(check_rate(&pool, "a", 1, window).await.unwrap());
        sqlx::query("UPDATE rate_limits SET window_started_at = ?1")
            .bind(now_ms() - 60_000)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(prune(&pool, Duration::from_secs(10)).await.unwrap(), 1);
        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM rate_limits")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(remaining, 0);
    }

    #[tokio::test]
    async fn rate_limits_survive_reconnect() {
        let path =
            std::env::temp_dir().join(format!("tbp-rate-limit-{}.sqlite", uuid::Uuid::new_v4()));
        let url = format!("sqlite://{}", path.display());
        let window = Duration::from_secs(60);
        let connect = |url: String| async move {
            use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
            use std::str::FromStr;
            let opts = SqliteConnectOptions::from_str(&url)
                .unwrap()
                .create_if_missing(true);
            SqlitePoolOptions::new().connect_with(opts).await.unwrap()
        };
        {
            let pool = connect(url.clone()).await;
            sqlx::migrate!("./migrations").run(&pool).await.unwrap();
            assert!(check_rate(&pool, "login:alice", 1, window).await.unwrap());
        }
        {
            let pool = connect(url.clone()).await;
            assert!(!check_rate(&pool, "login:alice", 1, window).await.unwrap());
        }
        let _ = std::fs::remove_file(&path);
    }
}
