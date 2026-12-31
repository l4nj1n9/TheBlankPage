use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use sqlx::SqlitePool;
use web_push::{
    ContentEncoding, HyperWebPushClient, SubscriptionInfo, VapidSignatureBuilder, WebPushClient,
    WebPushError, WebPushMessageBuilder,
};

#[derive(Debug, Clone)]
pub struct VapidSettings {
    pub public: String,
    pub private: String,
}

pub async fn load_vapid(pool: &SqlitePool) -> Result<VapidSettings, String> {
    let row = sqlx::query("SELECT vapid_public, vapid_private FROM site_settings WHERE id=1")
        .fetch_one(pool)
        .await
        .map_err(|e| e.to_string())?;
    use sqlx::Row;
    Ok(VapidSettings {
        public: row.get("vapid_public"),
        private: row.get("vapid_private"),
    })
}

pub async fn save_vapid(pool: &SqlitePool, public: &str, private: &str) -> Result<(), String> {
    sqlx::query("UPDATE site_settings SET vapid_public=?1, vapid_private=?2 WHERE id=1")
        .bind(public)
        .bind(private)
        .execute(pool)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Generate a VAPID P-256 keypair natively in Rust (no external `node` subprocess).
/// - `private`: base64url(no-pad) of the 32-byte scalar (what `web_push` expects).
/// - `public`: base64url(no-pad) of the 65-byte uncompressed SEC1 point (`applicationServerKey`).
pub fn generate_vapid() -> Result<VapidSettings, String> {
    let secret = loop {
        let raw: [u8; 32] = rand::random();
        if let Ok(sk) = p256::SecretKey::from_slice(&raw) {
            break sk;
        }
    };
    let private_bytes = secret.to_bytes();
    let point = secret.public_key().to_encoded_point(false);
    Ok(VapidSettings {
        public: URL_SAFE_NO_PAD.encode(point.as_bytes()),
        private: URL_SAFE_NO_PAD.encode(&private_bytes[..]),
    })
}

pub async fn ensure_vapid(pool: &SqlitePool) -> Result<VapidSettings, String> {
    let mut s = load_vapid(pool).await?;
    if s.public.trim().is_empty() || s.private.trim().is_empty() {
        s = generate_vapid()?;
        save_vapid(pool, &s.public, &s.private).await?;
    }
    Ok(s)
}

fn decode_b64url(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() {
        return None;
    }
    let unpadded = s.trim_end_matches('=');
    if unpadded.contains('=') {
        return None;
    }
    URL_SAFE_NO_PAD.decode(unpadded).ok()
}

/// Validate Web Push subscription keys per RFC 8291 / Web Push API:
/// `p256dh` is a 65-byte uncompressed P-256 point and `auth` is a 16-byte secret.
pub fn are_valid_keys(p256dh: &str, auth: &str) -> bool {
    let Some(raw_key) = decode_b64url(p256dh) else {
        return false;
    };
    let Some(raw_auth) = decode_b64url(auth) else {
        return false;
    };
    if raw_key.len() != 65 || raw_key.first() != Some(&4) || raw_auth.len() != 16 {
        return false;
    }
    p256::PublicKey::from_sec1_bytes(&raw_key).is_ok()
}

/// Basic SSRF guard for browser push endpoints: HTTPS only, no userinfo,
/// and reject loopback/private/link-local IP literals and localhost names.
pub fn is_valid_endpoint(endpoint: &str) -> bool {
    if endpoint.len() > 2048 || !endpoint.starts_with("https://") {
        return false;
    }
    let rest = &endpoint["https://".len()..];
    let authority = match rest.find('/') {
        Some(idx) => &rest[..idx],
        None => rest,
    };
    if authority.is_empty()
        || authority.contains('@')
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    // Strip port (handling bracketed IPv6 literals).
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        let Some(end) = stripped.find(']') else {
            return false;
        };
        let after = &stripped[end + 1..];
        if !after.is_empty() && !after.starts_with(':') {
            return false;
        }
        &stripped[..end]
    } else {
        if authority.matches(':').count() > 1 {
            return false; // bare IPv6 without brackets
        }
        match authority.split_once(':') {
            Some((h, port)) => {
                if port.is_empty() || port.parse::<u16>().is_err() {
                    return false;
                }
                h
            }
            None => authority,
        }
    };
    let host_lower = host.to_ascii_lowercase();
    if host_lower == "localhost" || host_lower.ends_with(".localhost") {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                !(v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast())
            }
            std::net::IpAddr::V6(v6) => {
                !(v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local() || {
                    let seg = v6.segments();
                    (seg[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                })
            }
        };
    }
    // Domain name: must contain at least one dot and valid characters.
    if !host_lower.contains('.') {
        return false;
    }
    host_lower
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn vapid_contact_claim(pool_smtp_from: Option<String>) -> String {
    pool_smtp_from
        .map(|s| s.trim().to_string())
        .filter(|s| s.contains('@') && !s.chars().any(|c| c.is_whitespace()))
        .map(|email| format!("mailto:{email}"))
        .unwrap_or_else(|| "mailto:admin@example.invalid".to_string())
}

pub async fn send_push_to_all(pool: &SqlitePool, title: &str, body: &str) -> Result<usize, String> {
    send_push_filtered(pool, title, body, false).await
}

/// Send Web Push only to subscriptions the authenticated author explicitly registered
/// for author alerts (`is_author = 1`). Public readers (`is_author = 0`) never receive
/// internal author alerts such as auto-start or popup-blocking failures (spec v1 §8.2).
pub async fn send_push_to_author(
    pool: &SqlitePool,
    title: &str,
    body: &str,
) -> Result<usize, String> {
    send_push_filtered(pool, title, body, true).await
}

async fn send_push_filtered(
    pool: &SqlitePool,
    title: &str,
    body: &str,
    only_author: bool,
) -> Result<usize, String> {
    let vapid = load_vapid(pool).await?;
    if vapid.public.trim().is_empty() || vapid.private.trim().is_empty() {
        return Ok(0);
    }
    let contact = vapid_contact_claim(
        sqlx::query_scalar::<_, String>("SELECT smtp_from FROM site_settings WHERE id=1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten(),
    );
    let rows = sqlx::query(
        "SELECT endpoint, p256dh, auth FROM push_subscriptions \
         WHERE unsubscribed_at IS NULL AND (?1 = 0 OR is_author = 1)",
    )
    .bind(if only_author { 1i64 } else { 0i64 })
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())?;
    let client = HyperWebPushClient::new();
    let mut sent = 0usize;
    let payload = serde_json::json!({"title": title, "body": body}).to_string();
    for row in rows {
        use sqlx::Row;
        let endpoint: String = row.get("endpoint");
        let p256dh: String = row.get("p256dh");
        let auth: String = row.get("auth");
        if !is_valid_endpoint(&endpoint) || !are_valid_keys(&p256dh, &auth) {
            continue;
        }
        let sub = SubscriptionInfo::new(endpoint.clone(), p256dh, auth);
        let sig_builder = match VapidSignatureBuilder::from_base64_no_sub(
            &vapid.private,
            web_push::URL_SAFE_NO_PAD,
        ) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let mut sig_builder = sig_builder.add_sub_info(&sub);
        sig_builder.add_claim("sub", contact.as_str());
        let sig = match sig_builder.build() {
            Ok(s) => s,
            Err(_) => continue,
        };
        let mut builder = WebPushMessageBuilder::new(&sub);
        builder.set_payload(ContentEncoding::Aes128Gcm, payload.as_bytes());
        builder.set_vapid_signature(sig);
        let msg = match builder.build() {
            Ok(m) => m,
            Err(_) => continue,
        };
        match client.send(msg).await {
            Ok(_) => sent += 1,
            Err(e) => {
                if matches!(
                    e,
                    WebPushError::EndpointNotValid | WebPushError::EndpointNotFound
                ) {
                    let now = time::OffsetDateTime::now_utc()
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into());
                    let _ = sqlx::query(
                        "UPDATE push_subscriptions SET unsubscribed_at=?1 WHERE endpoint=?2",
                    )
                    .bind(&now)
                    .bind(&endpoint)
                    .execute(pool)
                    .await;
                }
            }
        }
    }
    Ok(sent)
}

