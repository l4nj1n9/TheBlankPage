//! Deterministic replay harness used by integration tests.
//!
//! Provides a fixed, UTF-16-safe event fixture and helpers to verify that
//! strict replay, DB catchup (`read_events_from`), best-effort replay, and
//! snapshot-assisted replay all converge on the same document state.

use super::format::{EventLog, validate_log};
use super::model::{EventEnvelope, EventPayload};
use super::state::{DocumentState, replay, replay_best_effort, replay_from};
use super::store;
use sqlx::SqlitePool;

pub const FINAL_TEXT: &str = "Hello world";
pub const SNAPSHOT_SEQ: u64 = 3;
pub const SNAPSHOT_TEXT: &str = "Hi 😀 there";

/// Deterministic fixture with UTF-16 surrogate pairs, insert/delete/replace/paste,
/// cursor and selection updates, and editor markers.
pub fn fixture_events(log_id: &str) -> Vec<EventEnvelope> {
    let payloads = vec![
        EventPayload::EditorStart,
        EventPayload::TextInsert {
            pos: 0,
            text: "Hi 😀".into(),
        },
        EventPayload::CursorMove { pos: 5 },
        EventPayload::TextInsert {
            pos: 5,
            text: " there".into(),
        },
        EventPayload::SelectionSet { anchor: 3, head: 5 },
        EventPayload::TextPaste {
            start: 3,
            end: 5,
            text: "world".into(),
        },
        EventPayload::TextReplace {
            start: 0,
            end: 2,
            text: "Hello".into(),
        },
        EventPayload::TextDelete { start: 11, end: 17 },
        EventPayload::SelectionClear,
        EventPayload::EditorEnd,
    ];
    payloads
        .into_iter()
        .enumerate()
        .map(|(i, payload)| EventEnvelope {
            event_id: format!("{log_id}-e{i}"),
            schema_version: 2,
            seq: i as u64,
            t_ms: (i as u64) * 10,
            client_ts_ms: Some((i as u64) * 10),
            client_seq: None,
            kind: payload.kind(),
            payload,
        })
        .collect()
}

/// Seed the fixture into the event store, appending twice to verify idempotency.
pub async fn seed(pool: &SqlitePool, log_id: &str) -> Vec<EventEnvelope> {
    let events = fixture_events(log_id);
    for _ in 0..2 {
        for event in &events {
            store::append_event(pool, log_id, event).await.unwrap();
        }
    }
    let stored = store::read_events(pool, log_id).await.unwrap();
    assert_eq!(stored, events);
    events
}

/// Verify all replay paths converge on `expected_text`.
pub async fn assert_converges(pool: &SqlitePool, log_id: &str, expected_text: &str) {
    let events = store::read_events(pool, log_id).await.unwrap();
    validate_log(&EventLog::new(events.clone())).unwrap();

    let strict = replay(&events).unwrap();
    let best_effort = replay_best_effort(&events);
    assert_eq!(strict.text, expected_text);
    assert_eq!(best_effort, strict);

    // Simulate incremental WS catchup in small pages.
    let mut caught_up = Vec::new();
    let mut from_seq: i64 = 0;
    loop {
        let page = store::read_events_from(pool, log_id, from_seq)
            .await
            .unwrap();
        if page.is_empty() {
            break;
        }
        from_seq = page.last().unwrap().seq as i64 + 1;
        caught_up.extend(page);
    }
    assert_eq!(caught_up, events);
    assert_eq!(replay(&caught_up).unwrap(), strict);

    // Snapshot-assisted replay: start from the snapshot state and replay the tail.
    store::save_snapshot(
        pool,
        log_id,
        SNAPSHOT_SEQ,
        SNAPSHOT_TEXT.len() as u64,
        SNAPSHOT_TEXT,
    )
    .await
    .unwrap();
    let (snapshot_seq, snapshot_text) =
        store::latest_snapshot(pool, log_id).await.unwrap().unwrap();
    assert_eq!(snapshot_seq, SNAPSHOT_SEQ);
    let tail: Vec<EventEnvelope> = events
        .into_iter()
        .filter(|e| e.seq > snapshot_seq)
        .collect();
    let base = DocumentState {
        text: snapshot_text,
        ..DocumentState::new()
    };
    let assisted = replay_from(base, &tail, Some(snapshot_seq + 1)).unwrap();
    assert_eq!(assisted.text, strict.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn deterministic_replay_converges_across_all_paths() {
        let pool = test_pool().await;
        let log_id = "harness-log";
        seed(&pool, log_id).await;
        assert_converges(&pool, log_id, FINAL_TEXT).await;
    }
}
