pub mod health;
pub mod pages;
pub mod sessions;

use crate::config::Config;
use crate::live::{AppState, ws_handler};
use axum::Router;
use axum::routing::get;
use tower_http::services::ServeDir;

pub fn router(config: &Config, state: AppState) -> Router {
    Router::new()
        .route("/", get(pages::home))
        .route("/health", get(health::health))
        .route("/author", get(pages::author_dashboard))
        .route("/author/editor", get(pages::author))
        .route("/replay", get(pages::replay))
        .route("/ws/live", get(ws_handler))
        .route("/sessions/new", get(sessions::new_session_page))
        .route(
            "/sessions",
            get(sessions::sessions_page).post(sessions::create_session),
        )
        .route("/sessions/{id}", get(sessions::session_page))
        .route("/sessions/{id}/text", get(sessions::session_text_page))
        .route("/author/sessions", get(sessions::author_sessions_page))
        .route("/author/sessions/{id}", get(sessions::author_session_page))
        .route(
            "/author/sessions/{id}/start",
            axum::routing::post(sessions::start_session),
        )
        .route(
            "/author/sessions/{id}/end",
            axum::routing::post(sessions::end_session),
        )
        .route(
            "/author/sessions/{id}/waiting",
            axum::routing::post(sessions::waiting_session),
        )
        .route(
            "/author/sessions/{id}/publish",
            axum::routing::post(sessions::publish_session),
        )
        .route(
            "/author/sessions/{id}/unpublish",
            axum::routing::post(sessions::unpublish_session),
        )
        .route("/api/sessions/{id}", get(sessions::session_api))
        .nest_service("/static", ServeDir::new(&config.static_dir))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::router;
    use crate::config::Config;
    use crate::db;
    use crate::live::{AppState, LiveHub};
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tower::ServiceExt;

    async fn test_app() -> Router {
        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 3000,
            database_url: "sqlite::memory:".to_string(),
            static_dir: "static".into(),
            unbounded_disconnect_grace_seconds: 120,
        };
        let pool = db::connect(&config.database_url).await.unwrap();
        db::migrate(&pool).await.unwrap();
        let state = AppState {
            db: pool,
            hub: Arc::new(LiveHub::new()),
            config: config.clone(),
        };
        router(&config, state)
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], br#"{"status":"ok"}"#);
    }

    #[tokio::test]
    async fn home_page_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("The Blank Page"));
        assert!(body.contains("No live session at the moment."));
    }

    #[tokio::test]
    async fn author_dashboard_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/author")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Dashboard"));
        assert!(body.contains("/sessions/new"));
    }

    #[tokio::test]
    async fn author_editor_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/author/editor")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Writing editor"));
        assert!(body.contains("/static/author.js"));
    }

    #[tokio::test]
    async fn replay_page_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/replay")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Replay"));
        assert!(body.contains("/static/replay.js"));
    }
}
