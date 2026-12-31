//! Canonical Markdown subset, offset mapping and SEC/word counts.
//!
//! Rust reference implementation of `static/markdown.js` (`globalThis.TbpMarkdown`).
//! Both are pure and cross-checked by executing the real tracked JS inside
//! `boa_engine` in `cargo test` (no Node/npm required).
//!
//! Supported syntax (`AUTHORING_AND_REPLAY.md` §2 — never claimed to be CommonMark):
//! - ATX headings `# ` .. `###### ` at exact line start (column 0).
//! - Bold `**text**`, italic `*text*`, strikethrough `~~text~~`.
//! - Unordered list items `- ` or `* ` at line start (consecutive grouped into `<ul>`).
//! - Ordered list items `<ASCII digits>. ` at line start (grouped into `<ol>`).
//! - Blockquote lines `> ` (or bare `>`) at line start (grouped into `<blockquote>`,
//!   lines separated by `<br>`).
//! - Horizontal rule: line whose whitespace-trimmed content is exactly `---` (`<hr>`).
//! - Other non-blank lines: paragraphs (consecutive paragraph lines grouped into one
//!   `<p>`, separated by `<br>`). Blank lines separate blocks.
//!
//! Explicitly NOT supported (rendered as escaped literal text): links, images,
//! inline code, fenced code blocks, tables, raw/embedded HTML. All text content is
//! HTML-escaped (`& < > " '`), so raw `<script>` or `<img onerror>` never becomes markup.
//!
//! Inline delimiter rules (§3):
//! - Inline spans never cross `\n` and never nest: matched span content is literal.
//! - Priority at a position: `**` bold, `~~` strike, single `*` italic.
//! - Opener must be immediately followed by a non-whitespace character (for italic
//!   `*`, also not `*`, and not immediately preceded by `*`).
//! - Closer is the first `**`/`~~`/`*` preceded by a non-whitespace character (for
//!   italic `*`, closer must not be preceded or followed by another `*`).
//! - Incomplete delimiters stay literal text and remain part of canonical Markdown.
//! - Once a pair closes, its delimiters are hidden in rendering (zero rendered width)
//!   and are never edited in place by the visual editor.
//!
//! Offset map:
//! - Canonical offsets are UTF-16 code-unit offsets.
//! - `plain_text` is the concatenation of rendered non-blank, non-`<hr>` source lines
//!   (with delimiters and block prefixes removed) joined by a single `\n`.
//! - `segments` form a contiguous half-open cover of canonical `[0, text_length]`,
//!   each segment either linear (visible text or `\n`) or constant (hidden syntax).
//!
//! Counts (`AUTHORING_AND_REPLAY.md` §12):
//! - SEC counts are computed on rendered text (`plain_text`), excluding Markdown
//!   delimiters and block prefixes; `\n` line separators count as characters.
//! - Counting unit: **Unicode code points** (Unicode scalar values), chosen and
//!   documented per §12 for exact determinism between browser JS and Rust server.
//! - Whitespace = Unicode `White_Space` property (Rust `char::is_whitespace`).
//! - `words`: maximal runs of `Alphabetic`/`Number` characters, with `'` or `’`
//!   inside a run only when followed by another `Alphabetic`/`Number` char
//!   (`l'amour` = 1 word, `rock'n'roll` = 1 word, `well-known` = 2 words).
//! - Canonical target metrics (`canonical_split_words` = `split_whitespace` and
//!   `canonical_non_whitespace` = non-whitespace code points on canonical Markdown)
//!   are also returned so target gauges match `TargetKind::count_achieved`.

use serde::Serialize;

pub fn is_ws_code_point(cp: u32) -> bool {
    matches!(cp, 0x09..=0x0d | 0x20 | 0x85 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000)
}

pub fn is_ws_char(c: char) -> bool {
    is_ws_code_point(c as u32)
}

fn is_alpha_num(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric()
}

