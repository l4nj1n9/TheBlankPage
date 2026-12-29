use lettre::message::Mailbox;
use lettre::message::header::{HeaderName, HeaderValue};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use sqlx::SqlitePool;

#[derive(Debug, Clone)]
pub struct SmtpSettings {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub from: String,
    pub tls: String,
}

impl SmtpSettings {
    pub fn is_configured(&self) -> bool {
        !self.host.trim().is_empty() && !self.from.trim().is_empty()
    }
}

pub async fn load_settings(pool: &SqlitePool) -> Result<SmtpSettings, String> {
    let row = sqlx::query("SELECT smtp_host,smtp_port,smtp_username,smtp_password,smtp_from,smtp_tls FROM site_settings WHERE id=1")
        .fetch_one(pool).await.map_err(|e| e.to_string())?;
    use sqlx::Row;
    let port_i64: i64 = row.get("smtp_port");
    Ok(SmtpSettings {
        host: row.get("smtp_host"),
        port: port_i64 as u16,
        username: row.get("smtp_username"),
        password: row.get("smtp_password"),
        from: row.get("smtp_from"),
        tls: row.get("smtp_tls"),
    })
}

pub async fn save_settings(pool: &SqlitePool, s: &SmtpSettings) -> Result<(), String> {
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    sqlx::query("UPDATE site_settings SET smtp_host=?1,smtp_port=?2,smtp_username=?3,smtp_password=?4,smtp_from=?5,smtp_tls=?6,updated_at=?7 WHERE id=1")
        .bind(&s.host).bind(s.port as i64).bind(&s.username).bind(&s.password).bind(&s.from).bind(&s.tls).bind(now)
        .execute(pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn send_mail(
    settings: &SmtpSettings,
    to: &str,
    subject: &str,
    body: &str,
) -> Result<(), String> {
    send_mail_with_unsubscribe(settings, to, subject, body, None).await
}

/// Send an email, optionally with RFC 2369 / RFC 8058 one-click unsubscribe headers.
pub async fn send_mail_with_unsubscribe(
    settings: &SmtpSettings,
    to: &str,
    subject: &str,
    body: &str,
    unsubscribe_url: Option<&str>,
) -> Result<(), String> {
    if !settings.is_configured() {
        return Err("SMTP not configured".into());
    }
    let from: Mailbox = settings
        .from
        .parse()
        .map_err(|e: lettre::address::AddressError| e.to_string())?;
    let to_mb: Mailbox = to
        .parse()
        .map_err(|e: lettre::address::AddressError| e.to_string())?;
    // Never allow CR/LF in a Subject header (titles may contain newlines).
    let safe_subject: String = subject
        .chars()
        .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
        .collect();
    let mut builder = Message::builder()
        .from(from)
        .to(to_mb)
        .subject(safe_subject);
    if let Some(url) = unsubscribe_url {
        if !url.is_empty() && !url.chars().any(|c| c.is_control() || c == '<' || c == '>') {
            builder = builder.raw_header(HeaderValue::new(
                HeaderName::new_from_ascii_str("List-Unsubscribe"),
                format!("<{url}>"),
            ));
            builder = builder.raw_header(HeaderValue::new(
                HeaderName::new_from_ascii_str("List-Unsubscribe-Post"),
                "List-Unsubscribe=One-Click".to_string(),
            ));
        }
    }
    let email = builder.body(body.to_string()).map_err(|e| e.to_string())?;

    let builder = match settings.tls.as_str() {
        "tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&settings.host)
            .map_err(|e| e.to_string())?,
        "none" => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&settings.host)
            .port(settings.port),
        _ => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&settings.host)
            .map_err(|e| e.to_string())?,
    };
    let mut builder = builder.port(settings.port);
    if !settings.username.trim().is_empty() {
        builder = builder.credentials(Credentials::new(
            settings.username.clone(),
            settings.password.clone(),
        ));
    }
    let mailer = builder.build();
    mailer.send(email).await.map_err(|e| e.to_string())?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Durable outbound email queue with retry backoff
// ---------------------------------------------------------------------------

/// Maximum number of delivery attempts before an email is treated as a dead letter.
pub const MAIL_MAX_ATTEMPTS: i64 = 5;
const MAIL_BATCH_SIZE: i64 = 20;
const MAIL_MAX_BATCHES_PER_RUN: usize = 25;
const MAIL_SEND_TIMEOUT_SECS: u64 = 20;

static DRAIN_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn now_utc() -> time::OffsetDateTime {
    time::OffsetDateTime::now_utc()
}

fn fmt_iso(dt: time::OffsetDateTime) -> String {
    dt.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

/// Delay (in seconds) before the next retry given the total number of failed
/// attempts so far. `None` means no more retries (dead letter).
pub fn retry_delay_seconds(attempts_failed: i64) -> Option<i64> {
    match attempts_failed {
        1 => Some(60),   // after 1st failure: retry in 1 minute
        2 => Some(300),  // after 2nd failure: 5 minutes
        3 => Some(1800), // after 3rd failure: 30 minutes
        4 => Some(7200), // after 4th failure: 2 hours
        _ => None,       // after 5th failure (or invalid count): give up
    }
}

/// Persist an email in the durable queue; delivery happens asynchronously.
pub async fn enqueue_mail(
    pool: &SqlitePool,
    to_email: &str,
    subject: &str,
    body: &str,
    unsubscribe_url: Option<&str>,
) -> Result<String, String> {
    let id = uuid::Uuid::new_v4().to_string();
    let now = fmt_iso(now_utc());
    sqlx::query(
        "INSERT INTO mail_queue (id, to_email, subject, body, unsubscribe_url, created_at, next_attempt_at, attempts, last_error) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 0, '')",
    )
    .bind(&id)
    .bind(to_email)
    .bind(subject)
    .bind(body)
    .bind(unsubscribe_url)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(id)
}

/// Enqueue a single email and trigger an immediate background drain.
pub fn spawn_queue_mail(pool: SqlitePool, to: String, subject: String, body: String) {
    tokio::spawn(async move {
        if let Err(e) = enqueue_mail(&pool, &to, &subject, &body, None).await {
            tracing::error!(%e, "failed to enqueue email");
            return;
        }
        if let Err(e) = run_mail_queue(&pool).await {
            tracing::warn!(%e, "mail queue drain failed");
        }
    });
}

pub fn spawn_notify_subscribers(
    pool: SqlitePool,
    subject: String,
    body: String,
    base_url: String,
    perf_id: Option<String>,
) {
    tokio::spawn(async move {
        match enqueue_notifications_to_subscribers(
            &pool,
            &subject,
            &body,
            &base_url,
            perf_id.as_deref(),
        )
        .await
        {
            Ok(n) => {
                if n > 0 {
                    tracing::info!(enqueued = n, "subscription notifications queued");
                    if let Err(e) = run_mail_queue(&pool).await {
                        tracing::warn!(%e, "mail queue drain failed");
                    }
                }
            }
            Err(e) => tracing::error!(%e, "subscription notification enqueue failed"),
        }
    });
}

/// Persist announcement emails for confirmed, non-unsubscribed subscribers
/// matching `kind='all'` or the given `perf_id` (`kind='performance'`).
/// Recipients are deduplicated per email address so nobody receives two copies.
/// Returns the number of messages enqueued (0 when SMTP is not configured).
pub async fn enqueue_notifications_to_subscribers(
    pool: &SqlitePool,
    subject: &str,
    body: &str,
    base_url: &str,
    perf_id: Option<&str>,
) -> Result<usize, String> {
    let settings = load_settings(pool).await?;
    if !settings.is_configured() {
        return Ok(0);
    }
    let base = base_url.trim_end_matches('/');
    let rows = sqlx::query(
        "SELECT email, MIN(unsubscribe_token) AS unsubscribe_token FROM subscriptions \
         WHERE unsubscribed_at IS NULL AND confirmed = 1 \
           AND (kind = 'all' OR (?1 IS NOT NULL AND kind = 'performance' AND performance_id = ?1)) \
         GROUP BY lower(email)",
    )
    .bind(perf_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut enqueued = 0usize;
    for row in rows {
        use sqlx::Row;
        let email: String = row.get("email");
        let token: Option<String> = row.get("unsubscribe_token");
        let mut msg = body.to_string();
        let mut unsub_url = None;
        if let Some(t) = token {
            let url = format!("{base}/unsubscribe?token={t}");
            msg.push_str(&format!("\n\nUnsubscribe: {url}"));
            unsub_url = Some(url);
        }
        enqueue_mail(pool, &email, subject, &msg, unsub_url.as_deref()).await?;
        enqueued += 1;
    }
    Ok(enqueued)
}

fn sanitize_error(e: &str) -> String {
    let cleaned: String = e
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.chars().take(500).collect()
}

/// Process all currently-due queued emails (serialized across concurrent callers
/// by a process-wide mutex so the same message can never be sent twice in parallel).
/// `now` is an explicit clock parameter to make backoff behavior testable.
/// Returns `(delivered, failed_attempts)`.
pub async fn run_mail_queue_at(
    pool: &SqlitePool,
    now: time::OffsetDateTime,
) -> Result<(usize, usize), String> {
    let _guard = DRAIN_LOCK.lock().await;
    let settings = load_settings(pool).await?;
    if !settings.is_configured() {
        return Ok((0, 0));
    }
    let now_str = fmt_iso(now);
    let mut delivered = 0usize;
    let mut failed = 0usize;

    for _batch in 0..MAIL_MAX_BATCHES_PER_RUN {
        let rows = sqlx::query(
            "SELECT id, to_email, subject, body, unsubscribe_url, attempts FROM mail_queue \
             WHERE next_attempt_at <= ?1 AND attempts < ?2 \
             ORDER BY next_attempt_at ASC, created_at ASC LIMIT ?3",
        )
        .bind(&now_str)
        .bind(MAIL_MAX_ATTEMPTS)
        .bind(MAIL_BATCH_SIZE)
        .fetch_all(pool)
        .await
        .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            break;
        }
        use sqlx::Row;
        for row in rows {
            let id: String = row.get("id");
            let to_email: String = row.get("to_email");
            let subject: String = row.get("subject");
            let body: String = row.get("body");
            let unsubscribe_url: Option<String> = row.get("unsubscribe_url");
            let attempts: i64 = row.get("attempts");

            let send_result = tokio::time::timeout(
                std::time::Duration::from_secs(MAIL_SEND_TIMEOUT_SECS),
                send_mail_with_unsubscribe(
                    &settings,
                    &to_email,
                    &subject,
                    &body,
                    unsubscribe_url.as_deref(),
                ),
            )
            .await;

            match send_result {
                Ok(Ok(())) => {
                    sqlx::query("DELETE FROM mail_queue WHERE id=?1")
                        .bind(&id)
                        .execute(pool)
                        .await
                        .map_err(|e| e.to_string())?;
                    delivered += 1;
                }
                other => {
                    failed += 1;
                    let err_text = match other {
                        Ok(Err(e)) => sanitize_error(&e),
                        _ => format!("SMTP send timed out after {MAIL_SEND_TIMEOUT_SECS}s"),
                    };
                    let next_attempts = attempts + 1;
                    if let Some(delay) = retry_delay_seconds(next_attempts) {
                        let next_at = fmt_iso(now + time::Duration::seconds(delay));
                        sqlx::query(
                            "UPDATE mail_queue SET attempts=?1, last_error=?2, next_attempt_at=?3 WHERE id=?4",
                        )
                        .bind(next_attempts)
                        .bind(&err_text)
                        .bind(&next_at)
                        .bind(&id)
                        .execute(pool)
                        .await
                        .map_err(|e| e.to_string())?;
                    } else {
                        sqlx::query("UPDATE mail_queue SET attempts=?1, last_error=?2 WHERE id=?3")
                            .bind(next_attempts)
                            .bind(&err_text)
                            .bind(&id)
                            .execute(pool)
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }
    }
    Ok((delivered, failed))
}

pub async fn run_mail_queue(pool: &SqlitePool) -> Result<(usize, usize), String> {
    run_mail_queue_at(pool, now_utc()).await
}

/// Spawn a background drain of the mail queue.
pub fn trigger_mail_drain(pool: SqlitePool) {
    tokio::spawn(async move {
        if let Err(e) = run_mail_queue(&pool).await {
            tracing::warn!(%e, "mail queue drain failed");
        }
    });
}

/// Returns `(pending_or_retrying, dead_letters)` counts.
pub async fn mail_queue_counts(pool: &SqlitePool) -> Result<(i64, i64), String> {
    let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_queue WHERE attempts < ?1")
        .bind(MAIL_MAX_ATTEMPTS)
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    let dead: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_queue WHERE attempts >= ?1")
        .bind(MAIL_MAX_ATTEMPTS)
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok((pending, dead))
}

pub struct DeadLetterItem {
    pub to_email: String,
    pub subject: String,
    pub last_error: String,
}

pub async fn list_dead_letters(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<DeadLetterItem>, String> {
    let rows = sqlx::query(
        "SELECT to_email, subject, last_error FROM mail_queue WHERE attempts >= ?1 ORDER BY created_at DESC LIMIT ?2",
    )
    .bind(MAIL_MAX_ATTEMPTS)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    use sqlx::Row;
    Ok(rows
        .into_iter()
        .map(|r| DeadLetterItem {
            to_email: r.get("to_email"),
            subject: r.get("subject"),
            last_error: r.get("last_error"),
        })
        .collect())
}

/// Reset dead letters so they are retried immediately. Returns rows reset.
pub async fn retry_dead_letters(pool: &SqlitePool) -> Result<u64, String> {
    let res = sqlx::query(
        "UPDATE mail_queue SET attempts=0, last_error='', next_attempt_at=?1 WHERE attempts >= ?2",
    )
    .bind(fmt_iso(now_utc()))
    .bind(MAIL_MAX_ATTEMPTS)
    .execute(pool)
    .await
    .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

pub async fn clear_dead_letters(pool: &SqlitePool) -> Result<u64, String> {
    let res = sqlx::query("DELETE FROM mail_queue WHERE attempts >= ?1")
        .bind(MAIL_MAX_ATTEMPTS)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(res.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_pool_with_smtp() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        // 127.0.0.1:1 is guaranteed closed locally: SMTP connect fails fast with RST.
        sqlx::query(
            "UPDATE site_settings SET smtp_host='127.0.0.1', smtp_port=1, smtp_from='site@example.com', smtp_tls='none' WHERE id=1",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    #[test]
    fn backoff_schedule_is_monotonic_and_bounded() {
        assert_eq!(retry_delay_seconds(1), Some(60));
        assert_eq!(retry_delay_seconds(2), Some(300));
        assert_eq!(retry_delay_seconds(3), Some(1800));
        assert_eq!(retry_delay_seconds(4), Some(7200));
        assert_eq!(retry_delay_seconds(5), None);
        assert_eq!(retry_delay_seconds(0), None);
    }

    #[tokio::test]
    async fn queue_retries_with_backoff_then_dead_letters_and_can_be_retried() {
        let pool = test_pool_with_smtp().await;
        enqueue_mail(&pool, "fan@example.com", "Hello", "Body", None)
            .await
            .unwrap();
        let base = now_utc();

        // Attempt 1 fails immediately (connection refused): scheduled +60s, not dead yet.
        let (sent, failed) = run_mail_queue_at(&pool, base).await.unwrap();
        assert_eq!((sent, failed), (0, 1));
        let (pending, dead) = mail_queue_counts(&pool).await.unwrap();
        assert_eq!((pending, dead), (1, 0));

        // Before 60s has elapsed it is not picked up again.
        let (sent, failed) = run_mail_queue_at(&pool, base + time::Duration::seconds(59))
            .await
            .unwrap();
        assert_eq!((sent, failed), (0, 0));

        // Walk through attempts 2, 3, 4 at each backoff boundary.
        let mut clock = base;
        let expected_delays = [60, 300, 1800, 7200];
        for (idx, delay) in expected_delays.iter().enumerate() {
            clock += time::Duration::seconds(*delay);
            let (_, f) = run_mail_queue_at(&pool, clock).await.unwrap();
            assert_eq!(f, 1, "attempt {} should fail and be retried", idx + 2);
            if idx < 3 {
                // Immediately after this failure, nothing else is due.
                let (_, f_again) = run_mail_queue_at(&pool, clock).await.unwrap();
                assert_eq!(f_again, 0);
            }
        }
        let (pending, dead) = mail_queue_counts(&pool).await.unwrap();
        assert_eq!((pending, dead), (0, 1));
        let dead_rows = list_dead_letters(&pool, 10).await.unwrap();
        assert_eq!(dead_rows.len(), 1);
        assert_eq!(dead_rows[0].to_email, "fan@example.com");
        assert!(!dead_rows[0].last_error.is_empty());

        // Run again far in the future: dead letters are never auto-retried.
        let (_, f_far) = run_mail_queue_at(&pool, clock + time::Duration::days(30))
            .await
            .unwrap();
        assert_eq!(f_far, 0);

        // Manual retry resets it and it is attempted again; clear_dead_letters does
        // not touch rows that are still within retry budget.
        assert_eq!(retry_dead_letters(&pool).await.unwrap(), 1);
        let future = clock + time::Duration::days(30);
        let (_, f_retry) = run_mail_queue_at(&pool, future).await.unwrap();
        assert_eq!(f_retry, 1);
        assert_eq!(clear_dead_letters(&pool).await.unwrap(), 0);
        assert_eq!(mail_queue_counts(&pool).await.unwrap(), (1, 0));

        // Push the retried message to dead-letter state and clear it.
        let mut t = future;
        for _ in 0..4 {
            t += time::Duration::seconds(7200);
            run_mail_queue_at(&pool, t).await.unwrap();
        }
        assert_eq!(mail_queue_counts(&pool).await.unwrap(), (0, 1));
        assert_eq!(clear_dead_letters(&pool).await.unwrap(), 1);
        assert_eq!(mail_queue_counts(&pool).await.unwrap(), (0, 0));
    }

    #[tokio::test]
    async fn clear_dead_letters_removes_only_dead_rows_and_unconfigured_smtp_keeps_queue() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        enqueue_mail(&pool, "fan@example.com", "Hi", "B", None)
            .await
            .unwrap();
        // Unconfigured SMTP: run is a no-op, row stays queued.
        let (sent, failed) = run_mail_queue(&pool).await.unwrap();
        assert_eq!((sent, failed), (0, 0));
        assert_eq!(mail_queue_counts(&pool).await.unwrap(), (1, 0));
        assert_eq!(clear_dead_letters(&pool).await.unwrap(), 0);
        assert_eq!(mail_queue_counts(&pool).await.unwrap(), (1, 0));
    }
}
