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
    /// Per-log mutex serialising event validation + persistence so concurrent
    /// author sockets can never allocate colliding seqs or reorder past validation.
    append_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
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
            append_locks: Mutex::new(HashMap::new()),
        }
    }

    pub async fn append_lock(&self, log_id: &str) -> Arc<Mutex<()>> {
        self.append_locks
            .lock()
            .await
            .entry(log_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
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

    /// Currently connected live spectators on a log channel (0 when none).
    pub async fn spectator_count(&self, log_id: &str) -> usize {
        let channels = self.channels.lock().await;
        channels.get(log_id).map(|c| c.spectators).unwrap_or(0)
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
        client_seq: Option<u64>,
        #[serde(default)]
        client_ts_ms: Option<u64>,
        payload: EventPayload,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMsg {
    Event {
        event: EventEnvelope,
    },
    Ack {
        seq: u64,
        t_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_seq: Option<u64>,
    },
    Error {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        event_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_seq: Option<u64>,
    },
    Spectators {
        count: usize,
    },
    HelloAck {
        last_seq: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        last_client_seq: Option<u64>,
    },
}

fn plain_error(message: impl Into<String>) -> ServerMsg {
    ServerMsg::Error {
        message: message.into(),
        event_id: None,
        client_seq: None,
    }
}

/// Reject cross-site WebSocket handshakes (CSWSH) when an `Origin` header is present.
/// Non-browser clients without `Origin` are allowed.
fn origin_allowed(headers: &axum::http::HeaderMap) -> bool {
    crate::auth::origin_matches_host(headers)
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    if !origin_allowed(&headers) {
        return (axum::http::StatusCode::FORBIDDEN, "origin not allowed").into_response();
    }
    let token = crate::auth::cookie_value(&headers);
    let existing_visitor = crate::perf_metrics::visitor_token_from_headers(&headers);
    let visitor_token = existing_visitor
        .clone()
        .unwrap_or_else(crate::perf_metrics::generate_visitor_token);
    let cookie_value =
        crate::perf_metrics::visitor_cookie(&visitor_token, state.config.cookie_secure);
    let mut resp: axum::response::Response = ws
        .on_upgrade(move |socket| handle_socket(socket, state, query.log_id, token, visitor_token));
    if existing_visitor.is_none() {
        if let Ok(val) = axum::http::HeaderValue::from_str(&cookie_value) {
            resp.headers_mut()
                .append(axum::http::header::SET_COOKIE, val);
        }
    }
    resp
}

async fn handle_socket(
    socket: WebSocket,
    state: AppState,
    log_id: String,
    auth_token: Option<String>,
    visitor_token: String,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    // Wait for hello
    let Some(Ok(first)) = ws_rx.next().await else {
        return;
    };
    let hello = match parse_client_msg(first) {
        Ok(msg) => msg,
        Err(err) => {
            let _ = send_json(&mut ws_tx, &plain_error(err)).await;
            return;
        }
    };

    let (role, last_seq) = match hello {
        ClientMsg::Hello { role, last_seq } => (role, last_seq),
        ClientMsg::AuthorEvent { .. } => {
            let _ = send_json(&mut ws_tx, &plain_error("first message must be hello")).await;
            return;
        }
    };

    match role.as_str() {
        "spectator" => {
            let perf = crate::performance_store::get_performance_by_log_id(&state.db, &log_id)
                .await
                .ok()
                .flatten();
            let authorized = match perf.as_ref() {
                Some(perf) => crate::performance_store::can_view_performance_replay(
                    &state.db,
                    perf,
                    auth_token.as_deref(),
                )
                .await
                .unwrap_or(false),
                // Unknown logs are not publicly joinable.
                None => false,
            };
            if !authorized {
                let _ = send_json(&mut ws_tx, &plain_error("unauthorized")).await;
                return;
            }
            // Anonymous unique-spectator accounting (best-effort, never blocks watching).
            // Author sessions are not counted as public spectators/readers.
            if let Some(p) = perf.as_ref() {
                let is_author = match auth_token.as_deref() {
                    Some(t) => crate::auth::user_from_token(&state.db, t)
                        .await
                        .ok()
                        .flatten()
                        .is_some(),
                    None => false,
                };
                let kind = match p.status {
                    crate::performance::PerformanceStatus::Active => {
                        Some(crate::perf_metrics::KIND_LIVE)
                    }
                    crate::performance::PerformanceStatus::Completed => {
                        Some(crate::perf_metrics::KIND_REPLAY)
                    }
                    _ => None,
                };
                if !is_author {
                    if let Some(kind) = kind {
                        if let Err(err) = crate::perf_metrics::record_visit(
                            &state.db,
                            &p.id,
                            &visitor_token,
                            kind,
                        )
                        .await
                        {
                            tracing::debug!(%err, "spectator visit record failed");
                        }
                    }
                }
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
                let _ = send_json(&mut ws_tx, &plain_error("unauthorized")).await;
                return;
            }
            run_author(ws_tx, ws_rx, state, log_id).await
        }
        _ => {
            let _ = send_json(&mut ws_tx, &plain_error("unknown role")).await;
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
            let _ = send_json(&mut ws_tx, &plain_error(err.to_string())).await;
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
                        // u64::MAX is the out-of-band spectator-count channel tag, never an event seq.
                        if seq == u64::MAX {
                            if ws_tx.send(Message::Text(json.into())).await.is_err() { break; }
                            continue;
                        }
                        let s = seq as i64;
                        if s <= last_sent { continue; }
                        if s > last_sent + 1 {
                            // Gap: an event was persisted without broadcast (or we lagged).
                            // Catch up contiguously from durable storage before advancing.
                            match crate::events::store::read_events_from(&state.db, &log_id, last_sent + 1).await {
                                Ok(events) => {
                                    for event in events {
                                        if (event.seq as i64) > s { break; }
                                        last_sent = event.seq as i64;
                                        if send_json(&mut ws_tx, &ServerMsg::Event { event }).await.is_err() {
                                            break;
                                        }
                                    }
                                    if last_sent < s {
                                        let _ = send_json(&mut ws_tx, &plain_error("catchup gap; reconnect")).await;
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                            continue;
                        }
                        last_sent = s;
                        if ws_tx.send(Message::Text(json.into())).await.is_err() { break; }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        // Catch up missed broadcasts from durable storage without forcing reconnect.
                        match crate::events::store::read_events_from(&state.db, &log_id, last_sent + 1).await {
                            Ok(events) => {
                                for event in events {
                                    last_sent = event.seq as i64;
                                    if send_json(&mut ws_tx, &ServerMsg::Event { event }).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            Err(_) => break,
                        }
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
    let last_seq = crate::events::store::next_seq(&state.db, &log_id)
        .await
        .map(|n| n as i64 - 1)
        .unwrap_or(-1);
    let last_client_seq = crate::events::store::max_client_seq(&state.db, &log_id)
        .await
        .unwrap_or(None);
    let _ = send_json(
        &mut ws_tx,
        &ServerMsg::HelloAck {
            last_seq,
            last_client_seq,
        },
    )
    .await;

    while let Some(msg) = ws_rx.next().await {
        let msg = match msg {
            Ok(Message::Close(_)) => break,
            Ok(Message::Ping(data)) => {
                if ws_tx.send(Message::Pong(data)).await.is_err() {
                    break;
                }
                continue;
            }
            Ok(m) => m,
            Err(_) => break,
        };
        let parsed = match parse_client_msg(msg) {
            Ok(p) => p,
            Err(err) => {
                let _ = send_json(&mut ws_tx, &plain_error(err)).await;
                continue;
            }
        };
        match parsed {
            ClientMsg::AuthorEvent {
                event_id,
                client_seq,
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
                                event_id: event_id.clone(),
                                client_seq,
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
                                event_id: event_id.clone(),
                                client_seq,
                            },
                        )
                        .await;
                        break;
                    }
                }
                match append_and_broadcast(
                    &state,
                    &log_id,
                    event_id.clone(),
                    client_seq,
                    client_ts_ms,
                    payload,
                )
                .await
                {
                    Ok((event, is_new)) => {
                        let seq = event.seq;
                        let t_ms = event.t_ms;
                        let ack_client_seq = event.client_seq.or(client_seq);
                        if is_new {
                            match serde_json::to_string(&ServerMsg::Event { event }) {
                                Ok(json) => {
                                    let _ = tx.send((seq, json));
                                }
                                Err(e) => {
                                    let _ = send_json(
                                        &mut ws_tx,
                                        &ServerMsg::Error {
                                            message: e.to_string(),
                                            event_id,
                                            client_seq,
                                        },
                                    )
                                    .await;
                                    continue;
                                }
                            }
                        }
                        if send_json(
                            &mut ws_tx,
                            &ServerMsg::Ack {
                                seq,
                                t_ms,
                                client_seq: ack_client_seq,
                            },
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    Err(err) => {
                        let _ = send_json(
                            &mut ws_tx,
                            &ServerMsg::Error {
                                message: err,
                                event_id,
                                client_seq,
                            },
                        )
                        .await;
                    }
                }
            }
            ClientMsg::Hello { .. } => {
                let _ = send_json(&mut ws_tx, &plain_error("already connected")).await;
            }
        }
    }
    // Note: author socket close intentionally does NOT end or pause the performance (v1 §13).
}

async fn append_and_broadcast(
    state: &AppState,
    log_id: &str,
    event_id: Option<String>,
    client_seq: Option<u64>,
    client_ts_ms: Option<u64>,
    payload: EventPayload,
) -> Result<(EventEnvelope, bool), String> {
    // Serialise validate+persist per log so ordering, gap checks and state checks are atomic.
    let lock = state.hub.append_lock(log_id).await;
    let _guard = lock.lock().await;

    if let Some(id) = event_id.as_deref() {
        if id.trim().is_empty() || id.len() > 128 {
            return Err("invalid event_id".into());
        }
    }
    if matches!(payload, EventPayload::EditorEnd) {
        return Err("end the performance with the End action (server emits editor_end)".into());
    }
    crate::events::format::validate_payload(&payload)
        .map_err(|e| format!("invalid payload: {e}"))?;

    let perf = crate::performance_store::get_performance_by_log_id(&state.db, log_id)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(perf) = &perf {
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
    // allocating a new seq, re-validating client_seq, or re-broadcasting.
    if let Some(id) = event_id.as_deref() {
        if let Some(existing) = crate::events::store::find_event_by_id(&state.db, log_id, id)
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok((existing, false));
        }
    }

    let next = crate::events::store::next_seq(&state.db, log_id)
        .await
        .map_err(|e| e.to_string())?;
    if matches!(payload, EventPayload::EditorStart) && next != 0 {
        return Err("editor_start is already recorded for this log".into());
    }

    // Client-originated monotonic sequence validation (v1 §12, AUTHORING §6):
    // detect duplicate/new-id replays and sequence gaps before persisting.
    if let Some(cs) = client_seq {
        if let Some(last_cs) = crate::events::store::max_client_seq(&state.db, log_id)
            .await
            .map_err(|e| e.to_string())?
        {
            if cs <= last_cs {
                return Err(format!(
                    "duplicate or out-of-order client_seq {cs} (last accepted {last_cs})"
                ));
            }
            if cs > last_cs + 1 {
                return Err(format!(
                    "client_seq gap: expected {}, got {cs}",
                    last_cs + 1
                ));
            }
        }
    }

    // Validate event against current document state (UTF-16 bounds & surrogate boundaries)
    // before durable persistence, so invalid input can never enter the immutable log.
    let doc = load_document_state(&state.db, log_id).await?;
    let mut seq = next;
    let raw_t_ms = match perf.as_ref().and_then(|p| {
        crate::performance_store::elapsed_ms_since_start(p.actual_started_at.as_deref())
    }) {
        Some(v) => v,
        None => state.hub.started_at(log_id).await.elapsed().as_millis() as u64,
    };
    let last_t_ms = crate::events::store::max_t_ms(&state.db, log_id)
        .await
        .map_err(|e| e.to_string())?;
    let t_ms = raw_t_ms.max(last_t_ms);
    let event_id = event_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());

    for attempt in 0..3 {
        let mut event = EventEnvelope {
            event_id: event_id.clone(),
            schema_version: 2,
            seq,
            t_ms,
            client_ts_ms,
            client_seq,
            kind: payload.kind(),
            payload: payload.clone(),
        };
        let mut next_doc = doc.clone();
        next_doc
            .apply(&event)
            .map_err(|e| format!("invalid event for current document state: {e}"))?;
        match crate::events::store::append_event(&state.db, log_id, &event).await {
            Ok(true) => {
                if seq % 50 == 0 {
                    let _ = crate::events::store::save_snapshot_with_state(
                        &state.db,
                        log_id,
                        seq,
                        t_ms,
                        &next_doc.text,
                        Some(next_doc.cursor),
                        next_doc.selection,
                    )
                    .await;
                }
                return Ok((event, true));
            }
            Ok(false) => {
                // Lost a race on event_id: return the stored canonical event without rebroadcasting.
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
                if msg.contains("event_log_events.seq") && attempt < 2 {
                    seq = crate::events::store::next_seq(&state.db, log_id)
                        .await
                        .map_err(|e| e.to_string())?;
                    event.seq = seq;
                    continue;
                }
                return Err(msg);
            }
        }
    }
    Err("could not allocate event sequence".into())
}

/// Reconstruct current document state from latest snapshot plus subsequent events.
pub(crate) async fn load_document_state(
    pool: &SqlitePool,
    log_id: &str,
) -> Result<crate::events::state::DocumentState, String> {
    let mut doc = crate::events::state::DocumentState::new();
    match crate::events::store::latest_snapshot_with_state(pool, log_id)
        .await
        .map_err(|e| e.to_string())?
    {
        Some((snap_seq, text, cursor, selection)) => {
            doc.text = text;
            if let Some(c) = cursor {
                doc.cursor = c;
            }
            doc.selection = selection;
            let evs = crate::events::store::read_events_from(pool, log_id, snap_seq as i64 + 1)
                .await
                .map_err(|e| e.to_string())?;
            doc = match crate::events::state::replay_from(doc.clone(), &evs, Some(snap_seq + 1)) {
                Ok(replayed) => replayed,
                Err(_) => crate::events::state::replay_from_best_effort(doc, &evs),
            };
        }
        None => {
            let evs = crate::events::store::read_events(pool, log_id)
                .await
                .map_err(|e| e.to_string())?;
            doc = match crate::events::state::replay(&evs) {
                Ok(replayed) => replayed,
                Err(_) => crate::events::state::replay_best_effort(&evs),
            };
        }
    }
    Ok(doc)
}

/// Broadcast an already-persisted event to connected spectators (used for lifecycle
/// markers written outside the WS author loop, e.g. HTTP Start/End and 5s tick).
pub async fn broadcast_persisted_event(hub: &LiveHub, log_id: &str, event: &EventEnvelope) {
    if let Ok(json) = serde_json::to_string(&ServerMsg::Event {
        event: event.clone(),
    }) {
        let tx = hub.sender(log_id).await;
        let _ = tx.send((event.seq, json));
    }
}

/// Load and broadcast the latest lifecycle marker of `kind` (`editor_start` looks at
/// the head of the log, `editor_end` at the tail) if present.
pub async fn broadcast_latest_lifecycle_event(
    pool: &SqlitePool,
    hub: &LiveHub,
    log_id: &str,
    kind: crate::events::EventKind,
) {
    let Ok(next) = crate::events::store::next_seq(pool, log_id).await else {
        return;
    };
    if next == 0 {
        return;
    }
    let from = if kind == crate::events::EventKind::EditorStart {
        0
    } else {
        next.saturating_sub(1) as i64
    };
    if let Ok(events) = crate::events::store::read_events_from(pool, log_id, from).await {
        if let Some(ev) = events.into_iter().find(|e| e.kind == kind) {
            broadcast_persisted_event(hub, log_id, &ev).await;
        }
    }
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
