//! Pure-Rust text diffing for revision comparison (no external dependency).
//!
//! Uses the Myers shortest-edit-script algorithm (O((N+M)·D)) with common
//! prefix/suffix stripping and a bounded trace budget. If a middle block is
//! pathologically divergent (edit distance > `MAX_EDIT_DISTANCE`), it falls back
//! to a coarse delete+insert block instead of risking unbounded memory.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Equal,
    Delete,
    Insert,
}

const MAX_EDIT_DISTANCE: usize = 1200;

/// Compute per-element minimal edit script operations between `a` and `b`.
pub fn myers_diff<T: PartialEq + Clone>(a: &[T], b: &[T]) -> Vec<(DiffKind, T)> {
    // Strip common prefix.
    let mut start = 0usize;
    while start < a.len() && start < b.len() && a[start] == b[start] {
        start += 1;
    }
    // Strip common suffix.
    let mut end_a = a.len();
    let mut end_b = b.len();
    while end_a > start && end_b > start && a[end_a - 1] == b[end_b - 1] {
        end_a -= 1;
        end_b -= 1;
    }

    let mut out: Vec<(DiffKind, T)> = Vec::new();
    out.reserve(a.len().max(b.len()));
    for item in &a[..start] {
        out.push((DiffKind::Equal, item.clone()));
    }

    let mid_a = &a[start..end_a];
    let mid_b = &b[start..end_b];
    for (kind, item) in myers_middle(mid_a, mid_b) {
        out.push((kind, item));
    }

    for item in &a[end_a..] {
        out.push((DiffKind::Equal, item.clone()));
    }
    out
}

fn coarse_middle<T: Clone>(a: &[T], b: &[T]) -> Vec<(DiffKind, T)> {
    let mut ops = Vec::with_capacity(a.len() + b.len());
    for x in a {
        ops.push((DiffKind::Delete, x.clone()));
    }
    for y in b {
        ops.push((DiffKind::Insert, y.clone()));
    }
    ops
}

