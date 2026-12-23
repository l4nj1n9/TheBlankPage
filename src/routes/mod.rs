pub mod auth;
pub mod editorial;
pub mod feeds;
pub mod health;
pub mod pages;
pub mod performances;
pub mod settings;
pub mod subscriptions;

use crate::config::Config;
use crate::live::{AppState, ws_handler};
use axum::Router;
use axum::routing::{get, post};
use tower_http::services::ServeDir;

pub fn router(config: &Config, state: AppState) -> Router {
    Router::new()
        .route("/", get(pages::home))
        .route("/health", get(health::health))
        .route("/feed.xml", get(feeds::rss))
        .route("/calendar.ics", get(feeds::ics))
        .route("/subscribe", post(subscriptions::subscribe))
        .route("/subscribe/confirm", get(subscriptions::confirm))
        .route("/unsubscribe", get(subscriptions::unsubscribe))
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
        .route("/author/settings", get(settings::page).post(settings::save))
        .route("/author/settings/test-smtp", post(settings::test_smtp))
        .route("/api/smtp/test", post(settings::test_smtp_api))
        .route(
            "/author/works",
            get(editorial::works_page).post(editorial::create_work),
        )
        .route("/author/works/{id}", get(editorial::work_page))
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
                unbounded_disconnect_grace_seconds: 120,
                cookie_secure: false,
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
            let msg = spectator.recv_json().await;
            assert_eq!(msg["type"], "event");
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
        let live = spectator.recv_json().await;
        assert_eq!(live["type"], "event");
        assert_eq!(live["event"]["payload"]["text"], " world");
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
    async fn subscribe_rejects_private_performance_and_is_rate_limited() {
        let state = test_state().await;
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

    #[tokio::test]
    async fn push_subscribe_validates_input_and_rate_limits() {
        let state = test_state().await;
        let post = |state: AppState, body: serde_json::Value| async move {
            let app = test_router(state);
            app.oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/push/subscribe")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
        };
        let valid =
            serde_json::json!({"endpoint": "https://push.example/1", "p256dh": "k", "auth": "a"});
        let res = post(
            state.clone(),
            serde_json::json!({"endpoint": "x".repeat(3000), "p256dh": "k", "auth": "a"}),
        )
        .await;
        assert_eq!(res, StatusCode::BAD_REQUEST);
        for i in 0..11 {
            let res = post(state.clone(), valid.clone()).await;
            let expected = if i < 10 {
                StatusCode::OK
            } else {
                StatusCode::TOO_MANY_REQUESTS
            };
            assert_eq!(res, expected, "push attempt {i}");
        }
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
    async fn setup_post_creates_author_once_and_redirects_when_exists() {
        let state = test_state().await;
        let csrf = "csrf-test-token";
        let body = format!(
            "username=alice&password=secret-pass&password_confirm=secret-pass&email=a%40b.c&public_name=Alice&site_name=Site&csrf_token={csrf}&time_format=YYYY-MM-DD+HH%3Amm&timezone=UTC&show_repo_link=true"
        );
        let app = test_router(state.clone());
        let res = app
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
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            "/author"
        );
        // session cookie issued
        let set_cookie = res
            .headers()
            .get_all("set-cookie")
            .iter()
            .map(|v| v.to_str().unwrap().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(set_cookie.contains("tbp_author="));

        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 1);

        // second attempt should redirect to login and not create another author
        let app = test_router(state.clone());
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
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            res.headers().get("location").unwrap().to_str().unwrap(),
            "/login"
        );
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM author")
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn setup_post_rate_limited() {
        let state = test_state().await;
        let csrf = "csrf-test-token";
        // invalid payload: password too short, so no author is created but limiter is consumed
        let body = format!(
            "username=alice&password=short&password_confirm=short&email=a%40b.c&public_name=Alice&site_name=Site&csrf_token={csrf}&time_format=YYYY-MM-DD+HH%3Amm&timezone=UTC&show_repo_link=true"
        );
        for i in 0..10 {
            let app = test_router(state.clone());
            let res = app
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
            assert_eq!(
                res.status(),
                StatusCode::OK,
                "attempt {i} should render validation error"
            );
        }
        let app = test_router(state.clone());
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
    async fn purge_trashed_performance_route_detaches_revision_and_deletes_rows() {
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
            crate::editorial::Visibility::Public,
        )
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
                end_at_scheduled_time: None,
                scheduled: None,
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let started = crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();
        let _ended = crate::performance_store::end_performance(&state.db, &started.id)
            .await
            .unwrap();
        let _trashed = crate::performance_store::trash_performance(&state.db, &perf.id)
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
        assert_eq!(res.status(), StatusCode::SEE_OTHER);

        let perf_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE id=?1")
            .bind(&perf.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(perf_count, 0);
        let rev_perf: Option<Option<String>> =
            sqlx::query_scalar("SELECT performance_id FROM revisions WHERE text_id=?1")
                .bind(&text.id)
                .fetch_optional(&state.db)
                .await
                .unwrap();
        assert_eq!(rev_perf, Some(None));
    }

    #[tokio::test]
    async fn purge_performance_requires_trashed_status() {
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
                end_at_scheduled_time: None,
                scheduled: None,
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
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

        let perf_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE id=?1")
            .bind(&perf.id)
            .fetch_one(&state.db)
            .await
            .unwrap();
        assert_eq!(perf_count, 1);
    }

    #[tokio::test]
    async fn private_performance_endpoints_require_author_session() {
        let state = test_state().await;
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Private".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                end_at_scheduled_time: None,
                scheduled: None,
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                text_id: None,
            },
        )
        .await
        .unwrap();

        // public page hidden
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

        // text page hidden
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/performances/{}/text", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // API hidden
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

        // perf events/snapshot hidden
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/performances/{}/events", perf.id))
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
                    .uri(format!("/api/performances/{}/snapshot", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // log events/snapshot hidden
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/logs/{}/events", perf.log_id))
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
                    .uri(format!("/api/logs/{}/snapshot", perf.log_id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);

        // author session can access API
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
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/performances/{}", perf.id))
                    .header("cookie", format!("tbp_author={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn public_performance_endpoints_allow_public_and_hide_trashed() {
        let state = test_state().await;
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public".into(),
                description: Some("desc".into()),
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                end_at_scheduled_time: None,
                scheduled: None,
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Public),
                text_id: None,
            },
        )
        .await
        .unwrap();

        for uri in [
            format!("/performances/{}", perf.id),
            format!("/performances/{}/text", perf.id),
            format!("/api/performances/{}", perf.id),
            format!("/api/performances/{}/events", perf.id),
            format!("/api/logs/{}/events", perf.log_id),
        ] {
            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .uri(uri.clone())
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::OK,
                "expected public access for {uri}"
            );
        }

        // snapshot: no snapshot => 404 (not auth-hidden); existing snapshot => 200
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/performances/{}/snapshot", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        crate::events::store::save_snapshot(&state.db, &perf.log_id, 0, 0, "hello")
            .await
            .unwrap();
        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/performances/{}/snapshot", perf.id))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // trashed hides even if previously public
        let _ = crate::performance_store::trash_performance(&state.db, &perf.id)
            .await
            .unwrap();
        for uri in [
            format!("/performances/{}", perf.id),
            format!("/performances/{}/text", perf.id),
            format!("/api/performances/{}", perf.id),
            format!("/api/performances/{}/events", perf.id),
            format!("/api/performances/{}/snapshot", perf.id),
            format!("/api/logs/{}/events", perf.log_id),
            format!("/api/logs/{}/snapshot", perf.log_id),
        ] {
            let app = test_router(state.clone());
            let res = app
                .oneshot(
                    Request::builder()
                        .uri(uri.clone())
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                res.status(),
                StatusCode::NOT_FOUND,
                "trashed should hide {uri}"
            );
        }
    }

    #[tokio::test]
    async fn legacy_published_flag_allows_public_access() {
        let state = test_state().await;
        let perf = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Legacy".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                end_at_scheduled_time: None,
                scheduled: None,
                start_at_time: None,
                published: Some(true),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                text_id: None,
            },
        )
        .await
        .unwrap();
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
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn public_feeds_and_list_hide_private_performances() {
        let state = test_state().await;
        let public = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Public Perf".into(),
                description: Some("pub".into()),
                planned_start_at: Some("2099-01-01T10:00:00Z".into()),
                planned_duration_minutes: Some(60),
                target_kind: None,
                target_value: None,
                end_at_scheduled_time: None,
                scheduled: Some(true),
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Public),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let private = crate::performance_store::create_performance(
            &state.db,
            crate::performance::CreatePerformanceInput {
                title: "Private Perf".into(),
                description: Some("secret".into()),
                planned_start_at: Some("2099-01-02T10:00:00Z".into()),
                planned_duration_minutes: Some(60),
                target_kind: None,
                target_value: None,
                end_at_scheduled_time: None,
                scheduled: Some(true),
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                text_id: None,
            },
        )
        .await
        .unwrap();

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
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8_lossy(
            &axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .to_string();
        assert!(body.contains("Public Perf"));
        assert!(!body.contains("Private Perf"));

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/calendar.ics")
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
        assert!(body.contains("Public Perf"));
        assert!(!body.contains("Private Perf"));
        assert!(body.contains(&public.id));

        // RSS only includes completed performances; mark public as completed and private as completed.
        let _ = crate::performance_store::start_performance(&state.db, &public.id)
            .await
            .unwrap();
        let _ = crate::performance_store::end_performance(&state.db, &public.id)
            .await
            .unwrap();
        let _ = crate::performance_store::start_performance(&state.db, &private.id)
            .await
            .unwrap();
        let _ = crate::performance_store::end_performance(&state.db, &private.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/feed.xml")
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
        assert!(body.contains("Public Perf"));
        assert!(!body.contains("Private Perf"));
    }

    #[tokio::test]
    async fn trash_text_blocked_when_performance_active() {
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
            crate::editorial::Visibility::Public,
        )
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
                end_at_scheduled_time: None,
                scheduled: None,
                start_at_time: None,
                published: Some(false),
                show_spectator_count: Some(false),
                visibility: Some(crate::editorial::Visibility::Private),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let _started = crate::performance_store::start_performance(&state.db, &perf.id)
            .await
            .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/author/texts/{}/trash", text.id))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .header("cookie", format!("tbp_author={token}; tbp_csrf={csrf}"))
                    .body(Body::from(format!("csrf_token={csrf}")))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);

        let fetched = crate::editorial_store::get_text(&state.db, &text.id)
            .await
            .unwrap()
            .unwrap();
        assert!(fetched.deleted_at.is_none());
    }

    #[tokio::test]
    async fn home_exposes_only_public_performances_and_works() {
        let state = test_state().await;
        crate::auth::create_author(&state.db, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        for (title, visibility, scheduled) in [
            (
                "Home Public Perf",
                crate::editorial::Visibility::Public,
                true,
            ),
            (
                "Home Private Perf",
                crate::editorial::Visibility::Private,
                true,
            ),
        ] {
            crate::performance_store::create_performance(
                &state.db,
                crate::performance::CreatePerformanceInput {
                    title: title.into(),
                    description: None,
                    planned_start_at: Some("2099-01-01T10:00:00Z".into()),
                    planned_duration_minutes: Some(60),
                    target_kind: None,
                    target_value: None,
                    end_at_scheduled_time: None,
                    scheduled: Some(scheduled),
                    start_at_time: None,
                    published: Some(false),
                    show_spectator_count: Some(false),
                    visibility: Some(visibility),
                    text_id: None,
                },
            )
            .await
            .unwrap();
        }
        crate::editorial_store::create_work(
            &state.db,
            "Home Public Work",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        crate::editorial_store::create_work(
            &state.db,
            "Home Private Work",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();

        let app = test_router(state.clone());
        let res = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = String::from_utf8_lossy(
            &axum::body::to_bytes(res.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .to_string();
        assert!(body.contains("Home Public Perf"));
        assert!(!body.contains("Home Private Perf"));
        assert!(body.contains("Home Public Work"));
        assert!(!body.contains("Home Private Work"));
    }
}
