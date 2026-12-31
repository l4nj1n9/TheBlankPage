/*
 * The Blank Page — canonical Markdown subset renderer, offset map and SEC counts.
 *
 * Zero-dependency classic script. Attaches `globalThis.TbpMarkdown`.
 * Rust reference implementation: src/markdown.rs (cross-checked via Boa in tests).
 *
 * Supported subset ONLY (AUTHORING_AND_REPLAY.md §2; NOT CommonMark):
 * - ATX headings `# ` .. `###### ` at exact line start (column 0).
 * - Bold `**text**`, italic `*text*`, strikethrough `~~text~~`.
 * - Unordered list items `- ` or `* ` at line start (grouped into `<ul>`).
 * - Ordered list items `<ASCII digits>. ` at line start (grouped into `<ol>`).
 * - Blockquote lines `> ` (or bare `>`) at line start (grouped into `<blockquote>`,
 *   lines separated by `<br>`).
 * - Horizontal rule: line whose whitespace-trimmed content is exactly `---` (`<hr>`).
 * - Other non-blank lines: paragraphs (consecutive paragraph lines grouped into one
 *   `<p>`, separated by `<br>`). Blank lines separate blocks.
 *
 * NOT supported (rendered as escaped literal text): links, images, inline code,
 * fenced code blocks, tables, raw/embedded HTML. All text is HTML-escaped
 * (`& < > " '`).
 *
 * Inline rules (§3):
 * - Spans never cross `\n` and never nest: a matched span's inner content is literal.
 * - Priority at a position: `**` bold, `~~` strike, `*` italic (single `*` not part
 *   of `**`).
 * - Opener must be immediately followed by a non-whitespace character.
 * - Closer must be immediately preceded by a non-whitespace character; first valid
 *   closer wins.
 * - Incomplete delimiters remain literal text (and remain editable in canonical text).
 * - Hidden delimiters have zero rendered width. Committed formatted spans therefore
 *   display without markers; their markers are never edited in place (§3).
 *
 * Offset map (§3, §8):
 * - Canonical offsets are UTF-16 code-unit offsets (JS string indices).
 * - `plainText` = rendered text lines (delimiters removed, `<hr>` and blank lines
 *   excluded) joined by a single `\n`. Every non-blank, non-`<hr>` source line emits
 *   one rendered line.
 * - `segments` is a contiguous, ordered cover of canonical `[0, textLength]`:
 *     `{ u0, u1, r0, r1 }` with linear (slope 1, visible text or `\n`) or constant
 *     (slope 0, hidden syntax) mapping.
 * - `mapU16ToRendered(u)` and `mapRenderedToU16(r)` are mutual inverses on visible
 *   positions and monotonic everywhere; mapping never splits surrogate pairs when
 *   given valid boundaries.
 *
 * SEC counts (§12):
 * - Counted on rendered text (`plainText`), excluding Markdown delimiters and list/
 *   heading/quote prefixes.
 * - Line breaks (`\n` separators between rendered lines) count as characters.
 * - Units: Unicode code points (Unicode scalar values, not UTF-16 units, documented
 *   per §12 for exact browser/server determinism).
 * - Whitespace = Unicode White_Space property (`\t \n \v \f \r` U+0020 U+0085 U+00A0
 *   U+1680 U+2000..U+200A U+2028 U+2029 U+202F U+205F U+3000), NOT including U+FEFF.
 * - `secWithSpaces` = all code points of `plainText`; `secWithoutSpaces` = code
 *   points that are not White_Space.
 * - `words` = words of rendered text using Western rule: maximal runs of Unicode
 *   `Alphabetic`/`Number` characters, with `'` or `’` allowed inside a run only when
 *   immediately followed by another Alphabetic/Number character (`l'amour` = 1 word,
 *   `rock'n'roll` = 1 word, hyphenated words count as 2 words).
 * - Also exposes `canonicalSplitWords` (`split_whitespace`-equivalent) and
 *   `canonicalNonWhitespace` (non-whitespace code points of canonical Markdown) so
 *   target gauges using `TargetKind` semantics stay consistent with the server.
 */
