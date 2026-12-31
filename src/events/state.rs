use crate::events::model::{EventEnvelope, EventPayload};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentState {
    pub text: String,
    /// Cursor position as UTF-16 code-unit offset.
    pub cursor: u64,
    /// Selection as UTF-16 code-unit offsets [start, end). None means no active selection.
    pub selection: Option<(u64, u64)>,
}

impl Default for DocumentState {
    fn default() -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            selection: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    InvalidSequence { expected: u64, got: u64 },
    OffsetOutOfBounds { offset: u64, len: u64 },
    InvalidUtf16Boundary { offset: u64 },
    InvalidRange { start: u64, end: u64 },
    PayloadKindMismatch,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSequence { expected, got } => {
                write!(f, "invalid sequence: expected {expected}, got {got}")
            }
            Self::OffsetOutOfBounds { offset, len } => {
                write!(f, "offset out of bounds: {offset} (len {len})")
            }
            Self::InvalidUtf16Boundary { offset } => {
                write!(f, "offset splits a UTF-16 surrogate pair: {offset}")
            }
            Self::InvalidRange { start, end } => {
                write!(f, "invalid range: [{start}, {end})")
            }
            Self::PayloadKindMismatch => write!(f, "payload kind does not match event kind"),
        }
    }
}

impl std::error::Error for StateError {}

impl DocumentState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn utf16_len(&self) -> u64 {
        utf16_len(&self.text)
    }

    pub fn apply(&mut self, event: &EventEnvelope) -> Result<(), StateError> {
        if event.kind != event.payload.kind() {
            return Err(StateError::PayloadKindMismatch);
        }
        match &event.payload {
            EventPayload::TextInsert { pos, text } => {
                let byte_idx = utf16_to_byte_index(&self.text, *pos)?;
                self.text.insert_str(byte_idx, text);
                let inserted = utf16_len(text);
                self.cursor = adjust_offset(self.cursor, *pos, 0, inserted);
                self.selection = self.selection.map(|(s, e)| {
                    (
                        adjust_offset(s, *pos, 0, inserted),
                        adjust_offset(e, *pos, 0, inserted),
                    )
                });
            }
            EventPayload::TextDelete { start, end } => {
                let (s, e) = validate_range(&self.text, *start, *end)?;
                self.text.replace_range(s..e, "");
                let removed = *end - *start;
                self.cursor = adjust_offset(self.cursor, *start, removed, 0);
                self.selection = self.selection.map(|(ss, se)| {
                    (
                        adjust_offset(ss, *start, removed, 0),
                        adjust_offset(se, *start, removed, 0),
                    )
                });
            }
            EventPayload::TextReplace { start, end, text }
            | EventPayload::TextPaste { start, end, text } => {
                let (s, e) = validate_range(&self.text, *start, *end)?;
                self.text.replace_range(s..e, text);
                let removed = *end - *start;
                let inserted = utf16_len(text);
                self.cursor = adjust_offset(self.cursor, *start, removed, inserted);
                self.selection = self.selection.map(|(ss, se)| {
                    (
                        adjust_offset(ss, *start, removed, inserted),
                        adjust_offset(se, *start, removed, inserted),
                    )
                });
            }
            EventPayload::CursorMove { pos } => {
                validate_utf16_offset(&self.text, *pos)?;
                self.cursor = *pos;
            }
            EventPayload::SelectionSet { anchor, head } => {
                let (s, e) = if anchor <= head {
                    (*anchor, *head)
                } else {
                    (*head, *anchor)
                };
                validate_range(&self.text, s, e)?;
                if s == e {
                    self.cursor = *head;
                    self.selection = None;
                } else {
                    self.cursor = *head;
                    self.selection = Some((s, e));
                }
            }
            EventPayload::SelectionClear => {
                self.selection = None;
            }
            EventPayload::HistoryUndo {
                start,
                end,
                text,
                cursor,
            }
            | EventPayload::HistoryRedo {
                start,
                end,
                text,
                cursor,
            } => match (start, end) {
                (Some(s), Some(e)) => {
                    let replacement = text.as_deref().unwrap_or("");
                    let (sb, eb) = validate_range(&self.text, *s, *e)?;
                    self.text.replace_range(sb..eb, replacement);
                    let target_cursor = match cursor {
                        Some(c) => *c,
                        None => *s + utf16_len(replacement),
                    };
                    validate_utf16_offset(&self.text, target_cursor)?;
                    self.cursor = target_cursor;
                    self.selection = None;
                }
                (None, None) => {
                    if let Some(c) = cursor {
                        validate_utf16_offset(&self.text, *c)?;
                        self.cursor = *c;
                    }
                }
                _ => {
                    return Err(StateError::InvalidRange {
                        start: start.unwrap_or(0),
                        end: end.unwrap_or(0),
                    });
                }
            },
            EventPayload::EditorStart | EventPayload::EditorEnd => {
                // Lifecycle markers do not mutate document text.
            }
        }
        Ok(())
    }
}

