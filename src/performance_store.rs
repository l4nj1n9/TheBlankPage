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
    if start_at_time && planned_start_at.is_none() {
        return Err(PerformanceError::InvalidInput(
            "start_at_time requires a planned start time".into(),
        ));
    }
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

/// Whether a performance's public pages are visible (non-trashed and published/public).
pub fn is_public_performance(p: &Performance) -> bool {
    p.status != PerformanceStatus::Trashed && (p.published || p.visibility == "public")
}

/// Public (non-author) visibility of the final text (v1 §9.4). Active current text
/// follows the performance's own visibility; only completed performances use
/// `final_text_published`.
pub fn final_text_publicly_visible(p: &Performance) -> bool {
    is_public_performance(p) && (p.status != PerformanceStatus::Completed || p.final_text_published)
}

/// Public (non-author) visibility of the event log / replay (v1 §9.4). Live
/// spectating of an active performance follows the performance's own visibility;
/// only completed performances use `replay_public`.
pub fn replay_publicly_visible(p: &Performance) -> bool {
    is_public_performance(p) && (p.status != PerformanceStatus::Completed || p.replay_public)
}

async fn has_author_session(
    pool: &SqlitePool,
    auth_token: Option<&str>,
) -> Result<bool, PerformanceError> {
    let Some(token) = auth_token else {
        return Ok(false);
    };
    crate::auth::user_from_token(pool, token)
        .await
        .map(|u| u.is_some())
        .map_err(|e| PerformanceError::InvalidInput(e.to_string()))
}

/// May this viewer read the final/current text page and full final text?
/// An active author session always may (for non-trashed performances); anonymous
/// viewers are subject to `final_text_publicly_visible` (v1 §9.4 + §6).
pub async fn can_view_performance_text(
    pool: &SqlitePool,
    p: &Performance,
    auth_token: Option<&str>,
) -> Result<bool, PerformanceError> {
    if p.status == PerformanceStatus::Trashed {
        return Ok(false);
    }
    if p.status == PerformanceStatus::Completed && !p.final_text_published {
        return has_author_session(pool, auth_token).await;
    }
    can_view_performance(pool, p, auth_token).await
}

