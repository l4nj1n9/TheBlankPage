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

pub const SESSION_ROTATION_INTERVAL_SECS: i64 = 24 * 60 * 60;
pub const SESSION_ROTATION_GRACE_SECS: i64 = 120;

fn is_valid_token_string(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

pub async fn create_session(pool: &SqlitePool, author_id: &str) -> Result<String, sqlx::Error> {
    let token = generate_token();
    let created = now_str();
    let expires = (now() + Duration::days(7)).format(&Rfc3339).unwrap();
    sqlx::query(
        "INSERT INTO author_sessions (token, author_id, created_at, expires_at, rotated_at) VALUES (?1,?2,?3,?4,?5)",
    )
    .bind(&token)
    .bind(author_id)
    .bind(&created)
    .bind(expires)
    .bind(&created)
    .execute(pool)
    .await?;
    Ok(token)
}

/// Delete a session by its current token OR by a still-valid previous (grace) token.
pub async fn delete_session(pool: &SqlitePool, token: &str) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM author_sessions WHERE token=?1 OR prev_token=?1")
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

/// Remove expired sessions (and rows with unparsable expiry timestamps) to keep the
/// table bounded. Comparison uses julianday so fractional-second formatting differences
/// in RFC3339 strings never cause an expired session to be kept.
pub async fn prune_sessions(pool: &SqlitePool) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        "DELETE FROM author_sessions WHERE julianday(expires_at) IS NULL OR julianday(expires_at) <= julianday(?1)",
    )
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
    if !is_valid_token_string(token) {
        return Ok(None);
    }
    let now_s = now_str();
    let row = sqlx::query(
        "SELECT s.token AS session_token, a.id, a.username, s.expires_at \
         FROM author_sessions s JOIN author a ON a.id=s.author_id \
         WHERE s.token=?1 OR (s.prev_token=?1 AND julianday(s.prev_token_expires_at) > julianday(?2))",
    )
    .bind(token)
    .bind(&now_s)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    use sqlx::Row;
    let expires_at: String = row.get("expires_at");
    let session_token: String = row.get("session_token");
    // Fail closed: an expired OR unparsable expiry timestamp invalidates the session.
    match OffsetDateTime::parse(&expires_at, &Rfc3339) {
        Ok(exp) if exp > now() => {}
        _ => {
            let _ = delete_session(pool, &session_token).await;
            return Ok(None);
        }
    }
    Ok(Some(AuthUser {
        author_id: row.get("id"),
        username: row.get("username"),
    }))
}

