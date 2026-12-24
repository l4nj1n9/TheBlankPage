use crate::events::{EventEnvelope, EventPayload};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{Mutex, broadcast};

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub hub: Arc<LiveHub>,
    pub config: crate::config::Config,
}

impl AppState {
    /// Durable rate-limit check; DB errors fail closed with HTTP 500.
    pub async fn check_rate(
        &self,
        key: &str,
        max: u32,
        window: std::time::Duration,
    ) -> Result<bool, axum::response::Response> {
        crate::rate_limit::check_rate(&self.db, key, max, window)
            .await
            .map_err(|e| {
                (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
            })
    }

    /// Rate-limit key scoped to the client IP (only when TRUST_PROXY is enabled).
    pub async fn check_rate_for(
        &self,
        headers: &axum::http::HeaderMap,
        scope: &str,
        max: u32,
        window: std::time::Duration,
    ) -> Result<bool, axum::response::Response> {
        let ip = crate::rate_limit::client_ip(headers, self.config.trust_proxy);
        self.check_rate(&format!("{scope}:{ip}"), max, window).await
    }
}

pub struct LiveHub {
    channels: Mutex<HashMap<String, Channel>>,
    author_disconnected_at: Mutex<HashMap<String, Instant>>,
}

struct Channel {
    sender: broadcast::Sender<(u64, String)>,
    started_at: Instant,
    spectators: usize,
}

impl LiveHub {
    pub fn new() -> Self {
        Self {
            channels: Mutex::new(HashMap::new()),
            author_disconnected_at: Mutex::new(HashMap::new()),
        }
    }

    async fn sender(&self, log_id: &str) -> broadcast::Sender<(u64, String)> {
        let mut channels = self.channels.lock().await;
        channels
            .entry(log_id.to_string())
            .or_insert_with(|| Channel {
                sender: broadcast::channel(256).0,
                started_at: Instant::now(),
                spectators: 0,
            })
            .sender
            .clone()
    }

    async fn started_at(&self, log_id: &str) -> Instant {
        let mut channels = self.channels.lock().await;
        channels
            .entry(log_id.to_string())
            .or_insert_with(|| Channel {
                sender: broadcast::channel(256).0,
                started_at: Instant::now(),
                spectators: 0,
            })
            .started_at
    }

    async fn join_spectator(&self, log_id: &str) -> usize {
        let mut channels = self.channels.lock().await;
        let ch = channels
            .entry(log_id.to_string())
            .or_insert_with(|| Channel {
                sender: broadcast::channel(256).0,
                started_at: Instant::now(),
                spectators: 0,
            });
        ch.spectators += 1;
        ch.spectators
    }

    async fn leave_spectator(&self, log_id: &str) -> usize {
        let mut channels = self.channels.lock().await;
        if let Some(ch) = channels.get_mut(log_id) {
            ch.spectators = ch.spectators.saturating_sub(1);
            return ch.spectators;
        }
        0
    }

    pub async fn mark_author_connected(&self, log_id: &str) {
        self.author_disconnected_at.lock().await.remove(log_id);
    }

    pub async fn mark_author_disconnected(&self, log_id: &str) {
        self.author_disconnected_at
            .lock()
            .await
            .insert(log_id.to_string(), Instant::now());
    }

    pub async fn author_disconnected_since(&self, log_id: &str) -> Option<Instant> {
        self.author_disconnected_at
            .lock()
            .await
            .get(log_id)
            .copied()
    }
}

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    #[serde(default = "default_log_id")]
    pub log_id: String,
}

