use sqlx::SqlitePool;
use web_push::{
    ContentEncoding, HyperWebPushClient, SubscriptionInfo, VapidSignatureBuilder, WebPushClient,
    WebPushMessageBuilder,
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

pub fn generate_vapid() -> Result<VapidSettings, String> {
    // Generate EC P-256 keypair via Node (available in this project toolchain).
    let script = r#"
const {generateKeyPairSync} = require('crypto');
const {privateKey, publicKey} = generateKeyPairSync('ec', {namedCurve:'prime256v1'});
const jwkPriv = privateKey.export({format:'jwk'});
const jwkPub = publicKey.export({format:'jwk'});
function b64uToBuf(s){ s=s.replace(/-/g,'+').replace(/_/g,'/'); while(s.length%4) s+='='; return Buffer.from(s,'base64'); }
function bufToB64u(b){ return Buffer.from(b).toString('base64').replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,''); }
const priv = bufToB64u(b64uToBuf(jwkPriv.d));
const pub = bufToB64u(Buffer.concat([Buffer.from([4]), b64uToBuf(jwkPub.x), b64uToBuf(jwkPub.y)]));
console.log(JSON.stringify({private:priv,public:pub}));
"#;
    let out = std::process::Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| format!("node not available for VAPID generation: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    Ok(VapidSettings {
        public: v["public"].as_str().unwrap_or_default().to_string(),
        private: v["private"].as_str().unwrap_or_default().to_string(),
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

pub async fn send_push_to_all(pool: &SqlitePool, title: &str, body: &str) -> Result<usize, String> {
    let vapid = load_vapid(pool).await?;
    if vapid.public.trim().is_empty() || vapid.private.trim().is_empty() {
        return Ok(0);
    }
    let rows = sqlx::query(
        "SELECT endpoint, p256dh, auth FROM push_subscriptions WHERE unsubscribed_at IS NULL",
    )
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
        let sub = SubscriptionInfo::new(endpoint, p256dh, auth);
        let sig_builder = match VapidSignatureBuilder::from_base64_no_sub(
            &vapid.private,
            web_push::URL_SAFE_NO_PAD,
        ) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let mut sig_builder = sig_builder.add_sub_info(&sub);
        sig_builder.add_claim("sub", "mailto:admin@example.invalid");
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
        if client.send(msg).await.is_ok() {
            sent += 1;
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
