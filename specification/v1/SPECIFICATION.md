# The Blank Page
## Functional and Technical Specification

**Version:** 1.0

## 1. Product definition

*The Blank Page* is a web application for live literary writing performances.

A single author writes during a scheduled or immediately started session. Spectators can watch the writing live, later replay the recorded performance, or read the final text directly.

The writing process is the performance. The final text is its stabilised trace, not a substitute for the event.

The application is not a collaborative editor, a streaming-video platform, or a social network. Spectators do not send messages, suggestions, reactions, or edits to the author.

## 2. Product principles

1. **The writing act is the work.** The event history must preserve the observable sequence of author actions.
2. **The author remains in control.** The application provides information and safeguards but does not impose pacing or interrupt the writing unnecessarily.
3. **Observation, not participation.** Spectators watch from the outside, as if looking over the author's shoulder.
4. **Live and replay share one rendering model.** The same document and event semantics must be used in both modes.
5. **The event log is authoritative history.** The final text is a separately stored, publishable result.
6. **No offline authoring.** A live performance depends on a functioning connection to the server.
7. **Minimalism.** The live authoring screen contains only the editor, essential performance controls, and optional gauges.

## 3. Scope

### 3.1 Included in the initial release

- One author account.
- Public homepage and performance pages.
- Scheduled, draft, published, cancelled, and completed performances.
- Author dashboard and performance management.
- Live writing editor with a deliberately limited Markdown syntax.
- Live spectator view.
- Persistent event log and replay engine.
- Final text publication.
- Replay controls, timeline navigation, and event-accurate document reconstruction.
- RSS feed for past performances.
- ICS calendar feed for upcoming performances.
- Mailing-list subscription and unsubscribe.
- Browser push and email notification flows, subject to configuration and consent.
- Administration and security controls.
- Basic performance statistics.

### 3.2 Explicitly out of scope initially

- Multiple authors or simultaneous co-authoring.
- Spectator accounts.
- Spectator interaction with the author.
- Offline authoring or client-side continuation after connection loss.
- Non-Western IME composition support.
- Full CommonMark or arbitrary Markdown compatibility.
- Rich-text formatting imported from external applications.
- Video or audio capture of the author.
- Native mobile applications.
- Collaborative editing, comments, reactions, or chat.
- Automatic correction or browser spell-check inside the editor.

## 4. Roles

### Author
The single authenticated person who schedules and performs sessions, manages publication, and reviews statistics.

### Spectator
An anonymous visitor who can view public performances, follow a live session, replay a past session, or read its final text.

### Administrator
The operator responsible for application configuration, security, backups, and maintenance. In the initial single-author deployment, administrator capabilities may be held by the author account but MUST remain logically distinct from public functionality.

## 5. Public-facing functionality

### 5.1 Homepage hero priority

The homepage displays at most one primary hero, chosen in this order:

1. A performance currently in progress.
2. Otherwise, the next upcoming published performance.
3. Otherwise, the most recent past performance.
4. If no performance exists, no hero is displayed.

A live performance always takes precedence over an upcoming one.

The homepage also contains:
- A paginated list of recent past performances.
- A link to the RSS feed.
- A calendar of upcoming performances.
- A link to the ICS feed.
- A single warning notification when at least one cancelled performance has a planned date still in the future.

The cancellation warning MUST remain visible while that condition is true. It MUST NOT be dismissible and MUST NOT depend on browser-side dismissal state. It disappears when no cancelled performance remains in the relevant future period.

Past-performance list entries show title, date, duration, word count, and character count. Character-count definition is specified in `AUTHORING_AND_REPLAY.md`.

### 5.2 Upcoming performance

An upcoming performance page shows:
- Title.
- Optional description.
- Planned date and time, with timezone made explicit.
- Expected duration.
- Calendar-add action.
- Link to the waiting page.

The waiting page includes:
- Countdown in days, hours, minutes, seconds, and hundredths of a second.
- Calendar action.
- Browser push notification subscription action.
- Email notification subscription action.

