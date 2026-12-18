> **SUPERSEDED** — This document is the early draft specification. The canonical specification package is now in [`specification/`](specification/README.md). This file is kept for historical reference.

# The Blank Page

## Functional and Technical Specification

**Version:** 0.1  
**Status:** Initial specification  
**Project:** The Blank Page

---

# 1. Project Overview

## 1.1. Concept

The Blank Page is a web application designed to turn literary writing into a public artistic performance.

An author starts a writing session that spectators can attend live. They watch the text emerge through the author's actions: typing, cursor movements, corrections, deletions, rewrites, and pauses.

The experience is not based on a video recording or screen capture of the author's computer. Instead, it relies on transmitting editing events and reproducing them in a dedicated web-based reading interface.

Each spectator therefore has access to a genuine reading environment adapted to their device and preferences, including typography, text size, theme, and reading width.

A session can be watched live or replayed later from its recorded event log.

The final text is also available independently of the replay.

## 1.2. Guiding Principles

- The act of writing itself constitutes the performance.
- The final text is not the entire work: the process of creating it has artistic value of its own.
- Spectators witness the writing process but do not participate in it.
- The presentation is native to the web and adapts to each spectator's preferences.
- Every session can be preserved and faithfully replayed.
- The platform must not turn writing into a competition or popularity contest.
- The author retains control over sessions, their duration, and their publication.

## 1.3. Target Users

**Author:** the person who organizes and performs writing sessions.

**Spectator:** anyone attending a live session or viewing an archived session.

Spectators must not be required to create an account to access public sessions.

---

# 2. General Architecture

## 2.1. Architecture Principles

The application is a standalone web server written in Rust.

In production, it runs behind a Caddy reverse proxy, which handles TLS termination and other proxy-related responsibilities.

The application serves:
- HTML pages;
- CSS and JavaScript assets;
- HTTP APIs;
- WebSocket connections;
- archives and related documents.

The frontend and backend are not intended to be separate applications.

## 2.2. Technology Stack

| Component | Technology |
|---|---|
| Server language | Rust |
| Async runtime | Tokio |
| HTTP server | Axum |
| WebSocket | Axum |
| Serialization | Serde |
| Database | SQLite |
| Database access | SQLx |
| HTML templates | Askama |
| Frontend | Native HTML, CSS, JavaScript |
| Editorial presentation | LaTeX.css |
| Reverse proxy | Caddy |

The frontend should avoid heavyweight JavaScript frameworks. Interfaces should be implemented using native web technologies.

## 2.3. Logical Components

The application consists of the following components:

1. Session management.
2. Author interface and editor.
3. Session engine.
4. Event recording.
5. Live event distribution.
6. HTML/JavaScript replay engine.
7. Archive management.
8. Calendar management.
9. Notification subscriptions.

The replay engine is an independent frontend component. It must not depend directly on the Rust server.

It must support two event sources:
- a recorded event log;
- a live event stream.

Both sources must use the same playback and rendering mechanism.

---

# 3. Session Management

## 3.1. Session Lifecycle

A session has one of the following states:

- **Draft:** session being prepared.
- **Scheduled:** session published in the calendar.
- **Waiting:** scheduled session whose start time has not yet arrived.
- **Live:** the author is writing.
- **Completed:** the author has finished the session.
- **Interrupted:** the session has been stopped prematurely or interrupted by an incident.

State transitions must be consistent and enforced by the server.

## 3.2. Session Parameters

When creating a session, the author may define:

- A title.
- An optional description.
- A start date and time.
- An optional writing target.
- An optional duration.
- An optional end time.
- Whether the end time is mandatory.
- The visibility of selected public indicators, including the spectator count.

### Writing Target

The writing target is optional.

It can be expressed as:
- a number of characters, including spaces;
- a number of characters, excluding spaces;
- a number of words.

A progress indicator is displayed whenever a target is defined.

Progress is calculated from the current document.

### Duration and End Time

The author may define:
- a duration relative to the session start;
- an end time.

