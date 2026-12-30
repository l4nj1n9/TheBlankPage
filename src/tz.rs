//! Pure-Rust IANA time zone support backed by system TZif files (`/usr/share/zoneinfo`).
//!
//! The `time` crate in this project is built without its `tzdb` feature, so we parse
//! TZif v1/v2/v3 binary files directly (no external crates, no network):
//! - 32-bit transitions (v1) or 64-bit transitions + POSIX TZ footer (v2/v3);
//! - local time types (`utoff`, `isdst`, abbreviation string);
//! - POSIX TZ rules (`std`/`dst` offsets and `M m.w.d` / `J n` / `n` start/end rules
//!   with optional `/hh:mm:ss` times) for instants after the last explicit transition,
//!   supporting both northern and southern hemisphere seasons and cross-midnight rules.
//!
//! Every failure (invalid name, missing file, symlink escaping the zoneinfo root,
//! malformed binary, out-of-range offset) fails closed to UTC.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

#[derive(Debug, Clone)]
struct TzType {
    utoff: i32,
    isdst: bool,
    abbr: String,
}

#[derive(Debug, Clone)]
pub struct Tz {
    /// Canonical name of the zone actually in effect (`"UTC"` when falling back).
    pub name: String,
    transitions: Vec<(i64, u8)>,
    types: Vec<TzType>,
    posix: Option<PosixTz>,
}

impl Tz {
    pub fn utc() -> Self {
        Tz {
            name: "UTC".to_string(),
            transitions: Vec::new(),
            types: vec![TzType {
                utoff: 0,
                isdst: false,
                abbr: "UTC".to_string(),
            }],
            posix: None,
        }
    }

    pub fn offset_seconds_at(&self, utc_ts: i64) -> i32 {
        self.offset_and_abbr(utc_ts).0
    }

    /// Returns `(utoff_seconds_east_of_utc, abbreviation)` at UTC unix timestamp `utc_ts`.
    pub fn offset_and_abbr(&self, utc_ts: i64) -> (i32, String) {
        if self.transitions.is_empty() {
            if let Some(posix) = &self.posix {
                return posix.resolve(utc_ts);
            }
            let t = self.types.first();
            return t
                .map(|t| (t.utoff, t.abbr.clone()))
                .unwrap_or((0, "UTC".to_string()));
        }

        // Past the last explicit transition, prefer POSIX footer rules when present
        // (typical distro TZif files only carry transitions up to 2037).
        let last_ts = self.transitions.last().map(|(ts, _)| *ts).unwrap_or(0);
        if utc_ts > last_ts {
            if let Some(posix) = &self.posix {
                return posix.resolve(utc_ts);
            }
        }

        let idx = self.transitions.partition_point(|(t, _)| *t <= utc_ts);
        let t = if idx == 0 {
            // Before the first transition: first non-DST type per TZif convention.
            self.types
                .iter()
                .find(|t| !t.isdst)
                .or_else(|| self.types.first())
        } else {
            let type_idx = self.transitions[idx - 1].1 as usize;
            self.types.get(type_idx).or_else(|| self.types.first())
        };
        t.map(|t| (t.utoff, t.abbr.clone()))
            .unwrap_or((0, "UTC".to_string()))
    }

    pub fn to_local(&self, dt: OffsetDateTime) -> OffsetDateTime {
        let (utoff, _) = self.offset_and_abbr(dt.unix_timestamp());
        let offset = UtcOffset::from_whole_seconds(utoff).unwrap_or(UtcOffset::UTC);
        dt.to_offset(offset)
    }

    /// Convert a naive local wall-clock `YYYY-MM-DD HH:MM[:SS]` datetime into UTC.
    ///
    /// DST edge semantics (documented and deterministic):
    /// - Unambiguous local time: exact mapping.
    /// - Ambiguous fold (repeated wall time, e.g. 02:30 in autumn): first occurrence
    ///   (earlier UTC instant, i.e. DST offset still in effect).
    /// - Nonexistent gap (skipped wall time, e.g. 02:30 in spring): shifted forward by
    ///   the DST gap (e.g. 02:30 -> 03:30 in Europe/Paris).
    pub fn local_to_utc(&self, naive: PrimitiveDateTime) -> Option<OffsetDateTime> {
        let local_pseudo_ts = naive.assume_utc().unix_timestamp();
        // Sample candidate offsets around the guess (covers transitions +/- 48h away).
        let mut candidate_utoffs: Vec<i32> = Vec::new();
        for delta_h in [-48i64, -24, -12, 0, 12, 24, 48] {
            let ts = local_pseudo_ts.saturating_add(delta_h * 3600);
            let (utoff, _) = self.offset_and_abbr(ts);
            if !candidate_utoffs.contains(&utoff) {
                candidate_utoffs.push(utoff);
            }
        }
        if candidate_utoffs.is_empty() {
            candidate_utoffs.push(0);
        }

        let mut valid_utc: Vec<i64> = Vec::new();
        let mut fallback_utc: Vec<i64> = Vec::new();
        for utoff in candidate_utoffs {
            let utc_ts = local_pseudo_ts.saturating_sub(utoff as i64);
            fallback_utc.push(utc_ts);
            if self.offset_seconds_at(utc_ts) == utoff {
                valid_utc.push(utc_ts);
            }
        }
        valid_utc.sort_unstable();
        valid_utc.dedup();
        fallback_utc.sort_unstable();
        fallback_utc.dedup();

        let chosen = if let Some(first) = valid_utc.first() {
            *first
        } else {
            // Gap: largest candidate UTC lands just after the forward jump.
            *fallback_utc.last()?
        };
        OffsetDateTime::from_unix_timestamp(chosen).ok()
    }
}