When planned start time passes and the performance has not started, the countdown becomes an elapsed-time counter starting at the planned time. Its visual state changes to indicate lateness.

When the performance starts, the waiting page automatically navigates to the live performance view.

When cancelled, the waiting content is replaced by the author's apology/explanation.

The spectator's playback position is independent of the actual live position. Refreshing or reconnecting MUST resume the spectator from their previous viewing position, not silently jump to the live edge.

### 5.3 Past performance

A past performance page provides:
- The final text, immediately readable.
- A replay action.
- Metadata and statistics.
- A replay page with play, pause, resume, speed control, timeline seeking, and precise-position sharing.

The final text MUST remain available without requiring replay.

### 5.4 Replay deep links

A replay URL MAY encode a timestamp or event position. Opening it starts the replay at that position. The link MUST remain valid as long as the replay remains publicly available.

### 5.5 Mailing list

Visitors MAY subscribe to receive:
- New performance announcements.
- Cancellation notices.
- Recent-performance announcements.

Unsubscription MUST be straightforward and available in every mailing-list message. Subscription and unsubscribe flows MUST use confirmation tokens and avoid exposing subscriber addresses publicly.

## 6. Author authentication and account

There is one author account in the initial release.

The first-time setup collects:
- Username (required).
- Password (required).
- Email address (required).
- Public author name (required).
- Site name (required, default: `The Blank Page`).
- Motto (optional).
- Personal description (optional).
- Site description (optional).
- Social links (optional).

The login page provides a password-reset flow using email. Passwords MUST be stored using a modern password-hashing algorithm. Authentication endpoints MUST be rate-limited and protected against common web attacks.

All author pages require authentication.

## 7. Author navigation

The author area has a persistent navigation menu containing:
- Start a performance now.
- Dashboard.
- Upcoming performances.
- Past performances.
- Configuration and preferences.
- Account.
- Trash.

The live performance window is deliberately separate from the standard author shell. It has no side navigation, standard header, or footer.

## 8. Dashboard

The dashboard contains:

### 8.1 Upcoming-performance hero

The next scheduled performance is shown in a hero when it is within a configurable lead time, 15 minutes by default. This hero appears on all author-area pages, not only the dashboard.

It displays:
- Performance title and planned time.
- Countdown, then elapsed-time counter after the planned start.
- `Start now` action.
- `Start at time` switch.
- `Cancel` action with optional apology/explanation.

The `Start now` action opens the live performance screen.

The start action MUST be visually prominent when the planned time has arrived.

### 8.2 Automatic start

`Start at time` is a persistent property of the scheduled performance and can also be changed on its edit page.

When enabled:
- The application attempts to open the live performance in a new browser window at the scheduled time, provided the author is connected.
- Enabling the option immediately runs a popup-capability test. The test opens a temporary window, confirms that it opened, and closes it immediately.
- If no confirmation is received within one second, the author is warned and shown instructions for allowing popups.
- The application MUST NOT keep an empty window open as a reservation.
- A successful test is not a guarantee that the browser will permit a later automatic window opening.
- If automatic opening fails at the scheduled time, the author is notified by push and email where configured.
- The server-side session start and event recording MUST NOT depend on successful popup opening. The author must still be able to enter the active session manually.

Browser restrictions make this behaviour uncertain. It MUST be validated in a browser compatibility spike and documented honestly in the UI.

### 8.3 Dashboard statistics

The dashboard presents recent performance statistics, including:
- Duration.
- Words.
- Characters.
- Unique live spectators.
- Peak concurrent live spectators.
- Readers since publication.
- Spectators who have replayed the performance.

It also presents:
- The ten most recent past performances.
- The ten next upcoming performances.
- An agenda/calendar column.

Tables show titles and dates, with links to the relevant performance management page. The upcoming table includes an add-performance action.

Historical statistics should default to the last year, with an option to view the complete history. The first release should favour clear tables and useful charts over elaborate analytics.

