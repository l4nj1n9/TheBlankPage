use std::net::SocketAddr;
use std::sync::Arc;
use the_blank_page::config::Config;
use the_blank_page::live::{AppState, LiveHub};
use the_blank_page::{db, routes};
use tokio::net::TcpListener;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("the_blank_page=debug,tower_http=debug")),
        )
        .init();

    let config = Config::from_env();

    if let Some(parent) = sqlite_parent_dir(&config.database_url) {
        if let Err(err) = std::fs::create_dir_all(&parent) {
            tracing::error!(%err, ?parent, "failed to create database directory");
            std::process::exit(1);
        }
    }

    let pool = match db::connect(&config.database_url).await {
        Ok(pool) => pool,
        Err(err) => {
            tracing::error!(%err, "failed to connect to database");
            std::process::exit(1);
        }
    };

    if let Err(err) = db::migrate(&pool).await {
        tracing::error!(%err, "failed to run database migrations");
        std::process::exit(1);
    }

    let state = AppState {
        db: pool.clone(),
        hub: Arc::new(LiveHub::new()),
        config: config.clone(),
    };

    let tick_pool = pool.clone();
    let tick_hub = state.hub.clone();
    let grace = config.unbounded_disconnect_grace_seconds;
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            let _ = the_blank_page::sessions_store::promote_scheduled_to_waiting(&tick_pool).await;
            match the_blank_page::sessions_store::complete_expired_sessions(&tick_pool).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(count = n, "auto-completed expired sessions"),
                Err(err) => tracing::error!(%err, "session expiry tick failed"),
            }

            // For unbounded live sessions, auto-complete after disconnect grace.
            if let Ok(live) = the_blank_page::sessions_store::list_live_sessions(&tick_pool).await {
                for session in live {
                    if session.end_at.is_some() {
                        continue; // bounded: wait for planned end
                    }
                    if let Some(disconnected_at) =
                        tick_hub.author_disconnected_since(&session.log_id).await
                    {
                        if disconnected_at.elapsed() >= std::time::Duration::from_secs(grace) {
                            match the_blank_page::sessions_store::end_session(
                                &tick_pool,
                                &session.id,
                            )
                            .await
                            {
                                Ok(_) => {
                                    tracing::info!(session_id = %session.id, "auto-completed unbounded session after disconnect grace")
                                }
                                Err(err) => {
                                    tracing::error!(%err, session_id = %session.id, "failed to auto-complete unbounded session")
                                }
                            }
                        }
                    }
                }
            }
        }
    });

    let app = routes::router(&config, state).layer(TraceLayer::new_for_http());

    let addr: SocketAddr = config.socket_addr();
    let listener = match TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(err) => {
            tracing::error!(%err, %addr, "failed to bind");
            std::process::exit(1);
        }
    };

    tracing::info!(%addr, "listening");

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        tracing::error!(%err, "server error");
        std::process::exit(1);
    }
}

fn sqlite_parent_dir(database_url: &str) -> Option<std::path::PathBuf> {
    let path = database_url.strip_prefix("sqlite:")?;
    if path == ":memory:" || path.starts_with(":memory:") || path.starts_with("file::memory:") {
        return None;
    }
    let path = path.trim_start_matches("//");
    let path = std::path::Path::new(path);
    let parent = path.parent()?;
    if parent.as_os_str().is_empty() {
        None
    } else {
        Some(parent.to_path_buf())
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    tracing::info!("shutdown signal received");
}
