# Authoring, Markdown, Event Semantics, and Replay

## 1. Editor philosophy

The editor is a writing instrument, not a general-purpose word processor.

The application accompanies the performance; it does not direct it. The author may choose to see or hide progress gauges. The live screen must not introduce unnecessary controls, notifications, or interruptions.

The editor's canonical document representation is Markdown using the limited syntax below.

## 2. Supported Markdown subset

Only these constructs are supported in the initial release:

- Headings.
- Bold.
- Italic.
- Strikethrough.
- Ordered and unordered lists.
- Blockquotes.
- Horizontal rules.

The implementation MUST NOT claim full CommonMark compatibility.

The exact delimiter forms should be documented in the parser tests. A reasonable initial mapping is:
- Headings: `#` through `######` at line start.
- Bold: `**text**`.
- Italic: `*text*`.
- Strikethrough: `~~text~~`.
- Unordered lists: `- ` or `* ` at line start.
- Ordered lists: `1. ` style at line start.
- Blockquotes: `> ` at line start.
- Horizontal rule: a line containing `---`.

No links, images, inline code, fenced code blocks, tables, or embedded HTML are supported.

## 3. Progressive visual formatting

When a complete formatting pair is entered, its markers disappear immediately and the enclosed text is rendered with the corresponding visual style.

Example: after the author completes `**word**`, the editor displays `word` in bold without the asterisks.

Once a formatted segment has been committed visually, the author cannot edit its formatting markers in place. To change or remove formatting, the author deletes the relevant text and types it again with the desired syntax or without formatting.

The editor must still preserve a canonical Markdown representation for persistence and final-text export. The visual editing layer must map rendered positions to canonical document positions reliably.

The implementation must carefully define how incomplete delimiters are displayed, how a closing delimiter is recognised, and how cursor positions map through hidden markers. These are implementation details, but they must be covered by automated tests and must not cause cursor jumps or lost characters.

## 4. Paste behaviour

Pasting from the clipboard creates one paste event, regardless of the number of characters.

Clipboard content is converted to plain text and then interpreted using the supported Markdown subset. Formatting from the source application or webpage is not retained. The implementation must not import arbitrary HTML styling.

If pasted text contains unsupported markup, it is treated as plain text; it must not execute or inject HTML.

## 5. Event granularity

The journal records the author's observable editing gestures as closely as practical.

### Required event boundaries

- Typing a 20-character sentence produces 20 insertion events.
- A paste operation produces one paste event.
- A selection is a distinct event.
- Replacing a selection by paste produces a selection event followed by a paste/replacement event.
- Replacing a selection by typing produces a selection event, then a deletion effect and insertion of the first typed character according to the actual editor operation. The deletion is not silently merged into a synthetic replacement event.
- Undo and redo are explicit operations in the event stream.
- Undoing several operations is represented as an undo operation whose visible replay effect is the resulting text change. Replay does not need to animate every historical operation being undone.
- Cursor movement without text modification is recorded.
- Selection changes are recorded and visible to spectators.

The event log is not merely a list of document snapshots. It must preserve the sequence of observable actions.

## 6. Event ordering and persistence

Each event has a monotonically increasing sequence number within a performance.

The client sends events in sequence. The server:
- Validates the expected sequence.
- Rejects or requests recovery for gaps.
- Detects duplicate submissions idempotently.
- Persists events durably before acknowledging them.
- Applies events in authoritative sequence order.

Asynchronous client/server processing must never reorder events.

An event is not considered saved until the server has acknowledged durable persistence.

No local offline authoring or local event queue is required. If the author loses connection, editing stops. The application may continue in best-effort mode only while the connection remains usable.

## 7. Acknowledgement latency and warning

Recommended initial targets:
- Normal target: p95 durable acknowledgement latency below 100 ms.
- Degraded warning: acknowledgement latency above 500 ms for a sustained interval, or repeated connection/acknowledgement failures.
- Recovery: clear the warning after a sustained healthy interval to avoid flicker.

These are operational starting values, not promises of universal network performance. They should be configurable and measured in production.

The warning appears in the live editor header, advises the author that the connection is unstable and suggests considering ending the performance. It disappears automatically after recovery. The author may continue while the connection remains functional.