fn default_log_id() -> String {
    "live".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    Hello {
        role: String,
        #[serde(default)]
        last_seq: Option<i64>,
    },
    AuthorEvent {
        #[serde(default)]
        event_id: Option<String>,
        #[serde(default)]
        client_ts_ms: Option<u64>,
        payload: EventPayload,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMsg {
    Event { event: EventEnvelope },
    Ack { seq: u64, t_ms: u64 },
    Error { message: String },
    Spectators { count: usize },
    HelloAck { last_seq: i64 },
}

/// Reject cross-site WebSocket handshakes (CSWSH) when an `Origin` header is present.
/// Non-browser clients without `Origin` are allowed.
fn origin_allowed(headers: &axum::http::HeaderMap) -> bool {
    use axum::http::header;
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let origin_authority = origin
        .split("://")
        .nth(1)
        .unwrap_or_default()
        .split('/')
        .next()
        .unwrap_or_default();
    if origin_authority.is_empty() {
        return false;
    }
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    origin_authority.eq_ignore_ascii_case(host)
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl IntoResponse {
    if !origin_allowed(&headers) {
        return (axum::http::StatusCode::FORBIDDEN, "origin not allowed").into_response();
    }
    let token = crate::auth::cookie_value(&headers);
    ws.on_upgrade(move |socket| handle_socket(socket, state, query.log_id, token))
}

async fn handle_socket(
    socket: WebSocket,
    state: AppState,
    log_id: String,
    auth_token: Option<String>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    // Wait for hello
    let Some(Ok(first)) = ws_rx.next().await else {
        return;
    };
    let hello = match parse_client_msg(first) {
        Ok(msg) => msg,
        Err(err) => {
            let _ = send_json(&mut ws_tx, &ServerMsg::Error { message: err }).await;
            return;
        }
    };

    let (role, last_seq) = match hello {
        ClientMsg::Hello { role, last_seq } => (role, last_seq),
        ClientMsg::AuthorEvent { .. } => {
            let _ = send_json(
                &mut ws_tx,
                &ServerMsg::Error {
                    message: "first message must be hello".into(),
                },
            )
            .await;
            return;
        }
    };

    match role.as_str() {
        "spectator" => {
            let authorized =
                match crate::performance_store::get_performance_by_log_id(&state.db, &log_id).await
                {
                    Ok(Some(perf)) => crate::performance_store::can_view_performance(
                        &state.db,
                        &perf,
                        auth_token.as_deref(),
                    )
                    .await
                    .unwrap_or(false),
                    // Unknown logs are not publicly joinable.
                    Ok(None) => false,
                    Err(_) => false,
                };
            if !authorized {
                let _ = send_json(
                    &mut ws_tx,
                    &ServerMsg::Error {
                        message: "unauthorized".into(),
                    },
                )
                .await;
                return;
            }
            run_spectator(ws_tx, ws_rx, state, log_id, last_seq).await
        }
        "author" => {
            let ok = match auth_token.as_deref() {
                Some(t) => matches!(
                    crate::auth::user_from_token(&state.db, t).await,
                    Ok(Some(_))
                ),
                None => false,
            } && matches!(
                crate::performance_store::get_performance_by_log_id(&state.db, &log_id).await,
                Ok(Some(p)) if p.status != crate::performance::PerformanceStatus::Trashed
            );
            if !ok {
                let _ = send_json(
                    &mut ws_tx,
                    &ServerMsg::Error {
                        message: "unauthorized".into(),
                    },
                )
                .await;
                return;
            }
            run_author(ws_tx, ws_rx, state, log_id).await
        }
        _ => {
            let _ = send_json(
                &mut ws_tx,
                &ServerMsg::Error {
                    message: "unknown role".into(),
                },
            )
            .await;
        }
    }
}

async fn run_spectator(
    mut ws_tx: futures_util::stream::SplitSink<WebSocket, Message>,
    mut ws_rx: futures_util::stream::SplitStream<WebSocket>,
    state: AppState,
    log_id: String,
    last_seq: Option<i64>,
) {
    let tx = state.hub.sender(&log_id).await;
    let mut rx = tx.subscribe();
    let count = state.hub.join_spectator(&log_id).await;
    let _ = tx.send((
        u64::MAX,
        serde_json::to_string(&ServerMsg::Spectators { count }).unwrap_or_default(),
    ));

    // Catchup from DB
    let from_seq = last_seq.unwrap_or(-1);
    let mut last_sent: i64 = from_seq;
    match crate::events::store::read_events_from(&state.db, &log_id, from_seq + 1).await {
        Ok(events) => {
            for event in events {
                last_sent = event.seq as i64;
                if send_json(&mut ws_tx, &ServerMsg::Event { event })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
        Err(err) => {
            let _ = send_json(
                &mut ws_tx,
                &ServerMsg::Error {
                    message: err.to_string(),
                },
            )
            .await;
            let count = state.hub.leave_spectator(&log_id).await;
            let _ = tx.send((
                u64::MAX,
                serde_json::to_string(&ServerMsg::Spectators { count }).unwrap_or_default(),
            ));
            return;
        }
    }

    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok((seq, json)) => {
                        if (seq as i64) <= last_sent { continue; }
                        last_sent = seq as i64;
                        if ws_tx.send(Message::Text(json.into())).await.is_err() { break; }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // Client lagged; ask it to reconnect for catchup.
                        let _ = send_json(&mut ws_tx, &ServerMsg::Error { message: "lagged; reconnect".into() }).await;
                        break;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(data))) => {
                        if ws_tx.send(Message::Pong(data)).await.is_err() { break; }
                    }
                    _ => {}
                }
            }
        }
    }

    let count = state.hub.leave_spectator(&log_id).await;
    let _ = tx.send((
        u64::MAX,
        serde_json::to_string(&ServerMsg::Spectators { count }).unwrap_or_default(),
    ));
}

