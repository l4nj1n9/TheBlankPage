//! Author statistics: pure-Rust aggregation over editorial and live-performance data.
//!
//! Definitions (kept explicit so labels never overstate what is measured):
//! - "Active" library items exclude anything in Trash (`deleted_at` set, or performance
//!   `status = 'trashed'` / `trashed_at` set). Revisions of non-active texts are excluded.
//! - Word counts use `split_whitespace()` so totals match performance page word counts.
//! - All calendar days and daily buckets are local days in the configured site timezone
//!   (`tz`, UTC by default, consistent with `datetime::format_display_tz`).
//! - "Words added" (gross) sums positive word-count deltas between consecutive revisions
//!   of each text (creation of a text counts from 0) for revisions created in the window.
//! - "Net change" (30d) sums, per text, `current_revision_words - words_at_window_start`
//!   where `words_at_window_start` is the words of the latest revision created before the
//!   window (0 when the text had none). Unlike gross additions, deletions reduce net change.
//! - A calendar day is "active" for streak purposes when at least one revision was saved
//!   on an active text OR at least one `text_insert` event was recorded on a non-trashed
//!   performance on that day. Current streak counts consecutive active days ending today,
//!   or ending yesterday when today has no activity yet (the day is still in progress).

use serde::Deserialize;
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use time::format_description::well_known::Rfc3339;
use time::macros::format_description;
use time::{Date, Duration, OffsetDateTime, PrimitiveDateTime, Time};

#[derive(Debug, Clone)]
pub struct WorkInput {
    pub id: String,
    pub title: String,
    pub visibility: String,
}

#[derive(Debug, Clone)]
pub struct TextInput {
    pub id: String,
    pub work_id: String,
    pub title: String,
    pub visibility: String,
    pub current_revision_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RevisionInput {
    pub id: String,
    pub text_id: String,
    pub content_text: String,
    pub source: String,
    pub visibility: String,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct PerformanceInput {
    pub id: String,
    pub status: String,
    pub visibility: String,
    pub published: bool,
    pub target_kind: Option<String>,
    pub target_value: Option<i64>,
    pub final_text: Option<String>,
    pub actual_started_at: Option<String>,
    pub actual_ended_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct EventInput {
    pub kind: String,
    pub payload: String,
    pub recorded_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct StatsInput {
    pub works: Vec<WorkInput>,
    pub texts: Vec<TextInput>,
    pub revisions: Vec<RevisionInput>,
    pub performances: Vec<PerformanceInput>,
    pub events: Vec<EventInput>,
    pub trashed_works: i64,
    pub trashed_texts: i64,
    pub trashed_revisions: i64,
    pub trashed_performances: i64,
}

#[derive(Debug, Clone)]
pub struct DayStat {
    pub date: String,
    pub label: String,
    pub day_num: String,
    pub words_added: i64,
    pub revisions: i64,
    pub sessions: i64,
    pub typed_chars: i64,
    pub bar_pct: u32,
}

#[derive(Debug, Clone)]
pub struct WorkStat {
    pub id: String,
    pub title: String,
    pub visibility: String,
    pub texts_count: i64,
    pub revisions_count: i64,
    pub words: i64,
    pub words_fmt: String,
    pub last_activity: String,
}

#[derive(Debug, Clone)]
pub struct TextStat {
    pub id: String,
    pub title: String,
    pub work_id: String,
    pub work_title: String,
    pub words: i64,
    pub words_fmt: String,
    pub chars: i64,
    pub chars_fmt: String,
    pub revisions_count: i64,
    pub visibility: String,
}

#[derive(Debug, Clone)]
pub struct AuthorStats {
    pub works_count: i64,
    pub works_public: i64,
    pub texts_count: i64,
    pub texts_public: i64,
    pub texts_effectively_public: i64,
    pub revisions_total: i64,
    pub revisions_manual: i64,
    pub revisions_performance: i64,
    pub corpus_words: i64,
    pub corpus_words_fmt: String,
    pub corpus_chars: i64,
    pub corpus_chars_fmt: String,
    pub public_words: i64,
    pub public_words_fmt: String,

    pub trashed_works: i64,
    pub trashed_texts: i64,
    pub trashed_revisions: i64,
    pub trashed_performances: i64,
    pub trash_total: i64,

    pub current_streak: i64,
    pub longest_streak: i64,
    pub active_days_30: i64,
    pub words_added_7d: i64,
    pub words_added_7d_fmt: String,
    pub words_added_30d: i64,
    pub words_added_30d_fmt: String,
    pub net_words_30d: i64,
    pub net_words_30d_fmt: String,
    pub avg_words_per_active_day_30: i64,
    pub daily: Vec<DayStat>,
    pub max_day_words: i64,

    pub perf_draft: i64,
    pub perf_scheduled: i64,
    pub perf_active: i64,
    pub perf_completed: i64,
    pub perf_cancelled: i64,
    pub perf_public: i64,
    pub perf_sessions_total: i64,
    pub perf_duration_total_fmt: String,
    pub perf_duration_avg_fmt: String,
    pub perf_duration_count: i64,
    pub targets_total: i64,
    pub targets_met: i64,
    pub targets_pct: i64,

    pub typed_chars_total: i64,
    pub typed_chars_total_fmt: String,
    pub typed_chars_30d_fmt: String,
    pub pasted_chars_total_fmt: String,
    pub text_events_total: i64,
    pub text_events_total_fmt: String,

    pub work_rows: Vec<WorkStat>,
    pub top_texts: Vec<TextStat>,
    pub timezone_label: String,
}

/// Count words consistently with performance pages (`split_whitespace`).
pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// Format an integer with comma thousands separators (locale-independent, handles i64::MIN).
pub fn fmt_thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*b as char);
    }
    out
}

pub fn fmt_signed_thousands(n: i64) -> String {
    if n > 0 {
        format!("+{}", fmt_thousands(n))
    } else {
        fmt_thousands(n)
    }
}

/// Compact duration display: `45s`, `3m`, `2m 05s`, `1h 02m`.
pub fn format_duration_short(secs: i64) -> String {
    if secs <= 0 {
        return "0m".to_string();
    }
    if secs < 60 {
        return format!("{secs}s");
    }
    let m = secs / 60;
    let s = secs % 60;
    if m < 60 {
        if s == 0 {
            format!("{m}m")
        } else {
            format!("{m}m {s:02}s")
        }
    } else {
        format!("{}h {:02}m", m / 60, m % 60)
    }
}

fn parse_ts(s: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s, &Rfc3339).ok()
}

