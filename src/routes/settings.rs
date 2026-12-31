use crate::live::AppState;
use askama::Template;
use axum::Form;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

#[derive(Template)]
#[template(path = "settings.html")]
struct SettingsTemplate {
    title: &'static str,
    error: String,
    message: String,
    csrf_token: String,
    username: String,
    email: String,
    public_name: String,
    site_name: String,
    time_format: String,
    timezone: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_username: String,
    smtp_password: String,
    smtp_from: String,
    smtp_tls: String,
    show_repo_link: bool,
    new_revision_default_visibility: String,
    public_base_url: String,
    upcoming_hero_lead_minutes: i64,
    trash_retention_days: i64,
    trash_planned_retention_days: i64,
    mail_queue_pending: i64,
    mail_queue_dead: i64,
    mail_dead_letters: Vec<MailDeadItem>,
}

struct MailDeadItem {
    to_email: String,
    subject: String,
    last_error: String,
}

#[derive(Clone)]
struct SettingsRow {
    time_format: String,
    timezone: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_username: String,
    smtp_password: String,
    smtp_from: String,
    smtp_tls: String,
    show_repo_link: bool,
    new_revision_default_visibility: String,
    public_base_url: String,
    upcoming_hero_lead_minutes: i64,
    trash_retention_days: i64,
    trash_planned_retention_days: i64,
}

#[derive(Clone)]
struct AuthorRow {
    username: String,
    email: String,
    public_name: String,
    site_name: String,
}

async fn load_settings(pool: &sqlx::SqlitePool) -> Result<SettingsRow, String> {
    let row = sqlx::query("SELECT time_format, timezone, smtp_host, smtp_port, smtp_username, smtp_password, smtp_from, smtp_tls, show_repo_link, new_revision_default_visibility, public_base_url, upcoming_hero_lead_minutes, trash_retention_days, trash_planned_retention_days FROM site_settings WHERE id=1")
        .fetch_one(pool).await.map_err(|e| e.to_string())?;
    use sqlx::Row;
    Ok(SettingsRow {
        time_format: row.get("time_format"),
        timezone: row.get("timezone"),
        smtp_host: row.get("smtp_host"),
        smtp_port: row.get("smtp_port"),
        smtp_username: row.get("smtp_username"),
        smtp_password: row.get("smtp_password"),
        smtp_from: row.get("smtp_from"),
        smtp_tls: row.get("smtp_tls"),
        show_repo_link: row.get::<i64, _>("show_repo_link") != 0,
        new_revision_default_visibility: row.get("new_revision_default_visibility"),
        public_base_url: row.get("public_base_url"),
        upcoming_hero_lead_minutes: row.get::<i64, _>("upcoming_hero_lead_minutes"),
        trash_retention_days: row.get::<i64, _>("trash_retention_days"),
        trash_planned_retention_days: row.get::<i64, _>("trash_planned_retention_days"),
    })
}

pub async fn show_repo_link(pool: &sqlx::SqlitePool) -> bool {
    let row = sqlx::query("SELECT show_repo_link FROM site_settings WHERE id=1")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten();
    match row {
        Some(r) => {
            use sqlx::Row;
            r.get::<i64, _>("show_repo_link") != 0
        }
        None => true,
    }
}

async fn load_author(pool: &sqlx::SqlitePool) -> Result<AuthorRow, String> {
    let row = sqlx::query("SELECT username, email, public_name, site_name FROM author LIMIT 1")
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    use sqlx::Row;
    Ok(AuthorRow {
        username: row.get("username"),
        email: row.get("email"),
        public_name: row.get("public_name"),
        site_name: row.get("site_name"),
    })
}

