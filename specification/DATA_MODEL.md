# Data Model and Event Contract

This document proposes a practical initial data model. Names and SQL types may change during implementation, but lifecycle semantics and event behaviour must remain compatible with the product specification.

## 1. Core entities

### Author
- `id`
- `username`
- `password_hash`
- `email`
- `public_name`
- `motto` nullable
- `personal_description` nullable
- `site_name`
- `site_description` nullable
- `social_links` structured data
- `created_at`
- `updated_at`

There is one author row in the initial release.

### Performance
- `id`
- `title`
- `description` nullable
- `planned_start_at` nullable for immediate sessions
- `planned_duration_seconds`
- `target_kind` (`words`, `characters`, or null)
- `target_value` nullable
- `published`
- `start_at_time`
- `end_at_scheduled_time`
- `status`
- `cancel_message` nullable
- `actual_started_at` nullable
- `actual_ended_at` nullable
- `final_text` nullable or separately related
- `final_text_published`
- `replay_public`
- `created_at`
- `updated_at`
- `trashed_at` nullable
- `state_before_trash` nullable

### PerformanceEvent
- `id`
- `performance_id`
- `sequence`
- `event_id`
- `schema_version`
- `event_type`
- `server_timestamp`
- `client_timestamp` nullable
- `payload_json`

Unique constraints:
- `(performance_id, sequence)`
- `(performance_id, event_id)`

Events are append-only under normal operation.

### PerformanceSnapshot
- `id`
- `performance_id`
- `sequence`
- `server_timestamp`
- `schema_version`
- `document_state_json`
- `editor_state_json`

### PerformanceSample
- `id`
- `performance_id`
- `sampled_at`
- `word_count`
- `character_count`
- `character_count_without_whitespace`
- `concurrent_spectators`
- `unique_spectators`

### SpectatorVisit
A privacy-reviewed anonymous identifier record used for unique visitor metrics.
- `id`
- `performance_id`
- `visitor_token_hash`
- `first_seen_at`
- `last_seen_at`
- `visit_kind` (live, replay, final_text)

Avoid storing raw visitor tokens. Retention and cookie requirements require a separate privacy decision.

### MailingSubscriber
- `id`
- `email`
- `confirmed_at` nullable
- `unsubscribe_token_hash`
- `created_at`
- `unsubscribed_at` nullable

### NotificationSubscription
- `id`
- `performance_id` nullable
- `subscriber_id` nullable
- `channel` (email, push)
- `endpoint_or_address_encrypted`
- `created_at`
- `revoked_at` nullable

### NotificationJob
- `id`
- `kind`
- `deduplication_key`
- `payload_json`
- `status`
- `attempt_count`
- `next_attempt_at`
- `created_at`
- `sent_at` nullable

### ApplicationSettings
Key/value or typed configuration for:
- Dashboard hero lead time.
- Trash retention periods.
- Connection warning thresholds.
- Snapshot interval.
- Statistics sampling interval.
- Site metadata.
- Notification configuration.

## 2. Performance lifecycle

Recommended statuses:
- `draft`
- `scheduled`
- `active`
- `completed`
- `cancelled`
- `trashed`

Trash should preserve the prior status separately. Do not treat trash as a normal public lifecycle state.

The server must validate transitions. The database should constrain status values where practical.

## 3. Event envelope

Example JSON envelope:

```json
{
  "schema_version": 1,
  "performance_id": "opaque-id",
  "event_id": "opaque-unique-id",
  "sequence": 42,
  "client_timestamp": "2026-12-18T12:00:00.123Z",
  "type": "text.insert",
  "payload": {
    "position": 18,
    "text": "x"
  }
}
```

The server adds the authoritative timestamp and persistence acknowledgement. The client timestamp is diagnostic only.

Do not use the example identifiers as a required identifier format.

## 4. Initial event types

The exact payload schema must be versioned and tested. Initial semantic event types should include:

- `editor.start`
- `text.insert`
- `text.paste`
- `text.delete`
- `selection.change`
- `cursor.move`
- `history.undo`
- `history.redo`
- `editor.end`

A replacement by paste is represented by a selection event followed by a paste/replacement event. A replacement by typing is represented by selection, deletion effect, then insertion event(s).

If an implementation needs additional low-level events to preserve fidelity, document them and keep the spectator-visible result coherent.

## 5. Event payload guidance

### `text.insert`
- Position in canonical document coordinate system.
- Inserted text.

A normal typed character is one event. Multi-character input committed as a single browser input operation must be treated according to actual input semantics; paste is always one paste event.

### `text.paste`
- Replacement range or current selected range.
- Plain-text/Markdown payload.
- Normalised insertion position.

Clipboard source formatting is discarded.

### `text.delete`
- Start position.
- Deleted content or enough information to validate/reconstruct the operation.
- Deleted length.

### `selection.change`
- Anchor.
- Focus.
- Direction if available.
- Document/event sequence context.

### `cursor.move`
- Cursor position.
- Document/event sequence context.

### `history.undo` / `history.redo`
- Operation identity or resulting document revision.
- Enough information to deterministically reproduce the resulting document.

The replay must show the resulting text effect, not animate an internal undo stack.

## 6. Position model

Choose one canonical coordinate system and use it consistently across:
- Editor input capture.
- Server validation.
- Event payloads.
- Snapshots.
- Replay.
- Selection and cursor rendering.

The implementation must explicitly decide whether positions are UTF-8 byte offsets, Unicode scalar offsets, UTF-16 code units, or grapheme-cluster offsets. Browser APIs often expose UTF-16 positions, while Rust strings use UTF-8. A conversion layer is required if those systems differ.

Do not leave this implicit. Test emoji, combining marks, and line breaks even though full IME support is out of scope.

## 7. Snapshot contents

A snapshot should contain:
- Canonical Markdown document.
- Current rendered/editor state needed for restoration.
- Cursor position.
- Selection state.
- Last included event sequence.
- Snapshot schema version.

Snapshots are derived data. They can be regenerated from the event log.

## 8. Final text

The final text is stored separately from the event log and snapshots.

The event log is immutable performance history. The final text may be corrected or edited after the performance without rewriting history, subject to the product's publication rules. The authoring UI should make clear that post-performance editorial changes do not alter the replay.

The final text publication record should include:
- Content.
- Revision.
- Publication state.
- Updated timestamp.
- Optional editorial note or revision metadata.

## 9. Event-log integrity

Recommended:
- Database transaction per accepted event or a carefully bounded transaction strategy that preserves per-event acknowledgement semantics.
- Unique constraints for sequence and event ID.
- Append-only application permissions.
- Integrity check that validates contiguous sequence numbers.
- Snapshot consistency check against its sequence.
- Export format for archival backup.

Do not expose database row IDs as replay sequence numbers.
