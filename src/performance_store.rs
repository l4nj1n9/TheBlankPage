use crate::performance::{
    CreatePerformanceInput, Performance, PerformanceError, PerformanceStatus, TargetKind,
};
use sqlx::SqlitePool;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn parse_time(s: &str) -> Result<OffsetDateTime, PerformanceError> {
    OffsetDateTime::parse(s, &Rfc3339)
        .map_err(|e| PerformanceError::InvalidInput(format!("invalid datetime '{s}': {e}")))
}

fn row_to_performance(row: sqlx::sqlite::SqliteRow) -> Result<Performance, PerformanceError> {
    use sqlx::Row;
    let status_str: String = row.get("status");
    let status = PerformanceStatus::parse(&status_str)
        .ok_or_else(|| PerformanceError::InvalidInput(format!("unknown status: {status_str}")))?;
    let target_kind_str: Option<String> = row.get("target_kind");
    let target_kind =
        match target_kind_str {
            Some(s) => Some(TargetKind::parse(&s).ok_or_else(|| {
                PerformanceError::InvalidInput(format!("unknown target_kind: {s}"))
            })?),
            None => None,
        };
    Ok(Performance {
        id: row.get("id"),
        title: row.get("title"),
        description: row.get("description"),
        status,
        planned_start_at: row.get("planned_start_at"),
        planned_duration_seconds: row.get("planned_duration_seconds"),
        target_kind,
        target_value: row.get("target_value"),
        published: row.get::<i64, _>("published") != 0,
        visibility: row
            .try_get::<String, _>("visibility")
            .unwrap_or_else(|_| "private".to_string()),
        start_at_time: row.get::<i64, _>("start_at_time") != 0,
        end_at_scheduled_time: row.get::<i64, _>("end_at_scheduled_time") != 0,
        cancel_message: row.get("cancel_message"),
        actual_started_at: row.get("actual_started_at"),
        actual_ended_at: row.get("actual_ended_at"),
        final_text: row.get("final_text"),
        final_text_published: row.get::<i64, _>("final_text_published") != 0,
        replay_public: row.get::<i64, _>("replay_public") != 0,
        show_spectator_count: row.get::<i64, _>("show_spectator_count") != 0,
        log_id: row.get("log_id"),
        text_id: row.try_get::<Option<String>, _>("text_id").unwrap_or(None),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        trashed_at: row.get("trashed_at"),
        state_before_trash: row.get("state_before_trash"),
        trashed_by_parent_id: row
            .try_get::<Option<String>, _>("trashed_by_parent_id")
            .unwrap_or(None),
    })
}

/// Ensure the linked text (and its parent work) is neither deleted nor trashed.
/// A child object cannot live outside the trash while its editorial parent is in
/// the trash (spec §6/§7).
pub async fn ensure_linked_text_available(
    pool: &SqlitePool,
    text_id: Option<&str>,
) -> Result<(), PerformanceError> {
    let Some(tid) = text_id.filter(|s| !s.trim().is_empty()) else {
        return Ok(());
    };
    let text = crate::editorial_store::get_text(pool, tid)
        .await
        .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?
        .ok_or_else(|| PerformanceError::InvalidInput("linked text not found".into()))?;
    if text.deleted_at.is_some() {
        return Err(PerformanceError::Conflict("linked text is in trash".into()));
    }
    let work = crate::editorial_store::get_work(pool, &text.work_id)
        .await
        .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?
        .ok_or_else(|| PerformanceError::InvalidInput("linked work not found".into()))?;
    if work.deleted_at.is_some() {
        return Err(PerformanceError::Conflict(
            "linked text's parent work is in trash".into(),
        ));
    }
    Ok(())
}

