use crate::events::model::EventEnvelope;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const EVENT_LOG_FORMAT: &str = "the-blank-page.event-log";
pub const EVENT_LOG_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventLog {
    pub format: String,
    pub version: u32,
    pub events: Vec<EventEnvelope>,
}

#[derive(Debug)]
pub enum FormatError {
    UnsupportedFormat(String),
    UnsupportedVersion(u32),
    Json(serde_json::Error),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat(v) => write!(f, "unsupported format: {v}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported version: {v}"),
            Self::Json(e) => write!(f, "json error: {e}"),
        }
    }
}

impl std::error::Error for FormatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<serde_json::Error> for FormatError {
    fn from(value: serde_json::Error) -> Self {
        Self::Json(value)
    }
}

impl EventLog {
    pub fn new(events: Vec<EventEnvelope>) -> Self {
        Self {
            format: EVENT_LOG_FORMAT.to_string(),
            version: EVENT_LOG_VERSION,
            events,
        }
    }

    pub fn validate(&self) -> Result<(), FormatError> {
        if self.format != EVENT_LOG_FORMAT {
            return Err(FormatError::UnsupportedFormat(self.format.clone()));
        }
        if self.version != EVENT_LOG_VERSION {
            return Err(FormatError::UnsupportedVersion(self.version));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, FormatError> {
        self.validate()?;
        Ok(serde_json::to_string(self)?)
    }

    pub fn to_json_pretty(&self) -> Result<String, FormatError> {
        self.validate()?;
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(json: &str) -> Result<Self, FormatError> {
        let log: Self = serde_json::from_str(json)?;
        log.validate()?;
        Ok(log)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::model::{EventKind, EventPayload};

    fn sample_log() -> EventLog {
        EventLog::new(vec![
            EventEnvelope {
                seq: 0,
                t_ms: 0,
                kind: EventKind::SessionStart,
                payload: EventPayload::SessionStart {},
            },
            EventEnvelope {
                seq: 1,
                t_ms: 120,
                kind: EventKind::TextInsert,
                payload: EventPayload::TextInsert {
                    pos: 0,
                    text: "Hello".to_string(),
                },
            },
        ])
    }

    #[test]
    fn json_round_trip() {
        let log = sample_log();
        let json = log.to_json().unwrap();
        let decoded = EventLog::from_json(&json).unwrap();
        assert_eq!(decoded, log);
    }

    #[test]
    fn rejects_unknown_version() {
        let json = r#"{"format":"the-blank-page.event-log","version":2,"events":[]}"#;
        let err = EventLog::from_json(json).unwrap_err();
        assert!(matches!(err, FormatError::UnsupportedVersion(2)));
    }

    #[test]
    fn rejects_unknown_format() {
        let json = r#"{"format":"something-else","version":1,"events":[]}"#;
        let err = EventLog::from_json(json).unwrap_err();
        assert!(matches!(err, FormatError::UnsupportedFormat(_)));
    }
}