/// Rotate a session token when it has not been rotated within the configured interval.
/// The absolute session expiry (`expires_at`, 7 days from login) is never extended.
/// The previous token stays accepted for a short grace window so concurrent in-flight
/// requests with the old cookie do not fail. Compare-and-swap on `rotated_at` guarantees
/// only one concurrent request wins and emits the new `Set-Cookie`.
pub async fn rotate_session_if_due(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<String>, sqlx::Error> {
    if !is_valid_token_string(token) {
        return Ok(None);
    }
    let row = sqlx::query(
        "SELECT expires_at, COALESCE(NULLIF(rotated_at, ''), created_at) AS rotated_base \
         FROM author_sessions WHERE token=?1",
    )
    .bind(token)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    use sqlx::Row;
    let expires_at: String = row.get("expires_at");
    let rotated_base: String = row.get("rotated_base");
    let (Ok(exp), Ok(rot)) = (
        OffsetDateTime::parse(&expires_at, &Rfc3339),
        OffsetDateTime::parse(&rotated_base, &Rfc3339),
    ) else {
        return Ok(None);
    };
    let now_dt = now();
    let interval = Duration::seconds(SESSION_ROTATION_INTERVAL_SECS);
    let grace = Duration::seconds(SESSION_ROTATION_GRACE_SECS);
    if now_dt - rot < interval || exp <= now_dt + Duration::minutes(5) {
        return Ok(None);
    }
    let new_token = generate_token();
    let now_s = now_dt.format(&Rfc3339).unwrap_or_else(|_| now_str());
    let grace_until = (now_dt + grace)
        .format(&Rfc3339)
        .unwrap_or_else(|_| now_s.clone());
    let res = sqlx::query(
        "UPDATE author_sessions \
         SET token=?1, prev_token=?2, prev_token_expires_at=?3, rotated_at=?4 \
         WHERE token=?2 AND COALESCE(NULLIF(rotated_at, ''), created_at)=?5",
    )
    .bind(&new_token)
    .bind(token)
    .bind(&grace_until)
    .bind(&now_s)
    .bind(&rotated_base)
    .execute(pool)
    .await?;
    if res.rows_affected() == 1 {
        Ok(Some(new_token))
    } else {
        Ok(None)
    }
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

fn secure_suffix(secure: bool) -> &'static str {
    if secure { "; Secure" } else { "" }
}

pub fn session_cookie(token: &str, secure: bool) -> String {
    format!(
        "{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800{}",
        secure_suffix(secure)
    )
}

pub fn clear_session_cookie(secure: bool) -> String {
    format!(
        "{COOKIE_NAME}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        secure_suffix(secure)
    )
}

const CSRF_COOKIE: &str = "tbp_csrf";

pub fn generate_csrf_token() -> String {
    generate_token()
}

pub fn csrf_cookie(token: &str, secure: bool) -> String {
    format!(
        "{CSRF_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=604800{}",
        secure_suffix(secure)
    )
}

pub fn clear_csrf_cookie(secure: bool) -> String {
    format!(
        "{CSRF_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{}",
        secure_suffix(secure)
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

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Parse a `host[:port]` or `[ipv6][:port]` authority into (lowercase host, optional port).
fn parse_authority(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.is_empty()
        || authority.contains('@')
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        let after = &rest[end + 1..];
        let port = if after.is_empty() {
            None
        } else {
            let p: u16 = after.strip_prefix(':')?.parse().ok()?;
            if p == 0 {
                return None;
            }
            Some(p)
        };
        if host.is_empty() {
            return None;
        }
        return Some((host.to_ascii_lowercase(), port));
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if host.contains(':') || host.is_empty() {
            return None;
        }
        let port: u16 = port_str.parse().ok()?;
        if port == 0 {
            return None;
        }
        return Some((host.trim_end_matches('.').to_ascii_lowercase(), Some(port)));
    }
    let host = authority.trim_end_matches('.');
    if host.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), None))
}

