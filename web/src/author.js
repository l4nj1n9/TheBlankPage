import { Editor, rootCtx, defaultValueCtx, editorViewCtx } from '@milkdown/kit/core';
import { commonmark } from '@milkdown/kit/preset/commonmark';
import { history } from '@milkdown/kit/plugin/history';
import { listener, listenerCtx } from '@milkdown/kit/plugin/listener';
import '@milkdown/kit/prose/view/style/prosemirror.css';

const STORAGE_PREFIX = 'the-blank-page:draft:v1';
const LOG_FORMAT = 'the-blank-page.event-log';
const LOG_VERSION = 2;

function nowMs(startedAt) { return Math.max(0, Date.now() - startedAt); }
function utf16Len(str) { return str.length; }

function diffText(prev, next) {
  if (prev === next) return null;
  let start = 0;
  const prevLen = prev.length;
  const nextLen = next.length;
  while (start < prevLen && start < nextLen && prev[start] === next[start]) start += 1;
  let prevEnd = prevLen;
  let nextEnd = nextLen;
  while (prevEnd > start && nextEnd > start && prev[prevEnd - 1] === next[nextEnd - 1]) { prevEnd -= 1; nextEnd -= 1; }
  return { start, end: prevEnd, inserted: next.slice(start, nextEnd) };
}

function makeEvent(seq, tMs, kind, payload) { return { event_id: (crypto.randomUUID ? crypto.randomUUID() : String(Date.now()) + '-' + Math.random().toString(16).slice(2)), schema_version: LOG_VERSION, seq, t_ms: tMs, client_ts_ms: tMs, kind, payload }; }

function textEventFromDiff(seq, tMs, diff) {
  const hasDelete = diff.end > diff.start;
  const hasInsert = diff.inserted.length > 0;
  if (hasDelete && hasInsert) return makeEvent(seq, tMs, 'text_replace', { type: 'text_replace', start: diff.start, end: diff.end, text: diff.inserted });
  if (hasDelete) return makeEvent(seq, tMs, 'text_delete', { type: 'text_delete', start: diff.start, end: diff.end });
  return makeEvent(seq, tMs, 'text_insert', { type: 'text_insert', pos: diff.start, text: diff.inserted });
}

function cursorPosAfterDiff(diff) { return diff.start + diff.inserted.length; }

function wordCount(text) {
  const trimmed = text.trim();
  if (!trimmed) return 0;
  return trimmed.split(/\s+/).length;
}

function loadDraft(storageKey) {
  try {
    const raw = localStorage.getItem(storageKey);
    if (!raw) return null;
    const data = JSON.parse(raw);
    if (!data || typeof data.markdown !== 'string' || !Array.isArray(data.events)) return null;
    return data;
  } catch { return null; }
}

function saveDraft(storageKey, state) {
  localStorage.setItem(storageKey, JSON.stringify({ version: 1, markdown: state.markdown, events: state.events, startedAt: state.startedAt }));
}