fn myers_middle<T: PartialEq + Clone>(a: &[T], b: &[T]) -> Vec<(DiffKind, T)> {
    let n = a.len() as isize;
    let m = b.len() as isize;
    if n == 0 {
        return b.iter().map(|x| (DiffKind::Insert, x.clone())).collect();
    }
    if m == 0 {
        return a.iter().map(|x| (DiffKind::Delete, x.clone())).collect();
    }

    let max_d = (a.len() + b.len()).min(MAX_EDIT_DISTANCE) as isize;
    let offset = max_d + 1;
    let v_size = (2 * max_d + 3) as usize;
    let mut v = vec![0isize; v_size];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = false;

    'search: for d in 0..=max_d {
        trace.push(v.clone());
        for k in (-d..=d).step_by(2) {
            let idx = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[idx - 1] < v[idx + 1]) {
                v[idx + 1]
            } else {
                v[idx - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x;
            if x >= n && y >= m {
                found = true;
                break 'search;
            }
        }
    }

    if !found {
        return coarse_middle(a, b);
    }

    let mut x = n;
    let mut y = m;
    let mut rev: Vec<(DiffKind, T)> = Vec::with_capacity(a.len() + b.len());
    // `trace[d]` is the V snapshot pushed before forward iteration `d`, i.e.
    // the furthest-reaching endpoints after `d - 1` edit steps (and `trace[0]`
    // is the initial all-zero V). So backtracking step `d` reads `trace[d]`.
    for d in (1..trace.len() as isize).rev() {
        let v_prev = &trace[d as usize];
        let k = x - y;
        let k_prev = if k == -d
            || (k != d && v_prev[(k - 1 + offset) as usize] < v_prev[(k + 1 + offset) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = v_prev[(k_prev + offset) as usize];
        let prev_y = prev_x - k_prev;
        while x > prev_x && y > prev_y {
            rev.push((DiffKind::Equal, a[(x - 1) as usize].clone()));
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            rev.push((DiffKind::Insert, b[prev_y as usize].clone()));
        } else {
            rev.push((DiffKind::Delete, a[prev_x as usize].clone()));
        }
        x = prev_x;
        y = prev_y;
    }
    while x > 0 {
        x -= 1;
        rev.push((DiffKind::Equal, a[x as usize].clone()));
    }
    while y > 0 {
        y -= 1;
        rev.push((DiffKind::Insert, b[y as usize].clone()));
    }
    rev.reverse();
    rev
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Class {
    Word,
    Space,
    Punct,
    Newline,
}

fn char_class(c: char) -> Class {
    if c == '\n' {
        Class::Newline
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else if c.is_whitespace() {
        Class::Space
    } else {
        Class::Punct
    }
}

/// Split text into lossless tokens (words, whitespace runs, punctuation runs,
/// single newlines). Concatenating the tokens reproduces the input exactly.
pub fn tokenize_words(text: &str) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_class: Option<Class> = None;
    for c in text.chars() {
        let cls = char_class(c);
        let split = match &cur_class {
            None => false,
            Some(Class::Newline) | Some(Class::Punct) => true,
            Some(prev) => prev != &cls,
        };
        if split {
            tokens.push(std::mem::take(&mut cur));
        }
        if cls == Class::Punct {
            cur.push(c);
            tokens.push(std::mem::take(&mut cur));
            cur_class = None;
            continue;
        }
        cur.push(c);
        cur_class = Some(cls);
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn count_words(tokens: &[String]) -> usize {
    tokens
        .iter()
        .filter(|t| char_class(t.chars().next().unwrap_or(' ')) == Class::Word)
        .count()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    /// "same", "del" or "ins" — used by templates for CSS class / tag choice.
    pub kind: String,
    pub text: String,
    /// Number of word tokens in this segment (for word-level stats).
    pub words: usize,
}

impl Seg {
    pub fn plain(kind: &str, text: &str) -> Self {
        Self {
            kind: kind.to_string(),
            text: text.to_string(),
            words: count_words(&tokenize_words(text)),
        }
    }
}

/// Compute word-level segments for a modified line pair: `(old_segs, new_segs)`.
/// Concatenating `text` of segments on either side reproduces that line's text.
pub fn word_diff_sides(old: &str, new: &str) -> (Vec<Seg>, Vec<Seg>) {
    let a = tokenize_words(old);
    let b = tokenize_words(new);
    let ops = myers_diff(&a, &b);
    let mut old_segs: Vec<Seg> = Vec::new();
    let mut new_segs: Vec<Seg> = Vec::new();
    for (kind, tok) in ops {
        match kind {
            DiffKind::Equal => {
                append_seg(&mut old_segs, "same", &tok);
                append_seg(&mut new_segs, "same", &tok);
            }
            DiffKind::Delete => append_seg(&mut old_segs, "del", &tok),
            DiffKind::Insert => append_seg(&mut new_segs, "ins", &tok),
        }
    }
    (old_segs, new_segs)
}

fn append_seg(segs: &mut Vec<Seg>, kind: &str, tok: &str) {
    if tok.is_empty() {
        return;
    }
    if let Some(last) = segs.last_mut() {
        if last.kind == kind {
            last.text.push_str(tok);
            last.words += count_words(&[tok.to_string()]);
            return;
        }
    }
    segs.push(Seg::plain(kind, tok));
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareRow {
    /// "context", "change", "del", "ins" or "gap".
    pub kind: String,
    pub old_no: String,
    pub new_no: String,
    pub old_segs: Vec<Seg>,
    pub new_segs: Vec<Seg>,
    pub gap_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareResult {
    pub rows: Vec<CompareRow>,
    pub old_lines: usize,
    pub new_lines: usize,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub added_words: usize,
    pub removed_words: usize,
    pub changed: bool,
}

fn lines_of(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    match s.strip_suffix('\n') {
        Some(without) => without.split('\n').collect(),
        None => s.split('\n').collect(),
    }
}

fn context_row(text: &str, old_no: usize, new_no: usize) -> CompareRow {
    CompareRow {
        kind: "context".into(),
        old_no: old_no.to_string(),
        new_no: new_no.to_string(),
        old_segs: vec![Seg::plain("same", text)],
        new_segs: vec![Seg::plain("same", text)],
        gap_label: String::new(),
    }
}

/// Produce a side-by-side, line-numbered comparison with inline word highlights
/// and collapsing of long unchanged stretches (`context` lines kept at edges).
pub fn compare_texts(old: &str, new: &str, context: usize) -> CompareResult {
    let a_lines = lines_of(old);
    let b_lines = lines_of(new);
    let a_owned: Vec<String> = a_lines.iter().map(|s| s.to_string()).collect();
    let b_owned: Vec<String> = b_lines.iter().map(|s| s.to_string()).collect();
    let ops = myers_diff(&a_owned, &b_owned);

    let mut rows = Vec::new();
    let mut old_no = 1usize;
    let mut new_no = 1usize;
    let (mut added_lines, mut removed_lines) = (0usize, 0usize);
    let (mut added_words, mut removed_words) = (0usize, 0usize);
    let mut i = 0usize;

    while i < ops.len() {
        if ops[i].0 == DiffKind::Equal {
            let start = i;
            while i < ops.len() && ops[i].0 == DiffKind::Equal {
                i += 1;
            }
            let run = &ops[start..i];
            if context > 0 && run.len() > 2 * context + 2 {
                let hidden = run.len() - 2 * context;
                for (_, t) in &run[..context] {
                    rows.push(context_row(t, old_no, new_no));
                    old_no += 1;
                    new_no += 1;
                }
                rows.push(CompareRow {
                    kind: "gap".into(),
                    old_no: String::new(),
                    new_no: String::new(),
                    old_segs: Vec::new(),
                    new_segs: Vec::new(),
                    gap_label: format!(
                        "⋯ {hidden} unchanged line{} hidden ⋯",
                        if hidden == 1 { "" } else { "s" }
                    ),
                });
                old_no += hidden;
                new_no += hidden;
                for (_, t) in &run[run.len() - context..] {
                    rows.push(context_row(t, old_no, new_no));
                    old_no += 1;
                    new_no += 1;
                }
            } else {
                for (_, t) in run {
                    rows.push(context_row(t, old_no, new_no));
                    old_no += 1;
                    new_no += 1;
                }
            }
        } else {
            let start = i;
            while i < ops.len() && ops[i].0 != DiffKind::Equal {
                i += 1;
            }
            let group = &ops[start..i];
            let dels: Vec<&str> = group
                .iter()
                .filter(|(k, _)| *k == DiffKind::Delete)
                .map(|(_, t)| t.as_str())
                .collect();
            let ins: Vec<&str> = group
                .iter()
                .filter(|(k, _)| *k == DiffKind::Insert)
                .map(|(_, t)| t.as_str())
                .collect();
            let common = dels.len().min(ins.len());
            for k in 0..common {
                let (old_segs, new_segs) = word_diff_sides(dels[k], ins[k]);
                for s in &old_segs {
                    if s.kind == "del" {
                        removed_words += s.words;
                    }
                }
                for s in &new_segs {
                    if s.kind == "ins" {
                        added_words += s.words;
                    }
                }
                rows.push(CompareRow {
                    kind: "change".into(),
                    old_no: old_no.to_string(),
                    new_no: new_no.to_string(),
                    old_segs,
                    new_segs,
                    gap_label: String::new(),
                });
                old_no += 1;
                new_no += 1;
                removed_lines += 1;
                added_lines += 1;
            }
            for d in &dels[common..] {
                removed_words += count_words(&tokenize_words(d));
                rows.push(CompareRow {
                    kind: "del".into(),
                    old_no: old_no.to_string(),
                    new_no: String::new(),
                    old_segs: vec![Seg::plain("del", d)],
                    new_segs: Vec::new(),
                    gap_label: String::new(),
                });
                old_no += 1;
                removed_lines += 1;
            }
            for ins_line in &ins[common..] {
                added_words += count_words(&tokenize_words(ins_line));
                rows.push(CompareRow {
                    kind: "ins".into(),
                    old_no: String::new(),
                    new_no: new_no.to_string(),
                    old_segs: Vec::new(),
                    new_segs: vec![Seg::plain("ins", ins_line)],
                    gap_label: String::new(),
                });
                new_no += 1;
                added_lines += 1;
            }
        }
    }

    CompareResult {
        rows,
        old_lines: a_lines.len(),
        new_lines: b_lines.len(),
        added_lines,
        removed_lines,
        added_words,
        removed_words,
        changed: !(old == new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lcs_len<T: PartialEq>(a: &[T], b: &[T]) -> usize {
        let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in 0..a.len() {
            for j in 0..b.len() {
                if a[i] == b[j] {
                    dp[i + 1][j + 1] = dp[i][j] + 1;
                } else {
                    dp[i + 1][j + 1] = dp[i][j + 1].max(dp[i + 1][j]);
                }
            }
        }
        dp[a.len()][b.len()]
    }

    fn apply_ops(a: &[String], b: &[String], ops: &[(DiffKind, String)]) -> Vec<String> {
        let mut out = Vec::new();
        let mut ia = 0usize;
        let mut ib = 0usize;
        for (kind, val) in ops {
            match kind {
                DiffKind::Equal => {
                    assert_eq!(&a[ia], val, "equal op must match source a");
                    assert_eq!(&b[ib], val, "equal op must match target b");
                    out.push(val.clone());
                    ia += 1;
                    ib += 1;
                }
                DiffKind::Delete => {
                    assert_eq!(&a[ia], val, "delete op must consume source a");
                    ia += 1;
                }
                DiffKind::Insert => {
                    assert_eq!(&b[ib], val, "insert op must consume target b");
                    out.push(val.clone());
                    ib += 1;
                }
            }
        }
        assert_eq!(ia, a.len(), "all source elements consumed");
        assert_eq!(ib, b.len(), "all target elements consumed");
        assert_eq!(&out, b, "applying ops to a produces b");
        out
    }

    fn check_optimal(a: Vec<String>, b: Vec<String>) {
        let ops = myers_diff(&a, &b);
        apply_ops(&a, &b, &ops);
        let dels = ops.iter().filter(|(k, _)| *k == DiffKind::Delete).count();
        let ins = ops.iter().filter(|(k, _)| *k == DiffKind::Insert).count();
        let lcs = lcs_len(&a, &b);
        assert_eq!(dels, a.len() - lcs, "minimal deletions for {a:?} -> {b:?}");
        assert_eq!(ins, b.len() - lcs, "minimal insertions for {a:?} -> {b:?}");
    }

    #[test]
    fn myers_matches_bruteforce_lcs_oracle() {
        // Deterministic PRNG (xorshift64) for reproducible exhaustive-style fuzz.
        let mut seed: u64 = 0x9E3779B97F4A7C15;
        let mut next_u64 = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let alphabet = ["a", "b", "c", "d", "é", "🦀"];
        for _ in 0..5000 {
            let la = (next_u64() % 24) as usize;
            let lb = (next_u64() % 24) as usize;
            let a: Vec<String> = (0..la)
                .map(|_| alphabet[(next_u64() as usize) % alphabet.len()].to_string())
                .collect();
            let b: Vec<String> = (0..lb)
                .map(|_| alphabet[(next_u64() as usize) % alphabet.len()].to_string())
                .collect();
            check_optimal(a, b);
        }
        check_optimal(vec![], vec![]);
        check_optimal(vec!["x".into()], vec![]);
        check_optimal(vec![], vec!["x".into()]);
    }

    #[test]
    fn myers_falls_back_safely_above_edit_distance_budget() {
        // Completely disjoint 1,500-line documents exceed MAX_EDIT_DISTANCE (1200)
        // and exercise coarse_middle: reconstruction must still be exact.
        let a: Vec<String> = (0..1500).map(|i| format!("old line {i}")).collect();
        let b: Vec<String> = (0..1500).map(|i| format!("new line {i}")).collect();
        let ops = myers_diff(&a, &b);
        apply_ops(&a, &b, &ops);
    }

    #[test]
    fn word_tokenization_is_lossless_and_unicode_safe() {
        for s in [
            "",
            "Hello, world! Don't forget l'écrivain — 100% 🦀.\n\nNext line",
            "   leading and trailing   ",
            "\n\n",
            "日本語のテキストと English words",
        ] {
            let toks = tokenize_words(s);
            assert_eq!(toks.concat(), s, "roundtrip failed for {s:?}");
        }
    }

    #[test]
    fn word_diff_highlights_only_changed_words() {
        let (old_s, new_s) = word_diff_sides("the quick brown fox", "the quick red fox");
        assert_eq!(
            old_s.iter().map(|s| s.text.as_str()).collect::<String>(),
            "the quick brown fox"
        );
        assert_eq!(
            new_s.iter().map(|s| s.text.as_str()).collect::<String>(),
            "the quick red fox"
        );
        assert_eq!(
            old_s
                .iter()
                .filter(|s| s.kind == "del")
                .map(|s| s.text.as_str())
                .collect::<String>(),
            "brown"
        );
        assert_eq!(
            new_s
                .iter()
                .filter(|s| s.kind == "ins")
                .map(|s| s.text.as_str())
                .collect::<String>(),
            "red"
        );
        assert_eq!(
            old_s
                .iter()
                .filter(|s| s.kind == "del")
                .map(|s| s.words)
                .sum::<usize>(),
            1
        );
    }

    #[test]
    fn word_diff_handles_punctuation_heavy_insertions() {
        let old = "the quick brown fox";
        let new = "the quick <script>alert(1)</script> fox";
        let (old_s, new_s) = word_diff_sides(old, new);
        assert_eq!(
            old_s.iter().map(|s| s.text.as_str()).collect::<String>(),
            old,
            "old_s={old_s:?}"
        );
        assert_eq!(
            new_s.iter().map(|s| s.text.as_str()).collect::<String>(),
            new,
            "new_s={new_s:?}"
        );
    }

    #[test]
    fn compare_texts_numbers_lines_collapses_gaps_and_counts_stats() {
        let old = (1..=20)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let new = (1..=20)
            .map(|i| {
                if i == 10 {
                    "changed ten".to_string()
                } else {
                    format!("line {i}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let res = compare_texts(&old, &new, 2);
        assert!(res.changed);
        assert_eq!(res.old_lines, 20);
        assert_eq!(res.new_lines, 20);
        assert_eq!(res.removed_lines, 1);
        assert_eq!(res.added_lines, 1);
        assert_eq!(res.removed_words, 2); // "line" and "10" both replaced
        assert_eq!(res.added_words, 2); // "changed" and "ten"

        // Line numbers around the edit and collapsed gaps are accurate.
        let gap_count = res.rows.iter().filter(|r| r.kind == "gap").count();
        assert_eq!(
            gap_count, 2,
            "two collapsed regions before and after line 10"
        );
        let change = res.rows.iter().find(|r| r.kind == "change").unwrap();
        assert_eq!(change.old_no, "10");
        assert_eq!(change.new_no, "10");

        // Identical texts produce no changes and one unchanged row set.
        let same = compare_texts("a\nb\n", "a\nb\n", 2);
        assert!(!same.changed);
        assert_eq!(same.rows.len(), 2);
        assert!(same.rows.iter().all(|r| r.kind == "context"));
    }
}
