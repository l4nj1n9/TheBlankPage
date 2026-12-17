use crate::sessions::{CreateSessionInput, Session, SessionError, SessionStatus, TargetType};
use sqlx::SqlitePool;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn parse_time(s: &str) -> Result<OffsetDateTime, SessionError> {
    OffsetDateTime::parse(s, &Rfc3339)
        .map_err(|e| SessionError::InvalidInput(format!("invalid datetime '{s}': {e}")))
}

fn compute_end_at(
    start_at: &Option<String>,
    duration_seconds: Option<i64>,
) -> Result<Option<String>, SessionError> {
    match (start_at, duration_seconds) {
        (Some(start), Some(dur)) => {
            if dur <= 0 {
                return Err(SessionError::InvalidInput(
                    "duration must be positive".into(),
                ));
            }
            let start = parse_time(start)?;
            let end = start + Duration::seconds(dur);
            Ok(Some(end.format(&Rfc3339).unwrap()))
        }
        _ => Ok(None),
    }
}

fn row_to_session(row: sqlx::sqlite::SqliteRow) -> Result<Session, SessionError> {
    use sqlx::Row;
    let status_str: String = row.get("status");
    let status = SessionStatus::parse(&status_str)
        .ok_or_else(|| SessionError::InvalidInput(format!("unknown status: {status_str}")))?;
    let target_type_str: Option<String> = row.get("target_type");
    let target_type = match target_type_str {
        Some(s) => Some(
            TargetType::parse(&s)
                .ok_or_else(|| SessionError::InvalidInput(format!("unknown target_type: {s}")))?,
        ),
        None => None,
    };
    Ok(Session {
        id: row.get("id"),
        title: row.get("title"),
        description: row.get("description"),
        status,
        start_at: row.get("start_at"),
        end_at: row.get("end_at"),
        duration_seconds: row.get("duration_seconds"),
        target_type,
        target_value: row.get("target_value"),
        end_mandatory: row.get::<i64, _>("end_mandatory") != 0,
        show_spectator_count: row.get::<i64, _>("show_spectator_count") != 0,
        published: row.get::<i64, _>("published") != 0,
        log_id: row.get("log_id"),
        actual_started_at: row.get("actual_started_at"),
        actual_ended_at: row.get("actual_ended_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

pub async fn create_session(
    pool: &SqlitePool,
    input: CreateSessionInput,
) -> Result<Session, SessionError> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err(SessionError::InvalidInput("title is required".into()));
    }
    let description = input.description.unwrap_or_default();
    let start_at = input
        .start_at
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref s) = start_at {
        parse_time(s)?;
    }
    let duration_seconds = match input.duration_minutes {
        Some(m) if m > 0 => Some(m * 60),
        Some(_) => {
            return Err(SessionError::InvalidInput(
                "duration_minutes must be positive".into(),
            ));
        }
        None => None,
    };
    let end_at = compute_end_at(&start_at, duration_seconds)?;
    if let (Some(s), Some(e)) = (&start_at, &end_at) {
        if parse_time(e)? <= parse_time(s)? {
            return Err(SessionError::InvalidInput("end must be after start".into()));
        }
    }
    let (target_type, target_value) = match (input.target_type, input.target_value) {
        (Some(t), Some(v)) if v > 0 => (Some(t), Some(v)),
        (None, None) => (None, None),
        (Some(_), Some(_)) => {
            return Err(SessionError::InvalidInput(
                "target_value must be positive".into(),
            ));
        }
        _ => {
            return Err(SessionError::InvalidInput(
                "target_type and target_value must be set together".into(),
            ));
        }
    };
    let end_mandatory = input.end_mandatory.unwrap_or(false);
    if end_mandatory && end_at.is_none() {
        return Err(SessionError::InvalidInput(
            "mandatory end requires start_at and duration".into(),
        ));
    }
    let status = if input.scheduled.unwrap_or(false) {
        // Published to calendar => waiting (spectators can wait); author starts manually.
        SessionStatus::Waiting
    } else {
        SessionStatus::Draft
    };
    let id = Uuid::new_v4().to_string();
    let log_id = format!("session-{id}");
    let now = now_rfc3339();
    let show_spectator_count = input.show_spectator_count.unwrap_or(true);
    let published = input.published.unwrap_or(true);

    sqlx::query(
        "INSERT INTO sessions (id,title,description,status,start_at,end_at,duration_seconds,target_type,target_value,end_mandatory,show_spectator_count,published,log_id,created_at,updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)"
    )
    .bind(&id)
    .bind(&title)
    .bind(&description)
    .bind(status.as_str())
    .bind(&start_at)
    .bind(&end_at)
    .bind(duration_seconds)
    .bind(target_type.map(|t| t.as_str()))
    .bind(target_value)
    .bind(if end_mandatory { 1i64 } else { 0i64 })
    .bind(if show_spectator_count { 1i64 } else { 0i64 })
    .bind(if published { 1i64 } else { 0i64 })
    .bind(&log_id)
    .bind(&now)
    .bind(&now)
    .execute(pool)
    .await?;

    get_session(pool, &id).await?.ok_or(SessionError::NotFound)
}

pub async fn get_session(pool: &SqlitePool, id: &str) -> Result<Option<Session>, SessionError> {
    let row = sqlx::query("SELECT * FROM sessions WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(row_to_session(r)?)),
        None => Ok(None),
    }
}

pub async fn list_sessions(pool: &SqlitePool) -> Result<Vec<Session>, SessionError> {
    let rows = sqlx::query("SELECT * FROM sessions ORDER BY created_at DESC")
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(row_to_session).collect()
}

async fn update_status(
    pool: &SqlitePool,
    id: &str,
    from: SessionStatus,
    to: SessionStatus,
) -> Result<Session, SessionError> {
    if !from.can_transition_to(to) {
        return Err(SessionError::InvalidTransition { from, to });
    }
    let now = now_rfc3339();
    let res = sqlx::query("UPDATE sessions SET status=?1, updated_at=?2 WHERE id=?3 AND status=?4")
        .bind(to.as_str())
        .bind(&now)
        .bind(id)
        .bind(from.as_str())
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(SessionError::Conflict(
            "session state changed concurrently".into(),
        ));
    }
    get_session(pool, id).await?.ok_or(SessionError::NotFound)
}

