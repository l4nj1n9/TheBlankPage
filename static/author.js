/*
 * The Blank Page — Live authoring screen controller (browser, classic script).
 *
 * Requires loaded beforehand:
 *   /static/markdown.js       (globalThis.TbpMarkdown)
 *   /static/replay-engine.js  (globalThis.TbpReplayEngine)
 *   /static/author-core.js    (globalThis.TbpAuthorCore)
 *
 * Architecture (v1 SPECIFICATION §§10–14, AUTHORING_AND_REPLAY §§3–12):
 * - Canonical state {text, cursor, selection} (UTF-16 offsets) is mutated ONLY
 *   through TbpReplayEngine.applyToState — an exact mirror of src/events/state.rs.
 * - Rendering uses TbpMarkdown.renderInto into #editor-display (progressive
 *   Markdown formatting, cursor and selection spans).
 * - A visually hidden <textarea> holds model.plainText and mirrors the rendered
 *   selection, so native keyboard navigation, selection and beforeinput offsets
 *   are exact rendered offsets without layout/font metrics issues.
 * - Cancelable beforeinput gestures are preventDefault()ed and translated to
 *   semantic event payloads (typing = one text_insert per code point, paste = one
 *   text_paste, selection = selection_set/cursor_move, undo/redo = history_undo /
 *   history_redo). Non-cancelable native edits (IME commit, spellcheck) are caught
 *   by the input fallback via computeInputDiff and the textarea is immediately
 *   re-synchronized to canonical plainText.
 * - Editing is enabled ONLY while connected, handshaken and resynchronized with
 *   the authoritative server log. No offline queue / offline editing.
 * - Events are optimistic locally, tracked in `inFlight` by `client_seq`, and only
 *   reported "All changes saved" once every one is acked by the server.
 */