pub fn spawn_notify_push(pool: SqlitePool, title: String, body: String) {
    tokio::spawn(async move {
        match send_push_to_all(&pool, &title, &body).await {
            Ok(n) => {
                if n > 0 {
                    tracing::info!(sent = n, "push notifications sent");
                }
            }
            Err(e) => tracing::error!(%e, "push notification failed"),
        }
    });
}

pub fn spawn_notify_author_push(pool: SqlitePool, title: String, body: String) {
    tokio::spawn(async move {
        match send_push_to_author(&pool, &title, &body).await {
            Ok(n) => {
                if n > 0 {
                    tracing::info!(sent = n, "author push notifications sent");
                }
            }
            Err(e) => tracing::error!(%e, "author push notification failed"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_vapid_keys_are_accepted_by_web_push() {
        let v = generate_vapid().unwrap();
        let priv_bytes = URL_SAFE_NO_PAD.decode(&v.private).unwrap();
        let pub_bytes = URL_SAFE_NO_PAD.decode(&v.public).unwrap();
        assert_eq!(priv_bytes.len(), 32);
        assert_eq!(pub_bytes.len(), 65);
        assert_eq!(pub_bytes[0], 4);
        assert_eq!(
            p256::SecretKey::from_slice(&priv_bytes)
                .unwrap()
                .public_key()
                .to_encoded_point(false)
                .as_bytes(),
            &pub_bytes[..]
        );
        // Must be accepted by web_push's own ES256 loader.
        assert!(
            VapidSignatureBuilder::from_base64_no_sub(&v.private, web_push::URL_SAFE_NO_PAD)
                .is_ok()
        );
    }

    #[test]
    fn subscription_key_validation_checks_lengths_and_curve_points() {
        let secret = p256::SecretKey::from_slice(&[7u8; 32]).unwrap();
        let pub_bytes = secret.public_key().to_encoded_point(false);
        let p256dh = URL_SAFE_NO_PAD.encode(pub_bytes.as_bytes());
        let auth = URL_SAFE_NO_PAD.encode([42u8; 16]);
        assert!(are_valid_keys(&p256dh, &auth));
        assert!(are_valid_keys(&format!("{p256dh}="), &format!("{auth}==")));
        assert!(!are_valid_keys("invalid!!!", &auth));
        assert!(!are_valid_keys(&URL_SAFE_NO_PAD.encode([4u8; 64]), &auth)); // not 65 bytes
        assert!(!are_valid_keys(&URL_SAFE_NO_PAD.encode([4u8; 65]), &auth)); // not a curve point
        assert!(!are_valid_keys(&p256dh, &URL_SAFE_NO_PAD.encode([1u8; 12]))); // short auth
        assert!(!are_valid_keys(&p256dh, "ab=cd"));
    }

    #[test]
    fn push_endpoint_ssrf_guard() {
        assert!(is_valid_endpoint("https://push.example.com/sub/abc?k=1"));
        assert!(is_valid_endpoint("https://fcm.googleapis.com/fcm/send/xyz"));
        assert!(!is_valid_endpoint("http://push.example.com/sub/abc"));
        assert!(!is_valid_endpoint("https://user:pw@push.example.com/sub"));
        assert!(!is_valid_endpoint("https://localhost/push"));
        assert!(!is_valid_endpoint("https://foo.localhost/push"));
        assert!(!is_valid_endpoint("https://127.0.0.1/push"));
        assert!(!is_valid_endpoint("https://10.1.2.3/push"));
        assert!(!is_valid_endpoint("https://169.254.169.254/latest"));
        assert!(!is_valid_endpoint("https://192.168.1.5:8443/push"));
        assert!(!is_valid_endpoint("https://[::1]/push"));
        assert!(!is_valid_endpoint("https://[fd00::1]/push"));
        assert!(!is_valid_endpoint("https://[fe80::1]/push"));
        assert!(!is_valid_endpoint("https://intranet/push"));
        assert!(!is_valid_endpoint("https://push.example.com:99999/push"));
    }
}