function downloadJson(filename, obj) {
  const blob = new Blob([JSON.stringify(obj, null, 2)], { type: 'application/json' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url; a.download = filename; a.click();
  URL.revokeObjectURL(url);
}

function pmPosToMarkdownOffset(viewState, pmPos) {
  const doc = viewState.doc;
  const target = Math.max(0, Math.min(pmPos, doc.content.size));
  let mdOffset = 0;
  let pmOffset = 0;
  let done = false;
  function atTarget() { return pmOffset >= target; }
  function walkInline(node) {
    node.forEach((child) => {
      if (done) return;
      if (child.isText) {
        const text = child.text || '';
        const hasStrong = child.marks.some((m) => m.type.name === 'strong');
        const hasEm = child.marks.some((m) => m.type.name === 'em' || m.type.name === 'italic');
        const open = (hasStrong ? '**' : '') + (hasEm ? '*' : '');
        const close = (hasEm ? '*' : '') + (hasStrong ? '**' : '');
        mdOffset += open.length;
        for (let i = 0; i < text.length; ) {
          if (atTarget()) { done = true; return; }
          const code = text.charCodeAt(i);
          const size = (code >= 0xD800 && code <= 0xDBFF) ? 2 : 1;
          mdOffset += size; pmOffset += size; i += size;
        }
        mdOffset += close.length;
        if (pmOffset === target) { done = true; }
      } else if (child.content) {
        walkInline(child);
      } else if (child.isLeaf) {
        if (atTarget()) { done = true; return; }
        pmOffset += child.nodeSize;
      }
    });
  }
  let blockIndex = 0;
  doc.forEach((block) => {
    if (done) return;
    if (blockIndex > 0) mdOffset += 2;
    if (pmOffset < target) pmOffset += 1;
    if (atTarget()) { done = true; return; }
    if (block.type.name === 'heading') {
      const level = block.attrs.level || 1;
      mdOffset += level + 1;
      walkInline(block);
    } else if (block.type.name === 'blockquote') {
      let innerFirst = true;
      block.forEach((inner) => {
        if (done) return;
        if (!innerFirst) mdOffset += 2;
        mdOffset += 2;
        if (pmOffset < target) pmOffset += 1;
        if (atTarget()) { done = true; return; }
        walkInline(inner);
        if (pmOffset < target) pmOffset += 1;
        innerFirst = false;
      });
    } else {
      walkInline(block);
    }
    if (pmOffset < target) pmOffset += 1;
    blockIndex += 1;
  });
  return mdOffset;
}

async function main() {
  const root = document.querySelector('#editor');
  const statusEl = document.querySelector('#status');
  const wordsEl = document.querySelector('#word-count');
  const charsEl = document.querySelector('#char-count');
  const exportBtn = document.querySelector('#export-log');
  const clearBtn = document.querySelector('#clear-draft');
  const targetEl = document.querySelector('#target-progress');
  const timerEl = document.querySelector('#timer');
  const spectatorsEl = document.querySelector('#spectators');
  if (!root) return;

  const logId = root.dataset.logId || 'live';
  const performanceStatus = root.dataset.performanceStatus || '';
  const targetType = root.dataset.targetType || '';
  const targetValue = parseInt(root.dataset.targetValue || '0', 10) || 0;
  const endAt = root.dataset.endAt || '';
  const endMandatory = root.dataset.endMandatory === 'true';
  const showSpectatorCount = root.dataset.showSpectatorCount !== 'false';
  const storageKey = `${STORAGE_PREFIX}:${logId}`;

  const restored = loadDraft(storageKey);
  const state = {
    markdown: restored ? restored.markdown : '',
    events: restored ? restored.events.slice() : [],
    seq: restored && restored.events.length > 0 ? restored.events[restored.events.length - 1].seq + 1 : 0,
    startedAt: restored && typeof restored.startedAt === 'number' ? restored.startedAt : Date.now(),
    ready: false,
    lastCursorPos: null,
    lastSelection: null,
    suppressSelectionEvents: false,
    pendingPasteText: null,
    pendingPasteUntil: 0,
  };

  let ws = null;
  let wsReady = false;
  const pendingAcks = [];
  let syncedToServer = false;

  function setStatus(text) { if (statusEl) statusEl.textContent = text; }
  function updateTarget() {
    if (!targetEl || !targetType || !targetValue) return;
    let current = 0;
    if (targetType === 'words') current = wordCount(state.markdown);
    else if (targetType === 'chars') current = utf16Len(state.markdown);
    else if (targetType === 'chars_no_spaces' || targetType === 'characters') current = Array.from(state.markdown.replace(/\s/g, '')).length;
    const pct = Math.min(100, Math.floor((current / targetValue) * 100));
    targetEl.textContent = `Target: ${current}/${targetValue} (${pct}%)`;
  }
  function updateTimer() {
    if (!timerEl) return;
    if (!endAt) { timerEl.textContent = performanceStatus ? `Status: ${performanceStatus}` : ''; return; }
    const end = Date.parse(endAt);
    if (Number.isNaN(end)) return;
    const rem = Math.max(0, Math.floor((end - Date.now()) / 1000));
    const m = Math.floor(rem / 60);
    const s = rem % 60;
    timerEl.textContent = `Remaining: ${m}:${String(s).padStart(2,'0')}${endMandatory ? ' (mandatory end)' : ''}`;
  }
  function updateCounts() {
    if (wordsEl) wordsEl.textContent = String(wordCount(state.markdown));
    // Display counter uses Unicode code points (chars().count() on the server), while
    // event-log diff offsets above intentionally remain UTF-16 code units per spec v1.
    if (charsEl) charsEl.textContent = String(Array.from(state.markdown).length);
    updateTarget();
    updateTimer();
  }
  function persist(statusText) {
    saveDraft(storageKey, state);
    setStatus(statusText || (wsReady ? 'Draft saved locally. Live connected.' : 'Draft saved locally (offline).'));
  }
  function pushLocalEvent(kind, payload) {
    const event = makeEvent(state.seq, nowMs(state.startedAt), kind, payload);
    state.seq += 1;
    state.events.push(event);
    return event;
  }
  function recordAcked(seq, tMs, payload, eventId, clientTsMs) {
    const event = { event_id: eventId || (crypto.randomUUID ? crypto.randomUUID() : String(Date.now()) + '-' + Math.random().toString(16).slice(2)), schema_version: LOG_VERSION, seq, t_ms: tMs, client_ts_ms: clientTsMs ?? null, kind: payload.type, payload };
    state.events.push(event);
    state.seq = Math.max(state.seq, seq + 1);
    persist('Saved locally. Live connected.');
  }
  function emitPayload(payload) {
    if (ws && wsReady && ws.readyState === WebSocket.OPEN) {
      const event_id = crypto.randomUUID ? crypto.randomUUID() : String(Date.now()) + '-' + Math.random().toString(16).slice(2);
      const client_ts_ms = nowMs(state.startedAt);
      pendingAcks.push({ payload, event_id, client_ts_ms });
      ws.send(JSON.stringify({ type: 'author_event', event_id, client_ts_ms, payload }));
      // Save markdown locally so text isn't lost if server rejects/disconnects.
      saveDraft(storageKey, state);
      return;
    }
    pushLocalEvent(payload.type, payload);
    persist('Draft saved locally (offline).');
  }

  function connectWs() {
    let reconnectDelay = 2000;
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const socket = new WebSocket(`${proto}//${location.host}/ws/live?log_id=${encodeURIComponent(logId)}`);
    ws = socket;
    socket.addEventListener('open', () => {
      socket.send(JSON.stringify({ type: 'hello', role: 'author' }));
      // Resend unacked events with their original event_id; server insert is
      // idempotent by (log_id, event_id), so retries cannot duplicate events.
      for (const p of pendingAcks) {
        socket.send(JSON.stringify({ type: 'author_event', event_id: p.event_id, client_ts_ms: p.client_ts_ms, payload: p.payload }));
      }
      wsReady = true;
      setStatus(pendingAcks.length > 0 ? `Live connected. Resyncing ${pendingAcks.length} pending event(s)…` : 'Live connected.');
    });
    socket.addEventListener('message', (ev) => {
      let msg;
      try { msg = JSON.parse(ev.data); } catch { return; }
      if (msg.type === 'hello_ack') {
        if (!syncedToServer && msg.last_seq < 0 && state.events.length > 0 && pendingAcks.length === 0) {
          // Server empty: upload local bootstrap/events as authoritative sequence.
          const toSend = state.events.map((e) => ({ payload: e.payload, event_id: e.event_id, client_ts_ms: e.client_ts_ms ?? e.t_ms })).filter((e) => e.payload);
          state.events = [];
          state.seq = 0;
          for (const item of toSend) {
            pendingAcks.push(item);
            socket.send(JSON.stringify({ type: 'author_event', event_id: item.event_id, client_ts_ms: item.client_ts_ms, payload: item.payload }));
          }
          syncedToServer = true;
          setStatus('Syncing local draft to server…');
        } else if (msg.last_seq >= 0) {
          syncedToServer = true;
          const expectedLocalSeq = msg.last_seq + 1;
          if (pendingAcks.length === 0 && state.events.length > 0 && state.seq !== expectedLocalSeq) {
            setStatus(`Live state diverged from this draft (server seq ${msg.last_seq}, local ${state.seq - 1}). Reload to resync.`);
            return;
          }
        }
        return;
      }
      if (msg.type === 'ack') {
        const pending = pendingAcks.shift();
        if (pending) recordAcked(msg.seq, msg.t_ms, pending.payload, pending.event_id, pending.client_ts_ms);
      } else if (msg.type === 'error') {
        // Drop rejected payload to keep ack queue aligned.
        pendingAcks.shift();
        setStatus(`Live error: ${msg.message}`);
      } else if (msg.type === 'spectators') {
        if (spectatorsEl) spectatorsEl.textContent = showSpectatorCount ? `Spectators: ${msg.count}` : 'Spectators: hidden';
      }
    });
    socket.addEventListener('open', () => { reconnectDelay = 2000; });
    socket.addEventListener('close', () => {
      if (ws === socket) { ws = null; wsReady = false; }
      // Keep pending payloads (not acked) and resend them on reconnect by event_id.
      const pending = pendingAcks.length;
      setStatus(pending > 0 ? `Live disconnected. Reconnecting… (${pending} pending)` : 'Live disconnected. Reconnecting…');
      setTimeout(connectWs, reconnectDelay);
      reconnectDelay = Math.min(reconnectDelay * 2, 30000);
    });
  }

  if (state.events.length === 0) {
    if (state.markdown.length > 0) {
      pushLocalEvent('text_insert', { type: 'text_insert', pos: 0, text: state.markdown });
      pushLocalEvent('cursor_move', { type: 'cursor_move', pos: utf16Len(state.markdown) });
    }
    persist('Draft saved locally.');
  }

  updateCounts();
  setStatus(restored ? 'Draft restored from this browser.' : 'Ready.');
  root.addEventListener('paste', (e) => {
    state.pendingPasteText = (e.clipboardData || window.clipboardData)?.getData('text') ?? null;
    state.pendingPasteUntil = Date.now() + 2000;
  });
  root.addEventListener('keydown', (e) => {
    const mod = e.metaKey || e.ctrlKey;
    if (!mod) return;
    const key = e.key.toLowerCase();
    if (key === 'z' && !e.shiftKey) {
      emitPayload({ type: 'history_undo' });
    } else if (key === 'y' || (key === 'z' && e.shiftKey)) {
      emitPayload({ type: 'history_redo' });
    }
  });

  connectWs();

  const editor = await Editor.make()
    .config((ctx) => {
      ctx.set(rootCtx, root);
      ctx.set(defaultValueCtx, state.markdown);
      ctx.get(listenerCtx)
        .markdownUpdated((_, markdown, prevMarkdown) => {
          if (!state.ready) {
            const prev = state.markdown;
            state.markdown = markdown;
            // Keep server/log baseline aligned with editor's initial serialization.
            if (!restored && state.events.length === 0 && prev !== markdown && markdown.length > 0) {
              pushLocalEvent('text_insert', { type: 'text_insert', pos: 0, text: markdown });
              saveDraft(storageKey, state);
            }
            updateCounts();
            return;
          }
          if (markdown === prevMarkdown) return;
          const diff = diffText(prevMarkdown, markdown);
          if (!diff) return;
          state.suppressSelectionEvents = true;
          const tMs = nowMs(state.startedAt);
          let textEvent = textEventFromDiff(state.seq, tMs, diff); // local shape for kind/payload
          const pasted = state.pendingPasteText;
          if (
            pasted !== null &&
            pasted.length > 0 &&
            Date.now() <= state.pendingPasteUntil &&
            (diff.inserted === pasted || diff.inserted.includes(pasted))
          ) {
            state.pendingPasteText = null;
            state.pendingPasteUntil = 0;
            textEvent = { payload: { type: 'text_paste', start: diff.start, end: diff.end, text: diff.inserted } };
          }
          emitPayload(textEvent.payload);
          const cursorPos = cursorPosAfterDiff(diff);
          emitPayload({ type: 'cursor_move', pos: cursorPos });
          state.lastCursorPos = cursorPos;
          state.lastSelection = null;
          state.markdown = markdown;
          updateCounts();
        })
        .selectionUpdated((ctx2, selection) => {
          if (!state.ready) return;
          if (state.suppressSelectionEvents) { state.suppressSelectionEvents = false; return; }
          try {
            const view = ctx2.get(editorViewCtx);
            const from = pmPosToMarkdownOffset(view.state, selection.from);
            const to = pmPosToMarkdownOffset(view.state, selection.to);
            if (from === to) {
              if (state.lastCursorPos === from && state.lastSelection === null) return;
              emitPayload({ type: 'cursor_move', pos: from });
              state.lastCursorPos = from; state.lastSelection = null;
            } else {
              const key = `${from}:${to}`;
              if (state.lastSelection === key) return;
              emitPayload({ type: 'selection_set', start: from, end: to });
              state.lastSelection = key; state.lastCursorPos = to;
            }
          } catch { /* best-effort */ }
        });
    })
    .use(commonmark)
    .use(history)
    .use(listener)
    .create();

  state.ready = true;
  updateTimer();
  setInterval(updateTimer, 1000);

  if (exportBtn) {
    exportBtn.addEventListener('click', () => {
      downloadJson('the-blank-page-event-log.json', { format: LOG_FORMAT, version: LOG_VERSION, events: state.events });
      setStatus('Event log exported.');
    });
  }

  if (clearBtn) {
    clearBtn.addEventListener('click', async () => {
      localStorage.removeItem(storageKey);
      state.markdown = ''; state.events = []; state.seq = 0; state.startedAt = Date.now();
      state.lastCursorPos = null; state.lastSelection = null;
      persist('Draft cleared locally.');
      updateCounts();
      await editor.destroy();
      window.location.reload();
    });
  }
}

main().catch((err) => {
  console.error(err);
  const statusEl = document.querySelector('#status');
  if (statusEl) statusEl.textContent = 'Editor failed to load.';
});
