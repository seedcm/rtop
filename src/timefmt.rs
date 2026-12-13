//! Time helpers. All timestamps in the model are Unix seconds.

use chrono::{DateTime, Local, TimeZone, Utc};

/// Current Unix time in seconds.
pub fn now() -> i64 {
    Utc::now().timestamp()
}

fn local(ts: i64) -> Option<DateTime<Local>> {
    Local.timestamp_opt(ts, 0).single()
}

/// `2026-12-13 11:00:20` in local time.
pub fn format_ts(ts: i64) -> String {
    local(ts)
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "—".to_string())
}

/// `12-13 11:00` in local time.
pub fn format_ts_short(ts: i64) -> String {
    local(ts)
        .map(|dt| dt.format("%m-%d %H:%M").to_string())
        .unwrap_or_else(|| "—".to_string())
}

/// `11:00:20` in local time.
pub fn format_clock(ts: i64) -> String {
    local(ts)
        .map(|dt| dt.format("%H:%M:%S").to_string())
        .unwrap_or_else(|| "—".to_string())
}

/// `2026-12-13` in local time.
pub fn format_date(ts: i64) -> String {
    local(ts)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "—".to_string())
}

/// RFC 3339 in UTC, used by the HTTP API.
pub fn iso8601(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
}

/// Deterministic UTC string for tests and reports.
pub fn format_utc(ts: i64) -> String {
    DateTime::<Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.format("%Y-%m-%d %H:%M:%S UTC").to_string())
        .unwrap_or_else(|| "—".to_string())
}

/// Current timezone as `UTC+08:00`.
pub fn timezone_label() -> String {
    let offset = Local::now().offset().local_minus_utc();
    let sign = if offset < 0 { '-' } else { '+' };
    let abs = offset.abs();
    format!("UTC{sign}{:02}:{:02}", abs / 3_600, abs % 3_600 / 60)
}

/// Current local time, `2026-12-13 11:00:20`.
pub fn now_string() -> String {
    format_ts(now())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_formatting_is_stable() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_utc(1_700_000_000), "2023-11-14 22:13:20 UTC");
        assert_eq!(iso8601(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso8601(1_700_000_000), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn local_formatting_does_not_panic_on_absurd_values() {
        assert!(!format_ts(0).is_empty());
        assert!(format_ts(1_700_000_000).len() >= 19);
        let _ = format_ts(i64::MAX);
    }

    #[test]
    fn timezone_label_has_expected_shape() {
        let label = timezone_label();
        assert!(
            label.starts_with("UTC+") || label.starts_with("UTC-"),
            "{label}"
        );
        assert_eq!(label.len(), 9, "{label}");
    }

    #[test]
    fn now_is_plausible() {
        assert!(now() > 1_600_000_000);
    }
}