/// May this viewer read the event log, snapshots, replay page or spectator WS?
/// An active author session always may (for non-trashed performances); anonymous
/// viewers are subject to `replay_publicly_visible` (v1 §9.4 + §6).
pub async fn can_view_performance_replay(
    pool: &SqlitePool,
    p: &Performance,
    auth_token: Option<&str>,
) -> Result<bool, PerformanceError> {
    if p.status == PerformanceStatus::Trashed {
        return Ok(false);
    }
    if p.status == PerformanceStatus::Completed && !p.replay_public {
        return has_author_session(pool, auth_token).await;
    }
    can_view_performance(pool, p, auth_token).await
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
            client_seq: None,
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
    // Emit editor.end marker with an authoritative, monotonic t_ms measured from
    // actual_started_at (never t_ms=0 on non-empty logs, which would reset durationMs).
    for _ in 0..3 {
        let last = crate::events::store::read_events(pool, &perf.log_id)
            .await
            .map_err(|e| PerformanceError::InvalidInput(e.to_string()))?;
        let already_ended = matches!(
            last.last().map(|e| &e.payload),
            Some(crate::events::model::EventPayload::EditorEnd)
        );
        if already_ended {
            break;
        }
        let seq = last.last().map(|e| e.seq + 1).unwrap_or(0);
        let last_t_ms = last.last().map(|e| e.t_ms).unwrap_or(0);
        let t_ms = elapsed_ms_since_start(perf.actual_started_at.as_deref())
            .unwrap_or(last_t_ms)
            .max(last_t_ms);
        let end_event = crate::events::model::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq,
            t_ms,
            client_ts_ms: None,
            client_seq: None,
            kind: crate::events::model::EventKind::EditorEnd,
            payload: crate::events::model::EventPayload::EditorEnd,
        };
        match crate::events::store::append_event(pool, &perf.log_id, &end_event).await {
            Ok(true) => break,
            Ok(false) => break, // concurrent writer with same event_id: already persisted
            Err(e) => {
                let msg = e.to_string();
                if msg.contains("event_log_events.seq") {
                    continue;
                }
                return Err(PerformanceError::InvalidInput(msg));
            }
        }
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
    // Default on completion (v1 §5.3): both final text and replay are available
    // to the public when the performance itself is public; the author can then
    // turn either off independently (v1 §9.4).
    let res = sqlx::query(
        "UPDATE performances SET status='completed', actual_ended_at=?1, updated_at=?1, final_text=?2, final_text_published=1, replay_public=1 WHERE id=?3 AND status='active'",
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
    if let Err(err) = crate::perf_metrics::record_final_sample(
        pool,
        id,
        &final_text,
        perf.actual_started_at.as_deref(),
        &now,
    )
    .await
    {
        tracing::warn!(%err, performance_id = %id, "failed to record final performance sample");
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
    sqlx::query("DELETE FROM performance_samples WHERE performance_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM spectator_visits WHERE performance_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM performance_metrics_totals WHERE performance_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Load configured trash retention periods in days `(since_trash, relative_to_planned)`.
pub async fn load_trash_retention_days(pool: &SqlitePool) -> Result<(i64, i64), PerformanceError> {
    let row = sqlx::query_as::<_, (i64, i64)>(
        "SELECT trash_retention_days, trash_planned_retention_days FROM site_settings WHERE id=1",
    )
    .fetch_optional(pool)
    .await?;
    Ok(row.unwrap_or((30, 30)))
}

/// Automatic permanent deletion of expired trashed performances (v1 §9.3).
///
/// Only independently trashed performances (`trashed_by_parent_id IS NULL`) are
/// eligible: cascade-trashed descendants follow their parent text/work lifecycle
/// (active spec §7.2/§7.4). A performance is purged only strictly after the LATER
/// of `trashed_at + since_trash` and `planned_start_at + relative_to_planned`
/// (when `planned_start_at` is set; otherwise only the trash-age threshold applies).
/// Surviving revisions are detached, never deleted (§7.5, handled by `purge_performance`).
pub async fn purge_expired_trashed_performances_at(
    pool: &SqlitePool,
    now: OffsetDateTime,
) -> Result<Vec<String>, PerformanceError> {
    let (days_since_trash, days_after_planned) = load_trash_retention_days(pool).await?;
    let rows = sqlx::query_as::<_, (String, String, Option<String>)>(
        "SELECT id, trashed_at, planned_start_at FROM performances WHERE status='trashed' AND trashed_at IS NOT NULL AND trashed_by_parent_id IS NULL",
    )
    .fetch_all(pool)
    .await?;
    let mut purged = Vec::new();
    for (id, trashed_at, planned_start_at) in rows {
        let Ok(trashed_dt) = OffsetDateTime::parse(&trashed_at, &Rfc3339) else {
            continue;
        };
        let mut threshold = trashed_dt + Duration::days(days_since_trash.max(0));
        if let Some(t2) = planned_start_at
            .as_deref()
            .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
            .map(|dt| dt + Duration::days(days_after_planned.max(0)))
        {
            if t2 > threshold {
                threshold = t2;
            }
        }
        if now <= threshold {
            continue;
        }
        match purge_performance(pool, &id).await {
            Ok(()) => purged.push(id),
            // Raced with manual restore/purge.
            Err(PerformanceError::NotFound) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(purged)
}

pub async fn purge_expired_trashed_performances(
    pool: &SqlitePool,
) -> Result<Vec<String>, PerformanceError> {
    purge_expired_trashed_performances_at(pool, OffsetDateTime::now_utc()).await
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

/// Fields editable on a future performance's edit page (spec v1 §9.1).
pub struct UpdatePerformanceInput {
    pub title: String,
    pub description: String,
    pub planned_start_at: Option<String>,
    pub planned_duration_minutes: Option<i64>,
    pub target_kind: Option<TargetKind>,
    pub target_value: Option<i64>,
    pub start_at_time: bool,
    pub end_at_scheduled_time: bool,
    pub show_spectator_count: bool,
    pub published: bool,
    pub visibility_public: bool,
}

/// Why a performance can no longer be edited via the edit page, or `None` if editable.
/// Per spec v1 §9.1: only `draft`/`scheduled` performances may be edited, and only
/// until their planned start time has passed. Drafts without a planned start remain editable.
pub fn edit_block_reason(perf: &Performance, now: OffsetDateTime) -> Option<String> {
    if !matches!(
        perf.status,
        PerformanceStatus::Draft | PerformanceStatus::Scheduled
    ) {
        return Some(format!(
            "performances with status '{}' cannot be edited",
            perf.status.as_str()
        ));
    }
    if let Some(ref planned) = perf.planned_start_at {
        match parse_time(planned) {
            Ok(dt) => {
                if now >= dt {
                    return Some(
                        "planned start time has passed; this performance can no longer be edited"
                            .into(),
                    );
                }
            }
            Err(_) => return Some("planned start time is invalid".into()),
        }
    }
    None
}

pub async fn update_scheduled_performance(
    pool: &SqlitePool,
    id: &str,
    input: UpdatePerformanceInput,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    if let Some(reason) = edit_block_reason(&perf, OffsetDateTime::now_utc()) {
        return Err(PerformanceError::Conflict(reason));
    }

    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err(PerformanceError::InvalidInput("title is required".into()));
    }
    let planned_start_at = input
        .planned_start_at
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let dt = parse_time(&s)?;
            dt.to_offset(time::UtcOffset::UTC)
                .format(&Rfc3339)
                .map_err(|e| PerformanceError::InvalidInput(format!("invalid datetime: {e}")))
        })
        .transpose()?;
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
    if input.start_at_time && planned_start_at.is_none() {
        return Err(PerformanceError::InvalidInput(
            "start_at_time requires a planned start time".into(),
        ));
    }
    if input.end_at_scheduled_time
        && (planned_start_at.is_none() || planned_duration_seconds.is_none())
    {
        return Err(PerformanceError::InvalidInput(
            "end_at_scheduled_time requires planned_start_at and duration".into(),
        ));
    }
    let status = if planned_start_at.is_some() {
        PerformanceStatus::Scheduled
    } else {
        PerformanceStatus::Draft
    };
    let is_public = input.published || input.visibility_public;
    let visibility_str = if is_public { "public" } else { "private" };
    let now = now_rfc3339();
    // Guard `julianday(planned_start_at)` in SQL too so a concurrent passage of planned
    // time between read and write cannot be overwritten silently.
    let res = sqlx::query(
        "UPDATE performances SET title=?1, description=?2, status=?3, planned_start_at=?4, \
         planned_duration_seconds=?5, target_kind=?6, target_value=?7, start_at_time=?8, \
         end_at_scheduled_time=?9, show_spectator_count=?10, updated_at=?11, published=?13, visibility=?14, \
         auto_start_alerted_at=CASE WHEN start_at_time != ?8 OR COALESCE(planned_start_at,'') != COALESCE(?4,'') THEN NULL ELSE auto_start_alerted_at END \
         WHERE id=?12 AND status IN ('draft','scheduled') \
         AND (planned_start_at IS NULL OR julianday(planned_start_at) > julianday('now'))",
    )
    .bind(&title)
    .bind(&input.description)
    .bind(status.as_str())
    .bind(&planned_start_at)
    .bind(planned_duration_seconds)
    .bind(target_kind.map(|t| t.as_str()))
    .bind(target_value)
    .bind(if input.start_at_time { 1i64 } else { 0i64 })
    .bind(if input.end_at_scheduled_time {
        1i64
    } else {
        0i64
    })
    .bind(if input.show_spectator_count {
        1i64
    } else {
        0i64
    })
    .bind(&now)
    .bind(id)
    .bind(if is_public { 1i64 } else { 0i64 })
    .bind(visibility_str)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(PerformanceError::Conflict(
            "performance state or planned start time changed concurrently".into(),
        ));
    }
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

/// Toggle the persistent `start_at_time` switch on a draft/scheduled performance (spec v1 §8.2).
/// Enabling requires a `planned_start_at` so "at time" is well-defined.
pub async fn set_start_at_time(
    pool: &SqlitePool,
    id: &str,
    enabled: bool,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    if !matches!(
        perf.status,
        PerformanceStatus::Draft | PerformanceStatus::Scheduled
    ) {
        return Err(PerformanceError::InvalidTransition {
            from: perf.status,
            to: PerformanceStatus::Scheduled,
        });
    }
    if enabled && perf.planned_start_at.is_none() {
        return Err(PerformanceError::InvalidInput(
            "start_at_time requires a planned start time".into(),
        ));
    }
    let now = now_rfc3339();
    sqlx::query(
        "UPDATE performances SET start_at_time=?1, auto_start_alerted_at=CASE WHEN ?1=1 THEN NULL ELSE auto_start_alerted_at END, updated_at=?2 WHERE id=?3",
    )
    .bind(if enabled { 1i64 } else { 0i64 })
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)
}

#[derive(Debug)]
pub struct ScheduledAutoStartFailure {
    pub id: String,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct DueStartReport {
    pub started: Vec<Performance>,
    pub failed: Vec<ScheduledAutoStartFailure>,
}

/// Server-side `start_at_time` execution (spec v1 §8.2): start due scheduled performances
/// whose planned start has arrived, independently of any browser window or popup opening.
///
/// - Uses `julianday(planned_start_at) <= julianday('now')` so RFC3339 strings with or
///   without fractional seconds or non-Z offsets are compared chronologically.
/// - Delegates to `start_performance`, so single-active constraint, linked text/work
///   trash availability, `actual_started_at`, and `editor.start` event emission all
///   apply exactly as for a manual start.
/// - Races with a concurrent manual start/cancel (`InvalidTransition`) or linked text
///   in trash are skipped quietly without aborting the batch or triggering alerts.
pub async fn start_due_scheduled_performances(
    pool: &SqlitePool,
) -> Result<DueStartReport, PerformanceError> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM performances \
         WHERE status='scheduled' AND start_at_time=1 AND trashed_at IS NULL \
           AND planned_start_at IS NOT NULL AND julianday(planned_start_at) <= julianday('now') \
         ORDER BY julianday(planned_start_at) ASC, rowid ASC",
    )
    .fetch_all(pool)
    .await?;

    let mut report = DueStartReport::default();
    for id in ids {
        match start_performance(pool, &id).await {
            Ok(perf) => report.started.push(perf),
            Err(PerformanceError::InvalidTransition { .. }) => {
                // Concurrent manual start / cancellation won the race.
            }
            Err(PerformanceError::Conflict(reason))
                if reason.contains("state changed concurrently") =>
            {
                // Lost a concurrent state transition; nothing to alert about.
            }
            Err(PerformanceError::Conflict(reason)) if reason.contains("in trash") => {
                // Linked text or its parent work is in the trash: skip quietly.
            }
            Err(PerformanceError::InvalidInput(reason))
                if reason.starts_with("linked text not found")
                    || reason.starts_with("linked work not found") =>
            {
                // Linked editorial item missing: skip quietly.
            }
            Err(e) => {
                let perf = get_performance(pool, &id).await.ok().flatten();
                report.failed.push(ScheduledAutoStartFailure {
                    id: id.clone(),
                    title: perf
                        .as_ref()
                        .map(|p| p.title.clone())
                        .unwrap_or_else(|| id.clone()),
                    reason: e.to_string(),
                });
            }
        }
    }
    Ok(report)
}

/// Atomically claim the one-shot alert for an auto-start / automatic window-opening failure
/// of performance `id`. Returns `true` exactly once per planned-start configuration until
/// `start_at_time` is re-enabled or `planned_start_at` is changed, preventing alert storms
/// across 5s ticks, server restarts and multiple open author tabs.
pub async fn claim_auto_start_alert(pool: &SqlitePool, id: &str) -> Result<bool, PerformanceError> {
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE performances SET auto_start_alerted_at=?1 WHERE id=?2 AND auto_start_alerted_at IS NULL",
    )
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() > 0)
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

/// Set the independent public final-text toggle on a completed performance (v1 §9.4).
pub async fn set_final_text_published(
    pool: &SqlitePool,
    id: &str,
    enabled: bool,
) -> Result<Performance, PerformanceError> {
    set_completed_flag(
        pool,
        id,
        "UPDATE performances SET final_text_published=?1, updated_at=?2 WHERE id=?3",
        enabled,
    )
    .await
}

/// Set the independent public replay toggle on a completed performance (v1 §9.4).
pub async fn set_replay_public(
    pool: &SqlitePool,
    id: &str,
    enabled: bool,
) -> Result<Performance, PerformanceError> {
    set_completed_flag(
        pool,
        id,
        "UPDATE performances SET replay_public=?1, updated_at=?2 WHERE id=?3",
        enabled,
    )
    .await
}

async fn set_completed_flag(
    pool: &SqlitePool,
    id: &str,
    sql: &'static str,
    enabled: bool,
) -> Result<Performance, PerformanceError> {
    let perf = get_performance(pool, id)
        .await?
        .ok_or(PerformanceError::NotFound)?;
    if perf.status != PerformanceStatus::Completed {
        return Err(PerformanceError::InvalidInput(
            "final text and replay visibility controls apply only to completed performances".into(),
        ));
    }
    let now = now_rfc3339();
    sqlx::query(sql)
        .bind(if enabled { 1i64 } else { 0i64 })
        .bind(&now)
        .bind(id)
        .execute(pool)
        .await?;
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

/// Currently live public performance (homepage hero #1, v1 §5.1).
pub async fn first_public_active_performance(
    pool: &SqlitePool,
) -> Result<Option<Performance>, PerformanceError> {
    let row = sqlx::query(
        "SELECT * FROM performances WHERE status='active' AND (published=1 OR visibility='public') ORDER BY COALESCE(actual_started_at, created_at) DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    row.map(row_to_performance).transpose()
}

/// Next upcoming public scheduled performance (homepage hero #2, v1 §5.1).
/// Prefers the soonest future `planned_start_at`; falls back to the earliest
/// overdue unstarted scheduled performance if none is in the future.
pub async fn next_public_scheduled_performance(
    pool: &SqlitePool,
    now: OffsetDateTime,
) -> Result<Option<Performance>, PerformanceError> {
    let rows = sqlx::query(
        "SELECT * FROM performances WHERE status='scheduled' AND (published=1 OR visibility='public') ORDER BY planned_start_at IS NULL, planned_start_at ASC, created_at ASC",
    )
    .fetch_all(pool)
    .await?;
    let perfs = rows
        .into_iter()
        .map(row_to_performance)
        .collect::<Result<Vec<_>, _>>()?;
    let future = perfs.iter().position(|p| {
        p.planned_start_at
            .as_deref()
            .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
            .is_some_and(|dt| dt >= now)
    });
    Ok(match future {
        Some(i) => perfs.into_iter().nth(i),
        None => perfs.into_iter().next(),
    })
}

/// Most recent completed public performance (homepage hero #3, v1 §5.1).
pub async fn most_recent_public_completed_performance(
    pool: &SqlitePool,
) -> Result<Option<Performance>, PerformanceError> {
    let row = sqlx::query(
        "SELECT * FROM performances WHERE status='completed' AND (published=1 OR visibility='public') ORDER BY COALESCE(actual_ended_at, updated_at) DESC LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    row.map(row_to_performance).transpose()
}

pub async fn count_public_completed_performances(
    pool: &SqlitePool,
) -> Result<i64, PerformanceError> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM performances WHERE status='completed' AND (published=1 OR visibility='public')",
    )
    .fetch_one(pool)
    .await?;
    Ok(n)
}

pub async fn list_public_completed_performances_page(
    pool: &SqlitePool,
    limit: i64,
    offset: i64,
) -> Result<Vec<Performance>, PerformanceError> {
    let rows = sqlx::query(
        "SELECT * FROM performances WHERE status='completed' AND (published=1 OR visibility='public') ORDER BY COALESCE(actual_ended_at, updated_at) DESC, id ASC LIMIT ?1 OFFSET ?2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_performance).collect()
}

/// At least one public cancelled performance has a planned date still in the future
/// (v1 §5.1 non-dismissible homepage warning, §9.2).
pub async fn has_future_public_cancelled_performance(
    pool: &SqlitePool,
    now: OffsetDateTime,
) -> Result<bool, PerformanceError> {
    let now_s = now
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM performances WHERE status='cancelled' AND (published=1 OR visibility='public') AND planned_start_at IS NOT NULL AND julianday(planned_start_at) > julianday(?1)",
    )
    .bind(&now_s)
    .fetch_one(pool)
    .await?;
    Ok(n > 0)
}

/// Public performances for the homepage upcoming agenda: non-trashed public
/// `scheduled` (including late unstarted ones) plus public `cancelled` whose
/// planned date is not in the past (v1 §5.1, §9.2). Drafts and trashed excluded.
pub async fn list_public_agenda_performances(
    pool: &SqlitePool,
    now: OffsetDateTime,
) -> Result<Vec<Performance>, PerformanceError> {
    let rows = sqlx::query(
        "SELECT * FROM performances WHERE status IN ('scheduled', 'cancelled') AND (published=1 OR visibility='public') ORDER BY planned_start_at IS NULL, planned_start_at ASC, created_at ASC",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let p = row_to_performance(row)?;
        if p.status == PerformanceStatus::Scheduled {
            out.push(p);
        } else if p.status == PerformanceStatus::Cancelled {
            let future = p
                .planned_start_at
                .as_deref()
                .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
                .is_some_and(|dt| dt >= now);
            if future {
                out.push(p);
            }
        }
    }
    Ok(out)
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

/// Milliseconds elapsed since `actual_started_at` (RFC3339), clamped at 0.
pub fn elapsed_ms_since_start(actual_started_at: Option<&str>) -> Option<u64> {
    let s = actual_started_at?;
    let start = OffsetDateTime::parse(s, &Rfc3339).ok()?;
    let delta_ms = (OffsetDateTime::now_utc() - start).whole_milliseconds();
    Some(delta_ms.max(0) as u64)
}

/// Ends active performances past their mandatory planned end (`end_at_scheduled_time = 1`).
/// Returns the newly ended performances so callers can broadcast `editor_end` over WS.
/// Performances without mandatory ending continue past planned end (v1 §10, §13).
pub async fn complete_expired_performances(
    pool: &SqlitePool,
) -> Result<Vec<Performance>, PerformanceError> {
    let now = now_rfc3339();
    // End performances whose planned end (start + duration) has passed and end_at_scheduled_time is set.
    let rows = sqlx::query(
        "SELECT id, planned_start_at, planned_duration_seconds FROM performances
         WHERE status='active' AND end_at_scheduled_time=1 AND planned_start_at IS NOT NULL AND planned_duration_seconds IS NOT NULL"
    )
    .fetch_all(pool)
    .await?;
    let mut ended = Vec::new();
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
            Ok(p) => ended.push(p),
            Err(PerformanceError::InvalidTransition { .. })
            | Err(PerformanceError::Conflict(_)) => {
                // Likely raced with manual end; ignore.
            }
            Err(e) => return Err(e),
        }
    }
    Ok(ended)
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

        let ended_perfs = complete_expired_performances(&pool).await.unwrap();
        assert_eq!(ended_perfs.len(), 1);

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
    async fn non_mandatory_overrun_is_not_auto_ended_and_editor_end_is_monotonic() {
        let pool = test_pool().await;
        // Overdue planned start 1h ago, duration 1min, but end_at_scheduled_time = false.
        let planned = (OffsetDateTime::now_utc() - Duration::hours(1))
            .format(&Rfc3339)
            .unwrap();
        let p = create_performance(
            &pool,
            CreatePerformanceInput {
                title: "Overrun".into(),
                description: None,
                planned_start_at: Some(planned),
                planned_duration_minutes: Some(1),
                target_kind: None,
                target_value: None,
                published: Some(true),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: Some(false),
                show_spectator_count: None,
                scheduled: Some(true),
                text_id: None,
            },
        )
        .await
        .unwrap();
        start_performance(&pool, &p.id).await.unwrap();
        // Insert an event far in the future of server clock to prove monotonic clamp holds.
        crate::events::store::append_event(
            &pool,
            &p.log_id,
            &crate::events::EventEnvelope {
                event_id: "future-ts".into(),
                schema_version: 2,
                seq: 1,
                t_ms: 9_999_999,
                client_ts_ms: None,
                client_seq: None,
                kind: crate::events::EventKind::TextInsert,
                payload: crate::events::EventPayload::TextInsert {
                    pos: 0,
                    text: "abc".into(),
                },
            },
        )
        .await
        .unwrap();

        let ended = complete_expired_performances(&pool).await.unwrap();
        assert!(
            ended.is_empty(),
            "non-mandatory overrun must continue past planned end"
        );
        assert_eq!(
            get_performance(&pool, &p.id).await.unwrap().unwrap().status,
            PerformanceStatus::Active
        );

        end_performance(&pool, &p.id).await.unwrap();
        let evs = crate::events::store::read_events(&pool, &p.log_id)
            .await
            .unwrap();
        let last = evs.last().unwrap();
        assert_eq!(last.kind, crate::events::EventKind::EditorEnd);
        assert_eq!(last.t_ms, 9_999_999, "editor_end t_ms must be monotonic");
        assert_eq!(last.seq, 2);
        crate::events::format::validate_log(&crate::events::EventLog::new(evs)).unwrap();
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
            client_seq: None,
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
                client_seq: None,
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

    fn perf_input(
        title: &str,
        planned_start_at: Option<String>,
        start_at_time: bool,
        scheduled: bool,
    ) -> CreatePerformanceInput {
        CreatePerformanceInput {
            title: title.into(),
            description: None,
            planned_start_at,
            planned_duration_minutes: None,
            target_kind: None,
            target_value: None,
            published: Some(true),
            visibility: Some(crate::editorial::Visibility::Public),
            start_at_time: Some(start_at_time),
            end_at_scheduled_time: None,
            show_spectator_count: None,
            scheduled: Some(scheduled),
            text_id: None,
        }
    }

    fn iso_offset(secs: i64) -> String {
        (OffsetDateTime::now_utc() + Duration::seconds(secs))
            .format(&Rfc3339)
            .unwrap()
    }

    #[tokio::test]
    async fn start_at_time_requires_planned_time_at_creation() {
        let pool = test_pool().await;
        let err = create_performance(&pool, perf_input("no-time", None, true, true))
            .await
            .unwrap_err();
        assert!(matches!(err, PerformanceError::InvalidInput(_)));
    }

    #[tokio::test]
    async fn start_due_scheduled_performances_starts_only_due_flagged_and_handles_conflicts() {
        let pool = test_pool().await;
        let due_flagged = create_performance(
            &pool,
            perf_input("due-flagged", Some(iso_offset(-120)), true, true),
        )
        .await
        .unwrap();
        let future_flagged = create_performance(
            &pool,
            perf_input("future", Some(iso_offset(3600)), true, true),
        )
        .await
        .unwrap();
        let due_unflagged = create_performance(
            &pool,
            perf_input("unflagged", Some(iso_offset(-120)), false, true),
        )
        .await
        .unwrap();
        // Draft with past planned_start_at and flag is not a scheduled performance.
        let draft_due = create_performance(
            &pool,
            perf_input("draft", Some(iso_offset(-120)), true, false),
        )
        .await
        .unwrap();

        let report = start_due_scheduled_performances(&pool).await.unwrap();
        assert_eq!(report.started.len(), 1);
        assert_eq!(report.started[0].id, due_flagged.id);
        assert!(report.failed.is_empty());

        let started = get_performance(&pool, &due_flagged.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(started.status, PerformanceStatus::Active);
        assert!(started.actual_started_at.is_some());
        let evs = crate::events::store::read_events(&pool, &started.log_id)
            .await
            .unwrap();
        assert!(
            evs.iter()
                .any(|e| e.kind == crate::events::EventKind::EditorStart),
            "auto-start emits editor.start marker"
        );

        assert_eq!(
            get_performance(&pool, &future_flagged.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Scheduled
        );
        assert_eq!(
            get_performance(&pool, &due_unflagged.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Scheduled
        );
        assert_eq!(
            get_performance(&pool, &draft_due.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Draft
        );

        // Second due performance cannot start while due_flagged is active:
        // reported as failed (author alert path), and alert claim is once-only.
        let due_2 = create_performance(
            &pool,
            perf_input("due-2", Some(iso_offset(-30)), true, true),
        )
        .await
        .unwrap();
        let report2 = start_due_scheduled_performances(&pool).await.unwrap();
        assert!(report2.started.is_empty());
        assert_eq!(report2.failed.len(), 1);
        assert_eq!(report2.failed[0].id, due_2.id);
        assert_eq!(
            get_performance(&pool, &due_2.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Scheduled
        );
        assert!(claim_auto_start_alert(&pool, &due_2.id).await.unwrap());
        assert!(!claim_auto_start_alert(&pool, &due_2.id).await.unwrap());

        // Once due_flagged ends, the overdue start_at_time performance starts on next tick
        // and failed alerting for a still-failing future retry would remain deduplicated.
        end_performance(&pool, &due_flagged.id).await.unwrap();
        let report3 = start_due_scheduled_performances(&pool).await.unwrap();
        assert_eq!(report3.started.len(), 1);
        assert_eq!(report3.started[0].id, due_2.id);
        assert!(report3.failed.is_empty());
        end_performance(&pool, &due_2.id).await.unwrap();

        // Trashed performances (or performances on trashed texts) are never auto-started.
        let (_w, t) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "trashed-text",
            "",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let mut on_t = perf_input("on-trashed-text", Some(iso_offset(-10)), true, true);
        on_t.text_id = Some(t.id.clone());
        let p_t = create_performance(&pool, on_t).await.unwrap();
        crate::editorial_store::trash_text(&pool, &t.id)
            .await
            .unwrap();
        let report4 = start_due_scheduled_performances(&pool).await.unwrap();
        assert!(report4.started.iter().all(|p| p.id != p_t.id));
        assert!(report4.failed.iter().all(|f| f.id != p_t.id));
    }

    #[tokio::test]
    async fn update_scheduled_performance_and_edit_block_reason_rules() {
        let pool = test_pool().await;
        let future = create_performance(
            &pool,
            perf_input("before", Some(iso_offset(3600)), false, true),
        )
        .await
        .unwrap();
        assert!(edit_block_reason(&future, OffsetDateTime::now_utc()).is_none());

        let new_start = iso_offset(7200);
        let updated = update_scheduled_performance(
            &pool,
            &future.id,
            UpdatePerformanceInput {
                title: "  After edit  ".into(),
                description: "new desc".into(),
                planned_start_at: Some(new_start.clone()),
                planned_duration_minutes: Some(45),
                target_kind: Some(TargetKind::Characters),
                target_value: Some(500),
                start_at_time: true,
                end_at_scheduled_time: true,
                show_spectator_count: false,
                published: true,
                visibility_public: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.title, "After edit");
        assert_eq!(updated.description, "new desc");
        assert_eq!(updated.status, PerformanceStatus::Scheduled);
        assert_eq!(updated.planned_duration_seconds, Some(45 * 60));
        assert_eq!(updated.target_kind, Some(TargetKind::Characters));
        assert_eq!(updated.target_value, Some(500));
        assert!(updated.start_at_time);
        assert!(updated.end_at_scheduled_time);
        assert!(!updated.show_spectator_count);
        assert!(updated.published);
        assert_eq!(updated.visibility, "public");

        // Clearing planned_start_at turns it back into a draft.
        let drafted = update_scheduled_performance(
            &pool,
            &future.id,
            UpdatePerformanceInput {
                title: "Draft again".into(),
                description: String::new(),
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                start_at_time: false,
                end_at_scheduled_time: false,
                show_spectator_count: true,
                published: false,
                visibility_public: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(drafted.status, PerformanceStatus::Draft);
        assert_eq!(drafted.planned_start_at, None);
        assert!(!drafted.published);
        assert_eq!(drafted.visibility, "private");

        // Validation errors leave data untouched.
        for bad in [
            UpdatePerformanceInput {
                title: "   ".into(),
                description: String::new(),
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                start_at_time: false,
                end_at_scheduled_time: false,
                show_spectator_count: true,
                published: false,
                visibility_public: false,
            },
            UpdatePerformanceInput {
                title: "valid".into(),
                description: String::new(),
                planned_start_at: Some(iso_offset(600)),
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                start_at_time: false,
                end_at_scheduled_time: true, // requires duration + start
                show_spectator_count: true,
                published: false,
                visibility_public: false,
            },
            UpdatePerformanceInput {
                title: "valid".into(),
                description: String::new(),
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                start_at_time: true, // requires planned start
                end_at_scheduled_time: false,
                show_spectator_count: true,
                published: false,
                visibility_public: false,
            },
        ] {
            assert!(
                update_scheduled_performance(&pool, &future.id, bad)
                    .await
                    .is_err()
            );
        }

        // Once planned start time has passed, editing is blocked even if status is still scheduled.
        let past = create_performance(
            &pool,
            perf_input("past", Some(iso_offset(-60)), false, true),
        )
        .await
        .unwrap();
        assert!(edit_block_reason(&past, OffsetDateTime::now_utc()).is_some());
        let err = update_scheduled_performance(
            &pool,
            &past.id,
            UpdatePerformanceInput {
                title: "too late".into(),
                description: String::new(),
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                start_at_time: false,
                end_at_scheduled_time: false,
                show_spectator_count: true,
                published: false,
                visibility_public: false,
            },
        )
        .await
        .unwrap_err();
        assert!(matches!(err, PerformanceError::Conflict(_)));
        assert_eq!(
            get_performance(&pool, &past.id)
                .await
                .unwrap()
                .unwrap()
                .title,
            "past"
        );

        // Active/completed/cancelled performances are never editable via the edit page.
        start_performance(&pool, &future.id).await.unwrap();
        assert!(
            edit_block_reason(
                &get_performance(&pool, &future.id).await.unwrap().unwrap(),
                OffsetDateTime::now_utc()
            )
            .is_some()
        );
    }

    #[tokio::test]
    async fn set_start_at_time_rules_and_alert_reset() {
        let pool = test_pool().await;
        let draft = create_performance(&pool, perf_input("draft", None, false, false))
            .await
            .unwrap();
        assert!(
            set_start_at_time(&pool, &draft.id, true).await.is_err(),
            "cannot enable start_at_time without planned start"
        );

        let sched = create_performance(
            &pool,
            perf_input("sched", Some(iso_offset(120)), true, true),
        )
        .await
        .unwrap();
        assert!(claim_auto_start_alert(&pool, &sched.id).await.unwrap());
        // Re-enabling start_at_time clears previous alert dedup marker.
        let toggled = set_start_at_time(&pool, &sched.id, true).await.unwrap();
        assert!(toggled.start_at_time);
        assert!(claim_auto_start_alert(&pool, &sched.id).await.unwrap());
        let off = set_start_at_time(&pool, &sched.id, false).await.unwrap();
        assert!(!off.start_at_time);
    }

    #[tokio::test]
    async fn independent_visibility_flags_and_viewer_permissions() {
        let pool = test_pool().await;
        crate::auth::create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author LIMIT 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        let author_token = crate::auth::create_session(&pool, &author_id)
            .await
            .unwrap();

        let p = create_performance(&pool, perf_input("past", None, false, true))
            .await
            .unwrap();
        assert!(!p.final_text_published && !p.replay_public);
        // Setters only apply to completed performances.
        assert!(set_final_text_published(&pool, &p.id, true).await.is_err());
        assert!(set_replay_public(&pool, &p.id, true).await.is_err());

        start_performance(&pool, &p.id).await.unwrap();
        let ended = end_performance(&pool, &p.id).await.unwrap();
        // Default on completion: both enabled (v1 §5.3 / §9.4).
        assert!(ended.final_text_published && ended.replay_public);

        for ftp in [false, true] {
            for rp in [false, true] {
                set_final_text_published(&pool, &p.id, ftp).await.unwrap();
                set_replay_public(&pool, &p.id, rp).await.unwrap();
                let cur = get_performance(&pool, &p.id).await.unwrap().unwrap();
                // Independence: setting one never changes the other.
                assert_eq!(cur.final_text_published, ftp);
                assert_eq!(cur.replay_public, rp);

                assert_eq!(
                    can_view_performance_text(&pool, &cur, None).await.unwrap(),
                    ftp
                );
                assert_eq!(
                    can_view_performance_replay(&pool, &cur, None)
                        .await
                        .unwrap(),
                    rp
                );
                // Author session always allowed regardless of flags.
                assert!(
                    can_view_performance_text(&pool, &cur, Some(&author_token))
                        .await
                        .unwrap()
                );
                assert!(
                    can_view_performance_replay(&pool, &cur, Some(&author_token))
                        .await
                        .unwrap()
                );
                // Invalid/expired token is not an author session.
                assert_eq!(
                    can_view_performance_replay(&pool, &cur, Some("bad-token"))
                        .await
                        .unwrap(),
                    rp
                );

                // Unpublishing the performance itself overrides both flags without
                // erasing the stored preferences; republishing restores them.
                set_published(&pool, &p.id, false).await.unwrap();
                let unpub = get_performance(&pool, &p.id).await.unwrap().unwrap();
                assert!(unpub.final_text_published == ftp && unpub.replay_public == rp);
                assert!(
                    !can_view_performance_text(&pool, &unpub, None)
                        .await
                        .unwrap()
                );
                assert!(
                    !can_view_performance_replay(&pool, &unpub, None)
                        .await
                        .unwrap()
                );
                assert!(
                    can_view_performance_text(&pool, &unpub, Some(&author_token))
                        .await
                        .unwrap()
                );
                assert!(
                    can_view_performance_replay(&pool, &unpub, Some(&author_token))
                        .await
                        .unwrap()
                );
                set_published(&pool, &p.id, true).await.unwrap();
            }
        }

        // Trashed is hidden from both anonymous and author cookies on these surfaces.
        trash_performance(&pool, &p.id).await.unwrap();
        let trashed = get_performance(&pool, &p.id).await.unwrap().unwrap();
        assert!(
            !can_view_performance_text(&pool, &trashed, Some(&author_token))
                .await
                .unwrap()
        );
        assert!(
            !can_view_performance_replay(&pool, &trashed, Some(&author_token))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn trash_retention_purge_uses_later_threshold_and_preserves_revisions() {
        use crate::editorial::{RevisionSource, Visibility};
        let pool = test_pool().await;
        // Configure 30 days since trash, 45 days after planned start.
        sqlx::query(
            "UPDATE site_settings SET trash_retention_days=30, trash_planned_retention_days=45 WHERE id=1",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(load_trash_retention_days(&pool).await.unwrap(), (30, 45));

        let base = OffsetDateTime::parse("2027-06-01T12:00:00Z", &Rfc3339).unwrap();
        let rfc = |dt: OffsetDateTime| dt.format(&Rfc3339).unwrap();

        // Helper to create a trashed performance with controlled timestamps.
        async fn trashed_at(
            pool: &SqlitePool,
            title: &str,
            planned: Option<&str>,
            trashed: OffsetDateTime,
        ) -> Performance {
            let p = create_performance(
                pool,
                perf_input(title, planned.map(str::to_string), false, true),
            )
            .await
            .unwrap();
            start_performance(pool, &p.id).await.unwrap();
            end_performance(pool, &p.id).await.unwrap();
            trash_performance(pool, &p.id).await.unwrap();
            sqlx::query("UPDATE performances SET trashed_at=?1 WHERE id=?2")
                .bind(trashed.format(&Rfc3339).unwrap())
                .bind(&p.id)
                .execute(pool)
                .await
                .unwrap();
            get_performance(pool, &p.id).await.unwrap().unwrap()
        }

        // Case A: planned far in the past -> since-trash (30d) threshold is later.
        let past_planned = rfc(base - Duration::days(200));
        let pa = trashed_at(&pool, "case-a", Some(&past_planned), base).await;

        // Case B: planned AFTER trashing -> planned+45d (trashed+55d) is later than trashed+30d.
        let later_planned = rfc(base + Duration::days(10));
        let pb = trashed_at(&pool, "case-b", Some(&later_planned), base).await;

        // Case C: no planned_start_at -> only since-trash threshold applies.
        let pc = trashed_at(&pool, "case-c", None, base).await;
        sqlx::query("UPDATE performances SET planned_start_at=NULL WHERE id=?1")
            .bind(&pc.id)
            .execute(&pool)
            .await
            .unwrap();

        // Surviving revision pointing at Case A must be detached, never deleted.
        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "Surviving text",
            "",
            Visibility::Public,
        )
        .await
        .unwrap();
        let _ = work;
        let rev = crate::editorial_store::create_revision(
            &pool,
            &text.id,
            "Surviving words",
            RevisionSource::Performance,
            Some(&pa.id),
            None,
        )
        .await
        .unwrap();
        assert_eq!(rev.performance_id.as_deref(), Some(pa.id.as_str()));

        // Event + snapshot + subscription data attached to Case C to verify cleanup.
        let ev = crate::events::EventEnvelope {
            event_id: uuid::Uuid::new_v4().to_string(),
            schema_version: 2,
            seq: 5,
            t_ms: 10,
            client_ts_ms: None,
            client_seq: None,
            kind: crate::events::EventKind::CursorMove,
            payload: crate::events::EventPayload::CursorMove { pos: 0 },
        };
        crate::events::store::append_event(&pool, &pc.log_id, &ev)
            .await
            .unwrap();
        crate::events::store::save_snapshot(&pool, &pc.log_id, 5, 10, "")
            .await
            .unwrap();

        // t = trashed_at + 30d exactly: nothing purged (strictly after later threshold).
        let t_30_exact = base + Duration::days(30);
        assert!(
            purge_expired_trashed_performances_at(&pool, t_30_exact)
                .await
                .unwrap()
                .is_empty()
        );

        // t = trashed_at + 30d + 1s: Case A and Case C purged; Case B still retained.
        let t_30_plus = t_30_exact + Duration::seconds(1);
        let mut purged = purge_expired_trashed_performances_at(&pool, t_30_plus)
            .await
            .unwrap();
        purged.sort();
        let mut expected = vec![pa.id.clone(), pc.id.clone()];
        expected.sort();
        assert_eq!(purged, expected);

        // Revision survived with performance_id detached; events/snapshots removed.
        let rev_after = crate::editorial_store::get_revision(&pool, &rev.id)
            .await
            .unwrap()
            .expect("surviving revision must never be deleted by purge");
        assert_eq!(rev_after.performance_id, None);
        assert_eq!(rev_after.content_text, "Surviving words");
        let ev_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM event_log_events WHERE log_id=?1")
                .bind(&pc.log_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(ev_count, 0);
        let snap_count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM performance_snapshots WHERE log_id=?1")
                .bind(&pc.log_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(snap_count, 0);

        // Case B: planned(=base+10d)+45d = base+55d. At exact threshold still kept.
        let t_55_exact = base + Duration::days(55);
        assert!(
            purge_expired_trashed_performances_at(&pool, t_55_exact)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(get_performance(&pool, &pb.id).await.unwrap().is_some());

        // Case D: cascade-trashed child (trashed_by_parent_id IS NOT NULL) is never
        // auto-purged by the per-performance retention job.
        let child = trashed_at(&pool, "case-d-child", None, base - Duration::days(500)).await;
        sqlx::query("UPDATE performances SET trashed_by_parent_id='parent-text-id' WHERE id=?1")
            .bind(&child.id)
            .execute(&pool)
            .await
            .unwrap();

        let t_55_plus = t_55_exact + Duration::seconds(1);
        let purged2 = purge_expired_trashed_performances_at(&pool, t_55_plus)
            .await
            .unwrap();
        assert_eq!(purged2, vec![pb.id.clone()]);
        assert!(get_performance(&pool, &child.id).await.unwrap().is_some());
    }
}