pub async fn start_session(pool: &SqlitePool, id: &str) -> Result<Session, SessionError> {
    let session = get_session(pool, id).await?.ok_or(SessionError::NotFound)?;
    match session.status {
        SessionStatus::Draft | SessionStatus::Scheduled | SessionStatus::Waiting => {}
        s => {
            return Err(SessionError::InvalidTransition {
                from: s,
                to: SessionStatus::Live,
            });
        }
    }
    // Enforce single live session
    let live_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM sessions WHERE status = 'live'")
        .fetch_one(pool)
        .await?;
    if live_count.0 > 0 {
        return Err(SessionError::Conflict(
            "another session is already live".into(),
        ));
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE sessions SET status='live', actual_started_at=COALESCE(actual_started_at, ?1), updated_at=?1 WHERE id=?2 AND status IN ('draft','scheduled','waiting')"
    ).bind(&now).bind(id).execute(pool).await?;
    if res.rows_affected() == 0 {
        return Err(SessionError::Conflict(
            "session state changed concurrently".into(),
        ));
    }
    get_session(pool, id).await?.ok_or(SessionError::NotFound)
}

pub async fn end_session(pool: &SqlitePool, id: &str) -> Result<Session, SessionError> {
    let session = get_session(pool, id).await?.ok_or(SessionError::NotFound)?;
    if session.status != SessionStatus::Live {
        return Err(SessionError::InvalidTransition {
            from: session.status,
            to: SessionStatus::Completed,
        });
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE sessions SET status='completed', actual_ended_at=?1, updated_at=?1 WHERE id=?2 AND status='live'"
    ).bind(&now).bind(id).execute(pool).await?;
    if res.rows_affected() == 0 {
        return Err(SessionError::Conflict(
            "session state changed concurrently".into(),
        ));
    }
    get_session(pool, id).await?.ok_or(SessionError::NotFound)
}

pub async fn open_waiting(pool: &SqlitePool, id: &str) -> Result<Session, SessionError> {
    let session = get_session(pool, id).await?.ok_or(SessionError::NotFound)?;
    match session.status {
        SessionStatus::Draft => {
            update_status(pool, id, SessionStatus::Draft, SessionStatus::Waiting).await
        }
        SessionStatus::Scheduled => {
            update_status(pool, id, SessionStatus::Scheduled, SessionStatus::Waiting).await
        }
        SessionStatus::Waiting => Ok(session),
        s => Err(SessionError::InvalidTransition {
            from: s,
            to: SessionStatus::Waiting,
        }),
    }
}

pub async fn get_live_session(pool: &SqlitePool) -> Result<Option<Session>, SessionError> {
    let row = sqlx::query(
        "SELECT * FROM sessions WHERE status='live' ORDER BY actual_started_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    match row {
        Some(r) => Ok(Some(row_to_session(r)?)),
        None => Ok(None),
    }
}