fn local_date(ts: &str, tz: &crate::tz::Tz) -> Option<Date> {
    parse_ts(ts).map(|dt| tz.to_local(dt).date())
}

#[derive(Deserialize)]
struct PayloadText {
    text: String,
}

fn payload_text_chars(payload: &str) -> i64 {
    serde_json::from_str::<PayloadText>(payload)
        .map(|p| p.text.chars().count() as i64)
        .unwrap_or(0)
}

struct RevMeta {
    idx: usize,
    words: i64,
    chars: i64,
    ts: Option<OffsetDateTime>,
    day: Option<Date>,
}

pub async fn load_stats_input(pool: &SqlitePool) -> Result<StatsInput, sqlx::Error> {
    let works = sqlx::query("SELECT id, title, visibility FROM works WHERE deleted_at IS NULL")
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|r| WorkInput {
            id: r.get("id"),
            title: r.get("title"),
            visibility: r.get("visibility"),
        })
        .collect();

    let texts = sqlx::query(
        "SELECT id, work_id, title, visibility, current_revision_id FROM texts WHERE deleted_at IS NULL",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| TextInput {
        id: r.get("id"),
        work_id: r.get("work_id"),
        title: r.get("title"),
        visibility: r.get("visibility"),
        current_revision_id: r.get("current_revision_id"),
    })
    .collect();

    // Chronological order per text using numeric julianday + insertion tiebreak (rowid),
    // never string compare on RFC3339 (which orders 'Z' after '.').
    let revisions = sqlx::query(
        "SELECT id, text_id, content_text, source, visibility, created_at FROM revisions WHERE deleted_at IS NULL ORDER BY julianday(created_at) ASC, rowid ASC",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| RevisionInput {
        id: r.get("id"),
        text_id: r.get("text_id"),
        content_text: r.get("content_text"),
        source: r.get("source"),
        visibility: r.get("visibility"),
        created_at: r.get("created_at"),
    })
    .collect();

    let performances = sqlx::query(
        "SELECT id, status, visibility, published, target_kind, target_value, final_text, actual_started_at, actual_ended_at, created_at \
         FROM performances WHERE status != 'trashed' AND trashed_at IS NULL",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| {
        let published: i64 = r.get("published");
        PerformanceInput {
            id: r.get("id"),
            status: r.get("status"),
            visibility: r.get("visibility"),
            published: published != 0,
            target_kind: r.get("target_kind"),
            target_value: r.get("target_value"),
            final_text: r.get("final_text"),
            actual_started_at: r.get("actual_started_at"),
            actual_ended_at: r.get("actual_ended_at"),
            created_at: r.get("created_at"),
        }
    })
    .collect();

    let events = sqlx::query(
        "SELECT e.kind AS kind, e.payload AS payload, e.recorded_at AS recorded_at \
         FROM event_log_events e \
         WHERE e.kind IN ('text_insert','text_replace','text_paste','text_delete') \
           AND e.log_id IN (SELECT log_id FROM performances WHERE status != 'trashed' AND trashed_at IS NULL)",
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(|r| EventInput {
        kind: r.get("kind"),
        payload: r.get("payload"),
        recorded_at: r.get("recorded_at"),
    })
    .collect();

    let count_scalar = |sql: &'static str| {
        let pool = pool.clone();
        async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(&pool).await }
    };

    Ok(StatsInput {
        works,
        texts,
        revisions,
        performances,
        events,
        trashed_works: count_scalar("SELECT COUNT(*) FROM works WHERE deleted_at IS NOT NULL")
            .await?,
        trashed_texts: count_scalar("SELECT COUNT(*) FROM texts WHERE deleted_at IS NOT NULL")
            .await?,
        trashed_revisions: count_scalar(
            "SELECT COUNT(*) FROM revisions WHERE deleted_at IS NOT NULL",
        )
        .await?,
        trashed_performances: count_scalar(
            "SELECT COUNT(*) FROM performances WHERE status = 'trashed' OR trashed_at IS NOT NULL",
        )
        .await?,
    })
}

