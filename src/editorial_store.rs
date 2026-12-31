use crate::editorial::{
    EditorialError, NewRevisionDefault, Revision, RevisionSource, Text, Visibility, Work,
};
use sqlx::{Row, SqlitePool};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn parse_visibility(s: &str) -> Result<Visibility, EditorialError> {
    Visibility::parse(s)
        .ok_or_else(|| EditorialError::InvalidInput(format!("unknown visibility: {s}")))
}
fn parse_source(s: &str) -> Result<RevisionSource, EditorialError> {
    RevisionSource::parse(s)
        .ok_or_else(|| EditorialError::InvalidInput(format!("unknown source: {s}")))
}

fn row_to_work(r: sqlx::sqlite::SqliteRow) -> Result<Work, EditorialError> {
    Ok(Work {
        id: r.get("id"),
        title: r.get("title"),
        description: r.get("description"),
        visibility: parse_visibility(r.get::<String, _>("visibility").as_str())?,
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
        deleted_at: r.get("deleted_at"),
        deleted_by_parent_id: r.get("deleted_by_parent_id"),
    })
}

fn row_to_text(r: sqlx::sqlite::SqliteRow) -> Result<Text, EditorialError> {
    Ok(Text {
        id: r.get("id"),
        work_id: r.get("work_id"),
        title: r.get("title"),
        description: r.get("description"),
        visibility: parse_visibility(r.get::<String, _>("visibility").as_str())?,
        sort_order: r.get("sort_order"),
        current_revision_id: r.get("current_revision_id"),
        created_at: r.get("created_at"),
        updated_at: r.get("updated_at"),
        deleted_at: r.get("deleted_at"),
        deleted_by_parent_id: r.get("deleted_by_parent_id"),
    })
}

fn row_to_revision(r: sqlx::sqlite::SqliteRow) -> Result<Revision, EditorialError> {
    Ok(Revision {
        id: r.get("id"),
        text_id: r.get("text_id"),
        content_text: r.get("content_text"),
        content_len: r.get("content_len"),
        source: parse_source(r.get::<String, _>("source").as_str())?,
        performance_id: r.get("performance_id"),
        visibility: parse_visibility(r.get::<String, _>("visibility").as_str())?,
        is_current: r.get::<i64, _>("is_current") != 0,
        created_at: r.get("created_at"),
        deleted_at: r.get("deleted_at"),
        deleted_by_parent_id: r.get("deleted_by_parent_id"),
    })
}

pub async fn create_work(
    pool: &SqlitePool,
    title: &str,
    description: &str,
    visibility: Visibility,
) -> Result<Work, EditorialError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(EditorialError::InvalidInput("title is required".into()));
    }
    let id = Uuid::new_v4().to_string();
    let now = now_rfc3339();
    sqlx::query("INSERT INTO works (id,title,description,visibility,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?5)")
        .bind(&id).bind(title).bind(description).bind(visibility.as_str()).bind(&now)
        .execute(pool).await?;
    get_work(pool, &id).await?.ok_or(EditorialError::NotFound)
}

pub async fn get_work(pool: &SqlitePool, id: &str) -> Result<Option<Work>, EditorialError> {
    let row = sqlx::query("SELECT * FROM works WHERE id=?1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.map(row_to_work).transpose()
}

pub async fn list_works(
    pool: &SqlitePool,
    include_deleted: bool,
) -> Result<Vec<Work>, EditorialError> {
    let sql = if include_deleted {
        "SELECT * FROM works ORDER BY created_at DESC"
    } else {
        "SELECT * FROM works WHERE deleted_at IS NULL ORDER BY created_at DESC"
    };
    let rows = sqlx::query(sql).fetch_all(pool).await?;
    rows.into_iter().map(row_to_work).collect()
}

pub async fn create_text(
    pool: &SqlitePool,
    work_id: &str,
    title: &str,
    description: &str,
    visibility: Visibility,
) -> Result<Text, EditorialError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(EditorialError::InvalidInput("title is required".into()));
    }
    // ensure work exists and not deleted
    let work = get_work(pool, work_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if work.deleted_at.is_some() {
        return Err(EditorialError::Conflict("work is deleted".into()));
    }
    let id = Uuid::new_v4().to_string();
    let now = now_rfc3339();
    let max_order: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(sort_order) FROM texts WHERE work_id=?1 AND deleted_at IS NULL",
    )
    .bind(work_id)
    .fetch_one(pool)
    .await?;
    let sort_order = max_order.unwrap_or(-1) + 1;
    sqlx::query("INSERT INTO texts (id,work_id,title,description,visibility,sort_order,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?7)")
        .bind(&id).bind(work_id).bind(title).bind(description).bind(visibility.as_str()).bind(sort_order).bind(&now)
        .execute(pool).await?;
    get_text(pool, &id).await?.ok_or(EditorialError::NotFound)
}

/// Create a text and auto-create a work when no work is selected.
/// The auto-created work inherits the text's title and visibility.
pub async fn create_text_with_auto_work(
    pool: &SqlitePool,
    work_id: Option<&str>,
    title: &str,
    description: &str,
    visibility: Visibility,
) -> Result<(Work, Text), EditorialError> {
    let work = match work_id {
        Some(wid) => get_work(pool, wid).await?.ok_or(EditorialError::NotFound)?,
        None => create_work(pool, title, "", visibility).await?,
    };
    let text = create_text(pool, &work.id, title, description, visibility).await?;
    Ok((work, text))
}

