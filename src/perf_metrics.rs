//! Live metric sampling and privacy-preserving unique visitor counts (v1 §8.3, §18).
//!
//! - `performance_samples` stores periodic cumulative word/SEC character counts
//!   and concurrent/cumulative-unique live spectator counts during `active`.
//! - `spectator_visits` deduplicates unique visitors per `(performance, kind)`
//!   using ONLY a SHA-256 hash domain-separated by `performance_id` (the same
//!   browser never produces the same hash on two performances). Raw tokens are
//!   never persisted. Rows older than 12 months are purged periodically.
//! - `performance_metrics_totals` holds non-personal integer totals so unique
//!   and peak counters remain exact after hashed visit rows are purged.

use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::performance::{PerformanceError, PerformanceStatus};
use crate::performance_store;

pub const VISITOR_COOKIE: &str = "tbp_visitor";
/// 12 months in seconds.
pub const VISITOR_COOKIE_MAX_AGE_SECS: i64 = 365 * 24 * 3600;
pub const VISITOR_RETENTION_DAYS: i64 = 365;

pub const KIND_LIVE: &str = "live";
pub const KIND_REPLAY: &str = "replay";
pub const KIND_FINAL_TEXT: &str = "final_text";

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

/// Random opaque purpose-limited token stored only in the visitor's cookie.
pub fn generate_visitor_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub fn is_valid_visitor_token(token: &str) -> bool {
    (32..=64).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Domain-separated SHA-256 hex hash: raw token never reaches the database, and
/// hashes are unlinkable across performances.
pub fn hash_visitor_token(performance_id: &str, raw_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"tbp-visitor-v1\0");
    hasher.update(performance_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(raw_token.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn visitor_token_from_headers(headers: &HeaderMap) -> Option<String> {
    for value in headers.get_all(header::COOKIE).iter() {
        let Ok(raw) = value.to_str() else { continue };
        for part in raw.split(';') {
            if let Some((name, val)) = part.trim().split_once('=') {
                if name.trim() == VISITOR_COOKIE {
                    let v = val.trim();
                    if is_valid_visitor_token(v) {
                        return Some(v.to_string());
                    }
                }
            }
        }
    }
    None
}

pub fn visitor_cookie(token: &str, secure: bool) -> String {
    format!(
        "{VISITOR_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={VISITOR_COOKIE_MAX_AGE_SECS}{}",
        if secure { "; Secure" } else { "" }
    )
}

/// Returns the effective visitor token for this request, appending `Set-Cookie`
/// to `resp` (never overwriting other cookies such as `tbp_csrf`) when the
/// request did not already carry a valid token.
pub fn ensure_visitor_cookie(resp: &mut Response, headers: &HeaderMap, secure: bool) -> String {
    if let Some(existing) = visitor_token_from_headers(headers) {
        return existing;
    }
    let token = generate_visitor_token();
    if let Ok(val) = HeaderValue::from_str(&visitor_cookie(&token, secure)) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    token
}

/// Records a unique-visitor touch for `(performance_id, visit_kind)` and bumps
/// the non-personal aggregate counter on first sight of `(visitor, kind)`.
pub async fn record_visit(
    pool: &SqlitePool,
    performance_id: &str,
    raw_token: &str,
    visit_kind: &str,
) -> Result<(), sqlx::Error> {
    if !matches!(visit_kind, KIND_LIVE | KIND_REPLAY | KIND_FINAL_TEXT)
        || !is_valid_visitor_token(raw_token)
    {
        return Ok(());
    }
    let token_hash = hash_visitor_token(performance_id, raw_token);
    let now = now_rfc3339();
    let mut tx = pool.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO spectator_visits (id, performance_id, visitor_token_hash, first_seen_at, last_seen_at, visit_kind) VALUES (?1,?2,?3,?4,?4,?5) ON CONFLICT(performance_id, visitor_token_hash, visit_kind) DO NOTHING",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(performance_id)
    .bind(&token_hash)
    .bind(&now)
    .bind(visit_kind)
    .execute(&mut *tx)
    .await?
    .rows_affected();

    if inserted > 0 {
        let sql: &'static str = match visit_kind {
            KIND_LIVE => {
                "INSERT INTO performance_metrics_totals (performance_id, unique_live) VALUES (?1, 1) ON CONFLICT(performance_id) DO UPDATE SET unique_live = unique_live + 1"
            }
            KIND_REPLAY => {
                "INSERT INTO performance_metrics_totals (performance_id, replay_viewers) VALUES (?1, 1) ON CONFLICT(performance_id) DO UPDATE SET replay_viewers = replay_viewers + 1"
            }
            _ => {
                "INSERT INTO performance_metrics_totals (performance_id, readers) VALUES (?1, 1) ON CONFLICT(performance_id) DO UPDATE SET readers = readers + 1"
            }
        };
        sqlx::query(sql)
            .bind(performance_id)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "UPDATE spectator_visits SET last_seen_at=?1 WHERE performance_id=?2 AND visitor_token_hash=?3 AND visit_kind=?4",
        )
        .bind(&now)
        .bind(performance_id)
        .bind(&token_hash)
        .bind(visit_kind)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Inserts a cumulative sample point and refreshes `peak_concurrent`.
pub async fn record_sample(
    pool: &SqlitePool,
    performance_id: &str,
    t_ms: i64,
    word_count: i64,
    char_count: i64,
    char_count_no_ws: i64,
    concurrent: i64,
    sampled_at: &str,
) -> Result<(), sqlx::Error> {
    let unique_live: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(u), 0) FROM (SELECT unique_live AS u FROM performance_metrics_totals WHERE performance_id=?1 UNION ALL SELECT COUNT(*) AS u FROM spectator_visits WHERE performance_id=?1 AND visit_kind='live')",
    )
    .bind(performance_id)
    .fetch_one(pool)
    .await
    .unwrap_or(0);

    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO performance_samples (id, performance_id, t_ms, sampled_at, word_count, character_count, character_count_without_whitespace, concurrent_spectators, unique_spectators) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
    )
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(performance_id)
    .bind(t_ms.max(0))
    .bind(sampled_at)
    .bind(word_count)
    .bind(char_count)
    .bind(char_count_no_ws)
    .bind(concurrent.max(0))
    .bind(unique_live)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO performance_metrics_totals (performance_id, peak_concurrent, unique_live) VALUES (?1, ?2, ?3) ON CONFLICT(performance_id) DO UPDATE SET peak_concurrent = MAX(performance_metrics_totals.peak_concurrent, excluded.peak_concurrent), unique_live = MAX(performance_metrics_totals.unique_live, excluded.unique_live)",
    )
    .bind(performance_id)
    .bind(concurrent.max(0))
    .bind(unique_live)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Best-effort terminal sample on completion so even sub-second performances
