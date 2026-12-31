//! Minimal WebSocket client harness for integration tests (no extra crates).
//! Speaks the RFC 6455 handshake and text frames over a local TCP connection.

use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::config::Config;
use crate::live::{AppState, LiveHub};

pub async fn test_state() -> AppState {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    AppState {
        db: pool,
        hub: Arc::new(LiveHub::new()),
        config: Config {
            host: "127.0.0.1".into(),
            port: 3000,
            database_url: "sqlite::memory:".into(),
            static_dir: "static".into(),
            cookie_secure: false,
            trust_proxy: false,
            public_base_url: None,
        },
    }
}

/// Start the real router on an ephemeral localhost port.
pub async fn spawn_server(state: AppState) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let config = state.config.clone();
    let router = super::router(&config, state);
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    port
}

pub struct WsClient {
    stream: TcpStream,
}

impl WsClient {
    pub async fn connect(port: u16, log_id: &str, cookie: Option<&str>) -> Self {
        Self::connect_with_headers(port, log_id, cookie, None)
            .await
            .unwrap()
    }

    /// Returns `Err(status_line)` when the server rejects the upgrade.
    pub async fn connect_with_headers(
        port: u16,
        log_id: &str,
        cookie: Option<&str>,
        extra_header: Option<(&str, &str)>,
    ) -> Result<Self, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut req = format!(
            "GET /ws/live?log_id={log_id} HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n"
        );
        if let Some(cookie) = cookie {
            req.push_str(&format!("Cookie: {cookie}\r\n"));
        }
        if let Some((name, value)) = extra_header {
            req.push_str(&format!("{name}: {value}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();

        let mut response = Vec::new();
        let mut byte = [0u8; 1];
        while !response.ends_with(b"\r\n\r\n") {
            let n = stream.read(&mut byte).await.unwrap();
            assert!(n > 0, "connection closed during handshake");
            response.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&response);
        let status = head.lines().next().unwrap_or_default().to_string();
        if !head.starts_with("HTTP/1.1 101") {
            return Err(status);
        }
        Ok(Self { stream })
    }

    pub async fn send_text(&mut self, text: &str) {
        self.send_frame(0x1, text.as_bytes()).await;
    }

    async fn send_frame(&mut self, opcode: u8, bytes: &[u8]) {
        assert!(bytes.len() < 65536, "harness supports frames < 64 KiB");
        let mask: [u8; 4] = [0x12, 0x34, 0x56, 0x78];
        let mut frame = Vec::with_capacity(10 + bytes.len());
        frame.push(0x80 | opcode); // FIN + opcode
        if bytes.len() < 126 {
            frame.push(0x80 | bytes.len() as u8); // masked
        } else {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (i, b) in bytes.iter().enumerate() {
            frame.push(b ^ mask[i % 4]);
        }
        self.stream.write_all(&frame).await.unwrap();
    }

    /// Send a masked close frame and shut down the write half (simulates browser closing tab).
    pub async fn close(mut self) {
        let _ = self.send_frame(0x8, &[]).await;
        let _ = self.stream.shutdown().await;
    }

    pub async fn recv_json_timeout(&mut self) -> serde_json::Value {
        tokio::time::timeout(std::time::Duration::from_secs(3), self.recv_json())
            .await
            .expect("timed out waiting for WebSocket JSON message")
    }

    /// Receive the next JSON text message if one arrives within `dur`; `None` on timeout.
    pub async fn try_recv_json(&mut self, dur: std::time::Duration) -> Option<serde_json::Value> {
        tokio::time::timeout(dur, self.recv_json()).await.ok()
    }

    pub async fn recv_text(&mut self) -> String {
        loop {
            let mut header = [0u8; 2];
            self.stream.read_exact(&mut header).await.unwrap();
            let opcode = header[0] & 0x0f;
            let mut len = (header[1] & 0x7f) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                self.stream.read_exact(&mut ext).await.unwrap();
                len = u16::from_be_bytes(ext) as usize;
            } else if len == 127 {
                let mut ext = [0u8; 8];
                self.stream.read_exact(&mut ext).await.unwrap();
                len = u64::from_be_bytes(ext) as usize;
            }
            let mut payload = vec![0u8; len];
            self.stream.read_exact(&mut payload).await.unwrap();
            if opcode == 0x1 {
                return String::from_utf8(payload).unwrap();
            }
            if opcode == 0x9 {
                // Reply to server ping with pong.
                let mut pong = vec![0x8a, payload.len() as u8];
                pong.extend_from_slice(&payload);
                self.stream.write_all(&pong).await.unwrap();
            }
            // Ignore other control frames.
        }
    }

    pub async fn recv_json(&mut self) -> serde_json::Value {
        serde_json::from_str(&self.recv_text().await).unwrap()
    }
}
