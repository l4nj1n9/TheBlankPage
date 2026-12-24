import { Editor, rootCtx, defaultValueCtx, editorViewCtx, editorViewOptionsCtx, parserCtx } from '@milkdown/kit/core';
import { commonmark } from '@milkdown/kit/preset/commonmark';
import { listener, listenerCtx } from '@milkdown/kit/plugin/listener';
import { TextSelection } from '@milkdown/kit/prose/state';
import '@milkdown/kit/prose/view/style/prosemirror.css';
import { ReplayEngine, emptyState } from './replay-engine.js';

const SPEEDS = [0.5, 1, 2, 4];
const params = new URLSearchParams(location.search);
const logId = params.get('log_id') || 'live';
const initialTms = params.has('t_ms') ? Number(params.get('t_ms')) : null;

function clamp(n, min, max) { return Math.max(min, Math.min(max, n)); }

function fmtTime(ms) {
  const total = Math.max(0, Math.floor(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

function markdownOffsetToPmPos(doc, mdTarget) {
  // Best-effort inverse of the editor mapping for supported subset.
  let mdOffset = 0;
  let pmOffset = 0;
  let done = false;

  function atTarget() { return mdOffset >= mdTarget; }

  function walkInline(node) {
    node.forEach((child) => {
      if (done) return;
      if (child.isText) {
        const text = child.text || '';
        const hasStrong = child.marks.some((m) => m.type.name === 'strong');
        const hasEm = child.marks.some((m) => m.type.name === 'em' || m.type.name === 'italic');
        const open = (hasStrong ? '**' : '') + (hasEm ? '*' : '');
        const close = (hasEm ? '*' : '') + (hasStrong ? '**' : '');
        // open
        if (mdOffset + open.length > mdTarget) { done = true; return; }
        mdOffset += open.length;
        for (let i = 0; i < text.length; ) {
          if (mdOffset >= mdTarget) { done = true; return; }
          const code = text.charCodeAt(i);
          const size = (code >= 0xD800 && code <= 0xDBFF) ? 2 : 1;
          mdOffset += size;
          pmOffset += size;
          i += size;
        }
        if (mdOffset + close.length > mdTarget) { /* target inside close markers */ done = true; return; }
        mdOffset += close.length;
      } else if (child.isLeaf) {
        if (mdOffset >= mdTarget) { done = true; return; }
        pmOffset += child.nodeSize;
      } else if (child.content) {
        walkInline(child);
      }
    });
  }

  let blockIndex = 0;
  doc.forEach((block) => {
    if (done) return;
    if (blockIndex > 0) {
      if (mdOffset + 2 > mdTarget) { done = true; return; }
      mdOffset += 2;
    }
    pmOffset += 1; // open block
    if (mdOffset >= mdTarget) { done = true; return; }

    if (block.type.name === 'heading') {
      const level = block.attrs.level || 1;
      const prefix = level + 1;
      if (mdOffset + prefix > mdTarget) { done = true; return; }
      mdOffset += prefix;
      walkInline(block);
    } else if (block.type.name === 'blockquote') {
      let innerFirst = true;
      block.forEach((inner) => {
        if (done) return;
        if (!innerFirst) {
          if (mdOffset + 2 > mdTarget) { done = true; return; }
          mdOffset += 2;
        }
        if (mdOffset + 2 > mdTarget) { done = true; return; }
        mdOffset += 2; // "> "
        pmOffset += 1;
        if (mdOffset >= mdTarget) { done = true; return; }
        walkInline(inner);
        pmOffset += 1;
        innerFirst = false;
      });
    } else {
      walkInline(block);
    }

    pmOffset += 1; // close block
    blockIndex += 1;
  });

  return clamp(pmOffset, 0, doc.content.size);
}

async function main() {
  const root = document.querySelector('#viewer');
  const fileInput = document.querySelector('#log-file');
  const playBtn = document.querySelector('#play-pause');
  const speedBtn = document.querySelector('#speed');
  const timeline = document.querySelector('#timeline');
  const timeLabel = document.querySelector('#time-label');
  const statusEl = document.querySelector('#status');
  if (!root) return;

  let engine = null;
  let playing = false;
  let speedIndex = 1;
  let currentTimeMs = 0;
  let lastFrame = null;
  let lastRenderedText = null;
  let lastPersistAt = 0;
  let editor = null;
  let ready = false;

  function setStatus(msg) { if (statusEl) statusEl.textContent = msg; }
  function setPlayLabel() { if (playBtn) playBtn.textContent = playing ? 'Pause' : 'Play'; }
  function setSpeedLabel() { if (speedBtn) speedBtn.textContent = `${SPEEDS[speedIndex]}×`; }

  function syncControls() {
    const duration = engine ? engine.durationMs : 0;
    if (timeline) {
      timeline.max = String(duration);
      timeline.value = String(currentTimeMs);
      timeline.disabled = !engine;
    }
    if (timeLabel) timeLabel.textContent = `${fmtTime(currentTimeMs)} / ${fmtTime(duration)}`;
    if (playBtn) playBtn.disabled = !engine;
    if (speedBtn) speedBtn.disabled = !engine;
  }

  function setSelectionFromState(view, state) {
    try {
      const doc = view.state.doc;
      const from = markdownOffsetToPmPos(doc, state.cursor);
      const to = state.selection ? markdownOffsetToPmPos(doc, state.selection.end) : from;
      const anchor = state.selection ? markdownOffsetToPmPos(doc, state.selection.start) : from;
      const sel = TextSelection.create(doc, clamp(anchor, 0, doc.content.size), clamp(to, 0, doc.content.size));
      const tr = view.state.tr.setSelection(sel);
      view.dispatch(tr);
    } catch {
      // best-effort
    }
  }

  function renderState(state) {
    if (!editor || !ready) return;
    if (state.text !== lastRenderedText) {
      editor.action((ctx) => {
        const view = ctx.get(editorViewCtx);
        const parser = ctx.get(parserCtx);
        const doc = parser(state.text || '') ;
        if (!doc) return;
        const tr = view.state.tr.replaceWith(0, view.state.doc.content.size, doc.content);
        view.dispatch(tr);
        lastRenderedText = state.text;
        setSelectionFromState(view, state);
      });
    } else {
      editor.action((ctx) => {
        const view = ctx.get(editorViewCtx);
        setSelectionFromState(view, state);
      });
    }
  }

  function renderAtTime(ms) {
    if (!engine) return;
    currentTimeMs = clamp(ms, 0, engine.durationMs);
    const idx = engine.indexAtTime(currentTimeMs);
    const state = idx >= 0 ? engine.stateAt(idx) : engine.stateAt(-1);
    renderState(state);
    syncControls();
    const now = Date.now();
    if (!playing || now - lastPersistAt >= 500) {
      lastPersistAt = now;
      try {
        localStorage.setItem(`the-blank-page:replay-position:${logId}`, String(currentTimeMs));
      } catch (_) { /* storage optional */ }
    }
  }

  function tick(ts) {
    if (!playing || !engine) return;
    if (lastFrame == null) lastFrame = ts;
    const delta = ts - lastFrame;
    lastFrame = ts;
    currentTimeMs = clamp(currentTimeMs + delta * SPEEDS[speedIndex], 0, engine.durationMs);
    renderAtTime(currentTimeMs);
    if (currentTimeMs >= engine.durationMs) {
      playing = false;
      setPlayLabel();
      setStatus('End of replay.');
      return;
    }
    requestAnimationFrame(tick);
  }

  function start() {
    if (!engine) return;
    if (currentTimeMs >= engine.durationMs) currentTimeMs = 0;
    playing = true;
    lastFrame = null;
    setPlayLabel();
    setStatus('Playing.');
    requestAnimationFrame(tick);
  }

  function pause() {
    playing = false;
    lastFrame = null;
    setPlayLabel();
    setStatus('Paused.');
  }

  editor = await Editor.make()
    .config((ctx) => {
      ctx.set(rootCtx, root);
      ctx.set(defaultValueCtx, '');
      ctx.update(editorViewOptionsCtx, (prev) => ({
        ...prev,
        editable: () => false,
      }));
    })
    .use(commonmark)
    .create();

  ready = true;
  setStatus('Load an event log JSON to start replay.');
  syncControls();

  if (fileInput) {
    fileInput.addEventListener('change', async (e) => {
      const file = e.target.files && e.target.files[0];
      if (!file) return;
      try {
        const text = await file.text();
        const log = JSON.parse(text);
        if (log.format !== 'the-blank-page.event-log' || (log.version !== 1 && log.version !== 2)) {
          throw new Error('Unsupported log format/version');
        }
        engine = new ReplayEngine(log.events || [], 200);
        let savedTms = 0;
        try { savedTms = Number(localStorage.getItem(`the-blank-page:replay-position:${logId}`)) || 0; } catch (_) {}
        currentTimeMs = initialTms != null && !Number.isNaN(initialTms) ? clamp(initialTms, 0, engine.durationMs) : clamp(savedTms, 0, engine.durationMs);
        lastRenderedText = null;
        pause();
        renderAtTime(currentTimeMs);
        setStatus(`Loaded ${engine.events.length} events.`);
      } catch (err) {
        console.error(err);
        engine = null;
        pause();
        setStatus(`Could not load log: ${err.message}`);
        syncControls();
      }
    });
  }

  if (playBtn) {
    playBtn.addEventListener('click', () => {
      if (!engine) return;
      if (playing) pause(); else start();
    });
  }

  const liveBtn = document.querySelector('#live');
  let liveWs = null;
  let liveEvents = [];
  let liveLastSeq = -1;
  let liveBaseState = null;
  let liveBaseSeq = -1;
  let liveFollowing = true;

  async function preloadSnapshot() {
    if (liveLastSeq !== -1) return; // only on first load
    try {
      const res = await fetch(`/api/logs/${encodeURIComponent(logId)}/snapshot`);
      if (res.ok) {
        const snap = await res.json();
        if (snap && typeof snap.seq === 'number' && typeof snap.text === 'string') {
          liveBaseState = { text: snap.text, cursor: snap.text.length, selection: null };
          liveBaseSeq = snap.seq;
          liveLastSeq = snap.seq;
        }
      }
    } catch (_) { /* snapshot optional */ }

    // Load events (after snapshot if any) so text appears even before WS catchup.
    try {
      const from = liveLastSeq >= 0 ? liveLastSeq + 1 : 0;
      const evRes = await fetch(`/api/logs/${encodeURIComponent(logId)}/events?from_seq=${from}`);
      if (evRes.ok) {
        const data = await evRes.json();
        const events = Array.isArray(data) ? data : (data.events || []);
        for (const e of events) {
          if (typeof e.seq === 'number' && e.seq > liveLastSeq) {
            liveEvents.push(e);
            liveLastSeq = e.seq;
          }
        }
      }
    } catch (_) { /* events optional */ }

    try {
      engine = new ReplayEngine(liveEvents, 200, liveBaseState, liveBaseSeq);
      renderAtTime(engine.durationMs);
      const cur = engine.stateAt(engine.indexAtTime(engine.durationMs));
      setStatus(`Loaded ${liveEvents.length} events (seq ${liveLastSeq}), ${cur.text.length} chars.`);
    } catch (err) {
      console.warn('Snapshot replay failed, retrying full replay', err);
      await refetchFullReplay();
    }
  }

  async function refetchFullReplay() {
    try {
      const evRes = await fetch(`/api/logs/${encodeURIComponent(logId)}/events?from_seq=0`);
      if (!evRes.ok) return;
      const data = await evRes.json();
      const events = Array.isArray(data) ? data : (data.events || []);
      liveEvents = events.filter(e => typeof e.seq === 'number');
      liveLastSeq = liveEvents.length ? liveEvents[liveEvents.length - 1].seq : -1;
      liveBaseState = null;
      liveBaseSeq = -1;
      try {
        engine = new ReplayEngine(liveEvents, 200, null, -1);
      } catch (err) {
        console.warn('Strict full replay failed, skipping bad events', err);
        engine = new ReplayEngine(liveEvents, 200, null, -1, { skipBadEvents: true });
      }
      renderAtTime(engine.durationMs);
      const cur = engine.stateAt(engine.indexAtTime(engine.durationMs));
      const skipped = engine.skippedEvents?.length ? ` (${engine.skippedEvents.length} skipped bad events)` : '';
      setStatus(`Recovered full replay: ${liveEvents.length} events, ${cur.text.length} chars.${skipped}`);
    } catch (err) {
      console.error('Full replay recovery failed', err);
      setStatus(`Replay error: ${err.message}`);
    }
  }

  async function connectLive() {
    if (liveWs) { try { liveWs.close(); } catch {} }
    const proto = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const ws = new WebSocket(`${proto}//${location.host}/ws/live?log_id=${encodeURIComponent(logId)}`);
    liveWs = ws;
    ws.addEventListener('open', () => {
      ws.send(JSON.stringify({ type: 'hello', role: 'spectator', last_seq: liveLastSeq }));
      setStatus('Live connected. Waiting for events…');
      if (liveBtn) liveBtn.textContent = 'Live (connected)';
    });
    ws.addEventListener('message', (ev) => {
      let msg;
      try { msg = JSON.parse(ev.data); } catch { return; }
      if (msg.type === 'event' && msg.event) {
        const e = msg.event;
        if (e.seq <= liveLastSeq) return;
        liveEvents.push(e);
        liveLastSeq = e.seq;
        try {
          engine = new ReplayEngine(liveEvents, 200, liveBaseState, liveBaseSeq);
          if (liveFollowing) {
            currentTimeMs = engine.durationMs;
            renderAtTime(currentTimeMs);
          } else {
            syncControls();
          }
          const cur = engine.stateAt(engine.indexAtTime(engine.durationMs));
          setStatus(`Live: ${liveEvents.length} events (seq ${liveLastSeq}), ${cur.text.length} chars.`);
        } catch (err) {
          console.error('Replay apply error', err, e);
          // Try without snapshot base first.
          try {
            engine = new ReplayEngine(liveEvents, 200, null, -1);
            liveBaseState = null;
            liveBaseSeq = -1;
            if (liveFollowing) { currentTimeMs = engine.durationMs; renderAtTime(currentTimeMs); }
            else { syncControls(); }
            const cur = engine.stateAt(engine.indexAtTime(engine.durationMs));
            setStatus(`Live (recovered): ${liveEvents.length} events (seq ${liveLastSeq}), ${cur.text.length} chars.`);
          } catch (_) {
            setStatus(`Live: ${liveEvents.length} events (seq ${liveLastSeq}) — render error: ${err.message}. Recovering…`);
            refetchFullReplay();
          }
        }
      } else if (msg.type === 'error') {
        setStatus(`Live error: ${msg.message}`);
      } else if (msg.type === 'spectators') {
        const cur3 = engine ? engine.stateAt(Math.max(-1, engine.indexAtTime(engine.durationMs))) : (liveBaseState || {text:''});
        const chars = (cur3 && typeof cur3.text === 'string') ? cur3.text.length : 0;
        setStatus(`Live: ${liveEvents.length} events (seq ${liveLastSeq}), ${chars} chars. Spectators: ${msg.count}`);
      }
    });
    ws.addEventListener('close', () => {
      if (liveWs === ws) liveWs = null;
      if (liveBtn) liveBtn.textContent = 'Reconnect live';
      setStatus('Live disconnected. Reconnecting…');
      setTimeout(connectLive, 2000);
    });
  }

  if (liveBtn) {
    liveBtn.addEventListener('click', () => {
      liveFollowing = true;
      connectLive();
    });
  }

  if (params.get('log_id')) {
    liveFollowing = true;
    preloadSnapshot().then(() => connectLive());
  }

  if (speedBtn) {
    speedBtn.addEventListener('click', () => {
      speedIndex = (speedIndex + 1) % SPEEDS.length;
      setSpeedLabel();
    });
  }

  if (timeline) {
    timeline.addEventListener('input', () => {
      if (!engine) return;
      const wasPlaying = playing;
      if (wasPlaying) pause();
      renderAtTime(Number(timeline.value));
      setStatus('Scrubbing.');
      // remain paused after scrub; user can press play
    });
  }

  setSpeedLabel();
  setPlayLabel();
}

main().catch((err) => {
  console.error(err);
  const statusEl = document.querySelector('#status');
  if (statusEl) statusEl.textContent = 'Replay failed to load.';
});
