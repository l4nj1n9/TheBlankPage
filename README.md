# The Blank Page

A web platform where writing becomes a live performance. Spectators follow an author writing in real time, revisit recorded sessions through an interactive replay engine, and read the resulting texts, works, and revisions.

> Canonical specification: [`specification/EDITORIAL_MODEL_AND_LIFECYCLE.md`](specification/EDITORIAL_MODEL_AND_LIFECYCLE.md) (active source of truth), complemented by [`specification/v1/`](specification/v1/) where not contradicted. Progress log: [ROADMAP.md](ROADMAP.md).

## Architecture

- **Server only in Rust**: Axum (HTTP + WebSockets), Tokio, SQLx/SQLite (WAL, migrations applied at startup), Askama server-rendered templates.
- **Native browser frontend — zero build step**: plain HTML/CSS/JavaScript files tracked directly in `static/` and served as-is by Axum. No Node.js, npm, esbuild, bundler, or Milkdown dependency exists or is required, in development as in production.
  - `static/markdown.js` (`TbpMarkdown`): canonical Markdown subset parser/renderer, UTF-16 canonical ↔ rendered offset map, safe DOM builder (`textContent` only), and SEC rendered-text counts (§2, §3, §12).
  - `static/replay-engine.js` (`TbpReplayEngine`): deterministic event-log interpreter (UTF-16 coordinates, atomic state transitions, sequence and schema validation) and playback engine (play/pause/resume/stop, speed scaling that preserves relative intervals including idle periods, seek by time/event count with snapshot acceleration, stop-at instant, live ingestion).
  - `static/author-core.js` (`TbpAuthorCore`): pure live-authoring core (gesture → canonical event sequence computation, rendered `<textarea>` selection ↔ canonical UTF-16 selection mapping, local `DocumentState` mirror, lossless undo/redo stack, target & time gauge states, connection/ack latency health tracker). Zero DOM access — unit-tested inside Boa and cross-checked against Rust `DocumentState` + server `validate_payload`.
  - `static/author.js` + `static/author.css`: immersive browser live authoring controller and standalone styles (no site chrome, own stylesheet).
  - `static/latex.css`: shared editorial typography (LaTeX-inspired measure, light/dark themes, cursor/selection styles).
  - `static/start-at-time.js`, `static/app.css`, `static/sw.js`: start-at-time scheduling UX, site chrome, and push notification service worker.

### Live authoring screen (E14, v1 §§10–14)

- **Routes & page dispatch**: `GET /author/performances/{id}` renders the standalone immersive live page for `draft`, `scheduled`, and `active` performances, and the management page (`templates/author_manage.html`, with site chrome) for `completed`, `cancelled`, and `trashed` performances. `GET /author/editor` is retired: it redirects (303) to the active performance's live page, to `/author` when no performance is active, or to `/login` when unauthenticated; it never renders an editor and never touches a shared `log_id='live'` log. Reading the live page never changes performance status in the database.
- **Canonical state invariant**: canonical `{text, cursor, selection}` lives in UTF-16 code-unit offsets (`selection` is sorted `[lo, hi]` or `null`, `cursor` is the selection head; surrogate interiors rejected) and is mutated **only** by applying canonical event payloads (via `TbpAuthorCore.applyLocal`, exact mirror of Rust `DocumentState::apply`). The visible editor (`#editor-display`) is rendered from canonical text by `TbpMarkdown.renderInto` (progressive formatting with cursor/selection spans, `textContent` only); the focusable/editable `<textarea id="editor-input">` is transparent and holds `model.plainText` with selection mapped back and forth via `u16SelectionToRendered` / `renderedSelectionToU16` (click position mapping via `caretRangeFromPoint`/`caretPositionFromPoint` and segment offsets).
- **Gesture → event contract**:
  - Typing emits one `text_insert` per Unicode code point (never `text_replace`); typing over a non-empty selection emits `selection_set`, `text_delete`, then `text_insert`(s) (never `text_replace`).
  - Paste is plain text only (`text/plain` + newline normalization, never HTML) and emits exactly one `text_paste` (`start == end` when selection is collapsed, otherwise the replaced range). Cut/copy follow the same canonical event rules.
  - Backspace/Delete are surrogate-pair aware (one code point per press when collapsed, or deletion of the selected range) and never split an emoji.
  - `UndoStack` emits `history_undo` / `history_redo` carrying `{start, end, text, cursor}` so replay and `final_text` reproduce exact post-undo/redo text deterministically; pure cursor/selection changes are never pushed onto the undo stack and never clear the redo stack; a fresh text edit clears redo.
