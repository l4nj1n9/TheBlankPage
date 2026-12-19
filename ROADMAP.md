# Roadmap / Handoff

> Last updated: 2026-12-18
> Status: **prototype being realigned** to the canonical spec package.

## 1. Source of truth

- Canonical spec: [`specification/`](specification/README.md) (read in order: SPECIFICATION, USER_FLOWS, AUTHORING_AND_REPLAY, ARCHITECTURE, DATA_MODEL, IMPLEMENTATION_PLAN).
- `SPECIFICATION.md` (repo root) is an early draft kept for historical reference and is **superseded**.
- This file is the handoff/status document; keep it updated with every significant change.

## 2. Current state (prototype)

Working prototype pieces (not yet spec-aligned):
- Rust/Axum/Tokio server, Askama templates, static files, SQLite + migrations, `GET /health`, graceful shutdown.
- Event log v1 prototype (`the-blank-page.event-log`, JSON, UTF-16 offsets), append-only `event_log_events`, deterministic reconstruction (`src/events/*`), tests.
- Author editor (`/author/editor` legacy, `/author/sessions/{id}` session-bound) with Milkdown, local draft autosave, WS send, JSON export.
- Replay (`/replay?log_id=...`) with standalone JS engine, play/pause/speed/scrub/snapshots, live WS catchup, `t_ms` deep-link param.
- Session management prototype: DB/model/routes for draft/scheduled/waiting/live/completed, author dashboard/pages, public session pages, final text stored on completion, publish flag, auto-end/disconnect grace.

Recent commits (local, ahead of origin): see `git log --oneline -10`.

## 3. Realignment decision (2026-12-18)

- **Do not restart.** Keep the prototype foundation and realign it to `specification/`.
- **DB dev may be reset/squashed** (no production data).
- **Rename session -> performance** in code/routes/model.
- **Include minimal auth/author guard in A1** (spec requires protected author surface).
- **Event contract evolves to v2** (dev logs may be discarded).

## 4. Alignment milestones

### A0 — Spec/docs alignment (this pass)
- Make `specification/` the explicit source of truth; mark root spec superseded.
- Update README/ROADMAP to reflect realignment.

### A1 — Foundation realignment (in progress, breaking/dev-reset OK)
- [x] Step 1 (done): renamed session->performance (code/routes/templates), status model realigned to `draft|scheduled|active|completed|cancelled|trashed` (no `waiting` DB status), new `performances` migration (old 0003-0005 replaced). **DB reset required** (`rm -f data/the-blank-page.db*` then run).
- [x] Step 2 (partial): event envelope v2 (`event_id`, `schema_version`, `seq`, `t_ms` server timestamp, optional `client_ts_ms`), idempotent insert by `(log_id,event_id)`, event types extended (`text_paste`, `history_undo/redo`, `editor_start/end`) in contract + state/replay handling, snapshots table + periodic save every 50 events; snapshot read/seek used for final-text recompute and exposed via log/performance snapshot+events APIs; replay JS bootstraps from snapshot. **DB reset required** after migration rewrites/additions. TODO: deeper undo/redo semantic capture (current: markers + text diffs = deterministic text replay).
- [x] Step 3 (partial): WS author role checks auth token; JS naming cleaned up a bit (`performanceStatus`, removed fake local `session_start`), rebuilt assets. More contract/UX cleanup still needed.
- [x] Step 4 (minimal): single-author setup/login/logout, DB session cookie, author routes guarded, WS author role guarded. CSRF double-submit token added for login/setup, logout (POST), and author POST actions. Password reset by email (SMTP-configured), basic in-memory login rate limit, and `COOKIE_SECURE` env flag added. **Missing (spec):** stronger rate limiting/storage, first-run setup lock hardening, broader security audit.
- [x] Tests (A1 baseline): transitions/idempotency, auth/CSRF/token-validation, and route-level guard tests (unauth redirect + CSRF 403). WS author gate is covered by token-validation logic; full WS integration harness and deterministic replay harness remain.

### Then follow `specification/IMPLEMENTATION_PLAN.md` milestones
- M1/M2: editor+event engine fidelity (undo/redo/paste capture, cursor/selection mapping tests, IME documented out of scope). (partial: paste emits `text_paste`; undo/redo emit marker events via keydown heuristic; actual text effects still emitted as diffs)
- M3: live performance vertical slice (durable ack UX, degraded connection, reconnect recovery). (partial: reconnect + pending-ack queue, offline/pending status text; replay JS bootstraps from latest snapshot when available)
- M4: replay/final text/public pages. (public page has basic countdown for scheduled performances)
- M5: scheduling/dashboard/cancel/trash/stats. (basic cancel + trash/restore actions added; dashboard shows basic counts; stats still minimal)
- M6: RSS/ICS/mailing/push/email. (basic RSS/ICS + email subscription with double opt-in + unsubscribe; SMTP configured at setup; basic notification emails on scheduled publish/cancel; VAPID keys generated/stored at setup, SW (`static/sw.js`) + browser subscribe flow, push send on same events; no retry queue/templates; VAPID keygen currently uses Node)
- M7: hardening/release.

## 5. Known limitations / debt (current prototype)

- Author pages/WS are **not protected** (must be fixed in A1).
- Status model conflicts with spec (`waiting`/`live` vs `scheduled`/`active`, missing cancelled/trashed).
- Event envelope lacks `event_id`/schema version/client timestamp/idempotency/snapshots/undo/redo/paste/start/end.
- `session` naming/routes permeate code and UI.
- No public waiting page/countdown, no spectator position persistence.
- RSS/ICS exist as basic endpoints; email subscription capture + unsubscribe + basic SMTP send (configured at setup) exist; no push notifications/double opt-in/retry queue.
- Cancel/trash/restore flows exist (basic).
- Stats are minimal (words/chars/events/duration only).

## 6. How to build / run / verify

Prereqs: Rust toolchain, Node/npm, optional `just`.

```bash
just build          # web assets + cargo build
cargo run           # http://127.0.0.1:3000
cargo test
cargo fmt --check
cd web && npm run build
```

Useful paths (current prototype): `/`, `/author`, `/author/editor`, `/author/sessions`, `/sessions/new`, `/sessions/{id}`, `/replay?log_id=...`, `/health`.

Config: env vars (`HOST`, `PORT`, `DATABASE_URL`, `STATIC_DIR`, `RUST_LOG`, `UNBOUNDED_DISCONNECT_GRACE_SECONDS`). See `.env.example`.

## 7. Suggested next step

Continue A1/M1-M3 foundations in small commits:
1. Add focused auth/CSRF/WS-author-rejection tests; run `cargo fmt && cargo test`.
2. Finish A1 foundations: snapshot read/seek use path, emit/use `editor.start/end` consistently on client where appropriate, JS naming/contract cleanup.
3. Implement M2/M3 editor+live fidelity: capture `text.paste`/undo/redo as replayable text effects per spec, improve reconnect/resync/idempotent resend, durable-ack/connection warning UX.
4. Implement M4+ flows: waiting/countdown/live public page states, cancel/trash dashboard/settings, notifications, stats, security/accessibility hardening.
Update README/ROADMAP and commit after each significant step.