## 9. Performance management

### 9.1 Create and edit upcoming performances

Fields:
- Title.
- Description.
- Planned date and time.
- Target length, expressed in words or characters.
- Expected duration.
- Published/draft state.
- `Start at time` setting.
- `End at scheduled time` setting.

A draft is not visible on the public site, public feeds, or public calendar.

A future performance may be edited until its planned date/time has passed. Once that time has passed, it cannot be edited; it may only be moved to the trash, subject to lifecycle rules.

The author MAY choose to notify relevant subscribers when a performance changes.

### 9.2 Cancellation

Cancellation is distinct from deletion.

A cancelled performance:
- Remains known to the application.
- Is shown as cancelled in the public calendar where appropriate.
- Contributes to the homepage cancellation warning while its planned date is still in the future.
- May trigger notifications to spectators who can be contacted.
- Stores an optional apology/explanation written by the author.

### 9.3 Deletion and trash

Deletion removes a performance from all public presentation, including homepage, RSS, and ICS feeds.

Deletion is initially reversible: the performance moves to the trash. It can be restored or permanently deleted.

Before moving a scheduled performance to the trash, the application MUST warn the author that people may already have been informed and require explicit confirmation.

Permanent deletion from the trash is irreversible.

Automatic permanent deletion occurs only after the later of:
1. A configurable retention period since the item entered the trash.
2. A configurable retention period relative to the performance's planned date.

### 9.4 Past performances

A completed performance cannot have its event history or final text edited in place.

The author may:
- Unpublish the final text.
- Disable public replay access.
- Move the performance to the trash.

Unpublishing the final text does not automatically disable replay access, and disabling replay does not automatically unpublish the final text. These are independent controls.

## 10. Live authoring screen

The live screen opens in a separate window without the standard author navigation, header, or footer.

The intended presentation:
- Immersive, distraction-free.
- Attempts fullscreen where browser permissions allow.
- Editor centred horizontally.
- Editor width approximately `33em`.
- No decorative content in the side margins.
- Compact fixed header to preserve vertical writing space.

The header contains:
- An always-visible `End` control.
- Optional performance gauges.
- Controls to hide individual gauges or all gauges.

The initial live screen is an empty page with a centred `Start` button and nothing else. Clicking `Start` begins the performance immediately and replaces the button with the editor.

There is no pause control. A live performance is not pausable.

`End` requires confirmation to prevent accidental termination.

The application MUST NOT interrupt the author with congratulations or warnings when the writing target is reached during the performance. Target achievement is celebrated on the completion screen.

If the planned end time passes and mandatory ending is disabled, the author may continue. The time gauge becomes red and its intensity increases with lateness.

If mandatory ending is enabled, the server ends the performance at the scheduled end time. The author cannot continue past that point.

## 11. Gauges and live statistics

Statistics are sampled periodically, approximately once per second:
- Word count.
- Character count.
- Concurrent spectators.
- Unique spectators since performance start.

The author can show or hide:
- Writing-target progress.
- Time progress.
- Other live statistics.

Visibility preferences persist across sessions.

Writing-target progress compares actual progress with the theoretical linear progress required to reach the target by the scheduled end.

Target gauge colour:
- Green when ahead of theoretical progress.
- Orange when behind by no more than 2% of the final target.
- Red when behind by more than 2% of the final target.
- Red intensity increases with the size of the deficit.

The 2% threshold is measured against the final target, not the theoretical target at the current instant.

The time gauge turns red after the scheduled end if ending is not mandatory. Red intensity increases with elapsed overrun.

The `End` control remains visible regardless of gauge visibility.

## 12. Connection loss and degraded performance

The server is the sole authority for the live document and event order.

The author MUST NOT continue editing locally when disconnected. No offline queue or local recovery mode is required.

The client monitors event acknowledgement latency and connection health. When performance is degraded, it displays a warning in the editor header suggesting that the author consider ending the performance.

