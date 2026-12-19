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
    time_format: String,
    timezone: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_username: String,
    smtp_password: String,
    smtp_from: String,
    smtp_tls: String,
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
}

async fn load(pool: &sqlx::SqlitePool) -> Result<SettingsRow, String> {
    let row = sqlx::query("SELECT time_format, timezone, smtp_host, smtp_port, smtp_username, smtp_password, smtp_from, smtp_tls FROM site_settings WHERE id=1")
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
    })
}

pub async fn page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    let s = match load(&state.db).await {
        Ok(s) => s,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };
    (
        h,
        Html(
            SettingsTemplate {
                title: "Settings",
                error: String::new(),
                message: String::new(),
                csrf_token: csrf,
                time_format: s.time_format,
                timezone: s.timezone,
                smtp_host: s.smtp_host,
                smtp_port: s.smtp_port,
                smtp_username: s.smtp_username,
                smtp_password: s.smtp_password,
                smtp_from: s.smtp_from,
                smtp_tls: s.smtp_tls,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct FormData {
    pub csrf_token: String,
    pub time_format: String,
    pub timezone: String,
    pub smtp_host: String,
    pub smtp_port: i64,
    pub smtp_username: String,
    pub smtp_password: String,
    pub smtp_from: String,
    pub smtp_tls: String,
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
    let _ = sqlx::query("UPDATE site_settings SET time_format=?1, timezone=?2, smtp_host=?3, smtp_port=?4, smtp_username=?5, smtp_password=?6, smtp_from=?7, smtp_tls=?8 WHERE id=1")
        .bind(form.time_format.trim()).bind(form.timezone.trim()).bind(form.smtp_host.trim()).bind(form.smtp_port)
        .bind(form.smtp_username.trim()).bind(&form.smtp_password).bind(form.smtp_from.trim()).bind(form.smtp_tls.trim())
        .execute(&state.db).await;
    Redirect::to("/author/settings?saved=1").into_response()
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
    // send test to from address / author email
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
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    let s = load(&state.db).await.unwrap_or(SettingsRow {
        time_format: "YYYY-MM-DD HH:mm".into(),
        timezone: "UTC".into(),
        smtp_host: settings.host.clone(),
        smtp_port: form.smtp_port,
        smtp_username: settings.username.clone(),
        smtp_password: settings.password.clone(),
        smtp_from: settings.from.clone(),
        smtp_tls: settings.tls.clone(),
    });
    let (error, message) = match result {
        Ok(_) => (String::new(), "SMTP test sent successfully.".into()),
        Err(e) => (format!("SMTP test failed: {e}"), String::new()),
    };
    (
        h,
        Html(
            SettingsTemplate {
                title: "Settings",
                error,
                message,
                csrf_token: csrf,
                time_format: s.time_format,
                timezone: s.timezone,
                smtp_host: s.smtp_host,
                smtp_port: s.smtp_port,
                smtp_username: s.smtp_username,
                smtp_password: s.smtp_password,
                smtp_from: s.smtp_from,
                smtp_tls: s.smtp_tls,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}