A second progress indicator displays temporal progress.

If a mandatory end time is defined, the session stops automatically at that time. The author cannot continue writing beyond that deadline.

A session may also be ended voluntarily before its scheduled end.

## 3.3. Disconnections and Interruptions

An author disconnection must not result in the loss of the document or any previously recorded events.

The author must be able to reconnect and recover the current session state.

The exact behavior after an extended interruption remains to be defined: resume the session, mark it as interrupted, or close it automatically.

A technical interruption must never corrupt the event log.

---

# 4. Author Interface

## 4.1. General Principles

The author interface is a writing environment designed for performance.

It must be restrained, readable, and free from unnecessary decorative elements.

It must allow the author to focus on the text while providing access to the information needed to manage the session.

## 4.2. Markdown Editor

The editor supports Markdown.

Visual formatting is applied as the author types.

Examples:
- Two underscores surrounding text produce italic formatting.
- Two asterisks surrounding text produce bold formatting.
- Markdown headings are rendered as headings.
- Markdown lists and blockquotes are supported.

The editor must preserve a smooth typing experience.

It must correctly handle:
- cursor position;
- text selections;
- cursor navigation;
- deletions;
- corrections;
- undo and redo;
- pasted text;
- keyboard shortcuts.

Markdown is the canonical representation of the document. Its visual representation must not cause irreversible loss or transformation of the source content.

Markdown markers may be hidden when their formatting is recognized, but they must remain accessible for editing.

## 4.3. Indicators

Depending on session settings, the interface displays:
- word count;
- character count;
- progress towards the writing target;
- elapsed time;
- remaining time;
- temporal progress;
- optionally, the number of spectators currently connected.

Progress indicators must not clutter the writing area.

## 4.4. Session Controls

The author can:
- start a scheduled session;
- end a session;
- interrupt a session;
- view session information;
- recover a session after disconnection.

The possibility of pausing a session remains to be decided.

---

# 5. Spectator Interface

## 5.1. Principles

The spectator interface reproduces the performance in a native reading environment.

It must not reproduce a video or screen capture.

It displays:
- the text;
- the author's cursor;
- cursor movements;
- typing;
- deletions;
- corrections;
- other relevant editing events.

The presentation must remain readable on desktop computers, tablets, and smartphones.

## 5.2. Customization

Spectators can customize:
- light or dark theme;
- font size;
- reading column width;
- line spacing;
- presentation preferences.

Spectator preferences must never alter the performance itself.

## 5.3. Light Theme

The light theme uses a cream-colored background evoking high-quality paper.

A subtle texture may be used, provided it does not interfere with reading.

Typography must prioritize reading comfort.

The editorial presentation is based on LaTeX.css.

## 5.4. Dark Theme

A dark theme is also available.

It must not simply invert the light theme's colors.

The font must be specifically selected to ensure good readability on a dark background. The default LaTeX.css font may not be suitable for this purpose.

## 5.5. Accessibility

The interface must provide:
- keyboard navigation;
- sufficient color contrast;
- support for reduced-motion preferences;
- adjustable text size;
- responsive layouts;
- access to the final text without requiring JavaScript replay.

---

# 6. Replay Engine

## 6.1. Responsibilities

The replay engine is a standalone HTML/JavaScript component.

It must be able to operate from:
- a recorded event log;
- a live event stream.

Both sources must use the same rendering mechanism.

It must not depend directly on the internal implementation of the Rust server.

## 6.2. Features

The engine provides:
- play;
- pause;
- resume;
- variable playback speed;
- freeze frame;
- timeline navigation;
- seeking to a previous point;
- resuming from a selected point;
- display of the author's cursor and actions.

Freeze frame must allow spectators to examine the exact document state at a given moment.

The timeline provides a visual representation of session progress.

## 6.3. Live Synchronization

During a live session, the engine receives events through WebSocket.

Events are reproduced in their original order.

The server is authoritative for event ordering and timestamps.

If a connection is lost, the client must be able to retrieve missing events and restore a consistent state.

