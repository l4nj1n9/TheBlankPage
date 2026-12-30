use crate::editorial::Visibility;
use crate::editorial_store;
use crate::live::AppState;
use askama::Template;
use axum::Form;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde::Deserialize;

fn html<T: Template>(t: T) -> Response {
    Html(t.render().unwrap_or_else(|_| "template error".into())).into_response()
}
fn bad(e: impl std::fmt::Display) -> Response {
    (StatusCode::BAD_REQUEST, e.to_string()).into_response()
}
fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}
fn ise(e: impl std::fmt::Display) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
}

#[derive(Template)]
#[template(path = "works.html")]
struct WorksTemplate {
    title: &'static str,
    works: Vec<WorkItem>,
    csrf_token: String,
    show_repo_link: bool,
}
struct WorkItem {
    id: String,
    title: String,
    visibility: String,
    updated_at: String,
}

pub async fn works_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let works = match editorial_store::list_works(&state.db, false).await {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    let items = works
        .into_iter()
        .map(|w| WorkItem {
            id: w.id,
            title: w.title,
            visibility: w.visibility.to_string(),
            updated_at: w.updated_at,
        })
        .collect();
    let mut h = HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        html(WorksTemplate {
            title: "Works",
            works: items,
            csrf_token: csrf,
            show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        }),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct NewWorkForm {
    pub title: String,
    pub description: Option<String>,
    pub visibility: Option<String>,
    pub csrf_token: String,
}

pub async fn create_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<NewWorkForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let vis = if form.visibility.as_deref() == Some("public") {
        Visibility::Public
    } else {
        Visibility::Private
    };
    match editorial_store::create_work(
        &state.db,
        &form.title,
        form.description.as_deref().unwrap_or(""),
        vis,
    )
    .await
    {
        Ok(w) => Redirect::to(&format!("/author/works/{}", w.id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Template)]
#[template(path = "work_detail.html")]
struct WorkDetailTemplate {
    title: &'static str,
    work_id: String,
    work_title: String,
    work_description: String,
    work_visibility: String,
    texts: Vec<TextItem>,
    csrf_token: String,
    show_repo_link: bool,
}
struct TextItem {
    id: String,
    title: String,
    visibility: String,
}

pub async fn work_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let work = match editorial_store::get_work(&state.db, &id).await {
        Ok(Some(w)) => w,
        Ok(None) => return not_found(),
        Err(e) => return ise(e),
    };
    let texts = match editorial_store::list_texts_for_work(&state.db, &id, false).await {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    let items = texts
        .into_iter()
        .map(|t| TextItem {
            id: t.id,
            title: t.title,
            visibility: t.visibility.to_string(),
        })
        .collect();
    let mut h = HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        html(WorkDetailTemplate {
            title: "Work",
            work_id: work.id,
            work_title: work.title,
            work_description: work.description,
            work_visibility: work.visibility.to_string(),
            texts: items,
            csrf_token: csrf,
            show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        }),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct NewTextForm {
    pub title: String,
    pub description: Option<String>,
    pub visibility: Option<String>,
    pub csrf_token: String,
}

pub async fn create_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(work_id): Path<String>,
    Form(form): Form<NewTextForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let vis = if form.visibility.as_deref() == Some("public") {
        Visibility::Public
    } else {
        Visibility::Private
    };
    match editorial_store::create_text(
        &state.db,
        &work_id,
        &form.title,
        form.description.as_deref().unwrap_or(""),
        vis,
    )
    .await
    {
        Ok(t) => Redirect::to(&format!("/author/texts/{}", t.id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Template)]
#[template(path = "text_detail.html")]
struct TextDetailTemplate {
    title: &'static str,
    text_id: String,
    work_id: String,
    text_title: String,
    text_description: String,
    text_visibility: String,
    current_content: String,
    revisions: Vec<RevisionItem>,
    works: Vec<WorkOption>,
    csrf_token: String,
    show_repo_link: bool,
}
struct RevisionItem {
    id: String,
    created_at: String,
    source: String,
    visibility: String,
    is_current: bool,
    content_len: i64,
    performance_id: String,
    compare_url: String,
}
struct WorkOption {
    id: String,
    title: String,
    selected: bool,
}

pub async fn text_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let text = match editorial_store::get_text(&state.db, &id).await {
        Ok(Some(t)) => t,
        Ok(None) => return not_found(),
        Err(e) => return ise(e),
    };
    let revisions = match editorial_store::list_revisions_for_text(&state.db, &id, false).await {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    let current_content = if let Some(rid) = &text.current_revision_id {
        editorial_store::get_revision(&state.db, rid)
            .await
            .ok()
            .flatten()
            .map(|r| r.content_text)
            .unwrap_or_default()
    } else {
        String::new()
    };
    let items = revisions
        .into_iter()
        .map(|r| RevisionItem {
            id: r.id.clone(),
            created_at: r.created_at,
            source: r.source.to_string(),
            visibility: r.visibility.to_string(),
            is_current: r.is_current,
            content_len: r.content_len,
            performance_id: r.performance_id.unwrap_or_default(),
            compare_url: if r.is_current {
                String::new()
            } else {
                format!("/author/texts/{}/compare?from={}", text.id, r.id)
            },
        })
        .collect();
    let works = editorial_store::list_works(&state.db, false)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|w| WorkOption {
            selected: w.id == text.work_id,
            id: w.id,
            title: w.title,
        })
        .collect();
    let mut h = HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        html(TextDetailTemplate {
            title: "Text",
            text_id: text.id,
            work_id: text.work_id,
            text_title: text.title,
            text_description: text.description,
            text_visibility: text.visibility.to_string(),
            current_content,
            revisions: items,
            works,
            csrf_token: csrf,
            show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        }),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct ManualRevisionForm {
    pub content_text: String,
    pub visibility: Option<String>,
    pub csrf_token: String,
}

pub async fn create_manual_revision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(text_id): Path<String>,
    Form(form): Form<ManualRevisionForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let text = match editorial_store::get_text(&state.db, &text_id).await {
        Ok(Some(t)) => t,
        Ok(None) => return not_found(),
        Err(e) => return ise(e),
    };
    // skip if unchanged
    if let Some(cur_id) = &text.current_revision_id {
        if let Ok(Some(cur)) = editorial_store::get_revision(&state.db, cur_id).await {
            if cur.content_text == form.content_text {
                return Redirect::to(&format!("/author/texts/{}", text_id)).into_response();
            }
        }
    }
    let vis_override = match form.visibility.as_deref() {
        Some("public") => Some(Visibility::Public),
        Some("private") => Some(Visibility::Private),
        _ => None, // use default setting
    };
    match editorial_store::create_revision(
        &state.db,
        &text_id,
        &form.content_text,
        crate::editorial::RevisionSource::Manual,
        None,
        vis_override,
    )
    .await
    {
        Ok(_) => Redirect::to(&format!("/author/texts/{}", text_id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Deserialize)]
pub struct VisibilityForm {
    pub visibility: String,
    pub csrf_token: String,
}

#[derive(Deserialize)]
pub struct UpdateWorkForm {
    pub title: String,
    pub description: String,
    pub csrf_token: String,
}

#[derive(Deserialize)]
pub struct UpdateTextForm {
    pub title: String,
    pub description: String,
    pub csrf_token: String,
}

pub async fn update_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<UpdateWorkForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::update_work(&state.db, &id, &form.title, &form.description).await {
        Ok(_) => Redirect::to(&format!("/author/works/{}", id)).into_response(),
        Err(e) => bad(e),
    }
}

pub async fn set_work_visibility(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<VisibilityForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let vis = if form.visibility == "public" {
        Visibility::Public
    } else {
        Visibility::Private
    };
    match editorial_store::set_work_visibility(&state.db, &id, vis).await {
        Ok(_) => Redirect::to(&format!("/author/works/{}", id)).into_response(),
        Err(e) => bad(e),
    }
}
pub async fn update_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<UpdateTextForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::update_text(&state.db, &id, &form.title, &form.description).await {
        Ok(_) => Redirect::to(&format!("/author/texts/{}", id)).into_response(),
        Err(e) => bad(e),
    }
}

pub async fn set_text_visibility(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<VisibilityForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let vis = if form.visibility == "public" {
        Visibility::Public
    } else {
        Visibility::Private
    };
    match editorial_store::set_text_visibility(&state.db, &id, vis).await {
        Ok(_) => Redirect::to(&format!("/author/texts/{}", id)).into_response(),
        Err(e) => bad(e),
    }
}
pub async fn set_revision_visibility(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<VisibilityForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let rev = match editorial_store::get_revision(&state.db, &id).await {
        Ok(Some(r)) => r,
        Ok(None) => return not_found(),
        Err(e) => return ise(e),
    };
    let vis = if form.visibility == "public" {
        Visibility::Public
    } else {
        Visibility::Private
    };
    match editorial_store::set_revision_visibility(&state.db, &id, vis).await {
        Ok(_) => Redirect::to(&format!("/author/texts/{}", rev.text_id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Deserialize)]
pub struct CsrfOnly {
    pub csrf_token: String,
}

pub async fn trash_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::trash_work(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/works").into_response(),
        Err(e) => bad(e),
    }
}
pub async fn restore_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::restore_work(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/works/{}", id)).into_response(),
        Err(e) => bad(e),
    }
}
pub async fn trash_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let text = match editorial_store::get_text(&state.db, &id).await {
        Ok(Some(t)) => t,
        _ => return not_found(),
    };
    match editorial_store::trash_text(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/works/{}", text.work_id)).into_response(),
        Err(e) => bad(e),
    }
}
pub async fn trash_revision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let rev = match editorial_store::get_revision(&state.db, &id).await {
        Ok(Some(r)) => r,
        _ => return not_found(),
    };
    match editorial_store::trash_revision(&state.db, &id).await {
        Ok(_) => Redirect::to(&format!("/author/texts/{}", rev.text_id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Deserialize)]
pub struct StartPerfForTextForm {
    pub csrf_token: String,
    pub visibility: Option<String>,
}

pub async fn start_performance_for_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(text_id): Path<String>,
    Form(form): Form<StartPerfForTextForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let text = match editorial_store::get_text(&state.db, &text_id).await {
        Ok(Some(t)) => t,
        Ok(None) => return not_found(),
        Err(e) => return ise(e),
    };
    if text.deleted_at.is_some() {
        return bad("text is deleted");
    }
    let vis = match form.visibility.as_deref() {
        Some("public") => Visibility::Public,
        _ => Visibility::Private,
    };
    let input = crate::performance::CreatePerformanceInput {
        title: text.title.clone(),
        description: Some(text.description.clone()),
        planned_start_at: None,
        planned_duration_minutes: None,
        target_kind: None,
        target_value: None,
        published: Some(false),
        visibility: Some(vis),
        start_at_time: None,
        end_at_scheduled_time: None,
        show_spectator_count: Some(true),
        scheduled: Some(false),
        text_id: Some(text.id.clone()),
    };
    match crate::performance_store::create_performance(&state.db, input).await {
        Ok(perf) => match crate::performance_store::start_performance(&state.db, &perf.id).await {
            Ok(started) => {
                super::performances::notify_live_start(&state, &headers, &started).await;
                Redirect::to(&format!("/author/performances/{}", started.id)).into_response()
            }
            Err(e) => bad(e),
        },
        Err(e) => bad(e),
    }
}

#[derive(Deserialize)]
pub struct MoveTextForm {
    pub new_work_id: String,
    pub csrf_token: String,
}
pub async fn move_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<MoveTextForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::move_text(&state.db, &id, form.new_work_id.trim()).await {
        Ok(t) => Redirect::to(&format!("/author/texts/{}", t.id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Deserialize)]
pub struct ReorderTextForm {
    pub direction: String,
    pub csrf_token: String,
}

/// Spec §3.1: author-defined order of texts within a work.
pub async fn reorder_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<ReorderTextForm>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    let dir = match form.direction.trim() {
        "up" => crate::editorial::TextReorder::Up,
        "down" => crate::editorial::TextReorder::Down,
        _ => return bad("direction must be up or down"),
    };
    match editorial_store::reorder_text_in_work(&state.db, &id, dir).await {
        Ok(t) => Redirect::to(&format!("/author/works/{}", t.work_id)).into_response(),
        Err(e) => bad(e),
    }
}

pub async fn empty_trash(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::empty_trash(&state.db).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Template)]
#[template(path = "public_work.html")]
struct PublicWorkTemplate {
    title: String,
    work_title: String,
    work_description: String,
    texts: Vec<PublicTextItem>,
    show_repo_link: bool,
}
struct PublicTextItem {
    id: String,
    title: String,
}

pub async fn public_work_page(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let work = match editorial_store::get_work(&state.db, &id).await {
        Ok(Some(w)) => w,
        _ => return not_found(),
    };
    if work.deleted_at.is_some() || work.visibility != Visibility::Public {
        return not_found();
    }
    let texts = match editorial_store::list_public_texts_for_work(&state.db, &id).await {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    let items = texts
        .into_iter()
        .map(|t| PublicTextItem {
            id: t.id,
            title: t.title,
        })
        .collect();
    html(PublicWorkTemplate {
        title: work.title.clone(),
        work_title: work.title,
        work_description: work.description,
        texts: items,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    })
}

#[derive(Template)]
#[template(path = "public_text.html")]
struct PublicTextTemplate {
    title: String,
    text_title: String,
    compare_url: String,
    work_id: String,
    work_title: String,
    content: String,
    has_revision: bool,
    current_performance_id: String,
    current_performance_title: String,
    revisions: Vec<PublicRevisionItem>,
    performances: Vec<PublicTextPerformanceItem>,
    show_repo_link: bool,
}
struct PublicRevisionItem {
    id: String,
    text_id: String,
    created_at: String,
    created_at_display: String,
    source: String,
    is_current: bool,
}
struct PublicTextPerformanceItem {
    id: String,
    title: String,
    status: String,
}

pub async fn public_text_page(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some((text, rev)) =
        (match editorial_store::get_public_text_with_current_revision(&state.db, &id).await {
            Ok(v) => v,
            Err(e) => return ise(e),
        })
    else {
        return not_found();
    };
    let work = match editorial_store::get_work(&state.db, &text.work_id).await {
        Ok(Some(w)) => w,
        _ => return not_found(),
    };
    // Extra safety: never expose content unless effective visibility is public.
    if matches!(
        editorial_store::effective_text_visibility(&state.db, &text.id).await,
        Ok(Visibility::Private) | Err(_)
    ) {
        return not_found();
    }
    let revisions = match editorial_store::list_public_revisions_for_text(&state.db, &text.id).await
    {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    let compare_url = if revisions.len() >= 2 {
        format!("/texts/{}/revisions/compare", text.id)
    } else {
        String::new()
    };
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let items = revisions
        .into_iter()
        .map(|r| {
            let created_at_display =
                crate::datetime::format_display_tz(&r.created_at, &time_format, &tz);
            PublicRevisionItem {
                id: r.id,
                text_id: text.id.clone(),
                created_at: r.created_at,
                created_at_display,
                source: r.source.to_string(),
                is_current: r.is_current,
            }
        })
        .collect();
    let content = rev
        .as_ref()
        .map(|r| r.content_text.clone())
        .unwrap_or_default();
    let has_revision = rev.is_some();
    let (current_performance_id, current_performance_title) = if let Some(pid) =
        rev.as_ref().and_then(|r| r.performance_id.as_deref())
    {
        match crate::performance_store::get_performance(&state.db, pid).await {
            Ok(Some(p)) if crate::performance_store::is_public_performance(&p) => (p.id, p.title),
            _ => (String::new(), String::new()),
        }
    } else {
        (String::new(), String::new())
    };
    let performances = match crate::performance_store::list_public_performances_for_text(
        &state.db, &text.id,
    )
    .await
    {
        Ok(v) => v
            .into_iter()
            .map(|p| PublicTextPerformanceItem {
                id: p.id,
                title: p.title,
                status: p.status.as_str().to_string(),
            })
            .collect(),
        Err(e) => return ise(e),
    };
    html(PublicTextTemplate {
        title: text.title.clone(),
        text_title: text.title,
        compare_url,
        work_id: work.id,
        work_title: work.title,
        content,
        has_revision,
        current_performance_id,
        current_performance_title,
        revisions: items,
        performances,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    })
}

#[derive(Template)]
#[template(path = "public_revision.html")]
struct PublicRevisionTemplate {
    title: String,
    text_id: String,
    text_title: String,
    work_id: String,
    work_title: String,
    created_at: String,
    created_at_display: String,
    source: String,
    content: String,
    performance_id: String,
    performance_title: String,
    compare_url: String,
    show_repo_link: bool,
}

pub async fn public_revision_page(
    State(state): State<AppState>,
    Path((id, revision_id)): Path<(String, String)>,
) -> Response {
    let Some(rev) = (match editorial_store::get_public_revision(&state.db, &revision_id).await {
        Ok(v) => v,
        Err(e) => return ise(e),
    }) else {
        return not_found();
    };
    if rev.text_id != id {
        return not_found();
    }
    // A public earlier revision stays accessible even when a newer private
    // revision is current (spec §6.4); only work/text visibility matters here.
    let text = match editorial_store::get_text(&state.db, &id).await {
        Ok(Some(t)) if t.deleted_at.is_none() && t.visibility == Visibility::Public => t,
        _ => return not_found(),
    };
    let work = match editorial_store::get_work(&state.db, &text.work_id).await {
        Ok(Some(w)) if w.deleted_at.is_none() && w.visibility == Visibility::Public => w,
        _ => return not_found(),
    };
    let (performance_id, performance_title) = if let Some(pid) = rev.performance_id.as_deref() {
        match crate::performance_store::get_performance(&state.db, pid).await {
            Ok(Some(p)) if crate::performance_store::is_public_performance(&p) => (p.id, p.title),
            _ => (String::new(), String::new()),
        }
    } else {
        (String::new(), String::new())
    };

    let compare_url =
        match editorial_store::list_public_revisions_for_text(&state.db, &text.id).await {
            Ok(list) if list.len() >= 2 && list.iter().any(|r| r.id == rev.id) => {
                format!("/texts/{}/revisions/compare?from={}", text.id, rev.id)
            }
            Ok(_) => String::new(),
            Err(e) => return ise(e),
        };
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let created_at_display = crate::datetime::format_display_tz(&rev.created_at, &time_format, &tz);
    html(PublicRevisionTemplate {
        title: format!("{} — revision", text.title),
        text_id: text.id,
        text_title: text.title,
        work_id: work.id,
        work_title: work.title,
        created_at: rev.created_at,
        created_at_display,
        source: rev.source.to_string(),
        content: rev.content_text,
        performance_id,
        performance_title,
        compare_url,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    })
}

#[derive(Template)]
#[template(path = "trash.html")]
struct TrashTemplate {
    title: &'static str,
    works: Vec<TrashWorkItem>,
    texts: Vec<TrashTextItem>,
    revisions: Vec<TrashRevisionItem>,
    performances: Vec<TrashPerformanceItem>,
    csrf_token: String,
    show_repo_link: bool,
}
struct TrashWorkItem {
    id: String,
    title: String,
}
struct TrashTextItem {
    id: String,
    title: String,
    work_title: String,
    parent_deleted: bool,
}
struct TrashRevisionItem {
    id: String,
    text_title: String,
    created_at: String,
    parent_deleted: bool,
}
struct TrashPerformanceItem {
    id: String,
    title: String,
    trashed_at: String,
    text_title: Option<String>,
    parent_deleted: bool,
}

pub async fn trash_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let works = editorial_store::list_trashed_works(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|w| TrashWorkItem {
            id: w.id,
            title: w.title,
        })
        .collect();
    let mut texts = Vec::new();
    for t in editorial_store::list_trashed_texts(&state.db)
        .await
        .unwrap_or_default()
    {
        let work_title = editorial_store::get_work(&state.db, &t.work_id)
            .await
            .ok()
            .flatten()
            .map(|w| w.title)
            .unwrap_or_else(|| t.work_id.clone());
        texts.push(TrashTextItem {
            id: t.id,
            title: t.title,
            work_title,
            parent_deleted: t.deleted_by_parent_id.is_some(),
        });
    }
    let mut revisions = Vec::new();
    for r in editorial_store::list_trashed_revisions(&state.db)
        .await
        .unwrap_or_default()
    {
        let text_title = editorial_store::get_text(&state.db, &r.text_id)
            .await
            .ok()
            .flatten()
            .map(|t| t.title)
            .unwrap_or_else(|| r.text_id.clone());
        revisions.push(TrashRevisionItem {
            id: r.id,
            text_title,
            created_at: r.created_at,
            parent_deleted: r.deleted_by_parent_id.is_some(),
        });
    }
    let mut performances = Vec::new();
    for p in crate::performance_store::list_performances(&state.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.status == crate::performance::PerformanceStatus::Trashed)
    {
        let (text_title, parent_text_deleted) = match p.text_id.as_deref() {
            Some(tid) => match editorial_store::get_text(&state.db, tid)
                .await
                .ok()
                .flatten()
            {
                Some(t) => (Some(t.title), t.deleted_at.is_some()),
                None => (None, false),
            },
            None => (None, false),
        };
        let parent_deleted = p.trashed_by_parent_id.is_some() || parent_text_deleted;
        performances.push(TrashPerformanceItem {
            id: p.id,
            title: p.title,
            trashed_at: p.trashed_at.unwrap_or_default(),
            text_title,
            parent_deleted,
        });
    }
    let mut h = HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (
        h,
        html(TrashTemplate {
            title: "Trash",
            works,
            texts,
            revisions,
            performances,
            csrf_token: csrf,
            show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        }),
    )
        .into_response()
}

pub async fn restore_text_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::restore_text(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => bad(e),
    }
}
pub async fn restore_revision_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::restore_revision(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => bad(e),
    }
}