pub fn replay(events: &[EventEnvelope]) -> Result<DocumentState, StateError> {
    replay_from(DocumentState::new(), events, None)
}

pub fn replay_best_effort(events: &[EventEnvelope]) -> DocumentState {
    let mut state = DocumentState::new();
    for event in events {
        let _ = state.apply(event);
    }
    state
}

pub fn replay_from_best_effort(
    mut state: DocumentState,
    events: &[EventEnvelope],
) -> DocumentState {
    for event in events {
        let _ = state.apply(event);
    }
    state
}

pub fn replay_from(
    mut state: DocumentState,
    events: &[EventEnvelope],
    expected_first_seq: Option<u64>,
) -> Result<DocumentState, StateError> {
    let mut expected_seq: u64 = 0;
    for (i, event) in events.iter().enumerate() {
        if i == 0 {
            expected_seq = expected_first_seq.unwrap_or(event.seq);
        }
        if event.seq != expected_seq {
            return Err(StateError::InvalidSequence {
                expected: expected_seq,
                got: event.seq,
            });
        }
        state.apply(event)?;
        expected_seq += 1;
    }
    Ok(state)
}

fn utf16_len(text: &str) -> u64 {
    text.chars().map(|c| c.len_utf16() as u64).sum()
}

fn validate_utf16_offset(text: &str, offset: u64) -> Result<(), StateError> {
    let mut count: u64 = 0;
    for c in text.chars() {
        if count == offset {
            return Ok(());
        }
        let units = c.len_utf16() as u64;
        if count + units > offset {
            return Err(StateError::InvalidUtf16Boundary { offset });
        }
        count += units;
    }
    if count == offset {
        Ok(())
    } else {
        Err(StateError::OffsetOutOfBounds { offset, len: count })
    }
}

fn utf16_to_byte_index(text: &str, offset: u64) -> Result<usize, StateError> {
    let mut count: u64 = 0;
    for (byte_idx, c) in text.char_indices() {
        if count == offset {
            return Ok(byte_idx);
        }
        let units = c.len_utf16() as u64;
        if count + units > offset {
            return Err(StateError::InvalidUtf16Boundary { offset });
        }
        count += units;
    }
    if count == offset {
        Ok(text.len())
    } else {
        Err(StateError::OffsetOutOfBounds { offset, len: count })
    }
}

fn validate_range(text: &str, start: u64, end: u64) -> Result<(usize, usize), StateError> {
    if start > end {
        return Err(StateError::InvalidRange { start, end });
    }
    let start_byte = utf16_to_byte_index(text, start)?;
    let end_byte = if end == start {
        start_byte
    } else {
        utf16_to_byte_index(text, end)?
    };
    Ok((start_byte, end_byte))
}

