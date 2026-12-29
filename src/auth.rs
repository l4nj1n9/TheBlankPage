use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Redirect, Response};
use sqlx::SqlitePool;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

const COOKIE_NAME: &str = "tbp_author";

#[derive(Clone)]
pub struct AuthUser {
    pub author_id: String,
    pub username: String,
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let hash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|e| e.to_string())?
        .to_string();
    Ok(hash)
}

pub fn verify_password(password: &str, password_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(password_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn argon2_semaphore() -> &'static tokio::sync::Semaphore {
    static SEM: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    // Bound concurrent Argon2 work (each instance allocates ~19 MiB) to protect both
    // async worker threads and host memory under concurrent login/reset bursts.
    SEM.get_or_init(|| tokio::sync::Semaphore::new(4))
}

/// Run Argon2 on Tokio's blocking pool so authentication never stalls an async worker.
pub async fn hash_password_async(password: String) -> Result<String, String> {
    let permit = argon2_semaphore()
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hash_password(&password)
    })
    .await
    .map_err(|e| e.to_string())?
}

pub async fn verify_password_async(password: String, password_hash: String) -> bool {
    let Ok(permit) = argon2_semaphore().acquire().await else {
        return false;
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        verify_password(&password, &password_hash)
    })
    .await
    .unwrap_or(false)
}

