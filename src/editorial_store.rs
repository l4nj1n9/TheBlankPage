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
        "SELECT * FROM texts WHERE work_id=?1 ORDER BY sort_order ASC, created_at ASC"
    } else {
        "SELECT * FROM texts WHERE work_id=?1 AND deleted_at IS NULL ORDER BY sort_order ASC, created_at ASC"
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
    sqlx::query("UPDATE texts SET work_id=?1, sort_order=?2, updated_at=?3 WHERE id=?4")
        .bind(new_work_id)
        .bind(sort_order)
        .bind(&now)
        .bind(text_id)
        .execute(pool)
        .await?;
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
        "SELECT * FROM revisions WHERE text_id=?1 ORDER BY created_at DESC"
    } else {
        "SELECT * FROM revisions WHERE text_id=?1 AND deleted_at IS NULL ORDER BY created_at DESC"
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
    let res = sqlx::query("UPDATE works SET deleted_at=?1, deleted_by_parent_id=NULL, updated_at=?1 WHERE id=?2 AND deleted_at IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    // mark texts not already deleted
    sqlx::query("UPDATE texts SET deleted_at=?1, deleted_by_parent_id=?2, updated_at=?1 WHERE work_id=?3 AND deleted_at IS NULL").bind(&now).bind(id).bind(id).execute(&mut *tx).await?;
    // mark revisions under texts of this work that are not deleted.
    sqlx::query("UPDATE revisions SET deleted_at=?1, deleted_by_parent_id=?2 WHERE text_id IN (SELECT id FROM texts WHERE work_id=?3) AND deleted_at IS NULL").bind(&now).bind(id).bind(id).execute(&mut *tx).await?;
    // Performances have their own trash lifecycle (status/trashed_at); do not touch them here.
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
    // Performances are not editorial-trash children; their lifecycle is separate.
    tx.commit().await?;
    Ok(())
}

pub async fn trash_text(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let mut tx = pool.begin().await?;
    let res = sqlx::query("UPDATE texts SET deleted_at=?1, deleted_by_parent_id=NULL, updated_at=?1 WHERE id=?2 AND deleted_at IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    sqlx::query("UPDATE revisions SET deleted_at=?1, deleted_by_parent_id=?2 WHERE text_id=?2 AND deleted_at IS NULL").bind(&now).bind(id).execute(&mut *tx).await?;
    // Performances have their own trash lifecycle (status/trashed_at); do not touch them here.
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
    // Performances are not editorial-trash children; their lifecycle is separate.
    tx.commit().await?;
    Ok(())
}

pub async fn trash_revision(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let now = now_rfc3339();
    let rev = get_revision(pool, id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if rev.deleted_at.is_some() {
        return Err(EditorialError::NotFound);
    }
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE revisions SET deleted_at=?1, deleted_by_parent_id=NULL, is_current=0 WHERE id=?2",
    )
    .bind(&now)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    // if it was current, promote latest non-deleted revision
    let next: Option<String> = sqlx::query_scalar("SELECT id FROM revisions WHERE text_id=?1 AND deleted_at IS NULL ORDER BY created_at DESC LIMIT 1").bind(&rev.text_id).fetch_optional(&mut *tx).await?;
    if let Some(next_id) = next.as_deref() {
        sqlx::query("UPDATE revisions SET is_current=1 WHERE id=?1")
            .bind(next_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE texts SET current_revision_id=?1, updated_at=?2 WHERE id=?3")
            .bind(next_id)
            .bind(&now)
            .bind(&rev.text_id)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("UPDATE texts SET current_revision_id=NULL, updated_at=?1 WHERE id=?2")
            .bind(&now)
            .bind(&rev.text_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn restore_revision(pool: &SqlitePool, id: &str) -> Result<(), EditorialError> {
    let rev = get_revision(pool, id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    let text = get_text(pool, &rev.text_id)
        .await?
        .ok_or(EditorialError::NotFound)?;
    if text.deleted_at.is_some() {
        return Err(EditorialError::Conflict("parent text is deleted".into()));
    }
    if rev.deleted_at.is_none() || rev.deleted_by_parent_id.is_some() {
        return Err(EditorialError::Conflict(
            "revision was deleted by parent or not deleted".into(),
        ));
    }
    let now = now_rfc3339();
    sqlx::query("UPDATE revisions SET deleted_at=NULL, deleted_by_parent_id=NULL WHERE id=?1")
        .bind(id)
        .execute(pool)
        .await?;
    // do not auto-make current; author can choose. But if no current exists, make it current.
    let has_current: Option<String> =
        sqlx::query_scalar("SELECT current_revision_id FROM texts WHERE id=?1")
            .bind(&rev.text_id)
            .fetch_optional(pool)
            .await?
            .flatten();
    if has_current.is_none() {
        let mut tx = pool.begin().await?;
        sqlx::query("UPDATE revisions SET is_current=0 WHERE text_id=?1")
            .bind(&rev.text_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE revisions SET is_current=1 WHERE id=?1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE texts SET current_revision_id=?1, updated_at=?2 WHERE id=?3")
            .bind(id)
            .bind(&now)
            .bind(&rev.text_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// Detach surviving performances from texts that are about to be permanently deleted.
/// Performances have an independent lifecycle (spec §7.5); they are not silently deleted.
async fn detach_performances_from_trashed_texts(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE performances SET text_id=NULL WHERE text_id IN (SELECT id FROM texts WHERE deleted_at IS NOT NULL)",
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
        "UPDATE performances SET text_id=NULL WHERE text_id IN (SELECT id FROM texts WHERE work_id=?1 AND deleted_at IS NOT NULL)",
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
    sqlx::query("UPDATE performances SET text_id=NULL WHERE text_id=?1")
        .bind(text_id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub async fn empty_trash(pool: &SqlitePool) -> Result<(), EditorialError> {
    let mut tx = pool.begin().await?;
    // Delete trashed editorial objects. Performances have a separate lifecycle,
    // but their text_id FK must be detached before texts disappear.
    detach_performances_from_trashed_texts(&mut tx).await?;
    sqlx::query("DELETE FROM revisions WHERE deleted_at IS NOT NULL")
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

/// Permanently delete a trashed work and any trashed descendants it owns.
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
    detach_performances_from_trashed_texts_of_work(&mut tx, id).await?;
    // Delete children first to satisfy FK constraints.
    sqlx::query("DELETE FROM revisions WHERE deleted_at IS NOT NULL AND text_id IN (SELECT id FROM texts WHERE work_id=?1)")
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

/// Permanently delete a trashed text and its trashed revisions.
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
    detach_performances_from_text(&mut tx, id).await?;
    sqlx::query("DELETE FROM revisions WHERE text_id=?1 AND deleted_at IS NOT NULL")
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
    let res = sqlx::query("DELETE FROM revisions WHERE id=?1 AND deleted_at IS NOT NULL")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if res.rows_affected() == 0 {
        return Err(EditorialError::NotFound);
    }
    sqlx::query("UPDATE texts SET current_revision_id=NULL WHERE current_revision_id=?1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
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
    let rows = sqlx::query("SELECT * FROM texts WHERE work_id=?1 AND deleted_at IS NULL AND visibility='public' ORDER BY sort_order ASC, created_at ASC").bind(work_id).fetch_all(pool).await?;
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
        "SELECT * FROM revisions WHERE text_id=?1 AND deleted_at IS NULL AND visibility='public' ORDER BY created_at DESC",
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
