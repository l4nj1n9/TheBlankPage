use askama::Template;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};

use crate::live::AppState;
use crate::stats::AuthorStats;

#[derive(Template)]
#[template(path = "stats.html")]
struct StatsPageTemplate {
    title: String,
    show_repo_link: bool,
    s: AuthorStats,
}

/// GET /author/stats — author-only dashboard of editorial, cadence and live-typing stats.
pub async fn author_stats_page(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let input = match crate::stats::load_stats_input(&state.db).await {
        Ok(input) => input,
        Err(err) => {
            tracing::error!(%err, "failed to load author statistics");
            return (StatusCode::INTERNAL_SERVER_ERROR, "statistics unavailable").into_response();
        }
    };
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;
    let stats = crate::stats::compute_author_stats(
        &input,
        time::OffsetDateTime::now_utc(),
        &time_format,
        &tz,
    );
    let tpl = StatsPageTemplate {
        title: "Statistics".to_string(),
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        s: stats,
    };
    match tpl.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "stats template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
