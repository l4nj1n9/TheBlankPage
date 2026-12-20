# Implementation Plan and AI Development-Agent Instructions

## 1. Delivery strategy

Build a working vertical slice before implementing every management feature. The highest-risk area is the editor/event/replay pipeline. Validate it early.

Recommended milestones:

### Milestone 0 — Repository and engineering foundation
- Inspect repository and existing code before changing anything.
- Establish Rust project structure.
- Configure formatting, linting, tests, and CI.
- Add SQLx migrations.
- Add configuration and structured logging.
- Provide local development and deployment instructions.

**Acceptance:** application starts locally, connects to SQLite, applies migrations, and passes CI.

### Milestone 1 — Event engine prototype
- Define canonical document model and event schema.
- Implement event sequence validation and persistence.
- Implement insert, paste, delete, selection, cursor, undo, and redo events.
- Implement deterministic replay from event log.
- Add snapshots and seek.
- Build a minimal browser test harness.

**Acceptance:** a scripted sequence of editing actions produces identical final document state when replayed from the beginning or from a snapshot.

### Milestone 2 — Editor interaction prototype
- Implement limited Markdown syntax.
- Implement completed-delimiter visual transformation.
- Implement cursor and selection mapping.
- Implement paste sanitisation and conversion.
- Disable browser spell-check/autocorrection.
- Validate event granularity in supported browsers.

**Acceptance:** automated browser tests verify every event rule in `AUTHORING_AND_REPLAY.md`.

### Milestone 3 — Live performance vertical slice
- Author authentication stub or minimal secure account.
- Start/end session lifecycle.
- Live author editor.
- WebSocket spectator stream.
- Durable acknowledgements.
- Degraded-connection warning.
- Spectator cursor and selection rendering.

**Acceptance:** author can perform a session while a second browser watches it live; reconnect and event ordering tests pass.

### Milestone 4 — Replay and final text
- Public past-performance page.
- Final text display.
- Replay controls and speed.
- Seeking and deep links.
- Snapshot recovery.
- Shared replay rendering.

**Acceptance:** live and replay views render the same event sequence consistently.

### Milestone 5 — Scheduling and author dashboard
- Upcoming performance CRUD.
- Draft/published states.
- Dashboard hero and agenda.
- Automatic start and mandatory end.
- Cancellation and trash lifecycle.
- Statistics.

**Acceptance:** all lifecycle transitions are validated server-side and reflected correctly in public and author views.

### Milestone 6 — Public site and notifications
- Homepage hero priority.
- Past performance pagination.
- RSS and ICS.
- Mailing list.
- Email and push notification infrastructure.
- Cancellation and schedule-change notifications.

**Acceptance:** feeds contain only eligible public records; notification jobs are idempotent and retryable.

### Milestone 7 — Hardening and release
- Security review.
- Accessibility review.
- Backup/restore test.
- Load and latency test.
- Browser compatibility test.
- Documentation and deployment packaging.

**Acceptance:** release checklist complete; known limitations documented.

## 2. Required tests

### Event engine
- Sequence monotonicity.
- Duplicate event idempotency.
- Gap detection.
- Server persistence before acknowledgement.
- No event reordering under asynchronous processing.
- Snapshot reconstruction.
- Replay determinism.

### Editor
- Each keystroke creates one insertion event.
- Paste creates one paste event.
- Selection is a separate event.
- Paste replacement follows selection event.
- Typing replacement follows selection and deletion/insertion semantics.
- Cursor movement is recorded.
- Selection changes are recorded.
- Undo/redo effects replay correctly.
- Markdown delimiters transform only when complete.
- Unsupported markup is plain text.
- External HTML formatting is discarded.
- No browser spell-check/autocorrection mutation is relied upon.

### Live/reconnect
- Spectator sees committed events in order.
- Spectator resumes from its own position.
- Author disconnect does not end session.
- Author cannot continue editing offline.
- Reconnection recovers authoritative state.
- Mandatory end works without author browser.

### Lifecycle
- Draft is never public.
- Live performance overrides upcoming hero.
- Cancellation remains distinct from deletion.
- Trash removes from public site and feeds.
- Restore obeys lifecycle constraints.
- Completed performance cannot be edited as upcoming.
- Mandatory end is server-enforced.

### Security
- Authentication and password reset.
- CSRF.
- Rate limiting.
- Session cookie flags.
- XSS prevention.
- WebSocket authorisation.
- Event payload validation.
- No secret leakage in logs.

## 3. Development-agent operating rules

The AI coding agent must follow these rules:

1. Read the full specification package before implementation.
2. Inspect repository state and `git status` before making changes.
3. If the working tree is dirty, stop and report it. Do not overwrite or reset user work.
4. Produce a read-only implementation plan before editing files.
5. List proposed changes, affected areas, risks, and out-of-scope work.
6. Wait for explicit approval before implementing a milestone.
7. Work milestone by milestone. Do not silently expand scope.
8. Do not invent product decisions where the specification is silent. Identify the ambiguity and ask.
9. Mark provisional technical choices as provisional.
10. Do not claim browser behaviour is guaranteed without testing it.
11. Add tests with each feature.
12. Run relevant tests and report actual results.
13. Do not modify task/backlog data outside the repository's designated backlog tooling, if any.
14. Preserve existing project conventions unless they conflict with an explicit requirement.
15. Keep commits focused and do not commit unless explicitly requested.

## 4. Out-of-scope guardrails

Do not add:
- WordPress or another CMS as the application foundation.
- A large frontend framework without approval.
- Chat, comments, reactions, or spectator interaction.
- Multiple-author collaboration.
- Offline editing.
- Full Markdown support.
- Rich-text import.
- Audio/video recording.
- IME support in the first release.
- User accounts for spectators.
- Advertising or behavioural tracking.

## 5. Definition of done

A milestone is done only when:
- Its acceptance criteria pass.
- Tests are added and pass.
- Failure paths are handled.
- Security implications are considered.
- Documentation is updated.
- No unrelated changes are included.
- The agent reports what changed, what was tested, what remains incomplete, and any assumptions.
