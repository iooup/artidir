//! `artidir usage [--json]` (`spec/cli.md` §2.3): how artidir was used on
//! this machine, from what machine state already keeps — the days of use
//! and history's activity log — reported path-free. It writes nothing and
//! sends nothing. The text shows every Ref and every writer's name through
//! `terminal::shown`, since a name is whatever its writer declared.

use crate::machine::{Failure, machine_state, state_dir, workspace};
use crate::terminal::shown;
use crate::time;
use artidir_core::report::{self, DAILY_USE_DAYS, Usage, UsagePlace, UsageWeek};
use artidir_core::rpc::Ctx;
use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

/// `count` of `one`, or of `one` with an `s`.
fn counted(count: u64, one: &str) -> String {
    format!("{count} {one}{}", if count == 1 { "" } else { "s" })
}

/// The report as text: the writes by door, the days of use by week, then
/// each place.
pub fn text(report: &Usage) -> String {
    let mut out = String::new();
    let doors = &report.writes;
    let total = doors.shell + doors.guest + doors.cli + doors.mcp + doors.device;
    match &report.from {
        Some(from) => {
            let _ = writeln!(out, "writes kept, {from} to {}: {total}", report.to);
            for (door, count) in [
                ("in the window (shell)", doors.shell),
                ("in apps, by the user (guest)", doors.guest),
                ("through artidir put (cli)", doors.cli),
                ("through MCP (mcp)", doors.mcp),
                ("from a device the user added (device)", doors.device),
            ] {
                let _ = writeln!(out, "  {count:>6}  {door}");
            }
        }
        None => {
            let _ = writeln!(out, "writes kept: none");
        }
    }

    if report.weeks.is_empty() {
        let _ = writeln!(
            out,
            "days of use: none recorded yet; the desktop app records a day when it shows an app or a file"
        );
    } else {
        let _ = writeln!(
            out,
            "days of use, by week (a week starts on Monday; an app is in daily use on {DAILY_USE_DAYS} days or more):"
        );
        for week in &report.weeks {
            week_text(&mut out, week);
        }
    }

    if !report.places.is_empty() {
        let _ = writeln!(out, "places:");
        for place in &report.places {
            place_text(&mut out, place);
        }
    }
    out
}

fn week_text(out: &mut String, week: &UsageWeek) {
    let daily = u64::try_from(week.daily.len()).unwrap_or(u64::MAX);
    let summary = if week.used.is_empty() {
        "nothing used".to_owned()
    } else if daily == 0 {
        "no app in daily use".to_owned()
    } else {
        format!("{} in daily use", counted(daily, "app"))
    };
    let _ = writeln!(out, "  week of {}: {summary}", week.from);
    for used in &week.used {
        let _ = writeln!(
            out,
            "    {:<6}  {}{}",
            counted(u64::from(used.count), "day"),
            shown(&used.place),
            if week.daily.contains(&used.place) {
                "  (daily use)"
            } else {
                ""
            }
        );
    }
}

fn place_text(out: &mut String, place: &UsagePlace) {
    let _ = writeln!(out, "  {}", shown(&place.place));
    match place.days.first() {
        Some(newest) => {
            let days = u64::try_from(place.days.len()).unwrap_or(u64::MAX);
            let _ = writeln!(out, "    used on {}, last {newest}", counted(days, "day"));
        }
        None => {
            let _ = writeln!(out, "    no day of use recorded");
        }
    }
    match &place.last {
        Some(last) => {
            let _ = writeln!(out, "    {}, last {last}", counted(place.writes, "write"));
        }
        None => {
            let _ = writeln!(out, "    no writes kept");
        }
    }
    for writer in &place.writers {
        let name = match (&writer.by, writer.principal.as_str()) {
            (Some(by), _) => format!(" {}", shown(by)),
            // Only a `cli` or `mcp` writer declares a name.
            (None, "cli" | "mcp") => " (no name)".to_owned(),
            (None, _) => String::new(),
        };
        let _ = writeln!(
            out,
            "      {:>6}  {}{name}  last {}",
            writer.writes, writer.principal, writer.last
        );
    }
}

/// Prints the report as of `now`, an RFC 3339 time, or of the system's
/// clock without one.
pub fn run(json: bool, now: Option<&str>) -> ExitCode {
    let now = match now.map(|text| time::rfc3339(text).ok_or(text)) {
        None => SystemTime::now(),
        Some(Ok(seconds)) => SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        Some(Err(text)) => {
            return Failure::Usage(format!("--now takes an RFC 3339 time, not {text:?}"))
                .report("usage", json);
        }
    };
    let (state, workspace) = match state_dir().and_then(|state| Ok((state, workspace()?))) {
        Ok((Some(state), Some(workspace))) => (state, workspace),
        Ok(_) => {
            return Failure::Internal(
                "no home folder, so no machine state to look at".to_owned(),
                Some(machine_state()),
            )
            .report("usage", json);
        }
        Err(failure) => return failure.report("usage", json),
    };
    let report = match report::usage(&Ctx::background(), &state, &workspace, now) {
        Ok(report) => report,
        Err(error) => return Failure::Internal(error.to_string(), None).report("usage", json),
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        print!("{}", text(&report));
    }
    ExitCode::SUCCESS
}
