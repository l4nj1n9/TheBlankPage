/*
 * The Blank Page — ReplayEngine (zero-dependency native browser JS).
 *
 * Mirrors src/events/state.rs (DocumentState) and src/events/format.rs
 * (validate_log / validate_payload) exactly. Canonical positions are UTF-16
 * code-unit offsets, identical to browser selectionStart/selectionEnd and to
 * JavaScript string indexing (String.prototype.length / slice / charCodeAt).
 *
 * Implements v1 AUTHORING_AND_REPLAY.md §13-§16 and SPECIFICATION.md §16:
 * - One engine and interpreter for recorded logs and live WebSocket streams.
 * - Deterministic reconstruction, snapshot-assisted seeking, event-log versioning.
 * - Play, pause, resume, speed scaling that preserves relative event intervals,
 *   timeline seeking, jump to event, stop at selected instant.
 *
 * Exposed as globalThis.TbpReplayEngine (classic script; also works in Boa tests
 * and CommonJS environments).
 */
(function (root) {
  'use strict';

  const LOG_FORMAT = 'the-blank-page.event-log';
  const LOG_VERSION = 2;
  const EVENT_KINDS = [
    'text_insert',
    'text_delete',
    'text_replace',
    'text_paste',
    'cursor_move',
    'selection_set',
    'selection_clear',
    'history_undo',
    'history_redo',
    'editor_start',
    'editor_end',
  ];
  const KIND_SET = Object.create(null);
  for (let i = 0; i < EVENT_KINDS.length; i++) KIND_SET[EVENT_KINDS[i]] = true;

  class StateError extends Error {
    constructor(code, message) {
      super(message);
      this.name = 'StateError';
      this.code = code;
    }
  }

  function isUint(n) {
    return typeof n === 'number' && Number.isInteger(n) && n >= 0;
  }

  function utf16Len(text) {
    return text.length;
  }

  function failOutOfBounds(offset, len) {
    throw new StateError(
      'OffsetOutOfBounds',
      'offset out of bounds: ' + offset + ' (len ' + len + ')'
    );
  }

  function validateUtf16Offset(text, offset) {
    if (!isUint(offset)) failOutOfBounds(Number(offset), text.length);
    const len = text.length;
    if (offset > len) failOutOfBounds(offset, len);
    if (offset > 0 && offset < len) {
      const prev = text.charCodeAt(offset - 1);
      const cur = text.charCodeAt(offset);
      if (prev >= 0xd800 && prev <= 0xdbff && cur >= 0xdc00 && cur <= 0xdfff) {
        throw new StateError(
          'InvalidUtf16Boundary',
          'offset splits a UTF-16 surrogate pair: ' + offset
        );
      }
    }
  }

  function validateRange(text, start, end) {
    if (!isUint(start) || !isUint(end) || start > end) {
      throw new StateError(
        'InvalidRange',
        'invalid range: [' + start + ', ' + end + ')'
      );
    }
    validateUtf16Offset(text, start);
    validateUtf16Offset(text, end);
    return [start, end];
  }

  // Matches state.rs adjust_offset(offset, pos, removed, inserted).
  function adjustOffset(offset, pos, removed, inserted) {
    const end = pos + removed;
    if (offset <= pos) return offset;
    if (offset < end) return pos + inserted;
    return offset - removed + inserted;
  }

  function payloadKind(payload) {
    if (!payload || typeof payload !== 'object' || typeof payload.type !== 'string') {
      return null;
    }
    return payload.type;
  }

  // Mirrors format.rs validate_payload.
  function validatePayload(payload) {
    const t = payloadKind(payload);
    if (!t || !KIND_SET[t]) {
      throw new StateError('InvalidPayload', 'unknown payload type: ' + String(t));
    }
    switch (t) {
      case 'text_insert':
        if (typeof payload.text !== 'string' || payload.text.length === 0) {
          throw new StateError('InvalidPayload', 'text_insert text is empty');
        }
        if (!isUint(payload.pos)) {
          throw new StateError('InvalidPayload', 'text_insert pos must be a non-negative integer');
        }
        break;
      case 'text_delete':
        if (!isUint(payload.start) || !isUint(payload.end) || payload.start >= payload.end) {
          throw new StateError('InvalidPayload', 'text_delete has empty or invalid range');
        }
        break;
      case 'text_replace':
      case 'text_paste':
        if (!isUint(payload.start) || !isUint(payload.end) || payload.start > payload.end) {
          throw new StateError('InvalidPayload', 'text range is invalid');
        }
        if (typeof payload.text !== 'string') {
          throw new StateError('InvalidPayload', 'text must be a string');
        }
        if (payload.start === payload.end && payload.text.length === 0) {
          throw new StateError('InvalidPayload', 'text change is a no-op');
        }
        break;
      case 'history_undo':
      case 'history_redo': {
        const hs = payload.start !== undefined && payload.start !== null;
        const he = payload.end !== undefined && payload.end !== null;
        if (hs !== he) {
          throw new StateError(
            'InvalidPayload',
            'undo/redo requires both start and end when either is given'
          );
        }
        if (hs) {
          if (!isUint(payload.start) || !isUint(payload.end) || payload.start > payload.end) {
            throw new StateError('InvalidPayload', 'undo/redo range start exceeds end');
          }
        } else if (
          payload.text !== undefined &&
          payload.text !== null &&
          payload.text !== ''
        ) {
          throw new StateError('InvalidPayload', 'undo/redo text requires start and end');
        }
        if (
          payload.cursor !== undefined &&
          payload.cursor !== null &&
          !isUint(payload.cursor)
        ) {
          throw new StateError('InvalidPayload', 'cursor must be a non-negative integer');
        }
        break;
      }
      case 'cursor_move':
        if (!isUint(payload.pos)) {
          throw new StateError('InvalidPayload', 'cursor_move pos must be a non-negative integer');
        }
        break;
      case 'selection_set':
        if (!isUint(payload.anchor) || !isUint(payload.head)) {
          throw new StateError('InvalidPayload', 'selection anchor/head must be non-negative integers');
        }
        break;
      default:
        break;
    }
  }

  function cloneState(state) {
    return {
      text: state.text,
      cursor: state.cursor,
      selection: state.selection ? [state.selection[0], state.selection[1]] : null,
    };
  }

  // Pure, atomic mirror of DocumentState::apply (state.rs): returns a NEW state on
  // success and never mutates the input state on error. Ingest-level rules such as
  // non-empty text belong to validatePayload, not to state replay.
  function applyToState(state, payload) {
    if (!payload || typeof payload !== 'object' || typeof payload.type !== 'string') {
      throw new StateError('InvalidPayload', 'payload must be an object with a type');
    }
    const out = cloneState(state);
    const p = payload;
    switch (p.type) {
      case 'text_insert': {
        if (typeof p.text !== 'string') throw new StateError('InvalidPayload', 'text must be string');
        validateUtf16Offset(out.text, p.pos);
        const inserted = p.text.length;
        out.text = out.text.slice(0, p.pos) + p.text + out.text.slice(p.pos);
        out.cursor = adjustOffset(out.cursor, p.pos, 0, inserted);
        if (out.selection) {
          out.selection = [
            adjustOffset(out.selection[0], p.pos, 0, inserted),
            adjustOffset(out.selection[1], p.pos, 0, inserted),
          ];
        }
        break;
      }
      case 'text_delete': {
        validateRange(out.text, p.start, p.end);
        const removed = p.end - p.start;
        out.text = out.text.slice(0, p.start) + out.text.slice(p.end);
        out.cursor = adjustOffset(out.cursor, p.start, removed, 0);
        if (out.selection) {
          out.selection = [
            adjustOffset(out.selection[0], p.start, removed, 0),
            adjustOffset(out.selection[1], p.start, removed, 0),
          ];
        }
        break;
      }
      case 'text_replace':
      case 'text_paste': {
        if (typeof p.text !== 'string') throw new StateError('InvalidPayload', 'text must be string');
        validateRange(out.text, p.start, p.end);
        const removed = p.end - p.start;
        const inserted = p.text.length;
        out.text = out.text.slice(0, p.start) + p.text + out.text.slice(p.end);
        out.cursor = adjustOffset(out.cursor, p.start, removed, inserted);
        if (out.selection) {
          out.selection = [
            adjustOffset(out.selection[0], p.start, removed, inserted),
            adjustOffset(out.selection[1], p.start, removed, inserted),
          ];
        }
        break;
      }
      case 'cursor_move':
        validateUtf16Offset(out.text, p.pos);
        out.cursor = p.pos;
        break;
      case 'selection_set': {
        const s = p.anchor <= p.head ? p.anchor : p.head;
        const e = p.anchor <= p.head ? p.head : p.anchor;
        validateRange(out.text, s, e);
        if (s === e) {
          out.cursor = p.head;
          out.selection = null;
        } else {
          out.cursor = p.head;
          out.selection = [s, e];
        }
        break;
      }
      case 'selection_clear':
        out.selection = null;
        break;
      case 'history_undo':
      case 'history_redo': {
        const hs = p.start !== undefined && p.start !== null;
        const he = p.end !== undefined && p.end !== null;
        if (hs && he) {
          const replacement = p.text !== undefined && p.text !== null ? p.text : '';
          validateRange(out.text, p.start, p.end);
          out.text = out.text.slice(0, p.start) + replacement + out.text.slice(p.end);
          const targetCursor =
            p.cursor !== undefined && p.cursor !== null
              ? p.cursor
              : p.start + replacement.length;
          validateUtf16Offset(out.text, targetCursor);
          out.cursor = targetCursor;
          out.selection = null;
        } else {
          if (p.cursor !== undefined && p.cursor !== null) {
            validateUtf16Offset(out.text, p.cursor);
            out.cursor = p.cursor;
          }
        }
        break;
      }
      case 'editor_start':
      case 'editor_end':
        break;
      default:
        throw new StateError('InvalidPayload', 'unsupported payload type');
    }
    return out;
  }

  // Exact mirror of state.rs replay_from(initial_state, events, expected_first_seq).
  function replayFrom(initial, events, expectedFirstSeq) {
    let st = initial ? cloneState(initial) : initialState();
    const evs = Array.isArray(events) ? events : [];
    let expectedSeq = 0;
    for (let i = 0; i < evs.length; i++) {
      if (i === 0) {
        expectedSeq =
          expectedFirstSeq !== undefined && expectedFirstSeq !== null
            ? expectedFirstSeq
            : evs[0].seq;
      }
      if (evs[i].seq !== expectedSeq) {
        throw new StateError(
          'InvalidSequence',
          'invalid sequence: expected ' + expectedSeq + ', got ' + evs[i].seq
        );
      }
      st = applyEnvelope(st, evs[i]);
      expectedSeq += 1;
    }
    return st;
  }

  // Exact mirror of state.rs replay_from_best_effort (ignores per-event errors).
  function replayFromBestEffort(initial, events) {
    let st = initial ? cloneState(initial) : initialState();
    const evs = Array.isArray(events) ? events : [];
    for (let i = 0; i < evs.length; i++) {
      try {
        st = applyEnvelope(st, evs[i]);
      } catch (_err) {
        // best-effort: ignore failed event (state unchanged thanks to atomic clone)
      }
    }
    return st;
  }

  function initialState() {
    return { text: '', cursor: 0, selection: null };
  }

  function applyEnvelope(state, event) {
    if (!event || typeof event !== 'object') {
      throw new StateError('InvalidEnvelope', 'event must be an object');
    }
    if (event.kind !== payloadKind(event.payload)) {
      throw new StateError('PayloadKindMismatch', 'payload kind does not match event kind');
    }
    return applyToState(state, event.payload);
  }

  // Mirrors format.rs validate_log.
  function validateEventLog(log) {
    if (!log || typeof log !== 'object') {
      throw new StateError('InvalidEnvelope', 'log must be an object');
    }
    if (log.format !== LOG_FORMAT) {
      throw new StateError('UnsupportedFormat', 'unsupported log format: ' + String(log.format));
    }
    if (log.version !== LOG_VERSION) {
      throw new StateError('UnsupportedVersion', 'unsupported log version: ' + String(log.version));
    }
    validateEnvelopeList(Array.isArray(log.events) ? log.events : []);
    return true;
  }

  function validateEnvelopeList(events) {
    let expectedSeq = 0;
    let prevT = 0;
    for (let i = 0; i < events.length; i++) {
      const e = events[i];
      if (!e || typeof e !== 'object') {
        throw new StateError('InvalidEnvelope', 'invalid event envelope at index ' + i);
      }
      if (e.schema_version !== LOG_VERSION) {
        throw new StateError('InvalidEnvelope', 'event ' + e.seq + ' has unsupported schema_version');
      }
      if (typeof e.event_id !== 'string' || e.event_id.trim() === '') {
        throw new StateError('InvalidEnvelope', 'event ' + e.seq + ' has empty event_id');
      }
      if (!isUint(e.seq) || e.seq !== expectedSeq) {
        throw new StateError('InvalidSequence', 'invalid sequence: expected ' + expectedSeq + ', got ' + e.seq);
      }
      if (!isUint(e.t_ms) || e.t_ms < prevT) {
        throw new StateError('InvalidEnvelope', 'event ' + e.seq + ' has non-monotonic t_ms');
      }
      const pk = payloadKind(e.payload);
      if (e.kind !== pk || !KIND_SET[e.kind]) {
        throw new StateError('InvalidKind', 'event ' + e.seq + ' kind mismatch: ' + String(e.kind));
      }
      validatePayload(e.payload);
      prevT = e.t_ms;
      expectedSeq += 1;
    }
    return true;
  }

  function normalizeSnapshot(snap) {
    if (!snap || typeof snap !== 'object') {
      throw new StateError('InvalidSnapshot', 'snapshot must be an object');
    }
    const seq = Number(snap.seq);
    if (!Number.isInteger(seq) || seq < 0) {
      throw new StateError('InvalidSnapshot', 'snapshot seq must be a non-negative integer');
    }
    const selection =
      Array.isArray(snap.selection) && snap.selection.length === 2
        ? [Number(snap.selection[0]), Number(snap.selection[1])]
        : null;
    return {
      seq: seq,
      t_ms: snap.t_ms === undefined || snap.t_ms === null ? null : Number(snap.t_ms),
      text: typeof snap.text === 'string' ? snap.text : '',
      cursor: snap.cursor === undefined || snap.cursor === null ? null : Number(snap.cursor),
      selection: selection,
      event_ids: Array.isArray(snap.event_ids) ? snap.event_ids.slice() : null,
    };
  }

  function stateFromSnapshot(snap) {
    const s = normalizeSnapshot(snap);
    const st = {
      text: s.text,
      cursor: s.cursor === null ? s.text.length : s.cursor,
      selection: s.selection,
    };
    // Ensure snapshot cursor/selection are valid for snapshot text.
    validateUtf16Offset(st.text, st.cursor);
    if (st.selection) validateRange(st.text, st.selection[0], st.selection[1]);
    return st;
  }

  /**
   * Reconstruct state deterministically from an event list, optionally using
   * periodic snapshots to accelerate reaching the target.
   * Semantics of a snapshot at `seq`: it stores document state AFTER applying
   * event `seq` (i.e. after `seq + 1` events when events start at seq 0).
   * target:
   *   { count: N }  -> state after applying the first N events (0..=events.length)
   *   { tMs: T }    -> state after applying all events with t_ms <= T (sequence order)
   */
  function replayFromEvents(events, snapshots, target, opts) {
    const strict = !opts || opts.strict !== false;
    const evs = Array.isArray(events) ? events : [];
    const snaps = (Array.isArray(snapshots) ? snapshots : [])
      .map(normalizeSnapshot)
      .sort((a, b) => a.seq - b.seq);

    let targetCount;
    let byTime = false;
    let targetT = 0;
    if (target && typeof target.tMs === 'number') {
      byTime = true;
      targetT = Math.max(0, target.tMs);
      targetCount = 0;
      while (targetCount < evs.length && evs[targetCount].t_ms <= targetT) {
        targetCount += 1;
      }
    } else {
      targetCount = target && typeof target.count === 'number' ? Math.floor(target.count) : evs.length;
      if (targetCount < 0) targetCount = 0;
      if (targetCount > evs.length) targetCount = evs.length;
    }

    let st = initialState();
    let startIdx = 0;

    // Nearest preceding snapshot applicable to the target position (§14).
    // Snapshot at seq S includes events with seq <= S, so it is valid only when
    // S < evs[targetCount - 1].seq's successor, i.e. all events in the snapshot are
    // within the first `targetCount` events. For time seeks we also require snapshot t_ms <= targetT.
    let best = null;
    for (let i = 0; i < snaps.length; i++) {
      const sn = snaps[i];
      if (sn.seq >= evs.length) continue;
      if (byTime && (sn.t_ms === null || sn.t_ms > targetT)) continue;
      // Snapshot must not extend past targetCount events: event indices 0..sn.seq
      // are included, so require sn.seq < targetCount (handles seq 0-based contiguous logs).
      if (sn.seq >= targetCount) continue;
      best = sn;
    }

    if (best) {
      st = stateFromSnapshot(best);
      // Find first event index strictly after snapshot seq.
      startIdx = 0;
      while (startIdx < evs.length && evs[startIdx].seq <= best.seq) startIdx += 1;
    }

    for (let i = startIdx; i < targetCount; i++) {
      const ev = evs[i];
      try {
        const next = applyEnvelope(st, ev);
        st = next;
      } catch (err) {
        if (strict) throw err;
        // best-effort mode: skip invalid event (matches replay_best_effort)
      }
    }
    return st;
  }

  class ReplayEngine {
    constructor(options) {
      const opts = options || {};
      this.events = [];
      this.snapshots = [];
      this.positionMs = 0;
      this.speed = 1;
      this.playing = false;
      this.stopAtMsValue = null;
      this.followLive = opts.mode === 'live';
      this.state = initialState();
      this._cursorIndex = 0; // number of leading events currently applied in `this.state`
      if (opts.snapshots) this.setSnapshots(opts.snapshots);
      if (opts.events) this.loadEvents(opts.events, opts.strict !== false);
      if (typeof opts.speed === 'number' && opts.speed > 0) this.setSpeed(opts.speed);
      if (this.followLive) this.setLiveEdge();
    }

    loadEvents(events, strict) {
      const arr = Array.isArray(events) ? events.slice() : [];
      if (strict !== false) validateEnvelopeList(arr);
      this.events = arr.slice().sort((a, b) => a.seq - b.seq);
      if (strict !== false) validateEnvelopeList(this.events);
      this.seekToMs(0);
      return this;
    }

    setSnapshots(snapshots) {
      this.snapshots = (Array.isArray(snapshots) ? snapshots : [])
        .map(normalizeSnapshot)
        .sort((a, b) => a.seq - b.seq);
      // Re-resolve current position in case snapshot accelerates future seeks.
      this.seekToMs(this.positionMs);
      return this;
    }

    durationMs() {
      if (this.events.length === 0) return 0;
      return this.events[this.events.length - 1].t_ms;
    }

    lastSeq() {
      return this.events.length === 0 ? -1 : this.events[this.events.length - 1].seq;
    }

    // Append one live event received over WebSocket. Duplicate deliveries of an
    // already ingested seq (or event_id) are ignored idempotently. Out-of-order
    // gaps throw InvalidSequence so the caller can catch up via REST.
    ingestLive(event) {
      if (!event || typeof event !== 'object') {
        throw new StateError('InvalidEnvelope', 'event must be an object');
      }
      if (!isUint(event.seq)) {
        throw new StateError('InvalidSequence', 'event seq must be a non-negative integer');
      }
      if (event.seq < this.events.length) {
        const existing = this.events[event.seq];
        if (existing && (existing.event_id === event.event_id || event.seq < this._cursorIndex)) {
          return false;
        }
        return false;
      }
      if (this.events.length > 0 && event.seq !== this.lastSeq() + 1) {
        throw new StateError(
          'InvalidSequence',
          'invalid sequence: expected ' + (this.lastSeq() + 1) + ', got ' + event.seq
        );
      }
      if (this.events.length === 0 && event.seq !== 0) {
        throw new StateError('InvalidSequence', 'expected first seq 0, got ' + event.seq);
      }
      if (event.schema_version !== undefined && event.schema_version !== LOG_VERSION) {
        throw new StateError('InvalidEnvelope', 'unsupported event schema_version');
      }
      // Validate by applying to current state (if we are at live edge) or clone.
      const candidate =
        this._cursorIndex === this.events.length
          ? applyEnvelope(this.state, event)
          : applyEnvelope(replayFromEvents(this.events, this.snapshots, { count: this.events.length }), event);
      this.events.push(event);
      this.state = candidate;
      this._cursorIndex = this.events.length;
      // Follow live edge only while playing in live mode (position advances to event time).
      if (this.playing) this.positionMs = event.t_ms;
      return true;
    }

    play() {
      if (this.events.length === 0) {
        this.playing = true;
        return;
      }
      const dur = this.durationMs();
      if (this.positionMs >= dur && this._cursorIndex >= this.events.length) {
        this.seekToMs(0);
      }
      this.playing = true;
    }

    resume() {
      this.playing = true;
    }

    pause() {
      this.playing = false;
    }

    stop() {
      this.playing = false;
      this.stopAtMsValue = null;
    }

    setSpeed(speed) {
      if (typeof speed !== 'number' || !isFinite(speed) || speed <= 0) {
        throw new Error('Playback speed must be a positive finite number');
      }
      this.speed = Math.min(64, Math.max(0.1, speed));
      return this.speed;
    }

    cycleSpeed(steps) {
      const presets = Array.isArray(steps) && steps.length ? steps : [1, 2, 4, 8, 0.5];
      let bestIdx = 0;
      let bestDiff = Infinity;
      for (let i = 0; i < presets.length; i++) {
        const d = Math.abs(presets[i] - this.speed);
        if (d < bestDiff) {
          bestDiff = d;
          bestIdx = i;
        }
      }
      const next = presets[(bestIdx + 1) % presets.length];
      return this.setSpeed(next);
    }

    // Advance playback clock by real elapsed milliseconds. Preserves relative
    // event intervals by scaling elapsed time with `speed` (§16).
    tick(realDeltaMs) {
      if (!this.playing) return this.getSnapshot();
      const delta =
        typeof realDeltaMs === 'number' && isFinite(realDeltaMs) && realDeltaMs > 0 ? realDeltaMs : 0;
      let nextPos = this.positionMs + delta * this.speed;
      let reachedStop = false;
      if (this.stopAtMsValue !== null && nextPos >= this.stopAtMsValue) {
        nextPos = this.stopAtMsValue;
        reachedStop = true;
      }
      // Advance incrementally in seq order for all events with t_ms <= nextPos.
      while (
        this._cursorIndex < this.events.length &&
        this.events[this._cursorIndex].t_ms <= nextPos
      ) {
        try {
          this.state = applyEnvelope(this.state, this.events[this._cursorIndex]);
        } catch (_err) {
          // Replay over validated authoritative logs never fails.
        }
        this._cursorIndex += 1;
      }
      if (reachedStop) {
        this.stopAtMsValue = null;
        this.playing = false;
        this.seekToMs(nextPos);
        return this.getSnapshot();
      }
      // Stop at end of currently loaded log when playhead catches up and we are
      // not following live edge (live mode keeps playing as new events arrive).
      const dur = this.durationMs();
      if (nextPos >= dur && this.events.length > 0 && this._cursorIndex >= this.events.length && !this.followLive) {
        this.positionMs = dur;
        this.playing = false;
        return this.getSnapshot();
      }
      this.positionMs = nextPos;
      return this.getSnapshot();
    }

    seekToMs(tMs) {
      const target = Math.max(0, Number(tMs) || 0);
      this.state = replayFromEvents(this.events, this.snapshots, { tMs: target });
      this._cursorIndex = 0;
      while (this._cursorIndex < this.events.length && this.events[this._cursorIndex].t_ms <= target) {
        this._cursorIndex += 1;
      }
      this.positionMs = target;
      return this.getSnapshot();
    }

    // Seek to an exact event count (e.g. last_seq+1 from a spectator's position).
    seekToEventCount(count) {
      const n = Math.max(0, Math.min(this.events.length, Math.floor(count)));
      this.state = replayFromEvents(this.events, this.snapshots, { count: n });
      this._cursorIndex = n;
      this.positionMs = n > 0 ? this.events[n - 1].t_ms : 0;
      return this.getSnapshot();
    }

    jumpToEvent(seq) {
      // Position immediately after applying event with `seq` (seq 0-based).
      const idx = Math.max(0, Math.min(this.events.length, Math.floor(seq) + 1));
      return this.seekToEventCount(idx);
    }

    stopAtMs(tMs) {
      this.stopAtMsValue = Math.max(0, Number(tMs) || 0);
      return this.stopAtMsValue;
    }

    clearStopAt() {
      this.stopAtMsValue = null;
    }

    setLiveEdge() {
      this.seekToMs(this.durationMs());
      return this.positionMs;
    }

    getSnapshot() {
      return {
        text: this.state.text,
        cursor: this.state.cursor,
        selection: this.state.selection ? [this.state.selection[0], this.state.selection[1]] : null,
        positionMs: this.positionMs,
        durationMs: this.durationMs(),
        playing: this.playing,
        speed: this.speed,
        appliedCount: this._cursorIndex,
        totalEvents: this.events.length,
        lastSeq: this.lastSeq(),
        stopAtMs: this.stopAtMsValue,
      };
    }
  }

  const api = {
    LOG_FORMAT: LOG_FORMAT,
    LOG_VERSION: LOG_VERSION,
    StateError: StateError,
    utf16Len: utf16Len,
    validateUtf16Offset: validateUtf16Offset,
    validateRange: validateRange,
    validatePayload: validatePayload,
    validateEventLog: validateEventLog,
    payloadKind: payloadKind,
    applyToState: applyToState,
    applyEnvelope: applyEnvelope,
    initialState: initialState,
    replayFrom: replayFrom,
    replayFromBestEffort: replayFromBestEffort,
    replayFromEvents: replayFromEvents,
    ReplayEngine: ReplayEngine,
  };

  root.TbpReplayEngine = api;
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = api;
  }
})(typeof globalThis !== 'undefined' ? globalThis : this);
