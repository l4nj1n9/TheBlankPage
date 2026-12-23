use crate::events;
use crate::live::AppState;
use crate::performance::{CreatePerformanceInput, TargetKind};
use crate::performance_store;
use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

#[derive(Template)]
#[template(path = "performance_new.html")]
struct NewPerformanceTemplate {
    title: &'static str,
    texts: Vec<TextOption>,
    selected_text_id: String,
    suggested_title: String,
    csrf_token: String,
    show_repo_link: bool,
}

struct TextOption {
    id: String,
    label: String,
    selected: bool,
}

#[derive(Debug, Deserialize)]
pub struct NewPerformanceQuery {
    pub text_id: Option<String>,
}

pub async fn new_performance_page(
    State(state): State<AppState>,
    Query(query): Query<NewPerformanceQuery>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);

    // Text picker (E2): allow linking to an existing text, or auto-create.
    let selected_text_id = query.text_id.unwrap_or_default();
    let mut suggested_title = String::new();
    let mut texts = Vec::new();
    if let Ok(works) = crate::editorial_store::list_works(&state.db, false).await {
        for w in works {
            if let Ok(ts) =
                crate::editorial_store::list_texts_for_work(&state.db, &w.id, false).await
            {
                for t in ts {
                    let selected = t.id == selected_text_id;
                    if selected {
                        suggested_title = t.title.clone();
                    }
                    texts.push(TextOption {
                        selected,
                        id: t.id,
                        label: format!("{} / {}", w.title, t.title),
                    });
                }
            }
        }
    }

    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    (
        h,
        Html(
            NewPerformanceTemplate {
                title: "New performance",
                texts,
                selected_text_id,
                suggested_title,
                csrf_token: csrf,
                show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
            }
            .render()
            .unwrap_or_else(|_| "template error".into()),
        ),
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
pub struct NewPerformanceForm {
    pub title: String,
    pub description: Option<String>,
    pub text_id: Option<String>,
    pub planned_start_at: Option<String>,
    pub planned_start_date: Option<String>,
    pub planned_start_time: Option<String>,
    pub planned_duration_minutes: Option<String>,
    pub target_kind: Option<String>,
    pub target_value: Option<String>,
    pub end_at_scheduled_time: Option<String>,
    pub start_at_time: Option<String>,
    pub show_spectator_count: Option<String>,
    pub published: Option<String>,
    pub visibility: Option<String>,
    pub scheduled: Option<String>,
    pub start_now: Option<String>,
    pub csrf_token: String,
}

pub async fn create_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Form(form): Form<NewPerformanceForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let target_kind = match empty_to_none(form.target_kind).as_deref() {
        None => None,
        Some("words") => Some(TargetKind::Words),
        Some("characters") | Some("chars") | Some("chars_no_spaces") => {
            Some(TargetKind::Characters)
        }
        Some(_) => return (StatusCode::BAD_REQUEST, "invalid target_kind").into_response(),
    };
    let planned_duration_minutes =
        match parse_optional_i64("planned_duration_minutes", form.planned_duration_minutes) {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
        };
    let target_value = match parse_optional_i64("target_value", form.target_value) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let start_now = false; // "Start now" removed from UI; keep field parsing harmless.
    let mut planned_start_at = empty_to_none(form.planned_start_at);
    let planned_date = empty_to_none(form.planned_start_date);
    let planned_time = empty_to_none(form.planned_start_time);
    if planned_start_at.is_none() {
        if let Some(t) = planned_time.clone() {
            let d = planned_date
                .clone()
                .unwrap_or_else(|| time::OffsetDateTime::now_utc().date().to_string());
            planned_start_at = Some(format!("{d}T{t}"));
        } else if let Some(d) = planned_date.clone() {
            // date only: default to 00:00
            planned_start_at = Some(format!("{d}T00:00"));
        }
    }
    // datetime-local comes as YYYY-MM-DDTHH:MM; normalize to RFC3339 (UTC assumed for now).
    if let Some(ref v) = planned_start_at {
        if v.len() == 16 && v.chars().nth(10) == Some('T') {
            planned_start_at = Some(format!("{v}:00Z"));
        } else if v.len() == 19 && v.chars().nth(10) == Some('T') {
            planned_start_at = Some(format!("{v}Z"));
        }
    }
    let scheduled = if start_now {
        false
    } else {
        planned_start_at.is_some()
    };
    let perf_visibility = match form.visibility.as_deref() {
        Some("public") => crate::editorial::Visibility::Public,
        _ => crate::editorial::Visibility::Private,
    };
    let description = empty_to_none(form.description);
    // E2: performance concerns exactly one text. Link to selected text, or auto-create work+text.
    let selected_text_id = empty_to_none(form.text_id);
    let linked_text_id = if let Some(tid) = selected_text_id {
        match crate::editorial_store::get_text(&state.db, &tid).await {
            Ok(Some(t)) => {
                if t.deleted_at.is_some() {
                    return (StatusCode::BAD_REQUEST, "selected text is deleted").into_response();
                }
                t.id
            }
            Ok(None) => {
                return (StatusCode::BAD_REQUEST, "selected text not found").into_response();
            }
            Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        }
    } else {
        let (_work, text) = match crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            form.title.trim(),
            description.as_deref().unwrap_or(""),
            perf_visibility,
        )
        .await
        {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        };
        text.id
    };
    let input = CreatePerformanceInput {
        title: form.title,
        description,
        planned_start_at,
        planned_duration_minutes,
        target_kind,
        target_value,
        end_at_scheduled_time: Some(form.end_at_scheduled_time.as_deref() == Some("true")),
        start_at_time: Some(form.start_at_time.as_deref() == Some("true")),
        show_spectator_count: Some(form.show_spectator_count.as_deref() == Some("true")),
        published: Some(form.published.as_deref() == Some("true")),
        visibility: Some(perf_visibility),
        scheduled: Some(scheduled),
        text_id: Some(linked_text_id),
    };
    match performance_store::create_performance(&state.db, input).await {
        Ok(perf) => {
            if start_now {
                match performance_store::start_performance(&state.db, &perf.id).await {
                    Ok(started) => {
                        return Redirect::to(&format!("/author/performances/{}", started.id))
                            .into_response();
                    }
                    Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
                }
            }
            if perf.published && perf.status.as_str() == "scheduled" {
                let when = perf.planned_start_at.clone().unwrap_or_default();
                let body = format!(
                    "A performance is scheduled/published: {}\nWhen: {}\n\nView: /performances/{}",
                    perf.title, when, perf.id
                );
                crate::mail::spawn_notify_subscribers(
                    state.db.clone(),
                    "New performance".into(),
                    body.clone(),
                );
                crate::push::spawn_notify_push(state.db.clone(), "New performance".into(), body);
            }
            if perf.status.as_str() == "scheduled" || perf.status.as_str() == "draft" {
                return Redirect::to("/author/performances/upcoming").into_response();
            }
            Redirect::to(&format!("/author/performances/{}", perf.id)).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Template)]