- **Start gate & lifecycle**: on `draft`/`scheduled` load, a fixed `#start-screen` overlay contains only the centered `Start` button (status notices render outside the overlay). Clicking `Start` attempts `document.documentElement.requestFullscreen()` (best-effort, failure ignored) and `POST /author/performances/{id}/start` with `Accept: application/json` / `X-Requested-With: fetch` (CSRF double-submit header + cookie). Success swaps `#start-screen` out and reveals `#live-workspace` in place **without auto-submitting or auto-starting recording**. On `active` load the workspace is shown immediately and connects to WS. `End` is always visible in the live header, asks for confirmation, and calls `POST /author/performances/{id}/end` (JSON) → completion screen (`#completion-screen`): target-reached heading styling iff achieved target ≥ target value (computed with target rules, never SEC counts), duration, SEC words/chars, spectator counts (when enabled), and `Close window` (`window.close()` with fallback navigation to `/author` if the browser blocks closing a non-script-opened tab). Status is also polled every 5s so server-side mandatory end, cancellation, or trashing transitions the UI in place. Regular non-JSON form posts to `/start` and `/end` still get `303` redirects for compatibility.
- **WebSocket protocol, durability & reconnect**:
  - Endpoint `/ws/live?log_id={performance.log_id}`. On each socket open, client sends `{"type":"hello","role":"author"}` exactly once. Server responds `hello_ack` (`last_seq`, `last_client_seq`).
  - On `hello_ack` the client resyncs from server before enabling editing: `GET /api/performances/{id}/status`, `GET /api/performances/{id}/snapshot` (404 → initial state and `from_seq = 0`, else `from_seq = snapshot.seq + 1`), then `GET /api/performances/{id}/events?from_seq=...` replayed deterministically (`TbpReplayEngine.replayFrom`). It then resends only surviving unacknowledged entries with contiguous `client_seq > hello_ack.last_client_seq` (idempotent `event_id` + `client_seq` on server). `client_seq` only advances for locally applied gestures.
  - Outgoing frame: `{"type":"author_event","event_id":...,"client_seq":N,"client_ts_ms":...,"payload":{...}}`. Client tracks in-flight events by `client_seq` (`Map`); header save indicator shows `Unsaved: N` while in-flight entries exist and `"All changes saved"` **only** when `inFlight` is empty, socket is `OPEN`, handshake acked and no resync is running. Server `ack` removes the matching `client_seq` entry; `error` frames carrying a rejected `client_seq`/`event_id` drop that rejected client sequence and reconnect/resync (and `"already connected"` is recognized without counting as a transport failure).
  - **No offline editing, no offline queue**: editing is enabled only while `phase === 'live'`, not ended, socket `OPEN`, `hello` acked, and not resyncing. On disconnect the banner explains editing is paused while the performance continues on the server (disconnect never ends or pauses the performance server-side). Reconnect uses exponential backoff `min(30s, 500ms * 2^attempt)` plus `< 250ms` jitter, guarded by a generation counter so stale sockets never resurrect; WS close codes from intentional end close the socket cleanly without reconnecting.
  - `DegradedTracker` flags degraded connection health (consecutive ack RTT > 500ms, windowed slow acks, repeated send failures, or disconnect) and surfaces a non-blocking degraded warning; it recovers only after sustained healthy acks (RTT < 200ms) for `recoveryMs` (10s).