async fn render_page(
    state: &AppState,
    h: HeaderMap,
    s: SettingsRow,
    a: AuthorRow,
    csrf: String,
    error: String,
    message: String,
) -> Response {
    let (mail_queue_pending, mail_queue_dead) = crate::mail::mail_queue_counts(&state.db)
        .await
        .unwrap_or((0, 0));
    let mail_dead_letters = crate::mail::list_dead_letters(&state.db, 10)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|d| MailDeadItem {
            to_email: d.to_email,
            subject: d.subject,
            last_error: d.last_error,
        })
        .collect();
    (
        h,
        Html(
            SettingsTemplate {
                title: "Settings",
                error,
                message,
                csrf_token: csrf,
                username: a.username,
                email: a.email,
                public_name: a.public_name,
                site_name: a.site_name,
                time_format: s.time_format,
                timezone: s.timezone,
                smtp_host: s.smtp_host,
                smtp_port: s.smtp_port,
                smtp_username: s.smtp_username,
                smtp_password: s.smtp_password,
                smtp_from: s.smtp_from,
                smtp_tls: s.smtp_tls,
                show_repo_link: s.show_repo_link,
                new_revision_default_visibility: s.new_revision_default_visibility,
                public_base_url: s.public_base_url,
                upcoming_hero_lead_minutes: s.upcoming_hero_lead_minutes,
                trash_retention_days: s.trash_retention_days,
                trash_planned_retention_days: s.trash_planned_retention_days,
                mail_queue_pending,
                mail_queue_dead,
                mail_dead_letters,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

pub async fn page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    let s = match load_settings(&state.db).await {
        Ok(s) => s,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let a = match load_author(&state.db).await {
        Ok(a) => a,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    let message = if q.get("saved").map(|v| v == "1").unwrap_or(false) {
        "Settings saved.".into()
    } else {
        String::new()
    };
    let error = match q.get("err").map(|s| s.as_str()) {
        Some("current") => "Current password is incorrect.".into(),
        Some("pw") => "New password invalid or confirmation mismatch (min 8 chars).".into(),
        Some("tz") => "Invalid timezone. Use an IANA name like Europe/Paris or UTC.".into(),
        Some("base_url") => "Invalid public base URL. Use an absolute http(s) URL such as https://example.com (without query string).".into(),
        Some("lead_time") => "Invalid upcoming hero lead time. Use a whole number of minutes between 0 and 1440.".into(),
        Some("retention") => "Invalid trash retention period. Use whole numbers of days between 0 and 3650.".into(),
        _ => String::new(),
    };
    render_page(&state, h, s, a, csrf, error, message).await
}

#[derive(Deserialize)]
pub struct FormData {
    pub csrf_token: String,
    pub username: String,
    pub email: String,
    pub public_name: String,
    pub site_name: String,
    pub current_password: Option<String>,
    pub new_password: Option<String>,
    pub new_password_confirm: Option<String>,
    pub time_format: String,
    pub timezone: String,
    pub smtp_host: String,
    pub smtp_port: i64,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub smtp_tls: String,
    pub show_repo_link: Option<String>,
    pub new_revision_default_visibility: Option<String>,
    pub public_base_url: Option<String>,
    pub upcoming_hero_lead_minutes: Option<String>,
    pub trash_retention_days: Option<String>,
    pub trash_planned_retention_days: Option<String>,
}

pub async fn save(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<FormData>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    let tz = form.timezone.trim().to_string();
    if !crate::tz::exists(&tz) {
        return Redirect::to("/author/settings?err=tz").into_response();
    }
    let show_repo_link: i64 = if form.show_repo_link.as_deref() == Some("true") {
        1
    } else {
        0
    };
    let new_rev_default = match form.new_revision_default_visibility.as_deref() {
        Some("private") => "private",
        _ => "inherit_text",
    };
    let raw_base_url = form.public_base_url.as_deref().unwrap_or("").trim();
    let public_base_url = if raw_base_url.is_empty() {
        String::new()
    } else {
        match crate::base_url::normalize_base_url(raw_base_url) {
            Some(norm) => norm,
            None => return Redirect::to("/author/settings?err=base_url").into_response(),
        }
    };
    let upcoming_hero_lead_minutes: Option<i64> =
        match form.upcoming_hero_lead_minutes.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => match raw.parse::<i64>() {
                Ok(n) if (0..=1440).contains(&n) => Some(n),
                _ => return Redirect::to("/author/settings?err=lead_time").into_response(),
            },
        };
    let parse_retention_days = |raw: Option<&str>| -> Result<Option<i64>, Response> {
        match raw.map(str::trim) {
            None | Some("") => Ok(None),
            Some(raw) => match raw.parse::<i64>() {
                Ok(n) if (0..=3650).contains(&n) => Ok(Some(n)),
                _ => Err(Redirect::to("/author/settings?err=retention").into_response()),
            },
        }
    };
    let trash_retention_days = match parse_retention_days(form.trash_retention_days.as_deref()) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let trash_planned_retention_days =
        match parse_retention_days(form.trash_planned_retention_days.as_deref()) {
            Ok(v) => v,
            Err(r) => return r,
        };
    let _ = sqlx::query("UPDATE site_settings SET time_format=?1, timezone=?2, smtp_host=?3, smtp_port=?4, smtp_username=?5, smtp_password=?6, smtp_from=?7, smtp_tls=?8, updated_at=?9, show_repo_link=?10, new_revision_default_visibility=?11, public_base_url=?12, upcoming_hero_lead_minutes=COALESCE(?13, upcoming_hero_lead_minutes), trash_retention_days=COALESCE(?14, trash_retention_days), trash_planned_retention_days=COALESCE(?15, trash_planned_retention_days) WHERE id=1")
        .bind(form.time_format.trim()).bind(&tz).bind(form.smtp_host.trim()).bind(form.smtp_port)
        .bind(form.smtp_username.trim()).bind(&form.smtp_password).bind(form.smtp_from.trim()).bind(form.smtp_tls.trim()).bind(&now).bind(show_repo_link).bind(new_rev_default).bind(&public_base_url).bind(upcoming_hero_lead_minutes).bind(trash_retention_days).bind(trash_planned_retention_days)
        .execute(&state.db).await;
    // update author
    let username = form.username.trim();
    let email = form.email.trim();
    let public_name = form.public_name.trim();
    let site_name = form.site_name.trim();
    if !username.is_empty() && !email.is_empty() && !public_name.is_empty() && !site_name.is_empty()
    {
        let _ = sqlx::query("UPDATE author SET username=?1, email=?2, public_name=?3, site_name=?4, updated_at=?5 WHERE id=(SELECT id FROM author LIMIT 1)")
            .bind(username).bind(email).bind(public_name).bind(site_name).bind(&now).execute(&state.db).await;
        let new_pw = form
            .new_password
            .as_ref()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let confirm_pw = form
            .new_password_confirm
            .as_ref()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let current_pw = form
            .current_password
            .as_ref()
            .map(|s| s.to_string())
            .unwrap_or_default();
        if let Some(pw) = new_pw {
            if pw.len() < 8 || pw.len() > 1024 || pw != confirm_pw {
                return Redirect::to("/author/settings?err=pw").into_response();
            }
            let row = sqlx::query("SELECT id, password_hash FROM author LIMIT 1")
                .fetch_optional(&state.db)
                .await
                .ok()
                .flatten();
            let Some(row) = row else {
                return Redirect::to("/author/settings?err=pw").into_response();
            };
            use sqlx::Row;
            let author_id: String = row.get("id");
            let hash_existing: String = row.get("password_hash");
            if !crate::auth::verify_password_async(current_pw, hash_existing).await {
                return Redirect::to("/author/settings?err=current").into_response();
            }
            match crate::auth::hash_password_async(pw).await {
                Ok(hash) => {
                    let mut tx = match state.db.begin().await {
                        Ok(tx) => tx,
                        Err(_) => {
                            return Redirect::to("/author/settings?err=pw").into_response();
                        }
                    };
                    let updated = sqlx::query(
                        "UPDATE author SET password_hash=?1, updated_at=?2 WHERE id=?3",
                    )
                    .bind(&hash)
                    .bind(&now)
                    .bind(&author_id)
                    .execute(&mut *tx)
                    .await;
                    if updated.map(|r| r.rows_affected()).unwrap_or(0) != 1 {
                        return Redirect::to("/author/settings?err=pw").into_response();
                    }
                    // Revoke all existing sessions and pending reset links so a password
                    // change cuts off any previously authenticated device.
                    if sqlx::query("DELETE FROM author_sessions WHERE author_id=?1")
                        .bind(&author_id).execute(&mut *tx).await.is_err()
                        || sqlx::query("UPDATE password_reset_tokens SET used_at=?1 WHERE author_id=?2 AND used_at IS NULL")
                            .bind(&now).bind(&author_id).execute(&mut *tx).await.is_err()
                    {
                        return Redirect::to("/author/settings?err=pw").into_response();
                    }
                    if tx.commit().await.is_err() {
                        return Redirect::to("/author/settings?err=pw").into_response();
                    }
                    // Keep the current browser signed in with a fresh rotated session + CSRF.
                    let mut h = HeaderMap::new();
                    let csrf = crate::auth::generate_csrf_token();
                    if let Ok(token) = crate::auth::create_session(&state.db, &author_id).await {
                        h.append(
                            header::SET_COOKIE,
                            crate::auth::session_cookie(&token, state.config.cookie_secure)
                                .parse()
                                .unwrap(),
                        );
                    }
                    h.append(
                        header::SET_COOKIE,
                        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
                            .parse()
                            .unwrap(),
                    );
                    return (h, Redirect::to("/author/settings?saved=1")).into_response();
                }
                Err(_) => return Redirect::to("/author/settings?err=pw").into_response(),
            }
        }
    }
    Redirect::to("/author/settings?saved=1").into_response()
}

pub async fn test_smtp(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SmtpTestForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let settings = crate::mail::SmtpSettings {
        host: form.smtp_host.trim().to_string(),
        port: form.smtp_port as u16,
        username: form.smtp_username.trim().to_string(),
        password: form.smtp_password.clone(),
        from: form.smtp_from.trim().to_string(),
        tls: form.smtp_tls.trim().to_string(),
    };
    let to = form.smtp_from.trim().to_string();
    let result = crate::mail::send_mail(
        &settings,
        &to,
        "The Blank Page SMTP test",
        "SMTP test successful.",
    )
    .await;
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    let s = load_settings(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e).into_response());
    let a = load_author(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e).into_response());
    let (s, a) = match (s, a) {
        (Ok(s), Ok(a)) => (s, a),
        (Err(e), _) | (_, Err(e)) => return e,
    };
    let (error, message) = match result {
        Ok(_) => (String::new(), "SMTP test sent successfully.".into()),
        Err(e) => (format!("SMTP test failed: {e}"), String::new()),
    };
    render_page(&state, h, s, a, csrf, error, message).await
}

#[derive(Deserialize)]
pub struct SmtpTestForm {
    pub csrf_token: String,
    pub smtp_host: String,
    pub smtp_port: i64,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub smtp_tls: String,
    pub time_format: Option<String>,
    pub timezone: Option<String>,
}

#[derive(Deserialize)]
pub struct SmtpTestJson {
    pub smtp_host: String,
    pub smtp_port: i64,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub smtp_tls: String,
}

#[derive(Deserialize)]
pub struct MailQueueActionForm {
    pub csrf_token: String,
}

pub async fn retry_failed_mail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<MailQueueActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    if let Err(e) = crate::mail::retry_dead_letters(&state.db).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    crate::mail::trigger_mail_drain(state.db.clone());
    Redirect::to("/author/settings").into_response()
}

