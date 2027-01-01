/*
 * The Blank Page — AuthorCore (pure, zero-dependency authoring core).
 *
 * Pure state/event/gauge/connection-health logic shared by the live authoring
 * screen (static/author.js) and tested without Node/npm via Rust boa_engine in
 * src/js_tests.rs against static/markdown.js, static/replay-engine.js and
 * src/events/state.rs.
 *
 * Canonical positions are UTF-16 code-unit offsets, never inside surrogate
 * pairs. Text mutations never use synthetic `text_replace`: typing replaces a
 * selection via selection_set + text_delete + text_insert (AUTHORING §5), and
 * paste uses `text_paste` (one paste event per paste gesture).
 *
 * Exposed as globalThis.TbpAuthorCore (classic script).
 */
(function (root) {
  'use strict';

  // Unicode White_Space — exact match with Rust char::is_whitespace and markdown.js.
  function isWsCodePoint(cp) {
    return (
      (cp >= 0x09 && cp <= 0x0d) ||
      cp === 0x20 ||
      cp === 0x85 ||
      cp === 0xa0 ||
      cp === 0x1680 ||
      (cp >= 0x2000 && cp <= 0x200a) ||
      cp === 0x2028 ||
      cp === 0x2029 ||
      cp === 0x202f ||
      cp === 0x205f ||
      cp === 0x3000
    );
  }

  // Matches TargetKind::Words / Rust str::split_whitespace on canonical text.
  function countSplitWords(text) {
    const s = String(text == null ? '' : text);
    let count = 0;
    let inToken = false;
    for (const ch of s) {
      if (isWsCodePoint(ch.codePointAt(0))) {
        inToken = false;
      } else if (!inToken) {
        inToken = true;
        count += 1;
      }
    }
    return count;
  }

  // Matches TargetKind::Characters / Rust chars().filter(!is_whitespace) on canonical text.
  function countNonWhitespaceCodePoints(text) {
    const s = String(text == null ? '' : text);
    let count = 0;
    for (const ch of s) {
      if (!isWsCodePoint(ch.codePointAt(0))) count += 1;
    }
    return count;
  }

  function isHighSurrogate(code) {
    return code >= 0xd800 && code <= 0xdbff;
  }

  function isLowSurrogate(code) {
    return code >= 0xdc00 && code <= 0xdfff;
  }

  // Snap an index into [0, s.length] and out of surrogate interiors (moves left).
  function snapBoundaryU16(s, idx) {
    const n = typeof idx === 'number' && isFinite(idx) ? Math.trunc(idx) : 0;
    if (n <= 0) return 0;
    if (n >= s.length) return s.length;
    if (isHighSurrogate(s.charCodeAt(n - 1)) && isLowSurrogate(s.charCodeAt(n))) {
      return n - 1;
    }
    return n;
  }

  // Next valid boundary strictly after pos (steps over a full code point).
  function nextBoundaryU16(s, pos) {
    let i = Math.min(s.length, Math.max(0, pos) + 1);
    if (i > 0 && i < s.length && isHighSurrogate(s.charCodeAt(i - 1)) && isLowSurrogate(s.charCodeAt(i))) {
      i += 1;
    }
    return i;
  }

  // Previous valid boundary strictly before pos (steps over a full code point).
  function prevBoundaryU16(s, pos) {
    let i = Math.max(0, Math.min(s.length, pos) - 1);
    if (i > 0 && i < s.length && isHighSurrogate(s.charCodeAt(i - 1)) && isLowSurrogate(s.charCodeAt(i))) {
      i -= 1;
    }
    return i;
  }

  function isUint(n) {
    return typeof n === 'number' && Number.isInteger(n) && n >= 0;
  }

  // Validate payload shape identically to format.rs validate_payload / validatePayload.
  function validatePayload(payload) {
    if (!payload || typeof payload !== 'object' || typeof payload.type !== 'string') {
      throw new Error('InvalidPayload: missing payload type');
    }
    switch (payload.type) {
      case 'text_insert':
        if (typeof payload.text !== 'string' || payload.text.length === 0) {
          throw new Error('InvalidPayload: text_insert text is empty');
        }
        if (!isUint(payload.pos)) throw new Error('InvalidPayload: text_insert pos');
        break;
      case 'text_delete':
        if (!isUint(payload.start) || !isUint(payload.end) || payload.start >= payload.end) {
          throw new Error('InvalidPayload: text_delete range');
        }
        break;
      case 'text_paste':
      case 'text_replace':
        if (!isUint(payload.start) || !isUint(payload.end) || payload.start > payload.end) {
          throw new Error('InvalidPayload: paste/replace range');
        }
        if (typeof payload.text !== 'string') throw new Error('InvalidPayload: text');
        if (payload.start === payload.end && payload.text.length === 0) {
          throw new Error('InvalidPayload: no-op paste/replace');
        }
        break;
      case 'history_undo':
      case 'history_redo': {
        const hs = payload.start !== undefined && payload.start !== null;
        const he = payload.end !== undefined && payload.end !== null;
        if (hs !== he) throw new Error('InvalidPayload: undo/redo partial range');
        if (hs) {
          if (!isUint(payload.start) || !isUint(payload.end) || payload.start > payload.end) {
            throw new Error('InvalidPayload: undo/redo range');
          }
        } else if (payload.text !== undefined && payload.text !== null && payload.text !== '') {
          throw new Error('InvalidPayload: undo/redo text without range');
        }
        if (payload.cursor !== undefined && payload.cursor !== null && !isUint(payload.cursor)) {
          throw new Error('InvalidPayload: undo/redo cursor');
        }
        break;
      }
      case 'cursor_move':
        if (!isUint(payload.pos)) throw new Error('InvalidPayload: cursor_move pos');
        break;
      case 'selection_set':
        if (!isUint(payload.anchor) || !isUint(payload.head)) {
          throw new Error('InvalidPayload: selection anchor/head');
        }
        break;
      case 'selection_clear':
      case 'editor_start':
      case 'editor_end':
        break;
      default:
        throw new Error('InvalidPayload: unknown type ' + payload.type);
    }
    return true;
  }

  function validateUtf16Offset(text, offset) {
    if (!isUint(offset) || offset > text.length) {
      throw new Error('OffsetOutOfBounds: ' + offset);
    }
    if (offset > 0 && offset < text.length) {
      if (isHighSurrogate(text.charCodeAt(offset - 1)) && isLowSurrogate(text.charCodeAt(offset))) {
        throw new Error('InvalidUtf16Boundary: ' + offset);
      }
    }
  }

  function validateRange(text, start, end) {
    if (!isUint(start) || !isUint(end) || start > end) {
      throw new Error('InvalidRange: [' + start + ', ' + end + ')');
    }
    validateUtf16Offset(text, start);
    validateUtf16Offset(text, end);
  }

  // Exact mirror of state.rs adjust_offset.
  function adjustOffset(offset, pos, removed, inserted) {
    const end = pos + removed;
    if (offset <= pos) return offset;
    if (offset < end) return pos + inserted;
    return offset - removed + inserted;
  }

  function cloneState(state) {
    return {
      text: String(state && state.text != null ? state.text : ''),
      cursor: state && typeof state.cursor === 'number' ? state.cursor : 0,
      selection:
        state && Array.isArray(state.selection) && state.selection.length === 2
          ? [state.selection[0], state.selection[1]]
          : null,
    };
  }

  // Pure mirror of state.rs DocumentState::apply (and replay-engine.js applyToState).
  function applyLocal(state, payload) {
    const out = cloneState(state);
    switch (payload.type) {
      case 'text_insert': {
        validateUtf16Offset(out.text, payload.pos);
        const ins = payload.text.length;
        out.text = out.text.slice(0, payload.pos) + payload.text + out.text.slice(payload.pos);
        out.cursor = adjustOffset(out.cursor, payload.pos, 0, ins);
        if (out.selection) {
          out.selection = [
            adjustOffset(out.selection[0], payload.pos, 0, ins),
            adjustOffset(out.selection[1], payload.pos, 0, ins),
          ];
        }
        break;
      }
      case 'text_delete': {
        validateRange(out.text, payload.start, payload.end);
        const removed = payload.end - payload.start;
        out.text = out.text.slice(0, payload.start) + out.text.slice(payload.end);
        out.cursor = adjustOffset(out.cursor, payload.start, removed, 0);
        if (out.selection) {
          out.selection = [
            adjustOffset(out.selection[0], payload.start, removed, 0),
            adjustOffset(out.selection[1], payload.start, removed, 0),
          ];
        }
        break;
      }
      case 'text_paste':
      case 'text_replace': {
        validateRange(out.text, payload.start, payload.end);
        const removed = payload.end - payload.start;
        const ins = payload.text.length;
        out.text = out.text.slice(0, payload.start) + payload.text + out.text.slice(payload.end);
        out.cursor = adjustOffset(out.cursor, payload.start, removed, ins);
        if (out.selection) {
          out.selection = [
            adjustOffset(out.selection[0], payload.start, removed, ins),
            adjustOffset(out.selection[1], payload.start, removed, ins),
          ];
        }
        break;
      }
      case 'cursor_move':
        validateUtf16Offset(out.text, payload.pos);
        out.cursor = payload.pos;
        break;
      case 'selection_set': {
        const s = Math.min(payload.anchor, payload.head);
        const e = Math.max(payload.anchor, payload.head);
        validateRange(out.text, s, e);
        out.cursor = payload.head;
        out.selection = s === e ? null : [s, e];
        break;
      }
      case 'selection_clear':
        out.selection = null;
        break;
      case 'history_undo':
      case 'history_redo': {
        const hs = payload.start !== undefined && payload.start !== null;
        if (hs) {
          const replacement = payload.text != null ? payload.text : '';
          validateRange(out.text, payload.start, payload.end);
          out.text =
            out.text.slice(0, payload.start) + replacement + out.text.slice(payload.end);
          const targetCursor =
            payload.cursor !== undefined && payload.cursor !== null
              ? payload.cursor
              : payload.start + replacement.length;
          validateUtf16Offset(out.text, targetCursor);
          out.cursor = targetCursor;
          out.selection = null;
        } else if (payload.cursor !== undefined && payload.cursor !== null) {
          validateUtf16Offset(out.text, payload.cursor);
          out.cursor = payload.cursor;
        }
        break;
      }
      case 'editor_start':
      case 'editor_end':
        break;
      default:
        throw new Error('InvalidPayload: unsupported apply type ' + payload.type);
    }
    return out;
  }

  // Apply a sequence of gesture payloads, validating each one first.
  function applyPayloads(state, payloads) {
    let st = cloneState(state);
    for (let i = 0; i < payloads.length; i++) {
      validatePayload(payloads[i]);
      st = applyLocal(st, payloads[i]);
    }
    return st;
  }

  function selectionBounds(state) {
    if (state.selection) {
      const a = Math.min(state.selection[0], state.selection[1]);
      const b = Math.max(state.selection[0], state.selection[1]);
      return { s0: a, s1: b };
    }
    return { s0: state.cursor, s1: state.cursor };
  }

  // Map canonical cursor/selection to rendered (plainText) offsets + direction.
  // Requires TbpMarkdown (loaded before author-core.js).
  function u16SelectionToRendered(model, cursor, selection) {
    const md = root.TbpMarkdown;
    if (!md) throw new Error('TbpMarkdown must be loaded before author-core selection mapping');
    if (Array.isArray(selection) && selection.length === 2) {
      const r0 = md.mapU16ToRendered(model, selection[0]);
      const r1 = md.mapU16ToRendered(model, selection[1]);
      const lo = snapBoundaryU16(model.plainText, Math.min(r0, r1));
      const hi = snapBoundaryU16(model.plainText, Math.max(r0, r1));
      if (lo === hi) return { start: lo, end: lo, direction: 'none' };
      return {
        start: lo,
        end: hi,
        direction: cursor <= Math.min(selection[0], selection[1]) ? 'backward' : 'forward',
      };
    }
    const r = snapBoundaryU16(
      model.plainText,
      md.mapU16ToRendered(model, typeof cursor === 'number' ? cursor : 0)
    );
    return { start: r, end: r, direction: 'none' };
  }

  // Map textarea selection (selectionStart, selectionEnd, selectionDirection in
  // rendered plainText coordinates) to canonical UTF-16 anchor/head/cursor/selection.
  function renderedSelectionToU16(text, model, start, end, direction) {
    const md = root.TbpMarkdown;
    if (!md) throw new Error('TbpMarkdown must be loaded before author-core selection mapping');
    const plain = model.plainText;
    const rStart = snapBoundaryU16(plain, Math.max(0, Math.min(plain.length, Number(start) || 0)));
    const rEnd = snapBoundaryU16(plain, Math.max(0, Math.min(plain.length, Number(end) || 0)));
    const loR = Math.min(rStart, rEnd);
    const hiR = Math.max(rStart, rEnd);
    const u0 = snapBoundaryU16(text, md.mapRenderedToU16(model, loR));
    const u1 = snapBoundaryU16(text, md.mapRenderedToU16(model, hiR));
    const uStart = Math.min(u0, u1);
    const uEnd = Math.max(u0, u1);
    let anchor;
    let head;
    if (uStart === uEnd) {
      anchor = uStart;
      head = uStart;
    } else if (direction === 'backward') {
      anchor = uEnd;
      head = uStart;
    } else {
      anchor = uStart;
      head = uEnd;
    }
    return {
      anchor: anchor,
      head: head,
      cursor: head,
      selection: uStart < uEnd ? [uStart, uEnd] : null,
    };
  }

  function sameSelection(a, b) {
    if (a === null || b === null || a === undefined || b === undefined) return a === b || (!a && !b);
    return a[0] === b[0] && a[1] === b[1];
  }

  // Emit a final cursor/selection alignment payload when current simulated state
  // differs from the desired collapsed cursor (clears any degenerate selection).
  function pushFinishAt(st, events, pos, clearSelection) {
    const text = st.text;
    const target = snapBoundaryU16(text, Math.max(0, Math.min(text.length, pos)));
    if (clearSelection) {
      if (st.selection !== null) {
        pushValidated(st, events, { type: 'selection_set', anchor: target, head: target });
      } else if (st.cursor !== target) {
        pushValidated(st, events, { type: 'cursor_move', pos: target });
      }
    } else if (st.cursor !== target) {
      pushValidated(st, events, { type: 'cursor_move', pos: target });
    }
  }

  function pushValidated(st, events, payload) {
    validatePayload(payload);
    const next = applyLocal(st, payload);
    events.push(payload);
    st.text = next.text;
    st.cursor = next.cursor;
    st.selection = next.selection;
  }

  // Selection/cursor delta from current state to canonical (anchor, head).
  function pushSelectionTarget(st, events, anchorRaw, headRaw) {
    const len = st.text.length;
    const anchor = snapBoundaryU16(st.text, Math.max(0, Math.min(len, anchorRaw)));
    const head = snapBoundaryU16(st.text, Math.max(0, Math.min(len, headRaw)));
    const targetSel =
      anchor === head ? null : [Math.min(anchor, head), Math.max(anchor, head)];
    if (st.cursor === head && sameSelection(st.selection, targetSel)) {
      return;
    }
    if (targetSel === null && st.selection === null) {
      pushValidated(st, events, { type: 'cursor_move', pos: head });
    } else {
      pushValidated(st, events, { type: 'selection_set', anchor: anchor, head: head });
    }
  }

  // Compute canonical UTF-16 gesture payloads for an author action, without mutating prevState.
  // Supported action types:
  //   { type: 'type', text }                       — typed text (one text_insert per code point)
  //   { type: 'paste', text }                      — one text_paste per paste gesture
  //   { type: 'delete', direction?, start?, end? } — Backspace/Delete (code-point aware)
  //   { type: 'cut' }                              — delete current selection (cut)
  //   { type: 'selection', anchor, head }          — canonical cursor/selection update
  function computeGesture(prevState, action) {
    const initial = cloneState(prevState);
    const st = cloneState(prevState);
    const events = [];
    if (!action || typeof action.type !== 'string') return { events: events, state: st };

    if (action.type === 'type') {
      const text = typeof action.text === 'string' ? action.text : '';
      if (text.length === 0) return { events: events, state: st };
      const chars = Array.from(text);
      const bounds = selectionBounds(st);
      const s0 = snapBoundaryU16(st.text, bounds.s0);
      const s1 = snapBoundaryU16(st.text, bounds.s1);
      if (s0 < s1) {
        // §5: selection event, then deletion effect, then insertion of the typed character(s).
        // Always emit explicit selection_set so replay shows the selection being acted on.
        pushValidated(st, events, { type: 'selection_set', anchor: s0, head: s1 });
        pushValidated(st, events, { type: 'text_delete', start: s0, end: s1 });
      }
      let pos = s0;
      for (let i = 0; i < chars.length; i++) {
        pushValidated(st, events, { type: 'text_insert', pos: pos, text: chars[i] });
        pos += chars[i].length;
      }
      pushFinishAt(st, events, pos, true);
    } else if (action.type === 'paste') {
      const text = typeof action.text === 'string' ? action.text : '';
      if (text.length === 0) return { events: events, state: st };
      const bounds = selectionBounds(st);
      const s0 = snapBoundaryU16(st.text, bounds.s0);
      const s1 = snapBoundaryU16(st.text, bounds.s1);
      if (s0 < s1) {
        pushValidated(st, events, { type: 'selection_set', anchor: s0, head: s1 });
        pushValidated(st, events, { type: 'text_paste', start: s0, end: s1, text: text });
      } else {
        pushValidated(st, events, { type: 'text_paste', start: s0, end: s0, text: text });
      }
      pushFinishAt(st, events, s0 + text.length, true);
    } else if (action.type === 'delete') {
      let delStart = 0;
      let delEnd = 0;
      if (typeof action.start === 'number' && typeof action.end === 'number') {
        const len = st.text.length;
        delStart = snapBoundaryU16(st.text, Math.max(0, Math.min(len, action.start)));
        delEnd = snapBoundaryU16(st.text, Math.max(0, Math.min(len, action.end)));
        const tmp = Math.min(delStart, delEnd);
        delEnd = Math.max(delStart, delEnd);
        delStart = tmp;
        if (delStart >= delEnd) return { events: events, state: st };
      } else {
        const bounds = selectionBounds(st);
        if (bounds.s0 < bounds.s1) {
          delStart = bounds.s0;
          delEnd = bounds.s1;
        } else {
          const c = bounds.s0;
          if (action.direction === 'forward') {
            if (c >= st.text.length) return { events: events, state: st };
            delStart = snapBoundaryU16(st.text, c);
            delEnd = nextBoundaryU16(st.text, delStart);
          } else {
            if (c <= 0) return { events: events, state: st };
            delEnd = snapBoundaryU16(st.text, c);
            delStart = prevBoundaryU16(st.text, delEnd);
          }
        }
      }
      if (delStart >= delEnd) return { events: events, state: st };
      pushValidated(st, events, { type: 'text_delete', start: delStart, end: delEnd });
      pushFinishAt(st, events, delStart, true);
    } else if (action.type === 'cut') {
      const bounds = selectionBounds(st);
      if (bounds.s0 < bounds.s1) {
        const s0 = snapBoundaryU16(st.text, bounds.s0);
        const s1 = snapBoundaryU16(st.text, bounds.s1);
        pushValidated(st, events, { type: 'text_delete', start: s0, end: s1 });
        pushFinishAt(st, events, s0, true);
      }
    } else if (action.type === 'selection') {
      const anchor =
        typeof action.anchor === 'number' ? action.anchor : Number(action.anchor) || 0;
      const head = typeof action.head === 'number' ? action.head : Number(action.head) || 0;
      pushSelectionTarget(st, events, anchor, head);
    }

    // Sanity guard: emitted sequence must reproduce `st` from `initial`.
    const verified = applyPayloads(initial, events);
    if (verified.text !== st.text || verified.cursor !== st.cursor || !sameSelection(verified.selection, st.selection)) {
      throw new Error('author-core internal invariant violated: emitted events do not reproduce state');
    }
    return { events: events, state: st };
  }

  function computeGestureEvents(prevState, action) {
    return computeGesture(prevState, action).events;
  }

  function isBoundaryIn(s, idx) {
    if (idx <= 0 || idx >= s.length) return true;
    return !(isHighSurrogate(s.charCodeAt(idx - 1)) && isLowSurrogate(s.charCodeAt(idx)));
  }

  // Minimal text diff between two strings returning canonical replacement range
  // { start, end (in oldText), text (replacement) } with surrogate-safe bounds.
  // Guaranteed: oldText.slice(0, start) + text + oldText.slice(end) === newText.
  function minimalTextChange(oldText, newText) {
    const oldLen = oldText.length;
    const newLen = newText.length;
    const maxPrefix = Math.min(oldLen, newLen);
    let prefix = 0;
    while (prefix < maxPrefix && oldText.charCodeAt(prefix) === newText.charCodeAt(prefix)) {
      prefix += 1;
    }
    // Prefix characters are identical in both strings, so snapping left by one
    // code unit lands on a valid boundary in both.
    prefix = snapBoundaryU16(oldText, prefix);
    let suffix = 0;
    const maxSuffix = Math.min(oldLen, newLen) - prefix;
    while (
      suffix < maxSuffix &&
      oldText.charCodeAt(oldLen - 1 - suffix) === newText.charCodeAt(newLen - 1 - suffix)
    ) {
      suffix += 1;
    }
    // If the common suffix starts mid-surrogate-pair (two different emojis can
    // share a low surrogate), shrink the suffix until both slice ends sit on
    // code-point boundaries in their respective strings.
    let guard = 0;
    while (
      guard < 4 &&
      (!isBoundaryIn(oldText, oldLen - suffix) || !isBoundaryIn(newText, newLen - suffix)) &&
      suffix > 0
    ) {
      suffix -= 1;
      guard += 1;
    }
    const oldEnd = Math.max(prefix, oldLen - suffix);
    const newEnd = Math.max(prefix, newLen - suffix);
    return {
      start: prefix,
      end: oldEnd,
      text: newText.slice(prefix, newEnd),
    };
  }

  // Fallback for native textarea mutations that bypassed cancelable beforeinput
  // (mobile IME commit, spellcheck replacement, autocorrect). Computes canonical
  // events transforming prevState to match newRenderedText and selection.
  function computeInputDiff(prevState, newRenderedText, newSelStart, newSelEnd, opts) {
    const md = root.TbpMarkdown;
    if (!md) throw new Error('TbpMarkdown must be loaded for computeInputDiff');
    const model = md.parseModel(prevState.text);
    const oldPlain = model.plainText;
    const newPlain = String(newRenderedText == null ? '' : newRenderedText);
    const events = [];
    const st = cloneState(prevState);

    if (oldPlain !== newPlain) {
      const change = minimalTextChange(oldPlain, newPlain);
      const cStart = snapBoundaryU16(
        st.text,
        md.mapRenderedToU16(model, change.start)
      );
      const cEnd = snapBoundaryU16(st.text, md.mapRenderedToU16(model, change.end));
      const cs = Math.min(cStart, cEnd);
      const ce = Math.max(cStart, cEnd);
      const inserted = change.text;
      if (cs < ce && inserted.length === 0) {
        pushValidated(st, events, { type: 'text_delete', start: cs, end: ce });
        pushFinishAt(st, events, cs, true);
      } else if (inserted.length > 0) {
        const cpCount = Array.from(inserted).length;
        if (cs === ce) {
          if (cpCount === 1) {
            pushValidated(st, events, { type: 'text_insert', pos: cs, text: inserted });
          } else {
            pushValidated(st, events, { type: 'text_paste', start: cs, end: cs, text: inserted });
          }
        } else if (cpCount === 1) {
          pushValidated(st, events, { type: 'selection_set', anchor: cs, head: ce });
          pushValidated(st, events, { type: 'text_delete', start: cs, end: ce });
          pushValidated(st, events, { type: 'text_insert', pos: cs, text: inserted });
        } else {
          pushValidated(st, events, { type: 'selection_set', anchor: cs, head: ce });
          pushValidated(st, events, { type: 'text_paste', start: cs, end: ce, text: inserted });
        }
        pushFinishAt(st, events, cs + inserted.length, true);
      }
    }

    // Align cursor/selection with the textarea's post-input selection.
    const nextModel = md.parseModel(st.text);
    const selU = renderedSelectionToU16(
      st.text,
      nextModel,
      newSelStart,
      newSelEnd,
      (opts && opts.direction) || 'forward'
    );
    pushSelectionTarget(st, events, selU.anchor, selU.head);

    // Drop trailing no-op checks and verify consistency.
    const verified = applyPayloads(prevState, events);
    if (
      verified.text !== st.text ||
      verified.cursor !== st.cursor ||
      !sameSelection(verified.selection, st.selection)
    ) {
      throw new Error('computeInputDiff invariant violated');
    }
    return events;
  }

  // Explicit undo/redo stack producing `history_undo` / `history_redo` payloads
  // with {start, end, text, cursor} effects (AUTHORING §9).
  function UndoStack(limit) {
    this.limit = typeof limit === 'number' && limit > 0 ? Math.floor(limit) : 1000;
    this.undoStack = [];
    this.redoStack = [];
  }

  UndoStack.prototype.clear = function () {
    this.undoStack = [];
    this.redoStack = [];
  };

  // Record a completed gesture's state transition. Pure cursor/selection changes
  // are not pushed and do not clear the redo stack; text changes clear redoStack.
  UndoStack.prototype.record = function (beforeState, afterState) {
    const beforeText = beforeState.text || '';
    const afterText = afterState.text || '';
    if (beforeText === afterText) return false;
    const change = minimalTextChange(beforeText, afterText);
    const deletedText = beforeText.slice(change.start, change.end);
    const insertedText = afterText.slice(change.start, change.start + change.text.length);
    // Use exact slices computed from the diff boundaries for lossless redo.
    const insText = change.text;
    const entry = {
      start: change.start,
      deletedText: deletedText,
      insertedText: insText,
      beforeCursor: beforeState.cursor,
      afterCursor: afterState.cursor,
    };
    this.undoStack.push(entry);
    if (this.undoStack.length > this.limit) this.undoStack.shift();
    this.redoStack = [];
    return true;
  };

  function safeUndoRange(text, start, removedLen) {
    const len = text.length;
    const s = snapBoundaryU16(text, Math.max(0, Math.min(len, start)));
    let e = snapBoundaryU16(text, Math.max(s, Math.min(len, s + removedLen)));
    if (e < s) e = s;
    return [s, e];
  }

  UndoStack.prototype.undo = function (currentState) {
    if (this.undoStack.length === 0) return null;
    const u = this.undoStack.pop();
    const cur = cloneState(currentState);
    const range = safeUndoRange(cur.text, u.start, u.insertedText.length);
    const afterText =
      cur.text.slice(0, range[0]) + u.deletedText + cur.text.slice(range[1]);
    const cursor = snapBoundaryU16(
      afterText,
      Math.max(0, Math.min(afterText.length, u.beforeCursor))
    );
    const payload = {
      type: 'history_undo',
      start: range[0],
      end: range[1],
      text: u.deletedText,
      cursor: cursor,
    };
    this.redoStack.push(u);
    validatePayload(payload);
    return { payload: payload, state: applyLocal(cur, payload) };
  };

  UndoStack.prototype.redo = function (currentState) {
    if (this.redoStack.length === 0) return null;
    const u = this.redoStack.pop();
    const cur = cloneState(currentState);
    const range = safeUndoRange(cur.text, u.start, u.deletedText.length);
    const afterText =
      cur.text.slice(0, range[0]) + u.insertedText + cur.text.slice(range[1]);
    const cursor = snapBoundaryU16(
      afterText,
      Math.max(0, Math.min(afterText.length, u.afterCursor))
    );
    const payload = {
      type: 'history_redo',
      start: range[0],
      end: range[1],
      text: u.insertedText,
      cursor: cursor,
    };
    this.undoStack.push(u);
    validatePayload(payload);
    return { payload: payload, state: applyLocal(cur, payload) };
  };

  function mixChannel(a, b, t) {
    return Math.round(a + (b - a) * t);
  }

  function mixHex(hexA, hexB, t) {
    const f = Math.max(0, Math.min(1, t));
    const a = parseInt(hexA.slice(1), 16);
    const b = parseInt(hexB.slice(1), 16);
    const r = mixChannel((a >> 16) & 255, (b >> 16) & 255, f);
    const g = mixChannel((a >> 8) & 255, (b >> 8) & 255, f);
    const bl = mixChannel(a & 255, b & 255, f);
    function h2(v) {
      const s = v.toString(16);
      return s.length === 1 ? '0' + s : s;
    }
    return '#' + h2(r) + h2(g) + h2(bl);
  }

  function formatClock(ms) {
    const totalSec = Math.max(0, Math.floor(ms / 1000));
    const h = Math.floor(totalSec / 3600);
    const m = Math.floor((totalSec % 3600) / 60);
    const s = totalSec % 60;
    function p2(n) {
      return n < 10 ? '0' + n : String(n);
    }
    return h > 0 ? h + ':' + p2(m) + ':' + p2(s) : p2(m) + ':' + p2(s);
  }

  // Writing-target gauge (v1 §11):
  // - green when ahead of (or on) theoretical linear progress
  // - orange when behind by <= 2% of the FINAL target
  // - red when behind by > 2% of the FINAL target, red intensity strictly
  //   increasing with deficit size (2% measured against finalTarget, never
  //   against the theoretical progress at the current instant).
  function targetGaugeState(opts) {
    const o = opts || {};
    const kind = o.kind || o.targetKind || 'words';
    const text = String(o.text == null ? '' : o.text);
    const targetValue = Math.max(0, Number(o.targetValue != null ? o.targetValue : o.target) || 0);
    const elapsedMs = Math.max(0, Number(o.elapsedMs) || 0);
    const durationMs = Number(
      o.plannedDurationMs != null ? o.plannedDurationMs : o.durationMs != null ? o.durationMs : 0
    );
    const achieved =
      typeof o.achieved === 'number'
        ? o.achieved
        : kind === 'words'
        ? countSplitWords(text)
        : countNonWhitespaceCodePoints(text);

    if (targetValue <= 0) {
      return {
        enabled: false,
        achieved: achieved,
        target: targetValue,
        expected: 0,
        deficit: 0,
        ratio: 0,
        expectedRatio: 0,
        progress: 0,
        level: 'none',
        intensity: 0,
        color: '#9ca3af',
        label: String(achieved) + ' ' + (kind === 'words' ? 'words' : 'characters'),
      };
    }

    const expected =
      durationMs > 0 ? targetValue * Math.max(0, Math.min(1, elapsedMs / durationMs)) : 0;
    const deficit = expected - achieved;
    const threshold = 0.02 * targetValue;
    const ratio = achieved / targetValue;
    const expectedRatio = expected / targetValue;
    const progress = Math.max(0, Math.min(1, ratio));
    const pct = Math.round(ratio * 100);

    let level;
    let intensity;
    let color;
    if (deficit <= 0) {
      level = 'green';
      intensity = 0.35 + 0.65 * (1 - Math.exp(-3 * Math.max(0, ratio)));
      color = mixHex('#6ee7b7', '#047857', intensity);
    } else if (deficit <= threshold) {
      level = 'orange';
      const subFrac = threshold > 0 ? deficit / threshold : 0;
      intensity = 0.4 + 0.35 * subFrac;
      color = mixHex('#fb923c', '#ea580c', subFrac);
    } else {
      level = 'red';
      const overFrac = (deficit - threshold) / targetValue;
      intensity = 0.3 + 0.7 * (1 - Math.exp(-6 * overFrac));
      color = mixHex('#fca5a5', '#b91c1c', intensity);
    }

    return {
      enabled: true,
      achieved: achieved,
      target: targetValue,
      expected: expected,
      deficit: deficit,
      ratio: ratio,
      expectedRatio: expectedRatio,
      progress: progress,
      level: level,
      intensity: intensity,
      color: color,
      label:
        achieved +
        ' / ' +
        targetValue +
        ' ' +
        (kind === 'words' ? 'words' : 'chars') +
        ' (' +
        pct +
        '%)',
    };
  }

  // Time gauge (v1 §11): normal progress until scheduled end; after scheduled
  // end with mandatory ending disabled (`!endAtScheduledTime`), turns red with
  // intensity strictly increasing with lateness/overrun.
  function timeGaugeState(opts) {
    const o = opts || {};
    let elapsedMs = 0;
    if (typeof o.elapsedMs === 'number') {
      elapsedMs = Math.max(0, o.elapsedMs);
    } else if (typeof o.startedAtMs === 'number') {
      const nowMs = typeof o.nowMs === 'number' ? o.nowMs : Date.now();
      elapsedMs = Math.max(0, nowMs - o.startedAtMs);
    }
    const durationRaw =
      o.plannedDurationMs != null
        ? o.plannedDurationMs
        : o.durationMs != null
        ? o.durationMs
        : null;
    const plannedDurationMs = durationRaw != null ? Number(durationRaw) : null;
    const mandatory = !!(o.endAtScheduledTime || o.mandatory);

    if (plannedDurationMs === null || !isFinite(plannedDurationMs) || plannedDurationMs <= 0) {
      return {
        enabled: false,
        progress: 0,
        overrunMs: 0,
        elapsedMs: elapsedMs,
        plannedDurationMs: plannedDurationMs,
        level: 'none',
        intensity: 0,
        color: '#6b7280',
        label: formatClock(elapsedMs),
      };
    }

    const progress = Math.max(0, Math.min(1, elapsedMs / plannedDurationMs));
    if (elapsedMs <= plannedDurationMs) {
      const intensity = 0.3 + 0.4 * progress;
      return {
        enabled: true,
        progress: progress,
        overrunMs: 0,
        elapsedMs: elapsedMs,
        plannedDurationMs: plannedDurationMs,
        level: 'normal',
        intensity: intensity,
        color: mixHex('#818cf8', '#4338ca', progress),
        label: formatClock(elapsedMs) + ' / ' + formatClock(plannedDurationMs),
      };
    }

    const overrunMs = elapsedMs - plannedDurationMs;
    if (!mandatory) {
      // Ending is not mandatory: author may continue, gauge turns red with
      // intensity strictly increasing with elapsed overrun (v1 §10, §11).
      const intensity = 0.25 + 0.75 * (1 - Math.exp(-overrunMs / 300000));
      return {
        enabled: true,
        progress: 1,
        overrunMs: overrunMs,
        elapsedMs: elapsedMs,
        plannedDurationMs: plannedDurationMs,
        level: 'red',
        intensity: intensity,
        color: mixHex('#fca5a5', '#7f1d1d', intensity),
        label: '+' + formatClock(overrunMs) + ' late',
      };
    }
    // Mandatory ending is server-enforced at planned end: stay neutral while the
    // end request / broadcast lands (never an encouraging overrun gauge).
    return {
      enabled: true,
      progress: 1,
      overrunMs: overrunMs,
      elapsedMs: elapsedMs,
      plannedDurationMs: plannedDurationMs,
      level: 'ending',
      intensity: 0.5,
      color: '#4338ca',
      label: formatClock(plannedDurationMs) + ' · ending…',
    };
  }

  // Connection/ack latency health tracker (v1 §12, AUTHORING §7):
  // - degraded after `degradedSamples` (default 3) consecutive acks slower than
  //   `degradedRttMs` (default 500ms) or failures;
  // - auto-clears after sustained healthy acks (`< healthyRttMs`, default 200ms)
  //   for `recoveryMs` (default 10 000ms), avoiding flicker.
  function DegradedTracker(opts) {
    const o = opts || {};
    this.degradedRttMs = o.degradedRttMs != null ? o.degradedRttMs : 500;
    this.healthyRttMs = o.healthyRttMs != null ? o.healthyRttMs : 200;
    this.degradedSamples = o.degradedSamples != null ? o.degradedSamples : 3;
    this.degradedWindowMs = o.degradedWindowMs != null ? o.degradedWindowMs : 3000;
    this.recoveryMs = o.recoveryMs != null ? o.recoveryMs : 10000;
    this.degraded = false;
    this.consecutiveSlow = 0;
    this.badSinceMs = null;
    this.goodSinceMs = null;
    this.lastRttMs = null;
  }

  DegradedTracker.prototype.recordAck = function (rttMs, nowMs) {
    const now = typeof nowMs === 'number' ? nowMs : Date.now();
    this.lastRttMs = rttMs;
    if (rttMs > this.degradedRttMs) {
      this.consecutiveSlow += 1;
      if (this.badSinceMs === null) this.badSinceMs = now;
      this.goodSinceMs = null;
      if (
        this.consecutiveSlow >= this.degradedSamples ||
        (this.consecutiveSlow >= 2 && now - this.badSinceMs >= this.degradedWindowMs)
      ) {
        this.degraded = true;
      }
    } else if (rttMs < this.healthyRttMs) {
      this.consecutiveSlow = 0;
      this.badSinceMs = null;
      if (this.degraded) {
        if (this.goodSinceMs === null) this.goodSinceMs = now;
        if (now - this.goodSinceMs >= this.recoveryMs) {
          this.degraded = false;
          this.goodSinceMs = null;
        }
      } else {
        this.goodSinceMs = null;
      }
    } else {
      // Intermediate latency (between healthy and degraded): neither worsens nor
      // advances recovery (avoids flicker).
      this.goodSinceMs = null;
    }
    return this.degraded;
  };

  DegradedTracker.prototype.recordSuccess = function (rttMs, nowMs) {
    return this.recordAck(rttMs, nowMs);
  };

  DegradedTracker.prototype.recordFailure = function (nowMs) {
    return this.recordAck(this.degradedRttMs + 1, nowMs);
  };

  DegradedTracker.prototype.recordDisconnect = function () {
    this.degraded = true;
    this.consecutiveSlow = 0;
    this.goodSinceMs = null;
    return this.degraded;
  };

  DegradedTracker.prototype.onDisconnect = DegradedTracker.prototype.recordDisconnect;

  DegradedTracker.prototype.tick = function (nowMs) {
    const now = typeof nowMs === 'number' ? nowMs : Date.now();
    if (this.degraded && this.goodSinceMs !== null && now - this.goodSinceMs >= this.recoveryMs) {
      this.degraded = false;
      this.goodSinceMs = null;
    }
    return this.degraded;
  };

  const api = {
    isWsCodePoint: isWsCodePoint,
    countSplitWords: countSplitWords,
    countNonWhitespaceCodePoints: countNonWhitespaceCodePoints,
    snapBoundaryU16: snapBoundaryU16,
    nextBoundaryU16: nextBoundaryU16,
    prevBoundaryU16: prevBoundaryU16,
    validatePayload: validatePayload,
    applyLocal: applyLocal,
    applyPayloads: applyPayloads,
    u16SelectionToRendered: u16SelectionToRendered,
    renderedSelectionToU16: renderedSelectionToU16,
    computeGesture: computeGesture,
    computeGestureEvents: computeGestureEvents,
    computeInputDiff: computeInputDiff,
    minimalTextChange: minimalTextChange,
    UndoStack: UndoStack,
    targetGaugeState: targetGaugeState,
    timeGaugeState: timeGaugeState,
    formatClock: formatClock,
    DegradedTracker: DegradedTracker,
  };

  root.TbpAuthorCore = api;
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = api;
  }
})(typeof globalThis !== 'undefined' ? globalThis : this);
