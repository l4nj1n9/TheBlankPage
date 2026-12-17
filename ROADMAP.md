# ROADMAP / Handoff

This document is the handoff reference for continuing The Blank Page. It is factual and aligned with `SPECIFICATION.md` (the functional/technical source of truth).

## 1. Context

- **Project**: The Blank Page — web platform for literary writing as a live performance (real-time writing, event-based replay, final text accessible independently).
- **Repo**: `/home/steph/Perso/Projects/TheBlankPage` (git, branch `main`).
- **Spec**: `SPECIFICATION.md` (v0.1). Open design decisions are listed in spec §14 — **do not invent answers**; raise them when blocking.
- **License**: AGPL-3.0 (`LICENSE`).
- **Working directive (user)**: update documentation in the same pass (at least `README.md`, and this roadmap when relevant) and commit after every significant change.

## 2. How to build / run / verify

Prerequisites: Rust toolchain (`cargo`), Node.js/npm, optional `just`.

```bash
just build          # builds web assets then cargo build
# or manually:
cd web && npm ci && npm run build && cd ..
cargo build

cargo run           # serves plain HTTP on http://127.0.0.1:3000
cargo test          # Rust tests
cargo fmt --check
```

- Author editor: `http://127.0.0.1:3000/author`
- Replay: `http://127.0.0.1:3000/replay` (load a v1 JSON log file, or click “Connect live”)

Generated (gitignored) web assets: `static/author.js`, `static/author.css`, `static/replay.js`, `static/replay.css`, `static/latex.css`. Source lives in `web/src/`.

Config (env vars, see `.env.example`): `HOST` (default `127.0.0.1`), `PORT` (`3000`), `DATABASE_URL` (`sqlite:data/the-blank-page.db`), `STATIC_DIR` (`static`), `RUST_LOG`.

## 3. Decisions taken (confirmed)

- **Phase 1**: env-var config only; public basic pages = `/` + `/health`; minimal extra deps accepted: `tower-http` (static/trace) + `tracing`/`tracing-subscriber`; crate/binary `the_blank_page`; `SPECIFICATION.md` left untouched. Dev runs without Caddy; prod behind Caddy.
- **Phase 2**: canonical event-log format = versioned JSON document `{"format":"the-blank-page.event-log","version":1,"events":[...]}`. Text offsets = **UTF-16 code units** (format contract, JS/web-native), validated (bounds + no split surrogate pair). Line breaks / formatting are modeled as text mutations (`text_insert`/`text_delete`/`text_replace`), not separate redundant event types. `t_ms` = milliseconds relative to log/session start (`u64`). Persistence = SQLite table `event_log_events` keyed by `log_id` (no full session table yet).
- **Phase 3**: editor built with Milkdown `@milkdown/kit` (not `@milkdown/crepe`), local build (`web/` + esbuild, output to `static/`), `justfile` with `build`. Persistence P1 = browser `localStorage`. Event emitted on every mutation (text + cursor/selection moves). Minimum formatting: bold/italic/headings/blockquote. `/author` has no auth for now.
- **Phase 4**: replay rendering = R3 (Milkdown read-only) styled with LaTeX.css. Playback based on `t_ms` with speed multiplier. Snapshots in-memory (every 200 events). `/replay` loads local JSON log file for validation.
- **Phase 5**: bidirectional WebSocket `/ws/live?log_id=live`. Server is authoritative for `seq` and `t_ms`; author sends payload, server persists + acks + broadcasts; spectator catches up by `last_seq` then receives live events. Minimal single `log_id=live` channel (no session model yet).
- **Caddy/proxy**: app serves plain HTTP. Caddy reverse proxy handles TLS and forwards WebSocket upgrades automatically (no extra directive). Any other proxy must forward `Upgrade`/`Connection` and support long-lived WS.

## 4. What is implemented (done)

### Phase 1 — foundation
- `Cargo.toml` (bin `the_blank_page`, edition 2024), `src/main.rs`, `src/lib.rs`, `src/config.rs`, `src/db.rs`, `src/routes/{mod,health,pages}.rs`.
- Routes: `GET /` (Askama home skeleton), `GET /health` (`{"status":"ok"}`), `GET /static/*`.
- SQLite connect + migrations at startup (`migrations/0001_initial.sql` baseline), graceful shutdown, tracing logs.
- `templates/base.html`, `templates/home.html`, `static/app.css`, `.env.example`, `Caddyfile.example`.

