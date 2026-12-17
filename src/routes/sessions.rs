use crate::live::AppState;
use crate::sessions::CreateSessionInput;
use crate::sessions_store;
use askama::Template;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

#[derive(Template)]
#[template(path = "session_new.html")]
struct NewSessionTemplate {
    title: &'static str,
}

pub async fn new_session_page() -> Response {
    Html(
        NewSessionTemplate {
            title: "New session",
        }
        .render()
        .unwrap_or_else(|_| "template error".into()),
    )
    .into_response()
}

#[derive(Debug, Deserialize)]
pub struct NewSessionForm {
    pub title: String,
    pub description: Option<String>,
    pub start_at: Option<String>,
    pub duration_minutes: Option<i64>,
    pub target_type: Option<String>,
    pub target_value: Option<i64>,
    pub end_mandatory: Option<String>,
    pub show_spectator_count: Option<String>,
    pub scheduled: Option<String>,
}

pub async fn create_session(
    State(state): State<AppState>,
    Form(form): Form<NewSessionForm>,
) -> Response {
    let target_type = match form.target_type.as_deref() {
        Some("") | None => None,
        Some("chars") => Some(crate::sessions::TargetType::Chars),
        Some("chars_no_spaces") => Some(crate::sessions::TargetType::CharsNoSpaces),
        Some("words") => Some(crate::sessions::TargetType::Words),
        _ => return (StatusCode::BAD_REQUEST, "invalid target_type").into_response(),
    };
    let input = CreateSessionInput {
        title: form.title,
        description: form.description,
        start_at: form.start_at,
        duration_minutes: form.duration_minutes,
        target_type,
        target_value: form.target_value,
        end_mandatory: Some(form.end_mandatory.as_deref() == Some("true")),
        show_spectator_count: Some(form.show_spectator_count.as_deref() == Some("true")),
        scheduled: Some(form.scheduled.as_deref() == Some("true")),
    };
    match sessions_store::create_session(&state.db, input).await {
        Ok(session) => Redirect::to(&format!("/author/sessions/{}", session.id)).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Template)]
#[template(path = "author_session.html")]
struct AuthorSessionTemplate {
    session_id: String,
    title: String,
    status: String,
    log_id: String,
    target_type: String,
    target_value: String,
    start_at: String,
    end_at: String,
    end_mandatory: String,
    show_spectator_count: String,
}

pub async fn author_session_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let session = match sessions_store::get_session(&state.db, &id).await {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let tpl = AuthorSessionTemplate {
        session_id: session.id,
        title: session.title,
        status: session.status.as_str().to_string(),
        log_id: session.log_id,
        target_type: session
            .target_type
            .map(|t| t.as_str().to_string())
            .unwrap_or_default(),
        target_value: session
            .target_value
            .map(|v| v.to_string())
            .unwrap_or_default(),
        start_at: session.start_at.unwrap_or_default(),
        end_at: session.end_at.unwrap_or_default(),
        end_mandatory: if session.end_mandatory {
            "true".into()
        } else {
            "false".into()
        },
        show_spectator_count: if session.show_spectator_count {
            "true".into()
        } else {
            "false".into()
        },
    };
    Html(tpl.render().unwrap_or_else(|_| "template error".into())).into_response()
}

pub async fn start_session(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sessions_store::start_session(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/sessions/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn end_session(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sessions_store::end_session(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/sessions/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn waiting_session(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sessions_store::open_waiting(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/sessions/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn session_api(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sessions_store::get_session(&state.db, &id).await {
        Ok(Some(s)) => axum::Json(s).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
