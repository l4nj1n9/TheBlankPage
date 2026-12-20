# Architecture and Technology

## 1. Architectural goals

- Self-hosted deployment.
- Small, understandable technology stack.
- Durable event recording.
- Live delivery with low latency.
- Replay independent of server implementation.
- Clear separation between public site, authoring, event storage, and replay.
- No dependency on a proprietary hosted platform for core operation.

## 2. Selected technology stack

| Concern | Technology |
|---|---|
| Server language | Rust |
| Async runtime | Tokio |
| HTTP and WebSocket | Axum |
| Serialization | Serde |
| Database | SQLite |
| Database access | SQLx |
| Server-side templates | Askama |
| Frontend | Native HTML, CSS, JavaScript |
| Editorial presentation | LaTeX.css |
| Reverse proxy / TLS | Caddy |

Use stable releases and pin dependencies. Do not introduce a frontend framework without a documented reason and explicit approval.

LaTeX.css is a visual starting point for editorial/public reading pages. The immersive editor may require a separate, carefully designed CSS layer.

## 3. High-level components

### Web application
Serves public pages, author pages, authentication, feeds, and static assets.

### Authoring client
A focused browser editor that sends ordered editing events to the server and renders acknowledgements, gauges, and connection status.

### Session service
Owns performance lifecycle, start/end rules, server timestamps, and authoritative event sequence.

### Event store
Persists append-only events and periodic snapshots.

### Live event broadcaster
Publishes committed events to connected spectators. Events must be broadcast in authoritative sequence after persistence.

### Replay engine
A standalone JavaScript module that consumes recorded events or a live stream and renders the same editor state.

### Notification worker
Sends email and push notifications asynchronously. Notification failures must not block core session operations.

### Statistics service
Aggregates live samples and historical metrics.

## 4. Suggested Rust module boundaries

The precise module names are implementation choices. Keep responsibilities separated:

- `auth`: login, password reset, author session.
- `public`: homepage, public performance pages, RSS, ICS.
- `author`: dashboard, profile, preferences, management screens.
- `performance`: lifecycle and scheduling.
- `session`: active live-session orchestration.
- `editor_events`: event validation, ordering, persistence.
- `replay`: event retrieval and snapshots.
- `statistics`: live sampling and historical aggregates.
- `notifications`: email and push jobs.
- `database`: SQLx pool, migrations, repositories.
- `config`: environment/configuration parsing.

Avoid a monolithic handler layer. Keep business rules out of templates and HTTP handlers.

## 5. Server authority

The server is authoritative for:
- Performance lifecycle.
- Start and end timestamps.
- Event sequence validation.
- Event persistence.
- Event timestamps.
- Final document state.
- Public visibility and publication state.

The browser is responsible for:
- Input capture.
- Rendering editor state.
- Displaying cursor/selection.
- Sending events in order.
- Showing connection and acknowledgement status.
- Rendering replay from event sources.

The browser must never assume an unacknowledged event is durable.

## 6. Live event protocol

Use WebSocket for bidirectional live event transport.

A client event includes a session identifier, sequence number, event type, and payload. The server responds with an acknowledgement containing the accepted sequence and durable-persistence status.

The server broadcasts committed events to spectators only after durable persistence.

On reconnect, the author client requests the last accepted sequence. The server responds with the authoritative current sequence and a recovery plan. Since offline authoring is out of scope, the client must not submit a locally accumulated divergent document. If an event was sent but its acknowledgement was lost, idempotent retry using the same event identifier/sequence is permitted.

Spectators reconnect by requesting events after their last applied sequence, or by loading a suitable snapshot and continuing from there.

## 7. Ordering and idempotency

Use both:
- A monotonically increasing per-session sequence number.
- A unique event identifier.

The server enforces the expected next sequence. Duplicate event identifiers or already-accepted sequence numbers must not create duplicate document changes.