pub async fn purge_work_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::purge_work(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => bad(e),
    }
}

pub async fn purge_text_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::purge_text(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => bad(e),
    }
}

pub async fn purge_revision_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::purge_revision(&state.db, &id).await {
        Ok(_) => Redirect::to("/author/trash").into_response(),
        Err(e) => bad(e),
    }
}

pub async fn copy_revision_as_current_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(form): Form<CsrfOnly>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    if let Err(r) = crate::auth::check_csrf(&headers, &form.csrf_token) {
        return r;
    }
    match editorial_store::copy_revision_as_new_current(&state.db, &id).await {
        Ok(rev) => Redirect::to(&format!("/author/texts/{}", rev.text_id)).into_response(),
        Err(e) => bad(e),
    }
}

#[derive(Deserialize)]
pub struct CompareQuery {
    pub from: Option<String>,
    pub to: Option<String>,
}

struct CompareOption {
    id: String,
    label: String,
}

#[derive(Template)]
#[template(path = "compare_revisions.html")]
struct CompareRevisionsTemplate {
    title: String,
    is_author: bool,
    text_title: String,
    work_id: String,
    work_title: String,
    back_url: String,
    base_url: String,
    can_compare: bool,
    options: Vec<CompareOption>,
    from_id: String,
    to_id: String,
    from_label: String,
    to_label: String,
    from_chars: usize,
    to_chars: usize,
    identical: bool,
    added_lines: usize,
    removed_lines: usize,
    added_words: usize,
    removed_words: usize,
    rows: Vec<crate::diff::CompareRow>,
    csrf_token: String,
    show_repo_link: bool,
}

