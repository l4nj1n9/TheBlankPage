use sqlx::SqlitePool;
use time::{OffsetDateTime, UtcOffset, format_description};

/// Translate the user-facing `YYYY-MM-DD HH:mm` pattern into a `time` format string.
/// Only known tokens are translated so arbitrary literal text cannot produce invalid syntax.
fn to_time_pattern(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            'Y' if chars.peek() == Some(&'Y') => {
                chars.next();
                if chars.peek() == Some(&'Y') {
                    chars.next();
                    if chars.peek() == Some(&'Y') {
                        chars.next();
                        out.push_str("[year]");
                    } else {
                        out.push_str("YY[year]");
                    }
                } else {
                    out.push_str("YY");
                }
            }
            'M' if chars.peek() == Some(&'M') => {
                chars.next();
                out.push_str("[month]");
            }
            'D' if chars.peek() == Some(&'D') => {
                chars.next();
                out.push_str("[day]");
            }
            'H' if chars.peek() == Some(&'H') => {
                chars.next();
                out.push_str("[hour]");
            }
            'm' if chars.peek() == Some(&'m') => {
                chars.next();
                out.push_str("[minute]");
            }
            's' if chars.peek() == Some(&'s') => {
                chars.next();
                out.push_str("[second]");
            }
            '[' => out.push('('),
            ']' => out.push(')'),
            _ => out.push(c),
        }
    }
    out
}

/// Format an RFC3339 timestamp for display in UTC using the configured pattern.
/// Appends `UTC` so viewers never confuse UTC times with their local timezone.
pub fn format_display(rfc3339: &str, time_format: &str) -> String {
    let Ok(dt) = OffsetDateTime::parse(rfc3339, &time::format_description::well_known::Rfc3339)
    else {
        return String::new();
    };
    let pattern = match time_format.trim() {
        "" | "iso" | "ISO" => "YYYY-MM-DD HH:mm".to_string(),
        p => p.to_string(),
    };
    let pattern = format!("{} UTC", to_time_pattern(&pattern));
    match format_description::parse_borrowed::<2>(&pattern) {
        Ok(items) => dt
            .to_offset(UtcOffset::UTC)
            .format(&items)
            .unwrap_or_else(|_| default_display(dt)),
        Err(_) => default_display(dt),
    }
}

fn default_display(dt: OffsetDateTime) -> String {
    dt.to_offset(UtcOffset::UTC)
        .format(time::macros::format_description!(
            "[year]-[month]-[day] [hour]:[minute] UTC"
        ))
        .unwrap_or_default()
}

pub async fn load_time_format(pool: &SqlitePool) -> String {
    sqlx::query_scalar::<_, String>("SELECT time_format FROM site_settings WHERE id=1")
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| "YYYY-MM-DD HH:mm".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_rfc3339_in_utc_and_handles_offsets() {
        assert_eq!(
            format_display("2027-01-10T11:30:00+02:00", "YYYY-MM-DD HH:mm"),
            "2027-01-10 09:30 UTC"
        );
        assert_eq!(
            format_display("2027-01-10T09:30:05Z", "iso"),
            "2027-01-10 09:30 UTC"
        );
        assert_eq!(
            format_display("2027-01-10T09:30:05Z", "DD/MM/YYYY HH:mm"),
            "10/01/2027 09:30 UTC"
        );
    }

    #[test]
    fn invalid_inputs_and_literal_patterns_are_safe() {
        assert_eq!(format_display("not-a-date", "YYYY"), "");
        assert_eq!(format_display("", "YYYY"), "");
        // Bracket characters cannot inject or break format components.
        assert_eq!(
            format_display("2027-01-10T09:30:05Z", "[[[YYYY"),
            "(((2027 UTC"
        );
        assert_eq!(
            format_display("2027-01-10T09:30:05Z", "YYYY-[month]-mm"),
            "2027-(month)-30 UTC"
        );
    }
}
