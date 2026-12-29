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

/// Send a performance announcement only to confirmed, non-unsubscribed
/// subscribers matching its scope (`kind='all'`, or `kind='performance'` for
/// the matching `perf_id`). Includes an absolute per-recipient unsubscribe URL.
pub async fn send_to_all_subscribers(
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
        "SELECT email, unsubscribe_token FROM subscriptions \
         WHERE unsubscribed_at IS NULL AND confirmed = 1 \
           AND (kind = 'all' OR (?1 IS NOT NULL AND kind = 'performance' AND performance_id = ?1)) \
         GROUP BY lower(email)",
    )
    .bind(perf_id)
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let mut sent = 0usize;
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
        if send_mail_with_unsubscribe(&settings, &email, subject, &msg, unsub_url.as_deref())
            .await
            .is_ok()
        {
            sent += 1;
        }
    }
    Ok(sent)
}

/// Spawn a one-off email send in the background so request handlers never block
/// on SMTP connection latency. Errors are logged, never surfaced to clients.
pub fn spawn_send_mail(settings: SmtpSettings, to: String, subject: String, body: String) {
    tokio::spawn(async move {
        if let Err(e) = send_mail(&settings, &to, &subject, &body).await {
            tracing::warn!(%e, "background email send failed");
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
        match send_to_all_subscribers(&pool, &subject, &body, &base_url, perf_id.as_deref()).await {
            Ok(n) => {
                if n > 0 {
                    tracing::info!(sent = n, "subscription notifications sent");
                }
            }
            Err(e) => tracing::error!(%e, "subscription notification failed"),
        }
    });
}