If disconnected, the editor must not accept further authoring input as if it were safely recorded.

## 8. Cursor and selection

The event stream records:
- Cursor position.
- Selection anchor and focus, or equivalent directional selection representation.
- Cursor/selection changes.
- The relevant document revision or event sequence context.

The replay renders cursor and selection movement. Spectators should feel that they are looking over the author's shoulder.

The journal stores semantic positions and state, not CSS colours or visual styling.

CSS controls:
- Cursor appearance.
- Selection appearance.
- Animation and transition details.
- Light/dark theme adaptation.

Live and replay use the same presentation rules. Theme choice belongs to the viewer and must not alter event semantics.

## 9. Undo and redo

Undo and redo are explicit event types. They must reproduce the resulting document state during replay.

The replay need not show internal browser/editor implementation details or animate a reverse traversal of every operation in the undo stack. It must show the visible result of the undo/redo action.

## 10. Browser spelling and autocorrection

Disable browser spell-check and autocorrection in the editor where supported. The application does not attempt to record platform-specific automatic spelling corrections.

Do not add an application-level autocorrection feature in the initial release.

## 11. IME and composition

Composition-based input, including non-Western IME workflows, is explicitly out of scope for the initial release. The implementation should avoid knowingly corrupting ordinary input, but it is not required to provide a complete composition-event model in v1.

This limitation must be documented. Supporting IME later will require a dedicated event model that records committed text rather than intermediate composition states.

## 12. Character and word counts

The product displays character counts with and without spaces. The specification uses the label **SEC** for the relevant character-count statistic.

For consistency, define and document:
- Whether counts include Markdown delimiters.
- Whether line breaks count as characters.
- Whether Unicode grapheme clusters or code points are counted.
- Whether spaces means only U+0020 or all whitespace.

Recommended behaviour: count the rendered textual content, exclude Markdown syntax delimiters, count line breaks as characters, and use Unicode grapheme clusters for user-facing character counts. Provide both counts with and without whitespace. This recommendation must be confirmed by implementation tests and documented in the UI/help text.

Word counting must use a deterministic, documented rule. Do not assume whitespace splitting is correct for every language; the initial target is Western-language writing.

## 13. Replay engine

The replay engine is a frontend module independent of the Rust server.

It consumes either:
- A recorded event log.
- A live WebSocket event stream.

Both sources feed the same event interpreter and rendering pipeline.

Required capabilities:
- Play.
- Pause.
- Resume.
- Variable playback speed.
- Timeline and seeking.
- Stop at a selected instant.
- Jump to a specific point.
- Cursor and selection rendering.
- Deterministic document reconstruction.
- Recovery from snapshots.
- Event-log format versioning.

Live and replay are modes of the same engine, not separate implementations.

## 14. Snapshots and deterministic reconstruction

The system stores periodic snapshots to accelerate seeking and recovery. A snapshot contains the canonical document state and any editor state required to resume rendering, including cursor/selection state where relevant.

A replay seek:
1. Finds the nearest preceding snapshot.
2. Loads that snapshot.
3. Applies subsequent events in sequence until the requested position.
4. Renders the resulting document and cursor/selection state.

The event log remains the authoritative history. Snapshots are derived acceleration data and may be rebuilt.

## 15. Event schema and versioning

Every event must include:
- Event schema version.
- Performance/session identifier.
- Monotonic sequence number.
- Server timestamp.
- Event type.
- Event payload.
- Optional client diagnostic timestamp, clearly distinguished from authoritative server time.

The server timestamp determines authoritative event order and replay timing. Sequence number determines strict order when timestamps are equal or have insufficient precision.

Event schema changes require version increments and migration or compatibility handling. Archived performances must remain replayable after application upgrades.

## 16. Event timing

The server is authoritative for event timestamps. Client timestamps may be retained for latency diagnostics but must not define replay order.

The replay engine should preserve the relative timing of events. Playback speed scales elapsed intervals while preserving event order.

A long idle interval is part of the performance and must remain represented in the timeline. The UI may provide a configurable way to accelerate or skip idle periods only if this does not change the underlying recording.
