# Roadmap / Handoff

> Last updated: 2026-12-21
> Status: **realigning to the new editorial model spec** (Work/Text/Revision/Performance).

## 1. Source of truth

- **New editorial model (active):** [`specification/EDITORIAL_MODEL_AND_LIFECYCLE.md`](specification/EDITORIAL_MODEL_AND_LIFECYCLE.md) — defines Work/Text/Revision/Performance, visibility inheritance, revision lifecycle, trash/restoration.
- `specification/v1/` contains the previous spec package (kept as technical reference where not contradicted: event log, replay, WS, architecture, stack).
- `SPECIFICATION.md` (repo root) is an early draft kept for historical reference and is **superseded**.
- This file is the handoff/status document; keep it updated with every significant change.

## 2. Current state (prototype)

Working prototype pieces (not yet spec-aligned):
- Rust/Axum/Tokio server, Askama templates, static files, SQLite + migrations, `GET /health`, graceful shutdown.
- Event log v1 prototype (`the-blank-page.event-log`, JSON, UTF-16 offsets), append-only `event_log_events`, deterministic reconstruction (`src/events/*`), tests.
- Author editor (`/author/editor` legacy, `/author/performances/{id}` performance-bound) with Milkdown, local draft autosave, WS send, JSON export.
- Replay (`/replay?log_id=...`) with standalone JS engine, play/pause/speed/scrub/snapshots, live WS catchup, `t_ms` deep-link param.
- Performance management prototype: DB/model/routes for draft/scheduled/active/completed/cancelled/trashed, author dashboard/pages, public performance pages, final text stored on completion, publish flag, auto-end/disconnect grace.

Recent commits (local, ahead of origin): see `git log --oneline -10`.

## 3. Realignment decisions

- **2026-12-18:** keep prototype foundation; rename session->performance; DB dev reset allowed; minimal auth in A1; event contract v2.
- **2026-12-20:** new editorial model adopted (`EDITORIAL_MODEL_AND_LIFECYCLE.md`). Domain shifts from performance-centric to **Work / Text / Revision / Performance(session)**. Existing performance UI remains as legacy surface while new model is introduced underneath.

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

### New editorial model milestones (active)

- [x] **E0 (docs):** new spec accepted as active editorial model; old specs moved to `specification/v1/`.
- [x] **E1 (data model foundation, partial):** migration `0012_editorial_model.sql` adds `works`, `texts`, `revisions`, `performances.text_id` (nullable transition), `site_settings.new_revision_default_visibility`. Rust modules `editorial` + `editorial_store` added (create work/text/revision, auto-create work for text, move text, current revision pointer, effective visibility). Settings page exposes default revision visibility. Tests added.
- [x] **E2 (partial):** performance creation auto-creates/links a text+work (`text_id` stored); ending a performance creates a `source=performance` revision when content changed (no duplicate when unchanged vs current). Performance visibility (`public`/`private`, default private) added. **Missing:** explicit text picker UI, edit-outside-performance flow, revision UI.
- [x] **E3 (partial):** author can create works/texts, edit text outside performance (manual revision, no event log), list revisions, set text/revision visibility, start performance from text, restore an older revision as a new current revision (copy, no history loss).
- [x] **E4 (partial):** performance visibility respected in public list/page/feeds (`public` or published). Full hierarchical enforcement for work/text/revision public pages still pending.
- [x] **E5 (partial):** store-level trash/restore for work/text/revision with parent-deletion context + empty_trash; basic UI actions for trash work/text/revision. Restore/permanent-purge UI and full independent-deletion coverage still pending.
- [x] **E6 (partial):** author nav includes Works; basic Work/Text/Revision pages added. Public work/text/revision pages still pending.

### Legacy milestones (v1, keep as technical reference)
- M1/M2: editor+event engine fidelity (partial).
- M3: live performance vertical slice (partial).
- M4: replay/final text/public pages (partial).
- M5: scheduling/dashboard/cancel/trash/stats (partial).
- M6: RSS/ICS/mailing/push/email (partial).
- M7: hardening/release.

## 5. Known limitations / debt (current prototype)

- Security hardening is partial (basic auth/CSRF/rate-limit exist; needs stronger rate limiting/storage, setup hardening, broader audit).
- Event contract still needs deeper semantic fidelity (undo/redo/paste markers exist but full semantic capture/UX is incomplete).
- Legacy/performance-first surfaces still coexist with the new editorial model; text picker and full editorial public/trash flows are incomplete.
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

Useful paths (current prototype): `/`, `/author`, `/author/works`, `/author/editor` (legacy), `/performances/new`, `/performances/{id}`, `/author/performances/{id}`, `/replay?log_id=...`, `/health`.

Config: env vars (`HOST`, `PORT`, `DATABASE_URL`, `STATIC_DIR`, `RUST_LOG`, `UNBOUNDED_DISCONNECT_GRACE_SECONDS`). See `.env.example`.

## 7. Suggested next step

Continue A1/M1-M3 foundations in small commits:
1. Add focused auth/CSRF/WS-author-rejection tests; run `cargo fmt && cargo test`.
2. Finish A1 foundations: snapshot read/seek use path, emit/use `editor.start/end` consistently on client where appropriate, JS naming/contract cleanup.
3. Implement M2/M3 editor+live fidelity: capture `text.paste`/undo/redo as replayable text effects per spec, improve reconnect/resync/idempotent resend, durable-ack/connection warning UX.
4. Implement M4+ flows: waiting/countdown/live public page states, cancel/trash dashboard/settings, notifications, stats, security/accessibility hardening.
Update README/ROADMAP and commit after each significant step.