async fn run_author(
    mut ws_tx: futures_util::stream::SplitSink<WebSocket, Message>,
    mut ws_rx: futures_util::stream::SplitStream<WebSocket>,
    state: AppState,
    log_id: String,
) {
    let tx = state.hub.sender(&log_id).await;
    state.hub.mark_author_connected(&log_id).await;
    let last_seq = crate::events::store::next_seq(&state.db, &log_id)
        .await
        .map(|n| n as i64 - 1)
        .unwrap_or(-1);
    let _ = send_json(&mut ws_tx, &ServerMsg::HelloAck { last_seq }).await;

    while let Some(msg) = ws_rx.next().await {
        let msg = match msg {
            Ok(Message::Close(_)) => break,
            Ok(m) => m,
            Err(_) => break,
        };
        let parsed = match parse_client_msg(msg) {
            Ok(p) => p,
            Err(err) => {
                let _ = send_json(&mut ws_tx, &ServerMsg::Error { message: err }).await;
                continue;
            }
        };
        match parsed {
            ClientMsg::AuthorEvent {
                event_id,
                client_ts_ms,
                payload,
            } => {
                match state
                    .check_rate(
                        &format!("ws:{log_id}"),
                        2000,
                        std::time::Duration::from_secs(1),
                    )
                    .await
                {
                    Ok(true) => {}
                    Ok(false) => {
                        let _ = send_json(
                            &mut ws_tx,
                            &ServerMsg::Error {
                                message: "event rate limit exceeded".into(),
                            },
                        )
                        .await;
                        break;
                    }
                    Err(_) => {
                        let _ = send_json(
                            &mut ws_tx,
                            &ServerMsg::Error {
                                message: "rate limit unavailable".into(),
                            },
                        )
                        .await;
                        break;
                    }
                }
                match append_and_broadcast(&state, &log_id, event_id, client_ts_ms, payload).await {
                    Ok((event, is_new)) => {
                        let seq = event.seq;
                        let t_ms = event.t_ms;
                        if is_new {
                            let json = match serde_json::to_string(&ServerMsg::Event { event }) {
                                Ok(j) => j,
                                Err(e) => {
                                    let _ = send_json(
                                        &mut ws_tx,
                                        &ServerMsg::Error {
                                            message: e.to_string(),
                                        },
                                    )
                                    .await;
                                    continue;
                                }
                            };
                            let _ = tx.send((seq, json));
                        }
                        let _ = send_json(&mut ws_tx, &ServerMsg::Ack { seq, t_ms }).await;
                    }
                    Err(err) => {
                        let _ = send_json(&mut ws_tx, &ServerMsg::Error { message: err }).await;
                    }
                }
            }
            ClientMsg::Hello { .. } => {
                let _ = send_json(
                    &mut ws_tx,
                    &ServerMsg::Error {
                        message: "already connected".into(),
                    },
                )
                .await;
            }
        }
    }
    state.hub.mark_author_disconnected(&log_id).await;
}