A sequence gap must produce an explicit recoverable error. The client must not continue sending later events as though the gap did not exist.

## 8. Persistence model

SQLite is sufficient for a single-author, single-instance initial deployment, provided write transactions are short and event writes are carefully designed.

Use:
- Append-only event rows.
- A current session/document state for fast recovery.
- Periodic snapshots.
- Separate final-text publication data.
- Database migrations.

Use WAL mode where appropriate. Configure durability deliberately; do not weaken synchronous settings without understanding the risk to acknowledged events.

The application must document backup procedures. A backup must include the SQLite database and any separately stored assets. Test restoration, not merely backup creation.

## 9. Live statistics

Collect periodic samples, approximately once per second, for:
- Words.
- Characters.
- Concurrent spectators.
- Unique spectators.

Do not create a database row for every visual repaint. Sampling is a server-side data operation with a documented retention/aggregation strategy.

The dashboard may use pre-aggregated statistics for historical charts.

## 10. Frontend structure

Use native HTML, CSS, and JavaScript modules.

Suggested logical modules:
- `editor/`: input capture, Markdown interpretation, position mapping, rendering.
- `events/`: event protocol, sequence management, acknowledgement handling.
- `replay/`: source adapters, scheduler, seeking, snapshot restoration.
- `live/`: WebSocket session and spectator state.
- `charts/`: author statistics.
- `theme/`: light/dark theme handling.

The replay engine must not depend on Rust-specific server internals. Define a stable JSON event contract.

## 11. Templates and page rendering

Askama templates should render initial HTML and public/author page structure. Use JavaScript only where live updates, editor behaviour, charts, or replay require it.

Do not build the entire application as a client-side single-page application without a compelling reason. Server-rendered pages improve simplicity, accessibility, and resilience.

## 12. Scheduling

Scheduled starts and mandatory ends must be enforced server-side, not solely by browser timers.

A scheduler or background task checks due performances and transitions them according to their settings. The scheduler must be safe against duplicate execution after restart.

Automatic opening of a browser window is a best-effort client convenience and must not be confused with server-side session activation.

## 13. Notifications

Queue notification jobs after the corresponding database transaction commits. Use retryable jobs and idempotency keys to avoid duplicate sends.

Email and push providers should be abstracted behind small interfaces. Keep credentials in environment variables or secret files, not source control.

## 14. Security

- TLS via Caddy.
- Secure, HttpOnly, SameSite cookies.
- CSRF protection.
- Password hashing using Argon2id or another currently recommended password-hashing algorithm.
- Rate limits for authentication and subscription endpoints.
- Strict output escaping in Askama.
- Content Security Policy appropriate to the application.
- Validate user-supplied URLs and social links.
- No raw HTML in Markdown.
- Avoid exposing internal IDs or email addresses unnecessarily.
- Restrict author WebSocket connections to authenticated sessions.
- Validate all event payloads and enforce size limits.
- Prevent a spectator from submitting author events.

## 15. Operational requirements

Provide:
- Configuration example file.
- Database migration command.
- Backup and restore instructions.
- Caddy deployment example.
- Service unit/container deployment instructions.
- Structured logs.
- Health endpoint.
- Graceful shutdown.
- Database integrity check guidance.

Do not log passwords, reset tokens, session cookies, notification secrets, or full private subscriber data.

## 16. Technical spikes required

Before committing to the full implementation, validate:

1. Rich visual Markdown editing with hidden completed delimiters and reliable cursor/selection mapping.
2. Browser input event capture for individual keystrokes, paste, selection, cursor movement, undo, and redo.
3. WebSocket event ordering and durable acknowledgement under latency and reconnect conditions.
4. Browser restrictions around scheduled popup opening and fullscreen.
5. SQLite write latency under the expected event rate and spectator load.
6. Deterministic replay and seeking from snapshots.

The implementation agent must report results and limitations rather than claiming unsupported browser guarantees.