### Phase 2 — event engine
- `src/events/{mod,model,format,state,store}.rs`.
- Event model (`EventEnvelope { seq, t_ms, kind, payload }`), kinds: `text_insert`, `text_delete`, `text_replace`, `cursor_move`, `selection_set`, `session_start`, `session_end`.
- Payloads (serde-tagged `type`, snake_case): `text_insert{pos,text}`, `text_delete{start,end}`, `text_replace{start,end,text}`, `cursor_move{pos}`, `selection_set{start,end}`, `session_start{}`, `session_end{}`.
- Log format: `EVENT_LOG_FORMAT = "the-blank-page.event-log"`, `EVENT_LOG_VERSION = 1`; JSON round-trip; rejects unknown format/version.
- Deterministic state reconstruction (`DocumentState { text, cursor, selection }`, UTF-16 offsets, boundary/surrogate validation, contiguous-seq replay).
- Store: `append_event`, `read_events`, `read_events_from`, `next_seq`, `load_state` over SQLite.
- Migration `migrations/0002_event_log_events.sql` (`event_log_events(log_id, seq, t_ms, kind, payload, recorded_at)`, PK `(log_id,seq)`).

### Phase 3 — author editor (MVP)
- `templates/author.html`, route `GET /author`.
- `web/src/author.js`, `web/src/author.css` (Milkdown commonmark+history+listener). Built to `static/author.js/css`.
- Per-mutation event generation (diff-based text events + cursor moves; selection moves emitted on selection changes, best-effort PM->markdown offset mapping for supported subset).
- Local draft autosave/restore (`localStorage` key `the-blank-page:draft:v1`), JSON log export.
- `justfile` (`build`, `web`, `test`, `fmt`).

### Phase 4 — replay engine (MVP)
- `web/src/replay-engine.js` (pure JS: `applyEvent`, `ReplayEngine` with snapshots, `stateAt`, `indexAtTime`).
- `web/src/replay.js`, `web/src/replay.css`, `templates/replay.html`, route `GET /replay`.
- Play/pause, speed (0.5/1/2/4×), timeline scrub, time display, load local JSON log file.
- Renders with Milkdown read-only + LaTeX.css (`static/latex.css` copied at build).

### Phase 5 — live distribution (MVP)
- `src/live.rs`: `AppState { db, hub, config }`, `LiveHub` (per-`log_id` broadcast channel + started_at).
- WS `/ws/live?log_id=live` (`src/routes/mod.rs`).
- Protocol (JSON):
  - client hello: `{"type":"hello","role":"author"}` or `{"type":"hello","role":"spectator","last_seq":<n|-1>}`
  - author publish: `{"type":"author_event","payload":{...EventPayload...}}`
  - server event: `{"type":"event","event":{seq,t_ms,kind,payload}}`
  - server ack: `{"type":"ack","seq":...,"t_ms":...}`
  - server error: `{"type":"error","message":"..."}`
- Server assigns authoritative `seq`/`t_ms`, persists event, broadcasts to spectators; spectator catchup from DB (`read_events_from`) then live.
- Author JS sends payloads over WS and records acked events; fallback to local-only when WS unavailable. Replay JS has “Connect live” + reconnect with `last_seq`.

### Phase 6 — session management (in progress)
- Migration `migrations/0003_sessions.sql` (`sessions` table).
- `src/sessions.rs`, `src/sessions_store.rs`: session model/status machine (`draft/scheduled/waiting/live/completed`, no `interrupted`), create/start/end/open-waiting, single-live-session enforcement.
- Routes: `GET /author` (dashboard), `GET /author/editor` (legacy), `GET /author/sessions`, `GET /sessions/new`, `GET/POST /sessions`, `GET /sessions/{id}`, `GET /author/sessions/{id}`, `POST /author/sessions/{id}/start|end|waiting|publish|unpublish`, `GET /api/sessions/{id}`.
- Templates: `templates/session_new.html`, `templates/author_session.html` (session-bound editor page).
- WS/live: spectator count broadcast (`spectators` message); author/replay JS accept `log_id` (session-scoped) and display basic target/timer/spectator info.
- Server tick: auto-completes mandatory-end sessions at `end_at`; for unbounded live sessions, auto-completes after author disconnect grace (`UNBOUNDED_DISCONNECT_GRACE_SECONDS`, default 120). Bounded sessions are not auto-completed before planned end.
- WS author events rejected when session is not live / mandatory end reached.
- Decisions (phase 6): no author pause; no `interrupted` status; disconnect grace = until planned end for bounded sessions, configurable default only for unbounded sessions; no a posteriori edit; config editable only before `live`; spectator count = current WS connections (real-time, maskable).