Spectators must not need to reload the page to resume following the session.

## 6.4. Determinism

Replay must be deterministic.

The same event log must produce the same document state at the same performance timestamp.

The event log format must be versioned.

Future engine updates must not make older logs unreadable.

Periodic snapshots of the document state may be stored to accelerate navigation through long sessions.

---

# 7. Event Log

## 7.1. Principles

The event log is a central component of the project.

It preserves the sequence of operations that produced the final text.

It must be independent of the interface used to view it.

It is the source of truth for replaying the performance.

## 7.2. Event Types

The event model must support at least:
- text insertion;
- text deletion;
- cursor movement;
- text selection;
- text replacement;
- line breaks;
- relevant formatting operations;
- session start and end events.

Events must contain all information required for faithful reproduction.

Each event has:
- an identifier or sequence number;
- a timestamp;
- an event type;
- event-specific data.

## 7.3. Persistence

The event log is preserved after the session ends.

The final text is also saved in a form that can be accessed immediately.

Subsequent modifications to the final text must never retroactively alter the original performance log.

## 7.4. Export

The application should support exporting:
- the final text as Markdown;
- the event log in its native format;
- optionally, a standalone replay package.

The exact event log format must be defined before implementation.

---

# 8. Homepage and Archives

## 8.1. Homepage

The homepage displays:

1. The current live session, if one exists, with an invitation to join.
2. The next scheduled session, if one exists.
3. The most recent completed sessions.

The homepage must make current activity and upcoming performances immediately visible.

## 8.2. Session List

Each archived session displays at least:
- title;
- date;
- duration;
- word count;
- character count;
- number of distinct spectators.

Statistical indicators must be precisely defined and must not be conflated.

In particular:
- concurrent spectators;
- distinct spectators during the session;
- subsequent replay views.

## 8.3. Session Page

Each completed session has its own page.

It provides access to:
- the final text;
- the performance replay;
- session metadata;
- available statistics.

The final text must be accessible without replaying the performance.

A URL may allow sharing a specific moment in the replay.

---

# 9. Calendar and Notifications

## 9.1. Calendar

The application provides a public calendar of scheduled sessions.

The calendar is also available as an ICS feed, allowing users to subscribe through their calendar software.

The feed must reflect session changes and cancellations.

## 9.2. Mailing List

Visitors can subscribe to a mailing list to receive notifications about upcoming sessions.

Features:
- subscription;
- email address confirmation through double opt-in;
- simple unsubscribe mechanism;
- session scheduling notifications;
- modification or cancellation notifications;
- reminders before a session.

Reminder frequency and timing remain to be defined.

Collected personal data must be limited to what is strictly necessary.

---

# 10. Administration and Security

## 10.1. Author Access

The author interface must be protected by authentication.

Public visitors must never be able to modify a session.

Authentication mechanisms must be simple and robust.

## 10.2. Security

The application must provide:
- validation of server-side input;
- protection against injection attacks;
- secure authentication sessions;
- WebSocket connection controls;
- rate limiting for public interfaces;
- protection of administrative operations;
- regular database backups.

Event logs must never be interpreted as executable code.

## 10.3. Privacy

Public sessions are accessible to spectators.

Drafts and unpublished sessions remain private.

The spectator count may be hidden at the author's request.

Statistical data collection must remain proportionate to the project's needs.

---

# 11. User Experience and Visual Identity

The interface must prioritize:
- restraint;
- reading comfort;
- absence of distractions;
- visual consistency;
- clear typographic hierarchy.

The presentation must not resemble a productivity tool or a social media platform.

The application is intended to provide a literary experience.

The project name is **The Blank Page**.

The visual identity must remain subordinate to the text and the performance.

---

# 12. Non-Functional Requirements

## 12.1. Reliability

- A session must not be lost when a page is reloaded.
- A disconnection must not corrupt the document.
- Events must be preserved in their original order.
- Replay must remain deterministic.
- Final texts must remain accessible independently of their event logs.

