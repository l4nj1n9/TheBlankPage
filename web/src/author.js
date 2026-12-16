import { Editor, rootCtx, defaultValueCtx, editorViewCtx } from '@milkdown/kit/core';
import { commonmark } from '@milkdown/kit/preset/commonmark';
import { history } from '@milkdown/kit/plugin/history';
import { listener, listenerCtx } from '@milkdown/kit/plugin/listener';
import '@milkdown/kit/prose/view/style/prosemirror.css';

const STORAGE_KEY = 'the-blank-page:draft:v1';
const LOG_FORMAT = 'the-blank-page.event-log';
const LOG_VERSION = 1;

function nowMs(startedAt) {
  return Math.max(0, Date.now() - startedAt);
}

function utf16Len(str) {
  return str.length;
}

function diffText(prev, next) {
  if (prev === next) return null;
  let start = 0;
  const prevLen = prev.length;
  const nextLen = next.length;
  while (start < prevLen && start < nextLen && prev[start] === next[start]) start += 1;
  let prevEnd = prevLen;
  let nextEnd = nextLen;
  while (prevEnd > start && nextEnd > start && prev[prevEnd - 1] === next[nextEnd - 1]) {
    prevEnd -= 1;
    nextEnd -= 1;
  }
  return { start, end: prevEnd, inserted: next.slice(start, nextEnd) };
}

function makeEvent(seq, tMs, kind, payload) {
  return { seq, t_ms: tMs, kind, payload };
}

function textEventFromDiff(seq, tMs, diff) {
  const hasDelete = diff.end > diff.start;
  const hasInsert = diff.inserted.length > 0;
  if (hasDelete && hasInsert) {
    return makeEvent(seq, tMs, 'text_replace', { type: 'text_replace', start: diff.start, end: diff.end, text: diff.inserted });
  }
  if (hasDelete) {
    return makeEvent(seq, tMs, 'text_delete', { type: 'text_delete', start: diff.start, end: diff.end });
  }
  return makeEvent(seq, tMs, 'text_insert', { type: 'text_insert', pos: diff.start, text: diff.inserted });
}

function cursorPosAfterDiff(diff) {
  return diff.start + diff.inserted.length;
}

function wordCount(text) {
  const trimmed = text.trim();
  if (!trimmed) return 0;
  return trimmed.split(/\s+/).length;
}

function loadDraft() {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const data = JSON.parse(raw);
    if (!data || typeof data.markdown !== 'string' || !Array.isArray(data.events)) return null;
    return data;
  } catch {
    return null;
  }
}

function saveDraft(state) {
  localStorage.setItem(STORAGE_KEY, JSON.stringify({
    version: 1,
    markdown: state.markdown,
    events: state.events,
    startedAt: state.startedAt,
  }));
}