/// Validate the `Origin` header against `Host` when present. Browsers always send
/// `Origin` on cross-origin POST requests (and cannot forge it via JS), so checking it
/// blocks cross-site form posts and cookie-tossing CSRF from sibling subdomains even if
/// the double-submit cookie were planted by an attacker. Non-browser clients that omit
/// `Origin` still require the matching double-submit CSRF token.
pub fn origin_matches_host(headers: &HeaderMap) -> bool {
    let Some(origin_raw) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(origin) = origin_raw.to_str() else {
        return false;
    };
    let origin = origin.trim();
    if origin.is_empty() || origin.eq_ignore_ascii_case("null") {
        return false;
    }
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    let default_port: u16 = match scheme.to_ascii_lowercase().as_str() {
        "http" => 80,
        "https" => 443,
        _ => return false,
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin_authority = &rest[..authority_end];
    let rest_after = &rest[authority_end..];
    if !rest_after.is_empty() && rest_after != "/" {
        return false;
    }
    let Some((o_host, o_port)) = parse_authority(origin_authority) else {
        return false;
    };
    let Some(host_raw) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let Some((h_host, h_port)) = parse_authority(host_raw.trim()) else {
        return false;
    };
    o_host == h_host && o_port.unwrap_or(default_port) == h_port.unwrap_or(default_port)
}

pub fn check_csrf(headers: &HeaderMap, form_token: &str) -> Result<(), Response> {
    if !origin_matches_host(headers) {
        return Err((
            axum::http::StatusCode::FORBIDDEN,
            "cross-origin request rejected",
        )
            .into_response());
    }
    let Some(cookie) = csrf_from_cookie(headers) else {
        return Err((axum::http::StatusCode::FORBIDDEN, "missing csrf").into_response());
    };
    if cookie.is_empty()
        || form_token.is_empty()
        || !constant_time_eq(cookie.as_bytes(), form_token.as_bytes())
    {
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
        let c = csrf_cookie("tok", false);
        assert!(c.contains("HttpOnly"), "{c}");
        assert!(c.contains("SameSite=Lax"), "{c}");
        assert!(!c.contains("Secure"), "{c}");
        let cc = clear_csrf_cookie(false);
        assert!(cc.contains("HttpOnly"), "{cc}");
        assert!(!cc.contains("Secure"), "{cc}");
    }

    #[test]
    fn cookie_secure_attribute_follows_explicit_config() {
        assert!(
            session_cookie("tok", true).contains("HttpOnly; SameSite=Lax; Max-Age=604800; Secure")
        );
        assert!(
            session_cookie("tok", false).contains("Max-Age=604800")
                && !session_cookie("tok", false).contains("; Secure")
        );
        assert!(clear_session_cookie(true).ends_with("; Secure"));
        assert!(csrf_cookie("tok", true).ends_with("; Secure"));
        assert!(clear_csrf_cookie(true).ends_with("; Secure"));
    }

    #[test]
    fn origin_matches_host_matrix() {
        let make = |origin: Option<&str>, host: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(o) = origin {
                h.insert(header::ORIGIN, HeaderValue::from_str(o).unwrap());
            }
            if let Some(host_v) = host {
                h.insert(header::HOST, HeaderValue::from_str(host_v).unwrap());
            }
            h
        };
        // Non-browser clients omitting Origin are still handled by double-submit token.
        assert!(origin_matches_host(&make(None, None)));
        assert!(origin_matches_host(&make(None, Some("example.com"))));
        // Same origin with and without default ports, case and trailing dot.
        assert!(origin_matches_host(&make(
            Some("https://example.com"),
            Some("example.com")
        )));
        assert!(origin_matches_host(&make(
            Some("https://example.com:443"),
            Some("example.com")
        )));
        assert!(origin_matches_host(&make(
            Some("http://example.com"),
            Some("example.com:80")
        )));
        assert!(origin_matches_host(&make(
            Some("HTTP://EXAMPLE.COM./"),
            Some("example.com.")
        )));
        assert!(origin_matches_host(&make(
            Some("https://example.com:8443"),
            Some("example.com:8443")
        )));
        assert!(origin_matches_host(&make(
            Some("http://[::1]:8080"),
            Some("[::1]:8080")
        )));
        assert!(origin_matches_host(&make(
            Some("http://localhost"),
            Some("localhost")
        )));

        // Rejected cross-origin, sibling subdomain, port/scheme mismatch and malformed origins.
        assert!(!origin_matches_host(&make(
            Some("https://evil.example"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://evil.example.com"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://example.com"),
            Some("evil.example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("http://example.com"),
            Some("example.com:8080")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://example.com:8443"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://example.com"),
            Some("example.com:8443")
        )));
        assert!(!origin_matches_host(&make(
            Some("null"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("file://example.com"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://user@example.com"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://example.com/path"),
            Some("example.com")
        )));
        assert!(!origin_matches_host(&make(
            Some("https://example.com"),
            None
        )));
        assert!(!origin_matches_host(&make(
            Some("https://example.com"),
            Some("example.com:0")
        )));

        // And check_csrf enforces it even with a valid double-submit cookie.
        let mut h = make(Some("https://evil.example.com"), Some("example.com"));
        h.insert(header::COOKIE, HeaderValue::from_static("tbp_csrf=tok"));
        assert!(check_csrf(&h, "tok").is_err());
    }

    #[tokio::test]
    async fn session_rotation_preserves_expiry_supports_grace_and_blocks_stale_reuse() {
        let pool = test_pool().await;
        create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&pool)
            .await
            .unwrap();
        let old_token = create_session(&pool, &author_id).await.unwrap();
        let orig_expires: String =
            sqlx::query_scalar("SELECT expires_at FROM author_sessions WHERE token=?1")
                .bind(&old_token)
                .fetch_one(&pool)
                .await
                .unwrap();

        // Fresh session is not rotated.
        assert_eq!(
            rotate_session_if_due(&pool, &old_token).await.unwrap(),
            None
        );

        // Backdate last rotation by 25 hours -> rotation due.
        let backdated = (now() - Duration::hours(25)).format(&Rfc3339).unwrap();
        sqlx::query("UPDATE author_sessions SET rotated_at=?1 WHERE token=?2")
            .bind(&backdated)
            .bind(&old_token)
            .execute(&pool)
            .await
            .unwrap();

        let new_token = rotate_session_if_due(&pool, &old_token)
            .await
            .unwrap()
            .expect("rotation should run once due");
        assert_ne!(new_token, old_token);

        // Both tokens authenticate within the grace window.
        assert!(user_from_token(&pool, &new_token).await.unwrap().is_some());
        assert!(user_from_token(&pool, &old_token).await.unwrap().is_some());

        // Absolute expiry unchanged.
        let after_exp: String =
            sqlx::query_scalar("SELECT expires_at FROM author_sessions WHERE token=?1")
                .bind(&new_token)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(after_exp, orig_expires);

        // Second rotation immediately afterwards is a no-op; presenting old token again
        // never rotates it out into a competing session token.
        assert_eq!(
            rotate_session_if_due(&pool, &new_token).await.unwrap(),
            None
        );
        assert_eq!(
            rotate_session_if_due(&pool, &old_token).await.unwrap(),
            None
        );

        // Expire grace window -> old token rejected, new token still valid.
        sqlx::query("UPDATE author_sessions SET prev_token_expires_at='2000-01-01T00:00:00Z' WHERE token=?1")
            .bind(&new_token)
            .execute(&pool)
            .await
            .unwrap();
        assert!(user_from_token(&pool, &old_token).await.unwrap().is_none());
        assert!(user_from_token(&pool, &new_token).await.unwrap().is_some());

        // Logout presenting a grace token revokes the whole session.
        sqlx::query("UPDATE author_sessions SET prev_token_expires_at=?1 WHERE token=?2")
            .bind((now() + Duration::minutes(2)).format(&Rfc3339).unwrap())
            .bind(&new_token)
            .execute(&pool)
            .await
            .unwrap();
        delete_session(&pool, &old_token).await.unwrap();
        assert!(user_from_token(&pool, &new_token).await.unwrap().is_none());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM author_sessions")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn prune_sessions_removes_unparsable_expiry_and_user_from_token_cleans_row() {
        let pool = test_pool().await;
        create_author(&pool, "alice", "secret-pass", "a@b.c", "Alice", "Site")
            .await
            .unwrap();
        let author_id: String = sqlx::query_scalar("SELECT id FROM author")
            .fetch_one(&pool)
            .await
            .unwrap();
        let malformed = create_session(&pool, &author_id).await.unwrap();
        sqlx::query("UPDATE author_sessions SET expires_at='9999-not-a-date' WHERE token=?1")
            .bind(&malformed)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(prune_sessions(&pool).await.unwrap(), 1);

        // Lexicographically tricky expiry: '...10:00:00Z' vs now with fractional seconds —
        // a session expired at 10:00:00Z must not survive because 'Z' > '.' in string order.
        let tricky = create_session(&pool, &author_id).await.unwrap();
        sqlx::query("UPDATE author_sessions SET expires_at=?1 WHERE token=?2")
            .bind((now() - Duration::seconds(2)).format(&Rfc3339).unwrap())
            .bind(&tricky)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(prune_sessions(&pool).await.unwrap(), 1);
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