pub fn compute_author_stats(
    input: &StatsInput,
    now: OffsetDateTime,
    time_format: &str,
    tz: &crate::tz::Tz,
) -> AuthorStats {
    let today = tz.to_local(now).date();
    let start30 = today - Duration::days(29);
    let start7 = today - Duration::days(6);
    let date_fmt = format_description!("[year]-[month]-[day]");
    let label_fmt = format_description!("[month]-[day]");
    let day_num_fmt = format_description!("[day]");

    let works_by_id: HashMap<&str, &WorkInput> =
        input.works.iter().map(|w| (w.id.as_str(), w)).collect();
    let active_texts: Vec<&TextInput> = input
        .texts
        .iter()
        .filter(|t| works_by_id.contains_key(t.work_id.as_str()))
        .collect();
    let active_text_ids: HashMap<&str, &TextInput> =
        active_texts.iter().map(|t| (t.id.as_str(), *t)).collect();

    // Active revisions (non-deleted, belonging to an active text in an active work).
    let active_revs: Vec<&RevisionInput> = input
        .revisions
        .iter()
        .filter(|r| active_text_ids.contains_key(r.text_id.as_str()))
        .collect();

    let mut metas: Vec<RevMeta> = Vec::with_capacity(active_revs.len());
    let mut revs_by_text: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, r) in active_revs.iter().enumerate() {
        metas.push(RevMeta {
            idx: i,
            words: count_words(&r.content_text) as i64,
            chars: r.content_text.chars().count() as i64,
            ts: parse_ts(&r.created_at),
            day: local_date(&r.created_at, tz),
        });
        revs_by_text.entry(r.text_id.as_str()).or_default().push(i);
    }
    // Sort each text's revisions chronologically by timestamp with input-order tiebreak.
    for indices in revs_by_text.values_mut() {
        indices.sort_by_key(|i| (metas[*i].ts, metas[*i].idx));
    }

    let mut corpus_words = 0i64;
    let mut corpus_chars = 0i64;
    let mut public_words = 0i64;
    let mut texts_effectively_public = 0i64;
    let mut words_added_7d = 0i64;
    let mut words_added_30d = 0i64;
    let mut net_words_30d = 0i64;

    let mut daily = Vec::with_capacity(30);
    let mut day_index: HashMap<Date, usize> = HashMap::with_capacity(30);
    for i in 0..30i64 {
        let d = start30 + Duration::days(i);
        day_index.insert(d, daily.len());
        daily.push(DayStat {
            date: d.format(&date_fmt).unwrap_or_default(),
            label: d.format(&label_fmt).unwrap_or_default(),
            day_num: d.format(&day_num_fmt).unwrap_or_default(),
            words_added: 0,
            revisions: 0,
            sessions: 0,
            typed_chars: 0,
            bar_pct: 0,
        });
    }

    let mut active_days: BTreeSet<Date> = BTreeSet::new();
    // Per-work accumulators: (texts_count, revisions_count, words, max_activity_ts).
    let mut work_acc: HashMap<&str, (i64, i64, i64, Option<OffsetDateTime>)> = HashMap::new();
    // Per-text current words/revision count for top-text table.
    let mut text_cur_words: HashMap<&str, i64> = HashMap::new();
    let mut text_cur_chars: HashMap<&str, i64> = HashMap::new();

    for t in &active_texts {
        let work = works_by_id[t.work_id.as_str()];
        let text_effectively_public = work.visibility == "public" && t.visibility == "public";
        if text_effectively_public {
            texts_effectively_public += 1;
        }

        let empty = Vec::new();
        let indices = revs_by_text.get(t.id.as_str()).unwrap_or(&empty);

        // Current revision: explicit pointer first, then latest non-deleted by time/order.
        let cur_meta_idx = t
            .current_revision_id
            .as_deref()
            .and_then(|cid| indices.iter().copied().find(|i| active_revs[*i].id == cid))
            .or_else(|| indices.last().copied());

        if let Some(ci) = cur_meta_idx {
            let m = &metas[ci];
            let r = active_revs[m.idx];
            corpus_words += m.words;
            corpus_chars += m.chars;
            if text_effectively_public && r.visibility == "public" {
                public_words += m.words;
            }
            text_cur_words.insert(t.id.as_str(), m.words);
            text_cur_chars.insert(t.id.as_str(), m.chars);
        } else {
            text_cur_words.insert(t.id.as_str(), 0);
            text_cur_chars.insert(t.id.as_str(), 0);
        }

        // Revisions-per-work aggregates (computed once per work below via text groupings).
        // Words at start of 30d window: latest revision before start30 midnight in site timezone.
        let window_start_ts = tz
            .local_to_utc(PrimitiveDateTime::new(start30, Time::MIDNIGHT))
            .unwrap_or_else(|| start30.midnight().assume_utc());
        let mut words_at_window_start = 0i64;
        for i in indices {
            if metas[*i].ts.map(|ts| ts < window_start_ts).unwrap_or(false) {
                words_at_window_start = metas[*i].words;
            }
        }
        if let Some(ci) = cur_meta_idx {
            net_words_30d += metas[ci].words - words_at_window_start;
        } else {
            net_words_30d -= words_at_window_start;
        }

        // Gross word additions and per-day revision metrics.
        let mut prev_words = 0i64;
        for i in indices {
            let m = &metas[*i];
            let gross = (m.words - prev_words).max(0);
            prev_words = m.words;

            if let Some(day) = m.day {
                active_days.insert(day);
                if day >= start30 && day <= today {
                    if let Some(slot) = day_index.get(&day).and_then(|ix| daily.get_mut(*ix)) {
                        slot.words_added += gross;
                        slot.revisions += 1;
                    }
                }
                if day >= start30 && day <= today {
                    words_added_30d += gross;
                }
                if day >= start7 && day <= today {
                    words_added_7d += gross;
                }
            }
        }

        // Fold this text into its work's aggregates (revisions count, words, last activity).
        let entry = work_acc
            .entry(t.work_id.as_str())
            .or_insert((0, 0, 0, None));
        entry.0 += 1;
        entry.1 += indices.len() as i64;
        entry.2 += text_cur_words.get(t.id.as_str()).copied().unwrap_or(0);
        for i in indices {
            if let Some(ts) = metas[*i].ts {
                if entry.3.map(|cur| ts > cur).unwrap_or(true) {
                    entry.3 = Some(ts);
                }
            }
        }
    }

    // Performances aggregates (non-trashed).
    let mut perf_draft = 0i64;
    let mut perf_scheduled = 0i64;
    let mut perf_active = 0i64;
    let mut perf_completed = 0i64;
    let mut perf_cancelled = 0i64;
    let mut perf_public = 0i64;
    let mut duration_total_secs = 0i64;
    let mut duration_count = 0i64;
    let mut targets_total = 0i64;
    let mut targets_met = 0i64;

    for p in &input.performances {
        match p.status.as_str() {
            "draft" => perf_draft += 1,
            "scheduled" => perf_scheduled += 1,
            "active" => perf_active += 1,
            "completed" => perf_completed += 1,
            "cancelled" => perf_cancelled += 1,
            _ => {}
        }
        if p.published || p.visibility == "public" {
            perf_public += 1;
        }

        if let (Some(start_s), Some(end_s)) = (&p.actual_started_at, &p.actual_ended_at) {
            if let (Some(start), Some(end)) = (parse_ts(start_s), parse_ts(end_s)) {
                let secs = (end - start).whole_seconds();
                if secs > 0 && p.status == "completed" {
                    duration_total_secs += secs;
                    duration_count += 1;
                }
            }
        }
        if let Some(start_day) = p
            .actual_started_at
            .as_deref()
            .and_then(|s| local_date(s, tz))
        {
            if start_day >= start30 && start_day <= today {
                if let Some(slot) = day_index.get(&start_day).and_then(|ix| daily.get_mut(*ix)) {
                    slot.sessions += 1;
                }
            }
        }

        if p.status == "completed" {
            if let (Some(kind), Some(target)) = (p.target_kind.as_deref(), p.target_value) {
                if target > 0 {
                    // Target achievement shares TargetKind::count_achieved with public pages
                    // and the live editor ("words" or "characters (no spaces)").
                    let achieved = match crate::performance::TargetKind::parse(kind) {
                        Some(k) => p
                            .final_text
                            .as_deref()
                            .map(|t| k.count_achieved(t))
                            .unwrap_or(0),
                        None => -1,
                    };
                    if achieved >= 0 {
                        targets_total += 1;
                        if achieved >= target {
                            targets_met += 1;
                        }
                    }
                }
            }
        }
    }

    // Event log aggregates (non-trashed logs only, already filtered in SQL loader).
    let mut typed_chars_total = 0i64;
    let mut typed_chars_30d = 0i64;
    let mut pasted_chars_total = 0i64;
    let mut text_events_total = 0i64;
    for e in &input.events {
        let day = local_date(&e.recorded_at, tz);
        match e.kind.as_str() {
            "text_insert" => {
                let n = payload_text_chars(&e.payload);
                typed_chars_total += n;
                if let Some(d) = day {
                    active_days.insert(d);
                    if d >= start30 && d <= today {
                        typed_chars_30d += n;
                        if let Some(slot) = day_index.get(&d).and_then(|ix| daily.get_mut(*ix)) {
                            slot.typed_chars += n;
                        }
                    }
                }
            }
            "text_paste" => {
                pasted_chars_total += payload_text_chars(&e.payload);
            }
            "text_replace" | "text_delete" => {}
            _ => continue,
        }
        text_events_total += 1;
    }

    // Streaks and active-day count over combined revision + typing active days.
    let active_days_30 = active_days
        .iter()
        .filter(|d| **d >= start30 && **d <= today)
        .count() as i64;

    let mut longest_streak = 0i64;
    let mut run = 0i64;
    let mut prev_day: Option<Date> = None;
    for d in &active_days {
        if prev_day
            .map(|p| *d - p == Duration::days(1))
            .unwrap_or(false)
        {
            run += 1;
        } else {
            run = 1;
        }
        if run > longest_streak {
            longest_streak = run;
        }
        prev_day = Some(*d);
    }
    let mut cursor = if active_days.contains(&today) {
        today
    } else {
        today - Duration::days(1)
    };
    let mut current_streak = 0i64;
    while active_days.contains(&cursor) {
        current_streak += 1;
        cursor -= Duration::days(1);
    }

    let max_day_words = daily
        .iter()
        .map(|d| d.words_added)
        .max()
        .unwrap_or(0)
        .max(0);
    for d in daily.iter_mut() {
        d.bar_pct = if max_day_words > 0 {
            ((d.words_added.max(0) * 100) / max_day_words) as u32
        } else {
            0
        };
    }

    let revisions_total = active_revs.len() as i64;
    let revisions_manual = active_revs.iter().filter(|r| r.source == "manual").count() as i64;
    let revisions_performance = active_revs
        .iter()
        .filter(|r| r.source == "performance")
        .count() as i64;
    let texts_count = active_texts.len() as i64;
    let texts_public = active_texts
        .iter()
        .filter(|t| t.visibility == "public")
        .count() as i64;
    let works_count = input.works.len() as i64;
    let works_public = input
        .works
        .iter()
        .filter(|w| w.visibility == "public")
        .count() as i64;

    let mut work_rows: Vec<WorkStat> = input
        .works
        .iter()
        .map(|w| {
            let (texts_count, revisions_count, words, last_ts) = work_acc
                .get(w.id.as_str())
                .cloned()
                .unwrap_or((0, 0, 0, None));
            WorkStat {
                id: w.id.clone(),
                title: w.title.clone(),
                visibility: w.visibility.clone(),
                texts_count,
                revisions_count,
                words,
                words_fmt: fmt_thousands(words),
                last_activity: last_ts
                    .map(|ts| {
                        ts.format(&Rfc3339)
                            .map(|s| crate::datetime::format_display_tz(&s, time_format, tz))
                            .unwrap_or_default()
                    })
                    .unwrap_or_default(),
            }
        })
        .collect();
    work_rows.sort_by(|a, b| {
        b.words
            .cmp(&a.words)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });

    let mut top_texts: Vec<TextStat> = active_texts
        .iter()
        .filter_map(|t| {
            let words = text_cur_words.get(t.id.as_str()).copied().unwrap_or(0);
            if words <= 0 {
                return None;
            }
            let chars = text_cur_chars.get(t.id.as_str()).copied().unwrap_or(0);
            let revisions_count = revs_by_text
                .get(t.id.as_str())
                .map(|v| v.len() as i64)
                .unwrap_or(0);
            let work = works_by_id.get(t.work_id.as_str())?;
            Some(TextStat {
                id: t.id.clone(),
                title: t.title.clone(),
                work_id: work.id.clone(),
                work_title: work.title.clone(),
                words,
                words_fmt: fmt_thousands(words),
                chars,
                chars_fmt: fmt_thousands(chars),
                revisions_count,
                visibility: t.visibility.clone(),
            })
        })
        .collect();
    top_texts.sort_by(|a, b| {
        b.words
            .cmp(&a.words)
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    top_texts.truncate(8);

    let perf_sessions_total =
        perf_draft + perf_scheduled + perf_active + perf_completed + perf_cancelled;
    let perf_duration_avg_secs = if duration_count > 0 {
        duration_total_secs / duration_count
    } else {
        0
    };
    let targets_pct = if targets_total > 0 {
        targets_met * 100 / targets_total
    } else {
        0
    };
    let avg_words_per_active_day_30 = if active_days_30 > 0 {
        words_added_30d / active_days_30
    } else {
        0
    };

    AuthorStats {
        works_count,
        works_public,
        texts_count,
        texts_public,
        texts_effectively_public,
        revisions_total,
        revisions_manual,
        revisions_performance,
        corpus_words,
        corpus_words_fmt: fmt_thousands(corpus_words),
        corpus_chars,
        corpus_chars_fmt: fmt_thousands(corpus_chars),
        public_words,
        public_words_fmt: fmt_thousands(public_words),

        trashed_works: input.trashed_works,
        trashed_texts: input.trashed_texts,
        trashed_revisions: input.trashed_revisions,
        trashed_performances: input.trashed_performances,
        trash_total: input.trashed_works
            + input.trashed_texts
            + input.trashed_revisions
            + input.trashed_performances,

        current_streak,
        longest_streak,
        active_days_30,
        words_added_7d,
        words_added_7d_fmt: fmt_thousands(words_added_7d),
        words_added_30d,
        words_added_30d_fmt: fmt_thousands(words_added_30d),
        net_words_30d,
        net_words_30d_fmt: fmt_signed_thousands(net_words_30d),
        avg_words_per_active_day_30,
        daily,
        max_day_words,

        perf_draft,
        perf_scheduled,
        perf_active,
        perf_completed,
        perf_cancelled,
        perf_public,
        perf_sessions_total,
        perf_duration_total_fmt: format_duration_short(duration_total_secs),
        perf_duration_avg_fmt: format_duration_short(perf_duration_avg_secs),
        perf_duration_count: duration_count,
        targets_total,
        targets_met,
        targets_pct,

        typed_chars_total,
        typed_chars_total_fmt: fmt_thousands(typed_chars_total),
        typed_chars_30d_fmt: fmt_thousands(typed_chars_30d),
        pasted_chars_total_fmt: fmt_thousands(pasted_chars_total),
        text_events_total,
        text_events_total_fmt: fmt_thousands(text_events_total),

        work_rows,
        top_texts,
        timezone_label: tz.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> String {
        s.to_string()
    }

    fn rev(
        id: &str,
        text_id: &str,
        content: &str,
        source: &str,
        vis: &str,
        ts: &str,
    ) -> RevisionInput {
        RevisionInput {
            id: at(id),
            text_id: at(text_id),
            content_text: at(content),
            source: at(source),
            visibility: at(vis),
            created_at: at(ts),
        }
    }

    #[test]
    fn formatting_helpers_handle_signs_and_boundaries() {
        assert_eq!(fmt_thousands(0), "0");
        assert_eq!(fmt_thousands(999), "999");
        assert_eq!(fmt_thousands(1000), "1,000");
        assert_eq!(fmt_thousands(1234567), "1,234,567");
        assert_eq!(fmt_thousands(-1234), "-1,234");
        assert_eq!(fmt_thousands(i64::MIN), "-9,223,372,036,854,775,808");
        assert_eq!(fmt_signed_thousands(50), "+50");
        assert_eq!(fmt_signed_thousands(-50), "-50");
        assert_eq!(fmt_signed_thousands(0), "0");

        assert_eq!(format_duration_short(0), "0m");
        assert_eq!(format_duration_short(-10), "0m");
        assert_eq!(format_duration_short(45), "45s");
        assert_eq!(format_duration_short(60), "1m");
        assert_eq!(format_duration_short(125), "2m 05s");
        assert_eq!(format_duration_short(3600), "1h 00m");
        assert_eq!(format_duration_short(3725), "1h 02m");
    }

    #[test]
    fn streaks_today_vs_yesterday_and_longest_gap() {
        // Active on Dec 24, Dec 25, then gap on Dec 26, then Dec 28 and Dec 29 (yesterday),
        // now = Dec 30 08:00 UTC (today has no activity yet -> streak counts back from yesterday).
        let mut input = StatsInput::default();
        input.works.push(WorkInput {
            id: "w1".into(),
            title: "W".into(),
            visibility: "public".into(),
        });
        input.texts.push(TextInput {
            id: "t1".into(),
            work_id: "w1".into(),
            title: "T".into(),
            visibility: "public".into(),
            current_revision_id: Some("r5".into()),
        });
        for (i, day) in [24, 25, 28, 29].into_iter().enumerate() {
            input.revisions.push(rev(
                &format!("r{i}"),
                "t1",
                "one two",
                "manual",
                "public",
                &format!("2026-12-{day:02}T10:00:00Z"),
            ));
        }
        let now = OffsetDateTime::parse("2026-12-30T08:00:00Z", &Rfc3339).unwrap();
        let s = compute_author_stats(&input, now, "YYYY-MM-DD HH:mm", &crate::tz::Tz::utc());
        assert_eq!(
            s.current_streak, 2,
            "Dec 28 + Dec 29 streak still alive on morning of Dec 30"
        );
        assert_eq!(s.longest_streak, 2);

        // Add activity today -> current streak becomes 3.
        input.revisions.push(rev(
            "r5b",
            "t1",
            "one two",
            "manual",
            "public",
            "2026-12-30T07:00:00Z",
        ));
        let s2 = compute_author_stats(&input, now, "YYYY-MM-DD HH:mm", &crate::tz::Tz::utc());
        assert_eq!(s2.current_streak, 3);

        // Dec 20..=23 plus existing Dec 24, 25 form a 6-day run (Dec 20 through Dec 25).
        for day in 20..=23 {
            input.revisions.push(rev(
                &format!("rx{day}"),
                "t1",
                "x",
                "manual",
                "private",
                &format!("2026-12-{day:02}T10:00:00Z"),
            ));
        }
        let s3 = compute_author_stats(&input, now, "YYYY-MM-DD HH:mm", &crate::tz::Tz::utc());
        assert_eq!(s3.longest_streak, 6);
    }

    #[test]
    fn visibility_corpus_gross_and_net_word_metrics_respect_trash_and_work_privacy() {
        let now = OffsetDateTime::parse("2026-12-30T12:00:00Z", &Rfc3339).unwrap();
        let mut input = StatsInput::default();
        input.works.push(WorkInput {
            id: "w_pub".into(),
            title: "Pub".into(),
            visibility: "public".into(),
        });
        input.works.push(WorkInput {
            id: "w_priv".into(),
            title: "Priv".into(),
            visibility: "private".into(),
        });
        // Trashed work: its non-trashed-looking text must be ignored entirely.
        input.trashed_works = 1;
        input.trashed_texts = 1;

        input.texts.push(TextInput {
            id: "t_pub".into(),
            work_id: "w_pub".into(),
            title: "Pub text".into(),
            visibility: "public".into(),
            current_revision_id: Some("t_pub_r2".into()),
        });
        input.texts.push(TextInput {
            id: "t_priv_child".into(),
            work_id: "w_priv".into(),
            title: "Private work text".into(),
            visibility: "public".into(),
            current_revision_id: Some("t_priv_r1".into()),
        });
        input.texts.push(TextInput {
            id: "t_orphan".into(),
            work_id: "w_trashed".into(),
            title: "Orphan".into(),
            visibility: "public".into(),
            current_revision_id: None,
        });

        // t_pub: rev1 (3 words) on Dec 10 (outside 30d window? start30 = Dec 1, so inside 30d -> put rev1 on Nov 20 outside window)
        input.revisions.push(rev(
            "t_pub_r1",
            "t_pub",
            "one two three",
            "manual",
            "public",
            "2026-11-20T10:00:00Z",
        ));
        // rev2: 6 words ("four five six seven eight nine" -> 5 + 3 = 8 words) on Dec 29
        input.revisions.push(rev(
            "t_pub_r2",
            "t_pub",
            "one two three four five six seven eight",
            "performance",
            "public",
            "2026-12-29T10:00:00Z",
        ));
        // A newer NON-current revision (8 words? give it 12 words) exists but current_revision_id still points at r2:
        input.revisions.push(rev(
            "t_pub_r3",
            "t_pub",
            "one two three four five six seven eight nine ten eleven twelve",
            "manual",
            "public",
            "2026-12-29T11:00:00Z",
        ));

        // Private work, public-preference text: NOT effectively public.
        input.revisions.push(rev(
            "t_priv_r1",
            "t_priv_child",
            "alpha beta gamma",
            "manual",
            "public",
            "2026-12-25T10:00:00Z",
        ));

        // Trash counts explicit:
        input.trashed_performances = 2;
        input.trashed_revisions = 4;

        let s = compute_author_stats(&input, now, "YYYY-MM-DD HH:mm", &crate::tz::Tz::utc());
        assert_eq!(s.works_count, 2);
        assert_eq!(s.works_public, 1);
        assert_eq!(s.texts_count, 2, "orphan text of trashed work excluded");
        assert_eq!(s.texts_public, 2);
        assert_eq!(s.texts_effectively_public, 1);
        assert_eq!(s.revisions_total, 4);

        // Current revision of t_pub is r2 (8 words), t_priv current is 3 words -> corpus 11 words.
        assert_eq!(s.corpus_words, 11, "{s:?}");
        assert_eq!(
            s.public_words, 8,
            "only effectively public text's public current revision counts"
        );
        assert_eq!(s.revisions_manual, 3);
        assert_eq!(s.revisions_performance, 1);

        // t_pub at start of window (Dec 1) had r1 = 3 words; current (r2) = 8 words -> +5 net.
        // t_priv did not exist at window start -> +3 net. Total net = +8.
        assert_eq!(
            s.net_words_30d, 8,
            "net uses current_revision words minus window-start words"
        );
        assert_eq!(s.net_words_30d_fmt, "+8");

        // Gross words added in 30d: r2 delta = max(0, 8-3) = 5 on Dec 29, r3 delta = 12-8 = 4 on Dec 29,
        // t_priv_r1 delta = 3 from 0 on Dec 25 -> total gross = 12.
        assert_eq!(s.words_added_30d, 12);
        assert_eq!(s.words_added_7d, 12);
        assert_eq!(s.max_day_words, 9); // Dec 29: 5 + 4 = 9
        let dec29 = s.daily.iter().find(|d| d.date == "2026-12-29").unwrap();
        assert_eq!(dec29.words_added, 9);
        assert_eq!(dec29.revisions, 2);
        assert_eq!(dec29.bar_pct, 100);
        assert_eq!(s.daily.len(), 30);
        assert_eq!(s.daily[0].date, "2026-12-01");
        assert_eq!(s.daily[29].date, "2026-12-30");

        assert_eq!(s.trash_total, 1 + 1 + 4 + 2);
        assert_eq!(s.work_rows.len(), 2);
        assert_eq!(s.work_rows[0].title, "Pub");
        assert_eq!(s.work_rows[0].words, 8);
        assert_eq!(s.work_rows[1].title, "Priv");
        assert_eq!(s.work_rows[1].words, 3);
        assert_eq!(s.top_texts.len(), 2);
        assert_eq!(s.top_texts[0].title, "Pub text");
        assert_eq!(s.top_texts[0].words, 8);
    }

    #[test]
    fn performance_durations_targets_and_event_metrics_ignore_trashed() {
        let now = OffsetDateTime::parse("2026-12-30T12:00:00Z", &Rfc3339).unwrap();
        let mut input = StatsInput::default();
        let mk_perf = |id: &str,
                       status: &str,
                       start: Option<&str>,
                       end: Option<&str>,
                       kind: Option<&str>,
                       target: Option<i64>,
                       fin: Option<&str>| PerformanceInput {
            id: id.into(),
            status: status.into(),
            visibility: "private".into(),
            published: false,
            target_kind: kind.map(str::to_string),
            target_value: target,
            final_text: fin.map(str::to_string),
            actual_started_at: start.map(str::to_string),
            actual_ended_at: end.map(str::to_string),
            created_at: "2026-12-29T09:00:00Z".into(),
        };
        input.performances.push(mk_perf(
            "p1",
            "completed",
            Some("2026-12-29T10:00:00Z"),
            Some("2026-12-29T11:00:00Z"),
            Some("words"),
            Some(100),
            Some("word ".repeat(120).trim()),
        ));
        input.performances.push(mk_perf(
            "p2",
            "completed",
            Some("2026-12-28T10:00:00Z"),
            Some("2026-12-28T10:30:00Z"),
            Some("words"),
            Some(500),
            Some("short text"),
        ));
        // Invalid/inverted timestamps must not poison duration sums.
        input.performances.push(mk_perf(
            "p3",
            "completed",
            Some("2026-12-28T11:00:00Z"),
            Some("2026-12-28T10:00:00Z"),
            None,
            None,
            None,
        ));
        input
            .performances
            .push(mk_perf("p4", "scheduled", None, None, None, None, None));
        input
            .performances
            .push(mk_perf("p5", "cancelled", None, None, None, None, None));
        input
            .performances
            .push(mk_perf("p6", "draft", None, None, None, None, None));

        input.events.push(EventInput {
            kind: "text_insert".into(),
            payload: r#"{"type":"text_insert","pos":0,"text":"héllo"}"#.into(),
            recorded_at: "2026-12-30T08:00:00Z".into(),
        });
        input.events.push(EventInput {
            kind: "text_insert".into(),
            payload: r#"{"type":"text_insert","pos":5,"text":" world"}"#.into(),
            recorded_at: "2026-12-30T08:00:01Z".into(),
        });
        input.events.push(EventInput {
            kind: "text_paste".into(),
            payload: r#"{"type":"text_paste","start":0,"end":0,"text":"abc"}"#.into(),
            recorded_at: "2026-12-30T08:00:02Z".into(),
        });
        input.events.push(EventInput {
            kind: "text_delete".into(),
            payload: r#"{"type":"text_delete","start":0,"end":1}"#.into(),
            recorded_at: "2026-12-30T08:00:03Z".into(),
        });
        // Malformed payload on insert still counts as an edit event, contributes 0 chars.
        input.events.push(EventInput {
            kind: "text_insert".into(),
            payload: "not json".into(),
            recorded_at: "2026-12-30T08:00:04Z".into(),
        });
        // Unknown kinds not counted.
        input.events.push(EventInput {
            kind: "cursor_move".into(),
            payload: "{}".into(),
            recorded_at: "2026-12-30T08:00:05Z".into(),
        });

        let s = compute_author_stats(&input, now, "YYYY-MM-DD HH:mm", &crate::tz::Tz::utc());
        assert_eq!(s.perf_sessions_total, 6);
        assert_eq!(s.perf_completed, 3);
        assert_eq!(s.perf_scheduled, 1);
        assert_eq!(s.perf_cancelled, 1);
        assert_eq!(s.perf_draft, 1);

        // Durations: 60m + 30m = 90m over 2 valid sessions (p3 inverted ignored).
        assert_eq!(s.perf_duration_count, 2);
        assert_eq!(s.perf_duration_total_fmt, "1h 30m");
        assert_eq!(s.perf_duration_avg_fmt, "45m");

        assert_eq!(s.targets_total, 2);
        assert_eq!(s.targets_met, 1);
        assert_eq!(s.targets_pct, 50);

        // Characters target = "no spaces": whitespace must NOT count toward reaching it.
        let mut char_input = StatsInput::default();
        char_input.performances.push(mk_perf(
            "c1",
            "completed",
            Some("2026-12-28T10:00:00Z"),
            Some("2026-12-28T11:00:00Z"),
            Some("characters"),
            Some(8),
            Some("ab cd\n ef gh"), // 11 chars total, 8 non-whitespace characters
        ));
        char_input.performances.push(mk_perf(
            "c2",
            "completed",
            Some("2026-12-28T10:00:00Z"),
            Some("2026-12-28T11:00:00Z"),
            Some("characters"),
            Some(9),
            Some("ab cd\n ef gh"), // would pass only if spaces were counted (11 >= 9, but 8 < 9)
        ));
        let cs = compute_author_stats(&char_input, now, "YYYY-MM-DD HH:mm", &crate::tz::Tz::utc());
        assert_eq!(cs.targets_total, 2);
        assert_eq!(
            cs.targets_met, 1,
            "only the 8 non-space char target is met (8>=8; 8<9 even though 11 total chars)"
        );

        assert_eq!(
            s.typed_chars_total, 11,
            "héllo (5 unicode chars) + ' world' (6) = 11, malformed 0"
        );
        assert_eq!(s.pasted_chars_total_fmt, "3");
        assert_eq!(s.text_events_total, 5);

        let dec30 = s.daily.iter().find(|d| d.date == "2026-12-30").unwrap();
        assert_eq!(dec30.typed_chars, 11);
        assert_eq!(
            s.daily
                .iter()
                .find(|d| d.date == "2026-12-29")
                .unwrap()
                .sessions,
            1
        );
        // Active day today from text_insert events -> current streak >= 1 even without revisions.
        assert_eq!(s.current_streak, 1);
        assert_eq!(s.active_days_30, 1);
    }

    #[test]
    fn day_buckets_and_streaks_follow_configured_timezone() {
        let paris = crate::tz::get("Europe/Paris");
        assert_eq!(paris.name, "Europe/Paris");
        // 23:30 UTC on Dec 29 is 00:30 CET on Dec 30 in Paris.
        let mut input = StatsInput::default();
        input.works.push(WorkInput {
            id: "w".into(),
            title: "W".into(),
            visibility: "private".into(),
        });
        input.texts.push(TextInput {
            id: "t".into(),
            work_id: "w".into(),
            title: "T".into(),
            visibility: "private".into(),
            current_revision_id: Some("r1".into()),
        });
        input.revisions.push(rev(
            "r1",
            "t",
            "one two three",
            "manual",
            "private",
            "2026-12-29T23:30:00Z",
        ));

        // `now` = Dec 30 23:30 UTC = Dec 31 00:30 CET in Paris.
        let now_utc = OffsetDateTime::parse("2026-12-30T23:30:00Z", &Rfc3339).unwrap();
        let s_utc = compute_author_stats(&input, now_utc, "iso", &crate::tz::Tz::utc());
        assert_eq!(s_utc.daily[29].date, "2026-12-30");
        assert_eq!(
            s_utc
                .daily
                .iter()
                .find(|d| d.date == "2026-12-29")
                .unwrap()
                .words_added,
            3
        );
        assert_eq!(s_utc.timezone_label, "UTC");

        let s_paris = compute_author_stats(&input, now_utc, "iso", &paris);
        assert_eq!(s_paris.timezone_label, "Europe/Paris");
        assert_eq!(
            s_paris.daily[29].date, "2026-12-31",
            "local Paris day is already Dec 31"
        );
        let local_dec30 = s_paris
            .daily
            .iter()
            .find(|d| d.date == "2026-12-30")
            .unwrap();
        assert_eq!(
            local_dec30.words_added, 3,
            "23:30Z Dec 29 revision falls on Dec 30 in Paris"
        );
        assert_eq!(
            s_paris
                .daily
                .iter()
                .find(|d| d.date == "2026-12-29")
                .unwrap()
                .words_added,
            0
        );
        assert_eq!(s_paris.active_days_30, 1);
    }

    #[tokio::test]
    async fn sql_loader_excludes_trashed_rows_and_reads_defaults() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let (work, text) = crate::editorial_store::create_text_with_auto_work(
            &pool,
            None,
            "My Work",
            "My Text",
            crate::editorial::Visibility::Private,
        )
        .await
        .unwrap();
        let r1 = crate::editorial_store::create_revision(
            &pool,
            &text.id,
            "alpha beta gamma",
            crate::editorial::RevisionSource::Manual,
            None,
            None,
        )
        .await
        .unwrap();

        let perf = crate::performance_store::create_performance(
            &pool,
            crate::performance::CreatePerformanceInput {
                title: "P".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: Some(text.id.clone()),
            },
        )
        .await
        .unwrap();
        let perf = crate::performance_store::start_performance(&pool, &perf.id)
            .await
            .unwrap();

        async fn append_insert(pool: &SqlitePool, log_id: &str, text: &str) {
            let next_seq: i64 = sqlx::query_scalar(
                "SELECT COALESCE(MAX(seq), -1) + 1 FROM event_log_events WHERE log_id=?1",
            )
            .bind(log_id)
            .fetch_one(pool)
            .await
            .unwrap();
            crate::events::store::append_event(
                pool,
                log_id,
                &crate::events::model::EventEnvelope {
                    event_id: uuid::Uuid::new_v4().to_string(),
                    schema_version: 2,
                    seq: next_seq as u64,
                    t_ms: 0,
                    client_ts_ms: None,
                    client_seq: None,
                    kind: crate::events::model::EventKind::TextInsert,
                    payload: crate::events::model::EventPayload::TextInsert {
                        pos: 0,
                        text: text.into(),
                    },
                },
            )
            .await
            .unwrap();
        }

        append_insert(&pool, &perf.log_id, "linked-text-words").await;
        crate::performance_store::end_performance(&pool, &perf.id)
            .await
            .unwrap();

        // Independently trashed performance: its events and row must be excluded.
        let p_trash = crate::performance_store::create_performance(
            &pool,
            crate::performance::CreatePerformanceInput {
                title: "Trashed".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();
        append_insert(&pool, &p_trash.log_id, "SECRET_TRASH_WORDS").await;
        crate::performance_store::trash_performance(&pool, &p_trash.id)
            .await
            .unwrap();

        // Trash the text -> cascades revisions and the (completed) linked performance to Trash.
        crate::editorial_store::trash_text(&pool, &text.id)
            .await
            .unwrap();
        assert!(!work.id.is_empty() && !r1.id.is_empty());

        // Surviving unlinked performance: its typing events DO count.
        let p_survive = crate::performance_store::create_performance(
            &pool,
            crate::performance::CreatePerformanceInput {
                title: "Alive".into(),
                description: None,
                planned_start_at: None,
                planned_duration_minutes: None,
                target_kind: None,
                target_value: None,
                published: Some(false),
                visibility: None,
                start_at_time: None,
                end_at_scheduled_time: None,
                show_spectator_count: None,
                scheduled: None,
                text_id: None,
            },
        )
        .await
        .unwrap();
        append_insert(&pool, &p_survive.log_id, "alive").await;

        let input = load_stats_input(&pool).await.unwrap();
        assert_eq!(input.works.len(), 1);
        assert_eq!(input.texts.len(), 0);
        assert_eq!(
            input.revisions.len(),
            0,
            "cascaded trashed revision not loaded"
        );
        assert_eq!(input.trashed_texts, 1);
        assert_eq!(
            input.trashed_performances, 2,
            "independently trashed + cascade-trashed performances both counted in trash"
        );
        assert_eq!(
            input.performances.len(),
            1,
            "only surviving performance loaded"
        );
        assert_eq!(input.performances[0].id, p_survive.id);
        assert_eq!(
            input.events.len(),
            1,
            "events of trashed performances excluded"
        );
        assert_eq!(payload_text_chars(&input.events[0].payload), 5);
        assert!(
            !input
                .events
                .iter()
                .any(|e| e.payload.contains("SECRET_TRASH"))
        );

        let stats = compute_author_stats(
            &input,
            OffsetDateTime::now_utc(),
            "YYYY-MM-DD HH:mm",
            &crate::tz::Tz::utc(),
        );
        assert_eq!(stats.typed_chars_total, 5);
        assert_eq!(stats.corpus_words, 0);
    }
}
