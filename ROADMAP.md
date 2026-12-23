# Roadmap / Handoff

> Last updated: 2026-12-23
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
- [x] Step 4 (minimal): single-author setup/login/logout, DB session cookie, author routes guarded, WS author role guarded. CSRF double-submit token added for login/setup, logout (POST), and author POST actions. Password reset by email (SMTP-configured), durable DB-backed fixed-window rate limiting (login, password reset, setup POST, SMTP test, subscribe/push), and `COOKIE_SECURE` env flag added. Setup author creation is atomic (single-author guard) and race-safe redirect on duplicate setup. **Missing (spec):** broader security audit/hardening.
- [x] Tests (A1 baseline): transitions/idempotency, auth/CSRF/token-validation, and route-level guard tests (unauth redirect + CSRF 403). Added visibility enforcement for WS spectators and log/performance APIs, a deterministic replay harness (`src/events/replay_harness.rs`) covering strict/best-effort/DB catchup/snapshot-assisted replay, a real WebSocket integration harness (`src/routes/ws_harness.rs`) covering handshake, private-log rejection, author events, spectator catchup and live broadcast, and rate-limit tests. Added setup singleton/redirect route tests and private-performance endpoint visibility tests (page/text/api/events/snapshot/log).

### New editorial model milestones (active)

- [x] **E0 (docs):** new spec accepted as active editorial model; old specs moved to `specification/v1/`.
- [x] **E1 (data model foundation, partial):** migration `0012_editorial_model.sql` adds `works`, `texts`, `revisions`, `performances.text_id` (nullable transition), `site_settings.new_revision_default_visibility`. Rust modules `editorial` + `editorial_store` added (create work/text/revision, auto-create work for text, move text, current revision pointer, effective visibility). Settings page exposes default revision visibility. Tests added.
- [x] **E2 (partial):** performance creation auto-creates/links a text+work (`text_id` stored) or links an existing non-deleted text via picker; ending a performance (manual or auto-expiry via `end_performance`) creates a `source=performance` revision when content changed (no duplicate when unchanged vs current). Performance visibility (`public`/`private`, default private) added. Author text page can start now or open preselected schedule/configure flow. **Missing:** edit-outside-performance flow in performance UI, richer revision UI.
- [x] **E3 (partial):** author can create works/texts, edit text outside performance (manual revision, no event log), list revisions, set text/revision visibility, start performance from text, restore an older revision as a new current revision (copy, no history loss).
- [x] **E4 (partial):** hierarchical visibility enforced on public work/text/revision pages and APIs (deleted/private ancestor hides descendants; private revision hidden while earlier public revisions remain public), performance visibility respected in public list/page/feeds and WS/log APIs (`published || visibility='public'`, excluding `trashed`; author session allowed for private). Tests cover public/legacy-published access, trashed hiding, private endpoint denial, and public list/RSS/ICS filtering. **Open decision (pending confirmation, current behavior unchanged):** whether a public performance linked to a private text/work should remain publicly accessible; current implementation treats performance visibility independently from text/work visibility. **Missing:** full public navigation polish and exhaustive surface audit.
- [x] **E5 (partial):** store-level trash/restore for work/text/revision with parent-deletion context + empty_trash; UI actions for trash/restore/purge-per-item and empty-trash (author+CSRF). Trashing a work/text cascades to associated non-active performances (with `deleted_by_parent_id` context); restoring the parent restores those performances while preserving independently trashed ones. Active performances are not cascade-trashed (must be ended first). Trashed performances appear in `/author/trash` with restore/purge; parent-trashed performances require parent restoration first. Permanent purge requires `trashed` status (deletes event log/snapshots and detaches revision links); purging trashed texts/works detaches `performances.text_id`. **Missing:** full independent-deletion coverage.
- [x] **E6 (partial):** author nav includes Works; Work/Text/Revision pages added; public work/text pages and public revision history (`/texts/{id}/revisions/{revision_id}`) added. Author text pages list linked performances and author performance pages link back to the linked text. **Missing:** fuller public navigation and linked-performance cross-links.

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
- RSS/ICS exist as basic endpoints; SMTP configured at setup, password reset by email, double opt-in mailing subscriptions + unsubscribe, VAPID/web-push scaffold with browser push subscribe and send on schedule/cancel exist; no email retry queue.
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

Continue in small tested commits:
1. **E4 open decision + audit:** decide and document the public visibility rule for public performances linked to private text/work before changing behavior; audit remaining public surfaces.
2. **A1/M7 hardening:** broader security/CSRF/WS audit (role reuse, origin checks, WS message limits) and remaining hardening.
3. **M2/M3 editor+live fidelity:** capture `text.paste`/undo/redo as replayable text effects per spec, improve reconnect/resync/idempotent resend, durable-ack/connection warning UX.
4. **E4-E6 completeness:** public navigation across work/text/revision/performance, independent deletion/restoration and permanent-purge UI.
5. **Public/live UX:** waiting/countdown/live public page states, spectator position persistence, richer stats/dashboard and accessibility pass.
Update README/ROADMAP and commit after each significant step.