pub async fn create_performance(
    pool: &SqlitePool,
    input: CreatePerformanceInput,
) -> Result<Performance, PerformanceError> {
    ensure_linked_text_available(pool, input.text_id.as_deref()).await?;
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err(PerformanceError::InvalidInput("title is required".into()));
    }
    let description = input.description.unwrap_or_default();
    let planned_start_at = input
        .planned_start_at
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref s) = planned_start_at {
        parse_time(s)?;
    }
    let planned_duration_seconds = match input.planned_duration_minutes {
        Some(m) if m > 0 => Some(m * 60),
        Some(_) => {
            return Err(PerformanceError::InvalidInput(
                "planned_duration_minutes must be positive".into(),
            ));
        }
        None => None,
    };
    let (target_kind, target_value) = match (input.target_kind, input.target_value) {
        (Some(t), Some(v)) if v > 0 => (Some(t), Some(v)),
        (None, None) => (None, None),
        (Some(_), Some(_)) => {
            return Err(PerformanceError::InvalidInput(
                "target_value must be positive".into(),
            ));
        }
        _ => {
            return Err(PerformanceError::InvalidInput(
                "target_kind and target_value must be set together".into(),
            ));
        }
    };
    let end_at_scheduled_time = input.end_at_scheduled_time.unwrap_or(false);
    if end_at_scheduled_time && (planned_start_at.is_none() || planned_duration_seconds.is_none()) {
        return Err(PerformanceError::InvalidInput(
            "end_at_scheduled_time requires planned_start_at and duration".into(),
        ));
    }
    let status = if input.scheduled.unwrap_or(false) {
        PerformanceStatus::Scheduled
    } else {
        PerformanceStatus::Draft
    };
    let id = Uuid::new_v4().to_string();
    let log_id = format!("performance-{id}");
    let now = now_rfc3339();
    let show_spectator_count = input.show_spectator_count.unwrap_or(true);
    let published_flag = input.published.unwrap_or(false);
    let start_at_time = input.start_at_time.unwrap_or(false);
    // Keep legacy `published` and editorial `visibility` columns in sync so that
    // unpublishing never leaves a performance public through the other column.
    let is_public =
        published_flag || input.visibility == Some(crate::editorial::Visibility::Public);
    let published = is_public;
    let visibility = if is_public {
        crate::editorial::Visibility::Public
    } else {
        crate::editorial::Visibility::Private
    };

    sqlx::query(
        "INSERT INTO performances (
            id,title,description,status,planned_start_at,planned_duration_seconds,
            target_kind,target_value,published,start_at_time,end_at_scheduled_time,
            cancel_message,actual_started_at,actual_ended_at,final_text,final_text_published,
            replay_public,show_spectator_count,log_id,created_at,updated_at,trashed_at,state_before_trash,visibility,text_id
        ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,NULL,NULL,NULL,NULL,0,0,?12,?13,?14,?14,NULL,NULL,?15,?16)"
    )
    .bind(&id)
    .bind(&title)
    .bind(&description)
    .bind(status.as_str())
    .bind(&planned_start_at)
    .bind(planned_duration_seconds)
    .bind(target_kind.map(|t| t.as_str()))
    .bind(target_value)
    .bind(if published { 1i64 } else { 0i64 })
    .bind(if start_at_time { 1i64 } else { 0i64 })
    .bind(if end_at_scheduled_time { 1i64 } else { 0i64 })
    .bind(if show_spectator_count { 1i64 } else { 0i64 })
    .bind(&log_id)
    .bind(&now)
    .bind(visibility.as_str())
    .bind(&input.text_id)
    .execute(pool)
    .await?;

    get_performance(pool, &id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

pub async fn get_performance(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<Performance>, PerformanceError> {
    let row = sqlx::query("SELECT * FROM performances WHERE id = ?1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(row_to_performance(r)?)),
        None => Ok(None),
    }
}

pub async fn get_performance_by_log_id(
    pool: &SqlitePool,
    log_id: &str,
) -> Result<Option<Performance>, PerformanceError> {
    let row = sqlx::query("SELECT * FROM performances WHERE log_id = ?1")
        .bind(log_id)
        .fetch_optional(pool)
        .await?;
    match row {
        Some(r) => Ok(Some(row_to_performance(r)?)),
        None => Ok(None),
    }
}

/// Whether a performance's public/replay surfaces may be viewed anonymously.
pub fn is_public_performance(p: &Performance) -> bool {
    p.status != PerformanceStatus::Trashed && (p.published || p.visibility == "public")
}

/// Whether the given viewer may read a performance's log/API/WS replay.
/// Public performances are readable by anyone; private ones require an active author session.
pub async fn can_view_performance(
    pool: &SqlitePool,
    p: &Performance,
    auth_token: Option<&str>,
) -> Result<bool, PerformanceError> {
    // Trashed performances are managed from /author/trash and never served via
    // public pages, log/replay APIs or WebSockets (consistent with WS handling).
    if p.status == PerformanceStatus::Trashed {
        return Ok(false);
    }
    if is_public_performance(p) {
        return Ok(true);
    }
    if let Some(token) = auth_token {
        return Ok(crate::auth::user_from_token(pool, token)
            .await
            .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?
            .is_some());
    }
    Ok(false)
}

pub async fn list_performances(pool: &SqlitePool) -> Result<Vec<Performance>, PerformanceError> {
    let rows = sqlx::query("SELECT * FROM performances ORDER BY created_at DESC")
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(row_to_performance).collect()
}

pub async fn list_public_performances_for_text(
    pool: &SqlitePool,
    text_id: &str,
) -> Result<Vec<Performance>, PerformanceError> {
    let rows = sqlx::query(
        "SELECT * FROM performances WHERE text_id = ?1 AND status != 'trashed' AND (published = 1 OR visibility = 'public') ORDER BY created_at DESC",
    )
    .bind(text_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_performance).collect()
}

pub async fn start_performance(
    pool: &SqlitePool,
    id: &str,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    match perf.status {
        PerformanceStatus::Draft | PerformanceStatus::Scheduled => {}
        s => {
            return Err(PerformanceError::InvalidTransition {
                from: s,
                to: PerformanceStatus::Active,
            });
        }
    }
    ensure_linked_text_available(pool, perf.text_id.as_deref()).await?;
    let active_count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM performances WHERE status = 'active'")
            .fetch_one(pool)
            .await?;
    if active_count.0 > 0 {
        return Err(PerformanceError::Conflict(
            "another performance is already active".into(),
        ));
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE performances SET status='active', actual_started_at=COALESCE(actual_started_at, ?1), updated_at=?1 WHERE id=?2 AND status IN ('draft','scheduled')",
    )
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::Conflict(
            "performance state changed concurrently".into(),
        ));
    }
    // Emit editor.start marker if log is empty.
    let seq = crate::events::store::next_seq(pool, &perf.log_id)
        .await
        .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
    if seq == 0 {
        let event = crate::events::model::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq: 0,
            t_ms: 0,
            client_ts_ms: None,
            kind: crate::events::model::EventKind::EditorStart,
            payload: crate::events::model::EventPayload::EditorStart,
        };
        let _ = crate::events::store::append_event(pool, &perf.log_id, &event).await;
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

pub async fn end_performance(pool: &SqlitePool, id: &str) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    if perf.status != PerformanceStatus::Active {
        return Err(PerformanceError::InvalidTransition {
            from: perf.status,
            to: PerformanceStatus::Completed,
        });
    }
    // Emit editor.end marker (idempotent enough for retries: only if last isn't already end).
    let last = crate::events::store::read_events(pool, &perf.log_id)
        .await
        .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
    let already_ended = matches!(
        last.last().map(|e| &e.payload),
        Some(crate::events::model::EventPayload::EditorEnd)
    );
    if !already_ended {
        let seq = last.last().map(|e| e.seq + 1).unwrap_or(0);
        let end_event = crate::events::model::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq,
            t_ms: 0,
            client_ts_ms: None,
            kind: crate::events::model::EventKind::EditorEnd,
            payload: crate::events::model::EventPayload::EditorEnd,
        };
        let _ = crate::events::store::append_event(pool, &perf.log_id, &end_event).await;
    }

    let final_text = compute_final_text(pool, &perf.log_id).await?;

    // If performance is linked to a text, create a revision only when content changed.
    if let Some(text_id) = perf.text_id.as_deref() {
        let current = crate::editorial_store::get_text(pool, text_id)
            .await
            .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
        let changed = match current.and_then(|t| t.current_revision_id) {
            Some(rev_id) => {
                let rev = crate::editorial_store::get_revision(pool, &rev_id)
                    .await
                    .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
                match rev {
                    Some(r) => r.content_text != final_text,
                    None => true,
                }
            }
            None => true,
        };
        if changed {
            crate::editorial_store::create_revision(
                pool,
                text_id,
                &final_text,
                crate::editorial::RevisionSource::Performance,
                Some(&perf.id),
                None,
            )
            .await
            .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
        }
    }

    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE performances SET status='completed', actual_ended_at=?1, updated_at=?1, final_text=?2 WHERE id=?3 AND status='active'",
    )
    .bind(&now)
    .bind(&final_text)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::Conflict(
            "performance state changed concurrently".into(),
        ));
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

