use crate::live::AppState;
use askama::Template;
use axum::Form;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;
use sqlx::Row;
use std::time::Duration;

const WINDOW_SECS: u64 = 15 * 60;
const CONFIRM_TTL_SECS: i64 = 72 * 3600;

#[derive(Template)]
#[template(path = "subscription_result.html")]
struct SubscriptionResultTemplate {
    title: String,
    heading: String,
    message: String,
    action_url: String,
    action_label: String,
    token: String,
    show_repo_link: bool,
}

async fn render_result(
    state: &AppState,
    status: StatusCode,
    heading: &str,
    message: &str,
    action_url: &str,
    action_label: &str,
    token: &str,
) -> Response {
    let tpl = SubscriptionResultTemplate {
        title: heading.to_string(),
        heading: heading.to_string(),
        message: message.to_string(),
        action_url: action_url.to_string(),
        action_label: action_label.to_string(),
        token: token.to_string(),
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    match tpl.render() {
        Ok(html) => {
            let mut h = HeaderMap::new();
            h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            h.insert(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            );
            (status, h, Html(html)).into_response()
        }
        Err(err) => {
            tracing::error!(%err, "subscription template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

fn new_confirm_token() -> String {
    format!("ct_{}", crate::auth::generate_token())
}

/// Normalize and validate an email address for subscriptions:
/// - ASCII only, exactly one `@`, local part 1..=64 without leading/trailing/double dots;
/// - domain must contain a dot, with valid non-empty `[a-z0-9-]` labels.
pub(crate) fn validate_email(raw: &str) -> Option<String> {
    let email = raw.trim().to_ascii_lowercase();
    if email.len() < 3 || email.len() > 254 || !email.is_ascii() {
        return None;
    }
    if email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (local, domain) = email.split_once('@')?;
    if local.is_empty() || local.len() > 64 || domain.contains('@') {
        return None;
    }
    if local.starts_with('.') || local.ends_with('.') || local.contains("..") {
        return None;
    }
    if !local.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '!' | '#'
                    | '$'
                    | '%'
                    | '&'
                    | '\''
                    | '*'
                    | '+'
                    | '/'
                    | '='
                    | '?'
                    | '^'
                    | '_'
                    | '`'
                    | '{'
                    | '|'
                    | '}'
                    | '~'
                    | '-'
                    | '.'
            )
    }) {
        return None;
    }
    if !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains("..")
    {
        return None;
    }
    for label in domain.split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        if !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return None;
        }
        if label.starts_with('-') || label.ends_with('-') {
            return None;
        }
    }
    Some(email)
}

fn safe_return_to(raw: Option<&str>) -> String {
    if let Some(p) = raw.map(str::trim) {
        if p.starts_with('/')
            && !p.starts_with("//")
            && !p.contains('\\')
            && !p.chars().any(|c| c.is_control())
        {
            let sep = if p.contains('?') { '&' } else { '?' };
            return format!("{p}{sep}subscribed=1");
        }
    }
    "/?subscribed=1".to_string()
}

#[derive(Deserialize)]
pub struct SubscribeForm {
    pub email: String,
    pub csrf_token: String,
    pub performance_id: Option<String>,
    pub return_to: Option<String>,
}