(function (root) {
  'use strict';

  // Exact Unicode White_Space set (matches Rust char::is_whitespace).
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

  function isWsCharAt(text, idx) {
    if (idx < 0 || idx >= text.length) return false;
    return isWsCodePoint(text.charCodeAt(idx));
  }

  function isWsStr(ch) {
    return ch.length > 0 && isWsCodePoint(ch.codePointAt(0));
  }

  function trimWs(s) {
    let a = 0;
    let b = s.length;
    while (a < b) {
      const cp = s.codePointAt(a);
      if (!isWsCodePoint(cp)) break;
      a += cp > 0xffff ? 2 : 1;
    }
    while (b > a) {
      // Find last code point start.
      let p = b - 1;
      if (p > a && s.charCodeAt(p) >= 0xdc00 && s.charCodeAt(p) <= 0xdfff) {
        const q = p - 1;
        if (s.charCodeAt(q) >= 0xd800 && s.charCodeAt(q) <= 0xdbff) p = q;
      }
      const cp = s.codePointAt(p);
      if (!isWsCodePoint(cp)) break;
      b = p;
    }
    return s.slice(a, b);
  }

  function escapeHtml(s) {
    return s
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  // Cached Unicode property regexes (supported by modern browsers and Boa).
  const alphaNumRe = /[\p{Alphabetic}\p{Number}]/u;

  // Count Western words on a plain (rendered) string, iterating code points.
  function countWesternWords(plain) {
    const cps = Array.from(plain);
    let n = 0;
    let inWord = false;
    for (let i = 0; i < cps.length; i++) {
      const ch = cps[i];
      const alnum = alphaNumRe.test(ch);
      if (alnum) {
        if (!inWord) {
          n += 1;
          inWord = true;
        }
      } else if ((ch === "'" || ch === '’') && inWord) {
        const next = i + 1 < cps.length ? cps[i + 1] : null;
        const nextAlnum = next !== null && alphaNumRe.test(next);
        if (!nextAlnum) inWord = false;
        // Otherwise apostrophe stays inside the current word.
      } else {
        inWord = false;
      }
    }
    return n;
  }

  // Split whitespace like Rust str::split_whitespace() (Unicode White_Space).
  function splitWhitespaceCount(s) {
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

  function countNonWhitespaceCodePoints(s) {
    let count = 0;
    for (const ch of s) {
      if (!isWsCodePoint(ch.codePointAt(0))) count += 1;
    }
    return count;
  }

  // Find closer for a delimiter token starting after opener `u` (exclusive of opener).
  // kind: 'bold' | 'italic' | 'strike'
  function findInlineSpan(text, cs, ce, u) {
    if (u >= ce) return null;
    if (u + 1 < ce && text.charCodeAt(u) === 0x2a && text.charCodeAt(u + 1) === 0x2a) {
      // Bold `**`: opener followed by non-ws.
      if (u + 2 >= ce || isWsCharAt(text, u + 2)) return null;
      for (let j = u + 3; j + 1 < ce; j++) {
        if (text.charCodeAt(j) === 0x2a && text.charCodeAt(j + 1) === 0x2a) {
          if (!isWsCharAt(text, j - 1)) {
            return { u1: u + 2, u2: j, end: j + 2, b: true, i: false, s: false };
          }
        }
      }
      return null;
    }
    if (u + 1 < ce && text.charCodeAt(u) === 0x7e && text.charCodeAt(u + 1) === 0x7e) {
      // Strike `~~`.
      if (u + 2 >= ce || isWsCharAt(text, u + 2)) return null;
      for (let j = u + 3; j + 1 < ce; j++) {
        if (text.charCodeAt(j) === 0x7e && text.charCodeAt(j + 1) === 0x7e) {
          if (!isWsCharAt(text, j - 1)) {
            return { u1: u + 2, u2: j, end: j + 2, b: false, i: false, s: true };
          }
        }
      }
      return null;
    }
    if (text.charCodeAt(u) === 0x2a) {
      // Single `*` italic: not preceded by `*`, next char not `*` and non-ws.
      if (u > cs && text.charCodeAt(u - 1) === 0x2a) return null;
      if (u + 1 >= ce || text.charCodeAt(u + 1) === 0x2a || isWsCharAt(text, u + 1)) return null;
      for (let j = u + 2; j < ce; j++) {
        if (text.charCodeAt(j) === 0x2a) {
          const prevStar = text.charCodeAt(j - 1) === 0x2a;
          const nextStar = j + 1 < ce && text.charCodeAt(j + 1) === 0x2a;
          if (!isWsCharAt(text, j - 1) && !prevStar && !nextStar) {
            return { u1: u + 1, u2: j, end: j + 1, b: false, i: true, s: false };
          }
        }
      }
      return null;
    }
    return null;
  }

  // Parse inline content [cs, ce) of ONE line into leaves. Each leaf satisfies:
  //   text.slice(leaf.u0, leaf.u1) === leafText, and leaf has no hidden delimiters.
  function parseInlineLeaves(text, cs, ce) {
    const leaves = [];
    let runStart = cs;
    let u = cs;
    while (u < ce) {
      const sp = findInlineSpan(text, cs, ce, u);
      if (sp) {
        if (runStart < u) {
          leaves.push({ u0: runStart, u1: u, b: false, i: false, s: false });
        }
        leaves.push({ u0: sp.u1, u1: sp.u2, b: sp.b, i: sp.i, s: sp.s });
        u = sp.end;
        runStart = u;
      } else {
        const cp = text.codePointAt(u);
        u += cp > 0xffff ? 2 : 1;
      }
    }
    if (runStart < ce) {
      leaves.push({ u0: runStart, u1: ce, b: false, i: false, s: false });
    }
    return leaves;
  }

  function classifyLine(line, start, end) {
    const trimmed = trimWs(line);
    if (trimmed === '---') {
      return { type: 'hr', contentStart: end, contentEnd: end };
    }
    if (trimmed.length === 0) {
      return { type: 'blank', contentStart: end, contentEnd: end };
    }
    // Headings 1..6.
    for (let level = 1; level <= 6; level++) {
      let hashes = true;
      for (let k = 0; k < level; k++) {
        if (line.charCodeAt(k) !== 0x23) {
          hashes = false;
          break;
        }
      }
      if (hashes && line.length > level && line.charCodeAt(level) === 0x20) {
        const cs = start + level + 1;
        return { type: 'heading', level: level, contentStart: cs, contentEnd: end };
      }
    }
    if (line.length >= 2) {
      const c0 = line.charCodeAt(0);
      const c1 = line.charCodeAt(1);
      if ((c0 === 0x2d || c0 === 0x2a) && c1 === 0x20) {
        return {
          type: 'ul',
          contentStart: start + 2,
          contentEnd: end,
        };
      }
      if (c0 === 0x3e && c1 === 0x20) {
        return {
          type: 'blockquote',
          contentStart: start + 2,
          contentEnd: end,
        };
      }
    }
    if (line.length === 1 && line.charCodeAt(0) === 0x3e) {
      return { type: 'blockquote', contentStart: end, contentEnd: end };
    }
    // Ordered list: >=1 ASCII digit followed by ". ".
    let k = 0;
    while (k < line.length) {
      const cc = line.charCodeAt(k);
      if (cc >= 0x30 && cc <= 0x39) k += 1;
      else break;
    }
    if (k >= 1 && k + 1 < line.length && line.charCodeAt(k) === 0x2e && line.charCodeAt(k + 1) === 0x20) {
      return {
        type: 'ol',
        contentStart: start + k + 2,
        contentEnd: end,
      };
    }
    return { type: 'paragraph', contentStart: start, contentEnd: end };
  }

  /**
   * Parse canonical Markdown into full document model (blocks, leaves, plainText,
   * contiguous offset-map segments). Pure; identical to Rust markdown::parse_model.
   */
  function parseModel(text) {
    if (typeof text !== 'string') text = String(text == null ? '' : text);
    const rawLines = [];
    let pos = 0;
    while (true) {
      const nl = text.indexOf('\n', pos);
      if (nl === -1) {
        rawLines.push({ start: pos, end: text.length });
        break;
      }
      rawLines.push({ start: pos, end: nl });
      pos = nl + 1;
    }

    // Build flat line models (only non-blank, non-hr lines emit a rendered plain line).
    const lineModels = [];
    const plainParts = [];
    const plainLineIdx = []; // indices into lineModels that emit a plain line

    for (let i = 0; i < rawLines.length; i++) {
      const rl = rawLines[i];
      const lineStr = text.slice(rl.start, rl.end);
      const cls = classifyLine(lineStr, rl.start, rl.end);
      const lm = {
        type: cls.type,
        level: cls.level || 0,
        lineStart: rl.start,
        lineEnd: rl.end,
        cs: cls.contentStart,
        ce: cls.contentEnd,
        leaves: [],
        plain: '',
        r0: 0,
        r1: 0,
      };
      if (cls.type !== 'blank' && cls.type !== 'hr') {
        lm.leaves = parseInlineLeaves(text, lm.cs, lm.ce);
        let plain = '';
        for (let j = 0; j < lm.leaves.length; j++) {
          plain += text.slice(lm.leaves[j].u0, lm.leaves[j].u1);
        }
        lm.plain = plain;
        plainLineIdx.push(lineModels.length);
        plainParts.push(plain);
      }
      lineModels.push(lm);
    }

    // Compute plainText and r0/r1 for emitting lines efficiently.
    const plainText = plainParts.join('\n');
    let rCursor = 0;
    for (let i = 0; i < lineModels.length; i++) {
      const lm = lineModels[i];
      if (lm.type === 'blank' || lm.type === 'hr') continue;
      lm.r0 = rCursor;
      rCursor += lm.plain.length;
      lm.r1 = rCursor;
      rCursor += 1; // slot for '\n' separator in plainText (unused after last line)
    }

    // Build contiguous canonical segments covering [0, text.length].
    const segments = [];
    function pushSeg(u0, u1, r0, r1) {
      if (u1 > u0) {
        segments.push({ u0: u0, u1: u1, r0: r0, r1: r1 });
      }
    }

    // Group lineModels into blocks.
    const blocks = [];
    let cur = null;
    function flushCur() {
      if (cur) {
        blocks.push(cur);
        cur = null;
      }
    }

    if (plainLineIdx.length === 0) {
      pushSeg(0, text.length, 0, 0);
    } else {
      let firstLm = lineModels[plainLineIdx[0]];
      pushSeg(0, firstLm.cs, 0, 0);

      for (let m = 0; m < plainLineIdx.length; m++) {
        const lm = lineModels[plainLineIdx[m]];
        // Segments inside this line: gaps + leaves covering [lm.cs, lm.ce).
        let uPrev = lm.cs;
        let rPrev = lm.r0;
        for (let j = 0; j < lm.leaves.length; j++) {
          const leaf = lm.leaves[j];
          pushSeg(uPrev, leaf.u0, rPrev, rPrev); // hidden delimiters before leaf
          pushSeg(leaf.u0, leaf.u1, rPrev, rPrev + (leaf.u1 - leaf.u0));
          rPrev += leaf.u1 - leaf.u0;
          uPrev = leaf.u1;
          // Compute exact leaf r0/r1 into leaf for rendering convenience.
          leaf.r0 = rPrev - (leaf.u1 - leaf.u0);
          leaf.r1 = rPrev;
        }
        pushSeg(uPrev, lm.ce, rPrev, rPrev); // trailing hidden delimiters

        // Gap to next emitting line (or end of document).
        const nextIdx = m + 1 < plainLineIdx.length ? plainLineIdx[m + 1] : -1;
        if (nextIdx !== -1) {
          const nextLm = lineModels[nextIdx];
          // Canonical `\n` right after line lm (`lm.ce` .. `lm.ce + 1`) maps to `\n` in plainText.
          pushSeg(lm.ce, lm.ce + 1, lm.r1, lm.r1 + 1);
          // Everything between that `\n` and next line content start is hidden syntax/blank lines.
          pushSeg(lm.ce + 1, nextLm.cs, lm.r1 + 1, lm.r1 + 1);
        } else {
          pushSeg(lm.ce, text.length, lm.r1, lm.r1);
        }
      }
    }

    // Verify/assign leaf r0/r1 safely for non-emitting lines (none) and blocks.
    for (let i = 0; i < lineModels.length; i++) {
      const lm = lineModels[i];
      if (lm.type === 'blank' || lm.type === 'hr') {
        lm.plain = '';
        lm.r0 = 0;
        lm.r1 = 0;
      }
      // Group into blocks.
      switch (lm.type) {
        case 'heading':
          flushCur();
          blocks.push({ kind: 'heading', level: lm.level, line: lm });
          break;
        case 'hr':
          flushCur();
          blocks.push({ kind: 'hr' });
          break;
        case 'paragraph':
          if (!cur || cur.kind !== 'p') {
            flushCur();
            cur = { kind: 'p', lines: [] };
          }
          cur.lines.push(lm);
          break;
        case 'ul':
          if (!cur || cur.kind !== 'ul') {
            flushCur();
            cur = { kind: 'ul', items: [] };
          }
          cur.items.push(lm);
          break;
        case 'ol':
          if (!cur || cur.kind !== 'ol') {
            flushCur();
            cur = { kind: 'ol', items: [] };
          }
          cur.items.push(lm);
          break;
        case 'blockquote':
          if (!cur || cur.kind !== 'blockquote') {
            flushCur();
            cur = { kind: 'blockquote', lines: [] };
          }
          cur.lines.push(lm);
          break;
        default:
          // blank lines break current block group
          flushCur();
          break;
      }
    }
    flushCur();

    return {
      textLength: text.length,
      plainText: plainText,
      segments: segments,
      blocks: blocks,
    };
  }

  function renderInlineHtml(text, line) {
    let out = '';
    for (let j = 0; j < line.leaves.length; j++) {
      const leaf = line.leaves[j];
      const content = escapeHtml(text.slice(leaf.u0, leaf.u1));
      if (leaf.b) out += '<strong>' + content + '</strong>';
      else if (leaf.i) out += '<em>' + content + '</em>';
      else if (leaf.s) out += '<del>' + content + '</del>';
      else out += content;
    }
    return out;
  }

  function renderHtml(text) {
    const model = parseModel(text);
    const parts = [];
    for (let i = 0; i < model.blocks.length; i++) {
      const b = model.blocks[i];
      if (b.kind === 'heading') {
        const h = 'h' + b.level;
        parts.push('<' + h + '>' + renderInlineHtml(text, b.line) + '</' + h + '>');
      } else if (b.kind === 'hr') {
        parts.push('<hr>');
      } else if (b.kind === 'p') {
        const inner = [];
        for (let j = 0; j < b.lines.length; j++) inner.push(renderInlineHtml(text, b.lines[j]));
        parts.push('<p>' + inner.join('<br>') + '</p>');
      } else if (b.kind === 'ul') {
        const inner = [];
        for (let j = 0; j < b.items.length; j++) inner.push('<li>' + renderInlineHtml(text, b.items[j]) + '</li>');
        parts.push('<ul>' + inner.join('') + '</ul>');
      } else if (b.kind === 'ol') {
        const inner = [];
        for (let j = 0; j < b.items.length; j++) inner.push('<li>' + renderInlineHtml(text, b.items[j]) + '</li>');
        parts.push('<ol>' + inner.join('') + '</ol>');
      } else if (b.kind === 'blockquote') {
        const inner = [];
        for (let j = 0; j < b.lines.length; j++) inner.push(renderInlineHtml(text, b.lines[j]));
        parts.push('<blockquote>' + inner.join('<br>') + '</blockquote>');
      }
    }
    return parts.join('');
  }

  // Snap a UTF-16 index so it never splits a surrogate pair.
  function snapBoundaryU16(s, idx) {
    if (idx <= 0) return 0;
    if (idx >= s.length) return s.length;
    const prev = s.charCodeAt(idx - 1);
    const cur = s.charCodeAt(idx);
    if (prev >= 0xd800 && prev <= 0xdbff && cur >= 0xdc00 && cur <= 0xdfff) return idx - 1;
    return idx;
  }

  // Binary search segment containing canonical offset u.
  function findSegmentForU16(segments, u, textLength) {
    if (u <= 0) return segments.length ? 0 : -1;
    if (u >= textLength) return segments.length - 1;
    let lo = 0;
    let hi = segments.length - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const s = segments[mid];
      if (u < s.u0) hi = mid - 1;
      else if (u >= s.u1) lo = mid + 1;
      else return mid;
    }
    if (lo >= segments.length) return segments.length - 1;
    return lo;
  }

  function mapU16ToRendered(model, u) {
    const uu = Math.max(0, Math.min(model.textLength, Number(u) || 0));
    if (model.segments.length === 0) return 0;
    const seg = model.segments[findSegmentForU16(model.segments, uu, model.textLength)];
    if (seg.r1 === seg.r0) return seg.r0;
    return seg.r0 + (uu - seg.u0);
  }

  // Map a rendered offset back to canonical. Lands on visible text starts (skips
  // hidden delimiters), never inside hidden syntax.
  function mapRenderedToU16(model, r) {
    const plainLen = model.plainText.length;
    const rr = Math.max(0, Math.min(plainLen, Number(r) || 0));
    const segs = model.segments;
    if (segs.length === 0) return 0;
    if (rr === plainLen) {
      // Last segment with r1 === rr and u1 === canonical end of that run.
      for (let i = segs.length - 1; i >= 0; i--) {
        const s = segs[i];
        if (s.r1 > s.r0 && s.r1 === rr) return s.u1;
      }
      // No visible characters: map to first content or 0.
      for (let i = 0; i < segs.length; i++) {
        if (segs[i].u1 > segs[i].u0) return segs[i].u0;
      }
      return 0;
    }
    for (let i = 0; i < segs.length; i++) {
      const s = segs[i];
      if (s.r0 <= rr && rr < s.r1 && s.r1 > s.r0) {
        return s.u0 + (rr - s.r0);
      }
    }
    return segs[segs.length - 1].u0;
  }

  /**
   * Pure render-op tree for displaying a document with cursor and/or selection.
   * Used identically by live authoring, spectator live/replay and author replay.
   * Node shapes (serializable JSON):
   *   { kind: 'root', children: [block...] }
   *   { kind: 'heading', level, children: [inline...] }
   *   { kind: 'p', children: [inline...] }       // lines separated by {kind:'br'}
   *   { kind: 'blockquote', children: [inline...] }
   *   { kind: 'ul'|'ol', items: [[inline...], ...] }
   *   { kind: 'hr' }
   * Inline items:
   *   { kind: 'text', text, b, i, s, selected: bool }
   *   { kind: 'cursor' }
   *   { kind: 'br' }
   */
  function buildRenderOps(text, cursor, selection, opts) {
    const options = opts || {};
    const showCursor = options.showCursor !== false;
    const model = parseModel(text);
    let selR0 = null;
    let selR1 = null;
    if (Array.isArray(selection) && selection.length === 2) {
      const a = mapU16ToRendered(model, selection[0]);
      const b = mapU16ToRendered(model, selection[1]);
      selR0 = Math.min(a, b);
      selR1 = Math.max(a, b);
    }
    const hasSelection = selR0 !== null && selR1 > selR0;
    const curR = showCursor ? mapU16ToRendered(model, cursor == null ? 0 : cursor) : -1;
    let cursorPlaced = !showCursor || curR < 0;

    function inlineItemsForLine(line) {
      const items = [];
      // Helper to append plain/styled text run at rendered offset base, splitting by selection.
      for (let j = 0; j < line.leaves.length; j++) {
        const leaf = line.leaves[j];
        const lt = text.slice(leaf.u0, leaf.u1);
        // Positions in rendered line: [leaf.r0, leaf.r1).
        // Compute cut points inside this leaf: selection boundaries and cursor.
        const cuts = [0, lt.length];
        if (hasSelection) {
          if (selR0 > leaf.r0 && selR0 < leaf.r1) cuts.push(selR0 - leaf.r0);
          if (selR1 > leaf.r0 && selR1 < leaf.r1) cuts.push(selR1 - leaf.r0);
        }
        if (showCursor && curR >= leaf.r0 && curR < leaf.r1) {
          cuts.push(curR - leaf.r0);
        }
        for (let k = 0; k < cuts.length; k++) cuts[k] = snapBoundaryU16(lt, cuts[k]);
        cuts.sort(function (x, y) { return x - y; });
        // Deduplicate cuts.
        const uniq = [];
        for (let k = 0; k < cuts.length; k++) {
          if (uniq.length === 0 || uniq[uniq.length - 1] !== cuts[k]) uniq.push(cuts[k]);
        }
        for (let k = 0; k < uniq.length; k++) {
          const a = uniq[k];
          const b = k + 1 < uniq.length ? uniq[k + 1] : null;
          if (showCursor && !cursorPlaced && a === curR - leaf.r0) {
            items.push({ kind: 'cursor' });
            cursorPlaced = true;
          }
          if (b !== null && b > a) {
            const rStart = leaf.r0 + a;
            const selected = hasSelection && rStart >= selR0 && rStart < selR1;
            items.push({
              kind: 'text',
              text: lt.slice(a, b),
              b: !!leaf.b,
              i: !!leaf.i,
              s: !!leaf.s,
              selected: !!selected,
            });
          }
        }
      }
      // Handle cursor at exact end of this line's leaves (r1 === curR) when next leaf is on later line
      // or cursor at plainText.length: only place if curR === line.r1 and (line is last emitter or curR === plainLen).
      return items;
    }

    function appendCursorIfAt(blockChildren, lineR1, isLastEmitting) {
      if (showCursor && !cursorPlaced && curR === lineR1) {
        // Place cursor at end of line if cursor is between lines or at document end.
        // If next line starts at the same rendered position (i.e. curR equals its r0 and there is
        // no newline), prefer keeping it here only when curR === plainText.length; otherwise
        // inlineItemsForLine of the next line will catch `curR >= leaf.r0`. For a `\n` boundary
        // curR falls inside line k (since line k covers [r0,r1) and line k+1 covers [r1+1, ...)):
        // between lines sits the `\n` char at rendered offset line.r1. Placing cursor after line
        // content (before `<br>`) is natural and stable.
        blockChildren.push({ kind: 'cursor' });
        cursorPlaced = true;
      }
    }

    const outBlocks = [];
    let emitSeen = 0;
    const totalEmit = countEmittingLines(model);

    for (let bi = 0; bi < model.blocks.length; bi++) {
      const b = model.blocks[bi];
      if (b.kind === 'hr') {
        outBlocks.push({ kind: 'hr' });
      } else if (b.kind === 'heading') {
        const ch = inlineItemsForLine(b.line);
        emitSeen += 1;
        appendCursorIfAt(ch, b.line.r1, emitSeen === totalEmit);
        outBlocks.push({ kind: 'heading', level: b.level, children: ch });
      } else if (b.kind === 'p' || b.kind === 'blockquote') {
        const ch = [];
        for (let li = 0; li < b.lines.length; li++) {
          if (li > 0) ch.push({ kind: 'br' });
          const sub = inlineItemsForLine(b.lines[li]);
          emitSeen += 1;
          appendCursorIfAt(sub, b.lines[li].r1, emitSeen === totalEmit);
          for (let x = 0; x < sub.length; x++) ch.push(sub[x]);
        }
        outBlocks.push({ kind: b.kind, children: ch });
      } else if (b.kind === 'ul' || b.kind === 'ol') {
        const items = [];
        for (let li = 0; li < b.items.length; li++) {
          const sub = inlineItemsForLine(b.items[li]);
          emitSeen += 1;
          appendCursorIfAt(sub, b.items[li].r1, emitSeen === totalEmit);
          items.push(sub);
        }
        outBlocks.push({ kind: b.kind, items: items });
      }
    }

    // Empty document / cursor beyond last visible char (e.g. only delimiters): place cursor at root end.
    if (!cursorPlaced) {
      if (outBlocks.length === 0) {
        outBlocks.push({ kind: 'p', children: [{ kind: 'cursor' }] });
      } else {
        const last = outBlocks[outBlocks.length - 1];
        if (last.kind === 'ul' || last.kind === 'ol') {
          if (last.items.length === 0) last.items.push([]);
          last.items[last.items.length - 1].push({ kind: 'cursor' });
        } else if (last.kind === 'hr') {
          outBlocks.push({ kind: 'p', children: [{ kind: 'cursor' }] });
        } else {
          last.children.push({ kind: 'cursor' });
        }
      }
    }

    return { kind: 'root', children: outBlocks, plainText: model.plainText };
  }

  function countEmittingLines(model) {
    let n = 0;
    for (let i = 0; i < model.blocks.length; i++) {
      const b = model.blocks[i];
      if (b.kind === 'heading') n += 1;
      else if (b.kind === 'p' || b.kind === 'blockquote') n += b.lines.length;
      else if (b.kind === 'ul' || b.kind === 'ol') n += b.items.length;
    }
    return n;
  }

  function counts(text) {
    const model = parseModel(text);
    const plain = model.plainText;
    let secAll = 0;
    for (const _ch of plain) secAll += 1; // code points
    return {
      words: countWesternWords(plain),
      secWithSpaces: secAll,
      secWithoutSpaces: countNonWhitespaceCodePoints(plain),
      canonicalSplitWords: splitWhitespaceCount(text),
      canonicalNonWhitespace: countNonWhitespaceCodePoints(text),
    };
  }

  // Materialize render-op tree into DOM nodes (browser only; safe textContent only).
  function mountRenderOps(container, ops) {
    if (!container || typeof document === 'undefined') return;
    while (container.firstChild) container.removeChild(container.firstChild);
    const frag = document.createDocumentFragment();

    function buildInline(items) {
      const fragInline = document.createDocumentFragment();
      for (let i = 0; i < items.length; i++) {
        const it = items[i];
        if (it.kind === 'cursor') {
          const c = document.createElement('span');
          c.className = 'tbp-cursor';
          c.setAttribute('aria-hidden', 'true');
          fragInline.appendChild(c);
        } else if (it.kind === 'br') {
          fragInline.appendChild(document.createElement('br'));
        } else if (it.kind === 'text') {
          let node;
          if (it.b && it.i) {
            node = document.createElement('strong');
            const em = document.createElement('em');
            em.textContent = it.text;
            node.appendChild(em);
          } else if (it.b) {
            node = document.createElement('strong');
            node.textContent = it.text;
          } else if (it.i) {
            node = document.createElement('em');
            node.textContent = it.text;
          } else if (it.s) {
            node = document.createElement('del');
            node.textContent = it.text;
          } else {
            node = document.createTextNode(it.text);
          }
          if (it.selected) {
            const wrap = document.createElement('span');
            wrap.className = 'tbp-selection';
            if (node.nodeType === 3) wrap.textContent = it.text;
            else wrap.appendChild(node);
            fragInline.appendChild(wrap);
          } else {
            fragInline.appendChild(node);
          }
        }
      }
      return fragInline;
    }

    for (let bi = 0; bi < ops.children.length; bi++) {
      const b = ops.children[bi];
      if (b.kind === 'hr') {
        frag.appendChild(document.createElement('hr'));
      } else if (b.kind === 'heading') {
        const h = document.createElement('h' + Math.min(6, Math.max(1, b.level)));
        h.appendChild(buildInline(b.children));
        frag.appendChild(h);
      } else if (b.kind === 'p' || b.kind === 'blockquote') {
        const el = document.createElement(b.kind === 'p' ? 'p' : 'blockquote');
        el.appendChild(buildInline(b.children));
        frag.appendChild(el);
      } else if (b.kind === 'ul' || b.kind === 'ol') {
        const list = document.createElement(b.kind);
        for (let li = 0; li < b.items.length; li++) {
          const item = document.createElement('li');
          item.appendChild(buildInline(b.items[li]));
          list.appendChild(item);
        }
        frag.appendChild(list);
      }
    }
    container.appendChild(frag);
  }

  function renderInto(container, text, cursor, selection, opts) {
    mountRenderOps(container, buildRenderOps(text, cursor, selection, opts));
  }

  const api = {
    isWhitespaceCodePoint: isWsCodePoint,
    escapeHtml: escapeHtml,
    countWesternWords: countWesternWords,
    parseModel: parseModel,
    renderHtml: renderHtml,
    mapU16ToRendered: mapU16ToRendered,
    mapRenderedToU16: mapRenderedToU16,
    buildRenderOps: buildRenderOps,
    mountRenderOps: mountRenderOps,
    renderInto: renderInto,
    counts: counts,
  };

  root.TbpMarkdown = api;
  if (typeof module !== 'undefined' && module.exports) {
    module.exports = api;
  }
})(typeof globalThis !== 'undefined' ? globalThis : this);
