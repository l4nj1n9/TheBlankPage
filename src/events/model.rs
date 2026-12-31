use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    TextInsert,
    TextDelete,
    TextReplace,
    TextPaste,
    CursorMove,
    SelectionSet,
    SelectionClear,
    HistoryUndo,
    HistoryRedo,
    EditorStart,
    EditorEnd,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TextInsert => "text_insert",
            Self::TextDelete => "text_delete",
            Self::TextReplace => "text_replace",
            Self::TextPaste => "text_paste",
            Self::CursorMove => "cursor_move",
            Self::SelectionSet => "selection_set",
            Self::SelectionClear => "selection_clear",
            Self::HistoryUndo => "history_undo",
            Self::HistoryRedo => "history_redo",
            Self::EditorStart => "editor_start",
            Self::EditorEnd => "editor_end",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventPayload {
    TextInsert {
        pos: u64,
        text: String,
    },
    TextDelete {
        start: u64,
        end: u64,
    },
    TextReplace {
        start: u64,
        end: u64,
        text: String,
    },
    TextPaste {
        start: u64,
        end: u64,
        text: String,
    },
    CursorMove {
        pos: u64,
    },
    SelectionSet {
        anchor: u64,
        head: u64,
    },
    SelectionClear,
    /// Explicit undo operation. When `start`/`end` are present, replay applies the
    /// resulting visible text change (`[start, end)` replaced by `text`) directly,
    /// so replay reproduces the post-undo document without animating stack internals
    /// (v1 `AUTHORING_AND_REPLAY.md` §5, §9). All `None` (legacy `{}` payload) is a
    /// cursor-only/no-op marker for backward compatibility with archived logs.
    HistoryUndo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<u64>,
    },
    /// Explicit redo operation; same text-effect semantics as `HistoryUndo`.
    HistoryRedo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<u64>,
    },
    EditorStart,
    EditorEnd,
}

impl EventPayload {
    pub fn kind(&self) -> EventKind {
        match self {
            Self::TextInsert { .. } => EventKind::TextInsert,
            Self::TextDelete { .. } => EventKind::TextDelete,
            Self::TextReplace { .. } => EventKind::TextReplace,
            Self::TextPaste { .. } => EventKind::TextPaste,
            Self::CursorMove { .. } => EventKind::CursorMove,
            Self::SelectionSet { .. } => EventKind::SelectionSet,
            Self::SelectionClear => EventKind::SelectionClear,
            Self::HistoryUndo { .. } => EventKind::HistoryUndo,
            Self::HistoryRedo { .. } => EventKind::HistoryRedo,
            Self::EditorStart => EventKind::EditorStart,
            Self::EditorEnd => EventKind::EditorEnd,
        }
    }

    pub fn is_text_mutation(&self) -> bool {
        matches!(
            self,
            Self::TextInsert { .. }
                | Self::TextDelete { .. }
                | Self::TextReplace { .. }
                | Self::TextPaste { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub event_id: String,
    pub schema_version: u32,
    pub seq: u64,
    pub t_ms: u64,
    #[serde(default)]
    pub client_ts_ms: Option<u64>,
    /// Client-originated monotonic sequence number within its authoring session
    /// (distinct from the server-assigned contiguous `seq`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_seq: Option<u64>,
    pub kind: EventKind,
    pub payload: EventPayload,
}
