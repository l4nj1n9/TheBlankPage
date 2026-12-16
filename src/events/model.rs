use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub seq: u64,
    pub t_ms: u64,
    pub kind: EventKind,
    pub payload: EventPayload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    TextInsert,
    TextDelete,
    TextReplace,
    CursorMove,
    SelectionSet,
    SessionStart,
    SessionEnd,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventPayload {
    /// Insert `text` at UTF-16 code-unit offset `pos`.
    TextInsert { pos: u64, text: String },
    /// Delete the UTF-16 range [start, end).
    TextDelete { start: u64, end: u64 },
    /// Replace the UTF-16 range [start, end) with `text`.
    TextReplace { start: u64, end: u64, text: String },
    /// Move cursor to UTF-16 code-unit offset `pos`.
    CursorMove { pos: u64 },
    /// Set selection to UTF-16 range [start, end). `start == end` means a caret.
    SelectionSet { start: u64, end: u64 },
    /// Session started. Payload reserved for future metadata.
    SessionStart {},
    /// Session ended. Payload reserved for future metadata.
    SessionEnd {},
}

impl EventPayload {
    pub fn kind(&self) -> EventKind {
        match self {
            Self::TextInsert { .. } => EventKind::TextInsert,
            Self::TextDelete { .. } => EventKind::TextDelete,
            Self::TextReplace { .. } => EventKind::TextReplace,
            Self::CursorMove { .. } => EventKind::CursorMove,
            Self::SelectionSet { .. } => EventKind::SelectionSet,
            Self::SessionStart {} => EventKind::SessionStart,
            Self::SessionEnd {} => EventKind::SessionEnd,
        }
    }
}
