use crate::auth;
use crate::live::AppState;
use askama::Template;
use axum::Form;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

#[derive(Template)]
#[template(path = "login.html")]
struct LoginTemplate {
    title: &'static str,
    error: String,
    csrf_token: String,
    show_repo_link: bool,
}

#[derive(Template)]
#[template(path = "setup.html")]
struct SetupTemplate {
    title: &'static str,
    error: String,
    csrf_token: String,
    show_repo_link: bool,
}

pub async fn login_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match auth::author_exists(&state.db).await {
        Ok(false) => return Redirect::to("/setup").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Ok(true) => {}
    }
    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        Html(
            LoginTemplate {
                title: "Login",
                error: String::new(),
                csrf_token: csrf,
                show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub username: String,
    pub password: String,
    pub csrf_token: String,
}

pub async fn login_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LoginForm>,
) -> Response {
    if let Err(r) = auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let rate_key = format!("login:{}", form.username.trim().to_lowercase());
    let per_user = state
        .check_rate_for(
            &headers,
            &rate_key,
            10,
            std::time::Duration::from_secs(15 * 60),
        )
        .await;
    let per_ip = if matches!(per_user, Ok(true)) {
        state
            .check_rate_for(
                &headers,
                "login_ip",
                30,
                std::time::Duration::from_secs(15 * 60),
            )
            .await
    } else {
        per_user
    };
    match per_ip {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many login attempts. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    let login_res = if form.password.len() > 1024 {
        Ok(None)
    } else {
        auth::verify_login(&state.db, form.username.trim(), &form.password).await
    };
    match login_res {
        Ok(Some(user)) => match auth::create_session(&state.db, &user.author_id).await {
            Ok(token) => {
                let mut h = HeaderMap::new();
                h.insert(
                    header::SET_COOKIE,
                    auth::session_cookie(&token, state.config.cookie_secure)
                        .parse()
                        .unwrap(),
                );
                // Rotate CSRF token on authentication.
                h.append(
                    header::SET_COOKIE,
                    auth::csrf_cookie(&auth::generate_csrf_token(), state.config.cookie_secure)
                        .parse()
                        .unwrap(),
                );
                (h, Redirect::to("/author")).into_response()
            }
            Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        },
        Ok(None) => {
            let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
            let mut h = HeaderMap::new();
            h.insert(
                header::SET_COOKIE,
                auth::csrf_cookie(&csrf, state.config.cookie_secure)
                    .parse()
                    .unwrap(),
            );
            (
                h,
                Html(
                    LoginTemplate {
                        title: "Login",
                        error: "Invalid credentials".into(),
                        csrf_token: csrf,
                        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
                    }
                    .render()
                    .unwrap_or_default(),
                ),
            )
                .into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub async fn setup_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match auth::author_exists(&state.db).await {
        Ok(true) => return Redirect::to("/author/settings").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Ok(false) => {}
    }
    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        Html(
            SetupTemplate {
                title: "Setup",
                error: String::new(),
                csrf_token: csrf,
                show_repo_link: true,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct SetupForm {
    pub username: String,
    pub password: String,
    pub password_confirm: String,
    pub email: String,
    pub public_name: String,
    pub site_name: String,
    pub csrf_token: String,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<u16>,
    pub smtp_username: Option<String>,
    pub smtp_password: Option<String>,
    pub smtp_from: Option<String>,
    pub smtp_tls: Option<String>,
    pub time_format: Option<String>,
    pub timezone: Option<String>,
    pub show_repo_link: Option<String>,
}

pub async fn setup_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SetupForm>,
) -> Response {
    match state
        .check_rate_for(
            &headers,
            "setup",
            10,
            std::time::Duration::from_secs(15 * 60),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many setup attempts. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    if let Err(r) = auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match auth::author_exists(&state.db).await {
        Ok(true) => return Redirect::to("/login").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Ok(false) => {}
    }
    let username = form.username.trim();
    let public_name = form.public_name.trim();
    let email = form.email.trim();
    let site_name = if form.site_name.trim().is_empty() {
        "The Blank Page"
    } else {
        form.site_name.trim()
    };
    let timezone_raw = form.timezone.clone().unwrap_or_else(|| "UTC".into());
    let tz = timezone_raw.trim().to_string();
    let tz_ok = tz == "UTC"
        || (tz.contains('/')
            && tz.split('/').all(|p| {
                !p.is_empty()
                    && p.chars()
                        .all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-' || c == '+')
            }));
    if username.is_empty()
        || form.password.len() < 8
        || form.password.len() > 1024
        || form.password != form.password_confirm
        || email.is_empty()
        || public_name.is_empty()
        || !tz_ok
    {
        let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
        let mut h = HeaderMap::new();
        h.insert(
            header::SET_COOKIE,
            auth::csrf_cookie(&csrf, state.config.cookie_secure)
                .parse()
                .unwrap(),
        );
        let error = if !tz_ok {
            "Invalid timezone. Use an IANA name like Europe/Paris or UTC.".into()
        } else {
            "All fields required; password min 8 chars; passwords must match".into()
        };
        return (
            h,
            Html(
                SetupTemplate {
                    title: "Setup",
                    error,
                    csrf_token: csrf,
                    show_repo_link: true,
                }
                .render()
                .unwrap_or_default(),
            ),
        )
            .into_response();
    }
    if let Err(e) = auth::create_author(
        &state.db,
        username,
        &form.password,
        email,
        public_name,
        site_name,
    )
    .await
    {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let smtp = crate::mail::SmtpSettings {
        host: form.smtp_host.unwrap_or_default().trim().to_string(),
        port: form.smtp_port.unwrap_or(587),
        username: form.smtp_username.unwrap_or_default().trim().to_string(),
        password: form.smtp_password.unwrap_or_default(),
        from: form.smtp_from.unwrap_or_default().trim().to_string(),
        tls: form.smtp_tls.unwrap_or_else(|| "starttls".into()),
    };
    let _ = crate::mail::save_settings(&state.db, &smtp).await;
    let time_format = form
        .time_format
        .unwrap_or_else(|| "YYYY-MM-DD HH:mm".into());
    let timezone = form.timezone.unwrap_or_else(|| "UTC".into());
    let tz = timezone.trim().to_string();
    let show_repo_link: i64 = if form.show_repo_link.as_deref() == Some("true") {
        1
    } else {
        0
    };
    let _ = sqlx::query(
        "UPDATE site_settings SET time_format=?1, timezone=?2, show_repo_link=?3 WHERE id=1",
    )
    .bind(time_format.trim())
    .bind(&tz)
    .bind(show_repo_link)
    .execute(&state.db)
    .await;
    let _ = crate::push::ensure_vapid(&state.db).await;
    match auth::verify_login(&state.db, username, &form.password).await {
        Ok(Some(user)) => match auth::create_session(&state.db, &user.author_id).await {
            Ok(token) => {
                let mut h = HeaderMap::new();
                h.insert(
                    header::SET_COOKIE,
                    auth::session_cookie(&token, state.config.cookie_secure)
                        .parse()
                        .unwrap(),
                );
                // Rotate CSRF token on authentication.
                h.append(
                    header::SET_COOKIE,
                    auth::csrf_cookie(&auth::generate_csrf_token(), state.config.cookie_secure)
                        .parse()
                        .unwrap(),
                );
                (h, Redirect::to("/author")).into_response()
            }
            Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        },
        _ => Redirect::to("/login").into_response(),
    }
}

#[derive(Deserialize)]
pub struct LogoutForm {
    pub csrf_token: String,
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<LogoutForm>,
) -> Response {
    if let Err(r) = auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    if let Some(token) = auth::cookie_value(&headers) {
        let _ = auth::delete_session(&state.db, &token).await;
    }
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::clear_session_cookie(state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    h.append(
        header::SET_COOKIE,
        auth::clear_csrf_cookie(state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (h, Redirect::to("/login")).into_response()
}

#[derive(Template)]
#[template(path = "forgot_password.html")]
struct ForgotTemplate {
    title: &'static str,
    error: String,
    message: String,
    csrf_token: String,
    show_repo_link: bool,
}

#[derive(Template)]
#[template(path = "reset_password.html")]
struct ResetTemplate {
    title: &'static str,
    error: String,
    token: String,
    csrf_token: String,
    show_repo_link: bool,
}

#[derive(Deserialize)]
pub struct ForgotForm {
    pub username: String,
    pub csrf_token: String,
}
#[derive(Deserialize)]
pub struct ResetForm {
    pub token: String,
    pub password: String,
    pub csrf_token: String,
}

pub async fn forgot_password_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    let show_repo_link = crate::routes::settings::show_repo_link(&state.db).await;
    (
        h,
        Html(
            ForgotTemplate {
                title: "Forgot password",
                error: String::new(),
                message: String::new(),
                csrf_token: csrf,
                show_repo_link,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

pub async fn forgot_password_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<ForgotForm>,
) -> Response {
    if let Err(r) = auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let per_user = state
        .check_rate_for(
            &headers,
            &format!("forgot:{}", form.username.trim().to_lowercase()),
            5,
            std::time::Duration::from_secs(15 * 60),
        )
        .await;
    let rate_check = if matches!(per_user, Ok(true)) {
        state
            .check_rate_for(
                &headers,
                "forgot_ip",
                20,
                std::time::Duration::from_secs(15 * 60),
            )
            .await
    } else {
        per_user
    };
    match rate_check {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many password reset requests. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    let msg = "If the account exists and SMTP is configured, a reset link was sent.".to_string();
    // lookup author
    let row = sqlx::query("SELECT id, email FROM author WHERE username=?1")
        .bind(form.username.trim())
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten();
    if let Some(row) = row {
        use sqlx::Row;
        let author_id: String = row.get("id");
        let email: String = row.get("email");
        let token = auth::generate_token();
        let now = time::OffsetDateTime::now_utc();
        let now_s = now
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
        let exp_s = (now + time::Duration::minutes(30))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
        // Prune expired reset tokens so the table stays bounded.
        let _ = sqlx::query("DELETE FROM password_reset_tokens WHERE expires_at < ?1")
            .bind(&now_s)
            .execute(&state.db)
            .await;
        let _ = sqlx::query("INSERT INTO password_reset_tokens (token, author_id, created_at, expires_at, used_at) VALUES (?1,?2,?3,?4,NULL)")
            .bind(&token).bind(&author_id).bind(&now_s).bind(&exp_s).execute(&state.db).await;
        let base =
            crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await;
        let body = format!(
            "A password reset was requested.\n\nReset link: {base}/reset-password?token={token}\n\nThis link expires in 30 minutes."
        );
        let _ = crate::mail::send_mail(
            &crate::mail::load_settings(&state.db)
                .await
                .unwrap_or(crate::mail::SmtpSettings {
                    host: String::new(),
                    port: 587,
                    username: String::new(),
                    password: String::new(),
                    from: String::new(),
                    tls: "starttls".into(),
                }),
            &email,
            "Password reset",
            &body,
        )
        .await;
    }
    (
        h,
        Html(
            ForgotTemplate {
                title: "Forgot password",
                error: String::new(),
                message: msg,
                csrf_token: csrf,
                show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

pub async fn reset_password_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let token = q.get("token").cloned().unwrap_or_default();
    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    let show_repo_link = crate::routes::settings::show_repo_link(&state.db).await;
    (
        h,
        Html(
            ResetTemplate {
                title: "Reset password",
                error: String::new(),
                token,
                csrf_token: csrf,
                show_repo_link,
            }
            .render()
            .unwrap_or_default(),
        ),
    )
        .into_response()
}

pub async fn reset_password_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<ResetForm>,
) -> Response {
    if let Err(r) = auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match state
        .check_rate_for(
            &headers,
            "reset_password",
            20,
            std::time::Duration::from_secs(15 * 60),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many password reset attempts. Try again later.",
            )
                .into_response();
        }
        Err(r) => return r,
    }

    fn invalid_token(h: HeaderMap, token: String, csrf: String, show_repo_link: bool) -> Response {
        (
            h,
            Html(
                ResetTemplate {
                    title: "Reset password",
                    error: "Invalid or expired token".into(),
                    token,
                    csrf_token: csrf,
                    show_repo_link,
                }
                .render()
                .unwrap_or_default(),
            ),
        )
            .into_response()
    }

    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    let show_repo_link = crate::routes::settings::show_repo_link(&state.db).await;
    if form.password.len() < 8 || form.password.len() > 1024 {
        return (
            h,
            Html(
                ResetTemplate {
                    title: "Reset password",
                    error: "Password min 8 chars".into(),
                    token: form.token,
                    csrf_token: csrf,
                    show_repo_link,
                }
                .render()
                .unwrap_or_default(),
            ),
        )
            .into_response();
    }

    let now = time::OffsetDateTime::now_utc();
    let now_s = now
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());

    // Cheap pre-check so bogus/expired tokens never trigger expensive Argon2 hashing.
    let precheck = sqlx::query(
        "SELECT author_id, expires_at, used_at FROM password_reset_tokens WHERE token=?1",
    )
    .bind(&form.token)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let Some(row) = precheck else {
        return invalid_token(h, form.token, csrf, show_repo_link);
    };
    use sqlx::Row;
    let author_id: String = row.get("author_id");
    let token_looks_valid = |used_at: &Option<String>, expires_at: &str| {
        used_at.is_none()
            && time::OffsetDateTime::parse(
                expires_at,
                &time::format_description::well_known::Rfc3339,
            )
            .map(|e| e >= now)
            .unwrap_or(false)
    };
    let used_at: Option<String> = row.get("used_at");
    let expires_at: String = row.get("expires_at");
    if !token_looks_valid(&used_at, &expires_at) {
        return invalid_token(h, form.token, csrf, show_repo_link);
    }

    // Hash password outside any write transaction to keep SQLite lock time minimal.
    let hash = match auth::hash_password_async(form.password.clone()).await {
        Ok(hp) => hp,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    };

    let mut tx = match state.db.begin().await {
        Ok(tx) => tx,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    // Authoritative atomic consume; concurrent replays fail on rows_affected() != 1.
    let recheck = sqlx::query(
        "SELECT expires_at FROM password_reset_tokens WHERE token=?1 AND used_at IS NULL",
    )
    .bind(&form.token)
    .fetch_optional(&mut *tx)
    .await
    .ok()
    .flatten();
    let Some(recheck_row) = recheck else {
        return invalid_token(h, form.token, csrf, show_repo_link);
    };
    let recheck_expires: String = recheck_row.get("expires_at");
    if !token_looks_valid(&None, &recheck_expires) {
        return invalid_token(h, form.token, csrf, show_repo_link);
    }

    // Atomically consume this token only if still unused; concurrent replays fail here.
    let consumed = sqlx::query(
        "UPDATE password_reset_tokens SET used_at=?1 WHERE token=?2 AND used_at IS NULL",
    )
    .bind(&now_s)
    .bind(&form.token)
    .execute(&mut *tx)
    .await;
    match consumed {
        Ok(res) if res.rows_affected() == 1 => {}
        _ => return invalid_token(h, form.token, csrf, show_repo_link),
    }

    let pw_ok = sqlx::query("UPDATE author SET password_hash=?1, updated_at=?2 WHERE id=?3")
        .bind(&hash)
        .bind(&now_s)
        .bind(&author_id)
        .execute(&mut *tx)
        .await
        .map(|r| r.rows_affected())
        .unwrap_or(0)
        == 1;
    if !pw_ok {
        return invalid_token(h, form.token, csrf, show_repo_link);
    }
    // Revoke all active sessions and every other outstanding reset token for this author.
    let cleanup_ok = sqlx::query("DELETE FROM author_sessions WHERE author_id=?1")
        .bind(&author_id)
        .execute(&mut *tx)
        .await
        .is_ok()
        && sqlx::query(
            "UPDATE password_reset_tokens SET used_at=?1 WHERE author_id=?2 AND used_at IS NULL",
        )
        .bind(&now_s)
        .bind(&author_id)
        .execute(&mut *tx)
        .await
        .is_ok();
    if !cleanup_ok || tx.commit().await.is_err() {
        return (StatusCode::INTERNAL_SERVER_ERROR, "reset failed").into_response();
    }

    // Clear any stale session cookie on the client as well.
    h.append(
        header::SET_COOKIE,
        auth::clear_session_cookie(state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (h, Redirect::to("/login")).into_response()
}
