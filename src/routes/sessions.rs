use crate::events;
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

fn empty_to_none(v: Option<String>) -> Option<String> {
    v.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    })
}

fn parse_optional_i64(name: &str, v: Option<String>) -> Result<Option<i64>, String> {
    match empty_to_none(v) {
        None => Ok(None),
        Some(s) => s
            .parse::<i64>()
            .map(Some)
            .map_err(|_| format!("{name} must be a number")),
    }
}

#[derive(Debug, Deserialize)]
pub struct NewSessionForm {
    pub title: String,
    pub description: Option<String>,
    pub start_at: Option<String>,
    pub duration_minutes: Option<String>,
    pub target_type: Option<String>,
    pub target_value: Option<String>,
    pub end_mandatory: Option<String>,
    pub show_spectator_count: Option<String>,
    pub scheduled: Option<String>,
    pub published: Option<String>,
}

pub async fn create_session(
    State(state): State<AppState>,
    Form(form): Form<NewSessionForm>,
) -> Response {
    let target_type = match empty_to_none(form.target_type).as_deref() {
        None => None,
        Some("chars") => Some(crate::sessions::TargetType::Chars),
        Some("chars_no_spaces") => Some(crate::sessions::TargetType::CharsNoSpaces),
        Some("words") => Some(crate::sessions::TargetType::Words),
        Some(_) => return (StatusCode::BAD_REQUEST, "invalid target_type").into_response(),
    };
    let duration_minutes = match parse_optional_i64("duration_minutes", form.duration_minutes) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let target_value = match parse_optional_i64("target_value", form.target_value) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let input = CreateSessionInput {
        title: form.title,
        description: empty_to_none(form.description),
        start_at: empty_to_none(form.start_at),
        duration_minutes,
        target_type,
        target_value,
        end_mandatory: Some(form.end_mandatory.as_deref() == Some("true")),
        show_spectator_count: Some(form.show_spectator_count.as_deref() == Some("true")),
        scheduled: Some(form.scheduled.as_deref() == Some("true")),
        published: Some(form.published.as_deref() == Some("true")),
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
    published: String,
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
        published: if session.published {
            "yes".into()
        } else {
            "no".into()
        },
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

pub async fn publish_session(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sessions_store::set_published(&state.db, &id, true).await {
        Ok(_) => Redirect::to(&format!("/author/sessions/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn unpublish_session(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match sessions_store::set_published(&state.db, &id, false).await {
        Ok(_) => Redirect::to(&format!("/author/sessions/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub struct SessionListItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub start_at: String,
    pub log_id: String,
    pub published: String,
}

#[derive(Template)]
#[template(path = "sessions.html")]
struct SessionsTemplate {
    title: &'static str,
    sessions: Vec<SessionListItem>,
}

pub async fn sessions_page(State(state): State<AppState>) -> Response {
    let sessions = match sessions_store::list_sessions(&state.db).await {
        Ok(s) => s,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let items = sessions
        .into_iter()
        .filter(|s| s.published)
        .map(|s| SessionListItem {
            id: s.id,
            title: s.title,
            status: s.status.as_str().to_string(),
            start_at: s.start_at.unwrap_or_default(),
            log_id: s.log_id,
            published: if s.published {
                "yes".into()
            } else {
                "no".into()
            },
        })
        .collect();
    Html(
        SessionsTemplate {
            title: "Sessions",
            sessions: items,
        }
        .render()
        .unwrap_or_else(|_| "template error".into()),
    )
    .into_response()
}

#[derive(Template)]
#[template(path = "session.html")]
struct SessionTemplate {
    title: &'static str,
    session_id: String,
    session_title: String,
    description: String,
    status: String,
    start_at: String,
    end_at: String,
    log_id: String,
    target: String,
    spectators: String,
    word_count: String,
    char_count: String,
    duration: String,
    event_count: String,
}

pub async fn session_page(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let session = match sessions_store::get_session(&state.db, &id).await {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !session.published {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let target = match (session.target_type, session.target_value) {
        (Some(t), Some(v)) => format!("{} {}", v, t.as_str()),
        _ => "None".to_string(),
    };
    let spectators = if session.show_spectator_count {
        // real-time count is WS-only for now; show visibility setting
        "live count on author/replay".to_string()
    } else {
        "hidden".to_string()
    };
    let text = {
        let stored: Option<String> =
            sqlx::query_scalar("SELECT final_text FROM sessions WHERE id = ?1")
                .bind(&session.id)
                .fetch_optional(&state.db)
                .await
                .ok()
                .flatten();
        if let Some(t) = stored {
            t
        } else {
            let evs = events::store::read_events(&state.db, &session.log_id)
                .await
                .unwrap_or_default();
            events::state::replay(&evs)
                .map(|s| s.text)
                .unwrap_or_default()
        }
    };
    let words = text.split_whitespace().count();
    let chars = text.chars().count();
    let event_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM event_log_events WHERE log_id = ?1")
            .bind(&session.log_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0i64);
    let duration = match (&session.actual_started_at, &session.actual_ended_at) {
        (Some(s), Some(e)) => match (
            time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339),
            time::OffsetDateTime::parse(e, &time::format_description::well_known::Rfc3339),
        ) {
            (Ok(a), Ok(b)) => {
                let d = b - a;
                format!("{} min {} s", d.whole_minutes(), d.whole_seconds() % 60)
            }
            _ => "".to_string(),
        },
        _ => "".to_string(),
    };
    let tpl = SessionTemplate {
        title: "Session",
        session_id: session.id.clone(),
        session_title: session.title,
        description: session.description,
        status: session.status.as_str().to_string(),
        start_at: session.start_at.unwrap_or_default(),
        end_at: session.end_at.unwrap_or_default(),
        log_id: session.log_id,
        target,
        spectators,
        word_count: words.to_string(),
        char_count: chars.to_string(),
        duration,
        event_count: event_count.to_string(),
    };
    Html(tpl.render().unwrap_or_else(|_| "template error".into())).into_response()
}

#[derive(Template)]
#[template(path = "session_text.html")]
struct SessionTextTemplate {
    title: &'static str,
    session_id: String,
    session_title: String,
    log_id: String,
    text: String,
}

pub async fn session_text_page(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let session = match sessions_store::get_session(&state.db, &id).await {
        Ok(Some(s)) => s,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !session.published {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let stored: Option<String> =
        sqlx::query_scalar("SELECT final_text FROM sessions WHERE id = ?1")
            .bind(&session.id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let text = if let Some(t) = stored {
        t
    } else {
        let evs = match events::store::read_events(&state.db, &session.log_id).await {
            Ok(e) => e,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };
        match events::state::replay(&evs) {
            Ok(s) => s.text,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        }
    };
    let tpl = SessionTextTemplate {
        title: "Final text",
        session_id: session.id,
        session_title: session.title,
        log_id: session.log_id,
        text,
    };
    Html(tpl.render().unwrap_or_else(|_| "template error".into())).into_response()
}

#[derive(Template)]
#[template(path = "author_sessions.html")]
struct AuthorSessionsTemplate {
    title: &'static str,
    sessions: Vec<SessionListItem>,
}

pub async fn author_sessions_page(State(state): State<AppState>) -> Response {
    let sessions = match sessions_store::list_sessions(&state.db).await {
        Ok(s) => s,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let items = sessions
        .into_iter()
        .map(|s| SessionListItem {
            id: s.id,
            title: s.title,
            status: s.status.as_str().to_string(),
            start_at: s.start_at.unwrap_or_default(),
            log_id: s.log_id,
            published: if s.published {
                "yes".into()
            } else {
                "no".into()
            },
        })
        .collect();
    Html(
        AuthorSessionsTemplate {
            title: "Author sessions",
            sessions: items,
        }
        .render()
        .unwrap_or_else(|_| "template error".into()),
    )
    .into_response()
}
