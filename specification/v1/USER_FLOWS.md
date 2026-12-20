# User Flows and Screen Behaviour

## 1. Public visitor journeys

### 1.1 Homepage

On page load, resolve the public hero using this strict priority:
1. Active performance.
2. Next published upcoming performance.
3. Latest past performance.
4. No hero.

The page also renders recent past performances, pagination, RSS link, upcoming calendar, and ICS link.

If one or more cancelled performances have a planned start in the future, render one persistent warning containing the relevant cancellation information. Do not provide a dismiss button or persist dismissal state.

### 1.2 Join a live performance

1. Visitor selects the live hero.
2. Live spectator page loads.
3. The current performance state and event stream are fetched.
4. The viewer starts at the appropriate initial position for a new visitor.
5. Events are applied in server order.
6. If the visitor refreshes or disconnects, restore their own last acknowledged playback position.
7. Do not automatically jump the viewer to the live edge after reconnect.

The exact persistence mechanism for an anonymous viewer's playback position is an implementation choice. A random browser identifier and local playback position may be used, subject to privacy review.

### 1.3 Upcoming performance

1. Visitor opens an upcoming performance.
2. Visitor can add it to a calendar or open the waiting page.
3. Visitor may explicitly opt into push or email notifications.
4. Waiting page shows countdown.
5. If planned time passes before start, display elapsed time from planned start with late-state styling.
6. When the session starts, transition automatically to live view.
7. If cancelled, replace the waiting content with apology/explanation.

### 1.4 Past performance

1. Visitor opens a past performance page.
2. Final text is immediately available.
3. Visitor may start replay.
4. Replay starts at the beginning unless a deep-link position is present.
5. Visitor can pause, resume, change speed, and seek.
6. Visitor can share a link to the current replay position.

## 2. Author first-time setup and login

### First-time setup
The first application setup creates the single author account. Required fields: username, password, email, public author name, site name. Optional profile/site metadata may be completed later.

The setup route must not remain publicly usable after account creation.

### Login
1. Author submits username and password.
2. Server verifies credentials.
3. Successful login creates a secure session.
4. Author is redirected to dashboard.
5. Failed attempts are rate-limited and produce a generic error that does not reveal whether the username exists.

### Password reset
1. Author requests reset using email.
2. Application sends a single-use, time-limited token.
3. Author opens reset link and chooses a new password.
4. Token is invalidated after use or expiry.

## 3. Author dashboard

The dashboard shows the upcoming-performance hero when the next scheduled performance is within the configured lead time (15 minutes by default). The same hero is visible throughout the author area.

The dashboard also shows:
- Recent performance statistics.
- Ten latest past sessions.
- Ten upcoming sessions.
- Calendar/agenda.
- Add-performance action.

Selecting a performance opens its management/detail page.

## 4. Schedule a performance

1. Author opens upcoming performances and selects Add.
2. Author enters title, optional description, planned date/time, target (words or characters), expected duration, publication state, automatic-start setting, and mandatory-end setting.
3. Application validates required fields and date/time.
4. Author saves.
5. Published performances become visible publicly and appear in feeds/calendar.
6. Drafts remain private and excluded from public feeds.

A performance can be edited only while its planned time is still in the future.

## 5. Start immediately

1. Author selects Start a performance now.
2. Application creates an immediate performance record or uses a dedicated unscheduled-session flow.
3. Live window opens.
4. Screen initially shows only a centred Start button.
5. Author selects Start.
6. Performance becomes active and event recording begins.
7. Editor appears.

The implementation must define whether immediate performances receive a generated title and whether the author may edit metadata after completion. This must not delay the core live-writing flow.

## 6. Automatic start

1. Author enables `Start at time` on a scheduled performance.
2. Client immediately performs the temporary popup test.
3. If the test fails within one second, show instructions to allow popups.
4. At scheduled time, server starts the session state and event recording.
5. Client attempts to open the live author window.
6. If browser policy blocks it, send push/email alert where configured and retain manual entry through dashboard.

Do not reserve a blank browser window.

## 7. Cancel a performance

1. Author selects Cancel.
2. Application asks for optional apology/explanation.
3. Author confirms.
4. Performance state becomes cancelled.
5. Public calendar and homepage warning update.
6. Configured notification jobs are queued.
7. The performance remains in the system and is not treated as deleted.

## 8. Delete and restore

### Move to trash
1. Author selects Delete.
2. If the performance is scheduled or may already have been announced, show a warning.
3. Require explicit confirmation.
4. Remove it from all public presentation and feeds.
5. Move it to trash.

### Restore
1. Author opens Trash.
2. Selects an item.
3. Selects Restore.
4. Restore the prior lifecycle state where valid.
5. If the planned time has passed, do not restore it as an editable upcoming performance.

### Permanent deletion
Require explicit confirmation. Permanent deletion removes the item and its associated data according to retention and legal obligations.

## 9. Live authoring

1. Author enters the live window.
2. Initial view contains only Start.
3. Author selects Start.
4. Server establishes active state and starts the event sequence.
5. Author writes; each keystroke is recorded as its own insertion event.
6. Paste is recorded as one paste event.
7. Selection and cursor movement are recorded.
8. Gauges update approximately once per second.
9. Author may hide individual gauges or all gauges.
10. End remains visible.
11. Author selects End and confirms.
12. Server finalises the event stream and text.
13. Completion screen displays congratulations and final statistics.

No pause function exists.

## 10. Degraded connection

1. Client detects persistent latency, missed acknowledgements, or connection degradation.
2. Warning appears in editor header and suggests considering ending the performance.
3. Author may choose to end or continue.
4. If the connection remains usable, best-effort operation continues.
5. If disconnected, author cannot continue editing.
6. Server remains authoritative and continues the performance lifecycle, including mandatory end.
7. On reconnection, author returns through dashboard.

Warning disappears automatically when connection performance returns to normal.

## 11. Author reconnects

1. Author returns to dashboard.
2. Dashboard detects an active session.
3. Author chooses to return to the live screen or end the performance.
4. Live screen reconstructs current state from server state/event history.
5. Author disconnect does not end the session.

## 12. Replay as author

1. Author opens a completed performance.
2. Selects Replay.
3. Standard author shell is visible.
4. Read-only editor and full-session chart load.
5. Playback position is represented by a vertical red marker.
6. Chart click seeks replay.
7. Playback advances marker and text together.
8. Manual seek updates both.

## 13. Lifecycle state model

A performance lifecycle should distinguish at least:
- `draft`
- `scheduled`
- `active`
- `completed`
- `cancelled`
- `trashed`

A trashed item retains its previous state for restoration. Permanent deletion is a separate irreversible action.

Invalid transitions must be rejected server-side. In particular:
- `completed` cannot return to `active`.
- `cancelled` is not equivalent to `trashed`.
- A past performance cannot be edited as an upcoming performance.
- A trashed performance is excluded from all public views and feeds.