pub async fn get_text(pool: &SqlitePool, id: &str) -> Result<Option<Text>, EditorialError> {
    let row = sqlx::query("SELECT * FROM texts WHERE id=?1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.map(row_to_text).transpose()
}

pub async fn list_texts_for_work(
    pool: &SqlitePool,
    work_id: &str,
    include_deleted: bool,
) -> Result<Vec<Text>, EditorialError> {
    let sql = if include_deleted {
        "SELECT * FROM texts WHERE work_id=?1 ORDER BY sort_order ASC, created_at ASC, rowid ASC"
    } else {
        "SELECT * FROM texts WHERE work_id=?1 AND deleted_at IS NULL ORDER BY sort_order ASC, created_at ASC, rowid ASC"
    };
    let rows = sqlx::query(sql).bind(work_id).fetch_all(pool).await?;
    rows.into_iter().map(row_to_text).collect()
}

pub async fn move_text(
    pool: &SqlitePool,
    text_id: &str,
    new_work_id: &str,
) -> Result<Text, EditorialError> {
    let text = get_text(pool, text_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if text.deleted_at.is_some() {
        return Err(EditorialError::Conflict("text is deleted".into()));
    }
    let work = get_work(pool, new_work_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if work.deleted_at.is_some() {
        return Err(EditorialError::Conflict("target work is deleted".into()));
    }
    let now = now_rfc3339();
    let max_order: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(sort_order) FROM texts WHERE work_id=?1 AND deleted_at IS NULL",
    )
    .bind(new_work_id)
    .fetch_one(pool)
    .await?;
    let sort_order = max_order.unwrap_or(-1) + 1;
    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE texts SET work_id=?1, sort_order=?2, updated_at=?3 WHERE id=?4")
        .bind(new_work_id)
        .bind(sort_order)
        .bind(&now)
        .bind(text_id)
        .execute(&mut *tx)
        .await?;
    compact_text_order_tx(&mut tx, &text.work_id).await?;
    tx.commit().await?;
    get_text(pool, text_id)
        .await?
        .ok_or(EditorialError::NotFound)
}

/// Renumber live texts of `work_id` densely (`0, 1, ...`) in their current order.
async fn compact_text_order_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    work_id: &str,
) -> Result<(), sqlx::Error> {
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NULL ORDER BY sort_order ASC, created_at ASC, rowid ASC",
    )
    .bind(work_id)
    .fetch_all(&mut **tx)
    .await?;
    let now = now_rfc3339();
    for (idx, id) in ids.iter().enumerate() {
        sqlx::query(
            "UPDATE texts SET sort_order=?1, updated_at=?2 WHERE id=?3 AND sort_order != ?1",
        )
        .bind(idx as i64)
        .bind(&now)
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Reorder a live text within its parent work's author-defined order (spec §3.1).
/// `sort_order` values of live texts are renumbered densely in a single transaction;
/// trashed texts are left untouched and keep their position context.
pub async fn reorder_text_in_work(
    pool: &SqlitePool,
    text_id: &str,
    direction: crate::editorial::TextReorder,
) -> Result<Text, EditorialError> {
    let mut tx = pool.begin().await?;
    let text = sqlx::query("SELECT * FROM texts WHERE id=?1")
        .bind(text_id)
        .fetch_optional(&mut *tx)
        .await?
        .map(row_to_text)
        .transpose()?
        .ok_or(EditorialError::NotFound)?;
    if text.deleted_at.is_some() {
        return Err(EditorialError::Conflict("text is deleted".into()));
    }
    let work_deleted: Option<Option<String>> =
        sqlx::query_scalar("SELECT deleted_at FROM works WHERE id=?1")
            .bind(&text.work_id)
            .fetch_optional(&mut *tx)
            .await?;
    match work_deleted {
        None => return Err(EditorialError::NotFound),
        Some(Some(_)) => return Err(EditorialError::Conflict("work is deleted".into())),
        Some(None) => {}
    }

    let mut ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NULL ORDER BY sort_order ASC, created_at ASC, rowid ASC",
    )
    .bind(&text.work_id)
    .fetch_all(&mut *tx)
    .await?;
    let Some(pos) = ids.iter().position(|id| id == text_id) else {
        return Err(EditorialError::NotFound);
    };
    let swap_with = match direction {
        crate::editorial::TextReorder::Up if pos > 0 => Some(pos - 1),
        crate::editorial::TextReorder::Down if pos + 1 < ids.len() => Some(pos + 1),
        _ => None,
    };
    if let Some(other) = swap_with {
        ids.swap(pos, other);
        let now = now_rfc3339();
        for (idx, id) in ids.iter().enumerate() {
            sqlx::query(
                "UPDATE texts SET sort_order=?1, updated_at=CASE WHEN id=?2 THEN ?3 ELSE updated_at END WHERE id=?4",
            )
            .bind(idx as i64)
            .bind(text_id)
            .bind(&now)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
    } else {
        // Keep dense numbering even when boundary move is a no-op.
        compact_text_order_tx(&mut tx, &text.work_id).await?;
    }
    tx.commit().await?;
    get_text(pool, text_id)
        .await?
        .ok_or(EditorialError::NotFound)
}

pub async fn get_revision(pool: &SqlitePool, id: &str) -> Result<Option<Revision>, EditorialError> {
    let row = sqlx::query("SELECT * FROM revisions WHERE id=?1")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.map(row_to_revision).transpose()
}

pub async fn list_revisions_for_text(
    pool: &SqlitePool,
    text_id: &str,
    include_deleted: bool,
) -> Result<Vec<Revision>, EditorialError> {
    let sql = if include_deleted {
        "SELECT * FROM revisions WHERE text_id=?1 ORDER BY julianday(created_at) DESC, rowid DESC"
    } else {
        "SELECT * FROM revisions WHERE text_id=?1 AND deleted_at IS NULL ORDER BY julianday(created_at) DESC, rowid DESC"
    };
    let rows = sqlx::query(sql).bind(text_id).fetch_all(pool).await?;
    rows.into_iter().map(row_to_revision).collect()
}

pub async fn get_new_revision_default(
    pool: &SqlitePool,
) -> Result<NewRevisionDefault, EditorialError> {
    let row = sqlx::query("SELECT new_revision_default_visibility FROM site_settings WHERE id=1")
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else {
        return Ok(NewRevisionDefault::InheritText);
    };
    let s: String = row.get("new_revision_default_visibility");
    Ok(NewRevisionDefault::parse(&s).unwrap_or(NewRevisionDefault::InheritText))
}

fn default_revision_visibility(
    setting: NewRevisionDefault,
    text_visibility: Visibility,
) -> Visibility {
    match setting {
        NewRevisionDefault::InheritText => text_visibility,
        NewRevisionDefault::Private => Visibility::Private,
    }
}

/// Create a new revision and make it current. Caller is responsible for
/// deciding whether a revision is needed (e.g. skip if content unchanged).
pub async fn create_revision(
    pool: &SqlitePool,
    text_id: &str,
    content_text: &str,
    source: RevisionSource,
    performance_id: Option<&str>,
    visibility_override: Option<Visibility>,
) -> Result<Revision, EditorialError> {
    let text = get_text(pool, text_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if text.deleted_at.is_some() {
        return Err(EditorialError::Conflict("text is deleted".into()));
    }
    let work_deleted: Option<String> =
        sqlx::query_scalar("SELECT deleted_at FROM works WHERE id=?1")
            .bind(&text.work_id)
            .fetch_optional(pool)
            .await?
            .flatten();
    if work_deleted.is_some() {
        return Err(EditorialError::Conflict("work is deleted".into()));
    }
    let setting = get_new_revision_default(pool).await?;
    let visibility = visibility_override
        .unwrap_or_else(|| default_revision_visibility(setting, text.visibility));
    let id = Uuid::new_v4().to_string();
    let now = now_rfc3339();
    let content_len = content_text.chars().count() as i64;

    let mut tx = pool.begin().await?;
    sqlx::query("UPDATE revisions SET is_current=0 WHERE text_id=?1 AND is_current=1")
        .bind(text_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO revisions (id,text_id,content_text,content_len,source,performance_id,visibility,is_current,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,1,?8)")
        .bind(&id).bind(text_id).bind(content_text).bind(content_len).bind(source.as_str()).bind(performance_id).bind(visibility.as_str()).bind(&now)
        .execute(&mut *tx).await?;
    sqlx::query("UPDATE texts SET current_revision_id=?1, updated_at=?2 WHERE id=?3")
        .bind(&id)
        .bind(&now)
        .bind(text_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    get_revision(pool, &id)
        .await?
        .ok_or(EditorialError::NotFound)
}

/// Effective visibility of a text, taking its parent work and trash state into account.
/// Deleted objects are treated as effectively private so they are never exposed publicly.
pub async fn effective_text_visibility(
    pool: &SqlitePool,
    text_id: &str,
) -> Result<Visibility, EditorialError> {
    let text = get_text(pool, text_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    let work = get_work(pool, &text.work_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if work.deleted_at.is_some()
        || text.deleted_at.is_some()
        || work.visibility == Visibility::Private
        || text.visibility == Visibility::Private
    {
        Ok(Visibility::Private)
    } else {
        Ok(Visibility::Public)
    }
}

/// Effective visibility of a revision, taking its parent text/work and trash state into account.
/// Deleted objects are treated as effectively private so they are never exposed publicly.
pub async fn effective_revision_visibility(
    pool: &SqlitePool,
    revision_id: &str,
) -> Result<Visibility, EditorialError> {
    let rev = get_revision(pool, revision_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    let text = get_text(pool, &rev.text_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    let work = get_work(pool, &text.work_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if work.deleted_at.is_some()
        || text.deleted_at.is_some()
        || rev.deleted_at.is_some()
        || work.visibility == Visibility::Private
        || text.visibility == Visibility::Private
        || rev.visibility == Visibility::Private
    {
        Ok(Visibility::Private)
    } else {
        Ok(Visibility::Public)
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
    async fn create_text_auto_creates_work() {
        let pool = test_pool().await;
        let (work, text) =
            create_text_with_auto_work(&pool, None, "My chapter", "", Visibility::Public)
                .await
                .unwrap();
        assert_eq!(work.title, "My chapter");
        assert_eq!(work.visibility, Visibility::Public);
        assert_eq!(text.work_id, work.id);
        assert_eq!(text.title, "My chapter");
        assert_eq!(text.visibility, Visibility::Public);
    }

    #[tokio::test]
    async fn revision_sets_current_and_default_visibility() {
        let pool = test_pool().await;
        let (_work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Public)
            .await
            .unwrap();
        // default is inherit_text
        let r1 = create_revision(&pool, &text.id, "hello", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        assert!(r1.is_current);
        assert_eq!(r1.visibility, Visibility::Public);

        let r2 = create_revision(
            &pool,
            &text.id,
            "hello world",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        assert!(r2.is_current);
        let r1b = get_revision(&pool, &r1.id).await.unwrap().unwrap();
        assert!(!r1b.is_current);
        let t = get_text(&pool, &text.id).await.unwrap().unwrap();
        assert_eq!(t.current_revision_id.as_deref(), Some(r2.id.as_str()));
    }

    #[tokio::test]
    async fn effective_visibility_inherits_privacy() {
        let pool = test_pool().await;
        let work = create_work(&pool, "W", "", Visibility::Private)
            .await
            .unwrap();
        let text = create_text(&pool, &work.id, "T", "", Visibility::Public)
            .await
            .unwrap();
        let rev = create_revision(
            &pool,
            &text.id,
            "x",
            RevisionSource::Manual,
            None,
            Some(Visibility::Public),
        )
        .await
        .unwrap();
        // work private => text/rev effectively private even if own pref is public
        assert_eq!(
            effective_text_visibility(&pool, &text.id).await.unwrap(),
            Visibility::Private
        );
        assert_eq!(
            effective_revision_visibility(&pool, &rev.id).await.unwrap(),
            Visibility::Private
        );
    }

    #[tokio::test]
    async fn effective_visibility_hides_deleted_ancestors() {
        let pool = test_pool().await;
        let (work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Public)
            .await
            .unwrap();
        let rev = create_revision(&pool, &text.id, "x", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        assert_eq!(
            effective_revision_visibility(&pool, &rev.id).await.unwrap(),
            Visibility::Public
        );
        trash_work(&pool, &work.id).await.unwrap();
        assert_eq!(
            effective_text_visibility(&pool, &text.id).await.unwrap(),
            Visibility::Private
        );
        assert_eq!(
            effective_revision_visibility(&pool, &rev.id).await.unwrap(),
            Visibility::Private
        );
    }

    #[tokio::test]
    async fn new_revision_default_private_setting() {
        let pool = test_pool().await;
        sqlx::query(
            "UPDATE site_settings SET new_revision_default_visibility='private' WHERE id=1",
        )
        .execute(&pool)
        .await
        .unwrap();
        let (_work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Public)
            .await
            .unwrap();
        let rev = create_revision(&pool, &text.id, "hello", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        assert_eq!(rev.visibility, Visibility::Private);
        // but text remains public
        assert_eq!(text.visibility, Visibility::Public);
    }

    #[tokio::test]
    async fn copy_revision_creates_new_current_without_deleting_history() {
        let pool = test_pool().await;
        let (_work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Private)
            .await
            .unwrap();
        let r1 = create_revision(&pool, &text.id, "one", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let _r2 = create_revision(&pool, &text.id, "two", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r3 = copy_revision_as_new_current(&pool, &r1.id).await.unwrap();
        assert!(r3.is_current);
        assert_eq!(r3.content_text, "one");
        assert_eq!(r3.source, RevisionSource::Manual);
        let t = get_text(&pool, &text.id).await.unwrap().unwrap();
        assert_eq!(t.current_revision_id.as_deref(), Some(r3.id.as_str()));
        let revs = list_revisions_for_text(&pool, &text.id, false)
            .await
            .unwrap();
        assert_eq!(revs.len(), 3);
        // original r1 still exists
        assert!(revs.iter().any(|r| r.id == r1.id));
    }

    #[tokio::test]
    async fn independent_revision_deletion_survives_text_trash_and_restore() {
        let pool = test_pool().await;
        let (_work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Private)
            .await
            .unwrap();
        let r1 = create_revision(&pool, &text.id, "one", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r2 = create_revision(&pool, &text.id, "two", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        trash_revision(&pool, &r1.id).await.unwrap();
        trash_text(&pool, &text.id).await.unwrap();
        restore_text(&pool, &text.id).await.unwrap();

        assert!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert!(
            get_revision(&pool, &r1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_some()
        );
        assert_eq!(
            get_revision(&pool, &r1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_by_parent_id,
            None
        );
        assert!(
            get_revision(&pool, &r2.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
    }

    #[tokio::test]
    async fn independent_text_deletion_survives_work_trash_and_restore() {
        let pool = test_pool().await;
        let work = create_work(&pool, "W", "", Visibility::Private)
            .await
            .unwrap();
        let t1 = create_text(&pool, &work.id, "T1", "", Visibility::Private)
            .await
            .unwrap();
        let t2 = create_text(&pool, &work.id, "T2", "", Visibility::Private)
            .await
            .unwrap();
        let r1 = create_revision(&pool, &t1.id, "one", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r2 = create_revision(&pool, &t2.id, "two", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        trash_text(&pool, &t1.id).await.unwrap();
        trash_work(&pool, &work.id).await.unwrap();
        restore_work(&pool, &work.id).await.unwrap();

        assert!(
            get_work(&pool, &work.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert!(
            get_text(&pool, &t1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_some()
        );
        assert_eq!(
            get_text(&pool, &t1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_by_parent_id,
            None
        );
        assert!(
            get_revision(&pool, &r1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_some()
        );
        assert!(
            get_text(&pool, &t2.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert!(
            get_revision(&pool, &r2.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
    }

    #[tokio::test]
    async fn work_restore_preserves_independently_trashed_descendants() {
        let pool = test_pool().await;
        let work = create_work(&pool, "W", "", Visibility::Private)
            .await
            .unwrap();
        let text = create_text(&pool, &work.id, "T", "", Visibility::Private)
            .await
            .unwrap();
        let r1 = create_revision(&pool, &text.id, "one", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r2 = create_revision(&pool, &text.id, "two", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        trash_revision(&pool, &r1.id).await.unwrap();
        trash_work(&pool, &work.id).await.unwrap();
        restore_work(&pool, &work.id).await.unwrap();

        assert!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert!(
            get_revision(&pool, &r1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_some()
        );
        assert_eq!(
            get_revision(&pool, &r1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_by_parent_id,
            None
        );
        assert!(
            get_revision(&pool, &r2.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        // Revision deleted by parent cannot be restored individually while parent is trashed.
        trash_text(&pool, &text.id).await.unwrap();
        let r2_row = get_revision(&pool, &r2.id).await.unwrap().unwrap();
        assert_eq!(
            r2_row.deleted_by_parent_id.as_deref(),
            Some(text.id.as_str())
        );
        assert!(restore_revision(&pool, &r2.id).await.is_err());
        restore_text(&pool, &text.id).await.unwrap();
        assert!(
            get_revision(&pool, &r2.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
    }

    #[tokio::test]
    async fn private_parent_temporarily_overrides_descendant_visibility() {
        let pool = test_pool().await;
        let work = create_work(&pool, "W", "", Visibility::Public)
            .await
            .unwrap();
        let text = create_text(&pool, &work.id, "T", "", Visibility::Public)
            .await
            .unwrap();
        let public_rev = create_revision(
            &pool,
            &text.id,
            "public",
            RevisionSource::Manual,
            None,
            Some(Visibility::Public),
        )
        .await
        .unwrap();
        let private_rev = create_revision(
            &pool,
            &text.id,
            "private",
            RevisionSource::Manual,
            None,
            Some(Visibility::Private),
        )
        .await
        .unwrap();

        assert_eq!(
            effective_text_visibility(&pool, &text.id).await.unwrap(),
            Visibility::Public
        );
        assert_eq!(
            effective_revision_visibility(&pool, &public_rev.id)
                .await
                .unwrap(),
            Visibility::Public
        );
        assert_eq!(
            effective_revision_visibility(&pool, &private_rev.id)
                .await
                .unwrap(),
            Visibility::Private
        );

        set_work_visibility(&pool, &work.id, Visibility::Private)
            .await
            .unwrap();
        assert_eq!(
            effective_text_visibility(&pool, &text.id).await.unwrap(),
            Visibility::Private
        );
        assert_eq!(
            effective_revision_visibility(&pool, &public_rev.id)
                .await
                .unwrap(),
            Visibility::Private
        );

        set_work_visibility(&pool, &work.id, Visibility::Public)
            .await
            .unwrap();
        assert_eq!(
            effective_text_visibility(&pool, &text.id).await.unwrap(),
            Visibility::Public
        );
        assert_eq!(
            effective_revision_visibility(&pool, &public_rev.id)
                .await
                .unwrap(),
            Visibility::Public
        );
        assert_eq!(
            effective_revision_visibility(&pool, &private_rev.id)
                .await
                .unwrap(),
            Visibility::Private
        );

        set_text_visibility(&pool, &text.id, Visibility::Private)
            .await
            .unwrap();
        assert_eq!(
            effective_revision_visibility(&pool, &public_rev.id)
                .await
                .unwrap(),
            Visibility::Private
        );
        set_text_visibility(&pool, &text.id, Visibility::Public)
            .await
            .unwrap();
        assert_eq!(
            effective_revision_visibility(&pool, &public_rev.id)
                .await
                .unwrap(),
            Visibility::Public
        );
    }

    async fn make_perf(
        pool: &SqlitePool,
        title: &str,
        text_id: &str,
        scheduled: bool,
    ) -> crate::performance::Performance {
        crate::performance_store::create_performance(
            pool,
            crate::performance::CreatePerformanceInput {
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
                scheduled: Some(scheduled),
                text_id: Some(text_id.to_string()),
            },
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn trash_text_cascades_to_performances_and_preserves_independent_trash() {
        use crate::performance::PerformanceStatus;
        use crate::performance_store::{get_performance, restore_performance, trash_performance};
        let pool = test_pool().await;
        let (_work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Private)
            .await
            .unwrap();
        let p1 = make_perf(&pool, "P1", &text.id, true).await;
        let p2 = make_perf(&pool, "P2", &text.id, false).await;
        // P2 is trashed independently before the text.
        trash_performance(&pool, &p2.id).await.unwrap();

        trash_text(&pool, &text.id).await.unwrap();

        let g1 = get_performance(&pool, &p1.id).await.unwrap().unwrap();
        assert_eq!(g1.status, PerformanceStatus::Trashed);
        assert_eq!(g1.trashed_by_parent_id.as_deref(), Some(text.id.as_str()));
        assert_eq!(g1.state_before_trash.as_deref(), Some("scheduled"));
        assert!(g1.trashed_at.is_some());

        let g2 = get_performance(&pool, &p2.id).await.unwrap().unwrap();
        assert_eq!(g2.status, PerformanceStatus::Trashed);
        assert_eq!(g2.trashed_by_parent_id, None);

        // Neither cascade-trashed nor independently-trashed performances can be
        // restored individually while their parent text is still in the trash.
        assert!(restore_performance(&pool, &p1.id).await.is_err());
        assert!(restore_performance(&pool, &p2.id).await.is_err());

        restore_text(&pool, &text.id).await.unwrap();

        // P1 was trashed via the text: restored to its exact prior status.
        let r1 = get_performance(&pool, &p1.id).await.unwrap().unwrap();
        assert_eq!(r1.status, PerformanceStatus::Scheduled);
        assert!(r1.trashed_at.is_none());
        assert!(r1.state_before_trash.is_none());
        assert!(r1.trashed_by_parent_id.is_none());

        // P2 was deleted independently BEFORE the text: restoring the text must
        // NOT accidentally restore P2 (spec §7.2/§7.4).
        let r2 = get_performance(&pool, &p2.id).await.unwrap().unwrap();
        assert_eq!(r2.status, PerformanceStatus::Trashed);
        // Once the parent text is live, P2 can be restored individually.
        restore_performance(&pool, &p2.id).await.unwrap();
        assert_eq!(
            get_performance(&pool, &p2.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Draft
        );
    }

    #[tokio::test]
    async fn trash_work_cascades_performances_and_restores_only_with_restored_texts() {
        use crate::performance::PerformanceStatus;
        use crate::performance_store::{
            create_performance, get_performance, restore_performance, trash_performance,
        };
        let pool = test_pool().await;
        let work = create_work(&pool, "W", "", Visibility::Private)
            .await
            .unwrap();
        let t1 = create_text(&pool, &work.id, "T1", "", Visibility::Private)
            .await
            .unwrap();
        let t2 = create_text(&pool, &work.id, "T2", "", Visibility::Private)
            .await
            .unwrap();
        let p1 = make_perf(&pool, "P1-on-T1", &t1.id, true).await;
        let p2 = make_perf(&pool, "P2-on-T2", &t2.id, true).await;
        let p3 = make_perf(&pool, "P3-indep-on-T2", &t2.id, false).await;

        // T1 trashed independently (cascades to P1 with parent context T1).
        trash_text(&pool, &t1.id).await.unwrap();
        // P3 trashed independently (no parent context).
        trash_performance(&pool, &p3.id).await.unwrap();

        trash_work(&pool, &work.id).await.unwrap();

        assert_eq!(
            get_performance(&pool, &p2.id)
                .await
                .unwrap()
                .unwrap()
                .trashed_by_parent_id
                .as_deref(),
            Some(t2.id.as_str())
        );

        restore_work(&pool, &work.id).await.unwrap();

        assert!(
            get_work(&pool, &work.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        assert!(
            get_text(&pool, &t2.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );
        // T1 was deleted independently: restore_work must NOT restore it.
        assert!(
            get_text(&pool, &t1.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_some()
        );

        // P2 came back to its pre-trash status; P1 stays in trash because T1 is still trashed; P3 independent.
        assert_eq!(
            get_performance(&pool, &p2.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Scheduled
        );
        assert_eq!(
            get_performance(&pool, &p1.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Trashed
        );
        assert_eq!(
            get_performance(&pool, &p3.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Trashed
        );
        // Individual restore of P1 is rejected while T1 is in trash.
        assert!(restore_performance(&pool, &p1.id).await.is_err());

        // Creating a new performance on a trashed text is refused at store level too.
        let bad_create = create_performance(
            &pool,
            crate::performance::CreatePerformanceInput {
                title: "Nope".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: None,
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: Some(t1.id.clone()),
            },
        )
        .await;
        assert!(bad_create.is_err());

        // Restoring T1 now restores P1 (and leaves P3 in trash).
        restore_text(&pool, &t1.id).await.unwrap();
        assert_eq!(
            get_performance(&pool, &p1.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Scheduled
        );
        assert_eq!(
            get_performance(&pool, &p3.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            PerformanceStatus::Trashed
        );
    }

    #[tokio::test]
    async fn active_performance_blocks_parent_trash_until_ended() {
        use crate::performance::PerformanceStatus;
        use crate::performance_store::{end_performance, get_performance, start_performance};
        let pool = test_pool().await;
        let (work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Private)
            .await
            .unwrap();
        let p = make_perf(&pool, "Live", &text.id, true).await;
        start_performance(&pool, &p.id).await.unwrap();

        assert!(trash_text(&pool, &text.id).await.is_err());
        assert!(trash_work(&pool, &work.id).await.is_err());
        assert!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .deleted_at
                .is_none()
        );

        end_performance(&pool, &p.id).await.unwrap();
        trash_text(&pool, &text.id).await.unwrap();
        let gp = get_performance(&pool, &p.id).await.unwrap().unwrap();
        assert_eq!(gp.status, PerformanceStatus::Trashed);
        assert_eq!(gp.state_before_trash.as_deref(), Some("completed"));

        restore_text(&pool, &text.id).await.unwrap();
        assert_eq!(
            get_performance(&pool, &p.id).await.unwrap().unwrap().status,
            PerformanceStatus::Completed
        );
    }

    #[tokio::test]
    async fn revision_ordering_uses_chronological_time_and_insertion_tiebreak() {
        let pool = test_pool().await;
        let (_work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Private)
            .await
            .unwrap();
        let r1 = create_revision(&pool, &text.id, "v1", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r2 = create_revision(&pool, &text.id, "v2", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r3 = create_revision(&pool, &text.id, "v3", RevisionSource::Manual, None, None)
            .await
            .unwrap();

        // Whole-second format "10:00:00Z" sorts lexicographically AFTER ".5Z"
        // because 'Z' > '.', despite being chronologically earlier.
        for (id, ts) in [
            (&r1.id, "2026-12-29T10:00:00Z"),
            (&r2.id, "2026-12-29T10:00:00.5Z"),
            (&r3.id, "2026-12-29T10:00:00.5Z"),
        ] {
            sqlx::query("UPDATE revisions SET created_at=?1 WHERE id=?2")
                .bind(ts)
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
        }
        sqlx::query("UPDATE revisions SET is_current=0 WHERE text_id=?1")
            .bind(&text.id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE revisions SET is_current=1 WHERE id=?1")
            .bind(&r2.id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE texts SET current_revision_id=?1 WHERE id=?2")
            .bind(&r2.id)
            .bind(&text.id)
            .execute(&pool)
            .await
            .unwrap();

        let list = list_revisions_for_text(&pool, &text.id, false)
            .await
            .unwrap();
        let ids: Vec<&str> = list.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![r3.id.as_str(), r2.id.as_str(), r1.id.as_str()],
            "newest chronological first; ties broken by insertion order (rowid DESC)"
        );

        // Trashing current r2 must promote r3 (not r1 which string-sort would prefer).
        trash_revision(&pool, &r2.id).await.unwrap();
        let t = get_text(&pool, &text.id).await.unwrap().unwrap();
        assert_eq!(t.current_revision_id.as_deref(), Some(r3.id.as_str()));
    }

    #[tokio::test]
    async fn purge_trashed_text_removes_trashed_performances_but_preserves_surviving_revisions() {
        use crate::performance_store::{get_performance, trash_performance};
        let pool = test_pool().await;
        let (work, text) = create_text_with_auto_work(&pool, None, "T", "", Visibility::Private)
            .await
            .unwrap();
        let (_w2, other_text) =
            create_text_with_auto_work(&pool, None, "Other", "", Visibility::Private)
                .await
                .unwrap();
        let p = make_perf(&pool, "P", &text.id, true).await;
        // A revision on an unrelated surviving text cites this performance as provenance.
        let surviving_rev = create_revision(
            &pool,
            &other_text.id,
            "keep my content",
            RevisionSource::Performance,
            Some(&p.id),
            None,
        )
        .await
        .unwrap();

        // Also an independently trashed standalone performance and a revision reference.
        let p2 = make_perf(&pool, "P2", &text.id, false).await;
        trash_performance(&pool, &p2.id).await.unwrap();

        trash_text(&pool, &text.id).await.unwrap();
        purge_text(&pool, &text.id).await.unwrap();

        assert!(get_text(&pool, &text.id).await.unwrap().is_none());
        assert!(get_performance(&pool, &p.id).await.unwrap().is_none());
        assert!(get_performance(&pool, &p2.id).await.unwrap().is_none());
        assert!(get_work(&pool, &work.id).await.unwrap().is_some());

        let rev = get_revision(&pool, &surviving_rev.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rev.content_text, "keep my content");
        assert_eq!(rev.performance_id, None);
        assert!(rev.deleted_at.is_none());
    }

    async fn assert_current_invariant(pool: &SqlitePool, text_id: &str) {
        let text = get_text(pool, text_id).await.unwrap().unwrap();
        let flagged: Vec<String> = sqlx::query_scalar(
            "SELECT id FROM revisions WHERE text_id=?1 AND is_current=1 AND deleted_at IS NULL",
        )
        .bind(text_id)
        .fetch_all(pool)
        .await
        .unwrap();
        let trashed_flagged: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM revisions WHERE text_id=?1 AND is_current=1 AND deleted_at IS NOT NULL",
        )
        .bind(text_id)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(
            trashed_flagged, 0,
            "no trashed revision may have is_current=1"
        );
        if text.deleted_at.is_some() {
            // While a text is in trash, all its trashed revisions have is_current=0;
            // current_revision_id is kept as a bookmark of the author's prior choice
            // (never pointing at a purged or foreign revision).
            assert!(flagged.is_empty());
            if let Some(cid) = text.current_revision_id.as_deref() {
                let belongs: i64 =
                    sqlx::query_scalar("SELECT COUNT(*) FROM revisions WHERE id=?1 AND text_id=?2")
                        .bind(cid)
                        .bind(text_id)
                        .fetch_one(pool)
                        .await
                        .unwrap();
                assert_eq!(belongs, 1, "current bookmark must belong to this text");
            }
            return;
        }
        match text.current_revision_id.as_deref() {
            Some(cid) => {
                assert_eq!(flagged, vec![cid.to_string()]);
                let rev = get_revision(pool, cid).await.unwrap().unwrap();
                assert_eq!(rev.text_id, text_id);
                assert!(rev.deleted_at.is_none());
            }
            None => {
                assert!(
                    flagged.is_empty(),
                    "no current pointer but is_current flags set"
                );
                let live: i64 = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM revisions WHERE text_id=?1 AND deleted_at IS NULL",
                )
                .bind(text_id)
                .fetch_one(pool)
                .await
                .unwrap();
                assert_eq!(live, 0, "live revisions exist but current is NULL");
            }
        }
    }

    #[tokio::test]
    async fn reorder_texts_defines_order_and_compacts_across_moves_and_trash() {
        use crate::editorial::TextReorder;
        let pool = test_pool().await;
        let w1 = create_work(&pool, "W1", "", Visibility::Private)
            .await
            .unwrap();
        let w2 = create_work(&pool, "W2", "", Visibility::Private)
            .await
            .unwrap();
        let a = create_text(&pool, &w1.id, "A", "", Visibility::Private)
            .await
            .unwrap();
        let b = create_text(&pool, &w1.id, "B", "", Visibility::Private)
            .await
            .unwrap();
        let c = create_text(&pool, &w1.id, "C", "", Visibility::Private)
            .await
            .unwrap();
        let _x = create_text(&pool, &w2.id, "X", "", Visibility::Private)
            .await
            .unwrap();

        let titles =
            |rows: Vec<Text>| -> Vec<String> { rows.into_iter().map(|t| t.title).collect() };
        assert_eq!(
            titles(list_texts_for_work(&pool, &w1.id, false).await.unwrap()),
            vec!["A", "B", "C"]
        );

        // Boundary moves are safe no-ops.
        reorder_text_in_work(&pool, &a.id, TextReorder::Up)
            .await
            .unwrap();
        reorder_text_in_work(&pool, &c.id, TextReorder::Down)
            .await
            .unwrap();
        assert_eq!(
            titles(list_texts_for_work(&pool, &w1.id, false).await.unwrap()),
            vec!["A", "B", "C"]
        );

        // Move C up twice -> C, A, B (public order follows too).
        reorder_text_in_work(&pool, &c.id, TextReorder::Up)
            .await
            .unwrap();
        reorder_text_in_work(&pool, &c.id, TextReorder::Up)
            .await
            .unwrap();
        assert_eq!(
            titles(list_texts_for_work(&pool, &w1.id, false).await.unwrap()),
            vec!["C", "A", "B"]
        );

        // Move A to another work: appended at end of W2, W1 compacted.
        move_text(&pool, &a.id, &w2.id).await.unwrap();
        assert_eq!(
            titles(list_texts_for_work(&pool, &w1.id, false).await.unwrap()),
            vec!["C", "B"]
        );
        assert_eq!(
            titles(list_texts_for_work(&pool, &w2.id, false).await.unwrap()),
            vec!["X", "A"]
        );

        // Trashed texts don't leave gaps; reordering skips trashed entries.
        trash_text(&pool, &b.id).await.unwrap();
        let d = create_text(&pool, &w1.id, "D", "", Visibility::Private)
            .await
            .unwrap();
        reorder_text_in_work(&pool, &d.id, TextReorder::Up)
            .await
            .unwrap();
        assert_eq!(
            titles(list_texts_for_work(&pool, &w1.id, false).await.unwrap()),
            vec!["D", "C"]
        );
        assert!(
            reorder_text_in_work(&pool, &b.id, TextReorder::Up)
                .await
                .is_err()
        );

        // Trashed parent work refuses reordering.
        trash_work(&pool, &w1.id).await.unwrap();
        assert!(
            reorder_text_in_work(&pool, &c.id, TextReorder::Down)
                .await
                .is_err()
        );
        assert_eq!(
            titles(list_texts_for_work(&pool, &w2.id, false).await.unwrap()),
            vec!["X", "A"]
        );
    }

    #[tokio::test]
    async fn trash_and_restore_preserve_current_invariants_in_all_nested_combinations() {
        let pool = test_pool().await;
        let work = create_work(&pool, "W", "", Visibility::Private)
            .await
            .unwrap();
        let text = create_text(&pool, &work.id, "T", "", Visibility::Private)
            .await
            .unwrap();
        let r1 = create_revision(&pool, &text.id, "one", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r2 = create_revision(&pool, &text.id, "two", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        let r3 = create_revision(&pool, &text.id, "three", RevisionSource::Manual, None, None)
            .await
            .unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r3.id.clone())
        );

        // 1. Trashing a NON-current revision must NOT change current_revision_id.
        trash_revision(&pool, &r1.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r3.id.clone()),
            "trashing non-current revision must preserve current"
        );
        assert_current_invariant(&pool, &text.id).await;

        // 2. Independently trashed revision stays trashed across parent trash/restore,
        // and is never promoted as current.
        trash_text(&pool, &text.id).await.unwrap();
        assert_current_invariant(&pool, &text.id).await;
        // Cannot create a revision on a trashed text or inside a trashed work.
        assert!(
            create_revision(&pool, &text.id, "x", RevisionSource::Manual, None, None)
                .await
                .is_err()
        );
        restore_text(&pool, &text.id).await.unwrap();
        assert_current_invariant(&pool, &text.id).await;
        let r1_after = get_revision(&pool, &r1.id).await.unwrap().unwrap();
        assert!(
            r1_after.deleted_at.is_some(),
            "independently trashed stays trashed"
        );
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r3.id.clone())
        );

        // 3. Restore an old revision: does not hijack current when a valid current exists.
        restore_revision(&pool, &r1.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r3.id.clone())
        );
        assert_current_invariant(&pool, &text.id).await;

        // 4. Trashing current promotes latest surviving (r2, since r3 is next trash).
        trash_revision(&pool, &r3.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r2.id.clone())
        );
        assert_current_invariant(&pool, &text.id).await;

        // 5. Purge non-current trashed revision: current untouched.
        purge_revision(&pool, &r3.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r2.id.clone())
        );
        assert_current_invariant(&pool, &text.id).await;

        // 6. Purge current after trashing it when another live revision exists: promotes survivor.
        trash_revision(&pool, &r2.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r1.id.clone())
        );
        purge_revision(&pool, &r2.id).await.unwrap();
        assert_current_invariant(&pool, &text.id).await;

        // 7. Independently trashed current revision (r1) then restore it while none live -> becomes current.
        trash_revision(&pool, &r1.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            None
        );
        assert_current_invariant(&pool, &text.id).await;
        restore_revision(&pool, &r1.id).await.unwrap();
        assert_eq!(
            get_text(&pool, &text.id)
                .await
                .unwrap()
                .unwrap()
                .current_revision_id,
            Some(r1.id.clone())
        );
        assert_current_invariant(&pool, &text.id).await;

        // 8. Parent work trashed while a revision is independently trashed, then work purged:
        //    all revisions of deleted texts are removed, surviving texts/revisions untouched.
        let (w_other, t_other) =
            create_text_with_auto_work(&pool, None, "Other", "", Visibility::Private)
                .await
                .unwrap();
        let keep_rev = create_revision(
            &pool,
            &t_other.id,
            "keep",
            RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();
        trash_revision(&pool, &r1.id).await.unwrap(); // r1 independently trashed
        trash_work(&pool, &work.id).await.unwrap();
        assert!(
            create_revision(&pool, &text.id, "x", RevisionSource::Manual, None, None)
                .await
                .is_err()
        );
        assert_current_invariant(&pool, &text.id).await;
        purge_work(&pool, &work.id).await.unwrap();

        let remaining_for_deleted: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM revisions WHERE text_id=?1")
                .bind(&text.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            remaining_for_deleted, 0,
            "no surviving revisions left behind for purged text"
        );
        assert!(get_revision(&pool, &keep_rev.id).await.unwrap().is_some());
        assert!(get_work(&pool, &w_other.id).await.unwrap().is_some());

        // 9. Cross-text current_revision_id pointing at a trashed/deleted revision is healed on restore.
        sqlx::query("UPDATE texts SET current_revision_id='nonexistent' WHERE id=?1")
            .bind(&t_other.id)
            .execute(&pool)
            .await
            .unwrap();
        trash_text(&pool, &t_other.id).await.unwrap();
        restore_text(&pool, &t_other.id).await.unwrap();
        assert_current_invariant(&pool, &t_other.id).await;
    }
}

pub async fn update_work(
    pool: &SqlitePool,
    id: &str,
    title: &str,
    description: &str,
) -> Result<Work, EditorialError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(EditorialError::InvalidInput("title is required".into()));
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE works SET title=?1, description=?2, updated_at=?3 WHERE id=?4 AND deleted_at IS NULL",
    )
    .bind(title)
    .bind(description)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    get_work(pool, id).await?.ok_or(EditorialError::NotFound)
}

pub async fn update_text(
    pool: &SqlitePool,
    id: &str,
    title: &str,
    description: &str,
) -> Result<Text, EditorialError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(EditorialError::InvalidInput("title is required".into()));
    }
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE texts SET title=?1, description=?2, updated_at=?3 WHERE id=?4 AND deleted_at IS NULL",
    )
    .bind(title)
    .bind(description)
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    get_text(pool, id).await?.ok_or(EditorialError::NotFound)
}

pub async fn set_work_visibility(
    pool: &SqlitePool,
    id: &str,
    visibility: Visibility,
) -> Result<Work, EditorialError> {
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE works SET visibility=?1, updated_at=?2 WHERE id=?3 AND deleted_at IS NULL",
    )
    .bind(visibility.as_str())
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    get_work(pool, id).await?.ok_or(EditorialError::NotFound)
}
pub async fn set_text_visibility(
    pool: &SqlitePool,
    id: &str,
    visibility: Visibility,
) -> Result<Text, EditorialError> {
    let now = now_rfc3339();
    let res = sqlx::query(
        "UPDATE texts SET visibility=?1, updated_at=?2 WHERE id=?3 AND deleted_at IS NULL",
    )
    .bind(visibility.as_str())
    .bind(&now)
    .bind(id)
    .execute(pool)
    .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    get_text(pool, id).await?.ok_or(EditorialError::NotFound)
}
pub async fn set_revision_visibility(
    pool: &SqlitePool,
    id: &str,
    visibility: Visibility,
) -> Result<Revision, EditorialError> {
    let res = sqlx::query("UPDATE revisions SET visibility=?1 WHERE id=?2 AND deleted_at IS NULL")
        .bind(visibility.as_str())
        .bind(id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    get_revision(pool, id)
        .await?
        .ok_or(EditorialError::NotFound)
}

pub async fn trash_work(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let mut tx = pool.begin().await?;
    // A live performance must be stopped/cancelled before its text/work is trashed
    // so its final revision is never lost or written to a trashed text.
    let active_perfs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM performances WHERE status='active' AND text_id IN (SELECT id FROM texts WHERE work_id=?1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if active_perfs > 0 {
        return Err(EditorialError::Conflict(
            "cannot trash work while a performance on one of its texts is active".into(),
        ));
    }
    let res = sqlx::query("UPDATE works SET deleted_at=?1, deleted_by_parent_id=NULL, updated_at=?1 WHERE id=?2 AND deleted_at IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    // mark texts not already deleted
    sqlx::query("UPDATE texts SET deleted_at=?1, deleted_by_parent_id=?2, updated_at=?1 WHERE work_id=?3 AND deleted_at IS NULL").bind(&now).bind(id).bind(id).execute(&mut *tx).await?;
    // mark revisions under texts of this work that are not deleted.
    sqlx::query("UPDATE revisions SET deleted_at=?1, deleted_by_parent_id=?2, is_current=0 WHERE text_id IN (SELECT id FROM texts WHERE work_id=?3) AND deleted_at IS NULL").bind(&now).bind(id).bind(id).execute(&mut *tx).await?;
    // Spec §7.1: associated performances move to the trash too. Performances already
    // trashed independently keep their own context (trashed_by_parent_id IS NULL or
    // their earlier parent text id), and state_before_trash records the exact status.
    // `trashed_by_parent_id` is set to the immediate text id so restoration follows
    // whether that text itself is restored.
    sqlx::query(
        "UPDATE performances SET state_before_trash=status, status='trashed', trashed_at=?1, trashed_by_parent_id=text_id, updated_at=?1 \
         WHERE status IN ('draft','scheduled','completed','cancelled') AND text_id IN (SELECT id FROM texts WHERE work_id=?2)",
    )
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn restore_work(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let mut tx = pool.begin().await?;
    let res = sqlx::query("UPDATE works SET deleted_at=NULL, deleted_by_parent_id=NULL, updated_at=?1 WHERE id=?2 AND deleted_at IS NOT NULL AND deleted_by_parent_id IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    // restore descendants deleted by this work only
    sqlx::query("UPDATE texts SET deleted_at=NULL, deleted_by_parent_id=NULL, updated_at=?1 WHERE work_id=?2 AND deleted_by_parent_id=?2").bind(&now).bind(id).execute(&mut *tx).await?;
    sqlx::query("UPDATE revisions SET deleted_at=NULL, deleted_by_parent_id=NULL WHERE text_id IN (SELECT id FROM texts WHERE work_id=?1) AND deleted_by_parent_id=?1").bind(id).execute(&mut *tx).await?;
    let live_text_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NULL")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    for tid in &live_text_ids {
        ensure_valid_current_revision_tx(&mut tx, tid).await?;
    }
    // Restore performances trashed via their text, only for texts that are now live
    // (texts independently trashed before this work remain deleted, and their
    // cascade-trashed performances stay deleted with them). Spec §7.1/§7.4.
    sqlx::query(
        "UPDATE performances \
         SET status=CASE WHEN state_before_trash IN ('draft','scheduled','completed','cancelled') THEN state_before_trash ELSE 'draft' END, \
             trashed_at=NULL, state_before_trash=NULL, trashed_by_parent_id=NULL, updated_at=?1 \
         WHERE status='trashed' AND trashed_by_parent_id=text_id \
           AND text_id IN (SELECT id FROM texts WHERE work_id=?2 AND deleted_at IS NULL)",
    )
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn trash_text(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let mut tx = pool.begin().await?;
    let active_perfs: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM performances WHERE text_id=?1 AND status='active'",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if active_perfs > 0 {
        return Err(EditorialError::Conflict(
            "cannot trash text while a performance on it is active".into(),
        ));
    }
    let res = sqlx::query("UPDATE texts SET deleted_at=?1, deleted_by_parent_id=NULL, updated_at=?1 WHERE id=?2 AND deleted_at IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    sqlx::query("UPDATE revisions SET deleted_at=?1, deleted_by_parent_id=?2, is_current=0 WHERE text_id=?2 AND deleted_at IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    // Spec §7.2: associated performances move to the trash with the text; ones
    // already trashed independently are untouched.
    sqlx::query(
        "UPDATE performances SET state_before_trash=status, status='trashed', trashed_at=?1, trashed_by_parent_id=?2, updated_at=?1 \
         WHERE text_id=?2 AND status IN ('draft','scheduled','completed','cancelled')",
    )
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn restore_text(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let text = get_text(pool, id).await?.ok_or(EditorialError::NotFound)?;
    // cannot restore if parent work is deleted
    let work = get_work(pool, &text.work_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if work.deleted_at.is_some() {
        return Err(EditorialError::Conflict("parent work is deleted".into()));
    }
    let mut tx = pool.begin().await?;
    let res = sqlx::query("UPDATE texts SET deleted_at=NULL, deleted_by_parent_id=NULL, updated_at=?1 WHERE id=?2 AND deleted_at IS NOT NULL AND deleted_by_parent_id IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    sqlx::query("UPDATE revisions SET deleted_at=NULL, deleted_by_parent_id=NULL WHERE text_id=?1 AND deleted_by_parent_id=?1").bind(id).execute(&mut *tx).await?;
    ensure_valid_current_revision_tx(&mut tx, id).await?;
    // Restore only performances moved to trash via this text (spec §7.2/§7.4).
    sqlx::query(
        "UPDATE performances \
         SET status=CASE WHEN state_before_trash IN ('draft','scheduled','completed','cancelled') THEN state_before_trash ELSE 'draft' END, \
             trashed_at=NULL, state_before_trash=NULL, trashed_by_parent_id=NULL, updated_at=?1 \
         WHERE text_id=?2 AND status='trashed' AND trashed_by_parent_id=?2",
    )
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Ensure a text's `current_revision_id` and per-revision `is_current` flags point
/// to a valid (non-trashed) revision of that text, promoting the latest non-trashed
/// revision only when no valid current revision exists. Never changes an already
/// valid current revision and never touches trashed revisions. Idempotent.
async fn ensure_valid_current_revision_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    text_id: &str,
) -> Result<(), sqlx::Error> {
    let current_id: Option<String> =
        sqlx::query_scalar("SELECT current_revision_id FROM texts WHERE id=?1")
            .bind(text_id)
            .fetch_one(&mut **tx)
            .await?;
    let valid_current: Option<String> = match current_id.as_deref() {
        Some(cid) => {
            sqlx::query_scalar(
                "SELECT id FROM revisions WHERE id=?1 AND text_id=?2 AND deleted_at IS NULL",
            )
            .bind(cid)
            .bind(text_id)
            .fetch_optional(&mut **tx)
            .await?
        }
        None => None,
    };
    let chosen: Option<String> = match valid_current {
        Some(cid) => Some(cid),
        None => {
            sqlx::query_scalar(
                "SELECT id FROM revisions WHERE text_id=?1 AND deleted_at IS NULL ORDER BY julianday(created_at) DESC, rowid DESC LIMIT 1",
            )
            .bind(text_id)
            .fetch_optional(&mut **tx)
            .await?
        }
    };
    sqlx::query(
        "UPDATE revisions SET is_current=CASE WHEN id=?2 THEN 1 ELSE 0 END WHERE text_id=?1 AND is_current != (CASE WHEN id=?2 THEN 1 ELSE 0 END)",
    )
    .bind(text_id)
    .bind(chosen.as_deref())
    .execute(&mut **tx)
    .await?;
    if current_id.as_deref() != chosen.as_deref() {
        let now = now_rfc3339();
        sqlx::query("UPDATE texts SET current_revision_id=?1, updated_at=?2 WHERE id=?3")
            .bind(chosen.as_deref())
            .bind(&now)
            .bind(text_id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

pub async fn trash_revision(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let mut tx = pool.begin().await?;
    let rev = sqlx::query("SELECT * FROM revisions WHERE id=?1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .map(row_to_revision)
        .transpose()?
        .ok_or(EditorialError::NotFound)?;
    if rev.deleted_at.is_some() {
        return Err(EditorialError::NotFound);
    }
    // Trash only this revision: §7.3 lifecycle is independent of its text and
    // other revisions. If it was not current, current_revision_id is preserved
    // (spec §6.4 / principle 5). If it was current, promote latest non-deleted.
    sqlx::query(
        "UPDATE revisions SET deleted_at=?1, deleted_by_parent_id=NULL, is_current=0 WHERE id=?2",
    )
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    ensure_valid_current_revision_tx(&mut tx, &rev.text_id).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn restore_revision(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let mut tx = pool.begin().await?;
    let rev = sqlx::query("SELECT * FROM revisions WHERE id=?1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .map(row_to_revision)
        .transpose()?
        .ok_or(EditorialError::NotFound)?;
    let text_deleted: Option<Option<String>> =
        sqlx::query_scalar("SELECT deleted_at FROM texts WHERE id=?1")
            .bind(&rev.text_id)
            .fetch_optional(&mut *tx)
            .await?;
    match text_deleted {
        None => return Err(EditorialError::NotFound),
        Some(Some(_)) => return Err(EditorialError::Conflict("parent text is deleted".into())),
        Some(None) => {}
    }
    if rev.deleted_at.is_none() || rev.deleted_by_parent_id.is_some() {
        return Err(EditorialError::Conflict(
            "revision was deleted by parent or not deleted".into(),
        ));
    }
    // Single atomic transaction (§7.4): restore revision and only become current
    // if the text currently lacks a valid current revision.
    sqlx::query("UPDATE revisions SET deleted_at=NULL, deleted_by_parent_id=NULL WHERE id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    ensure_valid_current_revision_tx(&mut tx, &rev.text_id).await?;
    tx.commit().await?;
    Ok(())
}

/// Permanently delete already-trashed performances selected by `ids`, detaching
/// provenance links from any surviving revisions (spec §7.5: never silently
/// delete a surviving revision when a performance is permanently deleted).
async fn purge_trashed_performance_ids(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ids: Vec<String>,
) -> Result<(), sqlx::Error> {
    for id in ids {
        let log_id: Option<String> =
            sqlx::query_scalar("SELECT log_id FROM performances WHERE id=?1 AND status='trashed'")
                .bind(&id)
                .fetch_optional(&mut **tx)
                .await?
                .flatten();
        let Some(log_id) = log_id else {
            continue;
        };
        sqlx::query("UPDATE revisions SET performance_id=NULL WHERE performance_id=?1")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM event_log_events WHERE log_id=?1")
            .bind(&log_id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM performance_snapshots WHERE log_id=?1")
            .bind(&log_id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM subscriptions WHERE performance_id=?1")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM performance_samples WHERE performance_id=?1")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM spectator_visits WHERE performance_id=?1")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM performance_metrics_totals WHERE performance_id=?1")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM performances WHERE id=?1 AND status='trashed'")
            .bind(&id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Detach surviving (non-trashed) performances from texts that are about to be
/// permanently deleted, and clear cascade-trash parent pointers (spec §7.5).
async fn detach_performances_from_trashed_texts(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE performances SET text_id=NULL, trashed_by_parent_id=NULL WHERE text_id IN (SELECT id FROM texts WHERE deleted_at IS NOT NULL)",
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn detach_performances_from_trashed_texts_of_work(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    work_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE performances SET text_id=NULL, trashed_by_parent_id=NULL WHERE text_id IN (SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NOT NULL)",
    )
    .bind(work_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn detach_performances_from_text(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    text_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE performances SET text_id=NULL, trashed_by_parent_id=NULL WHERE text_id=?1")
        .bind(text_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn empty_trash(pool: &SqlitePool) -> Result<(), EditorialError> {
    let mut tx = pool.begin().await?;
    // Spec §7.1/§7.5: emptying the trash permanently deletes all items in it
    // (works, texts, revisions, and performances in trash) atomically, while
    // detaching provenance references on surviving revisions.
    let trashed_perf_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM performances WHERE status='trashed'")
            .fetch_all(&mut *tx)
            .await?;
    purge_trashed_performance_ids(&mut tx, trashed_perf_ids).await?;
    detach_performances_from_trashed_texts(&mut tx).await?;
    sqlx::query("DELETE FROM revisions WHERE deleted_at IS NOT NULL OR text_id IN (SELECT id FROM texts WHERE deleted_at IS NOT NULL)")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM texts WHERE deleted_at IS NOT NULL")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM works WHERE deleted_at IS NOT NULL")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Permanently delete a trashed work and any trashed descendants it owns
/// (trashed texts, trashed revisions and trashed performances of its texts).
pub async fn purge_work(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let mut tx = pool.begin().await?;
    let exists: Option<String> =
        sqlx::query_scalar("SELECT id FROM works WHERE id=?1 AND deleted_at IS NOT NULL")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(EditorialError::NotFound);
    }
    let trashed_perf_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM performances WHERE status='trashed' AND text_id IN (SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NOT NULL)",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    purge_trashed_performance_ids(&mut tx, trashed_perf_ids).await?;
    detach_performances_from_trashed_texts_of_work(&mut tx, id).await?;
    // Delete children first to satisfy FK constraints, and strictly limit deletion
    // to trashed texts' revisions (never touch a surviving text's revisions).
    sqlx::query("DELETE FROM revisions WHERE text_id IN (SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NOT NULL)")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM texts WHERE work_id=?1 AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let res = sqlx::query("DELETE FROM works WHERE id=?1 AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    tx.commit().await?;
    Ok(())
}

/// Permanently delete a trashed text, its trashed revisions, and performances
/// that are in the trash; detach provenance on any surviving records (§7.5).
pub async fn purge_text(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let mut tx = pool.begin().await?;
    let exists: Option<String> =
        sqlx::query_scalar("SELECT id FROM texts WHERE id=?1 AND deleted_at IS NOT NULL")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(EditorialError::NotFound);
    }
    let trashed_perf_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM performances WHERE text_id=?1 AND status='trashed'")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    purge_trashed_performance_ids(&mut tx, trashed_perf_ids).await?;
    detach_performances_from_text(&mut tx, id).await?;
    sqlx::query("DELETE FROM revisions WHERE text_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let res = sqlx::query("DELETE FROM texts WHERE id=?1 AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    tx.commit().await?;
    Ok(())
}

/// Permanently delete a trashed revision. Its originating performance is untouched.
pub async fn purge_revision(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let mut tx = pool.begin().await?;
    let text_id: Option<String> =
        sqlx::query_scalar("SELECT text_id FROM revisions WHERE id=?1 AND deleted_at IS NOT NULL")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(text_id) = text_id else {
        return Err(EditorialError::NotFound);
    };
    let res = sqlx::query("DELETE FROM revisions WHERE id=?1 AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    // Never leave current_revision_id pointing at the purged revision; promote a
    // surviving non-trashed revision if one exists and the text is live.
    ensure_valid_current_revision_tx(&mut tx, &text_id).await?;
    tx.commit().await?;
    Ok(())
}

/// Copy an existing revision's content into a new current manual revision.
/// This is the safe "restore old revision" path (creates history, no deletion).
pub async fn copy_revision_as_new_current(
    pool: &SqlitePool,
    revision_id: &str,
) -> Result<Revision, EditorialError> {
    let rev = get_revision(pool, revision_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if rev.deleted_at.is_some() {
        return Err(EditorialError::Conflict("revision is deleted".into()));
    }
    let text = get_text(pool, &rev.text_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if text.deleted_at.is_some() {
        return Err(EditorialError::Conflict("text is deleted".into()));
    }
    create_revision(
        pool,
        &rev.text_id,
        &rev.content_text,
        RevisionSource::Manual,
        None,
        None,
    )
    .await
}

pub async fn list_public_works(pool: &SqlitePool) -> Result<Vec<Work>, EditorialError> {
    let rows = sqlx::query("SELECT * FROM works WHERE deleted_at IS NULL AND visibility='public' ORDER BY updated_at DESC").fetch_all(pool).await?;
    rows.into_iter().map(row_to_work).collect()
}

pub async fn list_public_texts_for_work(
    pool: &SqlitePool,
    work_id: &str,
) -> Result<Vec<Text>, EditorialError> {
    // work must be public for texts to be effectively public
    let work = get_work(pool, work_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if work.deleted_at.is_some() || work.visibility != Visibility::Public {
        return Ok(vec![]);
    }
    let rows = sqlx::query("SELECT * FROM texts WHERE work_id=?1 AND deleted_at IS NULL AND visibility='public' ORDER BY sort_order ASC, created_at ASC, rowid ASC").bind(work_id).fetch_all(pool).await?;
    rows.into_iter().map(row_to_text).collect()
}

pub async fn get_public_text_with_current_revision(
    pool: &SqlitePool,
    text_id: &str,
) -> Result<Option<(Text, Option<Revision>)>, EditorialError> {
    let Some(text) = get_text(pool, text_id).await? else {
        return Ok(None);
    };
    if text.deleted_at.is_some() {
        return Ok(None);
    }
    let Some(work) = get_work(pool, &text.work_id).await? else {
        return Ok(None);
    };
    if work.deleted_at.is_some()
        || work.visibility != Visibility::Public
        || text.visibility != Visibility::Public
    {
        return Ok(None);
    }
    let rev = match &text.current_revision_id {
        Some(rid) => get_revision(pool, rid)
            .await?
            .filter(|r| r.deleted_at.is_none() && r.visibility == Visibility::Public),
        None => None,
    };
    Ok(Some((text, rev)))
}

/// Publicly visible revisions of a text in newest-first order.
/// Publication is hierarchical: work, text, and revision must all be public and not deleted.
/// Earlier public revisions remain public even when a newer private revision becomes current.
pub async fn list_public_revisions_for_text(
    pool: &SqlitePool,
    text_id: &str,
) -> Result<Vec<Revision>, EditorialError> {
    if effective_text_visibility(pool, text_id).await? != Visibility::Public {
        return Ok(vec![]);
    }
    let rows = sqlx::query(
        "SELECT * FROM revisions WHERE text_id=?1 AND deleted_at IS NULL AND visibility='public' ORDER BY julianday(created_at) DESC, rowid DESC",
    )
    .bind(text_id)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_revision).collect()
}

/// Fetch a specific revision only if the full work/text/revision hierarchy is public.
pub async fn get_public_revision(
    pool: &SqlitePool,
    revision_id: &str,
) -> Result<Option<Revision>, EditorialError> {
    if effective_revision_visibility(pool, revision_id).await? != Visibility::Public {
        return Ok(None);
    }
    get_revision(pool, revision_id).await
}

pub async fn list_trashed_works(pool: &SqlitePool) -> Result<Vec<Work>, EditorialError> {
    let rows =
        sqlx::query("SELECT * FROM works WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC")
            .fetch_all(pool)
            .await?;
    rows.into_iter().map(row_to_work).collect()
}
pub async fn list_trashed_texts(pool: &SqlitePool) -> Result<Vec<Text>, EditorialError> {
    let rows =
        sqlx::query("SELECT * FROM texts WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC")
            .fetch_all(pool)
            .await?;
    rows.into_iter().map(row_to_text).collect()
}
pub async fn list_trashed_revisions(pool: &SqlitePool) -> Result<Vec<Revision>, EditorialError> {
    let rows = sqlx::query(
        "SELECT * FROM revisions WHERE deleted_at IS NOT NULL ORDER BY deleted_at DESC",
    )
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(row_to_revision).collect()
}
