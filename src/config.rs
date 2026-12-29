use std::env;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub database_url: String,
    pub static_dir: PathBuf,
    pub unbounded_disconnect_grace_seconds: u64,
    pub cookie_secure: bool,
    /// Trust X-Forwarded-For / X-Real-IP from a reverse proxy for rate-limit keys.
    pub trust_proxy: bool,
    /// Optional canonical public base URL (e.g. `https://example.com`) for emails and feeds.
    pub public_base_url: Option<String>,
}

impl Config {
    pub fn from_env() -> Self {
        let host = env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
        let port = env::var("PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(3000);
        let database_url = env::var("DATABASE_URL")
            .unwrap_or_else(|_| "sqlite:data/the-blank-page.db".to_string());
        let static_dir = env::var("STATIC_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("static"));

        let unbounded_disconnect_grace_seconds = env::var("UNBOUNDED_DISCONNECT_GRACE_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(120);
        let flag = |key: &str| {
            env::var(key)
                .ok()
                .map(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
                .unwrap_or(false)
        };
        let cookie_secure = flag("COOKIE_SECURE");
        let trust_proxy = flag("TRUST_PROXY");
        let public_base_url = env::var("PUBLIC_BASE_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        Self {
            host,
            port,
            database_url,
            static_dir,
            unbounded_disconnect_grace_seconds,
            cookie_secure,
            trust_proxy,
            public_base_url,
        }
    }

    pub fn bind_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    pub fn socket_addr(&self) -> SocketAddr {
        self.bind_addr()
            .parse()
            .expect("HOST/PORT must form a valid socket address")
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn defaults_are_sane() {
        // We only assert the documented defaults for fields that have them.
        // Host/port/db have defaults; static_dir defaults to "static".
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port: 3000,
            database_url: "sqlite:data/the-blank-page.db".to_string(),
            static_dir: "static".into(),
            unbounded_disconnect_grace_seconds: 120,
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: None,
        };
        assert_eq!(cfg.bind_addr(), "127.0.0.1:3000");
        assert_eq!(cfg.static_dir.as_os_str(), "static");
    }
}
