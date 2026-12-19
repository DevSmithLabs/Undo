//! Turns the system time into the two text forms we store, always in UTC.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// An action ID such as `20261219-143205-004217`.
///
/// The last part is microseconds. Sorting IDs as text therefore sorts them by
/// time, which is how "the last action" is found.
pub fn action_id(time: SystemTime) -> String {
    let (y, mo, d, h, mi, s, micros) = parts(time);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}-{micros:06}")
}

/// An ISO 8601 time such as `2026-12-19T14:32:05Z`.
pub fn timestamp(time: SystemTime) -> String {
    let (y, mo, d, h, mi, s, _) = parts(time);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn parts(time: SystemTime) -> (u64, u64, u64, u64, u64, u64, u32) {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let secs = since.as_secs();
    let (y, mo, d) = date(secs / 86_400);
    let day = secs % 86_400;
    let (h, mi, s) = (day / 3600, day / 60 % 60, day % 60);
    (y, mo, d, h, mi, s, since.subsec_micros())
}

/// Days since 1970 to year, month, day.
///
/// Counts years from 1 March so the leap day falls at the end of a year,
/// within 400-year cycles of exactly 146,097 days.
fn date(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + u64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_dates() {
        // Checked against `date -u -d @<seconds>`.
        for (secs, expected) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_709_251_199, "2024-02-29T23:59:59Z"),
            (1_709_251_200, "2024-03-01T00:00:00Z"),
            (4_107_542_400, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(secs)), expected);
        }
    }

    #[test]
    fn ids_sort_by_time() {
        let t = UNIX_EPOCH + Duration::from_micros(1_797_690_725_000_009);
        let later = t + Duration::from_micros(1);
        assert!(action_id(t) < action_id(later));
        assert!(action_id(later) < action_id(t + Duration::from_secs(1)));
    }
}