fn trim_ws(s: &str) -> &str {
    s.trim_matches(is_ws_char)
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn count_western_words(plain: &str) -> usize {
    let cps: Vec<char> = plain.chars().collect();
    let mut n = 0;
    let mut in_word = false;
    for (i, &ch) in cps.iter().enumerate() {
        if is_alpha_num(ch) {
            if !in_word {
                n += 1;
                in_word = true;
            }
        } else if (ch == '\'' || ch == '’') && in_word {
            let next_alnum = cps.get(i + 1).is_some_and(|&c| is_alpha_num(c));
            if !next_alnum {
                in_word = false;
            }
        } else {
            in_word = false;
        }
    }
    n
}

pub fn count_non_whitespace_code_points(s: &str) -> usize {
    s.chars().filter(|&c| !is_ws_char(c)).count()
}

fn count_code_points(s: &str) -> usize {
    s.chars().count()
}

// UTF-16 helpers -------------------------------------------------------------

fn u16_units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn slice_u16(units: &[u16], a: usize, b: usize) -> String {
    String::from_utf16_lossy(&units[a..b])
}

fn char_len_u16_at(units: &[u16], idx: usize) -> usize {
    if idx >= units.len() {
        return 0;
    }
    let u = units[idx];
    if (0xd800..=0xdbff).contains(&u)
        && idx + 1 < units.len()
        && (0xdc00..=0xdfff).contains(&units[idx + 1])
    {
        2
    } else {
        1
    }
}

fn is_ws_u16_at(units: &[u16], idx: usize) -> bool {
    if idx >= units.len() {
        return false;
    }
    // All Unicode White_Space code points are BMP.
    is_ws_code_point(units[idx] as u32)
}

// Model types (JSON-identical to static/markdown.js parseModel output) --------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Leaf {
    pub u0: usize,
    pub u1: usize,
    pub b: bool,
    pub i: bool,
    pub s: bool,
    pub r0: usize,
    pub r1: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineModel {
    #[serde(rename = "type")]
    pub line_type: String,
    pub level: u8,
    pub line_start: usize,
    pub line_end: usize,
    pub cs: usize,
    pub ce: usize,
    pub leaves: Vec<Leaf>,
    pub plain: String,
    pub r0: usize,
    pub r1: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Block {
    Heading { level: u8, line: LineModel },
    Hr,
    P { lines: Vec<LineModel> },
    Ul { items: Vec<LineModel> },
    Ol { items: Vec<LineModel> },
    Blockquote { lines: Vec<LineModel> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub u0: usize,
    pub u1: usize,
    pub r0: usize,
    pub r1: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentModel {
    pub text_length: usize,
    pub plain_text: String,
    pub segments: Vec<Segment>,
    pub blocks: Vec<Block>,
}

struct Classified {
    kind: &'static str,
    level: u8,
    content_start: usize,
    content_end: usize,
}

fn classify_line(units: &[u16], start: usize, end: usize) -> Classified {
    let line = slice_u16(units, start, end);
    let trimmed = trim_ws(&line);
    if trimmed == "---" {
        return Classified {
            kind: "hr",
            level: 0,
            content_start: end,
            content_end: end,
        };
    }
    if trimmed.is_empty() {
        return Classified {
            kind: "blank",
            level: 0,
            content_start: end,
            content_end: end,
        };
    }
    for level in 1..=6usize {
        let mut hashes = true;
        for k in 0..level {
            if start + k >= end || units[start + k] != 0x23 {
                hashes = false;
                break;
            }
        }
        if hashes && start + level < end && units[start + level] == 0x20 {
            return Classified {
                kind: "heading",
                level: level as u8,
                content_start: start + level + 1,
                content_end: end,
            };
        }
    }
    if end - start >= 2 {
        let c0 = units[start];
        let c1 = units[start + 1];
        if (c0 == 0x2d || c0 == 0x2a) && c1 == 0x20 {
            return Classified {
                kind: "ul",
                level: 0,
                content_start: start + 2,
                content_end: end,
            };
        }
        if c0 == 0x3e && c1 == 0x20 {
            return Classified {
                kind: "blockquote",
                level: 0,
                content_start: start + 2,
                content_end: end,
            };
        }
    }
    if end - start == 1 && units[start] == 0x3e {
        return Classified {
            kind: "blockquote",
            level: 0,
            content_start: end,
            content_end: end,
        };
    }
    let mut k = 0usize;
    while k < end - start {
        let cc = units[start + k];
        if (0x30..=0x39).contains(&cc) {
            k += 1;
        } else {
            break;
        }
    }
    if k >= 1 && start + k + 1 < end && units[start + k] == 0x2e && units[start + k + 1] == 0x20 {
        return Classified {
            kind: "ol",
            level: 0,
            content_start: start + k + 2,
            content_end: end,
        };
    }
    Classified {
        kind: "paragraph",
        level: 0,
        content_start: start,
        content_end: end,
    }
}

struct SpanMatch {
    u1: usize,
    u2: usize,
    end: usize,
    b: bool,
    i: bool,
    s: bool,
}

fn find_inline_span(units: &[u16], cs: usize, ce: usize, u: usize) -> Option<SpanMatch> {
    if u >= ce {
        return None;
    }
    if u + 1 < ce && units[u] == 0x2a && units[u + 1] == 0x2a {
        if u + 2 >= ce || is_ws_u16_at(units, u + 2) {
            return None;
        }
        let mut j = u + 3;
        while j + 1 < ce {
            if units[j] == 0x2a && units[j + 1] == 0x2a && !is_ws_u16_at(units, j - 1) {
                return Some(SpanMatch {
                    u1: u + 2,
                    u2: j,
                    end: j + 2,
                    b: true,
                    i: false,
                    s: false,
                });
            }
            j += 1;
        }
        return None;
    }
    if u + 1 < ce && units[u] == 0x7e && units[u + 1] == 0x7e {
        if u + 2 >= ce || is_ws_u16_at(units, u + 2) {
            return None;
        }
        let mut j = u + 3;
        while j + 1 < ce {
            if units[j] == 0x7e && units[j + 1] == 0x7e && !is_ws_u16_at(units, j - 1) {
                return Some(SpanMatch {
                    u1: u + 2,
                    u2: j,
                    end: j + 2,
                    b: false,
                    i: false,
                    s: true,
                });
            }
            j += 1;
        }
        return None;
    }
    if units[u] == 0x2a {
        if u > cs && units[u - 1] == 0x2a {
            return None;
        }
        if u + 1 >= ce || units[u + 1] == 0x2a || is_ws_u16_at(units, u + 1) {
            return None;
        }
        let mut j = u + 2;
        while j < ce {
            if units[j] == 0x2a {
                let prev_star = units[j - 1] == 0x2a;
                let next_star = j + 1 < ce && units[j + 1] == 0x2a;
                if !is_ws_u16_at(units, j - 1) && !prev_star && !next_star {
                    return Some(SpanMatch {
                        u1: u + 1,
                        u2: j,
                        end: j + 1,
                        b: false,
                        i: true,
                        s: false,
                    });
                }
            }
            j += 1;
        }
        return None;
    }
    None
}

fn parse_inline_leaves(units: &[u16], cs: usize, ce: usize) -> Vec<Leaf> {
    let mut leaves = Vec::new();
    let mut run_start = cs;
    let mut u = cs;
    while u < ce {
        if let Some(sp) = find_inline_span(units, cs, ce, u) {
            if run_start < u {
                leaves.push(Leaf {
                    u0: run_start,
                    u1: u,
                    b: false,
                    i: false,
                    s: false,
                    r0: 0,
                    r1: 0,
                });
            }
            leaves.push(Leaf {
                u0: sp.u1,
                u1: sp.u2,
                b: sp.b,
                i: sp.i,
                s: sp.s,
                r0: 0,
                r1: 0,
            });
            u = sp.end;
            run_start = u;
        } else {
            u += char_len_u16_at(units, u);
        }
    }
    if run_start < ce {
        leaves.push(Leaf {
            u0: run_start,
            u1: ce,
            b: false,
            i: false,
            s: false,
            r0: 0,
            r1: 0,
        });
    }
    leaves
}

pub fn parse_model(text: &str) -> DocumentModel {
    let units = u16_units(text);
    let mut raw_lines: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    loop {
        if let Some(rel) = units[pos..].iter().position(|&c| c == 0x0a) {
            let nl = pos + rel;
            raw_lines.push((pos, nl));
            pos = nl + 1;
        } else {
            raw_lines.push((pos, units.len()));
            break;
        }
    }

    let mut line_models: Vec<LineModel> = Vec::new();
    let mut plain_parts: Vec<String> = Vec::new();
    let mut plain_line_idx: Vec<usize> = Vec::new();

    for (start, end) in raw_lines {
        let cls = classify_line(&units, start, end);
        let mut lm = LineModel {
            line_type: cls.kind.to_string(),
            level: cls.level,
            line_start: start,
            line_end: end,
            cs: cls.content_start,
            ce: cls.content_end,
            leaves: Vec::new(),
            plain: String::new(),
            r0: 0,
            r1: 0,
        };
        if cls.kind != "blank" && cls.kind != "hr" {
            lm.leaves = parse_inline_leaves(&units, lm.cs, lm.ce);
            let mut plain = String::new();
            for leaf in &lm.leaves {
                plain.push_str(&slice_u16(&units, leaf.u0, leaf.u1));
            }
            lm.plain = plain.clone();
            plain_line_idx.push(line_models.len());
            plain_parts.push(plain);
        }
        line_models.push(lm);
    }

    let plain_text = plain_parts.join("\n");
    let mut r_cursor = 0usize;
    for lm in &mut line_models {
        if lm.line_type == "blank" || lm.line_type == "hr" {
            continue;
        }
        lm.r0 = r_cursor;
        r_cursor += lm.plain.encode_utf16().count();
        lm.r1 = r_cursor;
        r_cursor += 1; // '\n' separator slot in plainText (unused after last line)
    }

    let mut segments: Vec<Segment> = Vec::new();
    let push_seg = |segments: &mut Vec<Segment>, u0: usize, u1: usize, r0: usize, r1: usize| {
        if u1 > u0 {
            segments.push(Segment { u0, u1, r0, r1 });
        }
    };

    let text_length = units.len();
    if plain_line_idx.is_empty() {
        push_seg(&mut segments, 0, text_length, 0, 0);
    } else {
        let first_cs = line_models[plain_line_idx[0]].cs;
        push_seg(&mut segments, 0, first_cs, 0, 0);

        for m in 0..plain_line_idx.len() {
            let idx = plain_line_idx[m];
            let lm = &line_models[idx];
            let mut u_prev = lm.cs;
            let mut r_prev = lm.r0;
            for leaf in &lm.leaves {
                push_seg(&mut segments, u_prev, leaf.u0, r_prev, r_prev);
                push_seg(
                    &mut segments,
                    leaf.u0,
                    leaf.u1,
                    r_prev,
                    r_prev + (leaf.u1 - leaf.u0),
                );
                r_prev += leaf.u1 - leaf.u0;
                u_prev = leaf.u1;
            }
            push_seg(&mut segments, u_prev, lm.ce, r_prev, r_prev);

            if m + 1 < plain_line_idx.len() {
                let next_cs = line_models[plain_line_idx[m + 1]].cs;
                push_seg(&mut segments, lm.ce, lm.ce + 1, lm.r1, lm.r1 + 1);
                push_seg(&mut segments, lm.ce + 1, next_cs, lm.r1 + 1, lm.r1 + 1);
            } else {
                push_seg(&mut segments, lm.ce, text_length, lm.r1, lm.r1);
            }
        }
    }

    // Populate leaf r0/r1 into a parallel lookup before moving lines into blocks.
    let mut leaf_ranges: Vec<Vec<(usize, usize)>> = Vec::with_capacity(line_models.len());
    for lm in &line_models {
        let mut ranges = Vec::with_capacity(lm.leaves.len());
        if lm.line_type != "blank" && lm.line_type != "hr" {
            let mut r = lm.r0;
            for leaf in &lm.leaves {
                let len = leaf.u1 - leaf.u0;
                ranges.push((r, r + len));
                r += len;
            }
        }
        leaf_ranges.push(ranges);
    }
    let mut line_models: Vec<LineModel> = line_models
        .into_iter()
        .enumerate()
        .map(|(i, mut lm)| {
            for (leaf, (r0, r1)) in lm.leaves.iter_mut().zip(leaf_ranges[i].iter()) {
                leaf.r0 = *r0;
                leaf.r1 = *r1;
            }
            lm
        })
        .collect();

    let mut blocks: Vec<Block> = Vec::new();
    // Build blocks mirroring JS grouping exactly.
    enum Pending {
        None,
        P(Vec<LineModel>),
        Ul(Vec<LineModel>),
        Ol(Vec<LineModel>),
        Blockquote(Vec<LineModel>),
    }
    let mut cur = Pending::None;
    fn flush(cur: &mut Pending, blocks: &mut Vec<Block>) {
        match std::mem::replace(cur, Pending::None) {
            Pending::None => {}
            Pending::P(lines) => blocks.push(Block::P { lines }),
            Pending::Ul(items) => blocks.push(Block::Ul { items }),
            Pending::Ol(items) => blocks.push(Block::Ol { items }),
            Pending::Blockquote(lines) => blocks.push(Block::Blockquote { lines }),
        }
    }
    for lm in line_models.drain(..) {
        match lm.line_type.as_str() {
            "heading" => {
                flush(&mut cur, &mut blocks);
                blocks.push(Block::Heading {
                    level: lm.level,
                    line: lm,
                });
            }
            "hr" => {
                flush(&mut cur, &mut blocks);
                blocks.push(Block::Hr);
            }
            "paragraph" => {
                if !matches!(cur, Pending::P(_)) {
                    flush(&mut cur, &mut blocks);
                    cur = Pending::P(Vec::new());
                }
                if let Pending::P(v) = &mut cur {
                    v.push(lm);
                }
            }
            "ul" => {
                if !matches!(cur, Pending::Ul(_)) {
                    flush(&mut cur, &mut blocks);
                    cur = Pending::Ul(Vec::new());
                }
                if let Pending::Ul(v) = &mut cur {
                    v.push(lm);
                }
            }
            "ol" => {
                if !matches!(cur, Pending::Ol(_)) {
                    flush(&mut cur, &mut blocks);
                    cur = Pending::Ol(Vec::new());
                }
                if let Pending::Ol(v) = &mut cur {
                    v.push(lm);
                }
            }
            "blockquote" => {
                if !matches!(cur, Pending::Blockquote(_)) {
                    flush(&mut cur, &mut blocks);
                    cur = Pending::Blockquote(Vec::new());
                }
                if let Pending::Blockquote(v) = &mut cur {
                    v.push(lm);
                }
            }
            _ => flush(&mut cur, &mut blocks),
        }
    }
    flush(&mut cur, &mut blocks);

    DocumentModel {
        text_length,
        plain_text,
        segments,
        blocks,
    }
}

fn render_inline_html(text: &str, line: &LineModel) -> String {
    let units = u16_units(text);
    let mut out = String::new();
    for leaf in &line.leaves {
        let content = escape_html(&slice_u16(&units, leaf.u0, leaf.u1));
        if leaf.b {
            out.push_str("<strong>");
            out.push_str(&content);
            out.push_str("</strong>");
        } else if leaf.i {
            out.push_str("<em>");
            out.push_str(&content);
            out.push_str("</em>");
        } else if leaf.s {
            out.push_str("<del>");
            out.push_str(&content);
            out.push_str("</del>");
        } else {
            out.push_str(&content);
        }
    }
    out
}

pub fn render_html(text: &str) -> String {
    let model = parse_model(text);
    let mut parts: Vec<String> = Vec::new();
    for b in &model.blocks {
        match b {
            Block::Heading { level, line } => {
                parts.push(format!(
                    "<h{level}>{}</h{level}>",
                    render_inline_html(text, line)
                ));
            }
            Block::Hr => parts.push("<hr>".to_string()),
            Block::P { lines } => {
                let inner: Vec<String> =
                    lines.iter().map(|l| render_inline_html(text, l)).collect();
                parts.push(format!("<p>{}</p>", inner.join("<br>")));
            }
            Block::Ul { items } => {
                let inner: Vec<String> = items
                    .iter()
                    .map(|l| format!("<li>{}</li>", render_inline_html(text, l)))
                    .collect();
                parts.push(format!("<ul>{}</ul>", inner.join("")));
            }
            Block::Ol { items } => {
                let inner: Vec<String> = items
                    .iter()
                    .map(|l| format!("<li>{}</li>", render_inline_html(text, l)))
                    .collect();
                parts.push(format!("<ol>{}</ol>", inner.join("")));
            }
            Block::Blockquote { lines } => {
                let inner: Vec<String> =
                    lines.iter().map(|l| render_inline_html(text, l)).collect();
                parts.push(format!("<blockquote>{}</blockquote>", inner.join("<br>")));
            }
        }
    }
    parts.join("")
}

pub fn map_u16_to_rendered(model: &DocumentModel, u: usize) -> usize {
    let uu = u.min(model.text_length);
    if model.segments.is_empty() {
        return 0;
    }
    let idx = find_segment_for_u16(&model.segments, uu, model.text_length);
    let seg = &model.segments[idx];
    if seg.r1 == seg.r0 {
        seg.r0
    } else {
        seg.r0 + (uu - seg.u0)
    }
}

fn find_segment_for_u16(segments: &[Segment], u: usize, text_length: usize) -> usize {
    if u == 0 {
        return 0;
    }
    if u >= text_length {
        return segments.len() - 1;
    }
    let (mut lo, mut hi) = (0isize, segments.len() as isize - 1);
    while lo <= hi {
        let mid = ((lo + hi) >> 1) as usize;
        let s = &segments[mid];
        if u < s.u0 {
            hi = mid as isize - 1;
        } else if u >= s.u1 {
            lo = mid as isize + 1;
        } else {
            return mid;
        }
    }
    if (lo as usize) >= segments.len() {
        segments.len() - 1
    } else {
        lo as usize
    }
}

pub fn map_rendered_to_u16(model: &DocumentModel, r: usize) -> usize {
    let plain_len = model.plain_text.encode_utf16().count();
    let rr = r.min(plain_len);
    let segs = &model.segments;
    if segs.is_empty() {
        return 0;
    }
    if rr == plain_len {
        for s in segs.iter().rev() {
            if s.r1 > s.r0 && s.r1 == rr {
                return s.u1;
            }
        }
        for s in segs {
            if s.u1 > s.u0 {
                return s.u0;
            }
        }
        return 0;
    }
    for s in segs {
        if s.r0 <= rr && rr < s.r1 && s.r1 > s.r0 {
            return s.u0 + (rr - s.r0);
        }
    }
    segs[segs.len() - 1].u0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextCounts {
    pub words: usize,
    pub sec_with_spaces: usize,
    pub sec_without_spaces: usize,
    pub canonical_split_words: usize,
    pub canonical_non_whitespace: usize,
}

pub fn counts(text: &str) -> TextCounts {
    let model = parse_model(text);
    TextCounts {
        words: count_western_words(&model.plain_text),
        sec_with_spaces: count_code_points(&model.plain_text),
        sec_without_spaces: count_non_whitespace_code_points(&model.plain_text),
        canonical_split_words: text.split_whitespace().count(),
        canonical_non_whitespace: count_non_whitespace_code_points(text),
    }
}

// Target gauge helper --------------------------------------------------------

/// Target achievement consistent with `performance::TargetKind::count_achieved`.
pub fn target_progress(kind: &str, canonical_text: &str) -> i64 {
    match kind {
        "words" => canonical_text.split_whitespace().count() as i64,
        "characters" => canonical_text
            .chars()
            .filter(|c| !c.is_whitespace())
            .count() as i64,
        _ => canonical_text
            .chars()
            .filter(|c| !c.is_whitespace())
            .count() as i64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js_tests::{eval_value as eval_json, load_ctx};
    use boa_engine::Source;
    use serde_json::Value;

    #[test]
    fn delimiter_rules_and_escaping() {
        assert_eq!(
            render_html("**gras** et *ital* et ~~baré~~"),
            "<p><strong>gras</strong> et <em>ital</em> et <del>baré</del></p>"
        );
        assert_eq!(
            render_html("# Titre\n## Sous"),
            "<h1>Titre</h1><h2>Sous</h2>"
        );
        assert_eq!(render_html("####### sept"), "<p>####### sept</p>");
        assert_eq!(render_html("**incomplet"), "<p>**incomplet</p>");
        assert_eq!(render_html("** pas fermé"), "<p>** pas fermé</p>");
        assert_eq!(render_html("**a*b*c**"), "<p><strong>a*b*c</strong></p>");
        assert_eq!(
            render_html("<script>alert('x')</script> [lien](http://x) ![img](y) `code` | a |"),
            "<p>&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; [lien](http://x) ![img](y) `code` | a |</p>"
        );
        assert_eq!(
            render_html("```\nlet x = 1;\n```"),
            "<p>```<br>let x = 1;<br>```</p>"
        );
        assert_eq!(
            render_html("- a\n* b\n\n1. un\n2. deux"),
            "<ul><li>a</li><li>b</li></ul><ol><li>un</li><li>deux</li></ol>"
        );
        assert_eq!(
            render_html("> cite\n> suite\n>\n---"),
            "<blockquote>cite<br>suite<br></blockquote><hr>"
        );
        assert_eq!(
            render_html("ligne1\nligne2\n\nligne3"),
            "<p>ligne1<br>ligne2</p><p>ligne3</p>"
        );
        assert_eq!(render_html(""), "");
    }

    #[test]
    fn offset_map_and_counts_properties() {
        let md = "# Titre **gras**\n\n> une **citation** ici\n- item *un*\n---\n🙂 **é** fin";
        let m = parse_model(md);
        let mut prev_u = 0;
        let mut prev_r = 0;
        for seg in &m.segments {
            assert_eq!(seg.u0, prev_u, "contiguous domain");
            assert_eq!(seg.r0, prev_r, "contiguous codomain");
            assert!(seg.r1 >= seg.r0);
            prev_u = seg.u1;
            prev_r = seg.r1;
        }
        assert_eq!(prev_u, md.encode_utf16().count());
        assert_eq!(prev_r, m.plain_text.encode_utf16().count());
        for u in 0..=m.text_length {
            let r = map_u16_to_rendered(&m, u);
            assert!(r <= m.plain_text.encode_utf16().count());
        }
        for r in 0..=m.plain_text.encode_utf16().count() {
            let u = map_rendered_to_u16(&m, r);
            assert_eq!(map_u16_to_rendered(&m, u), r, "roundtrip r={r}");
        }

        let c = counts("**l'amour** est *bien*\n- deux mots");
        assert_eq!(c.words, 5);
    }

    #[test]
    fn cross_language_markdown_matches_js_exactly() {
        let mut ctx = load_ctx(&["static/markdown.js"]);
        // 1) Unicode class parity on a dense sample (~26k code points, fast in Boa).
        let js_alpha = eval_json(
            &mut ctx,
            "(function(){const re=/[\\p{Alphabetic}\\p{Number}]/u;const out=[];for(let cp=0;cp<=0x10ffff;cp+=43){if(cp>=0xd800&&cp<=0xdfff)continue;if(re.test(String.fromCodePoint(cp)))out.push(cp);}for(let cp=0;cp<=0x2fff;cp++){if(re.test(String.fromCodePoint(cp)))out.push(cp);}for(let cp=0x1d400;cp<=0x1d7ff;cp++){if(re.test(String.fromCodePoint(cp)))out.push(cp);}out.sort((a,b)=>a-b);return out;})()",
        );
        let mut rust_set = std::collections::BTreeSet::new();
        for cp in (0..=0x10ffffu32).step_by(43) {
            if char::from_u32(cp).is_some_and(is_alpha_num) {
                rust_set.insert(cp);
            }
        }
        for cp in (0..=0x2fffu32).chain(0x1d400..=0x1d7ffu32) {
            if char::from_u32(cp).is_some_and(is_alpha_num) {
                rust_set.insert(cp);
            }
        }
        let js_set: std::collections::BTreeSet<u32> = js_alpha
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as u32)
            .collect();
        let only_rust: Vec<u32> = rust_set.difference(&js_set).copied().collect();
        let only_js: Vec<u32> = js_set.difference(&rust_set).copied().collect();
        // `regress` 0.10.5 (Boa's test-only regex engine; real browsers use ICU)
        // ships Unicode 15.0 tables and omits `Other_Alphabetic` nonspacing marks
        // (`Mn` such as U+0363..=U+036F and U+1DD3..=U+1DE6).
        // Production rule remains the standard ICU property on both sides.
        // Invariants verified here:
        //   1. JS never matches a code point outside Rust's Alphabetic|Number.
        //   2. Every extra Rust match is either a nonspacing mark (`Mn`) omitted by
        //      regress's table or a code point *Unassigned* (`Cn`) in Unicode 15.0.
        let unexplained: Vec<u32> = if only_rust.is_empty() {
            Vec::new()
        } else {
            ctx.eval(Source::from_bytes(
                format!(
                    "globalThis.__cand = {};",
                    serde_json::to_string(&only_rust).unwrap()
                )
                .as_str(),
            ))
            .unwrap();
            let u: serde_json::Value = eval_json(
                &mut ctx,
                "(function(){const un=/\\p{Unassigned}/u;const mn=/\\p{General_Category=Mn}/u;const out=[];for(const cp of globalThis.__cand){if(mn.test(String.fromCodePoint(cp)))continue;if(!un.test(String.fromCodePoint(cp)))out.push(cp);}return out;})()",
            );
            serde_json::from_value(u).unwrap()
        };
        assert!(
            only_js.is_empty() && unexplained.is_empty(),
            "Alphabetic|Number mismatch: js_extra={only_js:x?}, unexplained_rust_extra={unexplained:x?} (only_rust count={})",
            only_rust.len()
        );

        let js_ws_ranges = eval_json(
            &mut ctx,
            "(function(){const isWs=(cp)=>((cp>=9&&cp<=13)||cp===32||cp===133||cp===160||cp===5760||(cp>=8192&&cp<=8202)||cp===8232||cp===8233||cp===8239||cp===8287||cp===12288);const out=[];let s=-1;for(let cp=0;cp<=0x10ffff;cp++){if(cp>=0xd800&&cp<=0xdfff)continue;const ok=isWs(cp);if(ok&&s<0)s=cp;if(!ok&&s>=0){out.push([s,cp-1]);s=-1;}}if(s>=0)out.push([s,0x10ffff]);return out;})()",
        );
        let mut rust_ws_ranges: Vec<[u32; 2]> = Vec::new();
        {
            let mut cur_start: Option<u32> = None;
            for cp in 0..=0x10ffffu32 {
                let ok = char::from_u32(cp)
                    .map(|c| c.is_whitespace())
                    .unwrap_or(false);
                match (cur_start, ok) {
                    (None, true) => cur_start = Some(cp),
                    (Some(s), false) => {
                        rust_ws_ranges.push([s, cp - 1]);
                        cur_start = None;
                    }
                    _ => {}
                }
            }
            if let Some(s) = cur_start {
                rust_ws_ranges.push([s, 0x10ffff]);
            }
        }
        assert_eq!(
            serde_json::to_value(&rust_ws_ranges).unwrap(),
            js_ws_ranges,
            "White_Space classes must match char::is_whitespace exhaustively"
        );

        // 2) Corpus of hand-crafted + seeded randomized Markdown documents.
        let corpus = vec![
            "",
            "\n",
            "\n\n\n",
            "simple",
            "# h1\n## h2\n### h3\n#### h4\n##### h5\n###### h6\n####### h7",
            "**bold** and *it* and ~~st~~ and **unclosed",
            "**a** **b** *c* **d**",
            "*a**b* **c* **",
            "* a **b**",
            "- item 1\n- item **2**\n\n1. first\n10. tenth\n 2. not indented",
            "> q1\n> **q2**\n>\n>\n---\n   ---   \n----",
            "<script>alert(1)</script>\n[link](https://evil.example) `code` ``` fenced",
            "![alt](src)\n| col1 | col2 |\n|---|---|\n| a | b |",
            "🙂 **🚀🌍** fin 😀\n# 🎉 titre\n- 😀😀",
            "**é** ** à** **a ** **a**b**",
            "* **a*** **b*** *c*",
            "l'amour rock'n'roll l’amour d' art-hoc 2024 ½ Ⅳ 中文 café",
            "\u{00a0}\u{2003}espaces\u{3000}\n\u{feff}BOM",
            "# \n- \n> \n1. \n",
        ];
        // Seeded PRNG (deterministic, no external crate needed).
        let mut seed: u64 = 0x9e3779b97f4a7c15;
        let mut next_u64 = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let alphabet: Vec<&str> = vec![
            "*", "**", "~", "~~", "#", "## ", "# ", "- ", "* ", "> ", "> ", "---", "1. ", "12. ",
            "a", "é", "🙂", " ", "\u{00a0}", "\n", "\n\n", "'", "’", "<", ">", "&", "\"", "`",
            "[x](y)", "`code`",
        ];
        let mut all_cases: Vec<String> = corpus.into_iter().map(|s| s.to_string()).collect();
        for _ in 0..400 {
            let lines = (next_u64() % 6) as usize + 1;
            let mut doc = String::new();
            for l in 0..lines {
                let toks = (next_u64() % 12) as usize + 1;
                for _ in 0..toks {
                    let t = alphabet[(next_u64() as usize) % alphabet.len()];
                    doc.push_str(t);
                }
                if l + 1 < lines {
                    doc.push('\n');
                }
            }
            all_cases.push(doc);
        }

        // Evaluate all in one JS call.
        let js_inputs = serde_json::to_string(&all_cases).unwrap();
        let js_results = eval_json(
            &mut ctx,
            &format!(
                "(function(){{const arr={js_inputs};return arr.map(t=>{{const m=TbpMarkdown.parseModel(t);return {{model:m, html:TbpMarkdown.renderHtml(t), counts:TbpMarkdown.counts(t)}};}});}})()"
            ),
        );
        let arr = js_results.as_array().expect("array results");
        assert_eq!(arr.len(), all_cases.len());
        for (idx, text) in all_cases.iter().enumerate() {
            let r_model = serde_json::to_value(parse_model(text)).unwrap();
            assert_eq!(
                &r_model,
                &arr[idx]["model"],
                "model mismatch at case {idx} for input {text:?}\nJS: {}\nRS: {}",
                serde_json::to_string_pretty(&arr[idx]["model"]).unwrap(),
                serde_json::to_string_pretty(&r_model).unwrap()
            );
            let r_html = Value::String(render_html(text));
            assert_eq!(r_html, arr[idx]["html"], "html mismatch for {text:?}");
            let r_counts = serde_json::to_value(counts(text)).unwrap();
            assert_eq!(r_counts, arr[idx]["counts"], "counts mismatch for {text:?}");
        }
    }

    #[test]
    fn counts_word_rules_documented() {
        let c = counts("**l'amour** est *bien*\n- deux mots");
        assert_eq!(c.words, 5);
        assert_eq!(counts("rock'n'roll l’amour d' art-hoc 2024").words, 6);
        assert_eq!(counts("").words, 0);
        assert_eq!(counts("**").words, 0);
        assert_eq!(counts("**a**").sec_with_spaces, 1);
        assert_eq!(counts("**a**\n*b*").sec_with_spaces, 3); // "a\nb"
        assert_eq!(counts("a b").sec_without_spaces, 2);
        assert_eq!(target_progress("words", "a b\nc"), 3);
        assert_eq!(target_progress("characters", "a b\nc"), 3);
    }
}
