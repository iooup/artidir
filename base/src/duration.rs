//! A duration as a card's `expect` is written (`spec/format.md` §3.1):
//! weeks alone, `P1W`, or days, hours, and minutes, `P1DT12H`, each one to
//! four digits, in all from one minute to 366 days. The manifest reads a
//! card's `expect` by it, `artidir take` a lease, and `artidir-run`'s
//! `--every` and `--gap` (`run/README.md`).

/// The most digits of one number.
const DIGITS_MAX: usize = 4;
/// The longest duration: 366 days, in minutes.
const MAX_MINUTES: u32 = 366 * 24 * 60;

/// The minutes `text` names, or none when it is not such a duration.
pub fn minutes(text: &str) -> Option<u32> {
    let parse = |digits: &str| -> Option<u32> {
        ((1..=DIGITS_MAX).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse().ok())?
    };
    let rest = text.strip_prefix('P')?;
    let total = if let Some(weeks) = rest.strip_suffix('W') {
        parse(weeks)? * 7 * 24 * 60
    } else {
        let (days, time) = match rest.split_once('T') {
            Some((days, time)) => (days, Some(time)),
            None => (rest, None),
        };
        let mut total = 0;
        if !days.is_empty() {
            total += parse(days.strip_suffix('D')?)? * 24 * 60;
        } else if time.is_none() {
            return None;
        }
        if let Some(mut time) = time {
            if time.is_empty() {
                return None;
            }
            if let Some((hours, after)) = time.split_once('H') {
                total += parse(hours)? * 60;
                time = after;
            }
            if !time.is_empty() {
                total += parse(time.strip_suffix('M')?)?;
            }
        }
        total
    };
    (1..=MAX_MINUTES).contains(&total).then_some(total)
}

/// `minutes` in words, as a card's `runner` says it: `1 hour`, `2 days 6
/// hours`, `1 hour 30 minutes`, `1 week`.
pub fn words(minutes: u32) -> String {
    let unit = |n: u32, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    let week = 7 * 24 * 60;
    if minutes.is_multiple_of(week) {
        return unit(minutes / week, "week");
    }
    let (days, hours, mins) = (minutes / 1440, minutes % 1440 / 60, minutes % 60);
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(unit(days, "day"));
    }
    if hours > 0 {
        parts.push(unit(hours, "hour"));
    }
    if mins > 0 {
        parts.push(unit(mins, "minute"));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_counts_weeks_or_days_hours_and_minutes() {
        for (text, wanted) in [
            ("P1W", Some(7 * 24 * 60)),
            ("P52W", Some(52 * 7 * 24 * 60)),
            ("P1D", Some(24 * 60)),
            ("P31D", Some(31 * 24 * 60)),
            ("P366D", Some(MAX_MINUTES)),
            ("PT6H", Some(6 * 60)),
            ("PT30M", Some(30)),
            ("PT1M", Some(1)),
            ("PT1H", Some(60)),
            ("P1DT12H", Some(36 * 60)),
            ("P1DT6H30M", Some(30 * 60 + 30)),
            ("PT0001H", Some(60)),
            ("P367D", None),
            ("P53W", None),
            ("PT0M", None),
            ("P0D", None),
            ("P", None),
            ("PT", None),
            ("P1DT", None),
            ("P1M", None),
            ("P1Y", None),
            ("PT30S", None),
            ("PT1.5H", None),
            ("PT30M6H", None),
            ("PT1H1", None),
            ("P1W1D", None),
            ("P1D1D", None),
            ("PT12345M", None),
            ("P10000D", None),
            ("p1d", None),
            ("1D", None),
            ("1H", None),
            ("P-1D", None),
            ("P+1D", None),
            ("", None),
        ] {
            assert_eq!(minutes(text), wanted, "{text}");
        }
    }

    #[test]
    fn a_duration_reads_in_words() {
        assert_eq!(words(60), "1 hour");
        assert_eq!(words(90), "1 hour 30 minutes");
        assert_eq!(words(15), "15 minutes");
        assert_eq!(words(2 * 1440 + 360), "2 days 6 hours");
        assert_eq!(words(7 * 1440), "1 week");
    }
}
