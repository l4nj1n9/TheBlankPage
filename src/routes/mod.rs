pub mod health;
pub mod pages;
pub mod performances;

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
        .route("/performances/new", get(performances::new_performance_page))
        .route(
            "/performances",
            get(performances::performances_page).post(performances::create_performance),
        )
        .route("/performances/{id}", get(performances::performance_page))
        .route("/performances/{id}/text", get(performances::performance_text_page))
        .route("/author/performances", get(performances::author_performances_page))
        .route("/author/performances/{id}", get(performances::author_performance_page))
        .route("/author/performances/{id}/start", axum::routing::post(performances::start_performance))
        .route("/author/performances/{id}/end", axum::routing::post(performances::end_performance))
        .route("/author/performances/{id}/publish", axum::routing::post(performances::publish_performance))
        .route("/author/performances/{id}/unpublish", axum::routing::post(performances::unpublish_performance))
        .route("/api/performances/{id}", get(performances::performance_api))
        .nest_service("/static", ServeDir::new(&config.static_dir))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::db;
    use crate::live::{AppState, LiveHub};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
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
            hub: std::sync::Arc::new(LiveHub::new()),
            config: config.clone(),
        };
        router(&config, state)
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = test_app().await;
        let response = app
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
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
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("The Blank Page"));
        assert!(body.contains("No live performance at the moment."));
    }

    #[tokio::test]
    async fn author_dashboard_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(Request::builder().uri("/author").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Dashboard"));
        assert!(body.contains("/performances/new"));
    }

    #[tokio::test]
    async fn author_editor_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(Request::builder().uri("/author/editor").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Writing editor"));
        assert!(body.contains("/static/author.js"));
    }

    #[tokio::test]
    async fn replay_page_returns_html() {
        let app = test_app().await;
        let response = app
            .oneshot(Request::builder().uri("/replay").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(body.contains("Replay"));
        assert!(body.contains("/static/replay.js"));
    }
}