(function () {
  'use strict';

  function byId(id) {
    return document.getElementById(id);
  }

  function ready(fn) {
    if (document.readyState === 'loading') {
      document.addEventListener('DOMContentLoaded', fn, { once: true });
    } else {
      fn();
    }
  }

  ready(function initAuthorScreen() {
    const editorEl = byId('editor');
    if (!editorEl || !window.TbpMarkdown || !window.TbpReplayEngine || !window.TbpAuthorCore) {
      return;
    }
    const md = window.TbpMarkdown;
    const engine = window.TbpReplayEngine;
    const core = window.TbpAuthorCore;

    const startScreen = byId('start-screen');
    const startButton = byId('start-button');
    const liveWorkspace = byId('live-workspace');
    const endButton = byId('end-button');
    const displayEl = byId('editor-display');
    const textarea = byId('editor-input');
    const editorWrap = byId('editor-wrap');

    const saveStatusEl = byId('save-status');
    const connectionStatusEl = byId('connection-status');
    const offlineBanner = byId('offline-banner');
    const degradedWarning = byId('degraded-warning');
    const syncBanner = byId('sync-banner');
    const liveNotice = byId('live-notice');

    const gaugeTargetEl = byId('gauge-target');
    const gaugeTargetFill = byId('gauge-target-fill');
    const gaugeTargetLabel = byId('gauge-target-label');
    const gaugeTimeEl = byId('gauge-time');
    const gaugeTimeFill = byId('gauge-time-fill');
    const gaugeTimeLabel = byId('gauge-time-label');
    const gaugeStatsEl = byId('gauge-stats');
    const statWordsEl = byId('stat-words');
    const statCharsEl = byId('stat-chars');
    const statConcurrentEl = byId('stat-concurrent');
    const statUniqueEl = byId('stat-unique');

    const toggleTargetInput = byId('toggle-gauge-target');
    const toggleTimeInput = byId('toggle-gauge-time');
    const toggleStatsInput = byId('toggle-gauge-stats');
    const toggleAllBtn = byId('toggle-all-gauges');

    const completionScreen = byId('completion-screen');
    const completionHeading = byId('completion-heading');
    const completionSubtitle = byId('completion-subtitle');
    const finalDurationEl = byId('final-duration');
    const finalWordsEl = byId('final-words');
    const finalCharsEl = byId('final-chars');
    const finalSpectatorsRow = byId('final-spectators-row');
    const finalSpectatorsEl = byId('final-spectators');
    const closeWindowBtn = byId('close-window-button');

    const csrfMeta = document.querySelector('meta[name="csrf-token"]');
    const csrfToken = csrfMeta ? csrfMeta.getAttribute('content') || '' : '';

    const performanceId = editorEl.getAttribute('data-performance-id') || '';
    const logId = editorEl.getAttribute('data-log-id') || '';
    const initialStatus = editorEl.getAttribute('data-performance-status') || 'draft';
    const targetKind = editorEl.getAttribute('data-target-type') || '';
    const targetValue = Number(editorEl.getAttribute('data-target-value')) || 0;
    const durationRaw = editorEl.getAttribute('data-planned-duration-seconds');
    const plannedDurationSeconds = durationRaw !== null && durationRaw !== '' ? Number(durationRaw) : null;
    const plannedDurationMs =
      plannedDurationSeconds !== null && isFinite(plannedDurationSeconds) && plannedDurationSeconds > 0
        ? plannedDurationSeconds * 1000
        : 0;
    const endAtScheduledTime = editorEl.getAttribute('data-end-mandatory') === 'true';
    const showSpectatorCountAttr = editorEl.getAttribute('data-show-spectator-count') === 'true';
    const plannedStartAt = editorEl.getAttribute('data-start-at') || '';
    const initialActualStartedAt = editorEl.getAttribute('data-actual-started-at') || '';
    const serverNowMs = Number(editorEl.getAttribute('data-server-now-ms')) || Date.now();
    const serverOffsetMs = serverNowMs - Date.now();

    const gaugeStorageKey = 'tbp_gauges_' + (performanceId || logId || 'default');
    let gaugePrefs = { target: true, time: true, stats: true };
    try {
      const raw = window.localStorage ? localStorage.getItem(gaugeStorageKey) : null;
      if (raw) {
        const parsed = JSON.parse(raw);
        if (parsed && typeof parsed === 'object') {
          if (typeof parsed.target === 'boolean') gaugePrefs.target = parsed.target;
          if (typeof parsed.time === 'boolean') gaugePrefs.time = parsed.time;
          if (typeof parsed.stats === 'boolean') gaugePrefs.stats = parsed.stats;
        }
      }
    } catch (_err) {
      // Storage unavailable (private mode restrictions): keep defaults in memory.
    }

    // Mutable runtime state.
    let phase = initialStatus === 'active' ? 'loading' : 'start'; // 'start'|'loading'|'live'|'ended'
    let docState = engine.initialState();
    let model = md.parseModel('');
    let connected = false;
    let helloAcked = false;
    let resyncing = false;
    let starting = false;
    let ended = false;
    let endingRequest = false;
    let ws = null;
    let wsGeneration = 0;
    let reconnectTimer = null;
    let reconnectAttempt = 0;
    let statusPollTimer = null;
    let metricsTimer = null;
    let uiTimer = null;
    let resyncToken = 0;
    let inFlight = new Map(); // client_seq -> {event_id, client_seq, client_ts_ms, payload, sentAtPerf}
    let nextClientSeq = 1;
    let undoStack = new core.UndoStack(1000);
    let degraded = new core.DegradedTracker();
    let startedAtMs = initialActualStartedAt ? Date.parse(initialActualStartedAt) : NaN;
    if (!isFinite(startedAtMs) && plannedStartAt) {
      startedAtMs = NaN; // Only actual_started_at defines performance elapsed time.
    }
    let lastActualEndedAtMs = NaN;
    let lastMetrics = null;
    let lastStatsSnapshot = { words: 0, charsNoWs: 0, concurrent: null, unique: null };
    const plannedStartMs = plannedStartAt ? Date.parse(plannedStartAt) : NaN;

    // Textarea sync / drag state.
    let syncingTextarea = false;
    let composing = false;
    let dragging = false;
    let dragAnchor = 0;
    let previewSelection = null; // {anchor, head} transient during drag

    function uuidv4() {
      if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
        return crypto.randomUUID();
      }
      const bytes = new Uint8Array(16);
      if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
        crypto.getRandomValues(bytes);
      } else {
        for (let i = 0; i < 16; i++) bytes[i] = Math.floor(Math.random() * 256);
      }
      bytes[6] = (bytes[6] & 0x0f) | 0x40;
      bytes[8] = (bytes[8] & 0x3f) | 0x80;
      const hex = Array.prototype.map
        .call(bytes, function (b) {
          const s = b.toString(16);
          return s.length === 1 ? '0' + s : s;
        })
        .join('');
      return (
        hex.slice(0, 8) +
        '-' +
        hex.slice(8, 12) +
        '-' +
        hex.slice(12, 16) +
        '-' +
        hex.slice(16, 20) +
        '-' +
        hex.slice(20)
      );
    }

    function showNotice(msg, isError) {
      if (!liveNotice) return;
      liveNotice.textContent = msg || '';
      liveNotice.hidden = !msg;
      liveNotice.className = isError ? 'live-notice error' : 'live-notice';
      if (msg) {
        const stamp = ++showNotice._seq;
        setTimeout(function () {
          if (showNotice._seq === stamp && liveNotice.textContent === msg) {
            liveNotice.hidden = true;
            liveNotice.textContent = '';
          }
        }, 8000);
      }
    }
    showNotice._seq = 0;

    function canEdit() {
      return (
        phase === 'live' &&
        !ended &&
        connected &&
        helloAcked &&
        !resyncing &&
        ws !== null &&
        ws.readyState === WebSocket.OPEN
      );
    }

    function currentElapsedMs() {
      if (!isFinite(startedAtMs)) return 0;
      return Math.max(0, Date.now() + serverOffsetMs - startedAtMs);
    }

    // Scheduled-window elapsed time: mandatory ending and theoretical target
    // progress are anchored on planned_start_at + duration server-side (§8, §10).
    function currentScheduleElapsedMs() {
      const nowMs = Date.now() + serverOffsetMs;
      if (isFinite(plannedStartMs)) {
        return Math.max(0, nowMs - plannedStartMs);
      }
      return currentElapsedMs();
    }

    function updateEditingEnabled() {
      const ok = canEdit();
      if (textarea) {
        textarea.readOnly = !ok;
        textarea.setAttribute('aria-disabled', ok ? 'false' : 'true');
      }
      if (endButton) {
        endButton.disabled = ended || endingRequest;
      }
      if (offlineBanner) {
        offlineBanner.hidden = ok || ended || phase === 'start';
      }
      if (syncBanner) {
        syncBanner.hidden = !(resyncing && !ok && !ended && phase !== 'start');
      }
      if (connectionStatusEl) {
        let label = 'Connecting…';
        if (connected && resyncing) label = 'Syncing…';
        else if (ok) label = degraded.degraded ? 'Connected (unstable)' : 'Connected';
        else if (!connected && !ended && phase !== 'start') label = 'Offline — reconnecting…';
        else if (ended) label = 'Ended';
        connectionStatusEl.textContent = label;
        connectionStatusEl.setAttribute('data-connected', ok ? 'true' : 'false');
      }
      if (degradedWarning) {
        degradedWarning.hidden = !(connected && degraded.degraded && !ended);
      }
      updateSaveStatus();
    }

    function updateSaveStatus() {
      if (!saveStatusEl) return;
      const n = inFlight.size;
      if (n === 0 && connected && !resyncing) {
        saveStatusEl.textContent = 'All changes saved';
        saveStatusEl.setAttribute('data-saved', 'true');
      } else if (n === 0) {
        saveStatusEl.textContent = connected ? 'Syncing…' : 'Unsaved changes pending';
        saveStatusEl.setAttribute('data-saved', 'false');
      } else {
        saveStatusEl.textContent = 'Unsaved: ' + n;
        saveStatusEl.setAttribute('data-saved', 'false');
      }
    }

    function normalizeSelection(sel) {
      if (Array.isArray(sel) && sel.length === 2) {
        const a = Number(sel[0]);
        const b = Number(sel[1]);
        if (isFinite(a) && isFinite(b) && a >= 0 && b >= 0) {
          const lo = Math.min(Math.trunc(a), Math.trunc(b));
          const hi = Math.max(Math.trunc(a), Math.trunc(b));
          return lo < hi ? [lo, hi] : null;
        }
      }
      return null;
    }

    function safeInitialFromSnapshot(snap) {
      const text = typeof snap.text === 'string' ? snap.text : '';
      let cursor = typeof snap.cursor === 'number' ? snap.cursor : text.length;
      try {
        engine.validateUtf16Offset(text, cursor);
      } catch (_e) {
        cursor = core.snapBoundaryU16(text, cursor);
      }
      let sel = normalizeSelection(snap.selection);
      if (sel) {
        try {
          engine.validateRange(text, sel[0], sel[1]);
        } catch (_e) {
          sel = null;
        }
      }
      return { text: text, cursor: cursor, selection: sel };
    }

    function applyPayloadsLocally(payloads) {
      let st = docState;
      for (let i = 0; i < payloads.length; i++) {
        st = engine.applyToState(st, payloads[i]);
      }
      return st;
    }

    function syncTextareaFromState() {
      if (!textarea) return;
      model = md.parseModel(docState.text);
      syncingTextarea = true;
      try {
        if (textarea.value !== model.plainText) {
          textarea.value = model.plainText;
        }
        const rSel = core.u16SelectionToRendered(model, docState.cursor, docState.selection);
        if (
          textarea.selectionStart !== rSel.start ||
          textarea.selectionEnd !== rSel.end ||
          (rSel.end !== rSel.start && textarea.selectionDirection !== rSel.direction)
        ) {
          textarea.setSelectionRange(rSel.start, rSel.end, rSel.direction);
        }
      } finally {
        syncingTextarea = false;
      }
    }

    function renderEditor() {
      model = md.parseModel(docState.text);
      if (displayEl) {
        let cur = docState.cursor;
        let sel = docState.selection;
        if (previewSelection) {
          cur = previewSelection.head;
          const a = previewSelection.anchor;
          const h = previewSelection.head;
          sel = a === h ? null : [Math.min(a, h), Math.max(a, h)];
        }
        md.renderInto(displayEl, docState.text, cur, sel, {
          showCursor: !ended && phase !== 'start',
        });
      }
      syncTextareaFromState();
      updateLiveCountsDisplay();
    }

    function updateLiveCountsDisplay() {
      const c = md.counts(docState.text);
      lastStatsSnapshot.words = c.words;
      lastStatsSnapshot.charsNoWs = c.secWithoutSpaces;
      if (statWordsEl) statWordsEl.textContent = String(c.words);
      if (statCharsEl) statCharsEl.textContent = String(c.secWithoutSpaces);
    }

    function sendEntry(entry) {
      if (!ws || ws.readyState !== WebSocket.OPEN) {
        return false;
      }
      entry.sentAtPerf = performance.now();
      try {
        ws.send(
          JSON.stringify({
            type: 'author_event',
            event_id: entry.event_id,
            client_seq: entry.client_seq,
            client_ts_ms: entry.client_ts_ms,
            payload: entry.payload,
          })
        );
        return true;
      } catch (_err) {
        handleSocketClosed();
        return false;
      }
    }

    // performGesture wraps selection alignment + semantic gesture + atomic apply/send.
    function readTextareaCanonicalSelection() {
      const rStart = textarea ? textarea.selectionStart : 0;
      const rEnd = textarea ? textarea.selectionEnd : 0;
      const dir = textarea ? textarea.selectionDirection : 'forward';
      const m = md.parseModel(docState.text);
      return core.renderedSelectionToU16(docState.text, m, rStart, rEnd, dir);
    }

    function currentAnchorHead(st) {
      if (!st.selection) return { anchor: st.cursor, head: st.cursor };
      if (st.cursor === st.selection[1]) {
        return { anchor: st.selection[0], head: st.selection[1] };
      }
      return { anchor: st.selection[1], head: st.selection[0] };
    }

    function performGesture(action, opts) {
      if (!canEdit()) {
        renderEditor();
        return false;
      }
      const selU = readTextareaCanonicalSelection();
      let base = docState;
      const prePayloads = [];
      try {
        const curAH = currentAnchorHead(docState);
        if (curAH.anchor !== selU.anchor || curAH.head !== selU.head) {
          const selEvents = core.computeGestureEvents(docState, {
            type: 'selection',
            anchor: selU.anchor,
            head: selU.head,
          });
          for (let i = 0; i < selEvents.length; i++) {
            prePayloads.push(selEvents[i]);
            base = engine.applyToState(base, selEvents[i]);
          }
        }
        const res = core.computeGesture(base, action);
        const all = prePayloads.concat(res.events);
        if (all.length === 0) return true;
        return emitPayloadsChecked(all, opts);
      } catch (err) {
        showNotice('Input error: ' + (err && err.message ? err.message : String(err)), true);
        renderEditor();
        return false;
      }
    }

    function emitPayloadsChecked(payloads, opts) {
      if (!canEdit()) {
        renderEditor();
        return false;
      }
      if (!payloads || payloads.length === 0) return true;
      const before = {
        text: docState.text,
        cursor: docState.cursor,
        selection: docState.selection ? docState.selection.slice() : null,
      };
      let nextState = docState;
      try {
        for (let i = 0; i < payloads.length; i++) {
          engine.validatePayload(payloads[i]);
          nextState = engine.applyToState(nextState, payloads[i]);
        }
      } catch (err) {
        showNotice('Edit rejected locally: ' + (err && err.message ? err.message : String(err)), true);
        renderEditor();
        return false;
      }

      if (opts && opts.recordUndo && nextState.text !== before.text) {
        undoStack.record(before, nextState);
      }

      docState = nextState;
      previewSelection = null;
      const newEntries = [];
      for (let i = 0; i < payloads.length; i++) {
        const cs = nextClientSeq++;
        const entry = {
          event_id: uuidv4(),
          client_seq: cs,
          client_ts_ms: Date.now(),
          payload: payloads[i],
          sentAtPerf: performance.now(),
          unsent: true,
        };
        inFlight.set(cs, entry);
        newEntries.push(entry);
      }
      for (let i = 0; i < newEntries.length; i++) {
        if (newEntries[i].unsent) {
          if (sendEntry(newEntries[i])) {
            newEntries[i].unsent = false;
          }
        }
      }
      renderEditor();
      updateSaveStatus();
      return true;
    }

    function performUndo() {
      if (!canEdit()) return;
      const res = undoStack.undo(docState);
      if (!res) return;
      emitPayloadsChecked([res.payload], { recordUndo: false });
    }

    function performRedo() {
      if (!canEdit()) return;
      const res = undoStack.redo(docState);
      if (!res) return;
      emitPayloadsChecked([res.payload], { recordUndo: false });
    }

    function handleNativeInputFallback() {
      if (!textarea) return;
      if (!canEdit()) {
        syncTextareaFromState();
        return;
      }
      try {
        const events = core.computeInputDiff(
          docState,
          textarea.value,
          textarea.selectionStart,
          textarea.selectionEnd,
          { direction: textarea.selectionDirection || 'forward' }
        );
        if (events.length > 0) {
          emitPayloadsChecked(events, { recordUndo: true });
        } else {
          syncTextareaFromState();
          renderEditor();
        }
      } catch (err) {
        showNotice('Could not record input: ' + (err && err.message ? err.message : String(err)), true);
        renderEditor();
      }
    }

    function onNativeSelectionChange() {
      if (syncingTextarea || dragging || composing) return;
      if (!canEdit()) return;
      if (document.activeElement !== textarea) return;
      const selU = readTextareaCanonicalSelection();
      const curAH = currentAnchorHead(docState);
      if (curAH.anchor === selU.anchor && curAH.head === selU.head) return;
      try {
        const events = core.computeGestureEvents(docState, {
          type: 'selection',
          anchor: selU.anchor,
          head: selU.head,
        });
        if (events.length > 0) {
          emitPayloadsChecked(events, { recordUndo: false });
        }
      } catch (err) {
        syncTextareaFromState();
      }
    }

    function plainFromClipboard(cd) {
      if (!cd) return '';
      let text = '';
      try {
        text = cd.getData('text/plain') || '';
      } catch (_e) {
        text = '';
      }
      if (!text) {
        try {
          const html = cd.getData('text/html') || '';
          if (html) {
            // Plain-text extraction only; never insert HTML into the DOM.
            text = html
              .replace(/<(br|\/p|\/div|\/li|\/h[1-6])[^>]*>/gi, '\n')
              .replace(/<[^>]*>/g, '');
          }
        } catch (_e2) {
          text = '';
        }
      }
      return text.replace(/\r\n?/g, '\n');
    }

    function attachEditorEvents() {
      if (!textarea || !displayEl || !editorWrap) return;

      textarea.addEventListener('beforeinput', function (e) {
        if (!canEdit()) {
          e.preventDefault();
          return;
        }
        if (e.inputType === 'insertCompositionText' || e.inputType === 'deleteCompositionText') {
          // Non-cancelable composition stream: let composition proceed and reconcile on input.
          return;
        }
        e.preventDefault();
        switch (e.inputType) {
          case 'insertText':
            if (e.data) performGesture({ type: 'type', text: e.data }, { recordUndo: true });
            break;
          case 'insertParagraph':
          case 'insertLineBreak':
            performGesture({ type: 'type', text: '\n' }, { recordUndo: true });
            break;
          case 'deleteContentBackward':
            performGesture({ type: 'delete', direction: 'backward' }, { recordUndo: true });
            break;
          case 'deleteContentForward':
            performGesture({ type: 'delete', direction: 'forward' }, { recordUndo: true });
            break;
          case 'deleteWordBackward':
          case 'deleteSoftLineBackward':
            deleteByRange('backward', e.inputType === 'deleteWordBackward');
            break;
          case 'deleteWordForward':
          case 'deleteSoftLineForward':
            deleteByRange('forward', e.inputType === 'deleteWordForward');
            break;
          case 'historyUndo':
            performUndo();
            break;
          case 'historyRedo':
            performRedo();
            break;
          case 'insertFromPaste':
          case 'insertFromDrop':
          case 'insertFromPasteAsQuotation':
            // Handled (and prevented) by paste/drop handlers; ignore duplicate beforeinput.
            break;
          case 'historyClear':
            break;
          default:
            // Unknown edit (formatting commands etc.): keep plain-text/Markdown semantics.
            break;
        }
      });

      textarea.addEventListener('input', function () {
        if (composing) return;
        handleNativeInputFallback();
      });

      textarea.addEventListener('compositionstart', function () {
        composing = true;
      });
      textarea.addEventListener('compositionend', function () {
        composing = false;
        handleNativeInputFallback();
      });

      textarea.addEventListener('paste', function (e) {
        e.preventDefault();
        if (!canEdit()) {
          showNotice('Not connected: editing is disabled until reconnection.', true);
          return;
        }
        const text = plainFromClipboard(e.clipboardData);
        if (text.length > 0) {
          performGesture({ type: 'paste', text: text }, { recordUndo: true });
        }
      });

      textarea.addEventListener('cut', function (e) {
        e.preventDefault();
        if (!canEdit()) return;
        const plain = model.plainText;
        const s = textarea.selectionStart;
        const end = textarea.selectionEnd;
        if (s < end && e.clipboardData) {
          try {
            e.clipboardData.setData('text/plain', plain.slice(s, end));
          } catch (_err) {}
        }
        performGesture({ type: 'cut' }, { recordUndo: true });
      });

      textarea.addEventListener('copy', function (e) {
        if (model && textarea.selectionEnd > textarea.selectionStart && e.clipboardData) {
          e.preventDefault();
          e.clipboardData.setData(
            'text/plain',
            model.plainText.slice(textarea.selectionStart, textarea.selectionEnd)
          );
        }
      });

      textarea.addEventListener('keydown', function (e) {
        const modKey = e.ctrlKey || e.metaKey;
        if (modKey && !e.altKey) {
          const k = (e.key || '').toLowerCase();
          if (k === 'z') {
            e.preventDefault();
            if (e.shiftKey) performRedo();
            else performUndo();
            return;
          }
          if (k === 'y' && !e.shiftKey) {
            e.preventDefault();
            performRedo();
            return;
          }
        }
      });

      textarea.addEventListener('keyup', onNativeSelectionChange);
      textarea.addEventListener('select', onNativeSelectionChange);
      textarea.addEventListener('mouseup', onNativeSelectionChange);
      document.addEventListener('selectionchange', function () {
        if (document.activeElement === textarea) onNativeSelectionChange();
      });

      editorWrap.addEventListener('dragover', function (e) {
        if (canEdit()) e.preventDefault();
      });
      editorWrap.addEventListener('drop', function (e) {
        e.preventDefault();
        if (!canEdit()) return;
        const text = plainFromClipboard(e.dataTransfer);
        if (text.length > 0) {
          performGesture({ type: 'paste', text: text }, { recordUndo: true });
        }
      });

      // Mouse cursor placement and selection drag on the visual rendered layer.
      displayEl.addEventListener('mousedown', function (e) {
        if (e.button !== 0) return;
        e.preventDefault();
        if (textarea) textarea.focus({ preventScroll: true });
        const r = renderedOffsetFromPoint(e.clientX, e.clientY);
        const u = core.snapBoundaryU16(
          docState.text,
          md.mapRenderedToU16(model, Math.max(0, Math.min(model.plainText.length, r)))
        );
        dragging = true;
        dragAnchor = u;
        previewSelection = { anchor: u, head: u };
        renderEditor();
      });

      document.addEventListener('mousemove', function (e) {
        if (!dragging) return;
        const r = renderedOffsetFromPoint(e.clientX, e.clientY);
        const u = core.snapBoundaryU16(
          docState.text,
          md.mapRenderedToU16(model, Math.max(0, Math.min(model.plainText.length, r)))
        );
        previewSelection = { anchor: dragAnchor, head: u };
        renderEditor();
      });

      document.addEventListener('mouseup', function () {
        if (!dragging) return;
        dragging = false;
        const sel = previewSelection;
        previewSelection = null;
        if (!sel) {
          renderEditor();
          return;
        }
        if (!canEdit()) {
          renderEditor();
          return;
        }
        try {
          const events = core.computeGestureEvents(docState, {
            type: 'selection',
            anchor: sel.anchor,
            head: sel.head,
          });
          if (events.length > 0) {
            emitPayloadsChecked(events, { recordUndo: false });
          } else {
            renderEditor();
          }
        } catch (_err) {
          renderEditor();
        }
      });
    }

    function deleteByRange(direction, byWord) {
      const plain = model.plainText;
      const curR = textarea.selectionStart;
      if (textarea.selectionStart !== textarea.selectionEnd) {
        performGesture({ type: 'delete' }, { recordUndo: true });
        return;
      }
      let targetR = curR;
      if (direction === 'backward') {
        if (curR <= 0) return;
        targetR = curR - 1;
        if (byWord) {
          while (targetR > 0 && /\s/.test(plain.charAt(targetR - 1))) targetR -= 1;
          while (targetR > 0 && !/\s/.test(plain.charAt(targetR - 1))) targetR -= 1;
        }
      } else {
        if (curR >= plain.length) return;
        targetR = curR + 1;
        if (byWord) {
          while (targetR < plain.length && !/\s/.test(plain.charAt(targetR))) targetR += 1;
          while (targetR < plain.length && /\s/.test(plain.charAt(targetR))) targetR += 1;
        }
      }
      const uA = core.snapBoundaryU16(docState.text, md.mapRenderedToU16(model, Math.min(curR, targetR)));
      const uB = core.snapBoundaryU16(docState.text, md.mapRenderedToU16(model, Math.max(curR, targetR)));
      performGesture({ type: 'delete', start: uA, end: uB }, { recordUndo: true });
    }

    // Map a viewport point to global plainText offset using model block/line offsets.
    function renderedOffsetFromPoint(x, y) {
      let node = null;
      let offset = 0;
      if (document.caretRangeFromPoint) {
        const range = document.caretRangeFromPoint(x, y);
        if (range) {
          node = range.startContainer;
          offset = range.startOffset;
        }
      } else if (document.caretPositionFromPoint) {
        const pos = document.caretPositionFromPoint(x, y);
        if (pos) {
          node = pos.offsetNode;
          offset = pos.offset;
        }
      }
      if (!node || !displayEl.contains(node)) {
        // Click outside text lines (margins/below text): nearest end of document.
        return model.plainText.length;
      }

      const blockEls = Array.from(displayEl.children);
      // Find which top-level block element contains `node` (or is nearest before it).
      let bi = -1;
      for (let i = 0; i < blockEls.length; i++) {
        if (blockEls[i].contains(node)) {
          bi = i;
          break;
        }
      }
      if (bi < 0) {
        const plainLen = model.plainText.length;
        return plainLen;
      }
      const b = model.blocks[bi];
      const blockEl = blockEls[bi];
      if (!b || b.kind === 'hr') {
        // <hr> sits between emitting lines: find surrounding line offsets via segments.
        const prevR = findRenderedOffsetBeforeBlock(blockEls, bi);
        return prevR;
      }

      if (b.kind === 'ul' || b.kind === 'ol') {
        const liEls = Array.from(blockEl.children);
        for (let li = 0; li < liEls.length; li++) {
          if (liEls[li].contains(node) || node === liEls[li]) {
            const local = textLengthBeforePoint(liEls[li], node, offset);
            const lm = b.items[li];
            return clampLineR(lm, local);
          }
        }
        const lastLm = b.items[b.items.length - 1];
        return lastLm ? lastLm.r1 : model.plainText.length;
      }

      // heading, p, blockquote: walk direct child nodes splitting at <br>.
      const lines = b.kind === 'heading' ? [b.line] : b.lines;
      if (!lines || lines.length === 0) return model.plainText.length;
      let lineIdx = 0;
      let lineTextAcc = 0;
      const children = Array.from(blockEl.childNodes);
      for (let i = 0; i < children.length; i++) {
        const c = children[i];
        if (c.nodeName === 'BR') {
          lineIdx = Math.min(lines.length - 1, lineIdx + 1);
          lineTextAcc = 0;
          continue;
        }
        if (c.contains(node) || node === c) {
          const local = textLengthBeforePoint(c, node, offset);
          return clampLineR(lines[lineIdx], lineTextAcc + local);
        }
        // Compare boundary point with start of child c via Range boundary comparison.
        if (compareBoundaryPoints(node, offset, blockEl, i) <= 0) {
          return clampLineR(lines[lineIdx], lineTextAcc);
        }
        lineTextAcc += (c.textContent || '').length;
      }
      const lastLm = lines[lines.length - 1];
      return lastLm ? lastLm.r1 : model.plainText.length;
    }

    function clampLineR(lm, localOffset) {
      if (!lm) return 0;
      const lo = Math.max(0, Math.min(lm.r1 - lm.r0, localOffset));
      return core.snapBoundaryU16(model.plainText, lm.r0 + lo);
    }

    function textLengthBeforePoint(rootEl, targetNode, targetOffset) {
      if (rootEl.nodeType === 3) {
        return Math.min(rootEl.nodeValue.length, targetOffset);
      }
      try {
        const r = document.createRange();
        r.selectNodeContents(rootEl);
        r.setEnd(
          targetNode,
          targetNode.nodeType === 3 ? Math.min(targetOffset, targetNode.nodeValue.length) : targetOffset
        );
        return r.toString().length;
      } catch (_e) {
        return 0;
      }
    }

    function compareBoundaryPoints(nodeA, offA, nodeB, offB) {
      const r = document.createRange();
      r.setStart(nodeA, offA);
      r.collapse(true);
      const r2 = document.createRange();
      r2.setStart(nodeB, offB);
      r2.collapse(true);
      return r.compareBoundaryPoints(Range.START_TO_START, r2);
    }

    function findRenderedOffsetBeforeBlock(blockEls, bi) {
      for (let i = bi - 1; i >= 0; i--) {
        const b = model.blocks[i];
        if (!b || b.kind === 'hr') continue;
        if (b.kind === 'heading') return b.line.r1;
        if (b.lines && b.lines.length) return b.lines[b.lines.length - 1].r1;
        if (b.items && b.items.length) return b.items[b.items.length - 1].r1;
      }
      return 0;
    }

    function saveGaugePrefs() {
      try {
        if (window.localStorage) localStorage.setItem(gaugeStorageKey, JSON.stringify(gaugePrefs));
      } catch (_err) {}
    }

    function applyGaugeVisibility() {
      const hasTarget = targetValue > 0 && (targetKind === 'words' || targetKind === 'characters');
      const hasTime = plannedDurationMs > 0;
      if (toggleTargetInput) {
        toggleTargetInput.checked = gaugePrefs.target;
        toggleTargetInput.disabled = !hasTarget;
      }
      if (toggleTimeInput) {
        toggleTimeInput.checked = gaugePrefs.time;
        toggleTimeInput.disabled = !hasTime;
      }
      if (toggleStatsInput) toggleStatsInput.checked = gaugePrefs.stats;

      if (gaugeTargetEl) gaugeTargetEl.hidden = !hasTarget || !gaugePrefs.target;
      if (gaugeTimeEl) gaugeTimeEl.hidden = !hasTime || !gaugePrefs.time;
      if (gaugeStatsEl) gaugeStatsEl.hidden = !gaugePrefs.stats;

      const allHidden =
        (!hasTarget || !gaugePrefs.target) && (!hasTime || !gaugePrefs.time) && !gaugePrefs.stats;
      if (toggleAllBtn) {
        toggleAllBtn.textContent = allHidden ? 'Show gauges' : 'Hide gauges';
        toggleAllBtn.setAttribute('aria-pressed', allHidden ? 'true' : 'false');
      }
    }

    function updateGaugesTick() {
      const scheduleElapsedMs = currentScheduleElapsedMs();
      const tState = core.targetGaugeState({
        kind: targetKind || 'words',
        targetValue: targetValue,
        text: docState.text,
        elapsedMs: scheduleElapsedMs,
        plannedDurationMs: plannedDurationMs,
      });
      if (gaugeTargetEl && tState.enabled) {
        gaugeTargetEl.setAttribute('data-level', tState.level);
        if (gaugeTargetFill) {
          gaugeTargetFill.style.width = (Math.max(0, Math.min(1, tState.ratio)) * 100).toFixed(2) + '%';
          gaugeTargetFill.style.backgroundColor = tState.color;
        }
        gaugeTargetEl.style.borderColor = tState.color;
        if (gaugeTargetLabel) gaugeTargetLabel.textContent = tState.label;
      }

      const timeState = core.timeGaugeState({
        elapsedMs: scheduleElapsedMs,
        plannedDurationMs: plannedDurationMs,
        endAtScheduledTime: endAtScheduledTime,
      });
      if (gaugeTimeEl && timeState.enabled) {
        gaugeTimeEl.setAttribute('data-level', timeState.level);
        if (gaugeTimeFill) {
          gaugeTimeFill.style.width = (timeState.progress * 100).toFixed(2) + '%';
          gaugeTimeFill.style.backgroundColor = timeState.color;
        }
        gaugeTimeEl.style.borderColor = timeState.color;
        if (gaugeTimeLabel) gaugeTimeLabel.textContent = timeState.label;
      }

      degraded.tick(Date.now());
      if (degradedWarning) {
        degradedWarning.hidden = !(connected && degraded.degraded && !ended);
      }
      if (connectionStatusEl && connected && !resyncing) {
        connectionStatusEl.textContent = degraded.degraded ? 'Connected (unstable)' : 'Connected';
      }
    }

    function apiFetch(path, options) {
      const opts = options || {};
      const headers = Object.assign({ Accept: 'application/json' }, opts.headers || {});
      return fetch(path, {
        method: opts.method || 'GET',
        credentials: 'same-origin',
        headers: headers,
        body: opts.body,
        cache: 'no-store',
      });
    }

    async function postLifecycle(action) {
      const params = new URLSearchParams();
      params.set('csrf_token', csrfToken);
      const res = await apiFetch('/author/performances/' + encodeURIComponent(performanceId) + '/' + action, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/x-www-form-urlencoded;charset=UTF-8',
          'X-Requested-With': 'fetch',
        },
        body: params.toString(),
      });
      let data = null;
      const ct = res.headers.get('content-type') || '';
      if (ct.indexOf('application/json') !== -1) {
        data = await res.json().catch(function () {
          return null;
        });
      } else {
        await res.text().catch(function () {});
      }
      return { ok: res.ok, status: res.status, data: data };
    }

    async function loadAuthoritativeLog() {
      // Returns { baseState, fromSeq, events, snapSeq } from authoritative REST endpoints.
      let baseState = engine.initialState();
      let fromSeq = 0;
      let snapSeq = -1;
      const snapRes = await apiFetch('/api/performances/' + encodeURIComponent(performanceId) + '/snapshot');
      if (snapRes.status === 200) {
        const snap = await snapRes.json();
        baseState = safeInitialFromSnapshot(snap);
        snapSeq = typeof snap.seq === 'number' ? snap.seq : Number(snap.seq) || 0;
        fromSeq = snapSeq + 1;
      } else if (snapRes.status !== 404) {
        throw new Error('snapshot HTTP ' + snapRes.status);
      }
      const evRes = await apiFetch(
        '/api/performances/' + encodeURIComponent(performanceId) + '/events?from_seq=' + fromSeq
      );
      if (!evRes.ok) {
        throw new Error('events HTTP ' + evRes.status);
      }
      const rawEvents = await evRes.json();
      const events = (Array.isArray(rawEvents) ? rawEvents.slice() : []).filter(function (e) {
        return e && typeof e.seq === 'number' && e.seq >= fromSeq;
      });
      events.sort(function (a, b) {
        return a.seq - b.seq;
      });
      let st;
      if (events.length === 0) {
        st = baseState;
      } else {
        st = engine.replayFrom(baseState, events, events[0].seq);
      }
      return { state: st, snapSeq: snapSeq, events: events };
    }

    async function fetchStatus() {
      try {
        const res = await apiFetch(
          '/api/performances/' + encodeURIComponent(performanceId) + '/status'
        );
        if (!res.ok) return null;
        return await res.json();
      } catch (_err) {
        return null;
      }
    }

    async function pollMetrics() {
      if (ended || phase === 'start') return;
      try {
        const res = await apiFetch(
          '/api/performances/' + encodeURIComponent(performanceId) + '/metrics'
        );
        if (!res.ok) return;
        const data = await res.json();
        lastMetrics = data;
        const samples = Array.isArray(data.samples) ? data.samples : [];
        if (samples.length > 0) {
          const last = samples[samples.length - 1];
          lastStatsSnapshot.concurrent =
            typeof last.concurrent_spectators === 'number' ? last.concurrent_spectators : null;
          lastStatsSnapshot.unique =
            typeof last.unique_spectators === 'number' ? last.unique_spectators : null;
        }
        if (statConcurrentEl) {
          statConcurrentEl.textContent =
            lastStatsSnapshot.concurrent !== null ? String(lastStatsSnapshot.concurrent) : '0';
        }
        if (statUniqueEl) {
          statUniqueEl.textContent =
            lastStatsSnapshot.unique !== null ? String(lastStatsSnapshot.unique) : '0';
        }
        if (finalSpectatorsRow) {
          // Spectator counts are informative for the author on completion; also shown
          // on completion when enabled on the performance or available to the author.
          finalSpectatorsRow.hidden = false;
        }
      } catch (_err) {
        // Metrics are best-effort; never disrupt authoring.
      }
    }

    async function resyncFromServer(helloAck) {
      const myToken = ++resyncToken;
      resyncing = true;
      helloAcked = true;
      updateEditingEnabled();
      renderEditor();

      try {
        const stData = await fetchStatus();
        if (myToken !== resyncToken || ended) return;
        if (stData && stData.status === 'completed') {
          await enterCompletionMode();
          return;
        }
        if (stData && (stData.status === 'cancelled' || stData.status === 'trashed')) {
          await enterCompletionMode();
          return;
        }
        if (stData && stData.actual_started_at) {
          const parsedStart = Date.parse(stData.actual_started_at);
          if (isFinite(parsedStart)) startedAtMs = parsedStart;
        }

        const loaded = await loadAuthoritativeLog();
        if (myToken !== resyncToken || ended) return;

        const serverLastClientSeq = Math.max(
          helloAck && typeof helloAck.last_client_seq === 'number' ? helloAck.last_client_seq : 0,
          (loaded.events || []).reduce(function (acc, e) {
            return typeof e.client_seq === 'number' && e.client_seq > acc ? e.client_seq : acc;
          }, 0)
        );

        // Keep only unacked entries strictly after server's last persisted client_seq,
        // forming a contiguous sequence starting at serverLastClientSeq + 1.
        const candidates = Array.from(inFlight.values())
          .filter(function (e) {
            return e.client_seq > serverLastClientSeq;
          })
          .sort(function (a, b) {
            return a.client_seq - b.client_seq;
          });
        const kept = [];
        let expectedCs = serverLastClientSeq + 1;
        for (let i = 0; i < candidates.length; i++) {
          if (candidates[i].client_seq !== expectedCs) continue; // drop non-contiguous tail
          kept.push(candidates[i]);
          expectedCs += 1;
        }

        // Rebuild canonical state: authoritative server log + surviving unacked tail.
        // Advance `nextClientSeq` only as entries actually apply so client_seq never
        // has a gap even if an optimistic tail entry no longer applies.
        let rebuilt = loaded.state;
        const surviving = new Map();
        let nextSeqToAssign = serverLastClientSeq + 1;
        for (let i = 0; i < kept.length; i++) {
          try {
            const next = engine.applyToState(rebuilt, kept[i].payload);
            rebuilt = next;
            surviving.set(kept[i].client_seq, kept[i]);
            nextSeqToAssign += 1;
          } catch (_err) {
            // Drop optimistic entry that no longer applies cleanly; do not resend it
            // or anything sequenced after it (preserves client_seq contiguity).
            break;
          }
        }

        // Prune inFlight to `surviving` (contiguous, applicable, not yet persisted).
        inFlight = surviving;
        nextClientSeq = nextSeqToAssign;
        docState = rebuilt;
        undoStack.clear();
        previewSelection = null;

        // Resend surviving unacked entries in order (server dedups by event_id).
        const toResend = Array.from(inFlight.values()).sort(function (a, b) {
          return a.client_seq - b.client_seq;
        });
        for (let i = 0; i < toResend.length; i++) {
          if (ws && ws.readyState === WebSocket.OPEN) {
            sendEntry(toResend[i]);
          }
        }

        resyncing = false;
        phase = 'live';
        updateEditingEnabled();
        renderEditor();
        updateGaugesTick();
        if (textarea) textarea.focus({ preventScroll: true });
      } catch (err) {
        if (myToken !== resyncToken || ended) return;
        resyncing = false;
        showNotice('Resync failed; reconnecting… ' + (err && err.message ? err.message : ''), true);
        // Force socket cycle so server truth and client state converge cleanly.
        closeSocketAndReconnect(300);
      }
    }

    function wsUrl() {
      const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
      return (
        proto +
        '//' +
        window.location.host +
        '/ws/live?log_id=' +
        encodeURIComponent(logId)
      );
    }

    function connectWs() {
      if (ended || phase === 'start') return;
      if (reconnectTimer) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      // Ensure at most one live socket at a time.
      if (ws) {
        try {
          ws.onopen = null;
          ws.onmessage = null;
          ws.onclose = null;
          ws.onerror = null;
          ws.close();
        } catch (_e) {}
        ws = null;
      }

      const gen = ++wsGeneration;
      connected = false;
      helloAcked = false;
      updateEditingEnabled();

      let socket;
      try {
        socket = new WebSocket(wsUrl());
      } catch (_err) {
        scheduleReconnect();
        return;
      }
      ws = socket;

      socket.onopen = function () {
        if (gen !== wsGeneration || ended) return;
        // Exactly one hello per socket, immediately on open.
        try {
          socket.send(JSON.stringify({ type: 'hello', role: 'author' }));
        } catch (_err) {
          handleSocketClosed();
        }
      };

      socket.onmessage = function (ev) {
        if (gen !== wsGeneration || ended) return;
        let msg;
        try {
          msg = JSON.parse(typeof ev.data === 'string' ? ev.data : '');
        } catch (_err) {
          return;
        }
        if (!msg || typeof msg.type !== 'string') return;

        if (msg.type === 'hello_ack') {
          helloAcked = true;
          connected = true;
          reconnectAttempt = 0;
          resyncFromServer(msg);
        } else if (msg.type === 'ack') {
          const cs = msg.client_seq;
          if (typeof cs === 'number' && inFlight.has(cs)) {
            const entry = inFlight.get(cs);
            inFlight.delete(cs);
            const rtt = performance.now() - entry.sentAtPerf;
            if (degraded.recordAck(rtt, Date.now()) !== degraded.degraded) {
              updateEditingEnabled();
            }
          }
          updateSaveStatus();
          updateEditingEnabled();
        } else if (msg.type === 'error') {
          handleServerError(msg);
        }
      };

      socket.onclose = function () {
        if (gen !== wsGeneration) return;
        handleSocketClosed();
      };

      socket.onerror = function () {
        // onclose always follows onerror on WebSocket; do not double-handle here.
      };
    }

    function handleServerError(msg) {
      const text = String(msg.message || '');
      if (text === 'already connected') return;
      degraded.recordFailure(Date.now());

      // Check whether the performance ended (mandatory end or another tab ended it).
      fetchStatus().then(function (st) {
        if (ended) return;
        if (st && (st.status === 'completed' || st.status === 'cancelled' || st.status === 'trashed')) {
          enterCompletionMode();
          return;
        }
        if (text.indexOf('unauthorized') !== -1) {
          showNotice('Session authorization failed. Reload the page or log in again.', true);
          connected = false;
          helloAcked = false;
          updateEditingEnabled();
          return;
        }
        // Rejected event / sequence mismatch / rate limit: drop conflicting local
        // in-flight entry (and any later ones that depended on it) and resync cleanly.
        if (typeof msg.client_seq === 'number') {
          const badCs = msg.client_seq;
          Array.from(inFlight.keys()).forEach(function (cs) {
            if (cs >= badCs) inFlight.delete(cs);
          });
        } else if (msg.event_id) {
          Array.from(inFlight.entries()).forEach(function (pair) {
            if (pair[1].event_id === msg.event_id) inFlight.delete(pair[0]);
          });
        }
        updateSaveStatus();
        closeSocketAndReconnect(500);
      });
    }

    function closeSocketAndReconnect(delayMs) {
      if (ended) return;
      resyncToken += 1; // invalidate in-progress resync
      wsGeneration += 1; // ignore late events from the closed socket
      resyncing = false;
      connected = false;
      helloAcked = false;
      updateEditingEnabled();
      if (ws) {
        const old = ws;
        old.onclose = null;
        old.onmessage = null;
        old.onopen = null;
        try {
          old.close();
        } catch (_e) {}
      }
      ws = null;
      scheduleReconnect(delayMs);
    }

    function handleSocketClosed() {
      if (ended || phase === 'start') return;
      resyncToken += 1;
      wsGeneration += 1;
      connected = false;
      helloAcked = false;
      resyncing = false;
      ws = null;
      degraded.onDisconnect();
      updateEditingEnabled();
      updateSaveStatus();
      scheduleReconnect();
    }

    function scheduleReconnect(delayOverride) {
      if (ended || phase === 'start' || reconnectTimer) return;
      let delay;
      if (typeof delayOverride === 'number') {
        delay = delayOverride;
      } else {
        const base = Math.min(30000, 500 * Math.pow(2, reconnectAttempt));
        delay = base + Math.floor(Math.random() * 250);
      }
      reconnectAttempt += 1;
      reconnectTimer = setTimeout(function () {
        reconnectTimer = null;
        connectWs();
      }, delay);
    }

    async function onStartClick() {
      if (starting || phase !== 'start') return;
      starting = true;
      if (startButton) startButton.disabled = true;

      // Attempt fullscreen first (requires user gesture), best-effort.
      try {
        if (document.documentElement && document.documentElement.requestFullscreen) {
          const p = document.documentElement.requestFullscreen();
          if (p && typeof p.catch === 'function') p.catch(function () {});
        }
      } catch (_err) {}

      try {
        let res = await postLifecycle('start');
        if (!res.ok) {
          // Another tab or start_at_time may have started it concurrently: check status.
          const st = await fetchStatus();
          if (st && st.status === 'active') {
            res = { ok: true, status: 200, data: st };
          } else {
            showNotice('Could not start the performance. Please try again.', true);
            starting = false;
            if (startButton) startButton.disabled = false;
            return;
          }
        }
        if (res.data && res.data.actual_started_at) {
          const parsed = Date.parse(res.data.actual_started_at);
          if (isFinite(parsed)) startedAtMs = parsed;
        } else {
          startedAtMs = Date.now() + serverOffsetMs;
        }

        if (startScreen) startScreen.hidden = true;
        if (liveWorkspace) liveWorkspace.hidden = false;
        if (completionScreen) completionScreen.hidden = true;

        docState = engine.initialState();
        undoStack.clear();
        inFlight.clear();
        phase = 'loading';
        renderEditor();
        pollMetrics();
        connectWs();
      } catch (err) {
        showNotice('Could not start: ' + (err && err.message ? err.message : String(err)), true);
        starting = false;
        if (startButton) startButton.disabled = false;
      }
    }

    async function onEndClick() {
      if (ended || endingRequest) return;
      // Require explicit confirmation to prevent accidental termination (§10).
      if (!window.confirm('End this performance now? This cannot be undone.')) {
        return;
      }
      endingRequest = true;
      if (endButton) endButton.disabled = true;

      // Stop sending further edits while end is processed.
      connected = false;
      helloAcked = false;
      updateEditingEnabled();

      try {
        const res = await postLifecycle('end');
        if (res.ok) {
          await enterCompletionMode();
          return;
        }
        // If another tab ended it first, status poll reports completed.
        const st = await fetchStatus();
        if (st && st.status === 'completed') {
          await enterCompletionMode();
          return;
        }
        showNotice('Could not end the performance. Please try again.', true);
      } catch (err) {
        showNotice('Could not end: ' + (err && err.message ? err.message : String(err)), true);
      } finally {
        if (!ended) {
          endingRequest = false;
          if (endButton) endButton.disabled = false;
          // Reconnect to continue editing if end failed.
          connectWs();
        }
      }
    }

    async function enterCompletionMode() {
      if (ended) return;
      ended = true;
      phase = 'ended';
      connected = false;
      helloAcked = false;
      resyncing = false;
      resyncToken += 1;

      if (reconnectTimer) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      if (statusPollTimer) {
        clearInterval(statusPollTimer);
        statusPollTimer = null;
      }
      if (metricsTimer) {
        clearInterval(metricsTimer);
        metricsTimer = null;
      }
      if (uiTimer) {
        clearInterval(uiTimer);
        uiTimer = null;
      }

      if (ws) {
        try {
          const old = ws;
          ws = null;
          old.onclose = null;
          old.onmessage = null;
          old.onopen = null;
          old.close(1000, 'performance ended');
        } catch (_err) {}
      }

      // Refresh authoritative final text from server so final stats match stored log.
      try {
        const loaded = await loadAuthoritativeLog();
        docState = loaded.state;
      } catch (_err) {
        // Fall back to last locally known state.
      }
      try {
        const res = await apiFetch('/api/performances/' + encodeURIComponent(performanceId) + '/metrics');
        if (res.ok) lastMetrics = await res.json();
      } catch (_err) {}
      const st = await fetchStatus();
      if (st) {
        const endMs = st.actual_ended_at ? Date.parse(st.actual_ended_at) : NaN;
        if (isFinite(endMs)) lastActualEndedAtMs = endMs;
        if (st.actual_started_at) {
          const startMs = Date.parse(st.actual_started_at);
          if (isFinite(startMs)) startedAtMs = startMs;
        }
      }

      // Exit fullscreen if active (best-effort, ignore rejections).
      try {
        if (document.fullscreenElement && document.exitFullscreen) {
          const p = document.exitFullscreen();
          if (p && typeof p.catch === 'function') p.catch(function () {});
        }
      } catch (_err) {}

      const statusName = st && st.status ? String(st.status) : 'completed';
      const achieved =
        targetKind === 'characters'
          ? core.countNonWhitespaceCodePoints(docState.text)
          : core.countSplitWords(docState.text);
      const targetReached =
        statusName === 'completed' && targetValue > 0 && achieved >= targetValue;

      if (completionHeading) {
        if (statusName === 'cancelled') {
          completionHeading.textContent = 'This performance has been cancelled.';
          completionHeading.className = 'completion-heading';
        } else if (statusName === 'trashed') {
          completionHeading.textContent = 'This performance has been moved to the trash.';
          completionHeading.className = 'completion-heading';
        } else if (targetReached) {
          completionHeading.textContent = 'Congratulations — you reached your target!';
          completionHeading.className = 'completion-heading target-reached';
        } else {
          completionHeading.textContent = 'Congratulations on completing this performance!';
          completionHeading.className = 'completion-heading';
        }
      }
      if (completionSubtitle) {
        completionSubtitle.textContent =
          statusName === 'completed'
            ? targetReached
              ? 'You wrote ' +
                achieved +
                ' ' +
                (targetKind === 'characters' ? 'characters' : 'words') +
                ' out of your ' +
                targetValue +
                ' target.'
              : 'Your performance has ended and the event log has been recorded.'
            : 'The live editor is now closed. Your recorded event log and replay remain available from the dashboard.';
      }

      const durationMs =
        isFinite(startedAtMs) && isFinite(lastActualEndedAtMs)
          ? Math.max(0, lastActualEndedAtMs - startedAtMs)
          : currentElapsedMs();
      if (finalDurationEl) finalDurationEl.textContent = core.formatClock(durationMs);
      const c = md.counts(docState.text);
      if (finalWordsEl) finalWordsEl.textContent = String(c.words);
      if (finalCharsEl) {
        finalCharsEl.textContent = c.secWithoutSpaces + ' (without spaces) · ' + c.secWithSpaces + ' (with spaces)';
      }
      if (finalSpectatorsRow && finalSpectatorsEl) {
        const totals = lastMetrics && lastMetrics.totals ? lastMetrics.totals : {};
        const unique =
          typeof totals.unique_live === 'number'
            ? totals.unique_live
            : lastStatsSnapshot.unique !== null
            ? lastStatsSnapshot.unique
            : 0;
        const peak =
          typeof totals.peak_concurrent === 'number'
            ? totals.peak_concurrent
            : lastStatsSnapshot.concurrent !== null
            ? lastStatsSnapshot.concurrent
            : 0;
        finalSpectatorsEl.textContent = unique + ' unique · peak ' + peak + ' concurrent';
        finalSpectatorsRow.hidden = false;
      }

      if (startScreen) startScreen.hidden = true;
      if (liveWorkspace) liveWorkspace.hidden = true;
      if (completionScreen) completionScreen.hidden = false;
    }

    function attachControls() {
      if (startButton) startButton.addEventListener('click', onStartClick);
      if (endButton) endButton.addEventListener('click', onEndClick);

      if (toggleTargetInput) {
        toggleTargetInput.addEventListener('change', function () {
          gaugePrefs.target = !!toggleTargetInput.checked;
          saveGaugePrefs();
          applyGaugeVisibility();
        });
      }
      if (toggleTimeInput) {
        toggleTimeInput.addEventListener('change', function () {
          gaugePrefs.time = !!toggleTimeInput.checked;
          saveGaugePrefs();
          applyGaugeVisibility();
        });
      }
      if (toggleStatsInput) {
        toggleStatsInput.addEventListener('change', function () {
          gaugePrefs.stats = !!toggleStatsInput.checked;
          saveGaugePrefs();
          applyGaugeVisibility();
        });
      }
      if (toggleAllBtn) {
        toggleAllBtn.addEventListener('click', function () {
          const allVisible = gaugePrefs.target && gaugePrefs.time && gaugePrefs.stats;
          const next = !allVisible;
          gaugePrefs.target = next;
          gaugePrefs.time = next;
          gaugePrefs.stats = next;
          saveGaugePrefs();
          applyGaugeVisibility();
        });
      }

      if (closeWindowBtn) {
        closeWindowBtn.addEventListener('click', function () {
          window.close();
          // Browsers refuse window.close() for non-script-opened tabs: navigate as fallback.
          setTimeout(function () {
            if (!window.closed) {
              window.location.href = '/author';
            }
          }, 250);
        });
      }

      // Warn before closing a live window with unsent changes; never auto-pause/end.
      window.addEventListener('beforeunload', function (e) {
        if (!ended && inFlight.size > 0) {
          e.preventDefault();
          e.returnValue = '';
        }
      });
    }

    function startLoops() {
      uiTimer = setInterval(updateGaugesTick, 250);
      statusPollTimer = setInterval(async function () {
        if (ended) return;
        const st = await fetchStatus();
        if (!st || ended) return;
        if (st.status === 'completed' || st.status === 'cancelled' || st.status === 'trashed') {
          if (phase !== 'start') enterCompletionMode();
          return;
        }
        if (st.actual_started_at && !isFinite(startedAtMs)) {
          const parsed = Date.parse(st.actual_started_at);
          if (isFinite(parsed)) startedAtMs = parsed;
        }
        if (st.status === 'active' && phase === 'start') {
          // Started from another tab or start_at_time: never auto-submit/auto-enter;
          // keep the manual Start gate and inform the author it is now live.
          showNotice('This performance is now active. Press Start to enter the live editor.', false);
        }
      }, 5000);
      metricsTimer = setInterval(pollMetrics, 5000);
    }

    async function boot() {
      applyGaugeVisibility();
      attachControls();
      attachEditorEvents();
      updateEditingEnabled();
      renderEditor();
      updateGaugesTick();
      startLoops();

      if (initialStatus === 'active') {
        if (startScreen) startScreen.hidden = true;
        if (liveWorkspace) liveWorkspace.hidden = false;
        if (completionScreen) completionScreen.hidden = true;
        phase = 'loading';
        updateEditingEnabled();
        renderEditor();
        // Load authoritative state immediately so author sees text while WS handshakes.
        try {
          const loaded = await loadAuthoritativeLog();
          docState = loaded.state;
          renderEditor();
          pollMetrics();
        } catch (err) {
          showNotice('Could not load log yet: ' + (err && err.message ? err.message : ''), true);
        }
        phase = 'live'; // canEdit() still false until WS hello_ack + resync complete.
        connectWs();
      } else if (initialStatus === 'draft' || initialStatus === 'scheduled') {
        // Initial screen: empty page with centered Start button and nothing else (§10).
        phase = 'start';
        if (startScreen) startScreen.hidden = false;
        if (liveWorkspace) liveWorkspace.hidden = true;
        if (completionScreen) completionScreen.hidden = true;
        // Detect if start_at_time already started it server-side.
        pollMetrics();
      } else {
        // Fallback for unexpected statuses routed here.
        await enterCompletionMode();
      }
    }

    boot();
  });
})();