pub async fn clear_failed_mail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<MailQueueActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    if let Err(e) = crate::mail::clear_dead_letters(&state.db).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }
    Redirect::to("/author/settings").into_response()
}

pub async fn test_smtp_api(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::Json(form): axum::Json<SmtpTestJson>,
) -> Response {
    match crate::auth::author_exists(&state.db).await {
        Ok(true) => {
            if let Err(r) = crate::auth::check_auth(&state, &headers).await {
                return r;
            }
        }
        Ok(false) => {
            // Setup mode: allow unauthenticated test, but rate-limit to prevent abuse.
            match state
                .check_rate_for(
                    &headers,
                    "smtp_test_setup",
                    5,
                    std::time::Duration::from_secs(15 * 60),
                )
                .await
            {
                Ok(true) => {}
                Ok(false) => {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        axum::Json(
                            serde_json::json!({"ok": false, "message": "Too many SMTP test requests."}),
                        ),
                    )
                        .into_response();
                }
                Err(r) => return r,
            }
        }
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
    let settings = crate::mail::SmtpSettings {
        host: form.smtp_host.trim().to_string(),
        port: form.smtp_port as u16,
        username: form.smtp_username.trim().to_string(),
        password: form.smtp_password.clone(),
        from: form.smtp_from.trim().to_string(),
        tls: form.smtp_tls.trim().to_string(),
    };
    let to = form.smtp_from.trim().to_string();
    match crate::mail::send_mail(
        &settings,
        &to,
        "The Blank Page SMTP test",
        "SMTP test successful.",
    )
    .await
    {
        Ok(_) => {
            axum::Json(serde_json::json!({"ok": true, "message": "SMTP test sent successfully."}))
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            axum::Json(serde_json::json!({"ok": false, "message": e.to_string()})),
        )
            .into_response(),
    }
}
