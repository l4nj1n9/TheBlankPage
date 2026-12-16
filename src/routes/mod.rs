pub mod health;
pub mod pages;

use crate::config::Config;
use axum::Router;
use axum::routing::get;
use tower_http::services::ServeDir;

pub fn router(config: &Config) -> Router {
    Router::new()
        .route("/", get(pages::home))
        .route("/health", get(health::health))
        .route("/author", get(pages::author))
        .route("/replay", get(pages::replay))
        .nest_service("/static", ServeDir::new(&config.static_dir))
}

#[cfg(test)]
mod tests {
    use super::router;
    use crate::config::Config;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    fn test_config() -> Config {
        Config {
            host: "127.0.0.1".to_string(),
            port: 3000,
            database_url: "sqlite::memory:".to_string(),
            static_dir: "static".into(),
        }
    }

    #[tokio::test]
    async fn health_endpoint_returns_ok() {
        let app = router(&test_config());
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
        let app = router(&test_config());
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
    async fn author_page_returns_html() {
        let app = router(&test_config());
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
        assert!(body.contains("Writing editor"));
        assert!(body.contains("/static/author.js"));
    }

    #[tokio::test]
    async fn replay_page_returns_html() {
        let app = router(&test_config());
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
