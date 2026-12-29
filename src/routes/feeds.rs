use crate::live::AppState;
use crate::performance_store;
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use time::{OffsetDateTime, UtcOffset};

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// RFC 5545 §3.3.11 TEXT escaping (backslash, semicolon, comma, newline).
fn escape_ics_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

/// Fold a single ICS content line at <=75 octets on UTF-8 char boundaries (RFC 5545 §3.1).
fn fold_ics_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + line.len() / 60 * 3);
    let mut col = 0usize;
    for ch in line.chars() {
        let n = ch.len_utf8();
        if col + n > 75 {
            out.push_str("\r\n ");
            col = 1; // continuation line begins with one space
        }
        out.push(ch);
        col += n;
    }
    out
}

fn parse_rfc3339(s: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()
}

fn format_ics_utc(dt: OffsetDateTime) -> String {
    let fmt = time::macros::format_description!("[year][month][day]T[hour][minute][second]Z");
    dt.to_offset(UtcOffset::UTC)
        .format(&fmt)
        .unwrap_or_default()
}

fn format_rfc2822(dt: OffsetDateTime) -> String {
    let fmt = time::macros::format_description!(
        "[weekday repr:short], [day] [month repr:short] [year] [hour]:[minute]:[second] GMT"
    );
    dt.to_offset(UtcOffset::UTC)
        .format(&fmt)
        .unwrap_or_default()
}

async fn site_title(pool: &sqlx::SqlitePool) -> String {
    sqlx::query_scalar::<_, String>("SELECT site_name FROM author LIMIT 1")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "The Blank Page".to_string())
}

pub async fn rss(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let base = crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await;
    let perfs = performance_store::recent_completed_performances(&state.db, 20)
        .await
        .unwrap_or_default();
    let mut items = String::new();
    for p in perfs
        .into_iter()
        .filter(performance_store::is_public_performance)
    {
        let title = escape_xml(&p.title);
        let url = format!("{base}/performances/{}", p.id);
        let link = escape_xml(&url);
        let desc = escape_xml(if p.description.is_empty() {
            &p.title
        } else {
            &p.description
        });
        let pub_date = p
            .actual_ended_at
            .as_deref()
            .or(p.planned_start_at.as_deref())
            .and_then(parse_rfc3339)
            .map(|dt| format!("<pubDate>{}</pubDate>", format_rfc2822(dt)))
            .unwrap_or_default();
        items.push_str(&format!(
            "<item><title>{title}</title><link>{link}</link><guid isPermaLink=\"true\">{link}</guid><description>{desc}</description>{pub_date}</item>"
        ));
    }
    let site = escape_xml(&site_title(&state.db).await);
    let home = escape_xml(&format!("{base}/"));
    let self_url = escape_xml(&format!("{base}/feed.xml"));
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom"><channel><title>{site}</title><link>{home}</link><atom:link href="{self_url}" rel="self" type="application/rss+xml" /><description>Writing performances</description>{items}</channel></rss>"#
    );
    (
        [
            (header::CONTENT_TYPE, "application/rss+xml; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=60"),
        ],
        body,
    )
        .into_response()
}

pub async fn ics(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let base = crate::base_url::resolve_public_base_url(&state.db, &state.config, &headers).await;
    let perfs = performance_store::list_performances(&state.db)
        .await
        .unwrap_or_default();
    let dtstamp = format_ics_utc(OffsetDateTime::now_utc());
    let mut body = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//The Blank Page//EN\r\nCALSCALE:GREGORIAN\r\n"
    );
    for p in perfs.into_iter().filter(|p| {
        performance_store::is_public_performance(p)
            && (p.status.as_str() == "scheduled" || p.status.as_str() == "cancelled")
    }) {
        let url = format!("{base}/performances/{}", p.id);
        let mut lines = vec![
            "BEGIN:VEVENT".to_string(),
            format!(
                "UID:{}",
                escape_ics_text(&format!("{}@the-blank-page", p.id))
            ),
            format!("DTSTAMP:{dtstamp}"),
        ];
        if let Some(dtstart) = p.planned_start_at.as_deref().and_then(parse_rfc3339) {
            lines.push(format!("DTSTART:{}", format_ics_utc(dtstart)));
            if let Some(dur) = p.planned_duration_seconds {
                lines.push(format!(
                    "DTEND:{}",
                    format_ics_utc(dtstart + time::Duration::seconds(dur))
                ));
            }
        }
        lines.push(format!("SUMMARY:{}", escape_ics_text(&p.title)));
        if !p.description.is_empty() {
            lines.push(format!("DESCRIPTION:{}", escape_ics_text(&p.description)));
        }
        lines.push(format!("URL:{}", escape_ics_text(&url)));
        if p.status.as_str() == "cancelled" {
            lines.push("STATUS:CANCELLED".to_string());
        }
        lines.push("END:VEVENT".to_string());
        for line in lines {
            body.push_str(&fold_ics_line(&line));
            body.push_str("\r\n");
        }
    }
    body.push_str("END:VCALENDAR\r\n");
    (
        [
            (header::CONTENT_TYPE, "text/calendar; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=60"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ics_text_escapes_special_characters() {
        assert_eq!(
            escape_ics_text("a,b;c\\d\ne\r\nf\rg"),
            "a\\,b\\;c\\\\d\\ne\\nf\\ng"
        );
    }

    #[test]
    fn ics_lines_fold_without_breaking_utf8() {
        let long = format!("SUMMARY:{}", "é".repeat(60));
        let folded = fold_ics_line(&long);
        assert!(folded.contains("\r\n "));
        for line in folded.split("\r\n") {
            assert!(line.len() <= 75);
        }
        let unfolded = folded.replace("\r\n ", "");
        assert_eq!(unfolded, long);
    }

    #[test]
    fn datetime_formats_are_standards_compliant() {
        let dt = parse_rfc3339("2026-12-29T14:05:06.123+02:00").unwrap();
        assert_eq!(format_ics_utc(dt), "20261229T120506Z");
        assert_eq!(format_rfc2822(dt), "Tue, 29 Dec 2026 12:05:06 GMT");
    }
}