#[template(path = "author_performance.html")]
struct AuthorPerformanceTemplate {
    performance_id: String,
    title: String,
    status: String,
    published: String,
    performance_visibility: String,
    log_id: String,
    text_id: String,
    text_title: String,
    target_kind: String,
    target_value: String,
    planned_start_at: String,
    end_at_scheduled_time: String,
    show_spectator_count: String,
    parent_deleted: bool,
    is_public: bool,
    csrf_token: String,
}

pub async fn author_performance_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let (text_id, text_title) = if let Some(tid) = perf.text_id.as_deref() {
        match crate::editorial_store::get_text(&state.db, tid).await {
            Ok(Some(t)) => (t.id, t.title),
            _ => (tid.to_string(), tid.to_string()),
        }
    } else {
        (String::new(), String::new())
    };
    let is_public = crate::performance_store::is_public_performance(&perf);
    let tpl = AuthorPerformanceTemplate {
        performance_id: perf.id,
        title: perf.title,
        status: perf.status.as_str().to_string(),
        published: if perf.published {
            "yes".into()
        } else {
            "no".into()
        },
        performance_visibility: perf.visibility.clone(),
        log_id: perf.log_id,
        text_id,
        text_title,
        target_kind: perf
            .target_kind
            .map(|t| t.as_str().to_string())
            .unwrap_or_default(),
        target_value: perf.target_value.map(|v| v.to_string()).unwrap_or_default(),
        planned_start_at: perf.planned_start_at.unwrap_or_default(),
        end_at_scheduled_time: if perf.end_at_scheduled_time {
            "true".into()
        } else {
            "false".into()
        },
        show_spectator_count: if perf.show_spectator_count {
            "true".into()
        } else {
            "false".into()
        },
        parent_deleted: perf.deleted_by_parent_id.is_some(),
        is_public,
        csrf_token: crate::auth::csrf_from_cookie(&headers)
            .unwrap_or_else(crate::auth::generate_csrf_token),
    };
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&tpl.csrf_token.clone())
            .parse()
            .unwrap(),
    );
    (
        h,
        Html(tpl.render().unwrap_or_else(|_| "template error".into())),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct ActionForm {
    pub csrf_token: String,
}

pub async fn start_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::start_performance(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/performances/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn end_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::end_performance(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/performances/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn publish_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::set_published(&state.db, &id, true).await {
        Ok(_) => Redirect::to(&format!("/author/performances/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn unpublish_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::set_published(&state.db, &id, false).await {
        Ok(_) => Redirect::to(&format!("/author/performances/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Deserialize)]
pub struct CancelForm {
    pub csrf_token: String,
    pub cancel_message: Option<String>,
}

pub async fn cancel_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CancelForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let msg = form.cancel_message.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    });
    match performance_store::cancel_performance(&state.db, &id, msg.clone()).await {
        Ok(perf) => {
            if perf.published {
                let body = format!(
                    "Performance cancelled: {}\n{}\n\nView: /performances/{}",
                    perf.title,
                    msg.clone().unwrap_or_default(),
                    perf.id
                );
                crate::mail::spawn_notify_subscribers(
                    state.db.clone(),
                    "Performance cancelled".into(),
                    body.clone(),
                );
                crate::push::spawn_notify_push(
                    state.db.clone(),
                    "Performance cancelled".into(),
                    body,
                );
            }
            Redirect::to(&format!("/author/performances/{id}")).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn trash_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::trash_performance(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/performances/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn restore_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::restore_performance(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/performances/{id}")).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

pub async fn purge_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ActionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match performance_store::purge_performance(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn can_view_api_performance(
    state: &AppState,
    perf: &crate::performance::Performance,
    headers: &HeaderMap,
) -> bool {
    let token = crate::auth::cookie_value(headers);
    performance_store::can_view_performance(&state.db, perf, token.as_deref())
        .await
        .unwrap_or(false)
}

pub async fn performance_api(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !can_view_api_performance(&state, &perf, &headers).await {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    axum::Json(perf).into_response()
}

#[derive(Deserialize)]
pub struct EventsQuery {
    pub from_seq: Option<i64>,
}

pub async fn performance_events_api(
    State(state): State<AppState>,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<EventsQuery>,
    headers: HeaderMap,
) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !can_view_api_performance(&state, &perf, &headers).await {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let events = if let Some(from) = q.from_seq {
        crate::events::store::read_events_from(&state.db, &perf.log_id, from).await
    } else {
        crate::events::store::read_events(&state.db, &perf.log_id).await
    };
    match events {
        Ok(ev) => axum::Json(ev).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub async fn performance_snapshot_api(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !can_view_api_performance(&state, &perf, &headers).await {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match crate::events::store::latest_snapshot(&state.db, &perf.log_id).await {
        Ok(Some((seq, text))) => {
            axum::Json(serde_json::json!({"log_id": perf.log_id, "seq": seq, "text": text}))
                .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "no snapshot").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn resolve_viewable_log(
    state: &AppState,
    log_id: &str,
    headers: &HeaderMap,
) -> Option<crate::performance::Performance> {
    let perf = performance_store::get_performance_by_log_id(&state.db, log_id)
        .await
        .ok()
        .flatten()?;
    if can_view_api_performance(state, &perf, headers).await {
        Some(perf)
    } else {
        None
    }
}

pub async fn log_events_api(
    State(state): State<AppState>,
    Path(log_id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<EventsQuery>,
    headers: HeaderMap,
) -> Response {
    if resolve_viewable_log(&state, &log_id, &headers)
        .await
        .is_none()
    {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let events = if let Some(from) = q.from_seq {
        crate::events::store::read_events_from(&state.db, &log_id, from).await
    } else {
        crate::events::store::read_events(&state.db, &log_id).await
    };
    match events {
        Ok(ev) => axum::Json(ev).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub async fn log_snapshot_api(
    State(state): State<AppState>,
    Path(log_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if resolve_viewable_log(&state, &log_id, &headers)
        .await
        .is_none()
    {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match crate::events::store::latest_snapshot(&state.db, &log_id).await {
        Ok(Some((seq, text))) => {
            axum::Json(serde_json::json!({"log_id": log_id, "seq": seq, "text": text}))
                .into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "no snapshot").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub struct PerformanceListItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub start_at: String,
    pub log_id: String,
    pub published: String,
}

#[derive(Template)]
#[template(path = "performances.html")]
struct PerformancesTemplate {
    title: &'static str,
    performances: Vec<PerformanceListItem>,
    show_repo_link: bool,
}

pub async fn performances_page(State(state): State<AppState>) -> Response {
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let items = perfs
        .into_iter()
        .filter(performance_store::is_public_performance)
        .map(|p| PerformanceListItem {
            id: p.id,
            title: p.title,
            status: p.status.as_str().to_string(),
            start_at: p.planned_start_at.unwrap_or_default(),
            log_id: p.log_id,
            published: if p.published {
                "yes".into()
            } else {
                "no".into()
            },
        })
        .collect();
    Html(
        PerformancesTemplate {
            title: "Performances",
            performances: items,
            show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        }
        .render()
        .unwrap_or_else(|_| "template error".into()),
    )
    .into_response()
}

#[derive(Template)]
#[template(path = "author_performances.html")]
struct AuthorPerformancesTemplate {
    title: &'static str,
    performances: Vec<PerformanceListItem>,
    show_repo_link: bool,
}

pub async fn author_performances_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let items = perfs
        .into_iter()
        .map(|p| PerformanceListItem {
            id: p.id,
            title: p.title,
            status: p.status.as_str().to_string(),
            start_at: p.planned_start_at.unwrap_or_default(),
            log_id: p.log_id,
            published: if p.published {
                "yes".into()
            } else {
                "no".into()
            },
        })
        .collect();
    Html(
        AuthorPerformancesTemplate {
            title: "Author performances",
            performances: items,
            show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        }
        .render()
        .unwrap_or_else(|_| "template error".into()),
    )
    .into_response()
}

#[derive(Template)]
#[template(path = "performance.html")]
struct PerformanceTemplate {
    title: &'static str,
    performance_id: String,
    performance_title: String,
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
    cancel_message: String,
    linked_text_id: String,
    linked_text_title: String,
    show_repo_link: bool,
}

pub async fn performance_page(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !performance_store::is_public_performance(&perf) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let target = match (perf.target_kind, perf.target_value) {
        (Some(k), Some(v)) => format!("{} {}", v, k.as_str()),
        _ => "None".to_string(),
    };
    let spectators = if perf.show_spectator_count {
        "live count on author/replay".to_string()
    } else {
        "hidden".to_string()
    };
    let stored: Option<String> =
        sqlx::query_scalar("SELECT final_text FROM performances WHERE id = ?1")
            .bind(&perf.id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let text = if let Some(t) = stored {
        t
    } else {
        let evs = events::store::read_events(&state.db, &perf.log_id)
            .await
            .unwrap_or_default();
        events::state::replay(&evs)
            .map(|s| s.text)
            .unwrap_or_default()
    };
    let words = text.split_whitespace().count();
    let chars = text.chars().count();
    let event_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM event_log_events WHERE log_id = ?1")
            .bind(&perf.log_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0i64);
    let duration = match (&perf.actual_started_at, &perf.actual_ended_at) {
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
    let end_at = match (&perf.planned_start_at, perf.planned_duration_seconds) {
        (Some(s), Some(dur)) => {
            time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
                .ok()
                .map(|dt| {
                    (dt + time::Duration::seconds(dur))
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default()
                })
                .unwrap_or_default()
        }
        _ => "".to_string(),
    };
    let (linked_text_id, linked_text_title) = if let Some(tid) = perf.text_id.as_ref() {
        match crate::editorial_store::get_public_text_with_current_revision(&state.db, tid).await {
            Ok(Some((t, _))) => (t.id, t.title),
            _ => (String::new(), String::new()),
        }
    } else {
        (String::new(), String::new())
    };

    let tpl = PerformanceTemplate {
        title: "Performance",
        performance_id: perf.id.clone(),
        performance_title: perf.title,
        description: perf.description,
        status: perf.status.as_str().to_string(),
        start_at: perf.planned_start_at.unwrap_or_default(),
        end_at,
        log_id: perf.log_id,
        target,
        spectators,
        word_count: words.to_string(),
        char_count: chars.to_string(),
        duration,
        event_count: event_count.to_string(),
        cancel_message: perf.cancel_message.unwrap_or_default(),
        linked_text_id,
        linked_text_title,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    Html(tpl.render().unwrap_or_else(|_| "template error".into())).into_response()
}

#[derive(Template)]
#[template(path = "performance_text.html")]
struct PerformanceTextTemplate {
    title: &'static str,
    performance_id: String,
    performance_title: String,
    log_id: String,
    text: String,
    show_repo_link: bool,
}

pub async fn performance_text_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !performance_store::is_public_performance(&perf) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let stored: Option<String> =
        sqlx::query_scalar("SELECT final_text FROM performances WHERE id = ?1")
            .bind(&perf.id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let text = if let Some(t) = stored {
        t
    } else {
        let evs = match events::store::read_events(&state.db, &perf.log_id).await {
            Ok(e) => e,
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        };
        match events::state::replay(&evs) {
            Ok(s) => s.text,
            Err(_) => events::state::replay_best_effort(&evs).text,
        }
    };
    let tpl = PerformanceTextTemplate {
        title: "Final text",
        performance_id: perf.id,
        performance_title: perf.title,
        log_id: perf.log_id,
        text,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    Html(tpl.render().unwrap_or_else(|_| "template error".into())).into_response()
}

pub struct AuthorPerfListItem {
    pub id: String,
    pub title: String,
    pub text_title: String,
    pub date: String,
    pub time: String,
    pub status: String,
    pub planned_start_at: String,
}

#[derive(Template)]
#[template(path = "author_performances_list.html")]
struct AuthorPerfListTemplate {
    title: &'static str,
    page_title: &'static str,
    performances: Vec<AuthorPerfListItem>,
    csrf_token: String,
    show_repo_link: bool,
}

fn split_dt(s: &Option<String>) -> (String, String) {
    let Some(v) = s.clone() else {
        return (String::new(), String::new());
    };
    if let Some((d, t)) = v.split_once('T') {
        let t = t.trim_end_matches('Z').chars().take(5).collect::<String>();
        return (d.to_string(), t);
    }
    (v, String::new())
}

pub async fn author_upcoming_performances_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut items: Vec<AuthorPerfListItem> = Vec::new();
    for p in perfs
        .into_iter()
        .filter(|p| matches!(p.status.as_str(), "draft" | "scheduled" | "active"))
    {
        let planned_start_at = p.planned_start_at.clone().unwrap_or_default();
        let (date, time) = split_dt(&p.planned_start_at);
        let text_title = if let Some(tid) = p.text_id.as_deref() {
            crate::editorial_store::get_text(&state.db, tid)
                .await
                .ok()
                .flatten()
                .map(|t| t.title)
                .unwrap_or_default()
        } else {
            String::new()
        };
        items.push(AuthorPerfListItem {
            id: p.id,
            title: p.title,
            text_title,
            date,
            time,
            status: p.status.as_str().to_string(),
            planned_start_at,
        });
    }
    items.sort_by(|a, b| a.date.cmp(&b.date).then(a.time.cmp(&b.time)));
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    (
        h,
        Html(
            AuthorPerfListTemplate {
                title: "Upcoming performances",
                page_title: "Upcoming performances",
                performances: items,
                csrf_token: csrf,
                show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
            }
            .render()
            .unwrap_or_else(|_| "template error".into()),
        ),
    )
        .into_response()
}

pub async fn author_past_performances_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut items: Vec<AuthorPerfListItem> = Vec::new();
    for p in perfs
        .into_iter()
        .filter(|p| matches!(p.status.as_str(), "completed" | "cancelled" | "trashed"))
    {
        let planned_start_at = p.planned_start_at.clone().unwrap_or_default();
        let (date, time) = split_dt(&p.actual_ended_at.clone().or(p.planned_start_at.clone()));
        let text_title = if let Some(tid) = p.text_id.as_deref() {
            crate::editorial_store::get_text(&state.db, tid)
                .await
                .ok()
                .flatten()
                .map(|t| t.title)
                .unwrap_or_default()
        } else {
            String::new()
        };
        items.push(AuthorPerfListItem {
            id: p.id,
            title: p.title,
            text_title,
            date,
            time,
            status: p.status.as_str().to_string(),
            planned_start_at,
        });
    }
    items.sort_by(|a, b| b.date.cmp(&a.date).then(b.time.cmp(&a.time)));
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
    );
    (
        h,
        Html(
            AuthorPerfListTemplate {
                title: "Past performances",
                page_title: "Past performances",
                performances: items,
                csrf_token: csrf,
                show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
            }
            .render()
            .unwrap_or_else(|_| "template error".into()),
        ),
    )
        .into_response()
}
