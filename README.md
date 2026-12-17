# The Blank Page

A web-based writing performance platform where the act of writing becomes a live experience. Watch an author create a text in real time, follow the process, and revisit recorded sessions through interactive replays.

> Status: early development (Phase 6 — session management, in progress). See [SPECIFICATION.md](SPECIFICATION.md) for the functional/technical reference and [ROADMAP.md](ROADMAP.md) for handoff/status/next steps.

## What it is (planned)

- An author writes live; spectators follow the writing process as editing events (not a screen capture).
- The same replay engine renders a recorded event log and a live event stream.
- The final text remains accessible independently of the replay.
- Public calendar (ICS), archives, and session notifications.

## Current state

Implemented:

- **Phase 1 — foundation**: Rust/Axum server (Tokio), Askama templates, `GET /` (home skeleton), `GET /health`, static assets (`/static/*`), SQLite (SQLx) with migrations at startup, env-based config, graceful shutdown.
- **Phase 2 — event engine**: versioned event-log format (`the-blank-page.event-log`, v1, JSON), event model (text insert/delete/replace, cursor/selection, session start/end), deterministic document-state reconstruction (Markdown source, UTF-16 code-unit offsets), SQLite append-only persistence, tests.
- **Phase 3 — author editor (MVP)**: `/author` page with a Milkdown (`@milkdown/kit`) Markdown editor (bold/italic/headings/blockquote), per-mutation event generation (text + cursor/selection moves, v1 log), local draft autosave/restore (`localStorage`), JSON event-log export.
- **Phase 4 — replay engine (MVP)**: `/replay` page with a standalone JS replay engine (loads v1 JSON logs), play/pause, speed control, timeline scrub, in-memory snapshots, and Milkdown read-only rendering styled with LaTeX.css.
- **Phase 5 — live distribution (MVP)**: WebSocket endpoint `/ws/live` (bidirectional). Author editor sends events to server; server assigns authoritative `seq`/`t_ms`, persists to SQLite, broadcasts to spectators. Replay can connect live and catch up by `last_seq` (no reload). Minimal `log_id=live` channel (no full session model yet).
- **Phase 6 — session management (in progress)**: sessions table/model/state machine (`draft/scheduled/waiting/live/completed`), session creation + author session page, session-bound WS log, basic target/time/spectator indicators.

Not implemented yet: calendar/mailing, auth (author pages are currently unprotected — do not expose publicly), richer archives/stats.

## Development

Prerequisites: Rust toolchain (cargo), Node.js/npm (for web assets), and optionally [`just`](https://just.systems/).

Build everything (web assets + Rust):

```bash
just build
```

Or manually:

```bash
cd web && npm ci && npm run build && cd ..
cargo build
```

Run the app:

```bash
cargo run
```

The app listens on `http://127.0.0.1:3000` by default. Author dashboard: `http://127.0.0.1:3000/author` (create/list sessions). Session-bound editor: `/author/sessions/{id}`. New session: `http://127.0.0.1:3000/sessions/new`. Legacy editor (fixed `live` channel): `/author/editor`. Replay: `http://127.0.0.1:3000/replay` (load a v1 JSON event log, or click “Connect live”; supports `?log_id=...`).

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
