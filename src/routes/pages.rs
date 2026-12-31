use crate::live::AppState;
use crate::performance_store;
use askama::Template;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

#[derive(Template)]
#[template(path = "home.html")]
struct HomeTemplate {
    title: &'static str,
    live_title: String,
    live_id: String,
    live_log_id: String,
    next_title: String,
    next_id: String,
    next_when: String,
    next_when_iso: String,
    recent: Vec<RecentItem>,
    public_works: Vec<PublicWorkItem>,
    csrf_token: String,
    show_repo_link: bool,
    subscribed: bool,
}

struct PublicWorkItem {
    id: String,
    title: String,
}

pub struct RecentItem {
    pub id: String,
    pub title: String,
    pub when: String,
    pub when_iso: String,
}

pub async fn home(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    query: axum::extract::Query<super::subscriptions::SubscribedQuery>,
) -> Response {
    match crate::auth::author_exists(&state.db).await {
        Ok(false) => return axum::response::Redirect::to("/setup").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Ok(true) => {}
    }
    let live = performance_store::get_active_performance(&state.db)
        .await
        .ok()
        .flatten()
        .filter(performance_store::is_public_performance);
    let next = performance_store::next_scheduled_performance(&state.db)
        .await
        .ok()
        .flatten()
        .filter(performance_store::is_public_performance);
    let recent = performance_store::recent_completed_performances(&state.db, 5)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(performance_store::is_public_performance)
        .collect::<Vec<_>>();

    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let next_when_iso = next
        .as_ref()
        .and_then(|p| p.planned_start_at.clone())
        .unwrap_or_default();
    let next_when = crate::datetime::format_display_tz(&next_when_iso, &time_format, &tz);
    let template = HomeTemplate {
        title: "The Blank Page",
        live_title: live.as_ref().map(|p| p.title.clone()).unwrap_or_default(),
        live_id: live.as_ref().map(|p| p.id.clone()).unwrap_or_default(),
        live_log_id: live.as_ref().map(|p| p.log_id.clone()).unwrap_or_default(),
        next_title: next.as_ref().map(|p| p.title.clone()).unwrap_or_default(),
        next_id: next.as_ref().map(|p| p.id.clone()).unwrap_or_default(),
        next_when,
        next_when_iso,
        recent: recent
            .into_iter()
            .map(|p| {
                let when_iso = p.actual_ended_at.or(p.planned_start_at).unwrap_or_default();
                let when = crate::datetime::format_display_tz(&when_iso, &time_format, &tz);
                RecentItem {
                    id: p.id,
                    title: p.title,
                    when,
                    when_iso,
                }
            })
            .collect(),
        public_works: crate::editorial_store::list_public_works(&state.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|w| PublicWorkItem {
                id: w.id,
                title: w.title,
            })
            .collect(),
        csrf_token: csrf.clone(),
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        subscribed: query.subscribed.as_deref() == Some("1"),
    };
    match template.render() {
        Ok(html) => {
            let mut h = axum::http::HeaderMap::new();
            h.insert(
                axum::http::header::SET_COOKIE,
                crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
                    .parse()
                    .unwrap(),
            );
            (h, Html(html)).into_response()
        }
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Template)]
#[template(path = "author.html")]
struct AuthorTemplate;

pub async fn author(State(state): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let template = AuthorTemplate;
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Template)]
#[template(path = "author_dashboard.html")]
struct AuthorDashboardTemplate {
    title: &'static str,
    live_id: String,
    live_title: String,
    live_log_id: String,
    total_count: i64,
    scheduled_count: i64,
    completed_count: i64,
    show_repo_link: bool,
}

pub async fn author_dashboard(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let live = performance_store::get_active_performance(&state.db)
        .await
        .ok()
        .flatten();
    let total_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances")
        .fetch_one(&state.db)
        .await
        .unwrap_or(0);
    let scheduled_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE status='scheduled'")
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let completed_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE status='completed'")
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let tpl = AuthorDashboardTemplate {
        title: "Author dashboard",
        live_id: live.as_ref().map(|p| p.id.clone()).unwrap_or_default(),
        live_title: live.as_ref().map(|p| p.title.clone()).unwrap_or_default(),
        live_log_id: live.as_ref().map(|p| p.log_id.clone()).unwrap_or_default(),
        total_count,
        scheduled_count,
        completed_count,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    match tpl.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Template)]
#[template(path = "replay.html")]
struct ReplayTemplate;

#[derive(serde::Deserialize)]
pub struct ReplayPageQuery {
    pub log_id: Option<String>,
}

pub async fn replay(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<ReplayPageQuery>,
) -> Response {
    // Server-side enforcement (v1 §5.4, §9.4, active spec §6): a replay deep link
    // stays valid only while the replay remains publicly available. Unknown log
    // ids and private/unpublished replays return 404 to anonymous viewers.
    if let Some(log_id) = q.log_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let perf = performance_store::get_performance_by_log_id(&state.db, log_id)
            .await
            .ok()
            .flatten();
        let Some(perf) = perf else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let token = crate::auth::cookie_value(&headers);
        let allowed =
            performance_store::can_view_performance_replay(&state.db, &perf, token.as_deref())
                .await
                .unwrap_or(false);
        if !allowed {
            return StatusCode::NOT_FOUND.into_response();
        }
    }
    let template = ReplayTemplate;
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