pub fn is_valid_tz_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains('\\') {
        return false;
    }
    let parts: Vec<&str> = name.split('/').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    if parts.len() > 1 && (parts[0] == "posix" || parts[0] == "right") {
        return false;
    }
    for p in parts {
        if p.is_empty() || p == "." || p == ".." {
            return false;
        }
        if !p
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '+')
        {
            return false;
        }
    }
    true
}

fn zoneinfo_root() -> PathBuf {
    std::env::var_os("TZDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/usr/share/zoneinfo"))
}

fn load_from_root(root: &Path, name: &str) -> Option<Tz> {
    if !is_valid_tz_name(name) {
        return None;
    }
    let canon_root = fs::canonicalize(root).ok()?;
    let canon_file = fs::canonicalize(canon_root.join(name)).ok()?;
    if !canon_file.starts_with(&canon_root) || canon_file == canon_root {
        return None;
    }
    if !fs::metadata(&canon_file).ok()?.is_file() {
        return None;
    }
    let bytes = fs::read(&canon_file).ok()?;
    let mut tz = parse_tzif(&bytes)?;
    tz.name = name.to_string();
    Some(tz)
}

fn cache() -> &'static RwLock<HashMap<String, Arc<Tz>>> {
    static CACHE: OnceLock<RwLock<HashMap<String, Arc<Tz>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Load a zone by IANA name (cached, bounded). Falls back to `Tz::utc()` on failure;
/// callers should read `tz.name` for labels so a fallback is never mislabeled.
pub fn get(name: &str) -> Arc<Tz> {
    let clean = name.trim();
    if clean.is_empty() || clean == "UTC" {
        if let Ok(map) = cache().read() {
            if let Some(found) = map.get("UTC") {
                return Arc::clone(found);
            }
        }
        let arc = Arc::new(Tz::utc());
        if let Ok(mut map) = cache().write() {
            if map.len() >= 128 {
                map.clear();
            }
            map.insert("UTC".to_string(), Arc::clone(&arc));
        }
        return arc;
    }
    if let Ok(map) = cache().read() {
        if let Some(found) = map.get(clean) {
            return Arc::clone(found);
        }
    }
    let loaded = load_from_root(&zoneinfo_root(), clean)
        .map(Arc::new)
        .unwrap_or_else(|| Arc::new(Tz::utc()));
    if loaded.name == clean {
        if let Ok(mut map) = cache().write() {
            if map.len() >= 128 {
                map.clear();
            }
            map.insert(clean.to_string(), Arc::clone(&loaded));
        }
    }
    loaded
}

/// True when `name` is a safe, existing IANA zone in `/usr/share/zoneinfo` (or `"UTC"`).
pub fn exists(name: &str) -> bool {
    let clean = name.trim();
    if clean == "UTC" {
        return true;
    }
    load_from_root(&zoneinfo_root(), clean).is_some()
}

pub async fn load_site_timezone(pool: &sqlx::SqlitePool) -> Arc<Tz> {
    let tz_name: Option<String> =
        sqlx::query_scalar("SELECT timezone FROM site_settings WHERE id=1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    match tz_name {
        Some(name) => get(&name),
        None => get("UTC"),
    }
}

// ---------------------------------------------------------------------------
// TZif binary parsing
// ---------------------------------------------------------------------------

