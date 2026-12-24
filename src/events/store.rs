use super::model::{EventEnvelope, EventKind, EventPayload};
use sqlx::{Row, SqlitePool};

#[derive(Debug)]
pub enum StoreError {
    Db(sqlx::Error),
    Json(serde_json::Error),
    InvalidKind(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Db(e) => write!(f, "db error: {e}"),
            Self::Json(e) => write!(f, "json error: {e}"),
            Self::InvalidKind(k) => write!(f, "invalid event kind in db: {k}"),
        }
    }
}

impl std::error::Error for StoreError {}
impl From<sqlx::Error> for StoreError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}
impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

pub async fn append_event(
    pool: &SqlitePool,
    log_id: &str,
    event: &EventEnvelope,
) -> Result<bool, StoreError> {
    let payload = serde_json::to_string(&event.payload)?;
    // Idempotent on (log_id, event_id): duplicates are ignored.
    let res = sqlx::query(
        "INSERT INTO event_log_events (log_id, seq, event_id, schema_version, server_ts_ms, client_ts_ms, kind, payload)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(log_id, event_id) DO NOTHING"
    )
    .bind(log_id)
    .bind(event.seq as i64)
    .bind(&event.event_id)
    .bind(event.schema_version as i64)
    .bind(event.t_ms as i64)
    .bind(event.client_ts_ms.map(|v| v as i64))
    .bind(event.kind.as_str())
    .bind(payload)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() > 0)
}

/// Find an already-stored event by its client-supplied id (idempotent retry lookup).
pub async fn find_event_by_id(
    pool: &SqlitePool,
    log_id: &str,
    event_id: &str,
) -> Result<Option<EventEnvelope>, StoreError> {
    let row = sqlx::query(
        "SELECT seq, event_id, schema_version, server_ts_ms, client_ts_ms, kind, payload FROM event_log_events WHERE log_id = ?1 AND event_id = ?2"
    )
    .bind(log_id)
    .bind(event_id)
    .fetch_optional(pool)
    .await?;
    row.map(row_to_event).transpose()
}

pub async fn read_events(
    pool: &SqlitePool,
    log_id: &str,
) -> Result<Vec<EventEnvelope>, StoreError> {
    let rows = sqlx::query(
        "SELECT seq, event_id, schema_version, server_ts_ms, client_ts_ms, kind, payload FROM event_log_events WHERE log_id = ?1 ORDER BY seq ASC"
    )
    .bind(log_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_event).collect()
}

pub async fn read_events_from(
    pool: &SqlitePool,
    log_id: &str,
    from_seq: i64,
) -> Result<Vec<EventEnvelope>, StoreError> {
    let rows = sqlx::query(
        "SELECT seq, event_id, schema_version, server_ts_ms, client_ts_ms, kind, payload FROM event_log_events WHERE log_id = ?1 AND seq >= ?2 ORDER BY seq ASC"
    )
    .bind(log_id)
    .bind(from_seq)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_event).collect()
}

pub async fn next_seq(pool: &SqlitePool, log_id: &str) -> Result<u64, StoreError> {
    let row = sqlx::query(
        "SELECT COALESCE(MAX(seq), -1) as max_seq FROM event_log_events WHERE log_id = ?1",
    )
    .bind(log_id)
    .fetch_one(pool)
    .await?;
    let max_seq: i64 = row.get("max_seq");
    Ok((max_seq + 1) as u64)
}

fn row_to_event(row: sqlx::sqlite::SqliteRow) -> Result<EventEnvelope, StoreError> {
    let kind_str: String = row.get("kind");
    let kind = parse_kind(&kind_str).ok_or_else(|| StoreError::InvalidKind(kind_str.clone()))?;
    let payload_str: String = row.get("payload");
    let payload: EventPayload = serde_json::from_str(&payload_str)?;
    let client_ts_ms: Option<i64> = row.get("client_ts_ms");
    let schema_version: i64 = row.get("schema_version");
    Ok(EventEnvelope {
        event_id: row.get("event_id"),
        schema_version: schema_version as u32,
        seq: row.get::<i64, _>("seq") as u64,
        t_ms: row.get::<i64, _>("server_ts_ms") as u64,
        client_ts_ms: client_ts_ms.map(|v| v as u64),
        kind,
        payload,
    })
}

fn parse_kind(s: &str) -> Option<EventKind> {
    match s {
        "text_insert" => Some(EventKind::TextInsert),
        "text_delete" => Some(EventKind::TextDelete),
        "text_replace" => Some(EventKind::TextReplace),
        "text_paste" => Some(EventKind::TextPaste),
        "cursor_move" => Some(EventKind::CursorMove),
        "selection_set" => Some(EventKind::SelectionSet),
        "selection_clear" => Some(EventKind::SelectionClear),
        "history_undo" => Some(EventKind::HistoryUndo),
        "history_redo" => Some(EventKind::HistoryRedo),
        "editor_start" => Some(EventKind::EditorStart),
        "editor_end" => Some(EventKind::EditorEnd),
        _ => None,
    }
}

pub async fn save_snapshot(
    pool: &SqlitePool,
    log_id: &str,
    seq: u64,
    server_ts_ms: u64,
    document_text: &str,
) -> Result<(), StoreError> {
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO performance_snapshots (id, log_id, seq, schema_version, server_ts_ms, document_text)
         VALUES (?1, ?2, ?3, 2, ?4, ?5)
         ON CONFLICT(log_id, seq) DO UPDATE SET document_text=excluded.document_text, server_ts_ms=excluded.server_ts_ms"
    )
    .bind(id).bind(log_id).bind(seq as i64).bind(server_ts_ms as i64).bind(document_text)
    .execute(pool).await?;
    Ok(())
}

pub async fn latest_snapshot(
    pool: &SqlitePool,
    log_id: &str,
) -> Result<Option<(u64, String)>, StoreError> {
    let row = sqlx::query("SELECT seq, document_text FROM performance_snapshots WHERE log_id=?1 ORDER BY seq DESC LIMIT 1")
        .bind(log_id).fetch_optional(pool).await?;
    Ok(row.map(|r| {
        (
            r.get::<i64, _>("seq") as u64,
            r.get::<String, _>("document_text"),
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::model::{EventEnvelope, EventKind, EventPayload};
    use sqlx::SqlitePool;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn append_is_idempotent_by_event_id() {
        let pool = test_pool().await;
        let e = EventEnvelope {
            event_id: "e1".into(),
            schema_version: 2,
            seq: 0,
            t_ms: 0,
            client_ts_ms: None,
            kind: EventKind::EditorStart,
            payload: EventPayload::EditorStart,
        };
        append_event(&pool, "log1", &e).await.unwrap();
        append_event(&pool, "log1", &e).await.unwrap(); // duplicate
        let events = read_events(&pool, "log1").await.unwrap();
        assert_eq!(events.len(), 1);
    }
}