/// (or pauses with no new edits in the last second) have an exact final point.
pub async fn record_final_sample(
    pool: &SqlitePool,
    performance_id: &str,
    final_text: &str,
    started_at: Option<&str>,
    ended_at: &str,
) -> Result<(), PerformanceError> {
    let t_ms = match (started_at, OffsetDateTime::parse(ended_at, &Rfc3339).ok()) {
        (Some(s), Some(end)) => match OffsetDateTime::parse(s, &Rfc3339) {
            Ok(start) => (end - start).whole_milliseconds().max(0) as i64,
            Err(_) => 0,
        },
        _ => 0,
    };
    let last_ev_t: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(t_ms), 0) FROM event_log_events WHERE log_id IN (SELECT log_id FROM performances WHERE id=?1)")
            .bind(performance_id)
            .fetch_one(pool)
            .await
            .unwrap_or(0);
    let last_concurrent: i64 = sqlx::query_scalar(
        "SELECT COALESCE(concurrent_spectators, 0) FROM performance_samples WHERE performance_id=?1 ORDER BY t_ms DESC, rowid DESC LIMIT 1",
    )
    .bind(performance_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
    .unwrap_or(0);
    let c = crate::markdown::counts(final_text);
    record_sample(
        pool,
        performance_id,
        t_ms.max(last_ev_t).max(0),
        c.words as i64,
        c.sec_with_spaces as i64,
        c.sec_without_spaces as i64,
        last_concurrent,
        ended_at,
    )
    .await?;
    Ok(())
}