The warning:
- Appears when the connection or server acknowledgement performance is persistently degraded.
- Disappears automatically when performance returns to normal.
- Does not force the author to stop.
- Does not prevent best-effort operation while a connection remains usable.

Each client-originated event has a monotonically increasing sequence number. The server validates ordering, detects duplicates and gaps, and acknowledges durable persistence. Out-of-order asynchronous processing MUST NOT reorder the performance.

The event must not be presented as durably saved until the server confirms persistence.

## 13. Reconnection

If the author's browser disconnects or closes:
- The performance continues on the server.
- Event recording continues.
- The server may end the performance at the mandatory end time.
- The author can reconnect from the dashboard.
- If the performance is active, the dashboard offers a way to return to the live screen or end the performance.

An author disconnect MUST NOT itself end the performance.

## 14. Completion screen

After manual or automatic ending, the author sees:
- A congratulatory message.
- Final statistics.
- A control to close the window.

If the target was reached, the congratulations are more prominent.

## 15. Author replay

The author uses the same replay engine as spectators.

The author replay view is inside the standard author shell. It includes:
- Read-only editor.
- Statistical chart above the editor.
- Timeline synchronised with replay.
- A red vertical line indicating the current replay position.
- Clicking the chart seeks to the corresponding time.
- During playback, the line advances with replay.
- Manual seeking moves the line.

Charts cover the full performance and include:
- Cumulative words.
- Cumulative characters.
- Concurrent spectators.
- Cumulative unique spectators.

Exact values and timestamps on chart hover are recommended implementation behaviour. Interactive legend toggles are also recommended, but must not be treated as essential product requirements if they complicate the first release.

## 16. Spectator live and replay

Live and replay MUST use the same event interpretation and document-rendering logic.

The spectator should see:
- The text as it evolves.
- Cursor position and movement.
- Text selection and changes to selection.
- The author's editing actions as they occur.

The spectator's playback position is individual. It must not be conflated with the live edge.

Replay controls:
- Play.
- Pause.
- Resume.
- Playback speed.
- Seek/timeline.
- Return to a selected point.
- Share a link to a precise point.

The replay engine must support deterministic reconstruction, event-log versioning, and periodic snapshots.

## 17. Feeds and notifications

- RSS: recent public past performances.
- ICS: upcoming public performances, with cancellation state represented appropriately.
- Email notifications: subscription, new schedule, cancellation, and configured updates.
- Browser push: opt-in only, with permission requested in response to an explicit user action.

Notification delivery must be asynchronous and retryable. Failures must not block performance creation, cancellation, or live writing.

## 18. Security and privacy

- All author routes require authentication.
- Passwords are hashed with a modern password-hashing algorithm.
- Sessions use secure, HttpOnly, SameSite cookies.
- CSRF protection is required for state-changing requests.
- Public spectator access does not require an account.
- No behavioural profiling or advertising tracking is required.
- Any anonymous visitor identifier used for unique-spectator statistics must be random, purpose-limited, and retained only as long as needed.
- The implementation must document the legal basis and cookie-consent treatment for analytics identifiers and notification subscriptions.
- Secrets and credentials must never be committed to source control.
- Rate-limit login, password reset, mailing-list subscription, and other abuse-prone endpoints.
- Validate and sanitise all user-controlled text and URLs.
- Protect against XSS, CSRF, SSRF, SQL injection, open redirects, and path traversal.
- Use HTTPS in production.

## 19. Non-functional requirements

- Responsive public pages.
- Live updates without full-page refresh.
- Reliable persistent event recording.
- Deterministic replay.
- Accessible controls and readable contrast.
- Clear error and degraded-connection states.
- Maintainable, modular implementation.
- Self-hostable deployment.
- Documented backup and restore procedure.
- Database migrations under version control.
- No dependency on a proprietary hosted platform for core functionality.

## 20. Acceptance principle

A feature is not complete merely because its screen exists. It is complete when its state transitions, persistence, failure behaviour, public/private visibility, and acceptance criteria are implemented and tested.