## 5. Known limitations / technical debt

- **Session model missing (phase 6)**: live channel is hardcoded to `log_id=live`; no session lifecycle/state machine, no session metadata, no scheduling.
- **Author bootstrap/sync**: initial local draft bootstrap events are recorded locally but not retro-sent to server; pending WS acks lost on disconnect are not replayed/resynced. Server and local logs can diverge after offline fallback.
- **No auth/security on author/live endpoints** (phase 10): anyone can open `/author` and publish to `/ws/live`.
- **Cursor/selection mapping** (editor + replay) is best-effort for the supported Markdown subset (paragraphs, headings, blockquotes, bold, italic). May drift on unsupported/nested constructs.
- **Replay cursor visual** in formatted read-only Milkdown is best-effort (selection transaction); not a dedicated remote-cursor decoration.
- **Live replay** rebuilds `ReplayEngine` on each incoming event and follows latest time (simple but not optimized). No spectator-side dedupe beyond seq check.
- **No server-side “current document” snapshot model** beyond event log replay.
- **No rate limiting / input hardening** beyond basic JSON/shape validation.
- **Spec §14 decisions still open** (see below) — several become blocking in phases 6-9.

## 6. Remaining work (spec roadmap)

### Phase 6 — Session management (partially done)
- Done (MVP start): session DB/model/store/routes, author session page, session-bound WS log_id, basic target/timer/spectator display.
- Done (added): mandatory-end auto-complete tick, unbounded disconnect-grace auto-complete, session list/public page, dynamic homepage, final-text page with stored `final_text` on completion (fallback reconstruct).
- Still TODO: scheduled/waiting transitions by time, config edit locking enforcement, stronger reconnect/resync semantics, richer public session/stats, publish/unpublish flag.
- Decisions confirmed: no author pause; no `interrupted` status; one live session at a time; no a posteriori edit (unpublish/reuse instead); spectator count = current WS connections.

### Phase 7 — Archives and publication
- Homepage with live/next/recent; session list/detail; final text accessible without replay; archived replay; stats.
- Depends on session model and persisted logs/final text.
- **Blocking decisions**: distinct spectator definition (§14.7), retention/deletion/archive policy (§14.8), metadata/final-text edit policy post-publication (§14.12, §14.14).

### Phase 8 — Calendar and notifications
- Public calendar + ICS feed; mailing list double opt-in/unsubscribe/notifications/reminders.
- **Blocking decisions**: email delivery solution (§14.10), reminder timing/frequency (§14.11).

### Phase 9 — Finalization
- Light/dark themes (paper/LaTeX feel), responsive, accessibility (keyboard, contrast, reduced motion, adjustable text size).
- Performance/load/robustness, ops docs, backups/restore.
- **Also**: health endpoint exists; graceful shutdown exists; migrations exist.

### Cross-cutting (carry forward)
- Event log versioning/compat policy (§14.13) — v1 exists, policy for future changes still to formalize.
- Keep replay engine standalone (no direct Rust-server dependency).
- Never conflate current document / event log / final text.

## 7. Suggested next step (for the next agent)

1. Read `SPECIFICATION.md` and this file.
2. Run `cargo test` and `just build` to confirm baseline.
3. Propose Phase 6 plan (do **not** code before approval): define minimal session DB schema + state machine + API + author UI binding, keeping it small and testable. Explicitly raise the blocking §14 decisions needed for phase 6.
4. Preserve the directive: update docs (README/ROADMAP as needed) and commit after each significant change.
