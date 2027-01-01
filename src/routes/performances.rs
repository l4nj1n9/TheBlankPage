use crate::events;
use crate::live::AppState;
use crate::performance::{CreatePerformanceInput, TargetKind};
use crate::performance_store;
use askama::Template;
use axum::Form;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

#[derive(Template)]
#[template(path = "performance_new.html")]
struct NewPerformanceTemplate {
    title: &'static str,
    texts: Vec<TextOption>,
    suggested_title: String,
    csrf_token: String,
    show_repo_link: bool,
    timezone_name: String,
}

struct TextOption {
    id: String,
    label: String,
    selected: bool,
}

#[derive(Debug, Default, Deserialize)]
pub struct NewPerformanceQuery {
    pub text_id: Option<String>,
}

pub async fn new_performance_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<NewPerformanceQuery>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);

    // Text picker (E2): allow linking to an existing text, or auto-create.
    // Only non-deleted texts from non-deleted works are selectable; preselect
    // `?text_id=` only when it resolves to one of them.
    let requested_text_id = q.text_id.unwrap_or_default();
    let mut suggested_title = String::new();
    let mut texts = Vec::new();
    if let Ok(works) = crate::editorial_store::list_works(&state.db, false).await {
        for w in works {
            if let Ok(ts) =
                crate::editorial_store::list_texts_for_work(&state.db, &w.id, false).await
            {
                for t in ts {
                    let selected = !requested_text_id.is_empty() && t.id == requested_text_id;
                    if selected {
                        suggested_title = t.title.clone();
                    }
                    texts.push(TextOption {
                        id: t.id,
                        label: format!("{} / {}", w.title, t.title),
                        selected,
                    });
                }
            }
        }
    }

    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        Html(
            NewPerformanceTemplate {
                title: "New performance",
                texts,
                suggested_title,
                csrf_token: csrf,
                show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
                timezone_name: crate::tz::load_site_timezone(&state.db).await.name.clone(),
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
    pub planned_start_local: Option<String>,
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
    let site_tz = crate::tz::load_site_timezone(&state.db).await;
    let planned_local = empty_to_none(form.planned_start_local);
    let mut planned_start_at = empty_to_none(form.planned_start_at);
    let planned_date = empty_to_none(form.planned_start_date);
    let planned_time = empty_to_none(form.planned_start_time);

    // Preferred input: wall-clock `datetime-local` interpreted in the configured site timezone.
    if let Some(local) = planned_local {
        match crate::tz::parse_local_to_utc_rfc3339(&local, &site_tz) {
            Some(utc_iso) => planned_start_at = Some(utc_iso),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    "invalid planned_start_local (expected YYYY-MM-DDTHH:MM)",
                )
                    .into_response();
            }
        }
    }

    if planned_start_at.is_none() {
        if let Some(t) = planned_time.clone() {
            let d = planned_date.clone().unwrap_or_else(|| {
                time::OffsetDateTime::now_utc()
                    .to_offset(time::UtcOffset::UTC)
                    .date()
                    .to_string()
            });
            planned_start_at = Some(format!("{d}T{t}"));
        } else if let Some(d) = planned_date.clone() {
            // date only: default to 00:00 in site timezone
            planned_start_at = Some(format!("{d}T00:00"));
        }
    }

    // Normalize `planned_start_at`:
    // - RFC3339 with explicit offset/Z -> validate and convert to UTC;
    // - bare local `YYYY-MM-DDTHH:MM[:SS]` (no offset) -> interpret in site timezone.
    if let Some(ref v) = planned_start_at {
        if let Ok(dt) =
            time::OffsetDateTime::parse(v, &time::format_description::well_known::Rfc3339)
        {
            let utc = dt.to_offset(time::UtcOffset::UTC);
            planned_start_at = utc
                .format(&time::format_description::well_known::Rfc3339)
                .ok();
            if planned_start_at.is_none() {
                return (StatusCode::BAD_REQUEST, "invalid planned_start_at").into_response();
            }
        } else if let Some(utc_iso) = crate::tz::parse_local_to_utc_rfc3339(v, &site_tz) {
            planned_start_at = Some(utc_iso);
        } else {
            return (StatusCode::BAD_REQUEST, "invalid planned_start_at").into_response();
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
                        crate::live::broadcast_latest_lifecycle_event(
                            &state.db,
                            &state.hub,
                            &started.log_id,
                            crate::events::EventKind::EditorStart,
                        )
                        .await;
                        notify_live_start(&state, &headers, &started).await;
                        return Redirect::to(&format!("/author/performances/{}", started.id))
                            .into_response();
                    }
                    Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
                }
            }
            if perf.published && perf.status.as_str() == "scheduled" {
                let base =
                    crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers)
                        .await;
                let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
                let when = perf
                    .planned_start_at
                    .as_deref()
                    .map(|s| crate::datetime::format_display_tz(s, &time_format, &tz))
                    .unwrap_or_else(|| "to be announced".into());
                let body = format!(
                    "A performance is scheduled/published: {}\nWhen: {}\n\nView: {}/performances/{}",
                    perf.title, when, base, perf.id
                );
                crate::mail::spawn_notify_subscribers(
                    state.db.clone(),
                    format!("New performance: {}", perf.title),
                    body.clone(),
                    base.clone(),
                    Some(perf.id.clone()),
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

/// Immersive live authoring page (v1 §§10–14): draft, scheduled and active sessions.
#[derive(Template)]
#[template(path = "author_performance.html")]
struct AuthorPerformanceTemplate {
    performance_id: String,
    title: String,
    status: String,
    log_id: String,
    target_kind: String,
    target_value: String,
    planned_start_at: String,
    planned_duration_seconds: String,
    end_at_scheduled_time: bool,
    show_spectator_count: bool,
    actual_started_at: String,
    server_now_ms: i64,
    csrf_token: String,
}

/// Management page for non-live sessions (completed, cancelled, trashed).
#[derive(Template)]
#[template(path = "author_manage.html")]
struct AuthorManageTemplate {
    title: String,
    show_repo_link: bool,
    performance_id: String,
    status: String,
    log_id: String,
    text_id: String,
    target_kind: String,
    target_label: String,
    planned_start_at: String,
    actual_started_at: String,
    actual_ended_at: String,
    trashed_at: String,
    visibility: String,
    published: bool,
    final_text_published: bool,
    replay_public: bool,
    parent_trashed: bool,
    cancel_message: String,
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
    let csrf_token =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf_token, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );

    let status_str = perf.status.as_str().to_string();
    let target_kind = perf
        .target_kind
        .map(|t| t.as_str().to_string())
        .unwrap_or_default();
    let target_value_str = perf.target_value.map(|v| v.to_string()).unwrap_or_default();

    match perf.status {
        crate::performance::PerformanceStatus::Draft
        | crate::performance::PerformanceStatus::Scheduled
        | crate::performance::PerformanceStatus::Active => {
            let server_now_ms =
                (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
            let tpl = AuthorPerformanceTemplate {
                performance_id: perf.id,
                title: perf.title,
                status: status_str,
                log_id: perf.log_id,
                target_kind,
                target_value: target_value_str,
                planned_start_at: perf.planned_start_at.unwrap_or_default(),
                planned_duration_seconds: perf
                    .planned_duration_seconds
                    .map(|d| d.to_string())
                    .unwrap_or_default(),
                end_at_scheduled_time: perf.end_at_scheduled_time,
                show_spectator_count: perf.show_spectator_count,
                actual_started_at: perf.actual_started_at.unwrap_or_default(),
                server_now_ms,
                csrf_token,
            };
            match tpl.render() {
                Ok(html) => (h, Html(html)).into_response(),
                Err(e) => {
                    tracing::error!(%e, "author_performance template render error");
                    (StatusCode::INTERNAL_SERVER_ERROR, "template error").into_response()
                }
            }
        }
        _ => {
            let target_label = if target_kind.is_empty() || target_value_str.is_empty() {
                "None".to_string()
            } else if target_kind == "words" {
                format!("{target_value_str} words")
            } else {
                format!("{target_value_str} characters (no spaces)")
            };
            let show_repo_link = crate::routes::settings::show_repo_link(&state.db).await;
            let tpl = AuthorManageTemplate {
                title: perf.title,
                show_repo_link,
                performance_id: perf.id,
                status: status_str,
                log_id: perf.log_id,
                text_id: perf.text_id.unwrap_or_default(),
                target_kind,
                target_label,
                planned_start_at: perf.planned_start_at.unwrap_or_default(),
                actual_started_at: perf.actual_started_at.unwrap_or_default(),
                actual_ended_at: perf.actual_ended_at.unwrap_or_default(),
                trashed_at: perf.trashed_at.unwrap_or_default(),
                visibility: perf.visibility,
                published: perf.published,
                final_text_published: perf.final_text_published,
                replay_public: perf.replay_public,
                parent_trashed: perf.trashed_by_parent_id.is_some(),
                cancel_message: perf.cancel_message.unwrap_or_default(),
                csrf_token,
            };
            match tpl.render() {
                Ok(html) => (h, Html(html)).into_response(),
                Err(e) => {
                    tracing::error!(%e, "author_manage template render error");
                    (StatusCode::INTERNAL_SERVER_ERROR, "template error").into_response()
                }
            }
        }
    }
}

/// Browser fetch calls from the live screen request JSON so they can transition
/// in place without a full page reload; regular form posts keep 303 redirects.
fn wants_json(headers: &HeaderMap) -> bool {
    let accept_json = headers
        .get(axum::http::header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("application/json"))
        .unwrap_or(false);
    let fetch_header = headers
        .get("x-requested-with")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("fetch"))
        .unwrap_or(false);
    accept_json || fetch_header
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
        Ok(started) => {
            crate::live::broadcast_latest_lifecycle_event(
                &state.db,
                &state.hub,
                &started.log_id,
                crate::events::EventKind::EditorStart,
            )
            .await;
            notify_live_start(&state, &headers, &started).await;
            if wants_json(&headers) {
                axum::Json(serde_json::json!({
                    "id": &started.id,
                    "status": started.status.as_str(),
                    "log_id": &started.log_id,
                    "actual_started_at": &started.actual_started_at,
                    "planned_start_at": &started.planned_start_at,
                    "planned_duration_seconds": &started.planned_duration_seconds,
                }))
                .into_response()
            } else {
                Redirect::to(&format!("/author/performances/{id}")).into_response()
            }
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

/// Notify confirmed subscribers and push subscribers when a public performance
/// transitions into `active`. Called only after a successful state transition,
/// so retries or duplicate requests never re-send the announcement.
pub(crate) async fn notify_live_start(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    perf: &crate::performance::Performance,
) {
    if !performance_store::is_public_performance(perf) {
        return;
    }
    let base = crate::base_url::resolve_public_base_url(&state.db, &state.config, headers).await;
    notify_live_start_with_base(&state.db, perf, &base).await;
}

/// Background-safe variant of `notify_live_start` for server-side `start_at_time` starts
/// where no HTTP request headers exist. Uses `PUBLIC_BASE_URL` / `site_settings` / bind addr.
pub async fn notify_live_start_background(
    pool: &sqlx::SqlitePool,
    config: &crate::config::Config,
    perf: &crate::performance::Performance,
) {
    if !performance_store::is_public_performance(perf) {
        return;
    }
    let base = crate::base_url::resolve_public_base_url_background(pool, config).await;
    notify_live_start_with_base(pool, perf, &base).await;
}

async fn notify_live_start_with_base(
    pool: &sqlx::SqlitePool,
    perf: &crate::performance::Performance,
    base: &str,
) {
    let body = format!(
        "Live now: {}\n\nWatch live: {}/performances/{}",
        perf.title, base, perf.id
    );
    crate::mail::spawn_notify_subscribers(
        pool.to_owned(),
        format!("Live now: {}", perf.title),
        body.clone(),
        base.to_string(),
        Some(perf.id.clone()),
    );
    crate::push::spawn_notify_push(pool.to_owned(), "Performance is live".into(), body);
}

/// Notify the author (email where SMTP is configured + author-only push where VAPID and an
/// author push subscription exist) that an auto-start or automatic window-opening failed.
/// Deduplicated atomically via `claim_auto_start_alert` so multiple tabs/ticks never spam.
pub async fn notify_author_auto_start_failure(
    pool: &sqlx::SqlitePool,
    config: &crate::config::Config,
    perf_id: &str,
    title: &str,
    reason: &str,
    popup_blocked: bool,
) {
    match performance_store::claim_auto_start_alert(pool, perf_id).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            tracing::error!(%e, performance_id = perf_id, "failed to claim auto-start alert");
            return;
        }
    }
    let base = crate::base_url::resolve_public_base_url_background(pool, config).await;
    let session_url = format!("{base}/author/performances/{perf_id}");
    let (subject, body) = if popup_blocked {
        (
            format!("Automatic window opening blocked: {title}"),
            format!(
                "Your browser blocked the automatic opening of the live performance window for \"{title}\" at the scheduled time.\n\
                 The session itself is started and recorded by the server independently of popups.\n\
                 Open or enter the live session manually: {session_url}\n\n\
                 To avoid this next time, allow popups for this site in your browser settings and run the popup test again."
            ),
        )
    } else {
        (
            format!("Scheduled auto-start failed: {title}"),
            format!(
                "The scheduled performance \"{title}\" could not be started automatically at its planned time.\n\
                 Reason: {reason}\n\n\
                 Start or manage it manually here: {session_url}\n\
                 Manage upcoming performances: {base}/author/performances/upcoming"
            ),
        )
    };

    let smtp_ready = crate::mail::load_settings(pool)
        .await
        .map(|s| s.is_configured())
        .unwrap_or(false);
    if smtp_ready {
        let email: Option<String> = sqlx::query_scalar("SELECT email FROM author LIMIT 1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
        if let Some(to) = email.filter(|e| !e.trim().is_empty()) {
            if let Err(e) = crate::mail::enqueue_mail(pool, &to, &subject, &body, None).await {
                tracing::error!(%e, "failed to enqueue author auto-start failure email");
            } else {
                crate::mail::trigger_mail_drain(pool.clone());
            }
        }
    }
    crate::push::spawn_notify_author_push(pool.to_owned(), subject, body);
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
        Ok(ended) => {
            crate::live::broadcast_latest_lifecycle_event(
                &state.db,
                &state.hub,
                &ended.log_id,
                crate::events::EventKind::EditorEnd,
            )
            .await;
            if wants_json(&headers) {
                axum::Json(serde_json::json!({
                    "id": &ended.id,
                    "status": ended.status.as_str(),
                    "log_id": &ended.log_id,
                    "actual_started_at": &ended.actual_started_at,
                    "actual_ended_at": &ended.actual_ended_at,
                    "final_text": &ended.final_text,
                }))
                .into_response()
            } else {
                Redirect::to(&format!("/author/performances/{id}")).into_response()
            }
        }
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
                let base =
                    crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers)
                        .await;
                let body = format!(
                    "Performance cancelled: {}\n{}\n\nView: {}/performances/{}",
                    perf.title,
                    msg.clone().unwrap_or_default(),
                    base,
                    perf.id
                );
                crate::mail::spawn_notify_subscribers(
                    state.db.clone(),
                    format!("Performance cancelled: {}", perf.title),
                    body.clone(),
                    base,
                    Some(perf.id.clone()),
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

#[derive(Deserialize)]
pub struct TrashForm {
    pub csrf_token: String,
    pub confirm_informed: Option<String>,
}

pub async fn trash_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<TrashForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    // v1 §9.3: before moving a scheduled performance to the trash, warn the author
    // that people may already have been informed and require explicit confirmation.
    // Enforced server-side so bypassing the UI checkbox cannot skip the warning.
    match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => {
            if p.status == crate::performance::PerformanceStatus::Scheduled
                && !form_flag_true(form.confirm_informed.as_deref())
            {
                return (
                    StatusCode::BAD_REQUEST,
                    "This performance is scheduled: people may already have been informed. Explicit confirmation (confirm_informed=true) is required to move it to the trash.",
                )
                    .into_response();
            }
        }
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
    match performance_store::trash_performance(&state.db, &id).await {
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

fn form_flag_true(v: Option<&str>) -> bool {
    matches!(
        v.map(str::trim),
        Some("true") | Some("1") | Some("on") | Some("yes")
    )
}

fn safe_local_redirect(target: Option<String>, default_to: &str) -> String {
    match target.map(|s| s.trim().to_string()) {
        Some(t)
            if t.starts_with('/')
                && !t.starts_with("//")
                && !t.contains('\\')
                && !t.chars().any(|c| c.is_control()) =>
        {
            t
        }
        _ => default_to.to_string(),
    }
}

#[derive(Debug, Deserialize)]
pub struct StartAtTimeForm {
    pub csrf_token: String,
    pub enabled: Option<String>,
    pub redirect_to: Option<String>,
}

/// Toggle the persistent `start_at_time` property (spec v1 §8.2) from the hero or edit page.
pub async fn set_start_at_time(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<StartAtTimeForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let enabled = form_flag_true(form.enabled.as_deref());
    match performance_store::set_start_at_time(&state.db, &id, enabled).await {
        Ok(_) => {
            let default = format!("/author/performances/{id}/edit");
            Redirect::to(&safe_local_redirect(form.redirect_to, &default)).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct VisibilityToggleForm {
    pub csrf_token: String,
    pub enabled: Option<String>,
    pub redirect_to: Option<String>,
}

/// Toggle independent public final-text visibility on a completed performance (v1 §9.4).
pub async fn set_final_text_visibility(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<VisibilityToggleForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let enabled = form_flag_true(form.enabled.as_deref());
    match performance_store::set_final_text_published(&state.db, &id, enabled).await {
        Ok(_) => {
            let default = format!("/author/performances/{id}");
            Redirect::to(&safe_local_redirect(form.redirect_to, &default)).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

/// Toggle independent public replay access on a completed performance (v1 §9.4).
pub async fn set_replay_visibility(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<VisibilityToggleForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let enabled = form_flag_true(form.enabled.as_deref());
    match performance_store::set_replay_public(&state.db, &id, enabled).await {
        Ok(_) => {
            let default = format!("/author/performances/{id}");
            Redirect::to(&safe_local_redirect(form.redirect_to, &default)).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct AutoOpenFailedForm {
    pub csrf_token: String,
}

/// Client-side report that the browser blocked automatic opening of the live window at
/// the scheduled time (spec v1 §8.2: "the author is notified by push and email where
/// configured"). Deduplicated and restricted to the author's own notification channels.
pub async fn report_auto_open_failed(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<AutoOpenFailedForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match state
        .check_rate_for(
            &headers,
            &format!("auto-open-failed:{id}"),
            10,
            std::time::Duration::from_secs(600),
        )
        .await
    {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "Too many automatic-opening reports.",
            )
                .into_response();
        }
        Err(r) => return r,
    }
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !perf.start_at_time
        || !matches!(
            perf.status,
            crate::performance::PerformanceStatus::Scheduled
                | crate::performance::PerformanceStatus::Draft
                | crate::performance::PerformanceStatus::Active
        )
    {
        return (StatusCode::OK, "ignored").into_response();
    }
    notify_author_auto_start_failure(
        &state.db,
        &state.config,
        &perf.id,
        &perf.title,
        "browser blocked automatic window opening",
        true,
    )
    .await;
    (StatusCode::OK, "ok").into_response()
}

#[derive(Template)]
#[template(path = "author_upcoming_hero.html")]
struct UpcomingHeroTemplate {
    has_hero: bool,
    performance_id: String,
    title: String,
    status: String,
    planned_start_at: String,
    planned_start_display: String,
    timezone_label: String,
    planned_ms: i64,
    server_now_ms: i64,
    start_at_time: bool,
    start_due: bool,
    lead_minutes: i64,
    csrf_token: String,
}

/// HTML fragment for the upcoming-performance hero (spec v1 §8.1), loaded on author pages.
pub async fn upcoming_hero(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let lead_row: Option<i64> =
        sqlx::query_scalar("SELECT upcoming_hero_lead_minutes FROM site_settings WHERE id=1")
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    let lead_minutes = lead_row.unwrap_or(15).clamp(0, 1440);
    let modifier = format!("+{lead_minutes} minutes");
    let perf_id: Option<String> = sqlx::query_scalar(
        "SELECT id FROM performances WHERE status='scheduled' AND trashed_at IS NULL \
         AND planned_start_at IS NOT NULL AND julianday(planned_start_at) <= julianday('now', ?1) \
         ORDER BY julianday(planned_start_at) ASC, rowid ASC LIMIT 1",
    )
    .bind(&modifier)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    let now = time::OffsetDateTime::now_utc();
    let server_now_ms = (now.unix_timestamp_nanos() / 1_000_000) as i64;
    let tz = crate::tz::load_site_timezone(&state.db).await;
    let (time_format, _) = crate::datetime::load_display_prefs(&state.db).await;
    let tpl = match perf_id {
        Some(pid) => match performance_store::get_performance(&state.db, &pid).await {
            Ok(Some(perf)) => {
                let planned = perf.planned_start_at.clone().unwrap_or_default();
                let parsed = time::OffsetDateTime::parse(
                    &planned,
                    &time::format_description::well_known::Rfc3339,
                )
                .ok();
                let planned_ms = parsed
                    .map(|dt| (dt.unix_timestamp_nanos() / 1_000_000) as i64)
                    .unwrap_or(0);
                let start_due = parsed.map(|dt| now >= dt).unwrap_or(false);
                UpcomingHeroTemplate {
                    has_hero: true,
                    performance_id: perf.id,
                    title: perf.title,
                    status: perf.status.as_str().to_string(),
                    planned_start_display: crate::datetime::format_display_tz(
                        &planned,
                        &time_format,
                        &tz,
                    ),
                    planned_start_at: planned,
                    timezone_label: tz.name.clone(),
                    planned_ms,
                    server_now_ms,
                    start_at_time: perf.start_at_time,
                    start_due,
                    lead_minutes,
                    csrf_token: csrf.clone(),
                }
            }
            _ => empty_hero(lead_minutes, server_now_ms, &tz.name, csrf.clone()),
        },
        None => empty_hero(lead_minutes, server_now_ms, &tz.name, csrf.clone()),
    };

    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    h.insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    (h, Html(tpl.render().unwrap_or_else(|_| String::new()))).into_response()
}

fn empty_hero(
    lead_minutes: i64,
    server_now_ms: i64,
    tz_label: &str,
    csrf: String,
) -> UpcomingHeroTemplate {
    UpcomingHeroTemplate {
        has_hero: false,
        performance_id: String::new(),
        title: String::new(),
        status: String::new(),
        planned_start_at: String::new(),
        planned_start_display: String::new(),
        timezone_label: tz_label.to_string(),
        planned_ms: 0,
        server_now_ms,
        start_at_time: false,
        start_due: false,
        lead_minutes,
        csrf_token: csrf,
    }
}

#[derive(Template)]
#[template(path = "performance_edit.html")]
struct PerformanceEditTemplate {
    performance_id: String,
    title: String,
    description: String,
    status: String,
    planned_start_local: String,
    planned_duration_minutes: String,
    target_kind: String,
    target_value: String,
    visibility: String,
    start_at_time: bool,
    end_at_scheduled_time: bool,
    show_spectator_count: bool,
    edit_block_reason: String,
    timezone_name: String,
    csrf_token: String,
    show_repo_link: bool,
    saved: bool,
    error: String,
}

fn parse_edit_target_kind(v: Option<String>) -> Result<Option<TargetKind>, String> {
    match empty_to_none(v).as_deref() {
        None => Ok(None),
        Some("words") => Ok(Some(TargetKind::Words)),
        Some("characters") | Some("chars") | Some("chars_no_spaces") => {
            Ok(Some(TargetKind::Characters))
        }
        Some(_) => Err("invalid target_kind".to_string()),
    }
}

pub async fn edit_performance_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) if p.status != crate::performance::PerformanceStatus::Trashed => p,
        Ok(_) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let tz = crate::tz::load_site_timezone(&state.db).await;
    let block_reason = performance_store::edit_block_reason(&perf, time::OffsetDateTime::now_utc());
    let tpl = PerformanceEditTemplate {
        performance_id: perf.id.clone(),
        title: perf.title.clone(),
        description: perf.description.clone(),
        status: perf.status.as_str().to_string(),
        planned_start_local: perf
            .planned_start_at
            .as_deref()
            .map(|s| crate::tz::to_local_input_value(s, &tz))
            .unwrap_or_default(),
        planned_duration_minutes: perf
            .planned_duration_seconds
            .map(|s| (s / 60).to_string())
            .unwrap_or_default(),
        target_kind: perf
            .target_kind
            .map(|t| t.as_str().to_string())
            .unwrap_or_default(),
        target_value: perf.target_value.map(|v| v.to_string()).unwrap_or_default(),
        visibility: if perf.published || perf.visibility == "public" {
            "public".to_string()
        } else {
            "private".to_string()
        },
        start_at_time: perf.start_at_time,
        end_at_scheduled_time: perf.end_at_scheduled_time,
        show_spectator_count: perf.show_spectator_count,
        edit_block_reason: block_reason.unwrap_or_default(),
        timezone_name: tz.name.clone(),
        csrf_token: csrf.clone(),
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        saved: q.get("saved").map(|v| v == "1").unwrap_or(false),
        error: q.get("err").map(|s| s.as_str()).unwrap_or("").to_string(),
    };
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        Html(tpl.render().unwrap_or_else(|_| "template error".into())),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct EditPerformanceForm {
    pub csrf_token: String,
    pub title: String,
    pub description: Option<String>,
    pub planned_start_local: Option<String>,
    pub planned_duration_minutes: Option<String>,
    pub target_kind: Option<String>,
    pub target_value: Option<String>,
    pub visibility: Option<String>,
    pub start_at_time: Option<String>,
    pub end_at_scheduled_time: Option<String>,
    pub show_spectator_count: Option<String>,
    pub notify_subscribers: Option<String>,
}

pub async fn update_performance(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<EditPerformanceForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let site_tz = crate::tz::load_site_timezone(&state.db).await;
    let planned_start_at = match empty_to_none(form.planned_start_local) {
        None => None,
        Some(local) => match crate::tz::parse_local_to_utc_rfc3339(&local, &site_tz) {
            Some(utc) => Some(utc),
            None => {
                return (StatusCode::BAD_REQUEST, "invalid planned_start_local").into_response();
            }
        },
    };
    let planned_duration_minutes =
        match parse_optional_i64("planned_duration_minutes", form.planned_duration_minutes) {
            Ok(v) => v,
            Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
        };
    let target_kind = match parse_edit_target_kind(form.target_kind) {
        Ok(k) => k,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let target_value = match parse_optional_i64("target_value", form.target_value) {
        Ok(v) => v,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let is_public = form.visibility.as_deref() == Some("public");
    let input = performance_store::UpdatePerformanceInput {
        title: form.title,
        description: form.description.unwrap_or_default(),
        planned_start_at,
        planned_duration_minutes,
        target_kind,
        target_value,
        start_at_time: form_flag_true(form.start_at_time.as_deref()),
        end_at_scheduled_time: form_flag_true(form.end_at_scheduled_time.as_deref()),
        show_spectator_count: form_flag_true(form.show_spectator_count.as_deref()),
        published: is_public,
        visibility_public: is_public,
    };
    match performance_store::update_scheduled_performance(&state.db, &id, input).await {
        Ok(updated) => {
            if form_flag_true(form.notify_subscribers.as_deref())
                && is_public
                && updated.status == crate::performance::PerformanceStatus::Scheduled
            {
                let base =
                    crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers)
                        .await;
                let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
                let when = updated
                    .planned_start_at
                    .as_deref()
                    .map(|s| crate::datetime::format_display_tz(s, &time_format, &tz))
                    .unwrap_or_else(|| "to be announced".into());
                let body = format!(
                    "A scheduled performance was updated: {}\nWhen: {}\n\nView: {}/performances/{}",
                    updated.title, when, base, updated.id
                );
                crate::mail::spawn_notify_subscribers(
                    state.db.clone(),
                    format!("Performance updated: {}", updated.title),
                    body.clone(),
                    base,
                    Some(updated.id.clone()),
                );
                crate::push::spawn_notify_push(
                    state.db.clone(),
                    format!("Performance updated: {}", updated.title),
                    body,
                );
            }
            Redirect::to(&format!("/author/performances/{id}/edit?saved=1")).into_response()
        }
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

pub(crate) async fn is_author_request(state: &AppState, headers: &HeaderMap) -> bool {
    crate::auth::check_auth(state, headers).await.is_ok()
}

/// Viewer may read the event log / snapshots / replay page / spectator WS (v1 §9.4).
/// `GET /api/performances/{id}/metrics` (v1 §8.3, §9.4, §18).
/// Returns time-series samples and aggregate visitor counters. Spectator count
/// fields are omitted for non-authors when `show_spectator_count` is false.
/// Non-authors on completed performances need final text or replay visibility.
pub async fn performance_metrics(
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
    let is_author = is_author_request(&state, &headers).await;
    if !is_author
        && perf.status == crate::performance::PerformanceStatus::Completed
        && !(can_view_replay_request(&state, &perf, &headers).await
            || can_view_text_request(&state, &perf, &headers).await)
    {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }

    let summary = match crate::perf_metrics::load_metrics(&state.db, &perf.id).await {
        Ok(s) => s,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let include_spectators = is_author || perf.show_spectator_count;

    #[derive(serde::Serialize)]
    struct SampleOut {
        t_ms: i64,
        sampled_at: String,
        word_count: i64,
        character_count: i64,
        character_count_without_whitespace: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        concurrent_spectators: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unique_spectators: Option<i64>,
    }
    #[derive(serde::Serialize)]
    struct TotalsOut {
        #[serde(skip_serializing_if = "Option::is_none")]
        peak_concurrent: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unique_live: Option<i64>,
        readers: i64,
        replay_viewers: i64,
    }
    #[derive(serde::Serialize)]
    struct MetricsOut {
        performance_id: String,
        status: String,
        sec_definition: &'static str,
        samples: Vec<SampleOut>,
        totals: TotalsOut,
    }

    let body = MetricsOut {
        performance_id: perf.id.clone(),
        status: perf.status.as_str().to_string(),
        sec_definition: "SEC counts rendered text excluding Markdown delimiters; characters are Unicode code points including line breaks; character_count includes whitespace and character_count_without_whitespace excludes all Unicode whitespace.",
        samples: summary
            .samples
            .into_iter()
            .map(|s| SampleOut {
                t_ms: s.t_ms,
                sampled_at: s.sampled_at,
                word_count: s.word_count,
                character_count: s.character_count,
                character_count_without_whitespace: s.character_count_without_whitespace,
                concurrent_spectators: include_spectators.then_some(s.concurrent_spectators),
                unique_spectators: include_spectators.then_some(s.unique_spectators),
            })
            .collect(),
        totals: TotalsOut {
            peak_concurrent: include_spectators.then_some(summary.peak_concurrent),
            unique_live: include_spectators.then_some(summary.unique_live),
            readers: summary.readers,
            replay_viewers: summary.replay_viewers,
        },
    };
    axum::Json(body).into_response()
}

pub(crate) async fn can_view_replay_request(
    state: &AppState,
    perf: &crate::performance::Performance,
    headers: &HeaderMap,
) -> bool {
    let token = crate::auth::cookie_value(headers);
    performance_store::can_view_performance_replay(&state.db, perf, token.as_deref())
        .await
        .unwrap_or(false)
}

/// Viewer may read the final/current text page (v1 §9.4).
async fn can_view_text_request(
    state: &AppState,
    perf: &crate::performance::Performance,
    headers: &HeaderMap,
) -> bool {
    let token = crate::auth::cookie_value(headers);
    performance_store::can_view_performance_text(&state.db, perf, token.as_deref())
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
    let mut perf = perf;
    if perf.status == crate::performance::PerformanceStatus::Completed
        && !perf.final_text_published
        && !is_author_request(&state, &headers).await
    {
        // Never leak unpublished final text through the JSON representation (v1 §9.4).
        perf.final_text = None;
    }
    axum::Json(perf).into_response()
}

/// Lightweight status endpoint for waiting-room / live status polling.
pub async fn performance_status_api(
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
    axum::Json(serde_json::json!({
        "id": perf.id,
        "status": perf.status.as_str(),
        "planned_start_at": perf.planned_start_at,
        "planned_duration_seconds": perf.planned_duration_seconds,
        "actual_started_at": perf.actual_started_at,
        "actual_ended_at": perf.actual_ended_at,
        "end_at_scheduled_time": perf.end_at_scheduled_time,
        "show_spectator_count": perf.show_spectator_count,
        "target_kind": perf.target_kind,
        "target_value": perf.target_value,
        "log_id": perf.log_id,
    }))
    .into_response()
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
    if !can_view_replay_request(&state, &perf, &headers).await {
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
    if !can_view_replay_request(&state, &perf, &headers).await {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let snap_t_ms = crate::events::store::latest_snapshot_t_ms(&state.db, &perf.log_id)
        .await
        .ok()
        .flatten();
    match crate::events::store::latest_snapshot_with_state(&state.db, &perf.log_id).await {
        Ok(Some((seq, text, cursor, selection))) => axum::Json(serde_json::json!({
            "log_id": perf.log_id,
            "seq": seq,
            "t_ms": snap_t_ms,
            "schema_version": 2,
            "text": text,
            "cursor": cursor,
            "selection": selection,
        }))
        .into_response(),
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
    if can_view_replay_request(state, &perf, headers).await {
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
    let snap_t_ms = crate::events::store::latest_snapshot_t_ms(&state.db, &log_id)
        .await
        .ok()
        .flatten();
    match crate::events::store::latest_snapshot_with_state(&state.db, &log_id).await {
        Ok(Some((seq, text, cursor, selection))) => axum::Json(serde_json::json!({
            "log_id": log_id,
            "seq": seq,
            "t_ms": snap_t_ms,
            "schema_version": 2,
            "text": text,
            "cursor": cursor,
            "selection": selection,
        }))
        .into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "no snapshot").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

pub struct PerformanceListItem {
    pub id: String,
    pub title: String,
    pub status: String,
    pub start_at: String,
    pub start_at_display: String,
    pub can_replay: bool,
    pub log_id: String,
    pub published: String,
}

#[derive(Template)]
#[template(path = "performances.html")]
struct PerformancesTemplate {
    title: &'static str,
    is_author: bool,
    performances: Vec<PerformanceListItem>,
    show_repo_link: bool,
}

fn public_perf_rank(p: &crate::performance::Performance) -> u8 {
    match p.status {
        crate::performance::PerformanceStatus::Active => 0,
        crate::performance::PerformanceStatus::Scheduled => 1,
        crate::performance::PerformanceStatus::Completed => 2,
        _ => 3,
    }
}

pub async fn performances_page(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    let is_author = crate::auth::check_auth(&state, &headers).await.is_ok();
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut public_perfs: Vec<_> = perfs
        .into_iter()
        .filter(performance_store::is_public_performance)
        .collect();
    // Live first, then upcoming scheduled (soonest first), then recent completed/cancelled.
    public_perfs.sort_by(|a, b| {
        public_perf_rank(a).cmp(&public_perf_rank(b)).then_with(|| {
            if a.status == crate::performance::PerformanceStatus::Scheduled {
                a.planned_start_at.cmp(&b.planned_start_at)
            } else {
                b.actual_ended_at
                    .as_deref()
                    .or(b.planned_start_at.as_deref())
                    .cmp(
                        &a.actual_ended_at
                            .as_deref()
                            .or(a.planned_start_at.as_deref()),
                    )
            }
        })
    });
    let items = public_perfs
        .into_iter()
        .map(|p| {
            let status = p.status.as_str().to_string();
            let start_at = p.planned_start_at.unwrap_or_default();
            let start_at_display = if start_at.is_empty() {
                String::new()
            } else {
                crate::datetime::format_display_tz(&start_at, &time_format, &tz)
            };
            let can_replay =
                status == "active" || (status == "completed" && (p.replay_public || is_author));
            PerformanceListItem {
                id: p.id,
                title: p.title,
                status,
                start_at,
                start_at_display,
                can_replay,
                log_id: p.log_id,
                published: if p.published {
                    "yes".into()
                } else {
                    "no".into()
                },
            }
        })
        .collect();
    Html(
        PerformancesTemplate {
            title: "Performances",
            is_author,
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
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let items = perfs
        .into_iter()
        .map(|p| {
            let status = p.status.as_str().to_string();
            let start_at = p.planned_start_at.unwrap_or_default();
            let start_at_display = crate::datetime::format_display_tz(&start_at, &time_format, &tz);
            let can_replay = status == "active" || status == "completed";
            PerformanceListItem {
                id: p.id,
                title: p.title,
                status,
                start_at,
                start_at_display,
                can_replay,
                log_id: p.log_id,
                published: if p.published {
                    "yes".into()
                } else {
                    "no".into()
                },
            }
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
    title: String,
    performance_id: String,
    performance_title: String,
    description: String,
    status: String,
    start_at: String,
    start_at_display: String,
    end_at_display: String,
    ended_at_display: String,
    log_id: String,
    target: String,
    spectators: String,
    word_count: String,
    char_count: String,
    char_count_no_ws: String,
    duration: String,
    expected_duration: String,
    event_count: String,
    cancel_message: String,
    linked_text_id: String,
    linked_text_title: String,
    can_replay: bool,
    show_final_text: bool,
    final_text_unpublished_note: bool,
    final_text_html: String,
    show_repo_link: bool,
    csrf_token: String,
    subscribed: bool,
    can_subscribe: bool,
}

pub async fn performance_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    query: axum::extract::Query<super::subscriptions::SubscribedQuery>,
) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !can_view_api_performance(&state, &perf, &headers).await {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let target = match (perf.target_kind, perf.target_value) {
        (Some(k), Some(v)) => format!("{} {}", v, k.display_label()),
        _ => "None".to_string(),
    };
    let spectators = if perf.show_spectator_count {
        "shown on live replay".to_string()
    } else {
        "hidden by author".to_string()
    };
    let has_content = matches!(
        perf.status,
        crate::performance::PerformanceStatus::Active
            | crate::performance::PerformanceStatus::Completed
    );
    let stored: Option<String> = if has_content {
        sqlx::query_scalar("SELECT final_text FROM performances WHERE id = ?1")
            .bind(&perf.id)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let text = if let Some(t) = stored {
        t
    } else if has_content {
        let evs = events::store::read_events(&state.db, &perf.log_id)
            .await
            .unwrap_or_default();
        events::state::replay(&evs)
            .map(|s| s.text)
            .unwrap_or_default()
    } else {
        String::new()
    };
    let text_counts = crate::markdown::counts(&text);
    let expected_duration = perf
        .planned_duration_seconds
        .filter(|d| *d > 0)
        .map(|d| {
            if d % 60 == 0 {
                format!("{} min", d / 60)
            } else {
                format!("{} min {} s", d / 60, d % 60)
            }
        })
        .unwrap_or_default();
    let event_count: i64 = if has_content {
        sqlx::query_scalar("SELECT COUNT(*) FROM event_log_events WHERE log_id = ?1")
            .bind(&perf.log_id)
            .fetch_one(&state.db)
            .await
            .unwrap_or(0i64)
    } else {
        0
    };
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

    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let start_at = perf.planned_start_at.clone().unwrap_or_default();
    let start_at_display = if start_at.is_empty() {
        String::new()
    } else {
        crate::datetime::format_display_tz(&start_at, &time_format, &tz)
    };
    let end_at_display = if end_at.is_empty() {
        String::new()
    } else {
        crate::datetime::format_display_tz(&end_at, &time_format, &tz)
    };
    let ended_at_display = perf
        .actual_ended_at
        .as_deref()
        .map(|s| crate::datetime::format_display_tz(s, &time_format, &tz))
        .unwrap_or_default();
    let can_subscribe = perf.status == crate::performance::PerformanceStatus::Scheduled
        && performance_store::is_public_performance(&perf);
    let csrf_token =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let set_csrf_cookie = crate::auth::csrf_from_cookie(&headers).is_none();
    let subscribed = query.subscribed.as_deref() == Some("1");
    let is_author = is_author_request(&state, &headers).await;
    let is_completed = perf.status == crate::performance::PerformanceStatus::Completed;
    let is_active = perf.status == crate::performance::PerformanceStatus::Active;
    let can_replay = is_active || (is_completed && (perf.replay_public || is_author));
    let show_final_text = is_active || (is_completed && (perf.final_text_published || is_author));
    let final_text_unpublished_note = is_completed && !perf.final_text_published && !is_author;
    let final_text_html = if is_completed && show_final_text {
        crate::markdown::render_html(&text)
    } else {
        String::new()
    };
    let tpl = PerformanceTemplate {
        title: perf.title.clone(),
        performance_id: perf.id.clone(),
        performance_title: perf.title,
        description: perf.description,
        status: perf.status.as_str().to_string(),
        start_at,
        start_at_display,
        end_at_display,
        ended_at_display,
        log_id: perf.log_id,
        target,
        spectators,
        word_count: text_counts.words.to_string(),
        char_count: text_counts.sec_with_spaces.to_string(),
        char_count_no_ws: text_counts.sec_without_spaces.to_string(),
        duration,
        expected_duration,
        event_count: event_count.to_string(),
        cancel_message: perf.cancel_message.unwrap_or_default(),
        linked_text_id,
        linked_text_title,
        can_replay,
        show_final_text,
        final_text_unpublished_note,
        final_text_html,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        csrf_token: csrf_token.clone(),
        subscribed,
        can_subscribe,
    };
    match tpl.render() {
        Ok(html) => {
            let mut h = axum::http::HeaderMap::new();
            if set_csrf_cookie {
                if let Ok(val) = axum::http::HeaderValue::from_str(&crate::auth::csrf_cookie(
                    &csrf_token,
                    state.config.cookie_secure,
                )) {
                    h.insert(axum::http::header::SET_COOKIE, val);
                }
            }
            let mut resp = (h, Html(html)).into_response();
            if !is_author {
                let visit_kind = if is_active {
                    Some(crate::perf_metrics::KIND_LIVE)
                } else if is_completed && perf.final_text_published {
                    Some(crate::perf_metrics::KIND_FINAL_TEXT)
                } else {
                    None
                };
                let token = crate::perf_metrics::ensure_visitor_cookie(
                    &mut resp,
                    &headers,
                    state.config.cookie_secure,
                );
                if let Some(kind) = visit_kind {
                    if let Err(err) = crate::perf_metrics::record_visit(
                        &state.db,
                        &tpl.performance_id,
                        &token,
                        kind,
                    )
                    .await
                    {
                        tracing::debug!(%err, "visitor touch failed");
                    }
                }
            }
            resp
        }
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "template error").into_response(),
    }
}

#[derive(Template)]
#[template(path = "performance_text.html")]
struct PerformanceTextTemplate {
    title: String,
    text_label: String,
    performance_id: String,
    performance_title: String,
    log_id: String,
    text: String,
    text_html: String,
    can_replay: bool,
    status: String,
    show_repo_link: bool,
}

pub async fn performance_text_page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    let perf = match performance_store::get_performance(&state.db, &id).await {
        Ok(Some(p)) => p,
        Ok(None) => return (StatusCode::NOT_FOUND, "not found").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if !can_view_text_request(&state, &perf, &headers).await {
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
    let text_label = if perf.status == crate::performance::PerformanceStatus::Completed {
        "Final text"
    } else {
        "Current text"
    };
    let text_html = crate::markdown::render_html(&text);
    let can_replay = can_view_replay_request(&state, &perf, &headers).await;
    let status = perf.status.as_str().to_string();
    let tpl = PerformanceTextTemplate {
        title: format!("{text_label} — {}", perf.title),
        text_label: text_label.to_string(),
        performance_id: perf.id,
        performance_title: perf.title,
        log_id: perf.log_id,
        text,
        text_html,
        can_replay,
        status,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    let mut resp = Html(tpl.render().unwrap_or_else(|_| "template error".into())).into_response();
    if !is_author_request(&state, &headers).await {
        let visit_kind = match perf.status {
            crate::performance::PerformanceStatus::Active => Some(crate::perf_metrics::KIND_LIVE),
            crate::performance::PerformanceStatus::Completed => {
                Some(crate::perf_metrics::KIND_FINAL_TEXT)
            }
            _ => None,
        };
        if visit_kind.is_some() {
            let token = crate::perf_metrics::ensure_visitor_cookie(
                &mut resp,
                &headers,
                state.config.cookie_secure,
            );
            if let Some(kind) = visit_kind {
                if let Err(err) =
                    crate::perf_metrics::record_visit(&state.db, &tpl.performance_id, &token, kind)
                        .await
                {
                    tracing::debug!(%err, "visitor text touch failed");
                }
            }
        }
    }
    resp
}

pub struct AuthorPerfListItem {
    pub id: String,
    pub title: String,
    pub date: String,
    pub time: String,
    pub status: String,
    pub planned_start_at: String,
    pub start_at_time: bool,
}

#[derive(Template)]
#[template(path = "author_performances_list.html")]
struct AuthorPerfListTemplate {
    title: &'static str,
    page_title: &'static str,
    performances: Vec<AuthorPerfListItem>,
    csrf_token: String,
    show_repo_link: bool,
    tz_label: String,
}

fn split_dt_tz(s: &Option<String>, tz: &crate::tz::Tz) -> (String, String) {
    let Some(v) = s.as_deref() else {
        return (String::new(), String::new());
    };
    crate::tz::to_local_date_and_hm(v, tz)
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
    let tz = crate::tz::load_site_timezone(&state.db).await;
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut items: Vec<AuthorPerfListItem> = perfs
        .into_iter()
        .filter(|p| matches!(p.status.as_str(), "draft" | "scheduled" | "active"))
        .map(|p| {
            let planned_start_at = p.planned_start_at.clone().unwrap_or_default();
            let (date, time) = split_dt_tz(&p.planned_start_at, &tz);
            AuthorPerfListItem {
                id: p.id,
                title: p.title,
                date,
                time,
                status: p.status.as_str().to_string(),
                planned_start_at,
                start_at_time: p.start_at_time,
            }
        })
        .collect();
    items.sort_by(|a, b| {
        let ta = time::OffsetDateTime::parse(
            &a.planned_start_at,
            &time::format_description::well_known::Rfc3339,
        )
        .ok();
        let tb = time::OffsetDateTime::parse(
            &b.planned_start_at,
            &time::format_description::well_known::Rfc3339,
        )
        .ok();
        ta.cmp(&tb)
    });
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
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
                tz_label: tz.name.clone(),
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
    let tz = crate::tz::load_site_timezone(&state.db).await;
    let perfs = match performance_store::list_performances(&state.db).await {
        Ok(p) => p,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    let mut items: Vec<AuthorPerfListItem> = perfs
        .into_iter()
        .filter(|p| matches!(p.status.as_str(), "completed" | "cancelled" | "trashed"))
        .map(|p| {
            let planned_start_at = p.planned_start_at.clone().unwrap_or_default();
            let (date, time) = split_dt_tz(
                &p.actual_ended_at.clone().or(p.planned_start_at.clone()),
                &tz,
            );
            AuthorPerfListItem {
                id: p.id,
                title: p.title,
                date,
                time,
                status: p.status.as_str().to_string(),
                planned_start_at,
                start_at_time: p.start_at_time,
            }
        })
        .collect();
    items.sort_by(|a, b| b.date.cmp(&a.date).then(b.time.cmp(&a.time)));
    let mut h = axum::http::HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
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
                tz_label: tz.name.clone(),
            }
            .render()
            .unwrap_or_else(|_| "template error".into()),
        ),
    )
        .into_response()
}
