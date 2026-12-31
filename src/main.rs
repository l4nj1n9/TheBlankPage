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
    let tick_config = config.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        // Run trash retention maintenance at startup and roughly once per hour (v1 §9.3).
        let mut last_retention_purge = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(3600))
            .unwrap_or_else(std::time::Instant::now);
        loop {
            interval.tick().await;
            if last_retention_purge.elapsed() >= std::time::Duration::from_secs(3600) {
                last_retention_purge = std::time::Instant::now();
                match the_blank_page::performance_store::purge_expired_trashed_performances(
                    &tick_pool,
                )
                .await
                {
                    Ok(purged) if !purged.is_empty() => {
                        tracing::info!(count = purged.len(), "purged expired trashed performances");
                    }
                    Ok(_) => {}
                    Err(err) => tracing::error!(%err, "trash retention purge failed"),
                }
                // 12-month retention on pseudonymous visitor visit rows (v1 §18).
                match the_blank_page::perf_metrics::purge_expired_visits(&tick_pool).await {
                    Ok(n) if n > 0 => {
                        tracing::info!(count = n, "purged expired visitor visit records");
                    }
                    Ok(_) => {}
                    Err(err) => tracing::error!(%err, "visitor visit retention purge failed"),
                }
            }
            if let Err(err) =
                the_blank_page::rate_limit::prune(&tick_pool, std::time::Duration::from_secs(3600))
                    .await
            {
                tracing::error!(%err, "rate limit prune failed");
            }
            if let Err(err) = the_blank_page::auth::prune_sessions(&tick_pool).await {
                tracing::error!(%err, "session prune failed");
            }

            match the_blank_page::mail::run_mail_queue(&tick_pool).await {
                Ok((sent, failed)) if sent + failed > 0 => {
                    tracing::info!(sent, failed_attempts = failed, "mail queue processed");
                }
                Ok(_) => {}
                Err(err) => tracing::error!(%err, "mail queue tick failed"),
            }

            // Spec v1 §8.2: server-side `start_at_time` auto-start runs independently of
            // any browser popup or open window; failures alert only the author.
            match the_blank_page::performance_store::start_due_scheduled_performances(&tick_pool)
                .await
            {
                Ok(report) => {
                    for perf in report.started {
                        tracing::info!(performance_id = %perf.id, "auto-started scheduled performance (start_at_time)");
                        the_blank_page::live::broadcast_latest_lifecycle_event(
                            &tick_pool,
                            &tick_hub,
                            &perf.log_id,
                            the_blank_page::events::EventKind::EditorStart,
                        )
                        .await;
                        the_blank_page::routes::performances::notify_live_start_background(
                            &tick_pool,
                            &tick_config,
                            &perf,
                        )
                        .await;
                    }
                    for failure in report.failed {
                        tracing::warn!(performance_id = %failure.id, reason = %failure.reason, "scheduled auto-start failed");
                        the_blank_page::routes::performances::notify_author_auto_start_failure(
                            &tick_pool,
                            &tick_config,
                            &failure.id,
                            &failure.title,
                            &failure.reason,
                            false,
                        )
                        .await;
                    }
                }
                Err(err) => tracing::error!(%err, "scheduled auto-start tick failed"),
            }

            // Mandatory end at scheduled end time only (v1 §10, §13).
            // An author disconnect NEVER ends a performance: the session continues
            // on the server and the author may reconnect from the dashboard.
            match the_blank_page::performance_store::complete_expired_performances(&tick_pool).await
            {
                Ok(ended) => {
                    for perf in &ended {
                        tracing::info!(performance_id = %perf.id, "auto-completed performance at mandatory end");
                        the_blank_page::live::broadcast_latest_lifecycle_event(
                            &tick_pool,
                            &tick_hub,
                            &perf.log_id,
                            the_blank_page::events::EventKind::EditorEnd,
                        )
                        .await;
                    }
                }
                Err(err) => tracing::error!(%err, "performance expiry tick failed"),
            }
        }
    });

    // v1 §8.3: ~1s live performance sampling (words, SEC chars, concurrent/unique
    // spectators) while at least one performance is active. Skips idle ticks.
    let sample_pool = pool.clone();
    let sample_hub = state.hub.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            if let Err(err) =
                the_blank_page::perf_metrics::sample_active_performances(&sample_pool, &sample_hub)
                    .await
            {
                tracing::debug!(%err, "performance sample tick failed");
            }
        }
    });

    let app = routes::router(&config, state).layer(TraceLayer::new_for_http());

    let addr = SocketAddr::from((
        config.host.parse::<std::net::IpAddr>().unwrap(),
        config.port,
    ));
    let listener = match TcpListener::bind(addr).await {
        Ok(listener) => listener,
        Err(err) => {
            tracing::error!(%err, %addr, "failed to bind listener");
            std::process::exit(1);
        }
    };

    tracing::info!("listening on http://{addr}");

    if let Err(err) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
    {
        tracing::error!(%err, "server error");
    }
}

fn sqlite_parent_dir(url: &str) -> Option<std::path::PathBuf> {
    let path = url.strip_prefix("sqlite:")?;
    let path = path.split('?').next().unwrap_or(path);
    if path == ":memory:" || path.is_empty() {
        return None;
    }
    std::path::Path::new(path).parent().map(|p| p.to_path_buf())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
}
