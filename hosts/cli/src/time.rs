//! `--since`: an RFC 3339 time, or a duration back from now written as a
//! card's `expect` is (`spec/format.md` §3.1) — `PT2M`, `PT1H`, `P1D` — in
//! seconds since the Unix epoch, without a date library; and the time a
//! receipt is set, in UTC.

use artidir_core::rpc::{parse_duration_minutes, parse_rfc3339};

/// Seconds since the epoch of `text`, relative to `now` for a duration.
pub fn since(text: &str, now: u64) -> Option<u64> {
    parse_duration_minutes(text)
        .map(|minutes| now.saturating_sub(u64::from(minutes) * 60))
        .or_else(|| rfc3339(text))
}

/// An RFC 3339 time with an offset, as the core reads one
/// ([`parse_rfc3339`]); none before the epoch.
pub fn rfc3339(text: &str) -> Option<u64> {
    u64::try_from(parse_rfc3339(text)?).ok()
}

/// Seconds since the epoch by the system's clock.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// `seconds` since the epoch as RFC 3339 in UTC, `YYYY-MM-DDTHH:MM:SSZ`
/// (Howard Hinnant's `civil_from_days`).
pub fn utc(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(i64::MAX / 2);
    let rest = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::{rfc3339, since, utc};

    #[test]
    fn times_and_durations_read_as_seconds() {
        assert_eq!(rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(rfc3339("2026-09-28T00:00:00Z"), Some(20_724 * 86_400));
        assert_eq!(rfc3339("2026-09-28T02:00:00+02:00"), Some(20_724 * 86_400));
        assert_eq!(rfc3339("2026-09-28T00:00:00.123Z"), Some(20_724 * 86_400));
        assert_eq!(rfc3339("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        for bad in [
            "2026-13-01T00:00:00Z",
            "2026-02-31T00:00:00Z",
            "2026-09-28T00:00:00+99:99",
            "2026-09-28 00:00:00Z",
            "2026-09-28T00:00:00",
            "yesterday",
        ] {
            assert_eq!(rfc3339(bad), None, "{bad}");
        }
        assert_eq!(since("PT2M", 1000), Some(880));
        assert_eq!(since("PT1H", 1000), Some(0));
        assert_eq!(since("P3D", 1_000_000), Some(1_000_000 - 259_200));
        assert_eq!(since("P1W", 1_000_000), Some(1_000_000 - 604_800));
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(20_724 * 86_400 + 3_723), "2026-09-28T01:02:03Z");
        assert_eq!(utc(1_709_208_000), "2024-02-29T12:00:00Z");
        for seconds in [951_782_400, 4_107_542_399, 1_766_102_400] {
            assert_eq!(rfc3339(&utc(seconds)), Some(seconds), "{seconds}");
        }
        for short in ["2m", "1h", "3d", "PT", "P2M"] {
            assert_eq!(
                since(short, 1000),
                None,
                "{short}: as a card's expect is written, or nothing"
            );
        }
    }
}