pub async fn subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SubscribeForm>,
) -> Response {
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let Some(email) = validate_email(&form.email) else {
        return (StatusCode::BAD_REQUEST, "invalid email").into_response();
    };
    let perf_id = form.performance_id.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() || t.len() > 64 {
            None
        } else {
            Some(t)
        }
    });
    let kind = if perf_id.is_some() {
        "performance"
    } else {
        "all"
    };

    // Only allow subscribing to a public, non-trashed performance.
    if let Some(pid) = &perf_id {
        let visible = match crate::performance_store::get_performance(&state.db, pid).await {
            Ok(Some(p)) => crate::performance_store::is_public_performance(&p),
            _ => false,
        };
        if !visible {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        }
    }

    // Per-email (scoped to IP by check_rate_for) + IP-wide rate limits: the IP-wide
    // bucket prevents rotating recipient addresses from one client.
    match state
        .check_rate_for(
            &headers,
            &format!("subscribe:{}", email),
            3,
            Duration::from_secs(WINDOW_SECS),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many subscription requests. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    match state
        .check_rate_for(
            &headers,
            "subscribe_ip",
            20,
            Duration::from_secs(WINDOW_SECS),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many subscription requests. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }

    let redirect_to = safe_return_to(form.return_to.as_deref());
    let smtp = crate::mail::load_settings(&state.db).await.ok();
    let Some(_smtp) = smtp.filter(|s| s.is_configured()) else {
        // Without SMTP, a confirmation email can never arrive; do not create dead
        // unconfirmed rows and be transparent with the visitor.
        return render_result(
            &state,
            StatusCode::SERVICE_UNAVAILABLE,
            "Email subscriptions unavailable",
            "Email delivery is not configured on this site yet, so confirmation emails cannot be sent. Please try again later.",
            "",
            "",
            "",
        )
        .await;
    };

    let base_url =
        crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await;
    let now = now_rfc3339();
    let mut send_token: Option<String> = None;

    let tx = sqlx::query(
        "SELECT id, confirmed, confirm_token FROM subscriptions \
         WHERE email=?1 AND kind=?2 AND COALESCE(performance_id,'')=COALESCE(?3,'') \
           AND unsubscribed_at IS NULL LIMIT 1",
    )
    .bind(&email)
    .bind(kind)
    .bind(&perf_id)
    .fetch_optional(&state.db)
    .await;

    match tx {
        Ok(Some(row)) => {
            let id: String = row.get("id");
            let confirmed: i64 = row.get("confirmed");
            if confirmed != 1 {
                let existing_tok: Option<String> = row.get("confirm_token");
                let token = existing_tok
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(new_confirm_token);
                let upd = sqlx::query(
                    "UPDATE subscriptions SET confirm_token=?1, unsubscribe_token=COALESCE(unsubscribe_token, ?2), created_at=?3 WHERE id=?4",
                )
                .bind(&token)
                .bind(crate::auth::generate_token())
                .bind(&now)
                .bind(&id)
                .execute(&state.db)
                .await;
                match upd {
                    Ok(_) => send_token = Some(token),
                    Err(e) => {
                        tracing::error!(%e, "subscription update failed");
                        return (StatusCode::INTERNAL_SERVER_ERROR, "could not subscribe")
                            .into_response();
                    }
                }
            }
        }
        Ok(None) => {
            let token = new_confirm_token();
            let id = uuid::Uuid::new_v4().to_string();
            let unsub = crate::auth::generate_token();
            let ins = sqlx::query(
                "INSERT INTO subscriptions (id, email, kind, performance_id, created_at, confirmed, unsubscribed_at, unsubscribe_token, confirm_token) VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL, ?6, ?7)"
            )
            .bind(&id)
            .bind(&email)
            .bind(kind)
            .bind(&perf_id)
            .bind(&now)
            .bind(&unsub)
            .bind(&token)
            .execute(&state.db)
            .await;
            match ins {
                Ok(_) => send_token = Some(token),
                Err(e) if e.to_string().contains("UNIQUE constraint failed") => {
                    // Concurrent subscribe for the same address: treat as success.
                }
                Err(e) => {
                    tracing::error!(%e, "subscription insert failed");
                    return (StatusCode::INTERNAL_SERVER_ERROR, "could not subscribe")
                        .into_response();
                }
            }
        }
        Err(e) => {
            tracing::error!(%e, "subscription lookup failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "could not subscribe").into_response();
        }
    }

    if let Some(token) = send_token {
        let body = format!(
            "Please confirm your subscription to The Blank Page.\n\nConfirm (valid for 72 hours): {base_url}/subscribe/confirm?token={token}\n\nIf you did not request this, ignore this email."
        );
        crate::mail::spawn_queue_mail(
            state.db.clone(),
            email,
            "Confirm your subscription".into(),
            body,
        );
    }

    // Uniform redirect whether newly subscribed, pending confirmation, or already
    // subscribed (never disclose whether an email address is on the list).
    Redirect::to(&redirect_to).into_response()
}

#[derive(Deserialize)]
pub struct TokenQuery {
    pub token: Option<String>,
}

#[derive(Deserialize)]
pub struct SubscribedQuery {
    pub subscribed: Option<String>,
}

#[derive(Deserialize)]
pub struct TokenForm {
    pub token: Option<String>,
}

fn clean_token(q: TokenQuery, f: TokenForm) -> Option<String> {
    let raw = f.token.or(q.token)?;
    let t = raw.trim().to_string();
    if t.is_empty() || t.len() > 128 || t.chars().any(|c| c.is_control() || c.is_whitespace()) {
        None
    } else {
        Some(t)
    }
}

/// Render the confirmation button page on GET.
/// GET never mutates state so email security scanners / link prefetchers cannot
/// bypass double opt-in.
pub async fn confirm_page(State(state): State<AppState>, Query(q): Query<TokenQuery>) -> Response {
    match q.token {
        Some(t) if !t.is_empty() && t.len() <= 128 => {
            render_result(
                &state,
                StatusCode::OK,
                "Confirm your subscription",
                "Click the button below to confirm your email subscription to The Blank Page.",
                "/subscribe/confirm",
                "Confirm subscription",
                &t,
            )
            .await
        }
        _ => invalid_confirm_response(&state).await,
    }
}

async fn invalid_confirm_response(state: &AppState) -> Response {
    render_result(
        state,
        StatusCode::BAD_REQUEST,
        "Invalid or expired confirmation link",
        "This confirmation link is invalid, has already been used, or has expired. You can subscribe again from the home page.",
        "",
        "",
        "",
    )
    .await
}

pub async fn confirm_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQuery>,
    Form(f): Form<TokenForm>,
) -> Response {
    let Some(token) = clean_token(q, f) else {
        return invalid_confirm_response(&state).await;
    };
    if !token.starts_with("ct_")
        || token.len() > 80
        || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return invalid_confirm_response(&state).await;
    }
    match state
        .check_rate_for(&headers, "confirm_ip", 30, Duration::from_secs(WINDOW_SECS))
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many confirmation attempts. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }

    let row = sqlx::query(
        "SELECT created_at FROM subscriptions WHERE confirm_token=?1 AND unsubscribed_at IS NULL LIMIT 1",
    )
    .bind(&token)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    let Some(row) = row else {
        return invalid_confirm_response(&state).await;
    };
    let created_at: String = row.get("created_at");
    let fresh =
        time::OffsetDateTime::parse(&created_at, &time::format_description::well_known::Rfc3339)
            .ok()
            .map(|created| {
                let age = time::OffsetDateTime::now_utc() - created;
                age >= time::Duration::seconds(-3600)
                    && age <= time::Duration::seconds(CONFIRM_TTL_SECS)
            })
            .unwrap_or(false);
    if !fresh {
        return invalid_confirm_response(&state).await;
    }

    // Atomically consume the single-use token.
    match sqlx::query(
        "UPDATE subscriptions SET confirmed=1, confirm_token=NULL WHERE confirm_token=?1 AND unsubscribed_at IS NULL",
    )
    .bind(&token)
    .execute(&state.db)
    .await
    {
        Ok(res) if res.rows_affected() == 1 => {
            render_result(
                &state,
                StatusCode::OK,
                "Subscription confirmed",
                "Your subscription is confirmed. You will now receive the performance notifications you signed up for.",
                "",
                "",
                "",
            )
            .await
        }
        Ok(_) => invalid_confirm_response(&state).await,
        Err(e) => {
            tracing::error!(%e, "confirm update failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Render the unsubscribe button page on GET.
/// GET never mutates state so link scanners / mail prefetchers cannot
/// accidentally unsubscribe users.
pub async fn unsubscribe_page(
    State(state): State<AppState>,
    Query(q): Query<TokenQuery>,
) -> Response {
    match q.token {
        Some(t) if !t.is_empty() && t.len() <= 128 => {
            render_result(
                &state,
                StatusCode::OK,
                "Unsubscribe from email notifications",
                "Click the button below to stop receiving email notifications for this subscription.",
                "/unsubscribe",
                "Unsubscribe",
                &t,
            )
            .await
        }
        _ => render_result(
            &state,
            StatusCode::BAD_REQUEST,
            "Invalid unsubscribe link",
            "This unsubscribe link is invalid or incomplete. You can resubscribe at any time from the home page.",
            "",
            "",
            "",
        )
        .await,
    }
}

/// Perform unsubscribe on POST. Supports both the human confirmation form
/// (hidden `token` field) and RFC 8058 one-click unsubscribe (`?token=...` with
/// body `List-Unsubscribe=One-Click`). The high-entropy unsubscribe token itself
/// is the authorization credential, so no session cookie is required.
pub async fn unsubscribe_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<TokenQuery>,
    Form(f): Form<TokenForm>,
) -> Response {
    let Some(token) = clean_token(q, f) else {
        return render_result(
            &state,
            StatusCode::BAD_REQUEST,
            "Invalid unsubscribe link",
            "This unsubscribe link is invalid or incomplete.",
            "",
            "",
            "",
        )
        .await;
    };
    match state
        .check_rate_for(
            &headers,
            "unsubscribe_ip",
            30,
            Duration::from_secs(WINDOW_SECS),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many unsubscribe requests. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }

    // Unsubscribing from any link stops ALL active subscriptions for that address,
    // so a user subscribed to both "all" and a single performance never keeps
    // receiving emails after opting out.
    let owner: String =
        sqlx::query_scalar("SELECT email FROM subscriptions WHERE unsubscribe_token=?1 LIMIT 1")
            .bind(&token)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
    if let Err(e) = sqlx::query(
        "UPDATE subscriptions SET unsubscribed_at=?1, confirm_token=NULL WHERE ?2 != '' AND lower(email)=lower(?2) AND unsubscribed_at IS NULL",
    )
    .bind(now_rfc3339())
    .bind(&owner)
    .execute(&state.db)
    .await
    {
        tracing::error!(%e, "unsubscribe update failed");
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    // Idempotent and uniform: never reveal whether a token existed.
    render_result(
        &state,
        StatusCode::OK,
        "You have been unsubscribed",
        "Your email address has been unsubscribed from these notifications. You can resubscribe at any time from the home page.",
        "",
        "",
        "",
    )
    .await
}

#[derive(Deserialize)]
pub struct PushSubscribeForm {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub csrf_token: Option<String>,
    /// Optional audience selector: `"author"` registers the browser for private author
    /// alerts (only honored when the request carries a valid author session).
    pub audience: Option<String>,
}

pub async fn push_subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::Json(form): axum::Json<PushSubscribeForm>,
) -> Response {
    let header_csrf = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| form.csrf_token.clone())
        .unwrap_or_default();
    if let Err(r) = crate::auth::check_csrf(&headers, &header_csrf) {
        return r;
    }
    let endpoint = form.endpoint.trim();
    let p256dh = form.p256dh.trim();
    let auth = form.auth.trim();
    if endpoint.len() > 2048 || p256dh.len() > 256 || auth.len() > 256 {
        return (StatusCode::BAD_REQUEST, "invalid subscription").into_response();
    }
    if !crate::push::is_valid_endpoint(endpoint) || !crate::push::are_valid_keys(p256dh, auth) {
        return (StatusCode::BAD_REQUEST, "invalid subscription").into_response();
    }
    match state
        .check_rate_for(
            &headers,
            &format!("push:{}", endpoint),
            10,
            Duration::from_secs(WINDOW_SECS),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many push subscription requests.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    match state
        .check_rate_for(&headers, "push_ip", 30, Duration::from_secs(WINDOW_SECS))
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many push subscription requests.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    // Author push audience is strictly opt-in AND requires a valid author session so
    // unauthenticated callers can never subscribe to private author notifications.
    let wants_author = form.audience.as_deref() == Some("author");
    let is_author = if wants_author {
        crate::auth::check_auth(&state, &headers).await.is_ok()
    } else {
        false
    };
    let id = uuid::Uuid::new_v4().to_string();
    let res = sqlx::query(
        "INSERT INTO push_subscriptions (id, endpoint, p256dh, auth, created_at, unsubscribed_at, is_author) VALUES (?1,?2,?3,?4,?5,NULL,?6)
         ON CONFLICT(endpoint) DO UPDATE SET p256dh=excluded.p256dh, auth=excluded.auth, unsubscribed_at=NULL, is_author=excluded.is_author"
    ).bind(id).bind(endpoint).bind(p256dh).bind(auth).bind(now_rfc3339()).bind(if is_author { 1i64 } else { 0i64 })
    .execute(&state.db).await;
    match res {
        Ok(_) => (StatusCode::OK, "ok").into_response(),
        Err(e) => {
            tracing::error!(%e, "push subscription upsert failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not store subscription",
            )
                .into_response()
        }
    }
}

pub async fn vapid_public_key(State(state): State<AppState>) -> Response {
    match crate::push::ensure_vapid(&state.db).await {
        Ok(v) if !v.public.is_empty() => {
            axum::Json(serde_json::json!({"publicKey": v.public})).into_response()
        }
        Ok(_) => (StatusCode::NOT_FOUND, "vapid not configured").into_response(),
        Err(e) => {
            tracing::error!(%e, "vapid ensure failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "vapid unavailable").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_validation_accepts_normal_and_rejects_malformed() {
        assert_eq!(
            validate_email("  Fan@Example.COM "),
            Some("fan@example.com".to_string())
        );
        assert!(validate_email("a@b.c").is_some());
        assert!(validate_email("first.last+tag@sub.example.co.uk").is_some());
        for bad in [
            "",
            "not-an-email",
            "a@b",
            "@@",
            "a@@b.com",
            ".a@example.com",
            "a.@example.com",
            "a..b@example.com",
            "a@b..com",
            "a@-b.com",
            "a@b-.com",
            "a b@example.com",
            "a@example.com\r\nBcc: x@y.z",
            "é@example.com",
            "a@localhost",
        ] {
            assert_eq!(validate_email(bad), None, "should reject {bad:?}");
        }
    }

    #[test]
    fn return_to_blocks_open_redirects() {
        assert_eq!(
            safe_return_to(Some("/performances/abc")),
            "/performances/abc?subscribed=1"
        );
        assert_eq!(safe_return_to(Some("//evil.example")), "/?subscribed=1");
        assert_eq!(
            safe_return_to(Some("https://evil.example")),
            "/?subscribed=1"
        );
        assert_eq!(safe_return_to(Some("\\\\evil.example")), "/?subscribed=1");
        assert_eq!(safe_return_to(None), "/?subscribed=1");
    }
}
