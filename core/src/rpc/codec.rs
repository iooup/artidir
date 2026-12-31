//! Encodings on the wire: base64 content (`spec/api.md`, `Encoding`) and
//! RFC 3339 times. Small and strict, instead of two dependencies. Both,
//! and calendar days and durations, are read and written by
//! `artidir-base`'s rules (decision 56), which the companions share.

use artidir_base::time;
use std::time::SystemTime;

pub use artidir_base::base64::{decode as from_base64, encode as base64};
pub use artidir_base::duration::minutes as parse_duration_minutes;
pub use artidir_base::time::parse_rfc3339;
pub(crate) use artidir_base::time::{day_text, parse_day};

/// A UTC time as RFC 3339 to the second: `2026-09-27T08:12:03Z`. Times
/// before 1970 read as 1970.
pub(crate) fn rfc3339(at: SystemTime) -> String {
    time::rfc3339(time::unix(at))
}

#[cfg(test)]
mod tests {
    use super::rfc3339;
    use std::time::{Duration, SystemTime};

    #[test]
    fn a_time_reads_as_rfc_3339_in_utc_and_one_before_1970_as_1970() {
        let at = |seconds: u64| rfc3339(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
        assert_eq!(at(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(
            rfc3339(SystemTime::UNIX_EPOCH - Duration::from_secs(5)),
            "1970-01-01T00:00:00Z"
        );
    }
}
