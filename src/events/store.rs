use crate::events::model::{EventEnvelope, EventKind, EventPayload};
use crate::events::state::{DocumentState, StateError, replay};
use sqlx::SqlitePool;
use std::fmt;

#[derive(Debug)]
pub enum StoreError {
    Db(sqlx::Error),
    Json(serde_json::Error),
    State(StateError),
    InvalidSequence { expected: u64, got: u64 },
    InvalidData(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Db(e) => write!(f, "database error: {e}"),
            Self::Json(e) => write!(f, "json error: {e}"),
            Self::State(e) => write!(f, "state error: {e}"),
            Self::InvalidSequence { expected, got } => {
                write!(f, "invalid sequence: expected {expected}, got {got}")
            }
            Self::InvalidData(msg) => write!(f, "invalid data: {msg}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Db(e) => Some(e),
            Self::Json(e) => Some(e),
            Self::State(e) => Some(e),
            Self::InvalidSequence { .. } | Self::InvalidData(_) => None,
        }
    }
}

impl From<sqlx::Error> for StoreError {
    fn from(value: sqlx::Error) -> Self {
        Self::Db(value)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl From<StateError> for StoreError {
    fn from(value: StateError) -> Self {
        Self::State(value)
    }
}

pub async fn append_event(
    pool: &SqlitePool,
    log_id: &str,
    event: &EventEnvelope,
) -> Result<(), StoreError> {
    let expected = next_seq(pool, log_id).await?;
    if event.seq != expected {
        return Err(StoreError::InvalidSequence {
            expected,
            got: event.seq,
        });
    }
    let kind = kind_str(&event.kind);
    let payload = serde_json::to_string(&event.payload)?;
    sqlx::query(
        "INSERT INTO event_log_events (log_id, seq, t_ms, kind, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .bind(log_id)
    .bind(event.seq as i64)
    .bind(event.t_ms as i64)
    .bind(kind)
    .bind(payload)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn read_events(
    pool: &SqlitePool,
    log_id: &str,
) -> Result<Vec<EventEnvelope>, StoreError> {
    read_events_from(pool, log_id, 0).await
}

pub async fn read_events_from(
    pool: &SqlitePool,
    log_id: &str,
    from_seq: i64,
) -> Result<Vec<EventEnvelope>, StoreError> {
    let rows = sqlx::query_as::<_, (i64, i64, String, String)>(
        "SELECT seq, t_ms, kind, payload FROM event_log_events WHERE log_id = ?1 AND seq >= ?2 ORDER BY seq ASC",
    )
    .bind(log_id)
    .bind(from_seq)
    .fetch_all(pool)
    .await?;

    let mut events = Vec::with_capacity(rows.len());
    for (seq, t_ms, kind, payload) in rows {
        let kind = parse_kind(&kind)
            .ok_or_else(|| StoreError::InvalidData(format!("unknown kind: {kind}")))?;
        let payload: EventPayload = serde_json::from_str(&payload)?;
        let event = EventEnvelope {
            seq: seq as u64,
            t_ms: t_ms as u64,
            kind,
            payload,
        };
        // Defensive: ensure payload kind matches stored kind.
        if event.payload.kind() != event.kind {
            return Err(StoreError::InvalidData("payload kind mismatch".to_string()));
        }
        events.push(event);
    }
    Ok(events)
}

pub async fn load_state(pool: &SqlitePool, log_id: &str) -> Result<DocumentState, StoreError> {
    let events = read_events(pool, log_id).await?;
    Ok(replay(&events)?)
}

pub async fn next_seq(pool: &SqlitePool, log_id: &str) -> Result<u64, StoreError> {
    let row = sqlx::query_as::<_, (Option<i64>,)>(
        "SELECT MAX(seq) FROM event_log_events WHERE log_id = ?1",
    )
    .bind(log_id)
    .fetch_one(pool)
    .await?;
    Ok(match row.0 {
        Some(max) => (max as u64) + 1,
        None => 0,
    })
}

fn kind_str(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::TextInsert => "text_insert",
        EventKind::TextDelete => "text_delete",
        EventKind::TextReplace => "text_replace",
        EventKind::CursorMove => "cursor_move",
        EventKind::SelectionSet => "selection_set",
        EventKind::SessionStart => "session_start",
        EventKind::SessionEnd => "session_end",
    }
}

fn parse_kind(s: &str) -> Option<EventKind> {
    match s {
        "text_insert" => Some(EventKind::TextInsert),
        "text_delete" => Some(EventKind::TextDelete),
        "text_replace" => Some(EventKind::TextReplace),
        "cursor_move" => Some(EventKind::CursorMove),
        "selection_set" => Some(EventKind::SelectionSet),
        "session_start" => Some(EventKind::SessionStart),
        "session_end" => Some(EventKind::SessionEnd),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::events::model::EventPayload;

    async fn test_pool() -> SqlitePool {
        let pool = db::connect("sqlite::memory:").await.unwrap();
        db::migrate(&pool).await.unwrap();
        pool
    }

    fn env(seq: u64, t_ms: u64, payload: EventPayload) -> EventEnvelope {
        EventEnvelope {
            seq,
            t_ms,
            kind: payload.kind(),
            payload,
        }
    }

    #[tokio::test]
    async fn append_read_and_reconstruct() {
        let pool = test_pool().await;
        let log_id = "log-1";

        let events = vec![
            env(0, 0, EventPayload::SessionStart {}),
            env(
                1,
                10,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "Hi".into(),
                },
            ),
            env(
                2,
                20,
                EventPayload::TextInsert {
                    pos: 2,
                    text: " there".into(),
                },
            ),
            env(3, 30, EventPayload::SessionEnd {}),
        ];

        for e in &events {
            append_event(&pool, log_id, e).await.unwrap();
        }

        let loaded = read_events(&pool, log_id).await.unwrap();
        assert_eq!(loaded, events);

        let state = load_state(&pool, log_id).await.unwrap();
        assert_eq!(state.text, "Hi there");
    }

    #[tokio::test]
    async fn rejects_out_of_order_append() {
        let pool = test_pool().await;
        let log_id = "log-2";
        let err = append_event(&pool, log_id, &env(1, 0, EventPayload::SessionStart {}))
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            StoreError::InvalidSequence {
                expected: 0,
                got: 1
            }
        ));
    }
}