- **SEC counts vs target counts (never conflate them)**:
  - **Target gauge & target completion** use **canonical Markdown `text`** (`TargetKind::count_achieved` / `TbpAuthorCore.countSplitWords` / `countNonWhitespaceCodePoints`, identical to `TbpMarkdown.counts(text).canonicalSplitWords` / `canonicalNonWhitespace`):
    - `Words` (`target_kind = "words"`): `text.split_whitespace().count()` — maximal runs of non-whitespace separated by Unicode `White_Space` characters. Markdown delimiters attached to text (`**bold**`) belong to the token; a standalone `---` horizontal rule counts as a word.
    - `Characters` (`target_kind = "characters"`, label "characters (no spaces)"): number of Unicode scalar values (`chars().count()`, i.e. Unicode code points) of canonical `text` for which `char::is_whitespace()` is false. Markdown delimiters (`*`, `#`, `-`) count. Note `U+FEFF` (zero-width no-break space / BOM) is **not** Unicode `White_Space`, so it counts as non-whitespace and as part of a word token.
  - **SEC counts (header stats, live sampling, past-performance stats)** use **rendered plain text** (`model.plainText`, i.e. after stripping Markdown formatting delimiters and headings/list/quote markers, with lines joined by `\n`):
    - SEC words (`words` / `stat-words`): Western word count on `plainText` — runs of Unicode `Alphabetic`/`Number` code points with internal `'` or `’` kept inside a word only when immediately followed by an alphanumeric code point (`countWesternWords`).
    - SEC characters without spaces (`secWithoutSpaces`, `stat-chars`): Unicode code points of `plainText` that are not Unicode `White_Space`.
    - SEC characters with spaces (`secWithSpaces`, shown on completion screen alongside without-spaces): total Unicode code points of `plainText` (line-break `\n` included).
  - Consequence: canonical `**hi**` gives target words = 1, target chars = 6 (four `*` + `h` + `i`), SEC words = 1, SEC chars without spaces = 2. Target gauge 2% band: target progress gauge is green when achieved ≥ linear expected progress (`target * elapsed / planned_duration`), orange for deficit `0 < deficit <= 0.02 * targetValue` (2% measured against the **final** target), red above that with strictly increasing red intensity; time gauge is normal (`<= duration`) then red with strictly increasing intensity past scheduled end when `end_at_scheduled_time` is false, and shows a neutral `"ending…"` state when server mandatory end applies.
- **Management page (`completed` / `cancelled` / `trashed`)**: completed performances expose the independent `/final-text-visibility` and `/replay-visibility` forms (each toggles its own flag and leaves the other unchanged; both are only settable on `completed` — 400 otherwise). Non-trashed manage pages offer `/publish` or `/unpublish` and `/trash` (no `/start` form). Independently trashed performances show `/restore` and `/purge` (with confirmation); performances trashed via a parent text/work cascade (`trashed_by_parent_id IS NOT NULL`) show `"Restore its text first"` and no individual restore/purge forms.
- **IME / composition limitation (v1)**: IME composition (`beforeinput` `insertCompositionText`, `compositionstart`…`compositionend`) is not recorded as individual composition events. During composition the native text changes locally without emitting log events; on `compositionend` (or non-cancelable `input` fallback) the diff between the last canonical rendered plain text and the textarea value is reconciled via `computeInputDiff` into canonical text events. Full per-keystroke IME composition replay fidelity is out of scope in v1 (spellcheck/autocorrect/autocapitalize disabled on the live textarea; Notes `<details>` on the live page documents this).
- **Exact Rust ↔ JS parity, verified without Node**: `src/markdown.rs` and `src/events/state.rs` are the authoritative Rust mirrors of the JS interpreter and renderer. `cargo test` evaluates the actual tracked `static/*.js` scripts inside [`boa_engine`](https://crates.io/crates/boa_engine) (a **dev-dependency only**, never linked into the server binary) and cross-checks thousands of states, HTML renders, counts, and offset mappings against Rust. Real browsers execute the same `static/*.js` files directly. Current suite: **195 tests passing**, including 8 E14 tests (4 Boa cross-checks of `author-core.js` against Rust `DocumentState`/`validate_payload` and 4 HTTP + real-WebSocket integration tests).

## Implemented highlights

- **Editorial model**: `Work` / `Text` / `Revision` hierarchy, manual revisions, revision comparison and copy-as-new-current, public/private visibility rules (earlier public revisions remain public), trash/restore with cascade to linked performances, trash retention/purge, author statistics (`/author/stats`) and dashboard.
- **Native immersive live authoring (E14)**: standalone fullscreen-capable live page at `/author/performances/{id}` with centered `Start` gate, progressive Markdown rendering on canonical UTF-16 event-sourced state, WS `client_seq`/`ack` durability with snapshot+events resync and no offline editing, target/time gauges, completion summary, independent past-visibility management page, and `/author/editor` retired to a redirect.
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