function downloadJson(filename, obj) {
  const blob = new Blob([JSON.stringify(obj, null, 2)], { type: 'application/json' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

// Map a ProseMirror document position to a Markdown UTF-16 offset (best-effort for
// the supported subset: paragraphs, headings, blockquotes, bold, italic).
function pmPosToMarkdownOffset(viewState, pmPos) {
  const doc = viewState.doc;
  const target = Math.max(0, Math.min(pmPos, doc.content.size));
  let mdOffset = 0;
  let pmOffset = 0;
  let done = false;

  function addMd(n) { mdOffset += n; }
  function addPm(n) { pmOffset += n; }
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
        addMd(open.length);
        for (let i = 0; i < text.length; ) {
          if (atTarget()) { done = true; return; }
          const code = text.charCodeAt(i);
          const size = (code >= 0xD800 && code <= 0xDBFF) ? 2 : 1;
          addMd(size);
          addPm(size);
          i += size;
        }
        addMd(close.length);
        if (pmOffset === target) { done = true; }
      } else if (child.isLeaf) {
        if (atTarget()) { done = true; return; }
        addPm(child.nodeSize);
      } else if (child.content) {
        walkInline(child);
      }
    });
  }

  let blockIndex = 0;
  doc.forEach((block) => {
    if (done) return;
    if (blockIndex > 0) addMd(2); // paragraph separator
    if (pmOffset < target) addPm(1); // open block
    if (atTarget()) { done = true; return; }

    if (block.type.name === 'heading') {
      const level = block.attrs.level || 1;
      addMd(level + 1); // "#... "
      walkInline(block);
    } else if (block.type.name === 'blockquote') {
      let innerFirst = true;
      block.forEach((inner) => {
        if (done) return;
        if (!innerFirst) addMd(2);
        addMd(2); // "> "
        if (pmOffset < target) addPm(1);
        if (atTarget()) { done = true; return; }
        walkInline(inner);
        if (pmOffset < target) addPm(1);
        innerFirst = false;
      });
    } else {
      walkInline(block);
    }

    if (pmOffset < target) addPm(1); // close block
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
  if (!root) return;

  const restored = loadDraft();
  const state = {
    markdown: restored ? restored.markdown : '',
    events: restored ? restored.events.slice() : [],
    seq: restored && restored.events.length > 0 ? restored.events[restored.events.length - 1].seq + 1 : 0,
    startedAt: restored && typeof restored.startedAt === 'number' ? restored.startedAt : Date.now(),
    ready: false,
    lastCursorPos: null,
    lastSelection: null,
    suppressSelectionEvents: false,
  };

  function setStatus(text) { if (statusEl) statusEl.textContent = text; }
  function updateCounts() {
    if (wordsEl) wordsEl.textContent = String(wordCount(state.markdown));
    if (charsEl) charsEl.textContent = String(utf16Len(state.markdown));
  }
  function pushEvent(kind, payload) {
    const event = makeEvent(state.seq, nowMs(state.startedAt), kind, payload);
    state.seq += 1;
    state.events.push(event);
    return event;
  }
  function persist() {
    saveDraft(state);
    state.lastSaved = new Date();
    setStatus('Draft saved locally.');
  }

  if (state.events.length === 0) {
    pushEvent('session_start', { type: 'session_start' });
    if (state.markdown.length > 0) {
      pushEvent('text_insert', { type: 'text_insert', pos: 0, text: state.markdown });
      pushEvent('cursor_move', { type: 'cursor_move', pos: utf16Len(state.markdown) });
    }
    persist();
  }

  updateCounts();
  setStatus(restored ? 'Draft restored from this browser.' : 'Ready.');

  const editor = await Editor.make()
    .config((ctx) => {
      ctx.set(rootCtx, root);
      ctx.set(defaultValueCtx, state.markdown);
      ctx.get(listenerCtx)
        .markdownUpdated((_, markdown, prevMarkdown) => {
          if (!state.ready) {
            state.markdown = markdown;
            updateCounts();
            return;
          }
          if (markdown === prevMarkdown) return;
          const diff = diffText(prevMarkdown, markdown);
          if (!diff) return;

          state.suppressSelectionEvents = true;
          const tMs = nowMs(state.startedAt);
          const textEvent = textEventFromDiff(state.seq, tMs, diff);
          state.seq += 1;
          state.events.push(textEvent);

          const cursorPos = cursorPosAfterDiff(diff);
          pushEvent('cursor_move', { type: 'cursor_move', pos: cursorPos });
          state.lastCursorPos = cursorPos;
          state.lastSelection = null;

          state.markdown = markdown;
          updateCounts();
          persist();
        })
        .selectionUpdated((ctx2, selection) => {
          if (!state.ready) return;
          if (state.suppressSelectionEvents) {
            state.suppressSelectionEvents = false;
            return;
          }
          try {
            const view = ctx2.get(editorViewCtx);
            const from = pmPosToMarkdownOffset(view.state, selection.from);
            const to = pmPosToMarkdownOffset(view.state, selection.to);
            if (from === to) {
              if (state.lastCursorPos === from && state.lastSelection === null) return;
              pushEvent('cursor_move', { type: 'cursor_move', pos: from });
              state.lastCursorPos = from;
              state.lastSelection = null;
            } else {
              const key = `${from}:${to}`;
              if (state.lastSelection === key) return;
              pushEvent('selection_set', { type: 'selection_set', start: from, end: to });
              state.lastSelection = key;
              state.lastCursorPos = to;
            }
            persist();
          } catch {
            // Best-effort mapping; ignore selection events that cannot be mapped.
          }
        });
    })
    .use(commonmark)
    .use(history)
    .use(listener)
    .create();

  state.ready = true;

  if (exportBtn) {
    exportBtn.addEventListener('click', () => {
      downloadJson('the-blank-page-event-log.json', {
        format: LOG_FORMAT,
        version: LOG_VERSION,
        events: state.events,
      });
      setStatus('Event log exported.');
    });
  }

  if (clearBtn) {
    clearBtn.addEventListener('click', async () => {
      localStorage.removeItem(STORAGE_KEY);
      state.markdown = '';
      state.events = [];
      state.seq = 0;
      state.startedAt = Date.now();
      state.lastCursorPos = null;
      state.lastSelection = null;
      pushEvent('session_start', { type: 'session_start' });
      persist();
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