fn dummy_password_hash() -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| {
        hash_password("timing-equalizer-not-a-real-password")
            .unwrap_or_else(|_| "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHQ$c29tZXNhbHQ".into())
    })
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}
fn now_str() -> String {
    now()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

pub fn generate_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

pub async fn author_exists(pool: &SqlitePool) -> Result<bool, sqlx::Error> {
    let row: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM author")
        .fetch_one(pool)
        .await?;
    Ok(row.0 > 0)
}

pub async fn create_author(
    pool: &SqlitePool,
    username: &str,
    password: &str,
    email: &str,
    public_name: &str,
    site_name: &str,
) -> Result<(), String> {
    let password_hash = hash_password_async(password.to_string()).await?;
    let id = uuid::Uuid::new_v4().to_string();
    let now = now_str();
    sqlx::query("INSERT INTO author (id,username,password_hash,email,public_name,site_name,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?7)")
        .bind(id).bind(username).bind(password_hash).bind(email).bind(public_name).bind(site_name).bind(now)
        .execute(pool).await.map_err(|e| e.to_string())?;
    Ok(())
}

pub async fn verify_login(
    pool: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<Option<AuthUser>, sqlx::Error> {
    let row = sqlx::query("SELECT id, username, password_hash FROM author WHERE username = ?1")
        .bind(username)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else {
        // Equalize response timing with real Argon2 verification so login attempts
        // cannot trivially distinguish unknown usernames by latency.
        let _ =
            verify_password_async(password.to_string(), dummy_password_hash().to_string()).await;
        return Ok(None);
    };
    use sqlx::Row;
    let password_hash: String = row.get("password_hash");
    if !verify_password_async(password.to_string(), password_hash).await {
        return Ok(None);
    }
    Ok(Some(AuthUser {
        author_id: row.get("id"),
        username: row.get("username"),
    }))
}

pub async fn create_session(pool: &SqlitePool, author_id: &str) -> Result<String, sqlx::Error> {
    let token = generate_token();
    let expires = (now() + Duration::days(7)).format(&Rfc3339).unwrap();
    let created = now_str();
    sqlx::query("INSERT INTO author_sessions (token, author_id, created_at, expires_at) VALUES (?1,?2,?3,?4)")
        .bind(&token).bind(author_id).bind(created).bind(expires)
        .execute(pool).await?;
    Ok(token)
}

pub async fn delete_session(pool: &SqlitePool, token: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM author_sessions WHERE token=?1")
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

/// Remove expired sessions to keep the table bounded.
pub async fn prune_sessions(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
    let res = sqlx::query("DELETE FROM author_sessions WHERE expires_at < ?1")
        .bind(now_str())
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

pub async fn user_from_token(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<AuthUser>, sqlx::Error> {
    // Session tokens are 64 hex chars; reject obviously malformed tokens early.
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT a.id, a.username, s.expires_at FROM author_sessions s JOIN author a ON a.id=s.author_id WHERE s.token=?1"
    ).bind(token).fetch_optional(pool).await?;
    let Some(row) = row else {
        return Ok(None);
    };
    use sqlx::Row;
    let expires_at: String = row.get("expires_at");
    // Fail closed: an expired OR unparsable expiry timestamp invalidates the session.
    match OffsetDateTime::parse(&expires_at, &Rfc3339) {
        Ok(exp) if exp > now() => {}
        _ => {
            let _ = delete_session(pool, token).await;
            return Ok(None);
        }
    }
    Ok(Some(AuthUser {
        author_id: row.get("id"),
        username: row.get("username"),
    }))
}

pub fn cookie_value(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let mut it = part.trim().splitn(2, '=');
        let name = it.next()?.trim();
        let val = it.next()?.trim();
        if name == COOKIE_NAME {
            return Some(val.to_string());
        }
    }
    None
}

fn cookie_secure_flag() -> &'static str {
    match std::env::var("COOKIE_SECURE") {
        Ok(v) if matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on") => "; Secure",
        _ => "",
    }
}

pub fn session_cookie(token: &str) -> String {
    format!(
        "{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800{}",
        cookie_secure_flag()
    )
}

pub fn clear_session_cookie() -> String {
    format!(
        "{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        cookie_secure_flag()
    )
}

const CSRF_COOKIE: &str = "tbp_csrf";

pub fn generate_csrf_token() -> String {
    generate_token()
}

pub fn csrf_cookie(token: &str) -> String {
    format!(
        "{CSRF_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800{}",
        cookie_secure_flag()
    )
}

pub fn clear_csrf_cookie() -> String {
    format!(
        "{CSRF_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        cookie_secure_flag()
    )
}

pub fn csrf_from_cookie(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let mut it = part.trim().splitn(2, '=');
        let name = it.next()?.trim();
        let val = it.next()?.trim();
        if name == CSRF_COOKIE {
            return Some(val.to_string());
        }
    }
    None
}

pub fn check_csrf(headers: &HeaderMap, form_token: &str) -> Result<(), Response> {
    let Some(cookie) = csrf_from_cookie(headers) else {
        return Err((axum::http::StatusCode::FORBIDDEN, "missing csrf").into_response());
    };
    if cookie.is_empty() || cookie != form_token {
        return Err((axum::http::StatusCode::FORBIDDEN, "invalid csrf").into_response());
    }
    Ok(())
}

pub async fn check_auth(
    state: &crate::live::AppState,
    headers: &HeaderMap,
) -> Result<AuthUser, Response> {
    let Some(token) = cookie_value(headers) else {
        return Err(Redirect::to("/login").into_response());
    };
    match user_from_token(&state.db, &token).await {
        Ok(Some(user)) => Ok(user),
        _ => Err(Redirect::to("/login").into_response()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue, header};

    async fn test_pool() -> SqlitePool {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[test]
    fn csrf_cookie_roundtrip() {
        let token = generate_csrf_token();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("tbp_csrf={token}")).unwrap(),
        );
        assert_eq!(csrf_from_cookie(&headers).as_deref(), Some(token.as_str()));
        assert!(check_csrf(&headers, &token).is_ok());
    }

    #[test]
    fn csrf_rejects_missing_or_mismatch() {
        let headers = HeaderMap::new();
        assert!(check_csrf(&headers, "x").is_err());

        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static("tbp_csrf=a"));
        assert!(check_csrf(&headers, "b").is_err());
    }

    #[tokio::test]
    async fn session_validation_fails_closed_on_malformed_expiry() {
        let pool = test_pool().await;
        create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&pool)
            .await
            .unwrap();
        let token = create_session(&pool, &author_id).await.unwrap();
        assert!(user_from_token(&pool, &token).await.unwrap().is_some());

        // Corrupt the expiry format: session must be rejected and deleted.
        sqlx::query("UPDATE author_sessions SET expires_at='not-a-date' WHERE token=?1")
            .bind(&token)
            .execute(&pool)
            .await
            .unwrap();
        assert!(user_from_token(&pool, &token).await.unwrap().is_none());
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM author_sessions WHERE token=?1")
                .bind(&token)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(remaining, 0);

        // Malformed token strings are rejected without touching storage.
        assert!(user_from_token(&pool, "short").await.unwrap().is_none());
        assert!(
            user_from_token(&pool, &"z".repeat(64))
                .await
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn csrf_cookie_is_httponly_and_same_site() {
        let c = csrf_cookie("tok");
        assert!(c.contains("HttpOnly"), "{c}");
        assert!(c.contains("SameSite=Lax"), "{c}");
        let cc = clear_csrf_cookie();
        assert!(cc.contains("HttpOnly"), "{cc}");
    }

    #[test]
    fn session_cookie_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("foo=1; tbp_author=tok123; bar=2"),
        );
        assert_eq!(cookie_value(&headers).as_deref(), Some("tok123"));
    }

    #[tokio::test]
    async fn login_session_and_token_validation() {
        let pool = test_pool().await;
        create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        assert!(author_exists(&pool).await.unwrap());

        let bad = verify_login(&pool, "alice", "wrong").await.unwrap();
        assert!(bad.is_none());

        let ok = verify_login(&pool, "alice", "secret-pass")
            .await
            .unwrap()
            .unwrap();
        let token = create_session(&pool, &ok.author_id).await.unwrap();
        let user = user_from_token(&pool, &token).await.unwrap().unwrap();
        assert_eq!(user.username, "alice");

        // invalid token rejected (WS author role relies on this)
        let none = user_from_token(&pool, "bogus").await.unwrap();
        assert!(none.is_none());

        delete_session(&pool, &token).await.unwrap();
        let gone = user_from_token(&pool, &token).await.unwrap();
        assert!(gone.is_none());
    }

    #[tokio::test]
    async fn singleton_constraint_blocks_second_author() {
        let pool = test_pool().await;
        create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let second = create_author(&pool, "bob", "secret-pass", "b@b.c", "Bob", "Site").await;
        assert!(second.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM author")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn prune_sessions_removes_only_expired() {
        let pool = test_pool().await;
        create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let ok = verify_login(&pool, "alice", "secret-pass")
            .await
            .unwrap()
            .unwrap();
        let live = create_session(&pool, &ok.author_id).await.unwrap();
        let expired = create_session(&pool, &ok.author_id).await.unwrap();
        sqlx::query("UPDATE author_sessions SET expires_at=?1 WHERE token=?2")
            .bind("2000-01-01T00:00:00Z")
            .bind(&expired)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(prune_sessions(&pool).await.unwrap(), 1);
        assert!(user_from_token(&pool, &expired).await.unwrap().is_none());
        assert!(user_from_token(&pool, &live).await.unwrap().is_some());
    }
}
