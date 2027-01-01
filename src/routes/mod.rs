pub mod auth;
pub mod editorial;
pub mod feeds;
pub mod health;
pub mod pages;
pub mod performances;
pub mod settings;
pub mod stats;
pub mod subscriptions;

use crate::config::Config;
use crate::live::{AppState, ws_handler};
use axum::Router;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post};
use tower_http::services::ServeDir;

async fn security_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let has_author_session = req
        .headers()
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|c| {
            c.split(';')
                .any(|part| part.trim().starts_with("tbp_author="))
        })
        .unwrap_or(false);
    let sensitive_path = path.starts_with("/author")
        || path.starts_with("/api/")
        || matches!(
            path.as_str(),
            "/login"
                | "/setup"
                | "/forgot-password"
                | "/reset-password"
                | "/logout"
                | "/subscribe"
                | "/subscribe/confirm"
                | "/unsubscribe"
        );

    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.entry(axum::http::header::X_CONTENT_TYPE_OPTIONS)
        .or_insert(axum::http::HeaderValue::from_static("nosniff"));
    h.entry(axum::http::header::REFERRER_POLICY)
        .or_insert(axum::http::HeaderValue::from_static("same-origin"));
    h.entry(axum::http::header::X_FRAME_OPTIONS)
        .or_insert(axum::http::HeaderValue::from_static("DENY"));
    h.entry(axum::http::HeaderName::from_static("permissions-policy"))
        .or_insert(axum::http::HeaderValue::from_static(
            "camera=(), microphone=(), geolocation=()",
        ));
    // Non-breaking CSP directives: restrict framing, base tag injection and plugins
    // without blocking the inline scripts/styles used by existing templates.
    h.entry(axum::http::HeaderName::from_static(
        "content-security-policy",
    ))
    .or_insert(axum::http::HeaderValue::from_static(
        "frame-ancestors 'none'; base-uri 'self'; object-src 'none'",
    ));
    if sensitive_path {
        h.insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    } else if has_author_session && !path.starts_with("/static/") {
        // Never let shared caches serve an author-personalized response to anyone else.
        h.insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-cache"),
        );
    }
    res
}

/// Rotate session tokens periodically without extending their absolute expiry, and
/// refresh the cookie on the response. Never overrides a `tbp_author` Set-Cookie that
/// the handler itself emitted (login, logout, password change/reset).
async fn session_rotation(
    axum::extract::State(state): axum::extract::State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if req.uri().path().starts_with("/static/") {
        return next.run(req).await;
    }
    let cookie_token = crate::auth::cookie_value(req.headers());
    let rotated = match cookie_token.as_deref() {
        Some(t) => crate::auth::rotate_session_if_due(&state.db, t)
            .await
            .ok()
            .flatten(),
        None => None,
    };
    let mut res = next.run(req).await;
    if let Some(new_token) = rotated {
        let handler_set_session_cookie = res
            .headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| v.trim_start().starts_with("tbp_author="));
        if !handler_set_session_cookie {
            if let Ok(val) =
                crate::auth::session_cookie(&new_token, state.config.cookie_secure).parse()
            {
                res.headers_mut()
                    .append(axum::http::header::SET_COOKIE, val);
            }
        }
    }
    res
}

pub fn router(config: &Config, state: AppState) -> Router {
    Router::new()
        .route("/", get(pages::home))
        .route("/privacy", get(pages::privacy_page))
        .route("/health", get(health::health))
        .route("/feed.xml", get(feeds::rss))
        .route("/calendar.ics", get(feeds::ics))
        .route("/subscribe", post(subscriptions::subscribe))
        .route(
            "/subscribe/confirm",
            get(subscriptions::confirm_page).post(subscriptions::confirm_post),
        )
        .route(
            "/unsubscribe",
            get(subscriptions::unsubscribe_page).post(subscriptions::unsubscribe_post),
        )
        .route(
            "/api/push/vapid-public-key",
            get(subscriptions::vapid_public_key),
        )
        .route("/api/push/subscribe", post(subscriptions::push_subscribe))
        .route("/login", get(auth::login_page).post(auth::login_post))
        .route("/setup", get(auth::setup_page).post(auth::setup_post))
        .route(
            "/forgot-password",
            get(auth::forgot_password_page).post(auth::forgot_password_post),
        )
        .route(
            "/reset-password",
            get(auth::reset_password_page).post(auth::reset_password_post),
        )
        .route("/logout", post(auth::logout))
        .route("/author", get(pages::author_dashboard))
        .route("/author/stats", get(stats::author_stats_page))
        .route("/author/settings", get(settings::page).post(settings::save))
        .route("/author/settings/test-smtp", post(settings::test_smtp))
        .route(
            "/author/mail-queue/retry",
            post(settings::retry_failed_mail),
        )
        .route(
            "/author/mail-queue/clear",
            post(settings::clear_failed_mail),
        )
        .route("/api/smtp/test", post(settings::test_smtp_api))
        .route(
            "/author/works",
            get(editorial::works_page).post(editorial::create_work),
        )
        .route("/author/works/{id}", get(editorial::work_page))
        .route("/author/works/{id}/update", post(editorial::update_work))
        .route("/author/works/{id}/texts", post(editorial::create_text))
        .route(
            "/author/works/{id}/visibility",
            post(editorial::set_work_visibility),
        )
        .route("/author/works/{id}/trash", post(editorial::trash_work))
        .route("/author/works/{id}/restore", post(editorial::restore_work))
        .route(
            "/author/works/{id}/purge",
            post(editorial::purge_work_route),
        )
        .route("/author/texts/{id}", get(editorial::text_page))
        .route(
            "/author/texts/{id}/compare",
            get(editorial::author_compare_revisions),
        )
        .route("/author/texts/{id}/update", post(editorial::update_text))
        .route(
            "/author/texts/{id}/revisions",
            post(editorial::create_manual_revision),
        )
        .route(
            "/author/texts/{id}/visibility",
            post(editorial::set_text_visibility),
        )
        .route("/author/texts/{id}/trash", post(editorial::trash_text))
        .route(
            "/author/texts/{id}/start-performance",
            post(editorial::start_performance_for_text),
        )
        .route(
            "/author/revisions/{id}/visibility",
            post(editorial::set_revision_visibility),
        )
        .route(
            "/author/revisions/{id}/trash",
            post(editorial::trash_revision),
        )
        .route("/author/texts/{id}/move", post(editorial::move_text))
        .route("/author/texts/{id}/reorder", post(editorial::reorder_text))
        .route(
            "/author/texts/{id}/restore",
            post(editorial::restore_text_route),
        )
        .route(
            "/author/texts/{id}/purge",
            post(editorial::purge_text_route),
        )
        .route(
            "/author/revisions/{id}/restore",
            post(editorial::restore_revision_route),
        )
        .route(
            "/author/revisions/{id}/purge",
            post(editorial::purge_revision_route),
        )
        .route(
            "/author/revisions/{id}/copy-as-current",
            post(editorial::copy_revision_as_current_route),
        )
        .route("/author/trash", get(editorial::trash_page))
        .route("/author/trash/empty", post(editorial::empty_trash))
        .route("/works/{id}", get(editorial::public_work_page))
        .route("/texts/{id}", get(editorial::public_text_page))
        .route(
            "/texts/{id}/revisions/compare",
            get(editorial::public_compare_revisions),
        )
        .route(
            "/texts/{id}/revisions/{revision_id}",
            get(editorial::public_revision_page),
        )
        .route("/author/editor", get(pages::author))
        .route("/replay", get(pages::replay))
        .route("/ws/live", get(ws_handler))
        .route("/performances/new", get(performances::new_performance_page))
        .route(
            "/performances",
            get(performances::performances_page).post(performances::create_performance),
        )
        .route("/performances/{id}", get(performances::performance_page))
        .route(
            "/performances/{id}/text",
            get(performances::performance_text_page),
        )
        .route(
            "/author/performances",
            get(performances::author_performances_page),
        )
        .route(
            "/author/performances/upcoming",
            get(performances::author_upcoming_performances_page),
        )
        .route(
            "/author/performances/past",
            get(performances::author_past_performances_page),
        )
        .route(
            "/author/performances/{id}",
            get(performances::author_performance_page),
        )
        .route(
            "/author/performances/{id}/edit",
            get(performances::edit_performance_page).post(performances::update_performance),
        )
        .route(
            "/author/performances/{id}/start-at-time",
            post(performances::set_start_at_time),
        )
        .route(
            "/author/performances/{id}/auto-open-failed",
            post(performances::report_auto_open_failed),
        )
        .route("/author/upcoming-hero", get(performances::upcoming_hero))
        .route(
            "/author/performances/{id}/start",
            post(performances::start_performance),
        )
        .route(
            "/author/performances/{id}/end",
            post(performances::end_performance),
        )
        .route(
            "/author/performances/{id}/publish",
            post(performances::publish_performance),
        )
        .route(
            "/author/performances/{id}/unpublish",
            post(performances::unpublish_performance),
        )
        .route(
            "/author/performances/{id}/final-text-visibility",
            post(performances::set_final_text_visibility),
        )
        .route(
            "/author/performances/{id}/replay-visibility",
            post(performances::set_replay_visibility),
        )
        .route(
            "/author/performances/{id}/cancel",
            post(performances::cancel_performance),
        )
        .route(
            "/author/performances/{id}/trash",
            post(performances::trash_performance),
        )
        .route(
            "/author/performances/{id}/restore",
            post(performances::restore_performance),
        )
        .route(
            "/author/performances/{id}/purge",
            post(performances::purge_performance),
        )
        .route("/api/performances/{id}", get(performances::performance_api))
        .route(
            "/api/performances/{id}/metrics",
            get(performances::performance_metrics),
        )
        .route(
            "/api/performances/{id}/status",
            get(performances::performance_status_api),
        )
        .route(
            "/api/performances/{id}/events",
            get(performances::performance_events_api),
        )
        .route(
            "/api/performances/{id}/snapshot",
            get(performances::performance_snapshot_api),
        )
        .route(
            "/api/logs/{log_id}/events",
            get(performances::log_events_api),
        )
        .route(
            "/api/logs/{log_id}/snapshot",
            get(performances::log_snapshot_api),
        )
        .nest_service("/static", ServeDir::new(&config.static_dir))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            session_rotation,
        ))
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(state)
}

