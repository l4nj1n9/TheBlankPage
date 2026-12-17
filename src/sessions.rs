use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    Draft,
    Scheduled,
    Waiting,
    Live,
    Completed,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Scheduled => "scheduled",
            Self::Waiting => "waiting",
            Self::Live => "live",
            Self::Completed => "completed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(Self::Draft),
            "scheduled" => Some(Self::Scheduled),
            "waiting" => Some(Self::Waiting),
            "live" => Some(Self::Live),
            "completed" => Some(Self::Completed),
            _ => None,
        }
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Draft, Self::Scheduled)
                | (Self::Draft, Self::Waiting)
                | (Self::Draft, Self::Live)
                | (Self::Scheduled, Self::Waiting)
                | (Self::Scheduled, Self::Live)
                | (Self::Waiting, Self::Live)
                | (Self::Live, Self::Completed)
        )
    }
}

impl fmt::Display for SessionStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetType {
    Chars,
    CharsNoSpaces,
    Words,
}

impl TargetType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chars => "chars",
            Self::CharsNoSpaces => "chars_no_spaces",
            Self::Words => "words",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "chars" => Some(Self::Chars),
            "chars_no_spaces" => Some(Self::CharsNoSpaces),
            "words" => Some(Self::Words),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: SessionStatus,
    pub start_at: Option<String>,
    pub end_at: Option<String>,
    pub duration_seconds: Option<i64>,
    pub target_type: Option<TargetType>,
    pub target_value: Option<i64>,
    pub end_mandatory: bool,
    pub show_spectator_count: bool,
    pub published: bool,
    pub log_id: String,
    pub actual_started_at: Option<String>,
    pub actual_ended_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateSessionInput {
    pub title: String,
    pub description: Option<String>,
    pub start_at: Option<String>,
    pub duration_minutes: Option<i64>,
    pub target_type: Option<TargetType>,
    pub target_value: Option<i64>,
    pub end_mandatory: Option<bool>,
    pub show_spectator_count: Option<bool>,
    pub scheduled: Option<bool>,
    pub published: Option<bool>,
}

#[derive(Debug)]
pub enum SessionError {
    NotFound,
    InvalidTransition {
        from: SessionStatus,
        to: SessionStatus,
    },
    InvalidInput(String),
    Conflict(String),
    Db(sqlx::Error),
}

impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "session not found"),
            Self::InvalidTransition { from, to } => write!(f, "invalid transition: {from} -> {to}"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Conflict(msg) => write!(f, "conflict: {msg}"),
            Self::Db(e) => write!(f, "database error: {e}"),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<sqlx::Error> for SessionError {
    fn from(value: sqlx::Error) -> Self {
        Self::Db(value)
    }
}
