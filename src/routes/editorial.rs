use crate::editorial::Visibility;
use crate::editorial_store;
use crate::live::AppState;
use askama::Template;
use axum::Form;
use axum::extract::{Path, State};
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
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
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
    sort_order: i64,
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
            sort_order: t.sort_order,
        })
        .collect();
    let mut h = HeaderMap::new();
    h.insert(
        axum::http::header::SET_COOKIE,
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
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
            id: r.id,
            created_at: r.created_at,
            source: r.source.to_string(),
            visibility: r.visibility.to_string(),
            is_current: r.is_current,
            content_len: r.content_len,
            performance_id: r.performance_id.unwrap_or_default(),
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
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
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
    let time_format = crate::datetime::load_time_format(&state.db).await;
    let items = revisions
        .into_iter()
        .map(|r| {
            let created_at_display = crate::datetime::format_display(&r.created_at, &time_format);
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

    let time_format = crate::datetime::load_time_format(&state.db).await;
    let created_at_display = crate::datetime::format_display(&rev.created_at, &time_format);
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
        crate::auth::csrf_cookie(&csrf).parse().unwrap(),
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
