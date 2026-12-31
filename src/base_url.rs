use crate::config::Config;
use axum::http::{HeaderMap, header};
use sqlx::SqlitePool;

/// Validate and normalize an absolute public base URL (e.g. `https://example.com`).
/// Rejects credentials, query strings, fragments and header-injection characters.
pub fn normalize_base_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    if rest.is_empty() || rest.starts_with('/') {
        return None;
    }
    if rest.chars().any(|c| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '@' | '?' | '#' | '\\' | '"' | '\'' | '<' | '>' | '`')
    }) {
        return None;
    }
    Some(trimmed.to_string())
}

fn valid_host(raw: &str) -> Option<String> {
    let h = raw.trim();
    if h.is_empty() || h.len() > 255 || h.starts_with('-') {
        return None;
    }
    if h.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        Some(h.to_string())
    } else {
        None
    }
}

fn first_forwarded_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)?
        .to_str()
        .ok()?
        .split(',')
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolve the public base URL used for absolute links in emails and feeds.
/// Priority: `PUBLIC_BASE_URL` env -> `site_settings.public_base_url` -> request Host
/// (with forwarded host/proto only when `TRUST_PROXY` is enabled).
pub async fn resolve_public_base_url(
    pool: &SqlitePool,
    config: &Config,
    headers: &HeaderMap,
) -> String {
    if let Some(env_url) = &config.public_base_url {
        if let Some(norm) = normalize_base_url(env_url) {
            return norm;
        }
    }
    let setting: Option<String> =
        sqlx::query_scalar("SELECT public_base_url FROM site_settings WHERE id=1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    if let Some(s) = setting {
        if let Some(norm) = normalize_base_url(&s) {
            return norm;
        }
    }

    let scheme = if config.trust_proxy {
        match first_forwarded_value(headers, "x-forwarded-proto").as_deref() {
            Some("https") => "https",
            Some("http") => "http",
            _ => {
                if config.cookie_secure {
                    "https"
                } else {
                    "http"
                }
            }
        }
    } else if config.cookie_secure {
        "https"
    } else {
        "http"
    };

    let host = if config.trust_proxy {
        first_forwarded_value(headers, "x-forwarded-host")
            .and_then(|h| valid_host(&h))
            .or_else(|| {
                headers
                    .get(header::HOST)
                    .and_then(|v| v.to_str().ok())
                    .and_then(valid_host)
            })
    } else {
        headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .and_then(valid_host)
    }
    .unwrap_or_else(|| "localhost".to_string());

    format!("{scheme}://{host}")
}

/// Background (non-request) variant of `resolve_public_base_url`: uses `PUBLIC_BASE_URL` /
/// `config.public_base_url` -> `site_settings.public_base_url` -> configured bind address,
/// without trusting or needing HTTP request headers.
pub async fn resolve_public_base_url_background(pool: &SqlitePool, config: &Config) -> String {
    if let Some(env_url) = &config.public_base_url {
        if let Some(norm) = normalize_base_url(env_url) {
            return norm;
        }
    }
    let setting: Option<String> =
        sqlx::query_scalar("SELECT public_base_url FROM site_settings WHERE id=1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    if let Some(s) = setting {
        if let Some(norm) = normalize_base_url(&s) {
            return norm;
        }
    }
    let scheme = if config.cookie_secure {
        "https"
    } else {
        "http"
    };
    let host = if config.host.is_empty() || config.host == "0.0.0.0" || config.host == "::" {
        "localhost".to_string()
    } else if config.host.contains(':') && !config.host.starts_with('[') {
        format!("[{}]", config.host)
    } else {
        config.host.clone()
    };
    format!("{scheme}://{host}:{}", config.port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_unsafe_or_malformed_urls() {
        assert_eq!(
            normalize_base_url("https://example.com/").as_deref(),
            Some("https://example.com")
        );
        assert_eq!(
            normalize_base_url("http://localhost:3000/sub/").as_deref(),
            Some("http://localhost:3000/sub")
        );
        assert!(normalize_base_url("ftp://example.com").is_none());
        assert!(normalize_base_url("https://").is_none());
        assert!(normalize_base_url("https:///path").is_none());
        assert!(normalize_base_url("https://user:pw@example.com").is_none());
        assert!(normalize_base_url("https://example.com/?x=1").is_none());
        assert!(normalize_base_url("https://example.com/#frag").is_none());
        assert!(normalize_base_url("https://example.com/\r\nX: y").is_none());
        assert!(normalize_base_url("/relative").is_none());
    }

    #[test]
    fn host_validation_blocks_header_and_url_injection() {
        assert!(valid_host("example.com:8443").is_some());
        assert!(valid_host("[::1]:3000").is_some());
        assert!(valid_host("evil.com@good.com").is_none());
        assert!(valid_host("evil.com/path").is_none());
        assert!(valid_host("evil.com\r\nSet-Cookie: x").is_none());
        assert!(valid_host("").is_none());
    }
}
