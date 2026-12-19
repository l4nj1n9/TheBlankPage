export function utf16Len(str) {
  return str.length;
}

function validateOffset(str, offset) {
  if (offset < 0 || offset > str.length) throw new Error(`offset out of bounds: ${offset}/${str.length}`);
  // Reject offset inside surrogate pair
  if (offset > 0 && offset < str.length) {
    const code = str.charCodeAt(offset);
    const prev = str.charCodeAt(offset - 1);
    if (prev >= 0xD800 && prev <= 0xDBFF && code >= 0xDC00 && code <= 0xDFFF) {
      throw new Error(`offset splits surrogate pair: ${offset}`);
    }
  }
}

function adjustOffset(offset, pos, removed, inserted) {
  const end = pos + removed;
  if (offset <= pos) return offset;
  if (offset < end) return pos + inserted;
  return offset - removed + inserted;
}

export function applyEvent(state, event) {
  const p = event.payload || {};
  switch (event.kind) {
    case 'text_insert': {
      validateOffset(state.text, p.pos);
      state.text = state.text.slice(0, p.pos) + p.text + state.text.slice(p.pos);
      const ins = utf16Len(p.text);
      state.cursor = adjustOffset(state.cursor, p.pos, 0, ins);
      if (state.selection) {
        state.selection = {
          start: adjustOffset(state.selection.start, p.pos, 0, ins),
          end: adjustOffset(state.selection.end, p.pos, 0, ins),
        };
      }
      break;
    }
    case 'text_delete': {
      validateOffset(state.text, p.start);
      validateOffset(state.text, p.end);
      if (p.start > p.end) throw new Error('invalid range');
      state.text = state.text.slice(0, p.start) + state.text.slice(p.end);
      const removed = p.end - p.start;
      state.cursor = adjustOffset(state.cursor, p.start, removed, 0);
      if (state.selection) {
        state.selection = {
          start: adjustOffset(state.selection.start, p.start, removed, 0),
          end: adjustOffset(state.selection.end, p.start, removed, 0),
        };
      }
      break;
    }
    case 'text_replace':
    case 'text_paste': {
      validateOffset(state.text, p.start);
      validateOffset(state.text, p.end);
      if (p.start > p.end) throw new Error('invalid range');
      state.text = state.text.slice(0, p.start) + p.text + state.text.slice(p.end);
      const removed = p.end - p.start;
      const ins = utf16Len(p.text);
      state.cursor = adjustOffset(state.cursor, p.start, removed, ins);
      if (state.selection) {
        state.selection = {
          start: adjustOffset(state.selection.start, p.start, removed, ins),
          end: adjustOffset(state.selection.end, p.start, removed, ins),
        };
      }
      break;
    }
    case 'cursor_move': {
      validateOffset(state.text, p.pos);
      state.cursor = p.pos;
      break;
    }
    case 'selection_set': {
      validateOffset(state.text, p.start);
      validateOffset(state.text, p.end);
      if (p.start > p.end) throw new Error('invalid range');
      if (p.start === p.end) {
        state.cursor = p.start;
        state.selection = null;
      } else {
        state.cursor = p.end;
        state.selection = { start: p.start, end: p.end };
      }
      break;
    }
    case 'session_start':
    case 'session_end':
    case 'editor_start':
    case 'editor_end':
    case 'history_undo':
    case 'history_redo':
      break;
    default:
      // Unknown kinds ignored for forward-compat? No - better be strict for v1.
      throw new Error(`unknown event kind: ${event.kind}`);
  }
  return state;
}

export function emptyState() {
  return { text: '', cursor: 0, selection: null };
}

export function cloneState(s) {
  return { text: s.text, cursor: s.cursor, selection: s.selection ? { ...s.selection } : null };
}

export class ReplayEngine {
  constructor(events, snapshotInterval = 200, baseState = null, baseSeq = -1, options = {}) {
    this.events = events.slice().sort((a, b) => a.seq - b.seq);
    this.snapshotInterval = snapshotInterval;
    this.baseState = baseState ? cloneState(baseState) : emptyState();
    this.baseSeq = baseSeq;
    this.skipBadEvents = !!options.skipBadEvents;
    this.skippedEvents = [];
    this.snapshots = new Map();
    this.snapshots.set(-1, cloneState(this.baseState));
    this._buildSnapshots();
  }

  _apply(state, event) {
    try {
      applyEvent(state, event);
    } catch (err) {
      if (this.skipBadEvents) {
        this.skippedEvents.push({ seq: event?.seq, kind: event?.kind, message: err.message });
        return;
      }
      throw err;
    }
  }

  _buildSnapshots() {
    let state = cloneState(this.baseState);
    for (let i = 0; i < this.events.length; i++) {
      this._apply(state, this.events[i]);
      if ((i + 1) % this.snapshotInterval === 0) {
        this.snapshots.set(i, cloneState(state));
      }
    }
    this.finalIndex = this.events.length - 1;
    this.snapshots.set(this.finalIndex, cloneState(state));
  }

  stateAt(index) {
    if (index < 0) return cloneState(this.baseState || emptyState());
    const target = Math.min(index, this.events.length - 1);
    let start = -1;
    for (const key of this.snapshots.keys()) {
      if (key <= target && key > start) start = key;
    }
    let state = cloneState(this.snapshots.get(start));
    for (let i = start + 1; i <= target; i++) {
      this._apply(state, this.events[i]);
    }
    return state;
  }

  indexAtTime(tMs) {
    // last event with t_ms <= tMs
    let lo = 0;
    let hi = this.events.length - 1;
    let ans = -1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (this.events[mid].t_ms <= tMs) {
        ans = mid;
        lo = mid + 1;
      } else {
        hi = mid - 1;
      }
    }
    return ans;
  }

  get durationMs() {
    if (this.events.length === 0) return 0;
    return this.events[this.events.length - 1].t_ms;
  }
}