pub async fn get_session_by_log_id(
    pool: &SqlitePool,
    log_id: &str,
) -> Result<Option<Session>, SessionError> {
    let row = sqlx::query("SELECT * FROM sessions WHERE log_id = ?1")
        .bind(log_id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(row_to_session(r)?)),
        None => Ok(None),
    }
}

pub async fn list_live_sessions(pool: &SqlitePool) -> Result<Vec<Session>, SessionError> {
    let rows = sqlx::query("SELECT * FROM sessions WHERE status='live'")
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(row_to_session).collect()
}

pub async fn next_scheduled_session(pool: &SqlitePool) -> Result<Option<Session>, SessionError> {
    let row = sqlx::query("SELECT * FROM sessions WHERE status IN ('scheduled','waiting') ORDER BY COALESCE(start_at, created_at) ASC LIMIT 1")
        .fetch_optional(pool).await?;
    match row {
        Some(r) => Ok(Some(row_to_session(r)?)),
        None => Ok(None),
    }
}

pub async fn recent_completed_sessions(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<Session>, SessionError> {
    let rows = sqlx::query("SELECT * FROM sessions WHERE status='completed' ORDER BY COALESCE(actual_ended_at, updated_at) DESC LIMIT ?1")
        .bind(limit).fetch_all(pool).await?;
    rows.into_iter().map(row_to_session).collect()
}

async fn compute_final_text(pool: &SqlitePool, log_id: &str) -> Result<String, SessionError> {
    let evs = crate::events::store::read_events(pool, log_id)
        .await
        .map_err(|e| SessionError::InvalidInput(e.to_string()))?;
    let state = crate::events::state::replay(&evs)
        .map_err(|e| SessionError::InvalidInput(e.to_string()))?;
    Ok(state.text)
}
pub async fn promote_scheduled_to_waiting(pool: &SqlitePool) -> Result<u64, SessionError> {
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE sessions SET status='waiting', updated_at=?1 WHERE status='scheduled' AND (start_at IS NULL OR start_at <= ?1)"
    )
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}

pub async fn complete_expired_sessions(pool: &SqlitePool) -> Result<u64, SessionError> {
    let now = now_rfc3339();
    let rows = sqlx::query("SELECT id, log_id FROM sessions WHERE status='live' AND end_mandatory=1 AND end_at IS NOT NULL AND end_at <= ?1")
        .bind(&now)
        .fetch_all(pool)
        .await?;
    let mut count = 0u64;
    for row in rows {
        use sqlx::Row;
        let id: String = row.get("id");
        let log_id: String = row.get("log_id");
        let final_text = compute_final_text(pool, &log_id).await.unwrap_or_default();
        let res = sqlx::query(
            "UPDATE sessions SET status='completed', actual_ended_at=?1, updated_at=?1, final_text=?2 WHERE id=?3 AND status='live' AND end_mandatory=1"
        )
        .bind(&now)
        .bind(&final_text)
        .bind(&id)
        .execute(pool)
        .await?;
        count += res.rows_affected();
    }
    Ok(count)
}

pub async fn set_published(
    pool: &SqlitePool,
    id: &str,
    published: bool,
) -> Result<Session, SessionError> {
    let now = now_rfc3339();
    let res = sqlx::query("UPDATE sessions SET published=?1, updated_at=?2 WHERE id=?3")
        .bind(if published { 1i64 } else { 0i64 })
        .bind(&now)
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(SessionError::NotFound);
    }
    get_session(pool, id).await?.ok_or(SessionError::NotFound)
}

pub fn ensure_editable(status: SessionStatus) -> Result<(), SessionError> {
    match status {
        SessionStatus::Draft | SessionStatus::Scheduled | SessionStatus::Waiting => Ok(()),
        SessionStatus::Live | SessionStatus::Completed => Err(SessionError::Conflict(
            "session config is locked after start".into(),
        )),
    }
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
    async fn create_session_without_schedule() {
        let pool = test_pool().await;
        let s = create_session(
            &pool,
            CreateSessionInput {
                title: "Test".into(),
                description: None,
                start_at: None,
                duration_minutes: None,
                target_type: None,
                target_value: None,
                end_mandatory: None,
                show_spectator_count: None,
                scheduled: None,
                published: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(s.title, "Test");
        assert_eq!(s.status, SessionStatus::Draft);
        assert!(s.published); // default public
        assert!(s.end_at.is_none());
    }
}
