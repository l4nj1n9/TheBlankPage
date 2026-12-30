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
    format_display_tz(rfc3339, time_format, &crate::tz::Tz::utc())
}

/// Format an RFC3339 timestamp in the given timezone (`tz`) using the configured
/// pattern, appending the zone abbreviation (`UTC`, `CET`, `CEST`, ...) so viewers
/// can never confuse local times with UTC or mix up daylight-saving offsets.
pub fn format_display_tz(rfc3339: &str, time_format: &str, tz: &crate::tz::Tz) -> String {
    let Ok(dt) = OffsetDateTime::parse(rfc3339, &time::format_description::well_known::Rfc3339)
    else {
        return String::new();
    };
    let (utoff, abbr) = tz.offset_and_abbr(dt.unix_timestamp());
    let label = crate::tz::display_offset_label(tz, utoff, &abbr);
    let offset = UtcOffset::from_whole_seconds(utoff).unwrap_or(UtcOffset::UTC);
    let local = dt.to_offset(offset);
    let pattern = match time_format.trim() {
        "" | "iso" | "ISO" => "YYYY-MM-DD HH:mm".to_string(),
        p => p.to_string(),
    };
    let pattern = to_time_pattern(&pattern);
    match format_description::parse_borrowed::<2>(&pattern) {
        Ok(items) => match local.format(&items) {
            Ok(body) => format!("{body} {label}"),
            Err(_) => default_display_tz(local, &label),
        },
        Err(_) => default_display_tz(local, &label),
    }
}

fn default_display_tz(local: OffsetDateTime, label: &str) -> String {
    local
        .format(time::macros::format_description!(
            "[year]-[month]-[day] [hour]:[minute]"
        ))
        .map(|s| format!("{s} {label}"))
        .unwrap_or_default()
}

pub async fn load_time_format(pool: &SqlitePool) -> String {
    load_display_prefs(pool).await.0
}

/// Load `(time_format, timezone)` from site settings in one query.
/// `timezone` falls back to UTC if the configured IANA name is missing on this host.
pub async fn load_display_prefs(pool: &SqlitePool) -> (String, std::sync::Arc<crate::tz::Tz>) {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT time_format, timezone FROM site_settings WHERE id=1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let (tf, tz_name) = row.unwrap_or_else(|| ("YYYY-MM-DD HH:mm".to_string(), "UTC".to_string()));
    let tf = if tf.trim().is_empty() {
        "YYYY-MM-DD HH:mm".to_string()
    } else {
        tf
    };
    (tf, crate::tz::get(&tz_name))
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

    #[test]
    fn format_display_tz_applies_iana_zone_dst_and_labels() {
        let paris = crate::tz::get("Europe/Paris");
        assert_eq!(paris.name, "Europe/Paris");
        // 09:30 UTC in winter = 10:30 CET (+1).
        assert_eq!(
            format_display_tz("2027-01-10T09:30:00Z", "YYYY-MM-DD HH:mm", &paris),
            "2027-01-10 10:30 CET"
        );
        // 09:30 UTC in summer = 11:30 CEST (+2).
        assert_eq!(
            format_display_tz("2027-07-10T09:30:00Z", "YYYY-MM-DD HH:mm", &paris),
            "2027-07-10 11:30 CEST"
        );
        // Offset-bearing input converted properly across midnight boundary.
        assert_eq!(
            format_display_tz("2027-01-10T23:30:00Z", "iso", &paris),
            "2027-01-11 00:30 CET"
        );
        assert_eq!(format_display_tz("not-a-date", "YYYY", &paris), "");
    }
}
