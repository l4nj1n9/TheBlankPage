# The Blank Page

A web-based writing performance platform where the act of writing becomes a live experience. Watch an author create a text in real time, follow the process, and revisit recorded sessions through interactive replays.

> Status: early development (Phase 1 — technical foundation). See [SPECIFICATION.md](SPECIFICATION.md) for the functional and technical reference.

## What it is (planned)

- An author writes live; spectators follow the writing process as editing events (not a screen capture).
- The same replay engine renders a recorded event log and a live event stream.
- The final text remains accessible independently of the replay.
- Public calendar (ICS), archives, and session notifications.

## Current state

Phase 1 foundation is in place:

- Rust/Axum server (Tokio) with Askama templates.
- Public routes: `GET /` (home skeleton) and `GET /health`.
- Static assets served from `/static/*`.
- SQLite (SQLx) with migrations run at startup.
- Environment-based configuration and graceful shutdown.

Not implemented yet: sessions, event log/editor/replay, live WebSocket, auth, calendar/mailing.

## Development

Prerequisites: Rust toolchain (cargo).

```bash
cargo run
```

The app listens on `http://127.0.0.1:3000` by default.

Useful checks:

```bash
cargo test
cargo fmt --check
```

## Configuration

Configuration is read from environment variables (see `.env.example`):

| Variable | Default | Description |
|---|---|---|
| `HOST` | `127.0.0.1` | Bind address |
| `PORT` | `3000` | Listen port |
| `DATABASE_URL` | `sqlite:data/the-blank-page.db` | SQLite database URL (parent dir created on startup) |
| `STATIC_DIR` | `static` | Static files directory |
| `RUST_LOG` | `the_blank_page=debug,tower_http=debug` | Log filter |

## Deployment (production)

The application serves plain HTTP. In production it is intended to run behind [Caddy](https://caddyserver.com/), which handles TLS termination and reverse-proxies to the app (including WebSocket traffic, used in later phases).

- Development: run the app directly (`cargo run`), no Caddy required.
- Production: run the app on a private/local address and expose it only through Caddy. See [`Caddyfile.example`](Caddyfile.example).

## License

GNU Affero General Public License v3.0 (AGPL-3.0). See [LICENSE](LICENSE).
