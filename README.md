# The Blank Page

A web-based writing performance platform where the act of writing becomes a live experience. Watch an author create a text in real time, follow the process, and revisit recorded sessions through interactive replays.

> Status: early prototype — **realignment in progress** against the canonical spec package. See [`specification/`](specification/README.md) (source of truth) and [ROADMAP.md](ROADMAP.md).

## Current state (prototype, being realigned)

Implemented prototype pieces (to be aligned with `specification/`):

- **Foundation**: Rust/Axum server (Tokio), Askama templates, `GET /` (home skeleton), `GET /health`, static assets (`/static/*`), SQLite (SQLx) with migrations at startup, env-based config, graceful shutdown.
- **Event engine (v2 prototype)**: versioned event-log format (`the-blank-page.event-log`, v2, JSON), event envelope (`event_id`, `schema_version`, `seq`, server `t_ms`, optional `client_ts_ms`), text/cursor/selection + paste/undo/redo/start/end event types (contract), deterministic reconstruction (UTF-16 offsets), idempotent append, snapshots table, tests.
- **Author editor (prototype)**: `/author` page with a Milkdown (`@milkdown/kit`) Markdown editor (bold/italic/headings/blockquote), per-mutation event generation, local draft autosave/restore (`localStorage`), JSON event-log export.
- **Replay engine (prototype)**: `/replay` page with a standalone JS replay engine (loads v1 JSON logs), play/pause, speed control, timeline scrub, in-memory snapshots, and Milkdown read-only rendering styled with LaTeX.css.
- **Live distribution (prototype)**: WebSocket endpoint `/ws/live` (bidirectional). Author editor sends events to server; server assigns authoritative `seq`/`t_ms`, persists to SQLite, broadcasts to spectators. Replay can connect live and catch up by `last_seq`.
- **Performance management (prototype)**: performances table/model/state machine (`draft/scheduled/active/completed/cancelled/trashed`), performance creation + author performance page, performance-bound WS log, basic target/time/spectator indicators.
- **Editorial model (in progress)**: `Work/Text/Revision` foundation, manual revisions, hierarchical visibility, trash/restore/purge for works/texts/revisions and trashed performances, public work/text/revision pages, and performance-to-revision creation on end.

Known gaps vs canonical spec: stronger rate limiting/hardening, full undo/redo semantic capture (current: markers + diff text effects; replayed text is deterministic), push keygen depends on Node at setup (pragmatic), email retry/templating, richer stats/dashboard, accessibility/security audit. Implemented: SMTP setup + password reset + double opt-in subscription + unsubscribe, durable DB-backed rate limits (login/setup/reset/SMTP test/subscribe/push), COOKIE_SECURE env, snapshot seek (server/API/replay bootstrap), VAPID keys stored/generated at setup, SW + browser push subscribe, push send on schedule/cancel, RSS/ICS, cancel/trash/restore/purge. See `specification/IMPLEMENTATION_PLAN.md`.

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

The app listens on `http://127.0.0.1:3000` by default. Author dashboard: `http://127.0.0.1:3000/author`. Works: `/author/works`. New performance: `http://127.0.0.1:3000/performances/new`. Performance editor: `/author/performances/{id}`. Legacy editor (fixed `live` channel): `/author/editor`. Replay: `http://127.0.0.1:3000/replay` (load a v1 JSON event log, or click “Connect live”; supports `?log_id=...&t_ms=...`).

> **DB reset required after realignment steps** (migrations were rewritten): `rm -f data/the-blank-page.db*` then run again.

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