pub async fn cancel_performance(
    pool: &SqlitePool,
    id: &str,
    message: Option<String>,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    match perf.status {
        PerformanceStatus::Scheduled | PerformanceStatus::Draft => {}
        s => {
            return Err(PerformanceError::InvalidTransition {
                from: s,
                to: PerformanceStatus::Cancelled,
            });
        }
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE performances SET status='cancelled', cancel_message=?1, updated_at=?2 WHERE id=?3 AND status IN ('draft','scheduled')"
    ).bind(message).bind(&now).bind(id).execute(pool).await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::Conflict(
            "performance state changed concurrently".into(),
        ));
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

pub async fn trash_performance(
    pool: &SqlitePool,
    id: &str,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    let before = perf.status;
    let to = PerformanceStatus::Trashed;
    if !before.can_transition_to(to) {
        return Err(PerformanceError::InvalidTransition { from: before, to });
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE performances SET status='trashed', trashed_at=?1, state_before_trash=?2, trashed_by_parent_id=NULL, updated_at=?1 WHERE id=?3 AND status=?4"
    ).bind(&now).bind(before.as_str()).bind(id).bind(before.as_str()).execute(pool).await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::Conflict(
            "performance state changed concurrently".into(),
        ));
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

/// Permanently delete a trashed performance.
///
/// Spec §7.5: a surviving revision must not be silently deleted merely because
/// its originating performance was permanently deleted. Its provenance link is
/// detached instead; the revision's content and publication preference remain.
pub async fn purge_performance(pool: &SqlitePool, id: &str) -> Result<(), PerformanceError> {
    let mut tx = pool.begin().await?;
    let log_id: Option<String> =
        sqlx::query_scalar("SELECT log_id FROM performances WHERE id=?1 AND status='trashed'")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(log_id) = log_id else {
        return Err(PerformanceError::NotFound);
    };
    // Detach provenance on revisions that survived this performance before deleting it.
    sqlx::query("UPDATE revisions SET performance_id=NULL WHERE performance_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let res = sqlx::query("DELETE FROM performances WHERE id=?1 AND status='trashed'")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::NotFound);
    }
    // Remove the performance's event log, snapshots and performance-specific subscriptions.
    sqlx::query("DELETE FROM event_log_events WHERE log_id=?1")
        .bind(&log_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM performance_snapshots WHERE log_id=?1")
        .bind(&log_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM subscriptions WHERE performance_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn restore_performance(
    pool: &SqlitePool,
    id: &str,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    if perf.status != PerformanceStatus::Trashed {
        return Err(PerformanceError::InvalidTransition {
            from: perf.status,
            to: PerformanceStatus::Draft,
        });
    }
    if perf.trashed_by_parent_id.is_some() {
        return Err(PerformanceError::Conflict(
            "performance was trashed with its parent text; restore the parent first".into(),
        ));
    }
    ensure_linked_text_available(pool, perf.text_id.as_deref()).await?;
    let target = perf
        .state_before_trash
        .clone()
        .and_then(|s| PerformanceStatus::parse(&s))
        .unwrap_or(PerformanceStatus::Draft);
    if !PerformanceStatus::Trashed.can_transition_to(target) {
        return Err(PerformanceError::InvalidTransition {
            from: PerformanceStatus::Trashed,
            to: target,
        });
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE performances SET status=?1, trashed_at=NULL, state_before_trash=NULL, trashed_by_parent_id=NULL, updated_at=?2 WHERE id=?3 AND status='trashed'"
    ).bind(target.as_str()).bind(&now).bind(id).execute(pool).await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::Conflict(
            "performance state changed concurrently".into(),
        ));
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

pub async fn set_published(
    pool: &SqlitePool,
    id: &str,
    published: bool,
) -> Result<Performance, PerformanceError> {
    let now = now_rfc3339();
    let visibility = if published { "public" } else { "private" };
    let res = sqlx::query(
        "UPDATE performances SET published=?1, visibility=?2, updated_at=?3 WHERE id=?4",
    )
    .bind(if published { 1i64 } else { 0i64 })
    .bind(visibility)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::NotFound);
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

pub async fn get_active_performance(
    pool: &SqlitePool,
) -> Result<Option<Performance>, PerformanceError> {
    let row = sqlx::query(
        "SELECT * FROM performances WHERE status='active' ORDER BY actual_started_at DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    match row {
        Some(r) => Ok(Some(row_to_performance(r)?)),
        None => Ok(None),
    }
}

pub async fn next_scheduled_performance(
    pool: &SqlitePool,
) -> Result<Option<Performance>, PerformanceError> {
    // Public-facing selection; caller may still apply stricter policy.
    let row = sqlx::query("SELECT * FROM performances WHERE status='scheduled' AND (published=1 OR visibility='public') ORDER BY COALESCE(planned_start_at, created_at) ASC LIMIT 1")
        .fetch_optional(pool).await?;
    match row {
        Some(r) => Ok(Some(row_to_performance(r)?)),
        None => Ok(None),
    }
}

pub async fn recent_completed_performances(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<Performance>, PerformanceError> {
    let rows = sqlx::query("SELECT * FROM performances WHERE status='completed' ORDER BY COALESCE(actual_ended_at, updated_at) DESC LIMIT ?1")
        .bind(limit).fetch_all(pool).await?;
    rows.into_iter().map(row_to_performance).collect()
}

async fn compute_final_text(pool: &SqlitePool, log_id: &str) -> Result<String, PerformanceError> {
    if let Some((snap_seq, snap_text)) =
        crate::events::store::latest_snapshot(pool, log_id)
            .await
            .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?
    {
        let evs = crate::events::store::read_events_from(pool, log_id, snap_seq as i64 + 1)
            .await
            .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
        let mut state = crate::events::state::DocumentState::new();
        state.text = snap_text;
        // Cursor/selection not stored in snapshot; final text does not depend on them.
        if let Ok(state) = crate::events::state::replay_from(state, &evs, Some(snap_seq + 1)) {
            return Ok(state.text);
        }
        // fall through to full replay
    }

    let evs = crate::events::store::read_events(pool, log_id)
        .await
        .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
    match crate::events::state::replay(&evs) {
        Ok(state) => Ok(state.text),
        Err(_) => {
            tracing::warn!(
                log_id,
                "strict replay failed; using best-effort replay for final text"
            );
            Ok(crate::events::state::replay_best_effort(&evs).text)
        }
    }
}

pub async fn complete_expired_performances(pool: &SqlitePool) -> Result<u64, PerformanceError> {
    let now = now_rfc3339();
    // End performances whose planned end (start + duration) has passed and end_at_scheduled_time is set.
    let rows = sqlx::query(
        "SELECT id, planned_start_at, planned_duration_seconds FROM performances
         WHERE status='active' AND end_at_scheduled_time=1 AND planned_start_at IS NOT NULL AND planned_duration_seconds IS NOT NULL"
    )
    .fetch_all(pool)
    .await?;
    let mut count = 0u64;
    let now_dt = OffsetDateTime::parse(&now, &Rfc3339).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    for row in rows {
        use sqlx::Row;
        let id: String = row.get("id");
        let start: String = row.get("planned_start_at");
        let dur: i64 = row.get("planned_duration_seconds");
        let Ok(start_dt) = OffsetDateTime::parse(&start, &Rfc3339) else {
            continue;
        };
        let end_dt = start_dt + Duration::seconds(dur);
        if now_dt < end_dt {
            continue;
        }
        // Reuse normal end path so we emit editor.end, compute final text, and create
        // a linked revision when needed.
        match end_performance(pool, &id).await {
            Ok(_) => count += 1,
            Err(PerformanceError::InvalidTransition { .. })
            | Err(PerformanceError::Conflict(_)) => {
                // Likely raced with manual end; ignore.
            }
            Err(e) => return Err(e),
        }
    }
    Ok(count)
}

pub async fn list_active_performances(
    pool: &SqlitePool,
) -> Result<Vec<Performance>, PerformanceError> {
    let rows = sqlx::query("SELECT * FROM performances WHERE status='active'")
        .fetch_all(pool)
        .await?;
    rows.into_iter().map(row_to_performance).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::performance::CreatePerformanceInput;

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn final_text_matches_deterministic_replay_harness() {
        let pool = test_pool().await;
        let log_id = "harness-perf";
        crate::events::replay_harness::seed(&pool, log_id).await;
        assert_eq!(
            compute_final_text(&pool, log_id).await.unwrap(),
            crate::events::replay_harness::FINAL_TEXT
        );
        crate::events::replay_harness::assert_converges(
            &pool,
            log_id,
            crate::events::replay_harness::FINAL_TEXT,
        )
        .await;
    }

    #[tokio::test]
    async fn create_start_end_performance() {
        let pool = test_pool().await;
        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "Test".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(p.status, PerformanceStatus::Draft);

        let started = start_performance(&pool, &p.id).await.unwrap();
        assert_eq!(started.status, PerformanceStatus::Active);

        let ended = end_performance(&pool, &p.id).await.unwrap();
        assert_eq!(ended.status, PerformanceStatus::Completed);

        let events = crate::events::store::read_events(&pool, &ended.log_id)
            .await
            .unwrap();
        assert!(
            events
                .iter()
                .any(|e| matches!(e.payload, crate::events::model::EventPayload::EditorStart))
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e.payload, crate::events::model::EventPayload::EditorEnd))
        );
    }

    #[tokio::test]
    async fn end_performance_creates_revision_for_linked_text() {
        let pool = test_pool().await;
        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "Perf text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();
        let _ = work;
        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "Perf".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let started = start_performance(&pool, &p.id).await.unwrap();
        let _ended = end_performance(&pool, &started.id).await.unwrap();
        let revs = crate::editorial_store::list_revisions_for_text(&pool, &text.id, false)
            .await
            .unwrap();
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].source.as_str(), "performance");
        assert_eq!(revs[0].performance_id.as_deref(), Some(p.id.as_str()));
        assert!(revs[0].is_current);
    }

    #[tokio::test]
    async fn complete_expired_performance_uses_end_path_and_creates_revision() {
        let pool = test_pool().await;
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "Perf text",
            "",
            crate::editorial::Visibility::Public,
        )
        .await
        .unwrap();

        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "Perf".into(),
                description: None,
                planned_start_at: Some("2000-01-01T10:00:00Z".into()),
                planned_duration_minutes: Some(1),
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: Some(true),
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let _started = start_performance(&pool, &p.id).await.unwrap();

        let n = complete_expired_performances(&pool).await.unwrap();
        assert_eq!(n, 1);

        let ended = get_performance(&pool, &p.id).await.unwrap().unwrap();
        assert_eq!(ended.status, PerformanceStatus::Completed);
        assert!(ended.actual_ended_at.is_some());

        let revs = crate::editorial_store::list_revisions_for_text(&pool, &text.id, false)
            .await
            .unwrap();
        assert_eq!(revs.len(), 1);
        assert_eq!(revs[0].source.as_str(), "performance");
        assert_eq!(revs[0].performance_id.as_deref(), Some(p.id.as_str()));
    }

    #[tokio::test]
    async fn cancel_scheduled_performance() {
        let pool = test_pool().await;
        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "Sched".into(),
                description: None,
                planned_start_at: Some("2099-01-01T10:00:00Z".into()),
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(true),
                text_id: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(p.status, PerformanceStatus::Scheduled);
        let cancelled = cancel_performance(&pool, &p.id, Some("rain".into()))
            .await
            .unwrap();
        assert_eq!(cancelled.status, PerformanceStatus::Cancelled);
        assert_eq!(cancelled.cancel_message.as_deref(), Some("rain"));
        // cannot cancel completed/active-already-cancelled etc.
        assert!(cancel_performance(&pool, &p.id, None).await.is_err());
    }

    #[tokio::test]
    async fn trash_and_restore_performance() {
        let pool = test_pool().await;
        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "T".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let trashed = trash_performance(&pool, &p.id).await.unwrap();
        assert_eq!(trashed.status, PerformanceStatus::Trashed);
        assert_eq!(trashed.state_before_trash.as_deref(), Some("draft"));
        let restored = restore_performance(&pool, &p.id).await.unwrap();
        assert_eq!(restored.status, PerformanceStatus::Draft);
    }

    #[tokio::test]
    async fn final_text_uses_snapshot_when_present() {
        let pool = test_pool().await;
        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "Snap".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: Some(false),
                text_id: None,
            },
        )
        .await
        .unwrap();
        let started = start_performance(&pool, &p.id).await.unwrap();
        // simulate prior snapshot at seq 0 (after editor_start) with text "Hello"
        crate::events::store::save_snapshot(&pool, &started.log_id, 0, 0, "Hello")
            .await
            .unwrap();
        // append an insert after snapshot
        let ev = crate::events::model::EventEnvelope {
            event_id: "e1".into(),
            schema_version: 2,
            seq: 1,
            t_ms: 1,
            client_ts_ms: None,
            kind: crate::events::model::EventKind::TextInsert,
            payload: crate::events::model::EventPayload::TextInsert {
                pos: 5,
                text: " world".into(),
            },
        };
        crate::events::store::append_event(&pool, &started.log_id, &ev)
            .await
            .unwrap();
        // update next seq tracking not needed for compute_final_text
        let ended = end_performance(&pool, &p.id).await.unwrap();
        assert_eq!(ended.final_text.as_deref(), Some("Hello world"));
    }

    #[tokio::test]
    async fn cannot_start_two_active_performances() {
        let pool = test_pool().await;
        let a = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "A".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();
        let b = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "B".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();
        start_performance(&pool, &a.id).await.unwrap();
        let err = start_performance(&pool, &b.id).await.unwrap_err();
        assert!(matches!(err, PerformanceError::Conflict(_)));
    }

    #[tokio::test]
    async fn purge_performance_preserves_surviving_revision_and_detaches_provenance() {
        let pool = test_pool().await;
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let perf = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "P".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let rev = crate::editorial_store::create_revision(
            &pool,
            &text.id,
            "hello",
            crate::editorial::RevisionSource::Performance,
            Some(&perf.id),
            None,
        )
        .await
        .unwrap();
        crate::events::store::append_event(
            &pool,
            &perf.log_id,
            &crate::events::EventEnvelope {
                event_id: "e1".into(),
                schema_version: 2,
                seq: 1,
                t_ms: 1,
                client_ts_ms: None,
                kind: crate::events::EventKind::EditorStart,
                payload: crate::events::EventPayload::EditorStart,
            },
        )
        .await
        .unwrap();
        assert!(purge_performance(&pool, &perf.id).await.is_err());
        trash_performance(&pool, &perf.id).await.unwrap();
        purge_performance(&pool, &perf.id).await.unwrap();

        let surviving = crate::editorial_store::get_revision(&pool, &rev.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(surviving.content_text, "hello");
        assert_eq!(surviving.performance_id, None);
        let events: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM event_log_events WHERE log_id=?1")
                .bind(&perf.log_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(events, 0);
    }

    #[tokio::test]
    async fn trash_text_trashes_associated_performance_and_purge_removes_only_trashed_subtree() {
        let pool = test_pool().await;
        let (_work, text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "T",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let (_w2, other_text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "Other",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let input = |title: &str, tid: &str| CreatePerformanceInput {
            title: title.into(),
            description: None,
            planned_start_at: None,
            planned_duration_minutes: None,
            target_kind: None,
            target_value: None,
            published: Some(false),
            visibility: None,
            start_at_time: None,
            end_at_scheduled_time: None,
            show_spectator_count: None,
            scheduled: None,
            text_id: Some(tid.to_string()),
        };
        let perf = create_performance(&pool, input("P", &text.id))
            .await
            .unwrap();
        let other_perf = create_performance(&pool, input("P-other", &other_text.id))
            .await
            .unwrap();

        // Spec §7.2: moving text to trash also moves its associated performances.
        crate::editorial_store::trash_text(&pool, &text.id)
            .await
            .unwrap();
        let trashed = get_performance(&pool, &perf.id).await.unwrap().unwrap();
        assert_eq!(trashed.status, PerformanceStatus::Trashed);

        // Purging the trashed text permanently deletes its trashed performance,
        // while unrelated performances on other texts are untouched.
        crate::editorial_store::purge_text(&pool, &text.id)
            .await
            .unwrap();
        assert!(get_performance(&pool, &perf.id).await.unwrap().is_none());
        let surviving = get_performance(&pool, &other_perf.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(surviving.text_id.as_deref(), Some(other_text.id.as_str()));
        assert_eq!(surviving.status, PerformanceStatus::Draft);
    }
}