fn clean_param(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Build a revision comparison page from an already-authorized, already-filtered
/// list of revisions belonging to a single text (`revisions` is newest-first).
/// Explicit `from`/`to` query values that are not members of `revisions` yield
/// `Err(())` (rendered as 404) so callers can never read a revision of another
/// text, a trashed revision, or (for public callers) a private revision.
#[allow(clippy::too_many_arguments)]
fn build_compare_template(
    text_id: &str,
    text_title: &str,
    work_id: &str,
    work_title: &str,
    revisions: &[crate::editorial::Revision],
    default_to_id: Option<&str>,
    query: CompareQuery,
    is_author: bool,
    csrf_token: String,
    show_repo_link: bool,
    time_format: &str,
    tz: &crate::tz::Tz,
) -> Result<CompareRevisionsTemplate, ()> {
    let (back_url, base_url) = if is_author {
        (
            format!("/author/texts/{text_id}"),
            format!("/author/texts/{text_id}/compare"),
        )
    } else {
        (
            format!("/texts/{text_id}"),
            format!("/texts/{text_id}/revisions/compare"),
        )
    };

    let label_for = |r: &crate::editorial::Revision| -> String {
        let formatted = crate::datetime::format_display_tz(&r.created_at, time_format, tz);
        let when = if formatted.is_empty() {
            r.created_at.clone()
        } else {
            formatted
        };
        let mut s = format!("{when} · {}", r.source);
        if r.is_current {
            s.push_str(" (current)");
        }
        if is_author {
            s.push_str(&format!(" · {}", r.visibility));
        }
        s
    };

    let options: Vec<CompareOption> = revisions
        .iter()
        .map(|r| CompareOption {
            id: r.id.clone(),
            label: label_for(r),
        })
        .collect();

    // Validate any explicitly supplied revision IDs against the authorized list
    // even when fewer than two revisions exist, so stale/trashed/foreign IDs
    // consistently yield 404 rather than a silent fallback page.
    if let Some(q_from) = clean_param(query.from.clone()) {
        if !revisions.iter().any(|r| r.id == q_from) {
            return Err(());
        }
    }
    if let Some(q_to) = clean_param(query.to.clone()) {
        if !revisions.iter().any(|r| r.id == q_to) {
            return Err(());
        }
    }

    let can_compare = revisions.len() >= 2;
    let mut from_id = String::new();
    let mut to_id = String::new();
    let mut from_label = String::new();
    let mut to_label = String::new();
    let (mut from_chars, mut to_chars) = (0usize, 0usize);
    let (mut identical, mut added_lines, mut removed_lines, mut added_words, mut removed_words) =
        (true, 0usize, 0usize, 0usize, 0usize);
    let mut rows = Vec::new();

    if can_compare {
        let to_rev = if let Some(q_to) = clean_param(query.to) {
            revisions.iter().find(|r| r.id == q_to).ok_or(())?
        } else {
            default_to_id
                .and_then(|did| revisions.iter().find(|r| r.id == did))
                .unwrap_or(&revisions[0])
        };
        let to_idx = revisions
            .iter()
            .position(|r| r.id == to_rev.id)
            .unwrap_or(0);

        let from_rev = if let Some(q_from) = clean_param(query.from) {
            revisions.iter().find(|r| r.id == q_from).ok_or(())?
        } else {
            // Prefer the revision immediately older than `to`; if `to` is already
            // the oldest one, compare it against the next newer revision.
            if let Some(older) = revisions.get(to_idx + 1) {
                older
            } else if to_idx > 0 {
                &revisions[to_idx - 1]
            } else {
                &revisions[0]
            }
        };

        from_id = from_rev.id.clone();
        to_id = to_rev.id.clone();
        from_label = label_for(from_rev);
        to_label = label_for(to_rev);
        from_chars = from_rev.content_text.chars().count();
        to_chars = to_rev.content_text.chars().count();

        let cmp = crate::diff::compare_texts(&from_rev.content_text, &to_rev.content_text, 3);
        identical = !cmp.changed;
        added_lines = cmp.added_lines;
        removed_lines = cmp.removed_lines;
        added_words = cmp.added_words;
        removed_words = cmp.removed_words;
        rows = cmp.rows;
    }

    Ok(CompareRevisionsTemplate {
        title: format!("Compare revisions — {text_title}"),
        is_author,
        text_title: text_title.to_string(),
        work_id: work_id.to_string(),
        work_title: work_title.to_string(),
        back_url,
        base_url,
        can_compare,
        options,
        from_id,
        to_id,
        from_label,
        to_label,
        from_chars,
        to_chars,
        identical,
        added_lines,
        removed_lines,
        added_words,
        removed_words,
        rows,
        csrf_token,
        show_repo_link,
    })
}

pub async fn author_compare_revisions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<CompareQuery>,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let text = match editorial_store::get_text(&state.db, &id).await {
        Ok(Some(t)) => t,
        Ok(None) => return not_found(),
        Err(e) => return ise(e),
    };
    let revisions = match editorial_store::list_revisions_for_text(&state.db, &id, false).await {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    let work_title = editorial_store::get_work(&state.db, &text.work_id)
        .await
        .ok()
        .flatten()
        .map(|w| w.title)
        .unwrap_or_default();
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let default_to = text.current_revision_id.as_deref();
    let tpl = match build_compare_template(
        &text.id,
        &text.title,
        &text.work_id,
        &work_title,
        &revisions,
        default_to,
        query,
        true,
        csrf.clone(),
        crate::routes::settings::show_repo_link(&state.db).await,
        &time_format,
        &tz,
    ) {
        Ok(t) => t,
        Err(()) => return not_found(),
    };
    let mut h = HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
            .parse()
            .unwrap(),
    );
    (h, html(tpl)).into_response()
}