async fn append_and_broadcast(
    state: &AppState,
    log_id: &str,
    event_id: Option<String>,
    client_ts_ms: Option<u64>,
    payload: EventPayload,
) -> Result<(EventEnvelope, bool), String> {
    if let Some(perf) = crate::performance_store::get_performance_by_log_id(&state.db, log_id)
        .await
        .map_err(|e| e.to_string())?
    {
        if perf.status != crate::performance::PerformanceStatus::Active {
            return Err("performance is not active".into());
        }
        if perf.end_at_scheduled_time {
            if let (Some(start_at), Some(dur)) =
                (&perf.planned_start_at, perf.planned_duration_seconds)
            {
                if let Ok(start) = time::OffsetDateTime::parse(
                    start_at,
                    &time::format_description::well_known::Rfc3339,
                ) {
                    let end = start + time::Duration::seconds(dur);
                    if time::OffsetDateTime::now_utc() >= end {
                        return Err("performance has reached mandatory end".into());
                    }
                }
            }
        }
    }

    // Idempotent retry on reconnect: ack the originally stored event without
    // allocating a new seq or re-broadcasting to spectators.
    if let Some(id) = event_id.as_deref() {
        if let Some(existing) = crate::events::store::find_event_by_id(&state.db, log_id, id)
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok((existing, false));
        }
    }

    let started_at = state.hub.started_at(log_id).await;
    let event_id = event_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    for _ in 0..3 {
        let t_ms = started_at.elapsed().as_millis() as u64;
        let seq = crate::events::store::next_seq(&state.db, log_id)
            .await
            .map_err(|e| e.to_string())?;
        let event = EventEnvelope {
            event_id: event_id.clone(),
            schema_version: 2,
            seq,
            t_ms,
            client_ts_ms,
            kind: payload.kind(),
            payload: payload.clone(),
        };
        match crate::events::store::append_event(&state.db, log_id, &event).await {
            Ok(true) => {
                // Periodic snapshot (every 50 events) for replay/seek acceleration.
                if seq % 50 == 0 {
                    if let Ok(events) = crate::events::store::read_events(&state.db, log_id).await {
                        if let Ok(doc) = crate::events::state::replay(&events) {
                            let _ = crate::events::store::save_snapshot(
                                &state.db, log_id, seq, t_ms, &doc.text,
                            )
                            .await;
                        }
                    }
                }
                return Ok((event, true));
            }
            Ok(false) => {
                // Lost a race after the pre-check; return the stored canonical event.
                if let Some(existing) =
                    crate::events::store::find_event_by_id(&state.db, log_id, &event_id)
                        .await
                        .map_err(|e| e.to_string())?
                {
                    return Ok((existing, false));
                }
                return Ok((event, false));
            }
            Err(e) => {
                let msg = e.to_string();
                if msg.contains(
                    "UNIQUE constraint failed: event_log_events.log_id, event_log_events.seq",
                ) || msg.contains("UNIQUE constraint failed: event_log_events.seq")
                {
                    continue;
                }
                return Err(msg);
            }
        }
    }
    Err("could not allocate event sequence".into())
}

fn parse_client_msg(msg: Message) -> Result<ClientMsg, String> {
    match msg {
        Message::Text(text) => {
            if text.len() > 256 * 1024 {
                return Err("message too large".into());
            }
            serde_json::from_str(&text).map_err(|e| e.to_string())
        }
        _ => Err("expected text message".into()),
    }
}

async fn send_json(
    tx: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    msg: &ServerMsg,
) -> Result<(), ()> {
    let json = serde_json::to_string(msg).map_err(|_| ())?;
    tx.send(Message::Text(json.into())).await.map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_check_allows_same_origin_and_rejects_cross_origin() {
        use axum::http::HeaderMap;
        let mut h = HeaderMap::new();
        h.insert("host", "example.com:3000".parse().unwrap());
        assert!(origin_allowed(&h));
        h.insert("origin", "https://example.com:3000".parse().unwrap());
        assert!(origin_allowed(&h));
        h.insert("origin", "https://evil.example".parse().unwrap());
        assert!(!origin_allowed(&h));
        h.insert("origin", "null".parse().unwrap());
        assert!(!origin_allowed(&h));
    }
}
