# Roadmap / Handoff

> Last updated: 2026-12-29
> Status: **editorial model aligned and hardened; security/lifecycle/public-UX hardening pass in progress** (Work/Text/Revision/Performance).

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
- [x] Step 4: single-author setup/login/logout, DB session cookie, author routes guarded, WS author role guarded. CSRF double-submit token on login/setup/logout/subscribe and all author POST actions. Password reset by email (SMTP-configured), **durable SQLite rate limiting** (`rate_limits`, migration 0014; login/forgot-password/setup/subscribe/push/SMTP-test/WS events; pruned by the server tick), and `COOKIE_SECURE` env flag. First-run setup hardened with a DB singleton constraint (`0015_single_author.sql`) + setup rate limit; author WS rejects unknown/trashed logs, bounds WS message size and throttles events; WS Origin checked against Host.
- [x] Tests (A1 baseline): transitions/idempotency, auth/CSRF/token-validation, and route-level guard tests (unauth redirect + CSRF 403). Added visibility enforcement for WS spectators and log/performance APIs, a deterministic replay harness (`src/events/replay_harness.rs`) covering strict/best-effort/DB catchup/snapshot-assisted replay, a real WebSocket integration harness (`src/routes/ws_harness.rs`) covering handshake, private-log rejection, author events, spectator catchup and live broadcast, and rate-limit tests.

### New editorial model milestones (active)

- [x] **E0 (docs):** new spec accepted as active editorial model; old specs moved to `specification/v1/`.
- [x] **E1 (data model foundation, partial):** migration `0012_editorial_model.sql` adds `works`, `texts`, `revisions`, `performances.text_id` (nullable transition), `site_settings.new_revision_default_visibility`. Rust modules `editorial` + `editorial_store` added (create work/text/revision, auto-create work for text, move text, current revision pointer, effective visibility). Settings page exposes default revision visibility. Tests added.
- [x] **E2:** performance creation auto-creates/links a text+work (`text_id` stored) or links an existing non-deleted text via picker; ending a performance (manual or auto-expiry via `end_performance`) creates a `source=performance` revision when content changed (no duplicate when unchanged vs current). Performance visibility (`public`/`private`, default private) added; `published` and `visibility` are now kept in sync on create and `set_published` so Unpublish reliably makes a performance private. Editing outside a performance lives on the text detail page (`/author/texts/{id}`); legacy `/author/editor` remains available.
- [x] **E3:** author can create/edit metadata and content for works and texts, edit text outside performance (manual revision skipping unchanged content), move text between works, list revisions, set text/revision/work visibility, start performance from text, copy any revision into a new current revision (no history loss), and follow revision→performance links.
- [x] **E4:** hierarchical visibility enforced on public work/text/revision pages and APIs (deleted/private ancestor hides descendants; earlier public revisions stay public even when a newer private revision is current, §6.4), performance visibility respected in public list/page/feeds and WS/log APIs (excluding `trashed` consistently across pages, HTTP APIs and WS; author session allowed for private, non-trashed performances and pages). Public surfaces have formatted UTC dates, meaningful `<title>` tags, sorted listings, RSS/calendar links and no private links leaked to anonymous visitors.
- [x] **E5:** store-level trash/restore for work/text/revision/performance with parent-deletion context + atomic `empty_trash`; UI actions for trash/restore/purge-per-item and empty-trash (author+CSRF) with parent titles/warnings, JS confirmation prompts on cascade-trash and permanent-deletion forms, §7.1/§7.2 warning text on work/text pages, and restore buttons hidden when the parent is still trashed. **Hierarchical trash cascade (spec §7.1/§7.2/§7.4, migration `0020`):** `trash_text` and `trash_work` now also move associated performances (`status='trashed'`, `trashed_at`, `state_before_trash`) to the trash via `performances.trashed_by_parent_id` (= immediate text id), immediately removing them from all public pages/APIs/feeds/WS. Independently trashed performances (`trashed_by_parent_id IS NULL`) and performances of independently trashed texts are never touched by ancestor trash/restore cascades: restoring a text/work restores only descendants trashed via that parent (`state_before_trash` restored to `draft`/`scheduled`/`completed`/`cancelled`), and restoring a trashed text/work is blocked while a linked performance is still `active` (must be stopped/cancelled first so no final revision is lost). Individual performance restore is refused while its `trashed_by_parent_id` is set or its linked text/work is in trash. Creating or starting a performance linked to a trashed text/work is refused at store level. **Permanent-deletion policy (spec §7.5):** purging a performance, purging a trashed text/work's trashed performances, or emptying trash detaches surviving revisions' `performance_id` (never deletes a surviving revision), cleans up event logs/snapshots/subscriptions, and detaches `text_id` on any surviving non-trashed performances; purging a revision clears `texts.current_revision_id` if needed. Independent-deletion/restoration and purge reference-safety covered by store and HTTP integration tests.
- [x] **E6:** author nav includes Works and Trash; Work/Text/Revision pages added; public work/text pages, public revision history (`/texts/{id}/revisions/{revision_id}`, earlier public revisions stay public), public linked performances, public revision→performance links and public site nav/breadcrumbs added.
- [x] **E7:** side-by-side revision comparison in pure Rust/Askama (`src/diff.rs`: Myers O((N+M)·D) shortest edit script with common prefix/suffix stripping and bounded trace budget falling back to exact coarse blocks above 1,200 edits; lossless Unicode word/punctuation tokenizer; line-level alignment paired with inline word-level highlights, line numbers, context collapsing with gap markers and word/line change counts). Author page `GET /author/texts/{id}/compare?from=…&to=…` (`no-store`, auth required, non-trashed revisions of that text only, selector, swap sides, « Restore “From” as new current » via existing `copy-as-current` route honoring §4.4 non-erasure) linked from text detail and per-revision rows. Public page `GET /texts/{id}/revisions/compare` only ever selects from `list_public_revisions_for_text` (no direct lookup by user-supplied ID; explicit IDs outside that public list return 404; requires ≥2 public revisions; 404 when work/text private or trashed), linked from public text history and public revision pages, works when current revision is private (§6.4). Diff output HTML-escaped, inline word additions/removals distinguished by both underline/strikethrough and color contrast (WCAG non-color cue). **Chronological revision ordering fix:** `list_revisions_for_text`, `list_public_revisions_for_text` and current-revision promotion after `trash_revision` now order by `julianday(created_at) DESC, rowid DESC` instead of string `created_at DESC` (RFC3339 omits trailing fractional zeros / subseconds, making `"...00Z"` sort after `"...00.5Z"` lexicographically). Covered by LCS-oracle fuzz tests (5,000 random cases), budget-fallback test, store ordering/promotion test, and author/public HTTP integration tests (auth, CSRF/cookie, XSS escaping, cross-text/trashed ID 404, private-revision non-enumeration).