pub async fn public_compare_revisions(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<CompareQuery>,
) -> Response {
    // Fetch public text first: checks text/work visibility and trash state.
    let Some((text, current_rev)) =
        (match editorial_store::get_public_text_with_current_revision(&state.db, &id).await {
            Ok(v) => v,
            Err(e) => return ise(e),
        })
    else {
        return not_found();
    };
    if matches!(
        editorial_store::effective_text_visibility(&state.db, &text.id).await,
        Ok(Visibility::Private) | Err(_)
    ) {
        return not_found();
    }
    // Only revisions with public effective visibility are candidates. Explicit
    // IDs outside this list are rejected with 404 and never fetched by ID.
    let revisions = match editorial_store::list_public_revisions_for_text(&state.db, &text.id).await
    {
        Ok(v) => v,
        Err(e) => return ise(e),
    };
    if revisions.len() < 2 {
        return not_found();
    }
    let work_title = editorial_store::get_work(&state.db, &text.work_id)
        .await
        .ok()
        .flatten()
        .map(|w| w.title)
        .unwrap_or_default();
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let default_to = current_rev
        .as_ref()
        .map(|r| r.id.as_str())
        .filter(|cid| revisions.iter().any(|r| r.id == *cid));
    let tpl = match build_compare_template(
        &text.id,
        &text.title,
        &text.work_id,
        &work_title,
        &revisions,
        default_to,
        query,
        false,
        String::new(),
        crate::routes::settings::show_repo_link(&state.db).await,
        &time_format,
        &tz,
    ) {
        Ok(t) => t,
        Err(()) => return not_found(),
    };
    html(tpl)
}
