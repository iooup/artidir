//! Times as artidir writes and reads them: seconds since the Unix epoch;
//! RFC 3339 in UTC to the second, as a report, an API result, and a run
//! record write one; the calendar day `state.json` keeps
//! (`spec/refs-and-storage.md` §6); the `YYYYMMDDTHHMMSSZ` a run record's
//! name begins with (`spec/format.md` §3.2); and RFC 3339 read with any
//! offset. The clock is never read here: each caller passes the time it
//! took.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch; a time before it is 0.
pub fn unix(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// RFC 3339 in UTC, to the second: `2026-12-19T10:15:00Z`.
pub fn rfc3339(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// The start a run record's name begins with: `20261219T101500Z`.
pub fn stamp(secs: i64) -> String {
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// Seconds since the Unix epoch of an RFC 3339 time with an offset —
/// `2026-10-06T16:15:04-04:00`, `2026-10-06T20:15:04.5Z` — its fraction
/// dropped and a leap second read as the next; none when it is not one.
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    let number = |at: std::ops::Range<usize>| -> Option<i64> {
        let digits = text.get(at)?;
        digits
            .bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let bytes = text.as_bytes();
    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if bytes.len() < 20 || separators.iter().any(|&(at, c)| bytes[at] != c) {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let mut rest = text.get(19..)?;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = fraction.get(digits..)?;
    }
    let offset = if rest == "Z" {
        0
    } else {
        let sign = match rest.as_bytes() {
            [b'+', _, _, b':', _, _] => 1,
            [b'-', _, _, b':', _, _] => -1,
            _ => return None,
        };
        let (hours, minutes) = (rest.get(1..3)?, rest.get(4..6)?);
        let all_digits = |part: &str| part.bytes().all(|c| c.is_ascii_digit());
        if !all_digits(hours) || !all_digits(minutes) {
            return None;
        }
        let (hours, minutes): (i64, i64) = (hours.parse().ok()?, minutes.parse().ok()?);
        if hours > 23 || minutes > 59 {
            return None;
        }
        sign * (hours * 3600 + minutes * 60)
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=month_days).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

/// The count of days since 1970-01-01 of a calendar day written
/// `2026-11-12`, as `state.json` keeps a day of use
/// (`spec/refs-and-storage.md` §6); none when it is not a day.
pub fn parse_day(text: &str) -> Option<i64> {
    if text.len() != 10 {
        return None;
    }
    parse_rfc3339(&format!("{text}T00:00:00Z")).map(|seconds| seconds.div_euclid(86_400))
}

/// The calendar day `days` after 1970-01-01, written `2026-11-12`.
pub fn day_text(days: i64) -> String {
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

/// The calendar day and time of `secs`, in UTC.
fn civil(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let rest = secs.rem_euclid(86_400);
    (year, month, day, rest / 3600, rest % 3600 / 60, rest % 60)
}

/// The count of days since 1970-01-01 of a proleptic Gregorian date
/// (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The proleptic Gregorian date of a count of days since 1970-01-01
/// (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn times_are_written_in_utc() {
        let at = |seconds: u64| rfc3339(unix(UNIX_EPOCH + Duration::from_secs(seconds)));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(20_724 * 86_400), "2026-09-28T00:00:00Z");
        assert_eq!(at(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(at(951_868_800), "2000-03-01T00:00:00Z");
        assert_eq!(at(4_102_444_799), "2099-12-31T23:59:59Z");
        // 2026-12-19T10:15:00Z, as a record's name begins.
        assert_eq!(rfc3339(1_797_675_300), "2026-12-19T10:15:00Z");
        assert_eq!(stamp(1_797_675_300), "20261219T101500Z");
        assert_eq!(rfc3339(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_798_761_600), "2027-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_825_600), "2000-02-29T12:00:00Z");
        // A time before the epoch is the epoch; one with a fraction is the
        // second it falls in.
        assert_eq!(unix(UNIX_EPOCH - Duration::from_secs(5)), 0);
        assert_eq!(
            rfc3339(unix(UNIX_EPOCH + Duration::from_millis(1_500))),
            "1970-01-01T00:00:01Z"
        );
    }

    #[test]
    fn rfc3339_times_with_an_offset_parse_to_the_same_instant() {
        let at = parse_rfc3339("2026-10-06T20:15:04Z").unwrap();
        assert_eq!(parse_rfc3339("2026-10-06T16:15:04-04:00"), Some(at));
        assert_eq!(parse_rfc3339("2026-10-06T23:15:04.75+03:00"), Some(at));
        assert_eq!(rfc3339(at), "2026-10-06T20:15:04Z");
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        for wrong in [
            "2026-10-06 20:15:04Z",
            "2026-10-06T20:15:04",
            "2026-10-06T20:15:04+0300",
            "2026-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-10-06T24:00:00Z",
            "2026-10-06T20:15:04.Z",
            "2026-10-06T20:15:04z",
            "２026-10-06T20:15:04Z",
            "",
        ] {
            assert_eq!(parse_rfc3339(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_calendar_day_reads_as_its_count_and_writes_back() {
        assert_eq!(parse_day("1970-01-01"), Some(0));
        assert_eq!(parse_day("2026-09-28"), Some(20_724));
        assert_eq!(parse_day("2024-02-29"), Some(19_782));
        for day in ["1970-01-01", "2024-02-29", "2026-11-12", "2026-12-31"] {
            assert_eq!(parse_day(day).map(day_text).as_deref(), Some(day));
        }
        for wrong in [
            "2026-02-30",
            "2026-13-01",
            "2026-1-01",
            "2026-11-12T00:00:00Z",
            "20261112",
            "2026/11/12",
            "٢٠٢٦-١١-١٢",
            "",
        ] {
            assert_eq!(parse_day(wrong), None, "{wrong}");
        }
    }
}