### Security & standards hardening (2026-12-29)
- [x] Durable SQLite rate limits (`src/rate_limit.rs`, `rate_limits` table) with `TRUST_PROXY`-scoped client IP extraction (XFF/X-Real-IP validated only when `TRUST_PROXY=true`), fail-closed on DB errors: login (per-username + IP-wide anti-spraying), forgot-password (per-email + IP-wide), reset-password, setup, subscribe, push, SMTP test, WS events.
- [x] Argon2 hashing/verification runs via `spawn_blocking` behind a global 4-permit `Semaphore` (`src/auth.rs`); unknown usernames perform a dummy Argon2 verify to reduce timing enumeration; password length capped at 1024 bytes (min 8); session pruning on login; CSRF token rotation on login; security headers middleware (`X-Content-Type-Options`, `X-Frame-Options: DENY`, `Referrer-Policy: same-origin`, `Permissions-Policy`, non-breaking `Content-Security-Policy: frame-ancestors 'none'; base-uri 'self'; object-src 'none'`, `Cache-Control: no-store` on `/author*`/`/api/*`/auth pages and `private, no-cache` on non-static responses carrying an author cookie).
- [x] Password reset (Lot B): atomic token consumption (`UPDATE ... WHERE token=? AND used_at IS NULL` inside a transaction, `rows_affected()==1`, after a cheap pre-check so invalid tokens never trigger Argon2), pre-hash outside write lock, invalidation of all other unused reset tokens and all active sessions on reset, fresh session + rotated CSRF cookie on password change in settings (revoking all other sessions and unused reset tokens), pruning of expired reset tokens, absolute reset URLs.
- [x] Canonical public base URL (`src/base_url.rs`, `PUBLIC_BASE_URL` env or `/author/settings` `public_base_url`, migration `0016`, fallback to validated request `Host` — honoring `X-Forwarded-Host`/`X-Forwarded-Proto` only when `TRUST_PROXY=true`).
- [x] RSS/ICS standards compliance (`src/routes/feeds.rs`): RSS absolute `link`/`guid`/`atom:link`, site title from `site_name`, RFC 2822 `pubDate`, XML escaping; ICS RFC 5545 text escaping (`\`, `;`, `,`, newlines), `DTSTAMP`, `URL`, UTC basic-format `DTSTART`/`DTEND` computed from parsed RFC 3339 timestamps, 75-octet UTF-8-safe line folding.
- [x] Public UX (Lot E): waiting-room countdown without 3s full-page reload loop (polls `/api/performances/{id}/status` every 5s and reloads only when status changes; manual refresh fallback after timeout; no per-second `aria-live` spam); skip-to-content link, `sr-only` helper and `:focus-visible` outlines; public `/performances` ordered live → soonest scheduled → recent completed with no author-only links leaked to anonymous visitors.
- [x] Email subscriptions & Web Push hardening (`src/routes/subscriptions.rs`, `src/push.rs`, `src/mail.rs`, migrations `0017`/`0018`):
  - VAPID P-256 keypair generated natively in Rust via `p256` + `base64` (removed the synchronous `node` subprocess that broke `/api/push/vapid-public-key` where Node is absent); keys accepted by `web_push` verified by unit test.
  - Push subscription input validated (`are_valid_keys`: 65-byte uncompressed SEC1 P-256 curve point + 16-byte auth secret; `is_valid_endpoint`: HTTPS-only, no userinfo, blocks localhost/loopback/private/link-local IPs and single-label intranet names against SSRF), `CSRF` header required on `/api/push/subscribe`, per-endpoint + IP-wide rate limits; dead push endpoints (`EndpointNotFound`/`EndpointNotValid` = 404/410) marked `unsubscribed_at` so they stop being sent to. RFC 8291 `p256dh`/`auth` key formats match browser `PushSubscription` JSON.
  - Email subscriptions: strict email syntax validation, active-row uniqueness index (`0017`, deduped before index creation), separate single-use `ct_` confirmation tokens (72h TTL, cleared on use/unsubscribe) distinct from unsubscribe tokens, scanner-safe GET confirmation pages (POST to act), atomic token consumption, resubscribe-after-unsubscribe supported, uniform responses (never reveals whether an email is already subscribed), per-email and IP-wide rate limits on subscribe/confirm/unsubscribe, no-store + `Referrer-Policy: no-referrer` on token pages, subject CR/LF sanitization, public `base_url` links in emails, per-performance "Get notified" form on public scheduled performance pages, "Live now" notification on public active transitions (create+start, start action, start-from-text) and scoped scheduled/cancelled notifications.
- [x] Session & cookie hardening (`src/auth.rs`, migration `0021`, middleware in `src/routes/mod.rs`):
  - `Secure` cookie attribute now comes from `state.config.cookie_secure` passed explicitly into `session_cookie` / `clear_session_cookie` / `csrf_cookie` / `clear_csrf_cookie` (previously helpers re-read the `COOKIE_SECURE` env var directly, ignoring programmatic config). Applies to `tbp_author` and `tbp_csrf` (set and clear).
  - Periodic session token rotation every 24h (`rotated_at` column, migration `0021`), with a 2-minute grace window for the previous token (`prev_token` / `prev_token_expires_at`) so concurrent in-flight requests do not fail. Compare-and-swap on `rotated_at` guarantees only one concurrent request rotates and emits `Set-Cookie`. Absolute 7-day expiry (`expires_at`) is never extended, and sessions within 5 minutes of expiry are not rotated. Middleware `session_rotation` never overrides a `tbp_author` cookie set by login/logout/password-change/password-reset handlers. Logout (`delete_session`) and expiry cleanup also match `prev_token`; `prune_sessions` compares via `julianday(expires_at)` and purges unparsable expiry timestamps (avoids the RFC3339 `'Z' > '.'` lexicographic trap).
  - CSRF hardening: `Origin` header (when present) must match `Host` in scheme-default-aware host+port (supports IPv6 brackets, strips trailing dot, rejects `null`, non-http(s) schemes, userinfo `@`, paths and port 0), shared with WebSocket `origin_allowed`. Blocks cross-origin form posts and sibling-subdomain cookie-tossing CSRF even with a planted `tbp_csrf` cookie; non-browser clients without `Origin` still require the double-submit token. Token equality uses constant-time XOR comparison and rejects empty tokens.

### Legacy milestones (v1, keep as technical reference)
- M1/M2: editor+event engine fidelity (partial).
- M3: live performance vertical slice (partial).
- M4: replay/final text/public pages (partial).
- M5: scheduling/dashboard/cancel/trash/stats (partial).
- M6: RSS/ICS/mailing/push/email (partial).
- M7: hardening/release.

## 5. Known limitations / debt (current prototype)

- **Web bundle build blocked in this environment:** `node`/`npm` are not installed here. Source changes in `web/src/` (reconnect resend of unacked WS events, seq divergence detection, paste tightening, v1/v2 replay logs, scrub-position persistence) are committed but **not yet rebuilt into the gitignored `static/author.js` / `static/replay.js` bundles**. Run `cd web && npm ci && npm run build` on a machine with Node, then browser-test E2E.
- Event contract: undo/redo markers + text diffs give deterministic text replay; `text_paste` uses clipboard-matched detection; full semantic undo/redo replay of rich formatting is incomplete (needs client build).
- Legacy/performance-first surfaces still coexist with the new editorial model (kept intentionally until editorial editing fully replaces them).
- Email subscriptions use true double opt-in with separate single-use `confirm_token` (72h TTL, `0018`) and `unsubscribe_token` (mutually non-interchangeable). GET `/subscribe/confirm` and `/unsubscribe` only render confirmation pages (link-scanner/prefetch safe); POST performs the action (unsubscribe also supports RFC 8058 one-click POST and RFC 2369 `List-Unsubscribe` headers, and unsubscribes **all** active lists for that email address). Only `confirmed=1` non-unsubscribed rows receive announcements, scoped to `kind='all'` or the matching `performance_id` (and deduplicated per email). Unsubscribe links are absolute (canonical `public_base_url`). Subscribing is refused cleanly when SMTP is unconfigured.
- Outbound emails (confirmations + announcements) go through a **durable SQLite mail queue** (`mail_queue`, migration `0019`, transactional-outbox style): persisted before any SMTP attempt, deleted on delivery, retried on failure with backoff (1 min, 5 min, 30 min, 2 h, then dead letter after 5 attempts), 20s per-send timeout, global async drain lock preventing duplicate parallel sends, drained both immediately on enqueue and by the 5s server tick. Dead letters are listed in `/author/settings` with **Retry failed** and **Discard failed** buttons (auth+CSRF). Remaining email debt: no per-recipient engagement/open tracking (out of scope).
- Stats are minimal on the dashboard (words/chars/events/duration only).
- Multi-format export and granular ACL remain deferred per spec §8/§9; side-by-side revision comparison (author and public) is implemented (see E7).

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

Config: env vars (`HOST`, `PORT`, `DATABASE_URL`, `STATIC_DIR`, `RUST_LOG`, `COOKIE_SECURE`, `TRUST_PROXY`, `PUBLIC_BASE_URL`, `UNBOUNDED_DISCONNECT_GRACE_SECONDS`). See `.env.example`. SMTP and site settings (including `public_base_url`, timezone, `time_format`) are configured in `/author/settings` and stored in the database.

## 7. Suggested next step

Continue in small tested commits (using native file editing tools):
1. **Rebuild web bundles where Node is available:** `cd web && npm ci && npm run build` to bake `web/src/` fixes into `static/`, then run browser E2E checks.
2. **A1/M7 hardening follow-up:** session rotation (`0021`, 24h interval + 2 min grace, absolute 7d expiry unchanged), `config.cookie_secure`-driven `Secure` flags, constant-time CSRF comparison and `Origin`/`Host` checks are now implemented; remaining follow-up is deployment verification (`COOKIE_SECURE=true` + `TRUST_PROXY=true` behind TLS reverse proxy).
3. **M2/M3 editor+live fidelity (client JS + Rust):** richer semantic undo/redo capture, automatic live resync recovery when a draft diverges, offline queue UX. (Server dedupes WS retries by `(log_id, event_id)` and `(log_id, seq)` races; client resends unacked events — needs `npm run build`.)
4. **Editorial/public completeness:** richer author statistics dashboard (word counts, writing cadence/streaks, revision and performance activity); multi-format export stays excluded per spec §8/§9.
Update README/ROADMAP and commit after each significant step.
