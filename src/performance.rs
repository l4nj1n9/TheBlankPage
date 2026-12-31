use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceStatus {
    Draft,
    Scheduled,
    Active,
    Completed,
    Cancelled,
    Trashed,
}

impl PerformanceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Scheduled => "scheduled",
            Self::Active => "active",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Trashed => "trashed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "draft" => Some(Self::Draft),
            "scheduled" => Some(Self::Scheduled),
            "active" => Some(Self::Active),
            "completed" => Some(Self::Completed),
            "cancelled" => Some(Self::Cancelled),
            "trashed" => Some(Self::Trashed),
            _ => None,
        }
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Draft, Self::Scheduled)
                | (Self::Draft, Self::Active) // immediate start
                | (Self::Scheduled, Self::Active)
                | (Self::Scheduled, Self::Cancelled)
                | (Self::Active, Self::Completed)
                | (Self::Draft, Self::Trashed)
                | (Self::Scheduled, Self::Trashed)
                | (Self::Completed, Self::Trashed)
                | (Self::Cancelled, Self::Trashed)
                | (Self::Trashed, Self::Draft) // restore target; validated by stored state_before_trash
                | (Self::Trashed, Self::Scheduled)
                | (Self::Trashed, Self::Completed)
                | (Self::Trashed, Self::Cancelled)
        )
    }
}

impl fmt::Display for PerformanceStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Words,
    Characters,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Words => "words",
            Self::Characters => "characters",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "words" => Some(Self::Words),
            "characters" | "chars" | "chars_no_spaces" => Some(Self::Characters),
            _ => None,
        }
    }

    /// Human-readable target unit label shown to authors and readers.
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Words => "words",
            Self::Characters => "characters (no spaces)",
        }
    }

    /// Count how much of `text` satisfies a target of this kind.
    /// - `Words`: whitespace-delimited words (`split_whitespace`), matching stats and public pages.
    /// - `Characters`: non-whitespace characters ("Characters (no spaces)" label), counted as
    ///   Unicode scalar values (`chars().count()` of non-whitespace on canonical text), matching
    ///   `TbpMarkdown.counts(text).canonicalNonWhitespace` in `static/markdown.js` (§12 target gauge).
    pub fn count_achieved(self, text: &str) -> i64 {
        match self {
            Self::Words => text.split_whitespace().count() as i64,
            Self::Characters => text.chars().filter(|c| !c.is_whitespace()).count() as i64,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Performance {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: PerformanceStatus,
    pub planned_start_at: Option<String>,
    pub planned_duration_seconds: Option<i64>,
    pub target_kind: Option<TargetKind>,
    pub target_value: Option<i64>,
    pub published: bool,
    pub visibility: String,
    pub start_at_time: bool,
    pub end_at_scheduled_time: bool,
    pub cancel_message: Option<String>,
    pub actual_started_at: Option<String>,
    pub actual_ended_at: Option<String>,
    pub final_text: Option<String>,
    pub final_text_published: bool,
    pub replay_public: bool,
    pub show_spectator_count: bool,
    pub log_id: String,
    pub text_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub trashed_at: Option<String>,
    pub state_before_trash: Option<String>,
    /// Text id when this performance was moved to the trash via its parent
    /// text/work cascade (`NULL` when trashed independently). Spec §7.4.
    pub trashed_by_parent_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreatePerformanceInput {
    pub title: String,
    pub description: Option<String>,
    pub planned_start_at: Option<String>,
    pub planned_duration_minutes: Option<i64>,
    pub target_kind: Option<TargetKind>,
    pub target_value: Option<i64>,
    pub published: Option<bool>,
    pub visibility: Option<crate::editorial::Visibility>,
    pub start_at_time: Option<bool>,
    pub end_at_scheduled_time: Option<bool>,
    pub show_spectator_count: Option<bool>,
    pub scheduled: Option<bool>,
    pub text_id: Option<String>,
}

#[derive(Debug)]
pub enum PerformanceError {
    NotFound,
    InvalidTransition {
        from: PerformanceStatus,
        to: PerformanceStatus,
    },
    InvalidInput(String),
    Conflict(String),
    Db(sqlx::Error),
}

impl fmt::Display for PerformanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "performance not found"),
            Self::InvalidTransition { from, to } => {
                write!(f, "invalid transition: {from} -> {to}")
            }
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Conflict(msg) => write!(f, "conflict: {msg}"),
            Self::Db(e) => write!(f, "database error: {e}"),
        }
    }
}

impl std::error::Error for PerformanceError {}

impl From<sqlx::Error> for PerformanceError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_kind_counts_words_and_characters_no_spaces_consistently() {
        assert_eq!(TargetKind::Words.count_achieved("one two\nthree  four"), 4);
        assert_eq!(TargetKind::Words.count_achieved("   \n\t "), 0);
        assert_eq!(
            TargetKind::Characters.count_achieved("ab cd\n\tef\u{00a0}g🚀"),
            8,
            "spaces, newlines, tabs and NBSP excluded; Unicode code points counted"
        );
        assert_eq!(TargetKind::Characters.count_achieved(" \n\t"), 0);
        assert_eq!(
            TargetKind::Characters.display_label(),
            "characters (no spaces)"
        );
        assert_eq!(TargetKind::Characters.as_str(), "characters");
    }
}
