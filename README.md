# The Blank Page

A web platform where writing becomes a live performance. Spectators follow an author writing in real time, revisit recorded sessions through an interactive replay engine, and read the resulting texts, works, and revisions.

> Canonical specification: [`specification/EDITORIAL_MODEL_AND_LIFECYCLE.md`](specification/EDITORIAL_MODEL_AND_LIFECYCLE.md) (active source of truth), complemented by [`specification/v1/`](specification/v1/) where not contradicted. Progress log: [ROADMAP.md](ROADMAP.md).

## Architecture

- **Server only in Rust**: Axum (HTTP + WebSockets), Tokio, SQLx/SQLite (WAL, migrations applied at startup), Askama server-rendered templates.
- **Native browser frontend — zero build step**: plain HTML/CSS/JavaScript files tracked directly in `static/` and served as-is by Axum. No Node.js, npm, esbuild, bundler, or Milkdown dependency exists or is required, in development as in production.
  - `static/markdown.js` (`TbpMarkdown`): canonical Markdown subset parser/renderer, UTF-16 canonical ↔ rendered offset map, safe DOM builder (`textContent` only), and SEC rendered-text counts (§2, §3, §12).
  - `static/replay-engine.js` (`TbpReplayEngine`): deterministic event-log interpreter (UTF-16 coordinates, atomic state transitions, sequence and schema validation) and playback engine (play/pause/resume/stop, speed scaling that preserves relative intervals including idle periods, seek by time/event count with snapshot acceleration, stop-at instant, live ingestion).
  - `static/latex.css`: shared editorial typography (LaTeX-inspired measure, light/dark themes, cursor/selection styles).
  - `static/start-at-time.js`, `static/app.css`, `static/sw.js`: start-at-time scheduling UX, site chrome, and push notification service worker.
- **Exact Rust ↔ JS parity, verified without Node**: `src/markdown.rs` and `src/events/state.rs` are the authoritative Rust mirrors of the JS interpreter and renderer. `cargo test` evaluates the actual tracked `static/*.js` scripts inside [`boa_engine`](https://crates.io/crates/boa_engine) (a **dev-dependency only**, never linked into the server binary) and cross-checks thousands of states, HTML renders, counts, and offset mappings against Rust. Real browsers execute the same `static/*.js` files directly.

## Implemented highlights

- **Editorial model**: `Work` / `Text` / `Revision` hierarchy, manual revisions, revision comparison and copy-as-new-current, public/private visibility rules (earlier public revisions remain public), trash/restore with cascade to linked performances, trash retention/purge, author statistics (`/author/stats`) and dashboard.
- **Performance lifecycle**: `draft` / `scheduled` / `active` / `completed` / `cancelled` / `trashed` state machine, `start_at_time` auto-start with 5s server tick and failure alerts (email + author push), performance-bound event logs with `client_seq` idempotency, snapshots every 50 events, scheduled end (`end_at_scheduled_time`), trashed performances excluded from public surfaces, feeds, APIs, and WebSockets.
- **Distribution & community**: WebSocket live distribution (`/ws/live`) with catch-up and per-log sequence validation, RSS feed and ICS calendar, email subscriptions with double opt-in and unsubscribe tokens, durable SMTP retry queue with backoff and dead-letter state, password reset and session rotation, persistent login/subscription rate limiting, Web Push (pure-Rust VAPID key generation in `src/push.rs`, subscriptions, author auto-start alerts), site timezone support via pure-Rust TZif + POSIX parser (`src/tz.rs`).
- **Privacy-preserving audience metrics (v1 §8.3, §18)**: ~1s live sampling of SEC words/characters, concurrent and unique spectators (`performance_samples`), unique visitor counts deduplicated by per-performance domain-separated SHA-256 hashes (raw `tbp_visitor` tokens never stored), 12-month retention purge of hashed visit rows with non-personal aggregate totals, and `/api/performances/{id}/metrics`. Privacy policy & legal basis documented in [`docs/PRIVACY.md`](docs/PRIVACY.md) and served at `/privacy` (linked in the site footer).

## Development

Prerequisites: a Rust toolchain (`cargo`, `rustc`). Optionally [`just`](https://just.systems/). **Node.js/npm is not needed and not used.**

```bash
# Build (debug or release)
cargo build
cargo build --release        # or: just build

# Run the server (applies SQLite migrations automatically)
cargo run

# Run the full test suite (Rust unit/integration + Boa JS cross-checks)
cargo test --offline         # or: just test

# Format check
cargo fmt --check
```

By default the app listens on `http://127.0.0.1:3000`. Initial author setup: `http://127.0.0.1:3000/setup`. Author dashboard: `/author`. Works: `/author/works`. New performance: `/performances/new`. Live authoring screen: `/author/performances/{id}`. Replay: `/replay?log_id=...` (supports `t_ms`).

## Configuration

Configuration is read from environment variables (see `.env.example`):

| Variable | Default | Description |
|---|---|---|
| `HOST` | `127.0.0.1` | Bind address |
| `PORT` | `3000` | Listen port |
| `DATABASE_URL` | `sqlite:data/the-blank-page.db` | SQLite database URL (parent dir created on startup) |
| `STATIC_DIR` | `static` | Static files directory |
| `RUST_LOG` | `the_blank_page=debug,tower_http=debug` | Log filter |
| `COOKIE_SECURE` | `false` | Set `true` when serving over HTTPS (marks cookies `Secure`) |
| `TRUST_PROXY` | `false` | Set `true` only behind a trusted reverse proxy setting `X-Forwarded-For` / `X-Real-IP` (per-IP rate limiting) |
| `PUBLIC_BASE_URL` | (auto from Host / settings) | Canonical base URL for absolute links in emails and RSS |

SMTP and site settings (including site timezone and public base URL override) are configured in `/setup` and `/author/settings` and stored in the database.

## Deployment (production)

The application serves plain HTTP and is intended to run behind [Caddy](https://caddyserver.com/) (TLS termination, reverse proxy for HTTP and WebSockets). See [`Caddyfile.example`](Caddyfile.example).

- Build once with `cargo build --release`; deploy the binary together with `templates/` (compiled in by Askama at build time), `migrations/` (embedded at build time), and the `static/` directory.
- Set `COOKIE_SECURE=true`, `TRUST_PROXY=true` (when behind Caddy), `PUBLIC_BASE_URL`, and `DATABASE_URL`.
- Database backups: stop writes or use SQLite online backup (`VACUUM INTO`) and store a copy of `.env` / site settings.

## License

GNU Affero General Public License v3.0 (AGPL-3.0). See [LICENSE](LICENSE).