/// Adjust a UTF-16 offset after a replacement at [pos, pos+removed) inserting `inserted` units.
fn adjust_offset(offset: u64, pos: u64, removed: u64, inserted: u64) -> u64 {
    let end = pos + removed;
    if offset <= pos {
        offset
    } else if offset < end {
        pos + inserted
    } else {
        offset - removed + inserted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::model::{EventEnvelope, EventPayload};

    fn env(seq: u64, t_ms: u64, payload: EventPayload) -> EventEnvelope {
        EventEnvelope {
            event_id: format!("e{seq}"),
            schema_version: 2,
            seq,
            t_ms,
            client_ts_ms: Some(t_ms),
            client_seq: None,
            kind: payload.kind(),
            payload,
        }
    }

    #[test]
    fn undo_and_redo_apply_visible_text_effect_and_stay_deterministic() {
        let undo = EventPayload::HistoryUndo {
            start: Some(5),
            end: Some(11),
            text: Some("!".into()),
            cursor: Some(6),
        };
        // Internally tagged serde payload is `{"type":"history_undo",...}` and legacy `{}` still parses.
        let json = serde_json::to_string(&undo).unwrap();
        assert!(json.contains("\"type\":\"history_undo\""));
        let legacy: EventPayload = serde_json::from_str("{\"type\":\"history_undo\"}").unwrap();
        assert_eq!(
            legacy,
            EventPayload::HistoryUndo {
                start: None,
                end: None,
                text: None,
                cursor: None
            }
        );

        let events = vec![
            env(0, 0, EventPayload::EditorStart),
            env(
                1,
                10,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "hello world".into(),
                },
            ),
            env(2, 20, undo),
            env(
                3,
                30,
                EventPayload::HistoryRedo {
                    start: Some(5),
                    end: Some(6),
                    text: Some(" world".into()),
                    cursor: Some(11),
                },
            ),
        ];
        let after_undo = replay(&events[..3]).unwrap();
        assert_eq!(after_undo.text, "hello!");
        assert_eq!(after_undo.cursor, 6);
        let after_redo = replay(&events).unwrap();
        assert_eq!(after_redo.text, "hello world");
        assert_eq!(after_redo.cursor, 11);

        // Legacy empty undo payload leaves text intact.
        let legacy_state = replay(&[
            env(
                0,
                0,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "abc".into(),
                },
            ),
            env(1, 1, legacy),
        ])
        .unwrap();
        assert_eq!(legacy_state.text, "abc");

        // Out-of-bounds undo range is rejected rather than corrupting replay.
        let mut s = DocumentState::new();
        s.text = "🙂".into(); // utf16 len = 2
        assert!(
            s.apply(&env(
                0,
                0,
                EventPayload::HistoryUndo {
                    start: Some(1),
                    end: Some(2),
                    text: Some(String::new()),
                    cursor: None,
                }
            ))
            .is_err()
        );
    }

    #[test]
    fn replay_builds_document_deterministically() {
        let events = vec![
            env(0, 0, EventPayload::EditorStart),
            env(
                1,
                10,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "Hello".into(),
                },
            ),
            env(
                2,
                20,
                EventPayload::TextInsert {
                    pos: 5,
                    text: " world".into(),
                },
            ),
            env(3, 30, EventPayload::TextDelete { start: 5, end: 11 }),
            env(
                4,
                40,
                EventPayload::TextInsert {
                    pos: 5,
                    text: "!".into(),
                },
            ),
            env(5, 50, EventPayload::CursorMove { pos: 6 }),
            env(6, 60, EventPayload::EditorEnd),
        ];

        let a = replay(&events).unwrap();
        let b = replay(&events).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.text, "Hello!");
        assert_eq!(a.cursor, 6);
    }

    #[test]
    fn handles_utf16_offsets_with_emoji() {
        // "A🙂B" = 'A'(1) + '🙂'(2 utf16 units, 4 bytes) + 'B'(1) = 4 utf16 units
        let events = vec![
            env(
                0,
                0,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "A🙂B".into(),
                },
            ),
            env(
                1,
                1,
                EventPayload::TextInsert {
                    pos: 3,
                    text: "!".into(),
                },
            ),
        ];
        let state = replay(&events).unwrap();
        assert_eq!(state.text, "A🙂!B");
        assert_eq!(state.utf16_len(), 5);
    }

    #[test]
    fn rejects_offset_inside_surrogate_pair() {
        let mut state = DocumentState::new();
        state.text = "🙂".to_string();
        let err = state
            .apply(&env(
                0,
                0,
                EventPayload::TextInsert {
                    pos: 1,
                    text: "x".into(),
                },
            ))
            .unwrap_err();
        assert_eq!(err, StateError::InvalidUtf16Boundary { offset: 1 });
    }

    #[test]
    fn rejects_out_of_bounds() {
        let mut state = DocumentState::new();
        let err = state
            .apply(&env(
                0,
                0,
                EventPayload::TextInsert {
                    pos: 1,
                    text: "x".into(),
                },
            ))
            .unwrap_err();
        assert_eq!(err, StateError::OffsetOutOfBounds { offset: 1, len: 0 });
    }

    #[test]
    fn rejects_invalid_sequence() {
        let events = vec![
            env(0, 0, EventPayload::EditorStart),
            env(2, 1, EventPayload::EditorEnd),
        ];
        let err = replay(&events).unwrap_err();
        assert_eq!(
            err,
            StateError::InvalidSequence {
                expected: 1,
                got: 2
            }
        );
    }

    #[test]
    fn cursor_and_selection_update_on_insert() {
        let events = vec![
            env(
                0,
                0,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "abcd".into(),
                },
            ),
            env(1, 1, EventPayload::SelectionSet { anchor: 1, head: 3 }),
            env(
                2,
                2,
                EventPayload::TextInsert {
                    pos: 0,
                    text: "XX".into(),
                },
            ),
        ];
        let state = replay(&events).unwrap();
        assert_eq!(state.text, "XXabcd");
        assert_eq!(state.selection, Some((3, 5)));
        assert_eq!(state.cursor, 5);
    }
}
