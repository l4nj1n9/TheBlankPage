use crate::live::AppState;
use axum::Form;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct SubscribeForm {
    pub email: String,
    pub csrf_token: String,
    pub performance_id: Option<String>,
}

pub async fn subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<SubscribeForm>,
) -> Response {
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let email = form.email.trim().to_lowercase();
    if email.is_empty() || !email.contains('@') || email.len() > 254 {
        return (StatusCode::BAD_REQUEST, "invalid email").into_response();
    }
    let kind = if form.performance_id.as_deref().unwrap_or("").is_empty() {
        "all"
    } else {
        "performance"
    };
    let perf_id = form.performance_id.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    });
    // Do not allow subscribing to a private or unknown performance.
    if let Some(pid) = &perf_id {
        let visible = match crate::performance_store::get_performance(&state.db, pid).await {
            Ok(Some(p)) => crate::performance_store::is_public_performance(&p),
            _ => false,
        };
        if !visible {
            return (StatusCode::NOT_FOUND, "not found").into_response();
        }
    }
    match state
        .check_rate_for(
            &headers,
            &format!("subscribe:{}", email),
            3,
            std::time::Duration::from_secs(15 * 60),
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
    let id = uuid::Uuid::new_v4().to_string();
    let token = crate::auth::generate_token();
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    let res = sqlx::query(
        "INSERT INTO subscriptions (id, email, kind, performance_id, created_at, confirmed, unsubscribed_at, unsubscribe_token) VALUES (?1, ?2, ?3, ?4, ?5, 0, NULL, ?6)"
    )
    .bind(&id).bind(&email).bind(kind).bind(&perf_id).bind(&now).bind(&token)
    .execute(&state.db)
    .await;
    if let Err(e) = res {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    // Double opt-in: send confirmation email if SMTP configured.
    let body = format!(
        "Please confirm your subscription to The Blank Page.\n\nConfirm: /subscribe/confirm?token={token}\n\nIf you did not request this, ignore this email."
    );
    if let Ok(settings) = crate::mail::load_settings(&state.db).await {
        let _ = crate::mail::send_mail(&settings, &email, "Confirm your subscription", &body).await;
    }
    Redirect::to("/?subscribed=1").into_response()
}

#[derive(Deserialize)]
pub struct TokenQuery {
    pub token: String,
}

pub async fn confirm(State(state): State<AppState>, Query(q): Query<TokenQuery>) -> Response {
    let _ = sqlx::query("UPDATE subscriptions SET confirmed=1 WHERE unsubscribe_token=?1 AND unsubscribed_at IS NULL")
        .bind(&q.token)
        .execute(&state.db)
        .await;
    (StatusCode::OK, "Subscription confirmed.").into_response()
}

pub async fn unsubscribe(State(state): State<AppState>, Query(q): Query<TokenQuery>) -> Response {
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    let _ = sqlx::query("UPDATE subscriptions SET unsubscribed_at=?1 WHERE unsubscribe_token=?2")
        .bind(now)
        .bind(q.token)
        .execute(&state.db)
        .await;
    (StatusCode::OK, "Unsubscribed.").into_response()
}

#[derive(Deserialize)]
pub struct PushSubscribeForm {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
}

pub async fn push_subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::Json(form): axum::Json<PushSubscribeForm>,
) -> Response {
    let endpoint = form.endpoint.trim();
    let p256dh = form.p256dh.trim();
    let auth = form.auth.trim();
    if endpoint.is_empty()
        || endpoint.len() > 2048
        || p256dh.is_empty()
        || p256dh.len() > 256
        || auth.is_empty()
        || auth.len() > 256
    {
        return (StatusCode::BAD_REQUEST, "invalid subscription").into_response();
    }
    match state
        .check_rate_for(
            &headers,
            &format!("push:{}", endpoint),
            10,
            std::time::Duration::from_secs(15 * 60),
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
    let id = uuid::Uuid::new_v4().to_string();
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    let _ = sqlx::query(
        "INSERT INTO push_subscriptions (id, endpoint, p256dh, auth, created_at, unsubscribed_at) VALUES (?1,?2,?3,?4,?5,NULL)
         ON CONFLICT(endpoint) DO UPDATE SET p256dh=excluded.p256dh, auth=excluded.auth, unsubscribed_at=NULL"
    ).bind(id).bind(endpoint).bind(p256dh).bind(auth).bind(now)
    .execute(&state.db).await;
    (StatusCode::OK, "ok").into_response()
}

pub async fn vapid_public_key(State(state): State<AppState>) -> Response {
    match crate::push::ensure_vapid(&state.db).await {
        Ok(v) if !v.public.is_empty() => {
            axum::Json(serde_json::json!({"publicKey": v.public})).into_response()
        }
        Ok(_) => (StatusCode::NOT_FOUND, "vapid not configured").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
}
