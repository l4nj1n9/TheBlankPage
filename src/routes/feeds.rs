use crate::live::AppState;
use crate::performance_store;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub async fn rss(State(state): State<AppState>) -> Response {
    let perfs = performance_store::recent_completed_performances(&state.db, 20)
        .await
        .unwrap_or_default();
    let mut items = String::new();
    for p in perfs.into_iter().filter(|p| {
        p.status != crate::performance::PerformanceStatus::Trashed
            && (p.published || p.visibility == "public")
    }) {
        let title = escape_xml(&p.title);
        let link = format!("/performances/{}", p.id);
        let desc = escape_xml(&p.description);
        let date = escape_xml(
            &p.actual_ended_at
                .clone()
                .or(p.planned_start_at.clone())
                .unwrap_or_default(),
        );
        items.push_str(&format!(
            "<item><title>{title}</title><link>{link}</link><guid>{link}</guid><description>{desc}</description><pubDate>{date}</pubDate></item>"
        ));
    }
    let body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>The Blank Page</title><link>/</link><description>Past writing performances</description>{items}</channel></rss>"#
    );
    (
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        body,
    )
        .into_response()
}

pub async fn ics(State(state): State<AppState>) -> Response {
    let perfs = performance_store::list_performances(&state.db)
        .await
        .unwrap_or_default();
    let mut events = String::new();
    for p in perfs.into_iter().filter(|p| {
        p.status != crate::performance::PerformanceStatus::Trashed
            && (p.published || p.visibility == "public")
            && (p.status.as_str() == "scheduled" || p.status.as_str() == "cancelled")
    }) {
        let uid = escape_xml(&p.id);
        let title = escape_xml(&p.title);
        let desc = escape_xml(&p.description);
        let dtstart = p
            .planned_start_at
            .clone()
            .unwrap_or_default()
            .replace('-', "")
            .replace(':', "")
            .replace(".000Z", "Z");
        let dtend = match (p.planned_start_at.as_ref(), p.planned_duration_seconds) {
            (Some(s), Some(dur)) => {
                if let Ok(start) =
                    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
                {
                    (start + time::Duration::seconds(dur))
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default()
                        .replace('-', "")
                        .replace(':', "")
                        .replace(".000Z", "Z")
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        };
        events.push_str("BEGIN:VEVENT\r\n");
        events.push_str(&format!("UID:{uid}@the-blank-page\r\n"));
        events.push_str(&format!("SUMMARY:{title}\r\n"));
        if !dtstart.is_empty() {
            events.push_str(&format!("DTSTART:{dtstart}\r\n"));
        }
        if !dtend.is_empty() {
            events.push_str(&format!("DTEND:{dtend}\r\n"));
        }
        if !desc.is_empty() {
            events.push_str(&format!("DESCRIPTION:{desc}\r\n"));
        }
        if p.status.as_str() == "cancelled" {
            events.push_str("STATUS:CANCELLED\r\n");
        }
        events.push_str("END:VEVENT\r\n");
    }
    let body = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//The Blank Page//EN\r\n{events}END:VCALENDAR\r\n"
    );
    (
        [(header::CONTENT_TYPE, "text/calendar; charset=utf-8")],
        body,
    )
        .into_response()
}
