use super::model::{EventEnvelope, EventPayload};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const LOG_FORMAT: &str = "the-blank-page.event-log";
pub const LOG_VERSION: u32 = 2;
pub const EVENT_LOG_FORMAT: &str = LOG_FORMAT;
pub const EVENT_LOG_VERSION: u32 = LOG_VERSION;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventLog {
    pub format: String,
    pub version: u32,
    pub events: Vec<EventEnvelope>,
}

impl EventLog {
    pub fn new(events: Vec<EventEnvelope>) -> Self {
        Self {
            format: LOG_FORMAT.to_string(),
            version: LOG_VERSION,
            events,
        }
    }
}

#[derive(Debug)]
pub enum LogError {
    UnsupportedFormat(String),
    UnsupportedVersion(u32),
    InvalidEnvelope(String),
    InvalidSequence {
        expected: u64,
        got: u64,
    },
    InvalidKind {
        seq: u64,
        expected: String,
        got: String,
    },
    InvalidPayload(String),
}

impl fmt::Display for LogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat(v) => write!(f, "unsupported log format: {v}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported log version: {v}"),
            Self::InvalidEnvelope(msg) => write!(f, "invalid event envelope: {msg}"),
            Self::InvalidSequence { expected, got } => {
                write!(f, "invalid event sequence: expected {expected}, got {got}")
            }
            Self::InvalidKind { seq, expected, got } => {
                write!(
                    f,
                    "event {seq} kind mismatch: expected {expected}, got {got}"
                )
            }
            Self::InvalidPayload(msg) => write!(f, "invalid payload: {msg}"),
        }
    }
}

impl std::error::Error for LogError {}

pub fn validate_log(log: &EventLog) -> Result<(), LogError> {
    if log.format != LOG_FORMAT {
        return Err(LogError::UnsupportedFormat(log.format.clone()));
    }
    if log.version != LOG_VERSION {
        return Err(LogError::UnsupportedVersion(log.version));
    }
    let mut expected_seq = 0_u64;
    let mut prev_t_ms = 0_u64;
    for event in &log.events {
        if event.schema_version != LOG_VERSION {
            return Err(LogError::InvalidEnvelope(format!(
                "event {} has unsupported schema_version {}",
                event.seq, event.schema_version
            )));
        }
        if event.event_id.trim().is_empty() {
            return Err(LogError::InvalidEnvelope(format!(
                "event {} has empty event_id",
                event.seq
            )));
        }
        if event.seq != expected_seq {
            return Err(LogError::InvalidSequence {
                expected: expected_seq,
                got: event.seq,
            });
        }
        if event.t_ms < prev_t_ms {
            return Err(LogError::InvalidEnvelope(format!(
                "event {} has t_ms {} before previous {}",
                event.seq, event.t_ms, prev_t_ms
            )));
        }
        let expected_kind = event.payload.kind().as_str();
        let got_kind = event.kind.as_str();
        if expected_kind != got_kind {
            return Err(LogError::InvalidKind {
                seq: event.seq,
                expected: expected_kind.to_string(),
                got: got_kind.to_string(),
            });
        }
        validate_payload(&event.payload)?;
        prev_t_ms = event.t_ms;
        expected_seq += 1;
    }
    Ok(())
}

pub fn validate_payload(payload: &EventPayload) -> Result<(), LogError> {
    match payload {
        EventPayload::TextInsert { text, .. } => {
            if text.is_empty() {
                return Err(LogError::InvalidPayload("text_insert text is empty".into()));
            }
        }
        EventPayload::TextDelete { start, end } => {
            if start >= end {
                return Err(LogError::InvalidPayload(
                    "text_delete has empty range".into(),
                ));
            }
        }
        EventPayload::TextReplace { start, end, text }
        | EventPayload::TextPaste { start, end, text } => {
            if start > end {
                return Err(LogError::InvalidPayload("text range is invalid".into()));
            }
            if start == end && text.is_empty() {
                return Err(LogError::InvalidPayload("text change is a no-op".into()));
            }
        }
        EventPayload::HistoryUndo {
            start, end, text, ..
        }
        | EventPayload::HistoryRedo {
            start, end, text, ..
        } => {
            if start.is_some() != end.is_some() {
                return Err(LogError::InvalidPayload(
                    "undo/redo requires both start and end when either is given".into(),
                ));
            }
            if let (Some(s), Some(e)) = (start, end) {
                if s > e {
                    return Err(LogError::InvalidPayload(
                        "undo/redo range start exceeds end".into(),
                    ));
                }
            } else if text.as_deref().is_some_and(|t| !t.is_empty()) {
                return Err(LogError::InvalidPayload(
                    "undo/redo text requires start and end".into(),
                ));
            }
        }
        EventPayload::CursorMove { .. }
        | EventPayload::SelectionSet { .. }
        | EventPayload::SelectionClear
        | EventPayload::EditorStart
        | EventPayload::EditorEnd => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::model::EventKind;

    fn ev(seq: u64, t_ms: u64, payload: EventPayload) -> EventEnvelope {
        EventEnvelope {
            event_id: format!("e{seq}"),
            schema_version: LOG_VERSION,
            seq,
            t_ms,
            client_ts_ms: Some(t_ms),
            client_seq: None,
            kind: payload.kind(),
            payload,
        }
    }

    #[test]
    fn accepts_valid_log() {
        let log = EventLog::new(vec![
            ev(
                0,
                0,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "A".into(),
                },
            ),
            ev(1, 10, EventPayload::CursorMove { pos: 1 }),
        ]);
        validate_log(&log).unwrap();
    }

    #[test]
    fn rejects_sequence_gap() {
        let log = EventLog::new(vec![ev(1, 0, EventPayload::SelectionClear)]);
        let err = validate_log(&log).unwrap_err();
        assert!(matches!(
            err,
            LogError::InvalidSequence {
                expected: 0,
                got: 1
            }
        ));
    }

    #[test]
    fn rejects_kind_payload_mismatch() {
        let log = EventLog::new(vec![EventEnvelope {
            event_id: "e0".into(),
            schema_version: LOG_VERSION,
            seq: 0,
            t_ms: 0,
            client_ts_ms: None,
            client_seq: None,
            kind: EventKind::TextDelete,
            payload: EventPayload::TextInsert {
                pos: 0,
                text: "A".into(),
            },
        }]);
        let err = validate_log(&log).unwrap_err();
        assert!(matches!(err, LogError::InvalidKind { .. }));
    }

    #[test]
    fn undo_redo_payload_validation_enforces_paired_bounded_ranges() {
        let ok = EventPayload::HistoryUndo {
            start: Some(2),
            end: Some(2),
            text: Some("x".into()),
            cursor: Some(3),
        };
        validate_payload(&ok).unwrap();
        let legacy = EventPayload::HistoryRedo {
            start: None,
            end: None,
            text: None,
            cursor: None,
        };
        validate_payload(&legacy).unwrap();
        for bad in [
            EventPayload::HistoryUndo {
                start: Some(1),
                end: None,
                text: None,
                cursor: None,
            },
            EventPayload::HistoryUndo {
                start: Some(4),
                end: Some(2),
                text: None,
                cursor: None,
            },
            EventPayload::HistoryRedo {
                start: None,
                end: None,
                text: Some("x".into()),
                cursor: None,
            },
        ] {
            assert!(matches!(
                validate_payload(&bad),
                Err(LogError::InvalidPayload(_))
            ));
        }
    }
}
