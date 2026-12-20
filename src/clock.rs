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

/// Reads back a time written by [`timestamp`]. Anything else gives `None`.
pub fn parse(text: &str) -> Option<SystemTime> {
    let b = text.as_bytes();
    let fixed = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'Z'),
    ];
    if b.len() != 20 || fixed.iter().any(|&(i, c)| b[i] != c) {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<u64> {
        let digits = text.get(from..to)?;
        digits
            .bytes()
            .all(|d| d.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, s) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if y < 1970 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59
    {
        return None;
    }
    let secs = days(y, mo, d) * 86_400 + h * 3600 + mi * 60 + s;
    let time = UNIX_EPOCH + Duration::from_secs(secs);
    // Rejects dates that don't exist, such as 31 February.
    (timestamp(time) == text).then_some(time)
}

/// How long ago `then` was, the way a person would say it.
pub fn ago(then: SystemTime, now: SystemTime) -> String {
    let secs = now.duration_since(then).unwrap_or(Duration::ZERO).as_secs();
    let say = |n: u64, unit: &str| {
        let plural = if n == 1 { "" } else { "s" };
        format!("{n} {unit}{plural} ago")
    };
    match secs {
        0..60 => "just now".to_owned(),
        60..3600 => say(secs / 60, "minute"),
        3600..86_400 => say(secs / 3600, "hour"),
        86_400..172_800 => "yesterday".to_owned(),
        _ => say(secs / 86_400, "day"),
    }
}

/// Year, month, day to days since 1970. The inverse of [`date`].
fn days(y: u64, mo: u64, d: u64) -> u64 {
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y / 400;
    let yoe = y % 400;
    let mp = if mo > 2 { mo - 3 } else { mo + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
    fn parse_reads_back_what_timestamp_wrote() {
        for secs in [0, 951_782_400, 1_709_251_199, 1_797_690_725, 4_107_542_400] {
            let time = UNIX_EPOCH + Duration::from_secs(secs);
            assert_eq!(parse(&timestamp(time)), Some(time), "{secs}");
        }
        for bad in [
            "",
            "2026-12-19",
            "2026-12-19T14:32:05",
            "2026-12-19 14:32:05Z",
            "2026-02-31T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-12-19T24:00:00Z",
            "1969-12-31T23:59:59Z",
            "2026-12-19T14:32:0xZ",
            "+026-12-19T14:32:05Z",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn ago_reads_like_a_person() {
        let now = UNIX_EPOCH + Duration::from_secs(1_797_690_725);
        let before = |secs| now - Duration::from_secs(secs);
        assert_eq!(ago(before(5), now), "just now");
        assert_eq!(ago(before(60), now), "1 minute ago");
        assert_eq!(ago(before(150), now), "2 minutes ago");
        assert_eq!(ago(before(3600), now), "1 hour ago");
        assert_eq!(ago(before(86_399), now), "23 hours ago");
        assert_eq!(ago(before(86_400), now), "yesterday");
        assert_eq!(ago(before(3 * 86_400), now), "3 days ago");
        // A clock that went backwards must not say "in the future".
        assert_eq!(ago(now + Duration::from_secs(30), now), "just now");
    }

    #[test]
    fn ids_sort_by_time() {
        let t = UNIX_EPOCH + Duration::from_micros(1_797_690_725_000_009);
        let later = t + Duration::from_micros(1);
        assert!(action_id(t) < action_id(later));
        assert!(action_id(later) < action_id(t + Duration::from_secs(1)));
    }
}
