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
}

#[derive(Template)]
#[template(path = "setup.html")]
struct SetupTemplate {
    title: &'static str,
    error: String,
    csrf_token: String,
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
        auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    (
        h,
        Html(
            LoginTemplate {
                title: "Login",
                error: String::new(),
                csrf_token: csrf,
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
    match auth::verify_login(&state.db, form.username.trim(), &form.password).await {
        Ok(Some(user)) => match auth::create_session(&state.db, &user.author_id).await {
            Ok(token) => {
                let mut h = HeaderMap::new();
                h.insert(
                    header::SET_COOKIE,
                    auth::session_cookie(&token).parse().unwrap(),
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
                auth::csrf_cookie(&csrf).parse().unwrap(),
            );
            (
                h,
                Html(
                    LoginTemplate {
                        title: "Login",
                        error: "Invalid credentials".into(),
                        csrf_token: csrf,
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
        Ok(true) => return Redirect::to("/login").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Ok(false) => {}
    }
    let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
    let mut h = HeaderMap::new();
    h.insert(
        header::SET_COOKIE,
        auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    (
        h,
        Html(
            SetupTemplate {
                title: "Setup",
                error: String::new(),
                csrf_token: csrf,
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
}

pub async fn setup_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SetupForm>,
) -> Response {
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
    if username.is_empty() || form.password.len() < 8 || email.is_empty() || public_name.is_empty()
    {
        let csrf = auth::csrf_from_cookie(&headers).unwrap_or_else(auth::generate_csrf_token);
        let mut h = HeaderMap::new();
        h.insert(
            header::SET_COOKIE,
            auth::csrf_cookie(&csrf).parse().unwrap(),
        );
        return (
            h,
            Html(
                SetupTemplate {
                    title: "Setup",
                    error: "All fields required; password min 8 chars".into(),
                    csrf_token: csrf,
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
    match auth::verify_login(&state.db, username, &form.password).await {
        Ok(Some(user)) => match auth::create_session(&state.db, &user.author_id).await {
            Ok(token) => {
                let mut h = HeaderMap::new();
                h.insert(
                    header::SET_COOKIE,
                    auth::session_cookie(&token).parse().unwrap(),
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
        auth::clear_session_cookie().parse().unwrap(),
    );
    h.append(
        header::SET_COOKIE,
        auth::clear_csrf_cookie().parse().unwrap(),
    );
    (h, Redirect::to("/login")).into_response()
}