/// Samples every currently active performance once. Cheap no-op when nothing
/// is live (single indexed status lookup). Returns number of performances sampled.
pub async fn sample_active_performances(
    pool: &SqlitePool,
    hub: &crate::live::LiveHub,
) -> Result<usize, PerformanceError> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM performances WHERE status='active' ORDER BY created_at ASC",
    )
    .fetch_all(pool)
    .await?;
    let mut n = 0;
    for id in ids {
        let Some(perf) = performance_store::get_performance(pool, &id).await? else {
            continue;
        };
        if perf.status != PerformanceStatus::Active {
            continue;
        }
        let doc = crate::live::load_document_state(pool, &perf.log_id)
            .await
            .map_err(PerformanceError::InvalidInput)?;
        let c = crate::markdown::counts(&doc.text);
        let t_ms = performance_store::elapsed_ms_since_start(perf.actual_started_at.as_deref())
            .unwrap_or(0) as i64;
        let concurrent = hub.spectator_count(&perf.log_id).await as i64;
        record_sample(
            pool,
            &perf.id,
            t_ms,
            c.words as i64,
            c.sec_with_spaces as i64,
            c.sec_without_spaces as i64,
            concurrent,
            &now_rfc3339(),
        )
        .await?;
        n += 1;
    }
    Ok(n)
}

/// Deletes pseudonymous visit rows whose `last_seen_at` is strictly older than
/// `retention_days` (default 12 months). Aggregate integer counters remain.
pub async fn purge_expired_visits_at(
    pool: &SqlitePool,
    now: OffsetDateTime,
    retention_days: i64,
) -> Result<u64, sqlx::Error> {
    let cutoff = (now - time::Duration::days(retention_days.max(1)))
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    Ok(
        sqlx::query("DELETE FROM spectator_visits WHERE julianday(last_seen_at) < julianday(?1)")
            .bind(cutoff)
            .execute(pool)
            .await?
            .rows_affected(),
    )
}

