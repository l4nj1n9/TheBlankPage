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
    match res {
        Ok(_) => Redirect::to("/?subscribed=1").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
pub struct UnsubQuery {
    pub token: String,
}

pub async fn unsubscribe(State(state): State<AppState>, Query(q): Query<UnsubQuery>) -> Response {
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
