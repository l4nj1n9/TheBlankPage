use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    Private,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "public" => Some(Self::Public),
            "private" => Some(Self::Private),
            _ => None,
        }
    }
}

impl fmt::Display for Visibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionSource {
    Performance,
    Manual,
}

impl RevisionSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Performance => "performance",
            Self::Manual => "manual",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "performance" => Some(Self::Performance),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

impl fmt::Display for RevisionSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Direction to reorder a text within its parent work's author-defined order (§3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextReorder {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewRevisionDefault {
    InheritText,
    Private,
}

impl NewRevisionDefault {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InheritText => "inherit_text",
            Self::Private => "private",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "inherit_text" => Some(Self::InheritText),
            "private" => Some(Self::Private),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Work {
    pub id: String,
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub deleted_by_parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Text {
    pub id: String,
    pub work_id: String,
    pub title: String,
    pub description: String,
    pub visibility: Visibility,
    pub sort_order: i64,
    pub current_revision_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
    pub deleted_by_parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Revision {
    pub id: String,
    pub text_id: String,
    pub content_text: String,
    pub content_len: i64,
    pub source: RevisionSource,
    pub performance_id: Option<String>,
    pub visibility: Visibility,
    pub is_current: bool,
    pub created_at: String,
    pub deleted_at: Option<String>,
    pub deleted_by_parent_id: Option<String>,
}

#[derive(Debug)]
pub enum EditorialError {
    NotFound,
    InvalidInput(String),
    Conflict(String),
    Db(sqlx::Error),
}

impl fmt::Display for EditorialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "not found"),
            Self::InvalidInput(msg) => write!(f, "invalid input: {msg}"),
            Self::Conflict(msg) => write!(f, "conflict: {msg}"),
            Self::Db(e) => write!(f, "database error: {e}"),
        }
    }
}

impl std::error::Error for EditorialError {}

impl From<sqlx::Error> for EditorialError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}