## 12.2. Performance

- Events must be delivered to spectators with low latency.
- The server must support multiple concurrent spectators.
- Long session replays must remain smooth.
- Timeline navigation must avoid recalculating the entire document from the beginning.

## 12.3. Compatibility

The application must work on modern browsers, desktop and mobile.

The spectator interface must be responsive.

## 12.4. Operations

The application must be deployable as a standalone service behind Caddy.

It must provide:
- configuration through environment variables or a configuration file;
- database migrations;
- application logs;
- backup and restoration procedures;
- a health-check endpoint;
- graceful shutdown.

---

# 13. Development Roadmap

Development must proceed incrementally. Each phase must produce a testable result.

## Phase 1: Technical Foundation

- Rust project setup and code organization.
- Axum server.
- Askama templates.
- Configuration.
- SQLite and migrations.
- Basic public pages.
- Deployment behind Caddy.

## Phase 2: Event Engine

- Event log format definition.
- Event model.
- Persistence.
- Document state reconstruction.
- Determinism tests.
- Format versioning.

This phase must be validated before building the complete interfaces.

## Phase 3: Author Editor

- Markdown editor.
- Live visual formatting.
- Cursor and selection management.
- Undo and redo.
- Persistence.
- Event generation.

## Phase 4: Replay Engine

- Standalone JavaScript engine.
- Event log loading.
- Document rendering.
- Cursor and cursor movements.
- Playback controls.
- Variable playback speed.
- Timeline.
- Snapshots.

## Phase 5: Live Distribution

- WebSocket support.
- Event broadcasting.
- Spectator synchronization.
- Disconnection handling.
- Reconnection and recovery.

## Phase 6: Session Management

- Session configuration.
- Writing targets.
- Progress indicators.
- Duration and end time.
- Lifecycle and state transitions.
- Automatic session termination.

## Phase 7: Archives and Publication

- Homepage.
- Session list.
- Session detail pages.
- Final text.
- Archived replay.
- Statistics.

## Phase 8: Calendar and Notifications

- Public calendar.
- ICS feed.
- Mailing list.
- Confirmation and unsubscribe mechanisms.
- Notifications.

## Phase 9: Finalization

- Light and dark themes.
- Responsive layouts.
- Accessibility.
- Performance optimization.
- Load and robustness testing.
- Operations documentation.

---

# 14. Open Design Decisions

The following points have not yet been decided and must not be treated as established requirements.

1. Exact event log format.
2. Internal Markdown editor structure and live formatting strategy.
3. Whether a session can be paused.
4. Behavior after an extended author disconnection.
5. Whether interrupted sessions can be published.
6. Retention period for event logs and statistics.
7. Exact definition of a distinct spectator.
8. Session deletion and archival policy.
9. Draft and private session management.
10. Email delivery solution.
11. Reminder timing and frequency.
12. Whether session metadata can be modified after completion.
13. Event log versioning and compatibility policy.
14. Policy for updating final texts after publication.

The development LLM must raise decisions when they become blocking rather than inventing answers.

---

# 15. Instructions for the Development LLM

This document is the initial functional and technical reference for the project.

Development must follow these principles:

- Do not introduce additional frameworks or technologies without justification and approval.
- Avoid overengineering.
- Prefer simple, independent, testable components.
- Maintain a clear separation between the Rust server, editor, and replay engine.
- Never conflate the current document, the event log, and the final text.
- Preserve compatibility with older event logs.
- Do not add unrequested social features.
- Do not invent behavior for unresolved design decisions.

Before each development phase:

1. Inspect the repository state and relevant project history.
2. Check that no uncommitted local changes risk being overwritten.
3. Present a concrete action plan.
4. Identify out-of-scope work.
5. Highlight ambiguities and decisions requiring approval.
6. Wait for approval before modifying code.

Each phase must include appropriate tests and verification of its results before proceeding to the next phase.

The development LLM must prioritize delivering a functional and usable product over producing a complex architecture prematurely.