pub async fn purge_expired_visits(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
    purge_expired_visits_at(pool, OffsetDateTime::now_utc(), VISITOR_RETENTION_DAYS).await
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplePoint {
    pub t_ms: i64,
    pub sampled_at: String,
    pub word_count: i64,
    pub character_count: i64,
    pub character_count_without_whitespace: i64,
    pub concurrent_spectators: i64,
    pub unique_spectators: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricsSummary {
    pub samples: Vec<SamplePoint>,
    pub peak_concurrent: i64,
    pub unique_live: i64,
    pub readers: i64,
    pub replay_viewers: i64,
}

pub async fn load_metrics(
    pool: &SqlitePool,
    performance_id: &str,
) -> Result<MetricsSummary, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT t_ms, sampled_at, word_count, character_count, character_count_without_whitespace, concurrent_spectators, unique_spectators FROM performance_samples WHERE performance_id=?1 ORDER BY t_ms ASC, rowid ASC",
    )
    .bind(performance_id)
    .fetch_all(pool)
    .await?;
    use sqlx::Row;
    let samples = rows
        .into_iter()
        .map(|r| SamplePoint {
            t_ms: r.get::<i64, _>("t_ms"),
            sampled_at: r.get::<String, _>("sampled_at"),
            word_count: r.get::<i64, _>("word_count"),
            character_count: r.get::<i64, _>("character_count"),
            character_count_without_whitespace: r
                .get::<i64, _>("character_count_without_whitespace"),
            concurrent_spectators: r.get::<i64, _>("concurrent_spectators"),
            unique_spectators: r.get::<i64, _>("unique_spectators"),
        })
        .collect();

    let row = sqlx::query(
        "SELECT COALESCE((SELECT peak_concurrent FROM performance_metrics_totals WHERE performance_id=?1), 0) AS t_peak, COALESCE((SELECT MAX(concurrent_spectators) FROM performance_samples WHERE performance_id=?1), 0) AS s_peak, COALESCE((SELECT unique_live FROM performance_metrics_totals WHERE performance_id=?1), 0) AS t_ul, COALESCE((SELECT readers FROM performance_metrics_totals WHERE performance_id=?1), 0) AS t_r, COALESCE((SELECT replay_viewers FROM performance_metrics_totals WHERE performance_id=?1), 0) AS t_rv",
    )
    .bind(performance_id)
    .fetch_one(pool)
    .await?;
    let t_ul: i64 = row.get("t_ul");
    let t_r: i64 = row.get("t_r");
    let t_rv: i64 = row.get("t_rv");
    // Also count surviving visit rows in case counters predate backfill.
    let visit_counts = sqlx::query(
        "SELECT COALESCE(SUM(CASE WHEN visit_kind='live' THEN 1 ELSE 0 END), 0) AS c_live, COALESCE(SUM(CASE WHEN visit_kind='final_text' THEN 1 ELSE 0 END), 0) AS c_text, COALESCE(SUM(CASE WHEN visit_kind='replay' THEN 1 ELSE 0 END), 0) AS c_rep FROM spectator_visits WHERE performance_id=?1",
    )
    .bind(performance_id)
    .fetch_one(pool)
    .await?;
    Ok(MetricsSummary {
        samples,
        peak_concurrent: row.get::<i64, _>("t_peak").max(row.get::<i64, _>("s_peak")),
        unique_live: t_ul.max(visit_counts.get::<i64, _>("c_live")),
        readers: t_r.max(visit_counts.get::<i64, _>("c_text")),
        replay_viewers: t_rv.max(visit_counts.get::<i64, _>("c_rep")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::CreatePerformanceInput;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    fn input(title: &str, scheduled: bool) -> CreatePerformanceInput {
        CreatePerformanceInput {
            title: title.into(),
            description: None,
            planned_start_at: None,
            planned_duration_minutes: Some(30),
            target_kind: None,
            target_value: None,
            published: Some(true),
            visibility: Some(crate::editorial::Visibility::Public),
            start_at_time: None,
            end_at_scheduled_time: None,
            show_spectator_count: None,
            scheduled: Some(scheduled),
            text_id: None,
        }
    }

    #[tokio::test]
    async fn visitor_hash_is_domain_separated_and_cookie_flags_correct() {
        let t = generate_visitor_token();
        assert!(is_valid_visitor_token(&t));
        assert_ne!(hash_visitor_token("p1", &t), hash_visitor_token("p2", &t));
        assert_ne!(hash_visitor_token("p1", &t), t);
        assert_eq!(hash_visitor_token("p1", &t).len(), 64);

        let c = visitor_cookie(&t, true);
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Lax") && c.contains("Secure"));
        assert!(c.contains("Max-Age=31536000"));

        // ensure_visitor_cookie preserves existing Set-Cookie values.
        let mut resp = Response::new(axum::body::Body::empty());
        resp.headers_mut().append(
            header::SET_COOKIE,
            HeaderValue::from_static("tbp_csrf=abc; Path=/"),
        );
        let hdrs = HeaderMap::new();
        let tok = ensure_visitor_cookie(&mut resp, &hdrs, false);
        assert!(is_valid_visitor_token(&tok));
        let all: Vec<_> = resp
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect();
        assert_eq!(
            all.len(),
            2,
            "must append, not overwrite CSRF cookie: {all:?}"
        );
        assert!(all.iter().any(|v| v.starts_with("tbp_csrf=abc")));
    }

    #[tokio::test]
    async fn unique_visits_dedupe_per_kind_and_survive_retention_purge_via_totals() {
        let pool = test_pool().await;
        let p = performance_store::create_performance(&pool, input("StatsPerf", false))
            .await
            .unwrap();
        let t1 = generate_visitor_token();
        let t2 = generate_visitor_token();

        for _ in 0..3 {
            record_visit(&pool, &p.id, &t1, KIND_FINAL_TEXT)
                .await
                .unwrap();
        }
        record_visit(&pool, &p.id, &t1, KIND_REPLAY).await.unwrap();
        record_visit(&pool, &p.id, &t2, KIND_REPLAY).await.unwrap();
        record_visit(&pool, &p.id, &t1, KIND_LIVE).await.unwrap();

        // Raw token must not appear in stored rows.
        let stored: Vec<String> =
            sqlx::query_scalar("SELECT visitor_token_hash FROM spectator_visits")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert!(
            stored
                .iter()
                .all(|h| !h.contains(&t1) && !h.contains(&t2) && h.len() == 64)
        );

        let m = load_metrics(&pool, &p.id).await.unwrap();
        assert_eq!(m.readers, 1);
        assert_eq!(m.replay_viewers, 2);
        assert_eq!(m.unique_live, 1);

        // Age all visit rows beyond 12 months: purge deletes rows, totals survive.
        sqlx::query("UPDATE spectator_visits SET last_seen_at='2020-01-01T00:00:00Z'")
            .execute(&pool)
            .await
            .unwrap();
        let now = OffsetDateTime::parse("2026-01-01T00:00:00Z", &Rfc3339).unwrap();
        let purged = purge_expired_visits_at(&pool, now, 365).await.unwrap();
        assert_eq!(purged, 4);
        let m = load_metrics(&pool, &p.id).await.unwrap();
        assert_eq!(m.readers, 1, "totals survive visit row purge");
        assert_eq!(m.replay_viewers, 2);
        assert_eq!(m.unique_live, 1);
    }

    #[tokio::test]
    async fn active_sampler_records_sec_counts_concurrent_and_final_sample() {
        let pool = test_pool().await;
        let hub = crate::live::LiveHub::new();
        // No active performance -> no-op.
        assert_eq!(sample_active_performances(&pool, &hub).await.unwrap(), 0);

        let p = performance_store::create_performance(&pool, input("LiveSample", false))
            .await
            .unwrap();
        let started = performance_store::start_performance(&pool, &p.id)
            .await
            .unwrap();

        // Simulate author typing via stored events.
        let text = "Alpha **beta**\n";
        let seq_start: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(seq) + 1, 0) FROM event_log_events WHERE log_id=?1",
        )
        .bind(&started.log_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let ins = crate::events::model::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq: seq_start as u64,
            t_ms: 100,
            client_ts_ms: None,
            client_seq: Some(1),
            kind: crate::events::model::EventKind::TextInsert,
            payload: crate::events::model::EventPayload::TextInsert {
                pos: 0,
                text: text.into(),
            },
        };
        crate::events::store::append_event(&pool, &started.log_id, &ins)
            .await
            .unwrap();
        sqlx::query("UPDATE performances SET actual_started_at=?1 WHERE id=?2")
            .bind("2000-01-01T00:00:00.000Z")
            .bind(&p.id)
            .execute(&pool)
            .await
            .unwrap();

        assert_eq!(sample_active_performances(&pool, &hub).await.unwrap(), 1);
        let c = crate::markdown::counts(text);
        let m = load_metrics(&pool, &p.id).await.unwrap();
        assert_eq!(m.samples.len(), 1);
        assert_eq!(m.samples[0].word_count, c.words as i64);
        assert_eq!(m.samples[0].character_count, c.sec_with_spaces as i64);
        assert_eq!(
            m.samples[0].character_count_without_whitespace,
            c.sec_without_spaces as i64
        );

        performance_store::end_performance(&pool, &p.id)
            .await
            .unwrap();
        let m = load_metrics(&pool, &p.id).await.unwrap();
        assert_eq!(
            m.samples.len(),
            2,
            "end_performance records terminal sample"
        );
        assert_eq!(m.samples.last().unwrap().word_count, c.words as i64);
    }

    #[tokio::test]
    async fn permanent_purge_paths_remove_samples_visits_and_totals() {
        let pool = test_pool().await;
        // Path 1: performance_store::purge_performance
        let p1 = performance_store::create_performance(&pool, input("PurgeOne", false))
            .await
            .unwrap();
        performance_store::start_performance(&pool, &p1.id)
            .await
            .unwrap();
        performance_store::end_performance(&pool, &p1.id)
            .await
            .unwrap();
        record_visit(&pool, &p1.id, &generate_visitor_token(), KIND_REPLAY)
            .await
            .unwrap();
        performance_store::trash_performance(&pool, &p1.id)
            .await
            .unwrap();
        performance_store::purge_performance(&pool, &p1.id)
            .await
            .unwrap();
        for table in [
            "performance_samples",
            "spectator_visits",
            "performance_metrics_totals",
        ] {
            let sql: &'static str = match table {
                "performance_samples" => {
                    "SELECT COUNT(*) FROM performance_samples WHERE performance_id=?1"
                }
                "spectator_visits" => {
                    "SELECT COUNT(*) FROM spectator_visits WHERE performance_id=?1"
                }
                _ => "SELECT COUNT(*) FROM performance_metrics_totals WHERE performance_id=?1",
            };
            let n: i64 = sqlx::query_scalar(sql)
                .bind(&p1.id)
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(n, 0, "{table} not cleaned by purge_performance");
        }

        // Path 2: editorial_store::empty_trash (uses purge_trashed_performance_ids).
        let p2 = performance_store::create_performance(&pool, input("PurgeTwo", false))
            .await
            .unwrap();
        performance_store::start_performance(&pool, &p2.id)
            .await
            .unwrap();
        performance_store::end_performance(&pool, &p2.id)
            .await
            .unwrap();
        record_visit(&pool, &p2.id, &generate_visitor_token(), KIND_LIVE)
            .await
            .unwrap();
        performance_store::trash_performance(&pool, &p2.id)
            .await
            .unwrap();
        crate::editorial_store::empty_trash(&pool).await.unwrap();
        let n: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM spectator_visits WHERE performance_id=?1")
                .bind(&p2.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(n, 0);
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM performance_metrics_totals WHERE performance_id=?1",
        )
        .bind(&p2.id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(n, 0);
    }
}