fn read_be_u32(bytes: &[u8], pos: usize) -> Option<u32> {
    let slice = bytes.get(pos..pos + 4)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_be_i32(bytes: &[u8], pos: usize) -> Option<i32> {
    read_be_u32(bytes, pos).map(|v| v as i32)
}

fn read_be_i64(bytes: &[u8], pos: usize) -> Option<i64> {
    let slice = bytes.get(pos..pos + 8)?;
    Some(i64::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

struct BlockCounts {
    ttisgmtcnt: usize,
    ttisstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

fn parse_counts(bytes: &[u8], header_start: usize) -> Option<BlockCounts> {
    if bytes.get(header_start..header_start + 4)? != b"TZif" {
        return None;
    }
    Some(BlockCounts {
        ttisgmtcnt: read_be_u32(bytes, header_start + 20)? as usize,
        ttisstdcnt: read_be_u32(bytes, header_start + 24)? as usize,
        leapcnt: read_be_u32(bytes, header_start + 28)? as usize,
        timecnt: read_be_u32(bytes, header_start + 32)? as usize,
        typecnt: read_be_u32(bytes, header_start + 36)? as usize,
        charcnt: read_be_u32(bytes, header_start + 40)? as usize,
    })
}

fn block_size(c: &BlockCounts, time_size: usize) -> Option<usize> {
    let n1 = c.timecnt.checked_mul(time_size)?;
    let n2 = c.typecnt.checked_mul(6)?;
    let n3 = c.leapcnt.checked_mul(time_size.checked_add(4)?)?;
    n1.checked_add(c.timecnt)?
        .checked_add(n2)?
        .checked_add(c.charcnt)?
        .checked_add(n3)?
        .checked_add(c.ttisstdcnt)?
        .checked_add(c.ttisgmtcnt)
}

struct ParsedBlock {
    next_pos: usize,
    transitions: Vec<(i64, u8)>,
    types: Vec<TzType>,
}

fn parse_block(bytes: &[u8], header_start: usize, time_size: usize) -> Option<ParsedBlock> {
    let c = parse_counts(bytes, header_start)?;
    if c.typecnt == 0 || c.typecnt > 256 || c.timecnt > 100_000 {
        return None;
    }
    let data_start = header_start.checked_add(44)?;
    let size = block_size(&c, time_size)?;
    let data_end = data_start.checked_add(size)?;
    if data_end > bytes.len() {
        return None;
    }

    let times_off = data_start;
    let idx_off = times_off.checked_add(c.timecnt.checked_mul(time_size)?)?;
    let ttinfo_off = idx_off.checked_add(c.timecnt)?;
    let chars_off = ttinfo_off.checked_add(c.typecnt.checked_mul(6)?)?;
    let chars_end = chars_off.checked_add(c.charcnt)?;
    let chars = bytes.get(chars_off..chars_end)?;

    let mut raw_types = Vec::with_capacity(c.typecnt);
    for i in 0..c.typecnt {
        let p = ttinfo_off + i * 6;
        let utoff = read_be_i32(bytes, p)?;
        let isdst = *bytes.get(p + 4)? != 0;
        let abbrind = *bytes.get(p + 5)? as usize;
        if utoff <= -86_400 || utoff >= 86_400 {
            return None;
        }
        raw_types.push((utoff, isdst, abbrind));
    }

    let mut types = Vec::with_capacity(c.typecnt);
    for (utoff, isdst, abbrind) in raw_types {
        let abbr = abbr_at(chars, abbrind);
        types.push(TzType { utoff, isdst, abbr });
    }

    let mut transitions = Vec::with_capacity(c.timecnt);
    for i in 0..c.timecnt {
        let ts = if time_size == 8 {
            read_be_i64(bytes, times_off + i * 8)?
        } else {
            read_be_i32(bytes, times_off + i * 4)? as i64
        };
        let ti = *bytes.get(idx_off + i)?;
        if ti as usize >= c.typecnt {
            return None;
        }
        transitions.push((ts, ti));
    }

    Some(ParsedBlock {
        next_pos: data_end,
        transitions,
        types,
    })
}

fn abbr_at(chars: &[u8], start: usize) -> String {
    if start >= chars.len() {
        return String::new();
    }
    let tail = &chars[start..];
    let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
    String::from_utf8_lossy(&tail[..end]).into_owned()
}

fn format_utoff_label(utoff: i32) -> String {
    let sign = if utoff < 0 { '-' } else { '+' };
    let abs = utoff.unsigned_abs();
    format!("{}{:02}:{:02}", sign, abs / 3600, (abs % 3600) / 60)
}

fn clean_abbr(raw: &str, utoff: i32) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '-' || *c == ':')
        .take(12)
        .collect();
    if cleaned.is_empty() {
        format_utoff_label(utoff)
    } else {
        cleaned
    }
}

fn parse_tzif(bytes: &[u8]) -> Option<Tz> {
    let version = *bytes.get(4)?;
    if version == 0 {
        let b = parse_block(bytes, 0, 4)?;
        let types = b
            .types
            .into_iter()
            .map(|mut t| {
                t.abbr = clean_abbr(&t.abbr, t.utoff);
                t
            })
            .collect();
        return Some(Tz {
            name: "UTC".to_string(),
            transitions: b.transitions,
            types,
            posix: None,
        });
    }
    if version != b'2' && version != b'3' && version != b'4' {
        return None;
    }
    // Skip 32-bit block, then parse 64-bit block.
    let first = parse_block(bytes, 0, 4)?;
    let second_header = first.next_pos;
    if bytes.get(second_header..second_header + 4)? != b"TZif" {
        return None;
    }
    let b = parse_block(bytes, second_header, 8)?;
    let types: Vec<TzType> = b
        .types
        .into_iter()
        .map(|mut t| {
            t.abbr = clean_abbr(&t.abbr, t.utoff);
            t
        })
        .collect();

    let posix = parse_footer_tz(bytes, b.next_pos);
    Some(Tz {
        name: "UTC".to_string(),
        transitions: b.transitions,
        types,
        posix,
    })
}

fn parse_footer_tz(bytes: &[u8], data_end: usize) -> Option<PosixTz> {
    if bytes.get(data_end) != Some(&b'\n') {
        return None;
    }
    let rest = bytes.get(data_end + 1..)?;
    let nl = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
    let raw = std::str::from_utf8(&rest[..nl]).ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    PosixTz::parse(raw)
}

// ---------------------------------------------------------------------------
// POSIX TZ footer rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum RuleDate {
    MonthWeekDay { month: u32, week: u32, weekday: u32 },
    JulianNoLeap(u32),
    DayOfYear(u32),
}

impl RuleDate {
    fn to_date(&self, year: i32) -> Option<Date> {
        match self {
            RuleDate::MonthWeekDay {
                month,
                week,
                weekday,
            } => {
                let m = Month::try_from(*month as u8).ok()?;
                let first = Date::from_calendar_date(year, m, 1).ok()?;
                let first_wd0 = first.weekday().number_days_from_sunday() as u32;
                let offset = (*weekday + 7 - first_wd0) % 7;
                let mut dom = 1 + offset + (*week - 1) * 7;
                loop {
                    if let Ok(d) = Date::from_calendar_date(year, m, dom as u8) {
                        return Some(d);
                    }
                    if dom < 8 {
                        return None;
                    }
                    dom -= 7;
                }
            }
            RuleDate::JulianNoLeap(n) => {
                if *n < 1 || *n > 365 {
                    return None;
                }
                let jan1 = Date::from_calendar_date(year, Month::January, 1).ok()?;
                let mut d = jan1 + Duration::days((*n - 1) as i64);
                if is_leap_year(year) && *n >= 60 {
                    d += Duration::days(1);
                }
                Some(d)
            }
            RuleDate::DayOfYear(n) => {
                if *n > 365 {
                    return None;
                }
                let jan1 = Date::from_calendar_date(year, Month::January, 1).ok()?;
                Some(jan1 + Duration::days(*n as i64))
            }
        }
    }
}

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

#[derive(Debug, Clone)]
struct DstRule {
    dst_utoff: i32,
    dst_abbr: String,
    start: RuleDate,
    start_secs: i64,
    end: RuleDate,
    end_secs: i64,
}

#[derive(Debug, Clone)]
struct PosixTz {
    std_utoff: i32,
    std_abbr: String,
    dst: Option<DstRule>,
}

impl PosixTz {
    fn resolve(&self, utc_ts: i64) -> (i32, String) {
        let Some(rule) = &self.dst else {
            return (self.std_utoff, self.std_abbr.clone());
        };
        let year = OffsetDateTime::from_unix_timestamp(utc_ts)
            .map(|dt| dt.year())
            .unwrap_or(1970);

        // Check DST intervals starting in year-1, year and year+1 to handle both
        // hemispheres and seasons crossing New Year's Day in UTC.
        for start_year in [year - 1, year, year + 1] {
            let Some(start_date) = rule.start.to_date(start_year) else {
                continue;
            };
            let mut end_year = start_year;
            // Compute naive local wall instants (seconds since epoch in pseudo-UTC).
            let Some(mut end_date) = rule.end.to_date(end_year) else {
                continue;
            };
            let start_midnight = PrimitiveDateTime::new(start_date, Time::MIDNIGHT)
                .assume_utc()
                .unix_timestamp();
            let mut end_midnight = PrimitiveDateTime::new(end_date, Time::MIDNIGHT)
                .assume_utc()
                .unix_timestamp();
            if end_midnight + rule.end_secs <= start_midnight + rule.start_secs {
                end_year += 1;
                if let Some(d) = rule.end.to_date(end_year) {
                    end_date = d;
                    end_midnight = PrimitiveDateTime::new(end_date, Time::MIDNIGHT)
                        .assume_utc()
                        .unix_timestamp();
                } else {
                    continue;
                }
            }
            let local_start = start_midnight + rule.start_secs;
            let local_end = end_midnight + rule.end_secs;
            // Before start transition local clocks run on standard time; before end
            // transition they run on DST.
            let start_utc = local_start - self.std_utoff as i64;
            let end_utc = local_end - rule.dst_utoff as i64;
            if start_utc < end_utc && utc_ts >= start_utc && utc_ts < end_utc {
                return (rule.dst_utoff, rule.dst_abbr.clone());
            }
        }
        (self.std_utoff, self.std_abbr.clone())
    }

    fn parse(s: &str) -> Option<PosixTz> {
        let b = s.as_bytes();
        let mut pos = 0usize;
        if b.get(pos) == Some(&b':') {
            pos += 1;
        }
        let (std_abbr, next) = parse_tz_name(b, pos)?;
        pos = next;
        let (std_west, next) = parse_offset_secs(b, pos)?;
        pos = next;
        let std_utoff = -std_west;
        if std_utoff.abs() >= 86_400 {
            return None;
        }
        if pos >= b.len() {
            return Some(PosixTz {
                std_utoff,
                std_abbr,
                dst: None,
            });
        }

        let (dst_abbr, next) = parse_tz_name(b, pos)?;
        pos = next;
        let dst_utoff =
            if pos < b.len() && (b[pos].is_ascii_digit() || b[pos] == b'+' || b[pos] == b'-') {
                let (west, next) = parse_offset_secs(b, pos)?;
                pos = next;
                -west
            } else {
                std_utoff + 3600
            };
        if dst_utoff.abs() >= 86_400 {
            return None;
        }

        if b.get(pos) != Some(&b',') {
            return None;
        }
        pos += 1;
        let (start, next) = parse_rule_date(b, pos)?;
        pos = next;
        let (start_secs, next) = if b.get(pos) == Some(&b'/') {
            parse_rule_time(b, pos + 1)?
        } else {
            (7200, pos)
        };
        pos = next;

        if b.get(pos) != Some(&b',') {
            return None;
        }
        pos += 1;
        let (end, next) = parse_rule_date(b, pos)?;
        pos = next;
        let (end_secs, next) = if b.get(pos) == Some(&b'/') {
            parse_rule_time(b, pos + 1)?
        } else {
            (7200, pos)
        };
        pos = next;

        while pos < b.len() && (b[pos] as char).is_whitespace() {
            pos += 1;
        }
        if pos != b.len() {
            return None;
        }

        Some(PosixTz {
            std_utoff,
            std_abbr,
            dst: Some(DstRule {
                dst_utoff,
                dst_abbr,
                start,
                start_secs,
                end,
                end_secs,
            }),
        })
    }
}

fn parse_tz_name(b: &[u8], mut pos: usize) -> Option<(String, usize)> {
    if b.get(pos) == Some(&b'<') {
        pos += 1;
        let start = pos;
        while pos < b.len() && b[pos] != b'>' {
            pos += 1;
        }
        if pos >= b.len() || pos == start {
            return None;
        }
        let s = std::str::from_utf8(&b[start..pos]).ok()?.to_string();
        return Some((clean_abbr(&s, 0), pos + 1));
    }
    let start = pos;
    while pos < b.len() && (b[pos] as char).is_ascii_alphabetic() {
        pos += 1;
    }
    if pos == start {
        return None;
    }
    let s = std::str::from_utf8(&b[start..pos]).ok()?.to_string();
    Some((clean_abbr(&s, 0), pos))
}

/// Parse a POSIX UTC offset (`[+-]hh[:mm[:ss]]`), returning seconds WEST of UTC
/// (POSIX convention: `CET-1` = 1 hour east of UTC → west seconds = -3600).
fn parse_offset_secs(b: &[u8], mut pos: usize) -> Option<(i32, usize)> {
    let mut sign = 1i32;
    if b.get(pos) == Some(&b'-') {
        sign = -1;
        pos += 1;
    } else if b.get(pos) == Some(&b'+') {
        pos += 1;
    }
    let (h, next) = parse_uint(b, pos, 3)?;
    pos = next;
    let mut m = 0u32;
    let mut s = 0u32;
    if b.get(pos) == Some(&b':') {
        let (mm, next) = parse_uint(b, pos + 1, 2)?;
        if mm > 59 {
            return None;
        }
        m = mm;
        pos = next;
        if b.get(pos) == Some(&b':') {
            let (ss, next) = parse_uint(b, pos + 1, 2)?;
            if ss > 59 {
                return None;
            }
            s = ss;
            pos = next;
        }
    }
    let total = (h as i64) * 3600 + (m as i64) * 60 + (s as i64);
    Some(((sign as i64 * total) as i32, pos))
}

/// Parse POSIX rule time (`[+-]hh[:mm[:ss]]`, default 7200s handled by caller).
/// Unlike offsets, rule times are plain durations from midnight (not sign-inverted).
fn parse_rule_time(b: &[u8], mut pos: usize) -> Option<(i64, usize)> {
    let mut sign = 1i64;
    if b.get(pos) == Some(&b'-') {
        sign = -1;
        pos += 1;
    } else if b.get(pos) == Some(&b'+') {
        pos += 1;
    }
    let (h, next) = parse_uint(b, pos, 3)?;
    pos = next;
    let mut m = 0u32;
    let mut s = 0u32;
    if b.get(pos) == Some(&b':') {
        let (mm, next) = parse_uint(b, pos + 1, 2)?;
        if mm > 59 {
            return None;
        }
        m = mm;
        pos = next;
        if b.get(pos) == Some(&b':') {
            let (ss, next) = parse_uint(b, pos + 1, 2)?;
            if ss > 59 {
                return None;
            }
            s = ss;
            pos = next;
        }
    }
    Some((sign * ((h as i64) * 3600 + (m as i64) * 60 + s as i64), pos))
}

fn parse_uint(b: &[u8], mut pos: usize, max_digits: usize) -> Option<(u32, usize)> {
    let start = pos;
    let mut v: u32 = 0;
    while pos < b.len() && b[pos].is_ascii_digit() && pos - start < max_digits {
        v = v.checked_mul(10)?.checked_add((b[pos] - b'0') as u32)?;
        pos += 1;
    }
    if pos == start {
        return None;
    }
    Some((v, pos))
}

fn parse_rule_date(b: &[u8], pos: usize) -> Option<(RuleDate, usize)> {
    match b.get(pos) {
        Some(b'M') => {
            let (m, next) = parse_uint(b, pos + 1, 2)?;
            if !(1..=12).contains(&m) || b.get(next) != Some(&b'.') {
                return None;
            }
            let (w, next2) = parse_uint(b, next + 1, 1)?;
            if !(1..=5).contains(&w) || b.get(next2) != Some(&b'.') {
                return None;
            }
            let (d, next3) = parse_uint(b, next2 + 1, 1)?;
            if d > 6 {
                return None;
            }
            Some((
                RuleDate::MonthWeekDay {
                    month: m,
                    week: w,
                    weekday: d,
                },
                next3,
            ))
        }
        Some(b'J') => {
            let (n, next) = parse_uint(b, pos + 1, 3)?;
            if !(1..=365).contains(&n) {
                return None;
            }
            Some((RuleDate::JulianNoLeap(n), next))
        }
        Some(c) if c.is_ascii_digit() => {
            let (n, next) = parse_uint(b, pos, 3)?;
            if n > 365 {
                return None;
            }
            Some((RuleDate::DayOfYear(n), next))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Formatting helpers used by routes and templates
// ---------------------------------------------------------------------------

pub fn format_utc_offset_label(utoff_secs: i32) -> String {
    format_utoff_label(utoff_secs)
}

pub fn display_offset_label(tz: &Tz, utoff_secs: i32, abbr: &str) -> String {
    if utoff_secs == 0 && (tz.name == "UTC" || abbr == "UTC" || abbr == "GMT") {
        "UTC".to_string()
    } else if !abbr.is_empty() {
        clean_abbr(abbr, utoff_secs)
    } else {
        format_utoff_label(utoff_secs)
    }
}

pub fn to_local_date_and_hm(rfc3339: &str, tz: &Tz) -> (String, String) {
    let Ok(dt) = OffsetDateTime::parse(rfc3339, &time::format_description::well_known::Rfc3339)
    else {
        return (String::new(), String::new());
    };
    let local = tz.to_local(dt);
    let d_fmt = time::macros::format_description!("[year]-[month]-[day]");
    let t_fmt = time::macros::format_description!("[hour]:[minute]");
    (
        local.format(&d_fmt).unwrap_or_default(),
        local.format(&t_fmt).unwrap_or_default(),
    )
}

pub fn to_local_input_value(rfc3339: &str, tz: &Tz) -> String {
    let Ok(dt) = OffsetDateTime::parse(rfc3339, &time::format_description::well_known::Rfc3339)
    else {
        return String::new();
    };
    let local = tz.to_local(dt);
    local
        .format(time::macros::format_description!(
            "[year]-[month]-[day]T[hour]:[minute]"
        ))
        .unwrap_or_default()
}

/// Parse a wall-clock `YYYY-MM-DDTHH:MM` (or `HH:MM:SS`, or space-separated) string
/// as local time in `tz` and return canonical UTC RFC3339.
pub fn parse_local_to_utc_rfc3339(input: &str, tz: &Tz) -> Option<String> {
    let t = input.trim();
    if t.is_empty() {
        return None;
    }
    let normalized = if t.len() >= 11 && t.as_bytes()[10] == b' ' {
        format!("{}T{}", &t[..10], &t[11..])
    } else {
        t.to_string()
    };
    let naive = if normalized.len() == 16 {
        PrimitiveDateTime::parse(
            &normalized,
            time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]"),
        )
        .ok()?
    } else if normalized.len() == 19 {
        PrimitiveDateTime::parse(
            &normalized,
            time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]"),
        )
        .ok()?
    } else {
        return None;
    };
    let utc = tz.local_to_utc(naive)?.to_offset(UtcOffset::UTC);
    utc.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tz_name_validation_blocks_traversal_and_weird_names() {
        assert!(is_valid_tz_name("UTC"));
        assert!(is_valid_tz_name("Europe/Paris"));
        assert!(is_valid_tz_name("America/Argentina/Buenos_Aires"));
        assert!(is_valid_tz_name("Etc/GMT+2"));
        assert!(!is_valid_tz_name(""));
        assert!(!is_valid_tz_name("../etc/passwd"));
        assert!(!is_valid_tz_name("Europe/../UTC"));
        assert!(!is_valid_tz_name("/etc/passwd"));
        assert!(!is_valid_tz_name("Europe/Paris/"));
        assert!(!is_valid_tz_name("Europe//Paris"));
        assert!(!is_valid_tz_name("posix/Europe/Paris"));
        assert!(!is_valid_tz_name("right/UTC"));
        assert!(!is_valid_tz_name("Europe\\Paris"));
        assert!(!is_valid_tz_name("a/b/c/d/e"));
    }

    #[test]
    fn posix_tz_parser_handles_signs_hemispheres_and_angles() {
        // CET-1CEST,M3.5.0,M10.5.0/3 : standard UTC+1, DST UTC+2.
        let tz = PosixTz::parse("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-01-15 12:00 UTC -> CET (+1)
        let winter = OffsetDateTime::parse(
            "2026-01-15T12:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let (off, abbr) = tz.resolve(winter);
        assert_eq!(off, 3600);
        assert_eq!(abbr, "CET");
        // 2026-07-15 12:00 UTC -> CEST (+2)
        let summer = OffsetDateTime::parse(
            "2026-07-15T12:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let (off, abbr) = tz.resolve(summer);
        assert_eq!(off, 7200);
        assert_eq!(abbr, "CEST");

        // Exact transition boundaries: 2026-03-29 01:00 UTC (02:00 CET -> 03:00 CEST).
        let before = OffsetDateTime::parse(
            "2026-03-29T00:59:59Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let after = OffsetDateTime::parse(
            "2026-03-29T01:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        assert_eq!(tz.resolve(before).0, 3600);
        assert_eq!(tz.resolve(after).0, 7200);
        // End: 2026-10-25 03:00 CEST = 01:00 UTC.
        let end_before = OffsetDateTime::parse(
            "2026-10-25T00:59:59Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let end_after = OffsetDateTime::parse(
            "2026-10-25T01:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        assert_eq!(tz.resolve(end_before).0, 7200);
        assert_eq!(tz.resolve(end_after).0, 3600);

        // US Eastern: EST5EDT,M3.2.0,M11.1.0 -> standard UTC-5, DST UTC-4.
        let est = PosixTz::parse("EST5EDT,M3.2.0,M11.1.0").unwrap();
        assert_eq!(est.resolve(winter).0, -5 * 3600);
        assert_eq!(est.resolve(summer).0, -4 * 3600);
        // 2nd Sunday March 2026 = March 8 at 02:00 EST = 07:00 UTC.
        let us_before = OffsetDateTime::parse(
            "2026-03-08T06:59:59Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let us_after = OffsetDateTime::parse(
            "2026-03-08T07:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        assert_eq!(est.resolve(us_before).0, -5 * 3600);
        assert_eq!(est.resolve(us_after).0, -4 * 3600);

        // Southern hemisphere: <+04>-4<+05>,M10.1.0/2,M3.1.0/3? Use Australia/Lord_Howe-like DST or Sydney AEST-10AEDT,M10.1.0,M4.1.0/3
        let syd = PosixTz::parse("<+10>-10<+11>,M10.1.0,M4.1.0/3").unwrap();
        // Jan is DST in Sydney (+11), July is standard (+10).
        assert_eq!(syd.resolve(winter).0, 11 * 3600);
        assert_eq!(syd.resolve(summer).0, 10 * 3600);

        // Fixed offset: UTC0 and <-03>3
        let fixed = PosixTz::parse("UTC0").unwrap();
        assert_eq!(fixed.resolve(summer), (0, "UTC".into()));
        let fixed_neg = PosixTz::parse("<-03>3").unwrap();
        assert_eq!(fixed_neg.resolve(summer).0, -3 * 3600);

        // Reject garbage
        assert!(PosixTz::parse("").is_none());
        assert!(PosixTz::parse("CET-1CEST,M3.5.0").is_none());
        assert!(PosixTz::parse("CET-99CEST,M3.5.0,M10.5.0").is_none());
    }

    #[test]
    fn rule_date_handles_last_weekday_julian_and_leap_years() {
        // Last Sunday of March 2026 = March 29.
        let rd = RuleDate::MonthWeekDay {
            month: 3,
            week: 5,
            weekday: 0,
        };
        assert_eq!(rd.to_date(2026).unwrap().to_string(), "2026-03-29");
        // Last Sunday of March 2027 = March 28.
        assert_eq!(rd.to_date(2027).unwrap().to_string(), "2027-03-28");
        // Last Sunday of February 2024 (leap) = Feb 25.
        let feb_last_sun = RuleDate::MonthWeekDay {
            month: 2,
            week: 5,
            weekday: 0,
        };
        assert_eq!(
            feb_last_sun.to_date(2024).unwrap().to_string(),
            "2024-02-25"
        );
        assert_eq!(
            feb_last_sun.to_date(2023).unwrap().to_string(),
            "2023-02-26"
        );

        // J60 = March 1 always (even in leap year).
        assert_eq!(
            RuleDate::JulianNoLeap(60)
                .to_date(2024)
                .unwrap()
                .to_string(),
            "2024-03-01"
        );
        assert_eq!(
            RuleDate::JulianNoLeap(59)
                .to_date(2024)
                .unwrap()
                .to_string(),
            "2024-02-28"
        );
        // DayOfYear(59) 0-indexed = Feb 29 in leap year, March 1 in non-leap.
        assert_eq!(
            RuleDate::DayOfYear(59).to_date(2024).unwrap().to_string(),
            "2024-02-29"
        );
        assert_eq!(
            RuleDate::DayOfYear(59).to_date(2023).unwrap().to_string(),
            "2023-03-01"
        );
    }

    #[test]
    fn real_zoneinfo_europe_paris_and_new_york_dst_gap_and_fold() {
        let paris = get("Europe/Paris");
        assert_eq!(
            paris.name, "Europe/Paris",
            "must load real Europe/Paris TZif"
        );
        // Winter UTC+1, summer UTC+2, year 2100 uses POSIX footer rules.
        let winter = OffsetDateTime::parse(
            "2027-01-10T11:30:00+02:00",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        assert_eq!(paris.to_local(winter).hour(), 10);
        assert_eq!(paris.to_local(winter).minute(), 30);
        assert_eq!(
            paris.offset_and_abbr(winter.unix_timestamp()),
            (3600, "CET".to_string())
        );

        let far_jan = OffsetDateTime::parse(
            "2100-01-15T12:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        assert_eq!(paris.offset_seconds_at(far_jan.unix_timestamp()), 3600);
        let far_jul = OffsetDateTime::parse(
            "2100-07-15T12:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        assert_eq!(paris.offset_seconds_at(far_jul.unix_timestamp()), 7200);

        // Spring forward 2026: 2026-03-29 02:30 local does not exist -> shifts to 03:30 (+2) = 01:30 UTC.
        let gap = parse_local_to_utc_rfc3339("2026-03-29T02:30", &paris).unwrap();
        assert_eq!(gap, "2026-03-29T01:30:00Z");

        // Autumn fold 2026: 2026-10-25 02:30 local happens twice -> first occurrence (CEST, UTC+2) = 00:30 UTC.
        let fold = parse_local_to_utc_rfc3339("2026-10-25T02:30", &paris).unwrap();
        assert_eq!(fold, "2026-10-25T00:30:00Z");

        // Normal summer input: 2027-07-14 18:00 Paris = 16:00 UTC.
        let summer_local = parse_local_to_utc_rfc3339("2027-07-14T18:00", &paris).unwrap();
        assert_eq!(summer_local, "2027-07-14T16:00:00Z");

        let ny = get("America/New_York");
        assert_eq!(ny.name, "America/New_York");
        assert_eq!(ny.offset_seconds_at(winter.unix_timestamp()), -5 * 3600);
        assert_eq!(ny.offset_seconds_at(far_jul.unix_timestamp()), -4 * 3600);

        // Unknown zone falls back to UTC and reports UTC name (never mislabels).
        let missing = get("Nonexistent/Nowhere_Special");
        assert_eq!(missing.name, "UTC");
        assert_eq!(missing.offset_seconds_at(far_jul.unix_timestamp()), 0);
    }

    /// Build a minimal valid TZif v2 file with one 64-bit transition + POSIX footer
    /// to test binary parsing independently of the host filesystem.
    fn build_test_tzif() -> Vec<u8> {
        fn header(timecnt: u32, typecnt: u32, charcnt: u32) -> Vec<u8> {
            let mut v = b"TZif2".to_vec();
            v.extend_from_slice(&[0u8; 15]);
            for n in [0u32, 0, 0, timecnt, typecnt, charcnt] {
                v.extend_from_slice(&n.to_be_bytes());
            }
            v
        }
        // 32-bit block (empty transitions, 1 type utoff=-18000, abbrind 0 in "EST\0")
        let mut out = header(0, 1, 4);
        out.extend_from_slice(&(-18000i32).to_be_bytes());
        out.extend_from_slice(&[0u8, 0u8]); // isdst=0, abbrind=0
        out.extend_from_slice(b"EST\0");
        // 64-bit block: 1 transition at ts=1000 to type 1 (EDT, -4h), 2 types
        out.extend_from_slice(&header(1, 2, 8));
        out.extend_from_slice(&1000i64.to_be_bytes());
        out.push(1u8); // transition 0 -> type index 1
        out.extend_from_slice(&(-18000i32).to_be_bytes());
        out.extend_from_slice(&[0u8, 0u8]);
        out.extend_from_slice(&(-14400i32).to_be_bytes());
        out.extend_from_slice(&[1u8, 4u8]); // isdst=1, abbrind=4
        out.extend_from_slice(b"EST\0EDT\0");
        out.extend_from_slice(b"\nEST5EDT,M3.2.0,M11.1.0\n");
        out
    }

    #[test]
    fn tzif_v2_binary_parser_reads_64bit_transitions_abbr_and_footer() {
        let bytes = build_test_tzif();
        let mut tz = parse_tzif(&bytes).unwrap();
        tz.name = "Test/Eastern".into();
        assert_eq!(tz.transitions.len(), 1);
        assert_eq!(tz.types.len(), 2);

        // At ts=500 (before transition) -> EST (-5h); at ts=1000 -> EDT (-4h).
        assert_eq!(tz.offset_and_abbr(500), (-18000, "EST".to_string()));
        assert_eq!(tz.offset_and_abbr(999), (-18000, "EST".to_string()));
        assert_eq!(tz.offset_and_abbr(1000), (-14400, "EDT".to_string()));

        // Far future (after last explicit transition ts=1000) -> POSIX footer rule:
        // Jan 2026 is EST (-5h), Jul 2026 is EDT (-4h).
        let jan = OffsetDateTime::parse(
            "2026-01-15T12:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        let jul = OffsetDateTime::parse(
            "2026-07-15T12:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp();
        assert_eq!(tz.offset_and_abbr(jan), (-18000, "EST".to_string()));
        assert_eq!(tz.offset_and_abbr(jul), (-14400, "EDT".to_string()));

        // Truncated binary block fails cleanly; missing footer degrades to explicit transitions.
        assert!(parse_tzif(&bytes[..110]).is_none());
        let no_footer = &bytes[..bytes.len() - b"\nEST5EDT,M3.2.0,M11.1.0\n".len()];
        let degraded = parse_tzif(no_footer).unwrap();
        assert!(degraded.posix.is_none());
        assert_eq!(degraded.offset_and_abbr(1000).0, -14400);
        assert!(parse_tzif(b"NOTZIF").is_none());
        assert!(parse_tzif(b"").is_none());
    }

    #[test]
    fn symlink_escape_and_dotdot_are_blocked_in_load_from_root() {
        let base = std::env::temp_dir().join(format!("tbp-tz-test-{}", uuid::Uuid::new_v4()));
        let root = base.join("zoneinfo");
        std::fs::create_dir_all(root.join("Europe")).unwrap();
        std::fs::write(root.join("Europe/Paris"), build_test_tzif()).unwrap();
        // Symlink inside root pointing to a sensitive file outside root.
        let outside = base.join("secret");
        std::fs::write(&outside, build_test_tzif()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("EscapeZone")).unwrap();

        let ok = load_from_root(&root, "Europe/Paris");
        assert!(ok.is_some());
        assert_eq!(ok.unwrap().name, "Europe/Paris");
        #[cfg(unix)]
        assert!(load_from_root(&root, "EscapeZone").is_none());
        assert!(load_from_root(&root, "../secret").is_none());

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn parse_local_rejects_invalid_dates_and_supports_seconds_and_space() {
        let utc = Tz::utc();
        assert_eq!(
            parse_local_to_utc_rfc3339("2027-02-10 08:05", &utc).as_deref(),
            Some("2027-02-10T08:05:00Z")
        );
        assert_eq!(
            parse_local_to_utc_rfc3339("2027-02-10T08:05:30", &utc).as_deref(),
            Some("2027-02-10T08:05:30Z")
        );
        assert!(parse_local_to_utc_rfc3339("2027-02-30T10:00", &utc).is_none());
        assert!(parse_local_to_utc_rfc3339("2027-13-01T10:00", &utc).is_none());
        assert!(parse_local_to_utc_rfc3339("garbage", &utc).is_none());
    }
}