#[cfg(test)]
mod ws_harness;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::live::{AppState, LiveHub};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sqlx::SqlitePool;
    use std::sync::Arc;
    use tower::ServiceExt;

    async fn test_state() -> AppState {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        AppState {
            db: pool,
            hub: Arc::new(LiveHub::new()),
            config: Config {
                host: "127.0.0.1".into(),
                port: 3000,
                database_url: "sqlite::memory:".into(),
                static_dir: "static".into(),
                cookie_secure: false,
                trust_proxy: false,
                public_base_url: None,
            },
        }
    }

    fn test_router(state: AppState) -> Router {
        router(&state.config.clone(), state)
    }

    #[tokio::test]
    async fn author_dashboard_redirects_when_unauthenticated() {
        let app = test_router(test_state().await);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let loc = res.headers().get("location").unwrap().to_str().unwrap();
        assert_eq!(loc, "/login");
    }

    #[tokio::test]
    async fn author_performance_action_requires_auth_and_csrf() {
        let state = test_state().await;
        let app = test_router(state.clone());

        // No auth -> redirect
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/performances/x/start")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("csrf_token=bad"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        // Authenticated but missing CSRF -> 403
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let token = crate::auth::create_session(
            &state.db,
            &sqlx::query_scalar::<_, String>("SELECT id FROM author")
                .fetch_one(&state.db)
                .await
                .unwrap(),
        )
        .await
        .unwrap();
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/performances/x/start")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::from("csrf_token=bad"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn copy_revision_as_current_requires_auth_csrf_and_creates_revision() {
        let state = test_state().await;
        // seed author/session
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();

        // seed editorial content
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let r1 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "one",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        let _r2 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "two",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();

        // unauth -> redirect
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/revisions/{}/copy-as-current", r1.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("csrf_token=x"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            "/login"
        );

        // auth but bad csrf -> 403
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/revisions/{}/copy-as-current", r1.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::from("csrf_token=bad"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // auth + csrf -> redirect to text and creates new current revision
        let csrf = "csrf-test-token";
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/revisions/{}/copy-as-current", r1.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let loc = res.headers().get("location").unwrap().to_str().unwrap();
        assert_eq!(loc, format!("/author/texts/{}", text.id));

        let revs = crate::editorial_store::list_revisions_for_text(&state.db, &text.id, false)
            .await
            .unwrap();
        assert_eq!(revs.len(), 3);
        let current = revs.iter().find(|r| r.is_current).unwrap();
        assert_eq!(current.content_text, "one");
        assert_eq!(current.source.as_str(), "manual");
    }

    #[tokio::test]
    async fn create_performance_can_link_existing_text() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "My text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let texts_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM texts")
            .fetch_one(&state.db)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let body = format!(
            "title=Perf+One&description=&text_id={}&planned_start_at=&planned_duration_minutes=&target_kind=&target_value=&published=false&visibility=private&csrf_token={}",
            text.id, csrf
        );
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/performances")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let loc = res.headers().get("location").unwrap().to_str().unwrap();
        assert!(loc.starts_with("/author/performances/"));

        let texts_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM texts")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(texts_after, texts_before);

        let perf: (String, Option<String>) =
            sqlx::query_as("SELECT title, text_id FROM performances LIMIT 1")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(perf.0, "Perf One");
        assert_eq!(perf.1.as_deref(), Some(text.id.as_str()));
    }

    #[tokio::test]
    async fn create_performance_auto_creates_text_when_none_selected() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let app = test_router(state.clone());
        let body = format!(
            "title=Auto+Perf&description=desc&text_id=&planned_start_at=&planned_duration_minutes=&target_kind=&target_value=&published=false&visibility=private&csrf_token={}",
            csrf
        );
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/performances")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let counts: (i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM works), (SELECT COUNT(*) FROM texts), (SELECT COUNT(*) FROM performances)",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(counts, (1, 1, 1));

        let perf: (String, Option<String>) =
            sqlx::query_as("SELECT title, text_id FROM performances LIMIT 1")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(perf.0, "Auto Perf");
        assert!(perf.1.is_some());
    }

    #[tokio::test]
    async fn create_performance_rejects_deleted_selected_text() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "My text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_text(&state.db, &text.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let body = format!(
            "title=Perf+One&description=&text_id={}&planned_start_at=&planned_duration_minutes=&target_kind=&target_value=&published=false&visibility=private&csrf_token={}",
            text.id, csrf
        );
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/performances")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        // no new performance should be created for a deleted text
        let perf_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(perf_count, 0);
    }

    #[tokio::test]
    async fn public_text_hides_private_revision_even_when_text_public() {
        let state = test_state().await;
        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Public title",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        // ensure work public (auto-created as public from text)
        assert_eq!(work.visibility.as_str(), "public");
        // create a private revision; effective visibility should hide content
        let _rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "secret",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Private),
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(!html.contains("secret"));
        assert!(html.contains("No public revision available."));
    }

    #[tokio::test]
    async fn public_work_page_hides_private_texts() {
        let state = test_state().await;
        let work = crate::editorial_store::create_work(
            &state.db,
            "Work",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let _pub = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "Public text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let _priv = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "Secret text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/works/{}", work.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Public text"));
        assert!(!html.contains("Secret text"));
    }

    #[tokio::test]
    async fn public_work_page_404_for_private_work() {
        let state = test_state().await;
        let work = crate::editorial_store::create_work(
            &state.db,
            "Private Work",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/works/{}", work.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn public_text_page_404_when_work_is_private() {
        let state = test_state().await;
        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "T",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        crate::editorial_store::set_work_visibility(
            &state.db,
            &work.id,
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn create_performance_rejects_unknown_selected_text() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let app = test_router(state.clone());
        let body = format!(
            "title=Perf+One&description=&text_id=nope&planned_start_at=&planned_duration_minutes=&target_kind=&target_value=&published=false&visibility=private&csrf_token={}",
            csrf
        );
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/performances")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let perf_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(perf_count, 0);
    }

    #[tokio::test]
    async fn public_text_exposes_earlier_public_revision_when_current_is_private() {
        let state = test_state().await;
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Public text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let public_rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "earlier public content",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Public),
        )
        .await
        .unwrap();
        let private_rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "newer private content",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Private),
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(!html.contains("newer private content"));
        assert!(html.contains("No public revision available."));
        assert!(html.contains(&format!("/texts/{}/revisions/{}", text.id, public_rev.id)));
        assert!(!html.contains(&format!("/texts/{}/revisions/{}", text.id, private_rev.id)));

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}/revisions/{}", text.id, public_rev.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("earlier public content"));

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}/revisions/{}", text.id, private_rev.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn public_revision_page_404_for_trashed_or_mismatched_revision() {
        let state = test_state().await;
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Public text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "content",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_revision(&state.db, &rev.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}/revisions/{}", text.id, rev.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        let other_text = crate::editorial_store::create_text(
            &state.db,
            &_work.id,
            "Other",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let live_rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "live content",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/texts/{}/revisions/{}",
                        other_text.id, live_rev.id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn private_performance_log_apis_require_author_session() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();

        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Private".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let event = crate::events::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq: 0,
            t_ms: 10,
            client_ts_ms: None,
            client_seq: None,
            kind: crate::events::EventKind::TextInsert,
            payload: crate::events::EventPayload::TextInsert {
                pos: 0,
                text: "secret".into(),
            },
        };
        crate::events::store::append_event(&state.db, &perf.log_id, &event)
            .await
            .unwrap();
        crate::events::store::save_snapshot(&state.db, &perf.log_id, 0, 10, "secret")
            .await
            .unwrap();

        let endpoints = vec![
            format!("/api/performances/{}", perf.id),
            format!("/api/performances/{}/events", perf.id),
            format!("/api/performances/{}/snapshot", perf.id),
            format!("/api/logs/{}/events", perf.log_id),
            format!("/api/logs/{}/snapshot", perf.log_id),
        ];
        for uri in &endpoints {
            let app = test_router(state.clone());
            let res = app
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "anonymous {uri}");

            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header("cookie", format!("tbp_author={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "author {uri}");
            let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
            let text = String::from_utf8_lossy(&body);
            let expected = if uri.ends_with("/events") || uri.ends_with("/snapshot") {
                "secret"
            } else {
                "Private"
            };
            assert!(text.contains(expected), "body {uri}: {text}");
        }
    }

    #[tokio::test]
    async fn public_performance_log_apis_allow_anonymous() {
        let state = test_state().await;
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let event = crate::events::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq: 0,
            t_ms: 10,
            client_ts_ms: None,
            client_seq: None,
            kind: crate::events::EventKind::TextInsert,
            payload: crate::events::EventPayload::TextInsert {
                pos: 0,
                text: "public content".into(),
            },
        };
        crate::events::store::append_event(&state.db, &perf.log_id, &event)
            .await
            .unwrap();
        crate::events::store::save_snapshot(&state.db, &perf.log_id, 0, 10, "public content")
            .await
            .unwrap();

        for uri in [
            format!("/api/logs/{}/events", perf.log_id),
            format!("/api/logs/{}/snapshot", perf.log_id),
            format!("/api/performances/{}/events", perf.id),
            format!("/api/performances/{}/snapshot", perf.id),
        ] {
            let app = test_router(state.clone());
            let res = app
                .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "public {uri}");
            let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(
                String::from_utf8_lossy(&body).contains("public content"),
                "body {uri}"
            );
        }
    }

    #[tokio::test]
    async fn forgot_password_is_rate_limited() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        for i in 0..6 {
            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/forgot-password")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", format!("tbp_csrf={csrf}"))
                        .body(Body::from(format!("username=alice&csrf_token={csrf}")))
                        .unwrap(),
                )
                .await
                .unwrap();
            let expected = if i < 5 {
                StatusCode::OK
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            assert_eq!(res.status(), expected, "attempt {i}");
        }
    }

    #[tokio::test]
    async fn ws_spectator_cannot_join_private_log() {
        let state = ws_harness::test_state().await;
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Private".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let port = ws_harness::spawn_server(state).await;

        let mut spectator = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        spectator
            .send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let msg = spectator.recv_json().await;
        assert_eq!(msg["type"], "error");
        assert_eq!(msg["message"], "unauthorized");
    }

    #[tokio::test]
    async fn ws_author_events_reach_public_spectator_via_catchup_and_live() {
        let state = ws_harness::test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();
        let port = ws_harness::spawn_server(state).await;
        let cookie = format!("tbp_author={token}");

        let mut author = ws_harness::WsClient::connect(port, &perf.log_id, Some(&cookie)).await;
        author
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        assert_eq!(author.recv_json().await["type"], "hello_ack");

        author
            .send_text(r#"{"type":"author_event","payload":{"type":"text_insert","pos":0,"text":"hello"}}"#)
            .await;
        let first_ack = author.recv_json().await;
        assert_eq!(first_ack["type"], "ack");
        // seq 0 is editor.start emitted when the performance became active
        assert_eq!(first_ack["seq"], 1);

        // Spectator catches up from DB.
        let mut spectator = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        spectator
            .send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let mut caught_text = String::new();
        while caught_text != "hello" {
            let msg = spectator.recv_json_timeout().await;
            if msg["type"] != "event" {
                continue; // spectator-count frames can arrive alongside event frames
            }
            caught_text = msg["event"]["payload"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string();
        }

        // Subsequent author event is broadcast live to spectator.
        author
            .send_text(r#"{"type":"author_event","payload":{"type":"text_insert","pos":5,"text":" world"}}"#)
            .await;
        assert_eq!(author.recv_json().await["type"], "ack");
        loop {
            let live = spectator.recv_json_timeout().await;
            if live["type"] == "event" {
                assert_eq!(live["event"]["payload"]["text"], " world");
                break;
            }
        }
    }

    #[tokio::test]
    async fn ws_rejects_cross_origin_handshake() {
        let state = ws_harness::test_state().await;
        let port = ws_harness::spawn_server(state).await;
        let res = ws_harness::WsClient::connect_with_headers(
            port,
            "live",
            None,
            Some(("Origin", "https://evil.example")),
        )
        .await;
        match res {
            Ok(_) => panic!("cross-origin handshake should be rejected"),
            Err(status) => assert_eq!(status, "HTTP/1.1 403 Forbidden"),
        }
    }

    #[tokio::test]
    async fn ws_author_rejects_unknown_and_trashed_logs() {
        let state = ws_harness::test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "P".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();
        let port = ws_harness::spawn_server(state.clone()).await;
        let cookie = format!("tbp_author={token}");

        let mut unknown = ws_harness::WsClient::connect(port, "no-such-log", Some(&cookie)).await;
        unknown
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        assert_eq!(unknown.recv_json().await["type"], "error");

        crate::performance_store::trash_performance(&state.db, &perf.id)
            .await
            .unwrap();
        let mut trashed = ws_harness::WsClient::connect(port, &perf.log_id, Some(&cookie)).await;
        trashed
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        assert_eq!(trashed.recv_json().await["type"], "error");
    }

    #[tokio::test]
    async fn ws_author_event_retry_is_idempotent_by_event_id() {
        let state = ws_harness::test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Live".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();
        let port = ws_harness::spawn_server(state.clone()).await;
        let cookie = format!("tbp_author={token}");
        let mut author = ws_harness::WsClient::connect(port, &perf.log_id, Some(&cookie)).await;
        author
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        let hello = author.recv_json().await;
        assert_eq!(hello["type"], "hello_ack");

        let msg =
            r#"{"type":"author_event","event_id":"e1","payload":{"type":"cursor_move","pos":0}}"#;
        author.send_text(msg).await;
        let ack1 = author.recv_json().await;
        author.send_text(msg).await;
        let ack2 = author.recv_json().await;
        assert_eq!(ack1["type"], "ack");
        assert_eq!(ack2["type"], "ack");
        assert_eq!(ack1["seq"], ack2["seq"]);

        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM event_log_events WHERE log_id=?1 AND event_id='e1'",
        )
        .bind(&perf.log_id)
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(count, 1);
    }

    async fn start_public_perf_with_author(
        state: &crate::live::AppState,
    ) -> (String, crate::performance::Performance) {
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Live".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();
        (token, perf)
    }

    async fn author_ws_hello(
        port: u16,
        log_id: &str,
        token: &str,
    ) -> (ws_harness::WsClient, serde_json::Value) {
        let cookie = format!("tbp_author={token}");
        let mut author = ws_harness::WsClient::connect(port, log_id, Some(&cookie)).await;
        author
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        let ack = author.recv_json_timeout().await;
        assert_eq!(ack["type"], "hello_ack", "expected hello_ack, got {ack}");
        (author, ack)
    }

    #[tokio::test]
    async fn ws_validates_client_seq_utf16_payloads_and_acks_idempotently() {
        let state = ws_harness::test_state().await;
        let (token, perf) = start_public_perf_with_author(&state).await;
        let port = ws_harness::spawn_server(state.clone()).await;
        let (mut author, hello) = author_ws_hello(port, &perf.log_id, &token).await;
        assert_eq!(hello["last_seq"], 0); // editor_start at seq 0
        assert!(hello["last_client_seq"].is_null());

        // Valid insert with client_seq 0: "A🙂B" has UTF-16 length 4.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-cs0","client_seq":0,"client_ts_ms":11,"payload":{"type":"text_insert","pos":0,"text":"A🙂B"}}"#,
            )
            .await;
        let ack0 = author.recv_json_timeout().await;
        assert_eq!(ack0["type"], "ack", "ack0={ack0}");
        assert_eq!(ack0["seq"], 1);
        assert_eq!(ack0["client_seq"], 0);
        assert!(ack0["t_ms"].as_u64().is_some());

        // Exact retry with same event_id (even before client_seq check) is idempotent.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-cs0","client_seq":0,"payload":{"type":"text_insert","pos":0,"text":"A🙂B"}}"#,
            )
            .await;
        let retry = author.recv_json_timeout().await;
        assert_eq!(retry["type"], "ack");
        assert_eq!(retry["seq"], 1);

        // Gap in client_seq (expected 1, got 5) is rejected with correlated ids and not persisted.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-gap","client_seq":5,"payload":{"type":"text_insert","pos":0,"text":"x"}}"#,
            )
            .await;
        let gap_err = author.recv_json_timeout().await;
        assert_eq!(gap_err["type"], "error");
        assert_eq!(gap_err["client_seq"], 5);
        assert_eq!(gap_err["event_id"], "e-gap");
        assert!(gap_err["message"].as_str().unwrap().contains("gap"));

        // Offset 2 splits the surrogate pair of 🙂 (at UTF-16 indices 1..3, so 2 is inside it).
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-surrogate","client_seq":1,"payload":{"type":"text_insert","pos":2,"text":"!"}}"#,
            )
            .await;
        let sur_err = author.recv_json_timeout().await;
        assert_eq!(sur_err["type"], "error");
        assert_eq!(sur_err["client_seq"], 1);
        assert_eq!(sur_err["event_id"], "e-surrogate");

        // Rejected client_seq 1 was NOT consumed: client can retry expected client_seq 1 cleanly.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-cs1","client_seq":1,"payload":{"type":"text_insert","pos":3,"text":"!"}}"#,
            )
            .await;
        let ack1 = author.recv_json_timeout().await;
        assert_eq!(ack1["type"], "ack", "ack1={ack1}");
        assert_eq!(ack1["seq"], 2);
        assert_eq!(ack1["client_seq"], 1);

        // Out-of-order old client_seq with a fresh event_id is rejected as duplicate/out-of-order.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-old","client_seq":1,"payload":{"type":"cursor_move","pos":0}}"#,
            )
            .await;
        let old_err = author.recv_json_timeout().await;
        assert_eq!(old_err["type"], "error");
        assert_eq!(old_err["client_seq"], 1);

        // Empty text_insert rejected by validate_payload.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-empty","client_seq":2,"payload":{"type":"text_insert","pos":0,"text":""}}"#,
            )
            .await;
        assert_eq!(author.recv_json_timeout().await["type"], "error");

        // editor_end cannot be emitted via WS event channel.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"e-end","client_seq":2,"payload":{"type":"editor_end"}}"#,
            )
            .await;
        assert_eq!(author.recv_json_timeout().await["type"], "error");

        // Spectator caught up to latest seq receives none of the rejected events on the wire.
        let mut spec = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        spec.send_text(r#"{"type":"hello","role":"spectator","last_seq":2}"#)
            .await;
        assert!(
            spec.try_recv_json(std::time::Duration::from_millis(200))
                .await
                .is_some_and(|m| m["type"] == "spectators")
        );
        assert!(
            spec.try_recv_json(std::time::Duration::from_millis(200))
                .await
                .is_none(),
            "rejected events must never be broadcast to spectators"
        );

        let events = crate::events::store::read_events(&state.db, &perf.log_id)
            .await
            .unwrap();
        assert_eq!(events.len(), 3); // editor_start + 2 inserts only
        assert_eq!(events[0].seq, 0);
        assert!(events[1].t_ms >= events[0].t_ms);
        assert!(events[2].t_ms >= events[1].t_ms);
        crate::events::format::validate_log(&crate::events::EventLog::new(events)).unwrap();

        let status = crate::performance_store::get_performance(&state.db, &perf.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.status.as_str(), "active");
    }

    #[tokio::test]
    async fn ws_undo_redo_spectator_counts_and_end_broadcast_work_end_to_end() {
        let state = ws_harness::test_state().await;
        let (token, perf) = start_public_perf_with_author(&state).await;
        let port = ws_harness::spawn_server(state.clone()).await;

        let mut spec1 = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        spec1
            .send_text(r#"{"type":"hello","role":"spectator","last_seq":0}"#)
            .await;
        // Regression: u64::MAX sentinel tag must not be swallowed by seq filtering.
        let first = spec1.recv_json_timeout().await;
        assert_eq!(first["type"], "spectators", "first spectator frame={first}");
        assert_eq!(first["count"], 1);

        let (mut author, _) = author_ws_hello(port, &perf.log_id, &token).await;
        author
            .send_text(
                r#"{"type":"author_event","event_id":"u1","client_seq":0,"payload":{"type":"text_insert","pos":0,"text":"hello world"}}"#,
            )
            .await;
        assert_eq!(author.recv_json_timeout().await["type"], "ack");
        author
            .send_text(
                r#"{"type":"author_event","event_id":"u2","client_seq":1,"payload":{"type":"history_undo","start":5,"end":11,"text":"","cursor":5}}"#,
            )
            .await;
        assert_eq!(author.recv_json_timeout().await["type"], "ack");

        // Second spectator join triggers live spectators-count broadcast to spectator 1.
        let mut spec2 = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        spec2
            .send_text(r#"{"type":"hello","role":"spectator","last_seq":0}"#)
            .await;
        let mut saw_two = false;
        for _ in 0..8 {
            let m = spec1.recv_json_timeout().await;
            if m["type"] == "spectators" && m["count"] == 2 {
                saw_two = true;
                break;
            }
        }
        assert!(saw_two, "spectator 1 never saw concurrent count reach 2");

        // HTTP End endpoint writes monotonic editor_end, sets final_text via strict replay, broadcasts editor_end.
        let csrf = "csrf-end-token";
        let router = super::router(&state.config, state.clone());
        let res = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/end", perf.id))
                    .header("host", "127.0.0.1")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        // Spectator 2 reconnects / catches up and replays whole log deterministically.
        let stored = crate::events::store::read_events(&state.db, &perf.log_id)
            .await
            .unwrap();
        let replayed = crate::events::state::replay(&stored).unwrap();
        assert_eq!(replayed.text, "hello");
        let last_ev = stored.last().unwrap();
        assert_eq!(last_ev.kind, crate::events::EventKind::EditorEnd);
        for w in stored.windows(2) {
            assert!(w[1].t_ms >= w[0].t_ms, "t_ms must be non-decreasing");
            assert_eq!(w[1].seq, w[0].seq + 1);
        }
        let finished = crate::performance_store::get_performance(&state.db, &perf.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(finished.status.as_str(), "completed");
        assert_eq!(finished.final_text.as_deref(), Some("hello"));

        // Spectator 1 receives editor_end broadcast over the live socket.
        let mut got_end = false;
        for _ in 0..10 {
            let m = spec1.recv_json_timeout().await;
            if m["type"] == "event" && m["event"]["kind"] == "editor_end" {
                got_end = true;
                break;
            }
        }
        assert!(
            got_end,
            "spectator 1 did not receive live editor_end broadcast"
        );
    }

    #[tokio::test]
    async fn ws_author_disconnect_does_not_end_performance_and_can_reconnect() {
        let state = ws_harness::test_state().await;
        let (token, perf) = start_public_perf_with_author(&state).await;
        let port = ws_harness::spawn_server(state.clone()).await;

        let (mut author1, h1) = author_ws_hello(port, &perf.log_id, &token).await;
        assert!(h1["last_client_seq"].is_null());
        author1
            .send_text(
                r#"{"type":"author_event","event_id":"d1","client_seq":0,"payload":{"type":"text_insert","pos":0,"text":"draft"}}"#,
            )
            .await;
        assert_eq!(author1.recv_json_timeout().await["type"], "ack");
        // Close browser window / drop connection.
        author1.close().await;

        // Performance remains active on the server.
        let p_mid = crate::performance_store::get_performance(&state.db, &perf.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(p_mid.status.as_str(), "active");

        // Reconnect: hello_ack reports durable last_client_seq; next client_seq continues cleanly.
        let (mut author2, h2) = author_ws_hello(port, &perf.log_id, &token).await;
        assert_eq!(h2["last_client_seq"], 0);
        author2
            .send_text(
                r#"{"type":"author_event","event_id":"d2","client_seq":1,"payload":{"type":"text_insert","pos":5,"text":"!"}}"#,
            )
            .await;
        let ack = author2.recv_json_timeout().await;
        assert_eq!(ack["type"], "ack", "reconnect ack={ack}");
        assert_eq!(ack["client_seq"], 1);
        let p_after = crate::performance_store::get_performance(&state.db, &perf.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(p_after.status.as_str(), "active");
    }

    #[tokio::test]
    async fn setup_post_is_rate_limited() {
        let state = test_state().await;
        let csrf = "csrf-test-token";
        let body = format!(
            "username=alice&password=short&password_confirm=short&email=a%40b.c&public_name=Alice&site_name=Site&csrf_token={csrf}"
        );
        let app = test_router(state);
        for _ in 0..10 {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/setup")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", format!("tbp_csrf={csrf}"))
                        .body(Body::from(body.clone()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK); // validation error page
        }
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/setup")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn subscribe_rejects_private_performance_and_is_rate_limited() {
        let state = test_state().await;
        enable_dummy_smtp(&state.db).await;
        let private = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Private".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let public = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let csrf = "csrf-test-token";
        let post = |state: AppState, body: String| async move {
            let app = test_router(state);
            app.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
        };

        let res = post(
            state.clone(),
            format!(
                "email=fan%40example.com&performance_id={}&csrf_token={csrf}",
                private.id
            ),
        )
        .await;
        assert_eq!(res, StatusCode::NOT_FOUND);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 0);

        for i in 0..4 {
            let res = post(
                state.clone(),
                format!(
                    "email=fan%40example.com&performance_id={}&csrf_token={csrf}",
                    public.id
                ),
            )
            .await;
            let expected = if i < 3 {
                StatusCode::SEE_OTHER
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            assert_eq!(res, expected, "subscribe attempt {i}");
        }
    }

    async fn enable_dummy_smtp(db: &sqlx::SqlitePool) {
        sqlx::query(
            "UPDATE site_settings SET smtp_host='127.0.0.1', smtp_port=1, smtp_from='site@example.com', smtp_tls='none' WHERE id=1",
        )
        .execute(db)
        .await
        .unwrap();
    }

    fn valid_push_json(endpoint: &str) -> serde_json::Value {
        use base64::Engine;
        let p256dh = crate::push::generate_vapid().unwrap().public;
        let auth = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([7u8; 16]);
        serde_json::json!({"endpoint": endpoint, "p256dh": p256dh, "auth": auth})
    }

    #[tokio::test]
    async fn push_subscribe_validates_input_and_rate_limits() {
        let state = test_state().await;
        let csrf = "csrf-test-token";
        let post = |state: AppState, body: serde_json::Value, with_csrf: bool| async move {
            let app = test_router(state);
            let mut b = Request::builder()
                .method("POST")
                .uri("/api/push/subscribe")
                .header("content-type", "application/json");
            if with_csrf {
                b = b
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .header("x-csrf-token", csrf);
            }
            app.oneshot(b.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap()
                .status()
        };
        let valid = valid_push_json("https://push.example/1");
        // CSRF required on push subscriptions.
        assert_eq!(
            post(state.clone(), valid.clone(), false).await,
            StatusCode::FORBIDDEN
        );
        // Oversized / non-HTTPS / private-IP / invalid-key endpoints are rejected.
        for bad in [
            serde_json::json!({"endpoint": "x".repeat(3000), "p256dh": valid["p256dh"], "auth": valid["auth"]}),
            valid_push_json("http://push.example.com/insecure"),
            valid_push_json("https://127.0.0.1/push"),
            valid_push_json("https://localhost/push"),
            serde_json::json!({"endpoint": "https://push.example/2", "p256dh": "k", "auth": "a"}),
        ] {
            assert_eq!(
                post(state.clone(), bad, true).await,
                StatusCode::BAD_REQUEST
            );
        }
        // Per-endpoint limit (10 per 15 min).
        for i in 0..11 {
            let res = post(state.clone(), valid.clone(), true).await;
            let expected = if i < 10 {
                StatusCode::OK
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            assert_eq!(res, expected, "push attempt {i}");
        }
        // IP-wide push bucket (30 per 15 min, after 1 already consumed above = 31 total).
        let mut saw_429 = false;
        for i in 0..35 {
            let res = post(
                state.clone(),
                valid_push_json(&format!("https://push.example/ip-{i}")),
                true,
            )
            .await;
            if res == StatusCode::TOO_MANY_REQUESTS {
                assert_eq!(i, 20, "expected 20 remaining IP-wide slots after 10 used");
                saw_429 = true;
                break;
            }
            assert_eq!(res, StatusCode::OK);
        }
        assert!(
            saw_429,
            "IP-wide push rate limit must trip even across distinct endpoints"
        );
    }

    #[tokio::test]
    async fn double_opt_in_unsubscribe_and_token_scope_separation_flow() {
        let state = test_state().await;
        enable_dummy_smtp(&state.db).await;
        let csrf = "csrf-test-token";
        let app = test_router(state.clone());
        let public = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public show".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(true),
                text_id: None,
            },
        )
        .await
        .unwrap();

        async fn post_sub(
            app: Router,
            email: &str,
            perf: Option<&str>,
            csrf: &str,
        ) -> axum::response::Response {
            let body = format!(
                "email={}&performance_id={}&csrf_token={csrf}",
                urlencoding(email),
                urlencoding(perf.unwrap_or(""))
            );
            app.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
        }

        fn urlencoding(s: &str) -> String {
            s.replace('@', "%40").replace('/', "%2F")
        }

        // Subscribe to a specific performance.
        let res = post_sub(app.clone(), "fan@example.com", Some(&public.id), csrf).await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let row = sqlx::query(
            "SELECT kind, performance_id, confirmed, confirm_token, unsubscribe_token FROM subscriptions WHERE email='fan@example.com' AND unsubscribed_at IS NULL",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        use sqlx::Row;
        let kind: String = row.get("kind");
        assert_eq!(kind, "performance");
        assert_eq!(row.get::<i64, _>("confirmed"), 0);
        let confirm_tok: String = row.get::<Option<String>, _>("confirm_token").unwrap();
        let unsub_tok: String = row.get::<Option<String>, _>("unsubscribe_token").unwrap();
        assert!(confirm_tok.starts_with("ct_"));
        assert_ne!(confirm_tok, unsub_tok);

        // GET confirm page never confirms (link-scanner safe) and has no-store.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(&format!("/subscribe/confirm?token={confirm_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            res.headers()
                .get("referrer-policy")
                .and_then(|v| v.to_str().ok()),
            Some("no-referrer")
        );
        let confirmed: i64 =
            sqlx::query_scalar("SELECT confirmed FROM subscriptions WHERE email='fan@example.com'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(confirmed, 0, "GET must not mutate subscription state");

        // Cross-token confusion is impossible: unsubscribe token cannot confirm.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe/confirm")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={unsub_tok}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Confirmation token cannot unsubscribe either.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/unsubscribe")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={confirm_tok}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK); // uniform page
        let active_unsub: Option<String> = sqlx::query_scalar(
            "SELECT unsubscribed_at FROM subscriptions WHERE email='fan@example.com'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(active_unsub.is_none(), "confirm token must not unsubscribe");

        // Real POST confirmation consumes single-use token.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe/confirm")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={confirm_tok}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let confirmed: i64 =
            sqlx::query_scalar("SELECT confirmed FROM subscriptions WHERE email='fan@example.com'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(confirmed, 1);
        let ct_after: Option<String> = sqlx::query_scalar(
            "SELECT confirm_token FROM subscriptions WHERE email='fan@example.com'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(ct_after.is_none(), "confirm token cleared after use");

        // Replay of consumed confirm token fails.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe/confirm")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={confirm_tok}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Subscribing again while already confirmed does not create duplicate rows.
        let res = post_sub(app.clone(), "fan@example.com", Some(&public.id), csrf).await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions WHERE email='fan@example.com'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(count, 1);

        // GET unsubscribe does not unsubscribe (scanner-safe).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(&format!("/unsubscribe?token={unsub_tok}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let still_active: Option<String> = sqlx::query_scalar(
            "SELECT unsubscribed_at FROM subscriptions WHERE email='fan@example.com'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(still_active.is_none());

        // RFC 8058 one-click POST (?token=... + body List-Unsubscribe=One-Click) works.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(&format!("/unsubscribe?token={unsub_tok}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("List-Unsubscribe=One-Click"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let unsub_at: Option<String> = sqlx::query_scalar("SELECT unsubscribed_at FROM subscriptions WHERE email='fan@example.com' AND unsubscribed_at IS NOT NULL")
            .fetch_optional(&state.db)
            .await
            .unwrap()
            .flatten();
        assert!(unsub_at.is_some(), "one-click POST must unsubscribe");

        // Resubscribing after unsubscribe creates a fresh active row without colliding.
        let res = post_sub(app.clone(), "fan@example.com", Some(&public.id), csrf).await;
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let active_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions WHERE email='fan@example.com' AND unsubscribed_at IS NULL")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let total_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions WHERE email='fan@example.com'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(active_count, 1);
        assert_eq!(total_count, 2);

        // Also subscribe the same address to "all" (confirmed) and verify that
        // unsubscribing with ONE link unsubscribes BOTH lists.
        let now_s = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        sqlx::query(
            "INSERT INTO subscriptions (id, email, kind, performance_id, created_at, confirmed, unsubscribe_token, confirm_token) VALUES ('allrow1', 'fan@example.com', 'all', NULL, ?1, 1, 'all_unsub_token_123', NULL)",
        )
        .bind(&now_s)
        .execute(&state.db)
        .await
        .unwrap();
        let new_unsub_tok: String = sqlx::query_scalar("SELECT unsubscribe_token FROM subscriptions WHERE email='fan@example.com' AND unsubscribed_at IS NULL")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/unsubscribe")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("token={new_unsub_tok}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let still_active_all: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions WHERE email='fan@example.com' AND unsubscribed_at IS NULL")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(
            still_active_all, 0,
            "unsubscribe must stop all lists for that email"
        );
    }

    #[tokio::test]
    async fn mail_queue_admin_actions_require_auth_csrf_and_manage_dead_letters() {
        let state = test_state().await; // SMTP unconfigured -> background drain is a no-op
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        // Insert one dead letter and one pending message.
        crate::mail::enqueue_mail(&state.db, "a@example.com", "S1", "B1", None)
            .await
            .unwrap();
        crate::mail::enqueue_mail(&state.db, "b@example.com", "S2", "B2", None)
            .await
            .unwrap();
        sqlx::query("UPDATE mail_queue SET attempts=5 WHERE to_email='a@example.com'")
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            crate::mail::mail_queue_counts(&state.db).await.unwrap(),
            (1, 1)
        );

        let app = test_router(state.clone());
        // Unauthenticated POST redirects to login.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/mail-queue/retry")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").and_then(|v| v.to_str().ok()),
            Some("/login")
        );

        // Wrong CSRF rejected with 403.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/mail-queue/retry")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("csrf_token=wrong"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            crate::mail::mail_queue_counts(&state.db).await.unwrap(),
            (1, 1)
        );

        // Settings page shows queue counts.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/author/settings")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        let html = String::from_utf8(html.to_vec()).unwrap();
        assert!(html.contains("Pending or retrying: 1 · Failed permanently: 1"));

        // Authenticated + CSRF retry resets dead letter to pending.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/mail-queue/retry")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            crate::mail::mail_queue_counts(&state.db).await.unwrap(),
            (2, 0)
        );

        // Push it back to dead and clear via HTTP.
        sqlx::query("UPDATE mail_queue SET attempts=5 WHERE to_email='a@example.com'")
            .execute(&state.db)
            .await
            .unwrap();
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/mail-queue/clear")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            crate::mail::mail_queue_counts(&state.db).await.unwrap(),
            (1, 0)
        );
    }

    #[tokio::test]
    async fn subscribe_requires_configured_smtp_expires_tokens_and_limits_ip_wide() {
        // 1) Without SMTP, refuse rather than storing unconfirmable dead rows.
        let unconfigured = test_state().await;
        let app = test_router(unconfigured.clone());
        let csrf = "csrf-test-token";
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "email=fan%40example.com&csrf_token={csrf}"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subscriptions")
            .fetch_one(&unconfigured.db)
            .await
            .unwrap();
        assert_eq!(count, 0);

        // 2) Expired confirm token (older than 72h) is rejected.
        let state = test_state().await;
        enable_dummy_smtp(&state.db).await;
        let old = (time::OffsetDateTime::now_utc() - time::Duration::hours(73))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        sqlx::query(
            "INSERT INTO subscriptions (id, email, kind, performance_id, created_at, confirmed, unsubscribe_token, confirm_token) VALUES ('exp1', 'old@example.com', 'all', NULL, ?1, 0, 'ut_expired_token', 'ct_expiredtoken123')",
        )
        .bind(&old)
        .execute(&state.db)
        .await
        .unwrap();
        let app = test_router(state.clone());
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/subscribe/confirm")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("token=ct_expiredtoken123"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let confirmed: i64 =
            sqlx::query_scalar("SELECT confirmed FROM subscriptions WHERE id='exp1'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(confirmed, 0);

        // 3) IP-wide subscribe bucket (20 per 15 min) blocks email rotation from one IP.
        let mut last_status = StatusCode::OK;
        for i in 0..21 {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/subscribe")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", format!("tbp_csrf={csrf}"))
                        .body(Body::from(format!(
                            "email=user{i}%40example.com&csrf_token={csrf}"
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            last_status = res.status();
            if i < 20 {
                assert_eq!(last_status, StatusCode::SEE_OTHER, "email {i}");
            }
        }
        assert_eq!(last_status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn purge_trashed_work_requires_auth_and_removes_only_trashed() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "hello",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_work(&state.db, &work.id)
            .await
            .unwrap();

        // unauth -> redirect
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/works/{}/purge", work.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("csrf_token=x"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        // authed + csrf -> purged
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/works/{}/purge", work.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let work_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let text_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM texts")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let rev_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM revisions")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!((work_count, text_count, rev_count), (0, 0, 0));

        // cannot purge non-trashed item
        let (work2, _text2) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Live",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/works/{}/purge", work2.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let work2_exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE id=?1")
            .bind(&work2.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(work2_exists, 1);
    }

    #[tokio::test]
    async fn public_text_page_lists_only_public_linked_performances() {
        let state = test_state().await;
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Public text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let public = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public perf".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let _private = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Private perf".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8_lossy(
            &axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .to_string();
        assert!(body.contains("Public perf"));
        assert!(!body.contains("Private perf"));
        assert!(body.contains(&format!("/performances/{}", public.id)));
    }

    #[tokio::test]
    async fn purge_text_and_revision_routes_require_trash_state() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "hello",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();

        // cannot purge live revision
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/revisions/{}/purge", rev.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // trash + purge revision
        crate::editorial_store::trash_revision(&state.db, &rev.id)
            .await
            .unwrap();
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/revisions/{}/purge", rev.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let rev_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM revisions")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(rev_count, 0);

        // cannot purge live text
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/purge", text.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        crate::editorial_store::trash_text(&state.db, &text.id)
            .await
            .unwrap();
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/purge", text.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let text_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM texts")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(text_count, 0);
    }

    #[tokio::test]
    async fn purge_performance_route_requires_auth_csrf_and_trash_state() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "P".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/purge", perf.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        crate::performance_store::trash_performance(&state.db, &perf.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/author/trash")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8_lossy(
            &axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .to_string();
        assert!(body.contains("Trashed performances"));
        assert!(body.contains(&format!("/author/performances/{}/purge", perf.id)));

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/purge", perf.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn update_work_and_text_routes_require_auth_csrf_and_persist() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let work = crate::editorial_store::create_work(
            &state.db,
            "Old W",
            "old",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let text = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "Old T",
            "old",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/works/{}/update", work.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&title=New+W&description=desc+w"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/update", text.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&title=New+T&description=desc+t"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let w = crate::editorial_store::get_work(&state.db, &work.id)
            .await
            .unwrap()
            .unwrap();
        let t = crate::editorial_store::get_text(&state.db, &text.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(w.title, "New W");
        assert_eq!(w.description, "desc w");
        assert_eq!(t.title, "New T");
        assert_eq!(t.description, "desc t");
    }

    #[tokio::test]
    async fn move_text_route_requires_auth_csrf_and_moves_text() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let w1 = crate::editorial_store::create_work(
            &state.db,
            "W1",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let w2 = crate::editorial_store::create_work(
            &state.db,
            "W2",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let text = crate::editorial_store::create_text(
            &state.db,
            &w1.id,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/move", text.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&new_work_id={}",
                        w2.id
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let moved = crate::editorial_store::get_text(&state.db, &text.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(moved.work_id, w2.id);
    }

    #[tokio::test]
    async fn settings_save_persists_new_revision_default_visibility() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let body = format!(
            "csrf_token={csrf}&username=alice&email=a%40b.c&public_name=Alice&site_name=Site&time_format=iso&timezone=UTC&smtp_host=&smtp_port=587&smtp_username=&smtp_password=&smtp_from=&smtp_tls=starttls&show_repo_link=true&new_revision_default_visibility=private"
        );
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/settings")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let v: String = sqlx::query_scalar(
            "SELECT new_revision_default_visibility FROM site_settings WHERE id=1",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(v, "private");
    }

    #[tokio::test]
    async fn empty_trash_purges_editorial_items_and_trashed_performances() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let work = crate::editorial_store::create_work(
            &state.db,
            "W",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let text = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let rev = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "c",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_work(&state.db, &work.id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "P".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();
        crate::performance_store::trash_performance(&state.db, &perf.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/trash/empty")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let w: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works WHERE id=?1")
            .bind(&work.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        let t: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM texts WHERE id=?1")
            .bind(&text.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        let r: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM revisions WHERE id=?1")
            .bind(&rev.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        let p: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE id=?1")
            .bind(&perf.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!((w, t, r, p), (0, 0, 0, 0));
    }

    #[tokio::test]
    async fn editorial_trash_cascade_hides_and_restores_performances_per_spec() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Trashed Text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Cascade Perf".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(true),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        // Public performance page is visible before trashing.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/performances/{}", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Work page warns about cascading texts, revisions and performances (§7.1).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/author/works/{}", work.id))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("associated performances"), "{html}");

        // Trash the text via HTTP: associated performance moves to trash too (§7.2).
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/trash", text.id))
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let p_after = crate::performance_store::get_performance(&state.db, &perf.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            p_after.status,
            crate::performance::PerformanceStatus::Trashed
        );
        // Hidden from public readers while in trash.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/performances/{}", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Trash page hides individual restore for cascade-trashed performance.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/author/trash")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Restore its text first"));
        assert!(!html.contains(&format!("/author/performances/{}/restore", perf.id)));

        // Individual restore endpoint also rejects it.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/restore", perf.id))
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Restoring the text restores the performance and its public visibility.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/restore", text.id))
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/performances/{}", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn author_revision_comparison_requires_auth_renders_diff_and_checks_scope() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();

        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Diff Text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let r1 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "the quick brown fox\nline two\n",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Private),
        )
        .await
        .unwrap();
        let r2 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "the quick <script>alert(1)</script> fox\nline two\nnew line\n",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Private),
        )
        .await
        .unwrap();

        let (_w2, other_text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Other Text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let other_rev = crate::editorial_store::create_revision(
            &state.db,
            &other_text.id,
            "unrelated",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());

        // Unauthenticated GET redirects to login.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/author/texts/{}/compare?from={}&to={}",
                        text.id, r1.id, r2.id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        // Author diff renders additions/deletions and escapes HTML content.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/author/texts/{}/compare?from={}&to={}",
                        text.id, r1.id, r2.id
                    ))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(axum::http::header::CACHE_CONTROL)
                .unwrap(),
            "no-store"
        );
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("diff-table"), "{html}");
        assert!(html.contains("seg-del\">brown</span>"), "{html}");
        assert!(html.contains("Compare “From”") || html.contains("Restore “From” as new current"));
        assert!(!html.contains("<script>alert(1)"), "XSS escaped: {html}");
        assert!(
            html.contains("&#60;script&#62;") || html.contains("&lt;script&gt;"),
            "escaped script tag present: {html}"
        );

        // Default (no query params) compares previous revision to current.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/author/texts/{}/compare", text.id))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Revision from another text is rejected with 404.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/author/texts/{}/compare?from={}&to={}",
                        text.id, other_rev.id, r2.id
                    ))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Trashed revision is not selectable either.
        crate::editorial_store::trash_revision(&state.db, &r1.id)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/author/texts/{}/compare?from={}&to={}",
                        text.id, r1.id, r2.id
                    ))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Text detail page links to comparison.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/author/texts/{}", text.id))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(
            String::from_utf8_lossy(&body).contains(&format!("/author/texts/{}/compare", text.id))
        );
    }

    #[tokio::test]
    async fn public_revision_comparison_never_leaks_private_revisions() {
        let state = test_state().await;
        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Public Diff",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let r1 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "first public version\n",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Public),
        )
        .await
        .unwrap();
        let r2 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "TOP_SECRET_PRIVATE_DRAFT_CONTENT\n",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Private),
        )
        .await
        .unwrap();
        let r3 = crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "third public version\n",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Public),
        )
        .await
        .unwrap();
        // Make the PRIVATE revision r2 itself current (spec §6.4 scenario),
        // without creating a new public copy.
        sqlx::query("UPDATE revisions SET is_current=0 WHERE text_id=?1")
            .bind(&text.id)
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("UPDATE revisions SET is_current=1 WHERE id=?1")
            .bind(&r2.id)
            .execute(&state.db)
            .await
            .unwrap();
        sqlx::query("UPDATE texts SET current_revision_id=?1 WHERE id=?2")
            .bind(&r2.id)
            .bind(&text.id)
            .execute(&state.db)
            .await
            .unwrap();

        let app = test_router(state.clone());

        // Default public comparison compares newest public to previous public; no private leak.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}/revisions/compare", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(!html.contains("TOP_SECRET_PRIVATE_DRAFT_CONTENT"), "{html}");
        assert!(
            !html.contains(&r2.id),
            "private revision id not in selector: {html}"
        );
        assert!(
            html.contains(">first</span>") && html.contains(">third</span>"),
            "{html}"
        );

        // Explicit public pair works.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/texts/{}/revisions/compare?from={}&to={}",
                        text.id, r1.id, r3.id
                    ))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("seg-del\">first</span>") || html.contains("seg-ins\">third</span>"));
        assert!(!html.contains("TOP_SECRET_PRIVATE_DRAFT_CONTENT"));

        // Explicit private revision ID returns 404 and never reveals content.
        for uri in [
            format!(
                "/texts/{}/revisions/compare?from={}&to={}",
                text.id, r2.id, r3.id
            ),
            format!(
                "/texts/{}/revisions/compare?from={}&to={}",
                text.id, r1.id, r2.id
            ),
        ] {
            let res = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND);
            let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap();
            assert!(!String::from_utf8_lossy(&body).contains("TOP_SECRET_PRIVATE_DRAFT_CONTENT"));
        }

        // Public pages link to comparison.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains("Compare public revisions"));

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}/revisions/{}", text.id, r1.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains("Compare with latest public revision"));

        // Making the work private hides the comparison entirely.
        crate::editorial_store::set_work_visibility(
            &state.db,
            &work.id,
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/texts/{}/revisions/compare", text.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn trusted_proxy_isolates_rate_limits_per_client_ip() {
        let mut state = test_state().await;
        state.config.trust_proxy = true;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let body = format!("username=alice&password=wrong&csrf_token={csrf}");
        let app = test_router(state);
        for ip in ["203.0.113.1", "203.0.113.2"] {
            let mut statuses = Vec::new();
            for _ in 0..11 {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri("/login")
                            .header("content-type", "application/x-www-form-urlencoded")
                            .header("cookie", format!("tbp_csrf={csrf}"))
                            .header("x-forwarded-for", ip)
                            .body(Body::from(body.clone()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                statuses.push(res.status());
            }
            assert_eq!(&statuses[..10], &[StatusCode::OK; 10]); // login error page
            assert_eq!(statuses[10], StatusCode::TOO_MANY_REQUESTS);
        }
    }

    #[tokio::test]
    async fn trash_page_shows_parent_titles_and_hides_independent_restore() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let work = crate::editorial_store::create_work(
            &state.db,
            "Parent Work",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let text = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "Child Text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_work(&state.db, &work.id)
            .await
            .unwrap();

        let app = test_router(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/author/trash")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("Parent Work"));
        assert!(html.contains("Child Text (work Parent Work)"));
        assert!(html.contains("Restore its work first"));
        assert!(!html.contains(&format!("/author/texts/{}/restore", text.id)));
    }

    #[tokio::test]
    async fn responses_include_basic_security_headers() {
        let state = test_state().await;
        let app = test_router(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.headers().get("x-content-type-options").unwrap(),
            "nosniff"
        );
        assert_eq!(res.headers().get("x-frame-options").unwrap(), "DENY");
        assert_eq!(res.headers().get("referrer-policy").unwrap(), "same-origin");
        assert_eq!(
            res.headers().get("content-security-policy").unwrap(),
            "frame-ancestors 'none'; base-uri 'self'; object-src 'none'"
        );
        assert!(res.headers().get("cache-control").is_none());
    }

    #[tokio::test]
    async fn private_and_authenticated_routes_disable_shared_caching() {
        let state = test_state().await;
        for (uri, cookie, expected_cache) in [
            ("/login", None, Some("no-store")),
            ("/author", None, Some("no-store")),
            ("/author", Some("tbp_author=tok"), Some("no-store")),
            ("/api/logs/whatever/events", None, Some("no-store")),
            ("/health", Some("tbp_author=tok"), Some("private, no-cache")),
            ("/health", None, None),
        ] {
            let app = test_router(state.clone());
            let mut b = Request::builder().uri(uri);
            if let Some(c) = cookie {
                b = b.header("cookie", c);
            }
            let res = app.oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
            let got = res
                .headers()
                .get("cache-control")
                .map(|v| v.to_str().unwrap().to_string());
            assert_eq!(
                got.as_deref(),
                expected_cache,
                "uri={uri} cookie={cookie:?}"
            );
        }
    }

    #[tokio::test]
    async fn reset_password_consumes_token_once_and_revokes_sessions_and_tokens() {
        let state = test_state().await;
        crate::auth::create_author(
            &state.db,
            "alice",
            "old-secret-pass",
            "a@b.c",
            "Alice",
            "Site",
        )
        .await
        .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let s1 = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let s2 = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let now = time::OffsetDateTime::now_utc();
        let exp = (now + time::Duration::minutes(30))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        for tok in ["reset-tok-1", "reset-tok-2"] {
            sqlx::query("INSERT INTO password_reset_tokens (token, author_id, created_at, expires_at, used_at) VALUES (?1,?2,?3,?4,NULL)")
                .bind(tok)
                .bind(&author_id)
                .bind((now - time::Duration::minutes(1)).format(&time::format_description::well_known::Rfc3339).unwrap())
                .bind(&exp)
                .execute(&state.db)
                .await
                .unwrap();
        }
        let csrf = "csrf-test-token";

        // Invalid token does not redirect or change password.
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/reset-password")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&token=bogus-token&password=new-secret-123"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // Valid token succeeds, revokes sessions and all other reset tokens.
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/reset-password")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={s2}; tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&token=reset-tok-1&password=new-secret-123"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let cookies: Vec<String> = res
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok().map(|s| s.to_string()))
            .collect();
        assert!(cookies.iter().any(|c| c.starts_with("tbp_author=;")));

        assert!(
            crate::auth::verify_login(&state.db, "alice", "old-secret-pass")
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            crate::auth::verify_login(&state.db, "alice", "new-secret-123")
                .await
                .unwrap()
                .is_some()
        );
        let remaining_sessions: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM author_sessions")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(remaining_sessions, 0);
        let token2_used: Option<String> = sqlx::query_scalar(
            "SELECT used_at FROM password_reset_tokens WHERE token='reset-tok-2'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(token2_used.is_some());
        let _ = s1;

        // Replaying the same token is rejected and cannot overwrite the password again.
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/reset-password")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&token=reset-tok-1&password=attacker-pass-999"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            crate::auth::verify_login(&state.db, "alice", "new-secret-123")
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            crate::auth::verify_login(&state.db, "alice", "attacker-pass-999")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn reset_password_is_rate_limited() {
        let state = test_state().await;
        let csrf = "csrf-test-token";
        for i in 0..21 {
            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/reset-password")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", format!("tbp_csrf={csrf}"))
                        .body(Body::from(format!(
                            "csrf_token={csrf}&token=nonexistent&password=password123"
                        )))
                        .unwrap(),
                )
                .await
                .unwrap();
            let expected = if i < 20 {
                StatusCode::OK
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            assert_eq!(res.status(), expected, "attempt {i}");
        }
    }

    #[tokio::test]
    async fn settings_password_change_revokes_other_sessions_and_rotates_cookie() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let current_token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let other_token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        sqlx::query("INSERT INTO password_reset_tokens (token, author_id, created_at, expires_at, used_at) VALUES ('pending-tok',?1,'2026-01-01T00:00:00Z','2999-01-01T00:00:00Z',NULL)")
            .bind(&author_id)
            .execute(&state.db)
            .await
            .unwrap();

        let csrf = "csrf-test-token";
        let body = format!(
            "csrf_token={csrf}&username=alice&email=a%40b.c&public_name=Alice&site_name=Site&current_password=secret-pass&new_password=fresh-secret-456&new_password_confirm=fresh-secret-456&time_format=iso&timezone=UTC&smtp_host=&smtp_port=587&smtp_username=&smtp_password=&smtp_from=&smtp_tls=starttls&new_revision_default_visibility=inherit_text&public_base_url=https%3A%2F%2Fsite.example"
        );
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/settings")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header(
                        "cookie",
                        format!("tbp_author={current_token}; tbp_csrf={csrf}"),
                    )
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let cookies: Vec<String> = res
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok().map(|s| s.to_string()))
            .collect();
        assert!(cookies.iter().any(|c| c.starts_with("tbp_author=")
            && !c.contains(&current_token)
            && !c.starts_with("tbp_author=;")));

        let sessions: Vec<String> = sqlx::query_scalar("SELECT token FROM author_sessions")
            .fetch_all(&state.db)
            .await
            .unwrap();
        assert_eq!(sessions.len(), 1);
        assert_ne!(sessions[0], current_token);
        assert_ne!(sessions[0], other_token);
        let used: Option<String> = sqlx::query_scalar(
            "SELECT used_at FROM password_reset_tokens WHERE token='pending-tok'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert!(used.is_some());
        assert!(
            crate::auth::verify_login(&state.db, "alice", "fresh-secret-456")
                .await
                .unwrap()
                .is_some()
        );
        let base_url: String =
            sqlx::query_scalar("SELECT public_base_url FROM site_settings WHERE id=1")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(base_url, "https://site.example");

        // Invalid public_base_url is rejected.
        let bad_body = "csrf_token=csrf-test-token&username=alice&email=a%40b.c&public_name=Alice&site_name=Site&time_format=iso&timezone=UTC&smtp_host=&smtp_port=587&smtp_username=&smtp_password=&smtp_from=&smtp_tls=starttls&public_base_url=https%3A%2F%2Fevil.example%2F%3Fq%3D1";
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/settings")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header(
                        "cookie",
                        format!("tbp_author={}; tbp_csrf={csrf}", sessions[0]),
                    )
                    .body(Body::from(bad_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let loc = res.headers().get("location").unwrap().to_str().unwrap();
        assert!(loc.contains("err=base_url"));
    }

    #[tokio::test]
    async fn public_base_url_resolution_priority_and_proxy_trust() {
        let state = test_state().await;
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("host", "site.example:8080".parse().unwrap());
        assert_eq!(
            crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await,
            "http://site.example:8080"
        );

        // Forwarded headers are ignored when trust_proxy is disabled.
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        headers.insert("x-forwarded-host", "evil.example".parse().unwrap());
        assert_eq!(
            crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await,
            "http://site.example:8080"
        );

        let mut proxied_cfg = state.config.clone();
        proxied_cfg.trust_proxy = true;
        assert_eq!(
            crate::base_url::resolve_public_base_url(&state.db, &proxied_cfg, &headers).await,
            "https://evil.example"
        );

        headers.insert("x-forwarded-proto", "https, http".parse().unwrap());
        assert_eq!(
            crate::base_url::resolve_public_base_url(&state.db, &proxied_cfg, &headers).await,
            "https://evil.example"
        );

        // Stored setting beats request headers; env config beats stored setting.
        sqlx::query(
            "UPDATE site_settings SET public_base_url='https://stored.example/' WHERE id=1",
        )
        .execute(&state.db)
        .await
        .unwrap();
        assert_eq!(
            crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await,
            "https://stored.example"
        );
        let mut env_cfg = state.config.clone();
        env_cfg.public_base_url = Some("https://env.example/base/".into());
        assert_eq!(
            crate::base_url::resolve_public_base_url(&state.db, &env_cfg, &headers).await,
            "https://env.example/base"
        );
    }

    #[tokio::test]
    async fn feeds_expose_only_public_items_with_absolute_urls_and_valid_syntax() {
        let state = test_state().await;
        crate::auth::create_author(
            &state.db,
            "alice",
            "secret-pass",
            "a@b.c",
            "Alice",
            "My Site",
        )
        .await
        .unwrap();
        let make = |title: &str,
                    desc: &str,
                    start: Option<&str>,
                    dur: Option<i64>,
                    published: bool,
                    scheduled: bool| {
            let db = state.db.clone();
            let input = crate::performance::CreatePerformanceInput {
                title: title.to_string(),
                description: Some(desc.to_string()),
                planned_start_at: start.map(|s| s.to_string()),
                planned_duration_minutes: dur,
                target_kind: None,
                target_value: None,
                published: Some(published),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(scheduled),
                text_id: None,
            };
            async move {
                crate::performance_store::create_performance(&db, input)
                    .await
                    .unwrap()
            }
        };

        let completed_pub = make(
            "PubPerf",
            "Done & dusted",
            Some("2026-12-28T10:00:00Z"),
            Some(30),
            true,
            true,
        )
        .await;
        crate::performance_store::start_performance(&state.db, &completed_pub.id)
            .await
            .unwrap();
        crate::performance_store::end_performance(&state.db, &completed_pub.id)
            .await
            .unwrap();

        let completed_priv = make(
            "SecretPerf",
            "hidden",
            Some("2026-12-27T10:00:00Z"),
            Some(30),
            false,
            true,
        )
        .await;
        crate::performance_store::start_performance(&state.db, &completed_priv.id)
            .await
            .unwrap();
        crate::performance_store::end_performance(&state.db, &completed_priv.id)
            .await
            .unwrap();

        let scheduled_pub = make(
            "Future;Perf,1",
            "Line1\nLine2",
            Some("2027-01-10T09:30:00.000Z"),
            Some(60),
            true,
            true,
        )
        .await;
        let scheduled_priv = make(
            "PrivateFuture",
            "no",
            Some("2027-01-11T09:30:00Z"),
            Some(60),
            false,
            true,
        )
        .await;

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/feed.xml")
                    .header("host", "feeds.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let xml = String::from_utf8_lossy(&body);
        assert!(xml.contains("<title>My Site</title>"), "{xml}");
        assert!(
            xml.contains(&format!(
                "http://feeds.example/performances/{}",
                completed_pub.id
            )),
            "{xml}"
        );
        assert!(xml.contains("isPermaLink=\"true\""));
        assert!(xml.contains(" GMT</pubDate>"), "{xml}");
        assert!(xml.contains("Done &amp; dusted"), "{xml}");
        assert!(!xml.contains("SecretPerf"), "{xml}");

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/calendar.ics")
                    .header("host", "feeds.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let ics = String::from_utf8_lossy(&body);
        assert!(ics.contains("DTSTAMP:"), "{ics}");
        assert!(ics.contains("DTSTART:20270110T093000Z"), "{ics}");
        assert!(ics.contains("DTEND:20270110T103000Z"), "{ics}");
        assert!(ics.contains(r"SUMMARY:Future\;Perf\,1"), "{ics}");
        assert!(ics.contains(r"DESCRIPTION:Line1\nLine2"), "{ics}");
        assert!(
            ics.contains(&format!(
                "URL:http://feeds.example/performances/{}",
                scheduled_pub.id
            )),
            "{ics}"
        );
        assert!(!ics.contains("PrivateFuture"), "{ics}");
        assert!(!ics.contains("PubPerf"), "{ics}");
        assert!(!ics.contains(&scheduled_priv.id.to_string()), "{ics}");
    }

    async fn body_text(res: axum::response::Response) -> String {
        let b = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8_lossy(&b).into_owned()
    }

    #[tokio::test]
    async fn performance_pages_allow_author_on_private_and_expose_status_endpoint() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let token = crate::auth::create_session(
            &state.db,
            &sqlx::query_scalar::<_, String>("SELECT id FROM author")
                .fetch_one(&state.db)
                .await
                .unwrap(),
        )
        .await
        .unwrap();

        let mk = |title: &str, published: bool, start: &str| {
            let db = state.db.clone();
            let t = title.to_string();
            let s = start.to_string();
            async move {
                crate::performance_store::create_performance(
                    &db,
                    crate::performance::CreatePerformanceInput {
                        title: t,
                        description: Some("desc".into()),
                        planned_start_at: Some(s),
                        planned_duration_minutes: Some(30),
                        target_kind: None,
                        target_value: None,
                        published: Some(published),
                        visibility: None,
                        start_at_time: None,
                        end_at_scheduled_time: None,
                        show_spectator_count: None,
                        scheduled: Some(true),
                        text_id: None,
                    },
                )
                .await
                .unwrap()
            }
        };

        let priv_sched = mk("PrivateSched", false, "2027-03-01T10:00:00Z").await;
        let pub_sched = mk("PublicSched", true, "2027-03-02T10:00:00Z").await;
        let pub_live = mk("PublicLive", true, "2027-01-02T10:00:00Z").await;
        crate::performance_store::start_performance(&state.db, &pub_live.id)
            .await
            .unwrap();

        // Private page: 404 for anonymous, 200 for author on page, /text and /status.
        for uri in [
            format!("/performances/{}", priv_sched.id),
            format!("/performances/{}/text", priv_sched.id),
            format!("/api/performances/{}/status", priv_sched.id),
        ] {
            let app = test_router(state.clone());
            let res = app
                .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "anon {uri}");

            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .uri(&uri)
                        .header("cookie", format!("tbp_author={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "author {uri}");
            let body = body_text(res).await;
            if uri.ends_with("/status") {
                assert!(body.contains("\"status\":\"scheduled\""), "{body}");
                assert!(body.contains(&priv_sched.log_id), "{body}");
            }
        }

        // Public scheduled page: formatted date, countdown without live-region spam, no zero metrics.
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/performances/{}", pub_sched.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(
            html.contains("<title>PublicSched · The Blank Page</title>"),
            "{html}"
        );
        assert!(html.contains("2027-03-02 10:00 UTC"), "{html}");
        assert!(html.contains("id=\"countdown\""), "{html}");
        assert!(!html.contains("Words:"), "{html}");
        assert!(html.contains("/api/performances/"), "{html}");

        // List page: anonymous has no create/author links; ordering puts live before scheduled.
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/performances")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let html = body_text(res).await;
        assert!(!html.contains("/performances/new"), "{html}");
        assert!(!html.contains("/author/performances/"), "{html}");
        assert!(!html.contains(&priv_sched.id), "{html}");
        let pos_live = html.find(&pub_live.id).unwrap();
        let pos_sched = html.find(&pub_sched.id).unwrap();
        assert!(
            pos_live < pos_sched,
            "live should be listed before scheduled"
        );

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/performances")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let html = body_text(res).await;
        assert!(html.contains("/performances/new"), "{html}");
        assert!(html.contains("/author/performances/"), "{html}");
    }

    #[tokio::test]
    async fn unpublish_revokes_public_access_even_when_visibility_column_was_public() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Was public".into(),
                description: None,
                planned_start_at: Some("2027-04-01T10:00:00Z".into()),
                planned_duration_minutes: Some(30),
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: Some(crate::editorial::Visibility::Public),
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(true),
                text_id: None,
            },
        )
        .await
        .unwrap();
        assert!(crate::performance_store::is_public_performance(&perf));

        // Unpublish sets both published=0 and visibility='private'.
        let unpublished = crate::performance_store::set_published(&state.db, &perf.id, false)
            .await
            .unwrap();
        assert!(!unpublished.published);
        assert_eq!(unpublished.visibility, "private");
        assert!(!crate::performance_store::is_public_performance(
            &unpublished
        ));

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/performances/{}", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/performances/{}", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // Publish restores both columns.
        let republished = crate::performance_store::set_published(&state.db, &perf.id, true)
            .await
            .unwrap();
        assert!(republished.published);
        assert_eq!(republished.visibility, "public");
        assert!(crate::performance_store::is_public_performance(
            &republished
        ));
    }
    async fn mk_home_perf(
        state: &AppState,
        title: &str,
        scheduled: bool,
        public: bool,
        planned: Option<String>,
    ) -> crate::performance::Performance {
        crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: title.into(),
                description: None,
                planned_start_at: planned,
                planned_duration_minutes: Some(30),
                target_kind: None,
                target_value: None,
                published: Some(public),
                visibility: Some(if public {
                    crate::editorial::Visibility::Public
                } else {
                    crate::editorial::Visibility::Private
                }),
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(scheduled),
                text_id: None,
            },
        )
        .await
        .unwrap()
    }

    async fn mk_home_completed(
        state: &AppState,
        title: &str,
        public: bool,
        final_text: &str,
        ended_iso: &str,
    ) -> crate::performance::Performance {
        let p = mk_home_perf(state, title, false, public, None).await;
        crate::performance_store::start_performance(&state.db, &p.id)
            .await
            .unwrap();
        crate::performance_store::end_performance(&state.db, &p.id)
            .await
            .unwrap();
        let ended =
            time::OffsetDateTime::parse(ended_iso, &time::format_description::well_known::Rfc3339)
                .unwrap();
        let started = (ended - time::Duration::minutes(10))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        sqlx::query(
            "UPDATE performances SET final_text=?1, actual_started_at=?2, actual_ended_at=?3 WHERE id=?4",
        )
        .bind(final_text)
        .bind(&started)
        .bind(ended_iso)
        .bind(&p.id)
        .execute(&state.db)
        .await
        .unwrap();
        crate::perf_metrics::record_final_sample(
            &state.db,
            &p.id,
            final_text,
            Some(&started),
            ended_iso,
        )
        .await
        .unwrap();
        crate::performance_store::get_performance(&state.db, &p.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn get_home_html(state: &AppState, uri: &str) -> String {
        let res = test_router(state.clone())
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "GET {uri}");
        body_text(res).await
    }

    fn hero_block(html: &str) -> &str {
        let start = html
            .find("<section class=\"hero\" id=\"primary-hero\"")
            .unwrap();
        let rest = &html[start..];
        let end = rest.find("</section>").unwrap() + "</section>".len();
        &rest[..end]
    }

    #[tokio::test]
    async fn homepage_hero_priority_live_upcoming_past_none() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();

        // No performance -> no primary hero, brand intro still shown.
        let html = get_home_html(&state, "/").await;
        assert!(!html.contains("id=\"primary-hero\""));
        assert!(html.contains("id=\"site-intro\""));

        // Most recent public past hero (only past exists).
        mk_home_completed(
            &state,
            "PastOnlyHero",
            true,
            "Hello **world** and friends.",
            "2027-01-01T12:00:00Z",
        )
        .await;
        let html = get_home_html(&state, "/").await;
        assert!(html.contains("data-hero-kind=\"past\""));
        assert!(hero_block(&html).contains("PastOnlyHero"));
        assert_eq!(html.matches("id=\"primary-hero\"").count(), 1);
        let c = crate::markdown::counts("Hello **world** and friends.");
        assert!(hero_block(&html).contains(&format!("{} words", c.words)));

        // Private active and private upcoming never appear as public hero.
        let priv_live = mk_home_perf(&state, "PrivLiveSecret", false, false, None).await;
        crate::performance_store::start_performance(&state.db, &priv_live.id)
            .await
            .unwrap();
        let priv_up = mk_home_perf(
            &state,
            "PrivUpcomingSecret",
            true,
            false,
            Some("2027-06-01T10:00:00Z".into()),
        )
        .await;
        let html = get_home_html(&state, "/").await;
        assert!(html.contains("data-hero-kind=\"past\""));
        assert!(!html.contains("PrivLiveSecret"));
        assert!(!html.contains("PrivUpcomingSecret"));
        crate::performance_store::end_performance(&state.db, &priv_live.id)
            .await
            .unwrap();

        // Next public upcoming beats past.
        let far = mk_home_perf(
            &state,
            "UpcomingFar",
            true,
            true,
            Some("2027-08-01T10:00:00Z".into()),
        )
        .await;
        let soon = mk_home_perf(
            &state,
            "UpcomingSoon",
            true,
            true,
            Some("2027-07-01T10:00:00Z".into()),
        )
        .await;
        let html = get_home_html(&state, "/").await;
        assert!(html.contains("data-hero-kind=\"upcoming\""));
        assert!(hero_block(&html).contains("UpcomingSoon"));
        assert!(!hero_block(&html).contains("UpcomingFar"));
        assert!(!hero_block(&html).contains("PastOnlyHero"));

        // Public live beats upcoming.
        let live = mk_home_perf(&state, "LiveNowPublic", false, true, None).await;
        crate::performance_store::start_performance(&state.db, &live.id)
            .await
            .unwrap();
        let html = get_home_html(&state, "/").await;
        assert!(html.contains("data-hero-kind=\"live\""));
        assert!(hero_block(&html).contains("LiveNowPublic"));
        assert_eq!(html.matches("id=\"primary-hero\"").count(), 1);

        // Unpublishing live makes upcoming win again; trashing upcoming falls back to past.
        crate::performance_store::set_published(&state.db, &live.id, false)
            .await
            .unwrap();
        let html = get_home_html(&state, "/").await;
        assert!(html.contains("data-hero-kind=\"upcoming\""));
        assert!(!html.contains("LiveNowPublic"));

        crate::performance_store::trash_performance(&state.db, &soon.id)
            .await
            .unwrap();
        crate::performance_store::trash_performance(&state.db, &priv_up.id)
            .await
            .unwrap();
        let far_pub2 = mk_home_perf(
            &state,
            "UpcomingAfterTrash",
            true,
            true,
            Some("2027-09-01T10:00:00Z".into()),
        )
        .await;
        crate::performance_store::trash_performance(&state.db, &far_pub2.id)
            .await
            .unwrap();
        crate::performance_store::trash_performance(&state.db, &far.id)
            .await
            .unwrap();
        let html = get_home_html(&state, "/").await;
        assert!(html.contains("data-hero-kind=\"past\""));
        assert!(hero_block(&html).contains("PastOnlyHero"));
    }

    #[tokio::test]
    async fn homepage_cancellation_warning_non_dismissible_and_scoped() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();

        // Private future cancelled must NOT trigger public warning.
        let priv_c = mk_home_perf(
            &state,
            "PrivCancelled",
            true,
            false,
            Some("2027-12-01T10:00:00Z".into()),
        )
        .await;
        crate::performance_store::cancel_performance(
            &state.db,
            &priv_c.id,
            Some("private sorry".into()),
        )
        .await
        .unwrap();
        let html = get_home_html(&state, "/").await;
        assert!(!html.contains("id=\"cancellation-warning\""));

        // Public future cancelled -> single non-dismissible server-rendered warning.
        let pub_c = mk_home_perf(
            &state,
            "PubCancelled",
            true,
            true,
            Some("2027-12-01T10:00:00Z".into()),
        )
        .await;
        crate::performance_store::cancel_performance(&state.db, &pub_c.id, Some("sorry".into()))
            .await
            .unwrap();
        for uri in [
            "/",
            "/?dismiss=1",
            "/?dismiss_warning=1",
            "/?cancellation_warning_dismissed=true",
        ] {
            let html = get_home_html(&state, uri).await;
            assert_eq!(
                html.matches("id=\"cancellation-warning\"").count(),
                1,
                "banner on {uri}"
            );
            let start = html.find("id=\"cancellation-warning\"").unwrap();
            let rest = &html[start..];
            let banner = &rest[..rest.find("</div>").unwrap()];
            assert!(!banner.contains("<button"), "no dismiss button: {banner}");
            assert!(!banner.contains("dismiss"), "no dismiss action: {banner}");
        }

        // When cancelled planned date is no longer in the future -> banner disappears.
        sqlx::query("UPDATE performances SET planned_start_at='2000-01-01T00:00:00Z' WHERE id=?1")
            .bind(&pub_c.id)
            .execute(&state.db)
            .await
            .unwrap();
        let html = get_home_html(&state, "/").await;
        assert!(!html.contains("id=\"cancellation-warning\""));

        // Restore future date, then move to trash -> banner disappears (trash hides everything).
        sqlx::query("UPDATE performances SET planned_start_at='2027-12-01T10:00:00Z' WHERE id=?1")
            .bind(&pub_c.id)
            .execute(&state.db)
            .await
            .unwrap();
        assert!(
            get_home_html(&state, "/")
                .await
                .contains("id=\"cancellation-warning\"")
        );
        crate::performance_store::trash_performance(&state.db, &pub_c.id)
            .await
            .unwrap();
        let html = get_home_html(&state, "/").await;
        assert!(!html.contains("id=\"cancellation-warning\""));
        assert!(!html.contains("PubCancelled"));
    }

    #[tokio::test]
    async fn homepage_pagination_sec_counts_agenda_timezone_and_dashboard_excludes_trash() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        sqlx::query("UPDATE site_settings SET timezone='Europe/Paris' WHERE id=1")
            .execute(&state.db)
            .await
            .unwrap();

        let body_sample = "Alpha beta\ngamma **delta**";
        for i in 0..23 {
            mk_home_completed(
                &state,
                &format!("PubPast{i:02}"),
                true,
                body_sample,
                &format!("2027-01-{:02}T12:00:00Z", i + 1),
            )
            .await;
        }
        mk_home_completed(
            &state,
            "PrivPastSecret",
            false,
            "secret",
            "2027-02-01T12:00:00Z",
        )
        .await;
        let trashed_completed = mk_home_completed(
            &state,
            "TrashPastSecret",
            true,
            "secret",
            "2027-02-02T12:00:00Z",
        )
        .await;
        crate::performance_store::trash_performance(&state.db, &trashed_completed.id)
            .await
            .unwrap();

        // Page 1: 10 most recent public completed (PubPast22..PubPast13).
        let html = get_home_html(&state, "/").await;
        assert_eq!(html.matches("class=\"past-item\"").count(), 10);
        assert!(html.contains("Page 1 of 3"));
        assert!(html.contains("PubPast22"));
        assert!(html.contains("PubPast13"));
        assert!(!html.contains("PubPast12"));
        assert!(!html.contains("PrivPastSecret"));
        assert!(!html.contains("TrashPastSecret"));
        assert!(html.contains("rel=\"next\""));
        assert!(!html.contains("rel=\"prev\""));
        let c = crate::markdown::counts(body_sample);
        assert!(
            html.contains(&format!(
                "{} words · {} characters (SEC, {} without spaces)",
                c.words, c.sec_with_spaces, c.sec_without_spaces
            )),
            "SEC counts rendered: {body_sample}"
        );
        assert!(html.contains("10 min 0 s"));

        // Page 2 has remaining 10 (12..03); page 3 has 3 (02..00).
        let html = get_home_html(&state, "/?page=2").await;
        assert_eq!(html.matches("class=\"past-item\"").count(), 10);
        assert!(html.contains("PubPast12") && html.contains("PubPast03"));
        assert!(!html.contains("PubPast02"));
        assert!(html.contains("href=\"/?page=1\"") && html.contains("href=\"/?page=3\""));

        let html = get_home_html(&state, "/?page=3").await;
        assert_eq!(html.matches("class=\"past-item\"").count(), 3);
        assert!(html.contains("PubPast00") && html.contains("Page 3 of 3"));
        assert!(html.contains("rel=\"prev\"") && !html.contains("rel=\"next\""));

        // Out-of-range / invalid page params clamp safely without 400.
        assert!(
            get_home_html(&state, "/?page=999")
                .await
                .contains("Page 3 of 3")
        );
        assert!(
            get_home_html(&state, "/?page=-2")
                .await
                .contains("Page 1 of 3")
        );
        assert!(
            get_home_html(&state, "/?page=abc")
                .await
                .contains("Page 1 of 3")
        );

        // Agenda in Europe/Paris: 2027-02-28T23:30Z -> March 1 00:30 CET.
        mk_home_perf(
            &state,
            "AgendaMarchItem",
            true,
            true,
            Some("2027-02-28T23:30:00Z".into()),
        )
        .await;
        // Draft and private items must never appear in public agenda.
        mk_home_perf(
            &state,
            "DraftAgendaSecret",
            false,
            true,
            Some("2027-03-03T10:00:00Z".into()),
        )
        .await;
        mk_home_perf(
            &state,
            "PrivAgendaSecret",
            true,
            false,
            Some("2027-03-04T10:00:00Z".into()),
        )
        .await;
        // Trashed scheduled must never appear.
        let trashed_sched = mk_home_perf(
            &state,
            "TrashAgendaSecret",
            true,
            true,
            Some("2027-03-05T10:00:00Z".into()),
        )
        .await;
        crate::performance_store::trash_performance(&state.db, &trashed_sched.id)
            .await
            .unwrap();

        let html = get_home_html(&state, "/").await;
        let start = html.find("id=\"upcoming-agenda\"").unwrap();
        let end = start + html[start..].find("</section>").unwrap();
        let agenda = &html[start..end];
        assert!(agenda.contains("March 2027"), "{agenda}");
        assert!(!agenda.contains("February 2027"), "{agenda}");
        assert!(agenda.contains("AgendaMarchItem"));
        assert!(agenda.contains("00:30 CET"), "{agenda}");
        assert!(!agenda.contains("DraftAgendaSecret"));
        assert!(!agenda.contains("PrivAgendaSecret"));
        assert!(!agenda.contains("TrashAgendaSecret"));
        assert!(html.contains("href=\"/feed.xml\"") && html.contains("href=\"/calendar.ics\""));
        assert!(html.contains("Europe/Paris"));

        // Dashboard counts exclude trashed.
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let dash = body_text(res).await;
        let non_trashed: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE status != 'trashed'")
                .fetch_one(&state.db)
                .await
                .unwrap();
        let all_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert!(non_trashed < all_rows);
        assert!(
            dash.contains(&format!("id=\"stat-total\">{non_trashed}</p>")),
            "dashboard total should be {non_trashed}"
        );
    }

    fn set_cookie_token(res: &axum::response::Response, name: &str) -> Option<String> {
        for v in res.headers().get_all(axum::http::header::SET_COOKIE).iter() {
            if let Ok(s) = v.to_str() {
                if let Some((_, val)) = s.split(';').next().and_then(|p| p.trim().split_once('=')) {
                    let k = s
                        .split(';')
                        .next()
                        .unwrap()
                        .split('=')
                        .next()
                        .unwrap()
                        .trim();
                    if k == name {
                        return Some(val.to_string());
                    }
                }
            }
        }
        None
    }

    async fn get_with_cookie(
        state: &AppState,
        uri: &str,
        cookie: Option<String>,
    ) -> axum::response::Response {
        let mut b = Request::builder().uri(uri);
        if let Some(c) = cookie {
            b = b.header("cookie", c);
        }
        test_router(state.clone())
            .oneshot(b.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn performance_metrics_api_and_visitor_cookie_privacy_and_gating() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let author_token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let author_ck = format!("tbp_author={author_token}");

        let final_text = "Hello **world**\nnext line";
        let perf = mk_home_completed(
            &state,
            "MetricsPast",
            true,
            final_text,
            "2027-01-05T12:00:00Z",
        )
        .await;

        // 1. Anonymous page view sets BOTH tbp_csrf and tbp_visitor (append, not overwrite).
        let res = get_with_cookie(&state, &format!("/performances/{}", perf.id), None).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            set_cookie_token(&res, "tbp_csrf").is_some(),
            "CSRF cookie must not be clobbered by visitor cookie"
        );
        let vt = set_cookie_token(&res, "tbp_visitor").expect("visitor cookie set");
        let raw_set: Vec<String> = res
            .headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect();
        let vc_str = raw_set
            .iter()
            .find(|s| s.starts_with("tbp_visitor="))
            .unwrap()
            .clone();
        assert!(vc_str.contains("HttpOnly") && vc_str.contains("SameSite=Lax"));
        assert!(vc_str.contains("Max-Age=31536000"));

        // Repeat views with the same cookie token do not re-issue cookie or inflate counts.
        for _ in 0..2 {
            let r = get_with_cookie(
                &state,
                &format!("/performances/{}", perf.id),
                Some(format!("tbp_visitor={vt}")),
            )
            .await;
            assert_eq!(r.status(), StatusCode::OK);
            assert!(set_cookie_token(&r, "tbp_visitor").is_none());
            let rt = get_with_cookie(
                &state,
                &format!("/performances/{}/text", perf.id),
                Some(format!("tbp_visitor={vt}")),
            )
            .await;
            assert_eq!(rt.status(), StatusCode::OK);
        }
        for _ in 0..2 {
            let rr = get_with_cookie(
                &state,
                &format!("/replay?log_id={}", perf.log_id),
                Some(format!("tbp_visitor={vt}")),
            )
            .await;
            assert_eq!(rr.status(), StatusCode::OK);
        }

        // DB stores only per-performance hash, never raw token; exact dedup per kind.
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT visitor_token_hash, visit_kind FROM spectator_visits")
                .fetch_all(&state.db)
                .await
                .unwrap();
        assert_eq!(
            rows.len(),
            2,
            "one final_text visit + one replay visit: {rows:?}"
        );
        let expected_hash = crate::perf_metrics::hash_visitor_token(&perf.id, &vt);
        assert!(rows.iter().all(|(h, _)| h != &vt && h.len() == 64));
        assert!(
            rows.iter()
                .any(|(h, k)| h == &expected_hash && k == "final_text")
        );
        assert!(
            rows.iter()
                .any(|(h, k)| h == &expected_hash && k == "replay")
        );

        // Author visits never pollute public unique counts.
        let avt = crate::perf_metrics::generate_visitor_token();
        let r = get_with_cookie(
            &state,
            &format!("/performances/{}", perf.id),
            Some(format!("{author_ck}; tbp_visitor={avt}")),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);
        let r = get_with_cookie(
            &state,
            &format!("/replay?log_id={}", perf.log_id),
            Some(format!("{author_ck}; tbp_visitor={avt}")),
        )
        .await;
        assert_eq!(r.status(), StatusCode::OK);

        // Anonymous /metrics reflects SEC counts and aggregates.
        let res = get_with_cookie(
            &state,
            &format!("/api/performances/{}/metrics", perf.id),
            None,
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
        assert_eq!(v["totals"]["readers"], 1);
        assert_eq!(v["totals"]["replay_viewers"], 1);
        assert_eq!(v["totals"]["unique_live"], 0);
        assert!(v["totals"]["peak_concurrent"].is_i64());
        let samples = v["samples"].as_array().unwrap();
        assert!(!samples.is_empty());
        let last = samples.last().unwrap();
        let c = crate::markdown::counts(final_text);
        assert_eq!(last["word_count"], c.words as i64);
        assert_eq!(last["character_count"], c.sec_with_spaces as i64);
        assert_eq!(
            last["character_count_without_whitespace"],
            c.sec_without_spaces as i64
        );
        assert_ne!(
            last["character_count"],
            last["character_count_without_whitespace"]
        );
        assert!(last["concurrent_spectators"].is_i64());

        // show_spectator_count=false hides spectator series/totals for non-author only.
        sqlx::query("UPDATE performances SET show_spectator_count=0 WHERE id=?1")
            .bind(&perf.id)
            .execute(&state.db)
            .await
            .unwrap();
        let res = get_with_cookie(
            &state,
            &format!("/api/performances/{}/metrics", perf.id),
            None,
        )
        .await;
        let v: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
        assert!(v["totals"].get("peak_concurrent").is_none());
        assert!(v["totals"].get("unique_live").is_none());
        assert!(v["samples"][0].get("concurrent_spectators").is_none());
        assert!(v["samples"][0].get("unique_spectators").is_none());
        assert_eq!(
            v["totals"]["readers"], 1,
            "non-spectator reader counts still present"
        );

        let res = get_with_cookie(
            &state,
            &format!("/api/performances/{}/metrics", perf.id),
            Some(author_ck.clone()),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
        assert!(v["totals"]["peak_concurrent"].is_i64());
        assert!(v["samples"][0]["concurrent_spectators"].is_i64());

        sqlx::query("UPDATE performances SET show_spectator_count=1 WHERE id=?1")
            .bind(&perf.id)
            .execute(&state.db)
            .await
            .unwrap();

        // §9.4: completed metrics require text or replay visibility for non-authors.
        crate::performance_store::set_final_text_published(&state.db, &perf.id, false)
            .await
            .unwrap();
        crate::performance_store::set_replay_public(&state.db, &perf.id, false)
            .await
            .unwrap();
        assert_eq!(
            get_with_cookie(
                &state,
                &format!("/api/performances/{}/metrics", perf.id),
                None
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get_with_cookie(
                &state,
                &format!("/api/performances/{}/metrics", perf.id),
                Some(author_ck.clone())
            )
            .await
            .status(),
            StatusCode::OK
        );
        // Replay alone re-opens metrics; then unpublishing master switch closes them again.
        crate::performance_store::set_replay_public(&state.db, &perf.id, true)
            .await
            .unwrap();
        assert_eq!(
            get_with_cookie(
                &state,
                &format!("/api/performances/{}/metrics", perf.id),
                None
            )
            .await
            .status(),
            StatusCode::OK
        );
        crate::performance_store::set_published(&state.db, &perf.id, false)
            .await
            .unwrap();
        assert_eq!(
            get_with_cookie(
                &state,
                &format!("/api/performances/{}/metrics", perf.id),
                None
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        crate::performance_store::set_published(&state.db, &perf.id, true)
            .await
            .unwrap();

        // Trash hides metrics even from author cookie; restore brings author access back.
        crate::performance_store::trash_performance(&state.db, &perf.id)
            .await
            .unwrap();
        assert_eq!(
            get_with_cookie(
                &state,
                &format!("/api/performances/{}/metrics", perf.id),
                Some(author_ck.clone())
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
        crate::performance_store::restore_performance(&state.db, &perf.id)
            .await
            .unwrap();
        assert_eq!(
            get_with_cookie(
                &state,
                &format!("/api/performances/{}/metrics", perf.id),
                Some(author_ck)
            )
            .await
            .status(),
            StatusCode::OK
        );

        // Privacy policy page and footer link (v1 §18 documentation requirement).
        let res = get_with_cookie(&state, "/privacy", None).await;
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains("id=\"privacy-policy\""));
        assert!(html.contains("tbp_visitor"));
        assert!(html.contains("SHA-256"));
        assert!(html.to_lowercase().contains("legal basis"));
        assert!(html.to_lowercase().contains("consent"));
        let home = body_text(get_with_cookie(&state, "/", None).await).await;
        assert!(home.contains("href=\"/privacy\""));
    }

    #[tokio::test]
    async fn ws_live_visitors_and_sampler_track_concurrent_and_unique_spectators() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let author_token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();

        let p = mk_home_perf(&state, "LiveSampleWs", false, true, None).await;
        crate::performance_store::start_performance(&state.db, &p.id)
            .await
            .unwrap();

        // Live HTTP page visitor A -> unique_live = 1.
        let res = get_with_cookie(&state, &format!("/performances/{}", p.id), None).await;
        assert_eq!(res.status(), StatusCode::OK);
        let va = set_cookie_token(&res, "tbp_visitor").unwrap();

        let port = ws_harness::spawn_server(state.clone()).await;
        // Visitor B joins via spectator WS with own tbp_visitor cookie.
        let vb = crate::perf_metrics::generate_visitor_token();
        let bcookie = format!("tbp_visitor={vb}");
        let mut b = ws_harness::WsClient::connect(port, &p.log_id, Some(&bcookie)).await;
        b.send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let msg = b.recv_json_timeout().await;
        assert_ne!(msg["type"], "error", "B spectator join refused: {msg}");
        assert_eq!(state.hub.spectator_count(&p.log_id).await, 1);

        // Author watches live as spectator too: concurrent socket count rises, unique visitor count does not.
        let acookie = format!("tbp_author={author_token}");
        let mut aw = ws_harness::WsClient::connect(port, &p.log_id, Some(&acookie)).await;
        aw.send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let msg = aw.recv_json_timeout().await;
        assert_ne!(msg["type"], "error");
        assert_eq!(state.hub.spectator_count(&p.log_id).await, 2);

        let sampled = crate::perf_metrics::sample_active_performances(&state.db, &state.hub)
            .await
            .unwrap();
        assert_eq!(sampled, 1);
        let m = crate::perf_metrics::load_metrics(&state.db, &p.id)
            .await
            .unwrap();
        let last = m.samples.last().unwrap();
        assert_eq!(last.concurrent_spectators, 2);
        assert_eq!(
            last.unique_spectators, 2,
            "author socket not counted as unique public visitor"
        );
        assert_eq!(m.unique_live, 2);
        assert_eq!(m.peak_concurrent, 2);

        // A's cookie token and B's token produce distinct hashes on this performance.
        assert_ne!(
            crate::perf_metrics::hash_visitor_token(&p.id, &va),
            crate::perf_metrics::hash_visitor_token(&p.id, &vb)
        );

        aw.close().await;
        b.close().await;
    }

    #[tokio::test]
    async fn scheduled_trash_requires_confirmation_and_retention_settings_save() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-trash-token";

        let mk = |title: &str, scheduled: bool| crate::performance::CreatePerformanceInput {
            title: title.into(),
            description: None,
            planned_start_at: Some("2027-09-01T10:00:00Z".into()),
            planned_duration_minutes: Some(30),
            target_kind: None,
            target_value: None,
            published: Some(true),
            visibility: Some(crate::editorial::Visibility::Public),
            start_at_time: None,
            end_at_scheduled_time: None,
            show_spectator_count: None,
            scheduled: Some(scheduled),
            text_id: None,
        };
        let sched = crate::performance_store::create_performance(&state.db, mk("Sched", true))
            .await
            .unwrap();
        assert_eq!(
            sched.status,
            crate::performance::PerformanceStatus::Scheduled
        );
        let draft = crate::performance_store::create_performance(&state.db, mk("Draft", false))
            .await
            .unwrap();
        assert_eq!(draft.status, crate::performance::PerformanceStatus::Draft);

        // Scheduled edit page shows the explicit confirmation checkbox and warning.
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(format!("/author/performances/{}/edit", sched.id))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains("name=\"confirm_informed\""), "{html}");
        assert!(
            html.contains("people may already have been informed"),
            "{html}"
        );

        // POST without confirmation -> 400 and performance stays scheduled.
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/trash", sched.id))
                    .header("host", "127.0.0.1")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let msg = body_text(res).await;
        assert!(msg.contains("informed"), "{msg}");
        assert_eq!(
            crate::performance_store::get_performance(&state.db, &sched.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            crate::performance::PerformanceStatus::Scheduled
        );

        // Draft does NOT require informed-confirmation (no audience informed yet).
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/trash", draft.id))
                    .header("host", "127.0.0.1")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            crate::performance_store::get_performance(&state.db, &draft.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            crate::performance::PerformanceStatus::Trashed
        );

        // Scheduled WITH confirmation -> trashed.
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/performances/{}/trash", sched.id))
                    .header("host", "127.0.0.1")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&confirm_informed=true"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            crate::performance_store::get_performance(&state.db, &sched.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            crate::performance::PerformanceStatus::Trashed
        );

        // Settings form: valid retention values persist (including 0).
        let settings_body = |extra: &str| {
            format!(
                "csrf_token={csrf}&username=alice&email=a%40b.c&public_name=Alice&site_name=Site&time_format=iso&timezone=UTC&smtp_host=&smtp_port=587&smtp_username=&smtp_password=&smtp_from=&smtp_tls=starttls{extra}"
            )
        };
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/settings")
                    .header("host", "127.0.0.1")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(settings_body(
                        "&trash_retention_days=12&trash_planned_retention_days=60",
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            crate::performance_store::load_trash_retention_days(&state.db)
                .await
                .unwrap(),
            (12, 60)
        );

        // Settings page displays saved values.
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/author/settings")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains("value=\"12\""), "{html}");
        assert!(html.contains("value=\"60\""), "{html}");

        // Invalid retention values rejected and do not overwrite stored settings.
        for bad in [
            "trash_retention_days=-1",
            "trash_planned_retention_days=3651",
            "trash_retention_days=abc",
        ] {
            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/author/settings")
                        .header("host", "127.0.0.1")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                        .body(Body::from(settings_body(&format!("&{bad}"))))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            let loc = res
                .headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            assert!(loc.contains("err=retention"), "{loc}");
        }
        assert_eq!(
            crate::performance_store::load_trash_retention_days(&state.db)
                .await
                .unwrap(),
            (12, 60)
        );
    }

    #[tokio::test]
    async fn past_performance_independent_visibility_routes_and_four_combinations() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-vis-token";

        for (idx, (ftp, rp)) in [(true, true), (true, false), (false, true), (false, false)]
            .into_iter()
            .enumerate()
        {
            let perf = crate::performance_store::create_performance(
                &state.db,
                crate::performance::CreatePerformanceInput {
                    title: format!("Past {idx}"),
                    description: None,
                    planned_start_at: Some("2027-05-01T10:00:00Z".into()),
                    planned_duration_minutes: Some(30),
                    target_kind: None,
                    target_value: None,
                    published: Some(true),
                    visibility: Some(crate::editorial::Visibility::Public),
                    start_at_time: None,
                    end_at_scheduled_time: None,
                    show_spectator_count: None,
                    scheduled: Some(true),
                    text_id: None,
                },
            )
            .await
            .unwrap();
            crate::performance_store::start_performance(&state.db, &perf.id)
                .await
                .unwrap();
            let marker = format!("SecretMarker{idx}");
            let next_seq: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(seq) + 1, 0) FROM event_log_events WHERE log_id = ?1",
            )
            .bind(&perf.log_id)
            .fetch_one(&state.db)
            .await
            .unwrap();
            let ev = crate::events::EventEnvelope {
                event_id: uuid::Uuid::new_v4().to_string(),
                schema_version: 2,
                seq: next_seq.max(0) as u64,
                t_ms: 10,
                client_ts_ms: None,
                client_seq: Some(1),
                kind: crate::events::EventKind::TextInsert,
                payload: crate::events::EventPayload::TextInsert {
                    pos: 0,
                    text: format!("{marker} **bold**"),
                },
            };
            crate::events::store::append_event(&state.db, &perf.log_id, &ev)
                .await
                .unwrap();
            crate::events::store::save_snapshot(
                &state.db,
                &perf.log_id,
                next_seq.max(0) as u64,
                10,
                &format!("{marker} **bold**"),
            )
            .await
            .unwrap();
            crate::performance_store::end_performance(&state.db, &perf.id)
                .await
                .unwrap();

            // Toggle via the HTTP endpoints (CSRF enforced).
            for (path, enabled) in [
                (
                    format!("/author/performances/{}/final-text-visibility", perf.id),
                    ftp,
                ),
                (
                    format!("/author/performances/{}/replay-visibility", perf.id),
                    rp,
                ),
            ] {
                let res = test_router(state.clone())
                    .oneshot(
                        Request::builder()
                            .method("POST")
                            .uri(&path)
                            .header("host", "127.0.0.1")
                            .header("content-type", "application/x-www-form-urlencoded")
                            .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                            .body(Body::from(format!("csrf_token={csrf}&enabled={enabled}")))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(res.status(), StatusCode::SEE_OTHER, "POST {path}");
            }

            // CSRF missing -> rejected and state unchanged.
            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!(
                            "/author/performances/{}/final-text-visibility",
                            perf.id
                        ))
                        .header("host", "127.0.0.1")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", format!("tbp_author={token}"))
                        .body(Body::from(format!("csrf_token=wrong&enabled={}", !ftp)))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::FORBIDDEN);

            // Anonymous surfaces.
            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .uri(format!("/performances/{}", perf.id))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let html = body_text(res).await;
            assert_eq!(html.contains(&marker), ftp, "page text {idx}: {html}");
            assert_eq!(
                html.contains(&format!("/replay?log_id={}", perf.log_id)),
                rp,
                "page replay link {idx}: {html}"
            );

            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .uri(format!("/performances/{}/text", perf.id))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                if ftp {
                    StatusCode::OK
                } else {
                    StatusCode::NOT_FOUND
                }
            );

            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/performances/{}", perf.id))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
            let raw = body_text(res).await;
            let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(v["final_text_published"], serde_json::json!(ftp));
            assert_eq!(v["replay_public"], serde_json::json!(rp));
            if ftp {
                assert!(v["final_text"].as_str().unwrap().contains(&marker));
            } else {
                assert!(v["final_text"].is_null());
                assert!(!raw.contains(&marker));
            }

            for uri in [
                format!("/api/performances/{}/events", perf.id),
                format!("/api/performances/{}/snapshot", perf.id),
                format!("/api/logs/{}/events", perf.log_id),
                format!("/api/logs/{}/snapshot", perf.log_id),
                format!("/replay?log_id={}", perf.log_id),
            ] {
                let res = test_router(state.clone())
                    .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(
                    res.status(),
                    if rp {
                        StatusCode::OK
                    } else {
                        StatusCode::NOT_FOUND
                    },
                    "anonymous {uri} (ftp={ftp}, rp={rp})"
                );
            }
            // Status polling stays available for public past pages in all combinations.
            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/performances/{}/status", perf.id))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);

            // Author session can read text and replay in all four combinations.
            for uri in [
                format!("/performances/{}", perf.id),
                format!("/performances/{}/text", perf.id),
                format!("/api/performances/{}/events", perf.id),
                format!("/api/performances/{}/snapshot", perf.id),
                format!("/api/logs/{}/events", perf.log_id),
                format!("/api/logs/{}/snapshot", perf.log_id),
                format!("/replay?log_id={}", perf.log_id),
            ] {
                let res = test_router(state.clone())
                    .oneshot(
                        Request::builder()
                            .uri(&uri)
                            .header("cookie", format!("tbp_author={token}"))
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(res.status(), StatusCode::OK, "author {uri}");
            }
            let res = test_router(state.clone())
                .oneshot(
                    Request::builder()
                        .uri(format!("/api/performances/{}", perf.id))
                        .header("cookie", format!("tbp_author={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let v: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
            assert!(v["final_text"].as_str().unwrap().contains(&marker));

            // Unpublishing the whole performance revokes all anonymous access while
            // preserving the two independent preferences.
            crate::performance_store::set_published(&state.db, &perf.id, false)
                .await
                .unwrap();
            for uri in [
                format!("/performances/{}", perf.id),
                format!("/performances/{}/text", perf.id),
                format!("/api/performances/{}", perf.id),
                format!("/api/performances/{}/status", perf.id),
                format!("/api/performances/{}/events", perf.id),
                format!("/replay?log_id={}", perf.log_id),
            ] {
                let res = test_router(state.clone())
                    .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                assert_eq!(
                    res.status(),
                    StatusCode::NOT_FOUND,
                    "unpublished anonymous {uri}"
                );
            }
            let cur = crate::performance_store::get_performance(&state.db, &perf.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(cur.final_text_published, ftp);
            assert_eq!(cur.replay_public, rp);
            crate::performance_store::set_published(&state.db, &perf.id, true)
                .await
                .unwrap();
        }

        // Non-completed performance cannot use §9.4 toggles.
        let draft = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Draft".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let res = test_router(state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!(
                        "/author/performances/{}/replay-visibility",
                        draft.id
                    ))
                    .header("host", "127.0.0.1")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}&enabled=false")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn ws_spectator_respects_replay_public_on_completed_logs() {
        let state = ws_harness::test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Completed replay".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();
        crate::performance_store::end_performance(&state.db, &perf.id)
            .await
            .unwrap();
        crate::performance_store::set_replay_public(&state.db, &perf.id, false)
            .await
            .unwrap();

        let port = ws_harness::spawn_server(state.clone()).await;
        let mut anon = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        anon.send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let msg = anon.recv_json_timeout().await;
        assert_eq!(msg["type"], "error", "anonymous spectator must be refused");
        assert_eq!(msg["message"], "unauthorized");

        let cookie = format!("tbp_author={token}");
        let mut author = ws_harness::WsClient::connect(port, &perf.log_id, Some(&cookie)).await;
        author
            .send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let msg = author.recv_json_timeout().await;
        assert_ne!(msg["type"], "error", "author must be allowed: {msg}");

        crate::performance_store::set_replay_public(&state.db, &perf.id, true)
            .await
            .unwrap();
        let mut anon2 = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        anon2
            .send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let msg = anon2.recv_json_timeout().await;
        assert_ne!(msg["type"], "error", "public replay restored: {msg}");
    }

    #[tokio::test]
    async fn trashed_performance_logs_and_pages_are_hidden_even_from_author_cookie() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "TrashedPerf".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        crate::performance_store::trash_performance(&state.db, &perf.id)
            .await
            .unwrap();

        for uri in [
            format!("/performances/{}", perf.id),
            format!("/performances/{}/text", perf.id),
            format!("/api/performances/{}", perf.id),
            format!("/api/performances/{}/status", perf.id),
            format!("/api/performances/{}/events", perf.id),
            format!("/api/logs/{}/events", perf.log_id),
        ] {
            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .uri(&uri)
                        .header("cookie", format!("tbp_author={token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "trashed author {uri}");
        }
    }

    fn extract_cookie_value(set_cookies: &[String], name: &str) -> Option<String> {
        for line in set_cookies {
            let first = line.split(';').next().unwrap_or("");
            if let Some((k, v)) = first.trim().split_once('=') {
                if k.trim() == name && !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
        None
    }

    fn set_cookie_lines(res: &axum::response::Response) -> Vec<String> {
        res.headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok().map(str::to_string))
            .collect()
    }

    #[tokio::test]
    async fn session_rotation_middleware_refreshes_cookie_and_preserves_login_logout() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let old_token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let backdated = (time::OffsetDateTime::now_utc() - time::Duration::hours(25))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        sqlx::query("UPDATE author_sessions SET rotated_at=?1 WHERE token=?2")
            .bind(&backdated)
            .bind(&old_token)
            .execute(&state.db)
            .await
            .unwrap();

        // 1. Due session is rotated by middleware and browser receives the new cookie.
        let app = test_router(state.clone());
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .header("cookie", format!("tbp_author={old_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        let cookies = set_cookie_lines(&res);
        let new_token = extract_cookie_value(&cookies, "tbp_author").expect("rotated cookie set");
        assert_ne!(new_token, old_token);
        assert!(
            cookies
                .iter()
                .any(|c| c.contains("HttpOnly") && c.contains("SameSite=Lax"))
        );

        // 2. New cookie does not re-rotate on the very next request.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .header("cookie", format!("tbp_author={new_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(extract_cookie_value(&set_cookie_lines(&res), "tbp_author").is_none());

        // 3. Grace period: old token still authenticates in-flight requests without re-rotating.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .header("cookie", format!("tbp_author={old_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(extract_cookie_value(&set_cookie_lines(&res), "tbp_author").is_none());

        // 4. Cross-origin POST with otherwise valid CSRF double-submit is rejected.
        let csrf = crate::auth::generate_csrf_token();
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/works")
                    .header("host", "example.com")
                    .header("origin", "https://evil.example.com")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={new_token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "csrf_token={csrf}&title=Evil&description="
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let works_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM works")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(works_count, 0);

        // 5. Same-origin login (Origin present and matching Host) rotates session via login
        // handler, and the middleware never overwrites the login session cookie.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/login")
                    .header("host", "localhost")
                    .header("origin", "http://localhost")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_csrf={csrf}"))
                    .body(Body::from(format!(
                        "username=alice&password=secret-pass&csrf_token={csrf}"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let login_token = extract_cookie_value(&set_cookie_lines(&res), "tbp_author")
            .expect("login sets session cookie");
        let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM author_sessions WHERE token=?1")
            .bind(&login_token)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(exists, 1, "cookie token must be the live DB session");

        // 6. Logout with a session whose rotation is due still clears the cookie and
        // deletes the session row (middleware never re-sets it after logout).
        sqlx::query("UPDATE author_sessions SET rotated_at=?1 WHERE token=?2")
            .bind(&backdated)
            .bind(&login_token)
            .execute(&state.db)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/logout")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header(
                        "cookie",
                        format!("tbp_author={login_token}; tbp_csrf={csrf}"),
                    )
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert!(extract_cookie_value(&set_cookie_lines(&res), "tbp_author").is_none());
        let logout_clears = set_cookie_lines(&res)
            .iter()
            .any(|c| c.starts_with("tbp_author=") && c.contains("Max-Age=0"));
        assert!(logout_clears);
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM author_sessions WHERE token=?1")
                .bind(&login_token)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(remaining, 0);
    }

    #[tokio::test]
    async fn cookie_secure_config_controls_secure_attribute_not_env_var() {
        let mut state = test_state().await;
        state.config.cookie_secure = true;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let backdated = (time::OffsetDateTime::now_utc() - time::Duration::hours(25))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        sqlx::query("UPDATE author_sessions SET rotated_at=?1 WHERE token=?2")
            .bind(&backdated)
            .bind(&token)
            .execute(&state.db)
            .await
            .unwrap();

        let app = test_router(state.clone());
        // Public home sets the CSRF cookie using state.config.cookie_secure.
        let res = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let csrf_lines = set_cookie_lines(&res);
        assert!(
            csrf_lines
                .iter()
                .any(|c| c.starts_with("tbp_csrf=") && c.ends_with("; Secure")),
            "csrf cookie must carry Secure from config: {csrf_lines:?}"
        );

        // Rotated session cookie also carries Secure.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let session_cookies = set_cookie_lines(&res);
        assert!(
            session_cookies
                .iter()
                .any(|c| c.starts_with("tbp_author=") && c.ends_with("; Secure")),
            "rotated session cookie must carry Secure: {session_cookies:?}"
        );
    }

    #[tokio::test]
    async fn author_stats_requires_auth_is_no_store_and_excludes_trashed_titles() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();

        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Visible Work Alpha",
            "Seed text",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        crate::editorial_store::create_revision(
            &state.db,
            &text.id,
            "alpha beta gamma delta",
            crate::editorial::RevisionSource::Manual,
            None,
            Some(crate::editorial::Visibility::Public),
        )
        .await
        .unwrap();

        let (trash_work_row, trash_text_row) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "TRASHED_WORK_SECRET_TITLE",
            "TRASHED_TEXT_SECRET_BODY",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_work(&state.db, &trash_work_row.id)
            .await
            .unwrap();
        assert!(trash_text_row.id != text.id);

        let app = test_router(state.clone());

        // Unauthenticated -> redirect to /login.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/author/stats")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .unwrap_or(""),
            "/login"
        );

        // Authenticated -> 200, no-store, stats rendered, no trashed titles leaked.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/author/stats")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let cache_control = res
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert!(
            cache_control.contains("no-store"),
            "cache-control: {cache_control}"
        );
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(html.contains("Writing statistics"));
        assert!(html.contains("Visible Work Alpha"));
        assert!(html.contains("Current corpus words"));
        assert!(!html.contains("TRASHED_WORK_SECRET_TITLE"));
        assert!(!html.contains("TRASHED_TEXT_SECRET_BODY"));
        assert!(
            html.contains("<p class=\"stats-big\">4</p>"),
            "corpus words should count the 4-word current revision"
        );
        let _ = work.id;
    }

    #[tokio::test]
    async fn configured_timezone_converts_local_inputs_and_formats_public_dates() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        sqlx::query("UPDATE site_settings SET timezone='Europe/Paris', time_format='YYYY-MM-DD HH:mm' WHERE id=1")
            .execute(&state.db)
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let cookie = format!("tbp_author={token}; tbp_csrf={csrf}");
        let app = test_router(state.clone());

        let post_perf = |body: String| {
            let app = app.clone();
            let cookie = cookie.clone();
            async move {
                app.oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/performances")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", cookie)
                        .body(Body::from(body))
                        .unwrap(),
                )
                .await
                .unwrap()
            }
        };

        // 1) Summer local wall time 18:00 in Europe/Paris (CEST = UTC+2) -> 16:00 UTC.
        let b1 = format!(
            "title=Summer+Paris&planned_start_local=2027-07-14T18:00&planned_duration_minutes=60&published=true&visibility=public&csrf_token={csrf}"
        );
        let r1 = post_perf(b1).await;
        assert_eq!(r1.status(), StatusCode::SEE_OTHER);

        // 2) Winter local wall time 18:00 in Europe/Paris (CET = UTC+1) -> 17:00 UTC.
        let b2 = format!(
            "title=Winter+Paris&planned_start_local=2027-01-10T18:00&planned_duration_minutes=60&published=true&visibility=public&csrf_token={csrf}"
        );
        let r2 = post_perf(b2).await;
        assert_eq!(r2.status(), StatusCode::SEE_OTHER);

        // 3) Bare legacy planned_start_at without offset is also interpreted in site timezone.
        let b3 = format!(
            "title=Bare+Legacy&planned_start_at=2027-07-15T18:00&planned_duration_minutes=&published=false&visibility=private&csrf_token={csrf}"
        );
        assert_eq!(post_perf(b3).await.status(), StatusCode::SEE_OTHER);

        // 4) Explicit RFC3339 offset is honored as-is (converted to UTC).
        let b4 = format!(
            "title=Explicit+Offset&planned_start_at=2027-07-15T18%3A00%3A00%2B02%3A00&planned_duration_minutes=&published=false&visibility=private&csrf_token={csrf}"
        );
        assert_eq!(post_perf(b4).await.status(), StatusCode::SEE_OTHER);

        // 5) Malformed calendar date is rejected with 400 (never silently dropped).
        let b5 = format!("title=Bad+Date&planned_start_local=2027-02-30T10:00&csrf_token={csrf}");
        assert_eq!(post_perf(b5).await.status(), StatusCode::BAD_REQUEST);
        let b6 = format!("title=Bad+Text&planned_start_local=not-a-datetime&csrf_token={csrf}");
        assert_eq!(post_perf(b6).await.status(), StatusCode::BAD_REQUEST);

        let rows: Vec<(String, Option<String>)> = sqlx::query_as(
            "SELECT title, planned_start_at FROM performances WHERE title IN ('Summer Paris','Winter Paris','Bare Legacy','Explicit Offset')",
        )
        .fetch_all(&state.db)
        .await
        .unwrap();
        let get_p = |t: &str| {
            rows.iter()
                .find(|(title, _)| title == t)
                .and_then(|(_, s)| s.as_deref())
                .unwrap_or("")
                .to_string()
        };
        assert_eq!(get_p("Summer Paris"), "2027-07-14T16:00:00Z");
        assert_eq!(get_p("Winter Paris"), "2027-01-10T17:00:00Z");
        assert_eq!(get_p("Bare Legacy"), "2027-07-15T16:00:00Z");
        assert_eq!(get_p("Explicit Offset"), "2027-07-15T16:00:00Z");

        // Public listing shows local Paris time with abbreviation (CEST/CET), not raw UTC.
        let pub_list = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/performances")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pub_list.status(), StatusCode::OK);
        let html = String::from_utf8(
            axum::body::to_bytes(pub_list.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(
            html.contains("2027-07-14 18:00 CEST"),
            "expected CEST in public list: {html}"
        );
        assert!(
            html.contains("2027-01-10 18:00 CET"),
            "expected CET in public list: {html}"
        );
        assert!(
            !html.contains("2027-07-14 16:00"),
            "must not show raw UTC hour for CEST"
        );

        // Author upcoming list shows local date and time columns and timezone label.
        let upcoming = app
            .oneshot(
                Request::builder()
                    .uri("/author/performances/upcoming")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upcoming.status(), StatusCode::OK);
        let u_html = String::from_utf8(
            axum::body::to_bytes(upcoming.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(u_html.contains("Dates and times shown in Europe/Paris."));
        assert!(u_html.contains("2027-07-14"));
        assert!(u_html.contains("18:00"));
    }

    #[tokio::test]
    async fn settings_validates_timezone_existence_and_stats_labels_use_it() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";
        let cookie = format!("tbp_author={token}; tbp_csrf={csrf}");
        let app = test_router(state.clone());

        let settings_body = |tz: &str| {
            format!(
                "csrf_token={csrf}&username=alice&email=a%40b.c&public_name=Alice&site_name=Site&time_format=iso&timezone={tz}&smtp_host=&smtp_port=587&smtp_username=&smtp_password=&smtp_from=&smtp_tls=starttls&new_revision_default_visibility=inherit_text"
            )
        };

        // Nonexistent zone (syntax-valid but not in IANA db) and traversal are both refused.
        for bad in ["Mars%2FOlympus", "..%2F..%2Fetc%2Fpasswd", "Foo%2FBar"] {
            let res = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/author/settings")
                        .header("content-type", "application/x-www-form-urlencoded")
                        .header("cookie", &cookie)
                        .body(Body::from(settings_body(bad)))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                res.headers().get("location").unwrap().to_str().unwrap(),
                "/author/settings?err=tz"
            );
        }
        let tz_now: String = sqlx::query_scalar("SELECT timezone FROM site_settings WHERE id=1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(tz_now, "UTC");

        // Valid IANA zone saves and applies to /author/stats labels.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/author/settings")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", &cookie)
                    .body(Body::from(settings_body("America%2FNew_York")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            "/author/settings?saved=1"
        );

        let stats = app
            .oneshot(
                Request::builder()
                    .uri("/author/stats")
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(stats.status(), StatusCode::OK);
        let html = String::from_utf8(
            axum::body::to_bytes(stats.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("All calendar days use the site timezone: America/New_York."));
    }

    #[tokio::test]
    async fn reorder_texts_route_requires_auth_csrf_and_orders_public_work_page() {
        use crate::editorial::Visibility;
        use crate::editorial_store as store;
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let work = store::create_work(&state.db, "Ordered Book", "", Visibility::Public)
            .await
            .unwrap();
        let mut text_ids = Vec::new();
        for name in ["Alpha", "Beta", "Gamma"] {
            let t = store::create_text(&state.db, &work.id, name, "", Visibility::Public)
                .await
                .unwrap();
            text_ids.push(t.id);
        }

        let app = test_router(state.clone());
        let post_reorder = |uri: String, body: String, cookie: Option<String>| {
            let mut b = Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/x-www-form-urlencoded");
            if let Some(c) = cookie {
                b = b.header("cookie", c);
            }
            app.clone().oneshot(b.body(Body::from(body)).unwrap())
        };

        // Unauthenticated -> redirected to login, no reorder applied.
        let res = post_reorder(
            format!("/author/texts/{}/reorder", text_ids[2]),
            format!("csrf_token={csrf}&direction=up"),
            Some(format!("tbp_csrf={csrf}")),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers().get("location").unwrap(), "/login");

        // Authenticated with wrong/missing CSRF match -> forbidden.
        let res = post_reorder(
            format!("/author/texts/{}/reorder", text_ids[2]),
            "csrf_token=wrong-token&direction=up".to_string(),
            Some(format!("tbp_author={token}; tbp_csrf={csrf}")),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Invalid direction -> 400.
        let res = post_reorder(
            format!("/author/texts/{}/reorder", text_ids[2]),
            format!("csrf_token={csrf}&direction=sideways"),
            Some(format!("tbp_author={token}; tbp_csrf={csrf}")),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Move Gamma up twice -> Gamma, Alpha, Beta.
        for _ in 0..2 {
            let res = post_reorder(
                format!("/author/texts/{}/reorder", text_ids[2]),
                format!("csrf_token={csrf}&direction=up"),
                Some(format!("tbp_author={token}; tbp_csrf={csrf}")),
            )
            .await
            .unwrap();
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                res.headers().get("location").unwrap().to_str().unwrap(),
                format!("/author/works/{}", work.id)
            );
        }

        // Public work page lists titles in the author's chosen order.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/works/{}", work.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        let pos = |needle: &str| body.find(needle).unwrap();
        assert!(pos("Gamma") < pos("Alpha") && pos("Alpha") < pos("Beta"));

        // Author work detail shows loop.index (1,2,3), no raw gaps, and reorder forms.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/author/works/{}", work.id))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains(&format!("/author/texts/{}/reorder", text_ids[2])));
        assert!(body.contains("Move up") && body.contains("Move down"));

        // Trashing a text and adding a new one leaves dense public ordering.
        store::trash_text(&state.db, &text_ids[0]).await.unwrap();
        let d = store::create_text(&state.db, &work.id, "Delta", "", Visibility::Public)
            .await
            .unwrap();
        let res = post_reorder(
            format!("/author/texts/{}/reorder", d.id),
            format!("csrf_token={csrf}&direction=up"),
            Some(format!("tbp_author={token}; tbp_csrf={csrf}")),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let orders: Vec<i64> = sqlx::query_scalar(
            "SELECT sort_order FROM texts WHERE work_id=?1 AND deleted_at IS NULL ORDER BY sort_order",
        )
        .bind(&work.id)
        .fetch_all(&state.db)
        .await
        .unwrap();
        assert_eq!(orders, vec![0, 1, 2]);

        // Reordering a trashed text is rejected (400).
        let res = post_reorder(
            format!("/author/texts/{}/reorder", text_ids[0]),
            format!("csrf_token={csrf}&direction=up"),
            Some(format!("tbp_author={token}; tbp_csrf={csrf}")),
        )
        .await
        .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn purge_child_while_parent_trashed_is_safe_and_never_restored() {
        use crate::editorial::{RevisionSource, Visibility};
        use crate::editorial_store as store;
        use crate::performance::{CreatePerformanceInput, PerformanceStatus};
        use crate::performance_store as pstore;

        // Use db::connect so PRAGMA foreign_keys=ON is enforced on every route query.
        let mut state = test_state().await;
        state.db = crate::db::connect("sqlite::memory:").await.unwrap();
        crate::db::migrate(&state.db).await.unwrap();
        let fk: i64 = sqlx::query_scalar("PRAGMA foreign_keys")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(fk, 1);

        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = "csrf-test-token";

        let work = store::create_work(&state.db, "W", "", Visibility::Private)
            .await
            .unwrap();
        let t1 = store::create_text(&state.db, &work.id, "T1", "", Visibility::Private)
            .await
            .unwrap();
        let t2 = store::create_text(&state.db, &work.id, "T2", "", Visibility::Private)
            .await
            .unwrap();
        store::create_revision(
            &state.db,
            &t1.id,
            "t1r1",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        let t1_keep_rev = store::create_revision(
            &state.db,
            &t1.id,
            "t1r2-cascade",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        let t1_purge_rev = store::create_revision(
            &state.db,
            &t1.id,
            "t1r3-ind-purge",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        let t2_rev = store::create_revision(
            &state.db,
            &t2.id,
            "t2r1",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        // Independent trashed revision on T2 (must survive work restore as trashed).
        let t2_ind_trashed = store::create_revision(
            &state.db,
            &t2.id,
            "t2r-ind",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        store::trash_revision(&state.db, &t2_ind_trashed.id)
            .await
            .unwrap();

        // Performances on T1, T2 and an independent surviving text T3.
        let (_w3, t3) =
            store::create_text_with_auto_work(&state.db, None, "T3", "", Visibility::Private)
                .await
                .unwrap();
        let mk_perf = |title: &str, text_id: &str, scheduled: bool| CreatePerformanceInput {
            title: title.to_string(),
            description: None,
            planned_start_at: None,
            planned_duration_minutes: None,
            target_kind: None,
            target_value: None,
            published: Some(false),
            visibility: None,
            start_at_time: None,
            end_at_scheduled_time: None,
            show_spectator_count: None,
            scheduled: Some(scheduled),
            text_id: Some(text_id.to_string()),
        };
        let p1 = pstore::create_performance(&state.db, mk_perf("P1-on-T1", &t1.id, false))
            .await
            .unwrap();
        let p2 = pstore::create_performance(&state.db, mk_perf("P2-sched-on-T2", &t2.id, true))
            .await
            .unwrap();
        let p3 = pstore::create_performance(&state.db, mk_perf("P3-ind-trashed", &t1.id, false))
            .await
            .unwrap();
        pstore::trash_performance(&state.db, &p3.id).await.unwrap();
        // Surviving revision on T3 cites P3 as provenance; purging P3 must only detach it (§7.5).
        let survivor_rev = store::create_revision(
            &state.db,
            &t3.id,
            "born from P3",
            RevisionSource::Performance,
            Some(&p3.id),
            None,
        )
        .await
        .unwrap();

        // T1 independently trashed BEFORE work trash; T2 cascades with work trash.
        store::trash_text(&state.db, &t1.id).await.unwrap();
        store::trash_work(&state.db, &work.id).await.unwrap();

        let app = test_router(state.clone());
        let post = |uri: String, body: String| {
            app.clone().oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(body))
                    .unwrap(),
            )
        };
        let csrf_body = || format!("csrf_token={csrf}");

        // Children cannot be restored individually while parent is trashed.
        assert_eq!(
            post(format!("/author/texts/{}/restore", t1.id), csrf_body())
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            post(
                format!("/author/revisions/{}/restore", t1_keep_rev.id),
                csrf_body()
            )
            .await
            .unwrap()
            .status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            post(
                format!("/author/performances/{}/restore", p1.id),
                csrf_body()
            )
            .await
            .unwrap()
            .status(),
            StatusCode::BAD_REQUEST
        );

        // Purge an individually trashed revision, an independently trashed performance,
        // and the whole trashed text T1 while parent work W is STILL in trash.
        assert_eq!(
            post(
                format!("/author/revisions/{}/purge", t1_purge_rev.id),
                csrf_body()
            )
            .await
            .unwrap()
            .status(),
            StatusCode::SEE_OTHER
        );
        assert_eq!(
            post(format!("/author/performances/{}/purge", p3.id), csrf_body())
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        // Surviving revision kept, provenance detached, FK clean.
        let sr = store::get_revision(&state.db, &survivor_rev.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sr.content_text, "born from P3");
        assert_eq!(sr.performance_id, None);

        assert_eq!(
            post(format!("/author/texts/{}/purge", t1.id), csrf_body())
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        assert!(store::get_text(&state.db, &t1.id).await.unwrap().is_none());
        assert!(
            store::get_revision(&state.db, &t1_keep_rev.id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            pstore::get_performance(&state.db, &p1.id)
                .await
                .unwrap()
                .is_none()
        );
        // All non-trashed performances on T3 survived.
        assert!(store::get_text(&state.db, &t3.id).await.unwrap().is_some());

        // Restoring parent work W restores T2, its cascade-trashed revision and P2,
        // never the purged T1/revisions/P1, and never independently trashed items.
        assert_eq!(
            post(format!("/author/works/{}/restore", work.id), csrf_body())
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        assert!(
            store::get_work(&state.db, &work.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert!(store::get_text(&state.db, &t1.id).await.unwrap().is_none());
        assert!(
            store::get_revision(&state.db, &t1_keep_rev.id)
                .await
                .unwrap()
                .is_none()
        );
        let t2_after = store::get_text(&state.db, &t2.id).await.unwrap().unwrap();
        assert!(t2_after.deleted_at.is_none());
        assert_eq!(
            t2_after.current_revision_id.as_deref(),
            Some(t2_rev.id.as_str())
        );
        assert!(
            store::get_revision(&state.db, &t2_ind_trashed.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_some()
        );
        let p2_after = pstore::get_performance(&state.db, &p2.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(p2_after.status, PerformanceStatus::Scheduled);
        assert!(
            pstore::get_performance(&state.db, &p1.id)
                .await
                .unwrap()
                .is_none()
        );

        // Also verify work-level purge with FK ON: purge W after re-trashing it while
        // an independently trashed performance and surviving T3 revision reference items.
        store::trash_work(&state.db, &work.id).await.unwrap();
        assert_eq!(
            post(format!("/author/works/{}/purge", work.id), csrf_body())
                .await
                .unwrap()
                .status(),
            StatusCode::SEE_OTHER
        );
        assert!(
            store::get_work(&state.db, &work.id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(store::get_text(&state.db, &t2.id).await.unwrap().is_none());
        assert!(store::get_text(&state.db, &t3.id).await.unwrap().is_some());
        assert!(
            store::get_revision(&state.db, &survivor_rev.id)
                .await
                .unwrap()
                .is_some()
        );
    }

    async fn make_author_session(state: &AppState) -> (String, String) {
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        (token, "csrf-test-token".to_string())
    }

    fn form_request(
        method: &str,
        uri: &str,
        body: &str,
        author_token: Option<&str>,
        csrf_cookie: Option<&str>,
    ) -> Request<Body> {
        let mut cookies = Vec::new();
        if let Some(t) = author_token {
            cookies.push(format!("tbp_author={t}"));
        }
        if let Some(c) = csrf_cookie {
            cookies.push(format!("tbp_csrf={c}"));
        }
        let mut b = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/x-www-form-urlencoded");
        if !cookies.is_empty() {
            b = b.header("cookie", cookies.join("; "));
        }
        b.body(Body::from(body.to_string())).unwrap()
    }

    #[tokio::test]
    async fn start_at_time_toggle_and_auto_open_failed_report_routes() {
        let state = test_state().await;
        let (token, csrf) = make_author_session(&state).await;

        let planned = (time::OffsetDateTime::now_utc() + time::Duration::hours(1))
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let p = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Auto Show".into(),
                description: None,
                planned_start_at: Some(planned),
                planned_duration_minutes: Some(30),
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: Some(crate::editorial::Visibility::Public),
                start_at_time: Some(false),
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(true),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let draft = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Draft no time".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let toggle_url = format!("/author/performances/{}/start-at-time", p.id);

        // Unauthenticated -> 303 /login.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &toggle_url,
                &format!("csrf_token={csrf}&enabled=true"),
                None,
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers().get("location").unwrap(), "/login");

        // Wrong CSRF -> 403.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &toggle_url,
                "csrf_token=bad&enabled=true",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // Valid enable -> 303 to redirect_to; DB updated.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &toggle_url,
                &format!("csrf_token={csrf}&enabled=true&redirect_to=/author"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers().get("location").unwrap(), "/author");
        assert!(
            crate::performance_store::get_performance(&state.db, &p.id)
                .await
                .unwrap()
                .unwrap()
                .start_at_time
        );

        // External redirect_to is rejected (falls back to safe local edit URL).
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &toggle_url,
                &format!("csrf_token={csrf}&enabled=true&redirect_to=https://evil.example/x"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            format!("/author/performances/{}/edit", p.id)
        );

        // Omitting `enabled` (unchecked checkbox) disables start_at_time.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &toggle_url,
                &format!("csrf_token={csrf}"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert!(
            !crate::performance_store::get_performance(&state.db, &p.id)
                .await
                .unwrap()
                .unwrap()
                .start_at_time
        );

        // Enabling without a planned start time on a draft -> 400.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &format!("/author/performances/{}/start-at-time", draft.id),
                &format!("csrf_token={csrf}&enabled=true"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Auto-open failure endpoint: re-enable start_at_time first.
        sqlx::query("UPDATE performances SET start_at_time=1 WHERE id=?1")
            .bind(&p.id)
            .execute(&state.db)
            .await
            .unwrap();
        let fail_url = format!("/author/performances/{}/auto-open-failed", p.id);

        // Unauthenticated -> 303; bad CSRF -> 403.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &fail_url,
                &format!("csrf_token={csrf}"),
                None,
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &fail_url,
                "csrf_token=nope",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        // SMTP not configured -> alert claimed in DB, but NO email enqueued ("where configured").
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &fail_url,
                &format!("csrf_token={csrf}"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let alerted: Option<String> =
            sqlx::query_scalar("SELECT auto_start_alerted_at FROM performances WHERE id=?1")
                .bind(&p.id)
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert!(alerted.is_some());
        let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_queue")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(
            queued, 0,
            "no author email enqueued when SMTP is unconfigured"
        );

        // Configure SMTP and reset dedup -> first failure email enqueued to author, never again twice.
        enable_dummy_smtp(&state.db).await;
        sqlx::query("UPDATE performances SET auto_start_alerted_at=NULL WHERE id=?1")
            .bind(&p.id)
            .execute(&state.db)
            .await
            .unwrap();
        for _ in 0..3 {
            let res = app
                .clone()
                .oneshot(form_request(
                    "POST",
                    &fail_url,
                    &format!("csrf_token={csrf}"),
                    Some(&token),
                    Some(&csrf),
                ))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
        }
        let to_email: String =
            sqlx::query_scalar("SELECT to_email FROM mail_queue ORDER BY created_at LIMIT 1")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(to_email, "a@b.c", "alert goes to author, not spectators");
        let total_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mail_queue")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(
            total_rows, 1,
            "failure email deduplicated across repeated reports"
        );
    }

    #[tokio::test]
    async fn upcoming_hero_lead_window_and_settings_lead_time() {
        let state = test_state().await;
        let (token, csrf) = make_author_session(&state).await;
        let app = test_router(state.clone());

        // Unauth -> 303 /login.
        let res = app
            .clone()
            .oneshot(form_request("GET", "/author/upcoming-hero", "", None, None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        // Empty fragment when no upcoming performance.
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                "/author/upcoming-hero",
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("data-upcoming-hero-fragment"));
        assert!(!body.contains("<aside"));

        let mk = |title: &str, secs: i64| crate::performance::CreatePerformanceInput {
            title: title.into(),
            description: None,
            planned_start_at: Some(
                (time::OffsetDateTime::now_utc() + time::Duration::seconds(secs))
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap(),
            ),
            planned_duration_minutes: Some(60),
            target_kind: None,
            target_value: None,
            published: Some(true),
            visibility: Some(crate::editorial::Visibility::Public),
            start_at_time: None,
            end_at_scheduled_time: None,
            show_spectator_count: None,
            scheduled: Some(true),
            text_id: None,
        };

        let far = crate::performance_store::create_performance(
            &state.db,
            mk("Far future show", 3 * 3600),
        )
        .await
        .unwrap();
        let near = crate::performance_store::create_performance(&state.db, mk("Near show", 600))
            .await
            .unwrap();

        // Within default 15 min lead: near show appears, far show does not.
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                "/author/upcoming-hero",
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("Near show"));
        assert!(!body.contains("Far future show"));
        assert!(body.contains("Start at time"));
        assert!(body.contains("name=\"cancel_message\""));

        // Reduce lead time to 5 min via settings form -> near show (10 min away) drops out.
        let settings_base = format!(
            "csrf_token={csrf}&username=alice&email=a%40b.c&public_name=Alice&site_name=Site&time_format=iso&timezone=UTC&smtp_host=&smtp_port=587&smtp_username=&smtp_password=&smtp_from=&smtp_tls=starttls&show_repo_link=true"
        );
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                "/author/settings",
                &format!("{settings_base}&upcoming_hero_lead_minutes=5"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert!(
            res.headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("saved=1")
        );
        let stored_lead: i64 =
            sqlx::query_scalar("SELECT upcoming_hero_lead_minutes FROM site_settings WHERE id=1")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(stored_lead, 5);

        // Omitting lead field in settings preserves stored value (backwards compatibility).
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                "/author/settings",
                &settings_base,
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let stored_lead: i64 =
            sqlx::query_scalar("SELECT upcoming_hero_lead_minutes FROM site_settings WHERE id=1")
                .fetch_one(&state.db)
                .await
                .unwrap();
        assert_eq!(stored_lead, 5);

        // Invalid lead time redirects with error.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                "/author/settings",
                &format!("{settings_base}&upcoming_hero_lead_minutes=-4"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            "/author/settings?err=lead_time"
        );

        // Restore lead to 15 and verify overdue scheduled performance stays visible with prominent start.
        sqlx::query("UPDATE site_settings SET upcoming_hero_lead_minutes=15 WHERE id=1")
            .execute(&state.db)
            .await
            .unwrap();
        let overdue =
            crate::performance_store::create_performance(&state.db, mk("Overdue show", -120))
                .await
                .unwrap();
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                "/author/upcoming-hero",
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("Overdue show"));
        assert!(!body.contains("Near show") && !body.contains("Far future show"));
        assert!(body.contains("Planned start time has arrived"));

        // Cancelled or active performance is not shown as next scheduled hero.
        crate::performance_store::cancel_performance(&state.db, &overdue.id, Some("sorry".into()))
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                "/author/upcoming-hero",
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("Near show"));
        assert!(!body.contains("Overdue show"));
        let _ = far;
        let _ = near;
    }

    #[tokio::test]
    async fn performance_edit_page_and_update_enforce_rules_and_visibility() {
        let state = test_state().await;
        let (token, csrf) = make_author_session(&state).await;
        sqlx::query("UPDATE site_settings SET timezone='UTC' WHERE id=1")
            .execute(&state.db)
            .await
            .unwrap();

        let p = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Edit Me".into(),
                description: Some("old".into()),
                planned_start_at: Some("2099-01-02T10:00:00Z".into()),
                planned_duration_minutes: Some(60),
                target_kind: Some(crate::performance::TargetKind::Words),
                target_value: Some(500),
                published: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                start_at_time: Some(false),
                end_at_scheduled_time: None,
                show_spectator_count: Some(true),
                scheduled: Some(true),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let edit_url = format!("/author/performances/{}/edit", p.id);
        let app = test_router(state.clone());

        // Auth + CSRF required.
        let res = app
            .clone()
            .oneshot(form_request("GET", &edit_url, "", None, None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                &edit_url,
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("value=\"Edit Me\""));
        assert!(body.contains("data-start-at-time-checkbox"));

        let valid_body = format!(
            "csrf_token={csrf}&title=Updated+Show&description=New+desc&planned_start_local=2099-03-04T19%3A30&planned_duration_minutes=45&target_kind=characters&target_value=1200&visibility=public&start_at_time=true&end_at_scheduled_time=true&show_spectator_count=true"
        );
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &edit_url,
                "csrf_token=bad&title=x",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);

        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &edit_url,
                &valid_body,
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            format!("/author/performances/{}/edit?saved=1", p.id)
        );
        let updated = crate::performance_store::get_performance(&state.db, &p.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.title, "Updated Show");
        assert_eq!(
            updated.planned_start_at.as_deref(),
            Some("2099-03-04T19:30:00Z")
        );
        assert_eq!(updated.planned_duration_seconds, Some(45 * 60));
        assert_eq!(
            updated.target_kind,
            Some(crate::performance::TargetKind::Characters)
        );
        assert_eq!(updated.target_value, Some(1200));
        assert!(updated.start_at_time);
        assert!(updated.end_at_scheduled_time);
        assert!(updated.published);
        assert_eq!(updated.visibility, "public");

        // Public performance page renders consistent target label "characters (no spaces)".
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                &format!("/performances/{}", p.id),
                "",
                None,
                None,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("1200 characters (no spaces)"));

        // Author live page renders target progress element and data-target-type="characters"
        // (handled by static/author.js target gauge).
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                &format!("/author/performances/{}", p.id),
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("data-target-type=\"characters\""));

        // Unpublish + clear planned time -> Draft (not public on /performances public API).
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &edit_url,
                &format!(
                    "csrf_token={csrf}&title=Draft+Again&planned_start_local=&visibility=private"
                ),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let updated = crate::performance_store::get_performance(&state.db, &p.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.status, crate::performance::PerformanceStatus::Draft);
        assert!(!updated.published);
        assert_eq!(updated.visibility, "private");

        // Past planned start time cannot be edited (spec v1 §9.1) -> 400 and unchanged.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &edit_url,
                &format!(
                    "csrf_token={csrf}&title=Too+Late&planned_start_local=2000-01-01T10%3A00&visibility=private"
                ),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        // Now past planned_start_local is set -> immediately past -> subsequent edit blocked.
        let res = app
            .clone()
            .oneshot(form_request(
                "POST",
                &edit_url,
                &format!("csrf_token={csrf}&title=Even+Later&visibility=public"),
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            crate::performance_store::get_performance(&state.db, &p.id)
                .await
                .unwrap()
                .unwrap()
                .title,
            "Too Late"
        );
        let res = app
            .clone()
            .oneshot(form_request(
                "GET",
                &edit_url,
                "",
                Some(&token),
                Some(&csrf),
            ))
            .await
            .unwrap();
        let body = String::from_utf8(
            axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(body.contains("Editing closed"));

        // Push subscribe: audience="author" only honored for authenticated author.
        let csrf_json = |endpoint: &str, audience: Option<&str>| {
            let mut v = valid_push_json(endpoint);
            if let Some(a) = audience {
                v["audience"] = serde_json::json!(a);
            }
            v.to_string()
        };
        // Unauthenticated with audience=author -> stored as reader (is_author=0).
        let req = Request::builder()
            .method("POST")
            .uri("/api/push/subscribe")
            .header("content-type", "application/json")
            .header("cookie", format!("tbp_csrf={csrf}"))
            .header("x-csrf-token", &csrf)
            .body(Body::from(csrf_json(
                "https://push.example/reader-pretend-author",
                Some("author"),
            )))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let flag: i64 = sqlx::query_scalar(
            "SELECT is_author FROM push_subscriptions WHERE endpoint='https://push.example/reader-pretend-author'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(
            flag, 0,
            "unauthenticated caller cannot claim author push audience"
        );

        // Authenticated author with audience=author -> is_author=1.
        let req = Request::builder()
            .method("POST")
            .uri("/api/push/subscribe")
            .header("content-type", "application/json")
            .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
            .header("x-csrf-token", &csrf)
            .body(Body::from(csrf_json(
                "https://push.example/author-browser",
                Some("author"),
            )))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let flag: i64 = sqlx::query_scalar(
            "SELECT is_author FROM push_subscriptions WHERE endpoint='https://push.example/author-browser'",
        )
        .fetch_one(&state.db)
        .await
        .unwrap();
        assert_eq!(flag, 1);
    }

    #[tokio::test]
    async fn new_performance_prefills_from_live_text_and_text_page_offers_scheduling() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();
        let csrf = crate::auth::generate_csrf_token();

        let work = crate::editorial_store::create_work(
            &state.db,
            "Novel",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let text = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "Midnight Draft",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let trashed_text = crate::editorial_store::create_text(
            &state.db,
            &work.id,
            "Trashed Draft",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        crate::editorial_store::trash_text(&state.db, &trashed_text.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let fetch_html = |uri: String| {
            let app = app.clone();
            let token = token.clone();
            let csrf = csrf.clone();
            async move {
                let res = app
                    .oneshot(form_request("GET", &uri, "", Some(&token), Some(&csrf)))
                    .await
                    .unwrap();
                assert_eq!(res.status(), StatusCode::OK, "uri {uri}");
                let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
                    .await
                    .unwrap();
                String::from_utf8(bytes.to_vec()).unwrap()
            }
        };

        // Preselected live text: option marked selected and title prefilled.
        let html = fetch_html(format!("/performances/new?text_id={}", text.id)).await;
        assert!(
            html.contains(&format!("<option value=\"{}\" selected>", text.id)),
            "expected preselected option in {html}"
        );
        assert!(html.contains("placeholder=\"Performance title\" value=\"Midnight Draft\""));

        // No query: nothing preselected, empty title.
        let plain = fetch_html("/performances/new".to_string()).await;
        assert!(!plain.contains(&format!("<option value=\"{}\" selected>", text.id)));
        assert!(plain.contains("placeholder=\"Performance title\" value=\"\""));

        // Unknown or trashed text_id: never preselected, title not prefilled.
        for bad_uri in [
            "/performances/new?text_id=00000000-0000-0000-0000-000000000000".to_string(),
            format!("/performances/new?text_id={}", trashed_text.id),
        ] {
            let h = fetch_html(bad_uri).await;
            assert!(
                !h.contains(" selected>"),
                "unexpected selected option in {h}"
            );
            assert!(h.contains("placeholder=\"Performance title\" value=\"\""));
        }

        // Author text page links to the prefilled configuration screen.
        let t_html = fetch_html(format!("/author/texts/{}", text.id)).await;
        assert!(
            t_html.contains(&format!("href=\"/performances/new?text_id={}\"", text.id)),
            "expected schedule link on text page"
        );
    }

    // ---------------------------------------------------------------------
    // E14 — Native immersive live authoring screen + management page
    // ---------------------------------------------------------------------

    async fn e14_author(state: &AppState) -> String {
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap()
    }

    async fn e14_mk_perf(
        state: &AppState,
        title: &str,
        kind: Option<crate::performance::TargetKind>,
        val: Option<i64>,
        scheduled: bool,
        published: bool,
        text_id: Option<String>,
    ) -> crate::performance::Performance {
        crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: title.to_string(),
                description: None,
                planned_start_at: if scheduled {
                    Some("2099-01-01T20:00:00Z".into())
                } else {
                    None
                },
                planned_duration_minutes: if scheduled { Some(30) } else { None },
                target_kind: kind,
                target_value: val,
                published: Some(published),
                visibility: Some(if published {
                    crate::editorial::Visibility::Public
                } else {
                    crate::editorial::Visibility::Private
                }),
                start_at_time: Some(false),
                end_at_scheduled_time: Some(false),
                show_spectator_count: Some(true),
                scheduled: Some(scheduled),
                text_id,
            },
        )
        .await
        .unwrap()
    }

    fn e14_get(uri: &str, token: &str, csrf: &str) -> Request<Body> {
        Request::builder()
            .method("GET")
            .uri(uri)
            .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
            .body(Body::empty())
            .unwrap()
    }

    fn e14_post(
        uri: &str,
        body: &str,
        token: &str,
        csrf: &str,
        json_headers: bool,
    ) -> Request<Body> {
        let mut req = form_request("POST", uri, body, Some(token), Some(csrf));
        if json_headers {
            req.headers_mut().insert(
                axum::http::header::ACCEPT,
                axum::http::HeaderValue::from_static("application/json"),
            );
            req.headers_mut().insert(
                "x-requested-with",
                axum::http::HeaderValue::from_static("fetch"),
            );
        }
        req
    }

    #[tokio::test]
    async fn e14_live_page_immersive_gate_assets_and_status_dispatch() {
        let state = test_state().await;
        let token = e14_author(&state).await;
        let csrf = "csrf-e14-live";
        let app = test_router(state.clone());

        let draft = e14_mk_perf(
            &state,
            "Immersive Draft",
            Some(crate::performance::TargetKind::Characters),
            Some(1200),
            false,
            false,
            None,
        )
        .await;

        // GET draft live page: immersive shell, Start gate, zero side effects.
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", draft.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains("id=\"start-screen\""), "{html}");
        assert_eq!(html.matches("id=\"start-button\"").count(), 1);
        assert!(html.contains("id=\"end-button\""));
        assert!(html.contains("id=\"editor-display\""));
        assert!(html.contains("id=\"editor-input\""));
        assert!(html.contains("id=\"completion-screen\""));
        assert!(html.contains("data-target-type=\"characters\""));
        assert!(html.contains("data-target-value=\"1200\""));
        assert!(html.contains("data-performance-status=\"draft\""));
        assert!(html.contains("data-end-mandatory=\"false\""));
        assert!(html.contains(&format!("data-log-id=\"{}\"", draft.log_id)));
        assert!(html.contains("<meta name=\"csrf-token\""));

        let start_tag = {
            let s = html.find("<section id=\"start-screen\"").unwrap();
            let e = html[s..].find('>').unwrap() + s;
            &html[s..=e]
        };
        assert!(!start_tag.contains("hidden"), "{start_tag}");

        // Script order matches dependency chain; zero legacy chrome/bundles.
        let i1 = html.find("/static/markdown.js").unwrap();
        let i2 = html.find("/static/replay-engine.js").unwrap();
        let i3 = html.find("/static/author-core.js").unwrap();
        let i4 = html.find("/static/author.js").unwrap();
        assert!(i1 < i2 && i2 < i3 && i3 < i4);
        assert!(!html.contains("site-header"));
        assert!(!html.contains("site-footer"));
        assert!(!html.contains("author-nav"));
        assert!(!html.contains("/static/app.css"));
        assert!(!html.to_lowercase().contains("milkdown"));
        assert!(
            !html.contains(&format!(
                "action=\"/author/performances/{}/start\"",
                draft.id
            )),
            "Start must be a button gesture, never a form POST"
        );

        let after_get = crate::performance_store::get_performance(&state.db, &draft.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            after_get.status,
            crate::performance::PerformanceStatus::Draft
        );

        // Scheduled page also uses the Start gate.
        let sched = e14_mk_perf(&state, "Scheduled Live", None, None, true, true, None).await;
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", sched.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let s_html = body_text(res).await;
        assert!(s_html.contains("data-performance-status=\"scheduled\""));
        assert!(s_html.contains("id=\"start-screen\""));

        // Active page hides the Start gate and shows live workspace (still no auto-submit).
        crate::performance_store::start_performance(&state.db, &draft.id)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", draft.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let active_html = body_text(res).await;
        assert!(active_html.contains("data-performance-status=\"active\""));
        let start_tag = {
            let s = active_html.find("<section id=\"start-screen\"").unwrap();
            let e = active_html[s..].find('>').unwrap() + s;
            &active_html[s..=e]
        };
        assert!(start_tag.contains("hidden"), "{start_tag}");
        let ws_tag = {
            let s = active_html.find("<div id=\"live-workspace\"").unwrap();
            let e = active_html[s..].find('>').unwrap() + s;
            &active_html[s..=e]
        };
        assert!(!ws_tag.contains("hidden"), "{ws_tag}");

        // Completed status switches to management page.
        crate::performance_store::end_performance(&state.db, &draft.id)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", draft.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let c_html = body_text(res).await;
        assert!(c_html.contains("id=\"manage-status\""));
        assert!(c_html.contains(&format!(
            "action=\"/author/performances/{}/final-text-visibility\"",
            draft.id
        )));
        assert!(c_html.contains(&format!(
            "action=\"/author/performances/{}/replay-visibility\"",
            draft.id
        )));
        assert!(!c_html.contains("id=\"start-button\""));
        assert!(!c_html.contains("id=\"editor-input\""));
    }

    #[tokio::test]
    async fn e14_start_end_json_negotiation_conflicts_and_legacy_redirect() {
        let state = test_state().await;
        let token = e14_author(&state).await;
        let csrf = "csrf-e14-lifecycle";
        let app = test_router(state.clone());

        // Unauthenticated /author/editor redirects away without rendering an editor.
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/author/editor")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(res.status().is_redirection());
        assert!(
            res.headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("/login")
        );

        // Authenticated with nothing active -> /author dashboard.
        let res = app
            .clone()
            .oneshot(e14_get("/author/editor", &token, csrf))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(res.headers().get("location").unwrap(), "/author");

        let p1 = e14_mk_perf(&state, "First", None, None, false, false, None).await;
        let p2 = e14_mk_perf(&state, "Second", None, None, false, false, None).await;
        let p3 = e14_mk_perf(&state, "Third", None, None, false, false, None).await;

        // JSON start on draft p1.
        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/performances/{}/start", p1.id),
                &format!("csrf_token={csrf}"),
                &token,
                csrf,
                true,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let j: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
        assert_eq!(j["status"], "active");
        assert_eq!(j["log_id"], p1.log_id);
        assert!(j["actual_started_at"].is_string());

        // Starting already-active p1 -> 400; starting p2 while p1 active -> 400.
        for pid in [&p1.id, &p2.id] {
            let res = app
                .clone()
                .oneshot(e14_post(
                    &format!("/author/performances/{pid}/start"),
                    &format!("csrf_token={csrf}"),
                    &token,
                    csrf,
                    true,
                ))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        }

        // Legacy /author/editor now redirects to the active performance screen.
        let res = app
            .clone()
            .oneshot(e14_get("/author/editor", &token, csrf))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            format!("/author/performances/{}", p1.id)
        );

        // JSON end on p1.
        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/performances/{}/end", p1.id),
                &format!("csrf_token={csrf}"),
                &token,
                csrf,
                true,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let j: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
        assert_eq!(j["status"], "completed");
        assert!(j["actual_ended_at"].is_string());
        assert!(j["final_text"].is_string());

        // Starting a completed performance -> 400.
        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/performances/{}/start", p1.id),
                &format!("csrf_token={csrf}"),
                &token,
                csrf,
                true,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        // Regular form posts (no JSON negotiation) still get 303 redirects.
        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/performances/{}/start", p2.id),
                &format!("csrf_token={csrf}"),
                &token,
                csrf,
                false,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            format!("/author/performances/{}", p2.id)
        );

        // Bad CSRF rejected with 403 on p3.
        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/performances/{}/start", p3.id),
                "csrf_token=wrong-token",
                &token,
                csrf,
                true,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn e14_manage_page_flags_independence_and_trash_parent_rules() {
        let state = test_state().await;
        let token = e14_author(&state).await;
        let csrf = "csrf-e14-manage";
        let app = test_router(state.clone());

        // Completed performance: independent final-text & replay toggles.
        let pc = e14_mk_perf(&state, "Completed", None, None, false, false, None).await;
        crate::performance_store::start_performance(&state.db, &pc.id)
            .await
            .unwrap();
        crate::performance_store::end_performance(&state.db, &pc.id)
            .await
            .unwrap();
        let flags = crate::performance_store::get_performance(&state.db, &pc.id)
            .await
            .unwrap()
            .unwrap();
        assert!(flags.final_text_published && flags.replay_public);

        for (route, field, want_ft, want_rp) in [
            ("final-text-visibility", "enabled=false", false, true),
            ("replay-visibility", "enabled=false", false, false),
            ("replay-visibility", "enabled=true", false, true),
            ("final-text-visibility", "enabled=true", true, true),
        ] {
            let res = app
                .clone()
                .oneshot(e14_post(
                    &format!("/author/performances/{}/{}", pc.id, route),
                    &format!("csrf_token={csrf}&{field}&redirect_to=https://evil.example/phish"),
                    &token,
                    csrf,
                    false,
                ))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                res.headers().get("location").unwrap().to_str().unwrap(),
                format!("/author/performances/{}", pc.id),
                "external redirect_to must be rejected"
            );
            let p = crate::performance_store::get_performance(&state.db, &pc.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(p.final_text_published, want_ft, "{route} {field}");
            assert_eq!(p.replay_public, want_rp, "{route} {field}");
        }

        // Non-completed performance refuses completed-only flag setters (400).
        let pd = e14_mk_perf(&state, "Draft flags", None, None, false, false, None).await;
        for route in ["final-text-visibility", "replay-visibility"] {
            let res = app
                .clone()
                .oneshot(e14_post(
                    &format!("/author/performances/{}/{}", pd.id, route),
                    &format!("csrf_token={csrf}&enabled=true"),
                    &token,
                    csrf,
                    false,
                ))
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        }

        // Cancelled performance manage page: status, note, trash/publish, no Start.
        let pcanc = e14_mk_perf(&state, "Cancelled Perf", None, None, false, true, None).await;
        crate::performance_store::cancel_performance(
            &state.db,
            &pcanc.id,
            Some("Technical issue".into()),
        )
        .await
        .unwrap();
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", pcanc.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains("Technical issue"));
        assert!(html.contains("cancelled"));
        assert!(!html.contains("id=\"start-button\""));
        assert!(!html.contains("final-text-visibility\""));

        // Independently trashed: individual Restore + Purge offered.
        let pt = e14_mk_perf(&state, "Independent Trash", None, None, false, false, None).await;
        crate::performance_store::trash_performance(&state.db, &pt.id)
            .await
            .unwrap();
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", pt.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains(&format!("/author/performances/{}/restore", pt.id)));
        assert!(html.contains(&format!("/author/performances/{}/purge", pt.id)));
        assert!(!html.contains("Restore its text first"));

        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/performances/{}/restore", pt.id),
                &format!("csrf_token={csrf}"),
                &token,
                csrf,
                false,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            crate::performance_store::get_performance(&state.db, &pt.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            crate::performance::PerformanceStatus::Draft
        );

        // Cascade-trashed via parent text: "Restore its text first", no restore/purge forms.
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &state.db,
            None,
            "Parent Text E14",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let pp = e14_mk_perf(
            &state,
            "Cascade Trash",
            None,
            None,
            false,
            true,
            Some(text.id.clone()),
        )
        .await;
        let res = app
            .clone()
            .oneshot(e14_post(
                &format!("/author/texts/{}/trash", text.id),
                &format!("csrf_token={csrf}"),
                &token,
                csrf,
                false,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let pp_db = crate::performance_store::get_performance(&state.db, &pp.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(pp_db.status, crate::performance::PerformanceStatus::Trashed);
        assert!(pp_db.trashed_by_parent_id.is_some());

        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}", pp.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_text(res).await;
        assert!(html.contains("Restore its text first"));
        assert!(!html.contains(&format!(
            "action=\"/author/performances/{}/restore\"",
            pp.id
        )));
        assert!(!html.contains(&format!("action=\"/author/performances/{}/purge\"", pp.id)));

        // Trashed performance edit page stays 404.
        let res = app
            .clone()
            .oneshot(e14_get(
                &format!("/author/performances/{}/edit", pp.id),
                &token,
                csrf,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    async fn e14_recv_until<'a>(
        ws: &'a mut ws_harness::WsClient,
        pred: impl Fn(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        for _ in 0..40 {
            let msg = ws.recv_json_timeout().await;
            if pred(&msg) {
                return msg;
            }
        }
        panic!("expected WS message not received after 40 frames");
    }

    #[tokio::test]
    async fn e14_ws_author_hello_ack_client_seq_reject_and_spectator_fanout() {
        let state = ws_harness::test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        let token = crate::auth::create_session(&state.db, &author_id)
            .await
            .unwrap();

        let perf = e14_mk_perf(&state, "WS Live E14", None, None, false, true, None).await;
        crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();
        let port = ws_harness::spawn_server(state.clone()).await;
        let cookie = format!("tbp_author={token}");

        // Author connects and says hello.
        let mut author = ws_harness::WsClient::connect(port, &perf.log_id, Some(&cookie)).await;
        author
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        let ack = e14_recv_until(&mut author, |m| m["type"] == "hello_ack").await;
        assert_eq!(ack["last_seq"], 0); // seq 0 is editor_start
        assert!(ack["last_client_seq"].is_null());

        // Valid text_insert with client_seq=1 -> ack carrying client_seq and seq=1.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"ev-a1","client_seq":1,"client_ts_ms":10,"payload":{"type":"text_insert","pos":0,"text":"h"}}"#,
            )
            .await;
        let a1 = e14_recv_until(&mut author, |m| m["type"] == "ack").await;
        assert_eq!(a1["client_seq"], 1);
        assert_eq!(a1["seq"], 1);

        // Anonymous spectator catches up and receives seq 0 and seq 1.
        let mut spec = ws_harness::WsClient::connect(port, &perf.log_id, None).await;
        spec.send_text(r#"{"type":"hello","role":"spectator","last_seq":-1}"#)
            .await;
        let ev1 = e14_recv_until(&mut spec, |m| {
            m["type"] == "event" && m["event"]["seq"] == 1
        })
        .await;
        assert_eq!(ev1["event"]["payload"]["text"], "h");

        // Invalid text_insert (empty text) with client_seq=2 -> correlated error, never persisted.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"ev-bad","client_seq":2,"client_ts_ms":20,"payload":{"type":"text_insert","pos":1,"text":""}}"#,
            )
            .await;
        let err = e14_recv_until(&mut author, |m| m["type"] == "error").await;
        assert_eq!(err["client_seq"], 2);
        assert_eq!(err["event_id"], "ev-bad");
        assert!(err["message"].as_str().unwrap().len() > 0);

        let persisted = crate::events::store::read_events_from(&state.db, &perf.log_id, 0)
            .await
            .unwrap();
        assert_eq!(persisted.len(), 2, "rejected event must not be persisted");

        // Spectator sees no event for rejected insert.
        for _ in 0..4 {
            if let Some(m) = spec
                .try_recv_json(std::time::Duration::from_millis(60))
                .await
            {
                assert!(m["type"] != "event", "unexpected event on spectator: {m}");
            }
        }

        // Second hello on an already-registered author socket -> "already connected" error.
        author
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        let dup = e14_recv_until(&mut author, |m| m["type"] == "error").await;
        assert_eq!(dup["message"], "already connected");

        // Rejected client_seq=2 did not advance server last_client_seq: next valid seq is 2.
        author
            .send_text(
                r#"{"type":"author_event","event_id":"ev-a2","client_seq":2,"client_ts_ms":30,"payload":{"type":"text_insert","pos":1,"text":"i"}}"#,
            )
            .await;
        let a2 = e14_recv_until(&mut author, |m| m["type"] == "ack").await;
        assert_eq!(a2["client_seq"], 2);
        assert_eq!(a2["seq"], 2);

        // Author socket receives acks only (never its own text events back).
        for _ in 0..3 {
            if let Some(m) = author
                .try_recv_json(std::time::Duration::from_millis(50))
                .await
            {
                assert_ne!(
                    m["type"], "event",
                    "author must not receive broadcast events: {m}"
                );
            }
        }

        // Spectator receives the live event.
        let ev2 = e14_recv_until(&mut spec, |m| {
            m["type"] == "event" && m["event"]["seq"] == 2
        })
        .await;
        assert_eq!(ev2["event"]["payload"]["text"], "i");
        assert_eq!(ev2["event"]["client_seq"], 2);

        // Author reconnect: hello_ack exposes last_client_seq + last_seq for resync.
        author.close().await;
        let mut author2 = ws_harness::WsClient::connect(port, &perf.log_id, Some(&cookie)).await;
        author2
            .send_text(r#"{"type":"hello","role":"author"}"#)
            .await;
        let ack2 = e14_recv_until(&mut author2, |m| m["type"] == "hello_ack").await;
        assert_eq!(ack2["last_client_seq"], 2);
        assert_eq!(ack2["last_seq"], 2);

        author2.close().await;
        spec.close().await;
    }
}
