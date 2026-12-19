pub mod auth;
pub mod feeds;
pub mod health;
pub mod pages;
pub mod performances;

use crate::config::Config;
use crate::live::{AppState, ws_handler};
use axum::Router;
use axum::routing::{get, post};
use tower_http::services::ServeDir;

pub fn router(config: &Config, state: AppState) -> Router {
    Router::new()
        .route("/", get(pages::home))
        .route("/health", get(health::health))
        .route("/login", get(auth::login_page).post(auth::login_post))
        .route("/setup", get(auth::setup_page).post(auth::setup_post))
        .route("/logout", post(auth::logout))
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
        .route(
            "/performances/{id}/text",
            get(performances::performance_text_page),
        )
        .route(
            "/author/performances",
            get(performances::author_performances_page),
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
        .route("/api/performances/{id}", get(performances::performance_api))
        .nest_service("/static", ServeDir::new(&config.static_dir))
        .with_state(state)
}
