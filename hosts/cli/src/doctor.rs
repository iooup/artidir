//! `artidir doctor [--json]` (`spec/cli.md` §2.1): machine state, the sources
//! it names, the watcher's limits, and what interrupted writes left
//! behind, reported path-free. It writes nothing. The text shows every
//! name through `terminal::shown`, since a leftover's name is whatever is
//! on disk.

use crate::machine::{Failure, home, machine_state, state_dir, workspace};
use crate::terminal::{issue_line, shown, summary_line};
use artidir_core::report::{self, Doctor, Temporary};
use artidir_core::rpc::{ConfigError, Ctx};
use std::fmt::Write as _;
use std::process::ExitCode;

/// The report as text: each section, then the issues and their summary.
pub fn text(report: &Doctor) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "machine state: {}",
        if report.state.present {
            "present"
        } else {
            "absent; nothing is recorded on this machine yet"
        }
    );
    // A start's own words, where machine state's folder stops it.
    if report.issues.iter().any(|i| i.code == "state_unopened") {
        let _ = writeln!(out, "  {}", ConfigError::State);
    }
    let _ = writeln!(
        out,
        "workspace folder: {}",
        if report.workspace_chosen {
            "chosen"
        } else {
            "not chosen yet, so artidir uses the default one"
        }
    );
    let _ = writeln!(out, "sources:");
    for source in &report.sources {
        let _ = writeln!(
            out,
            "  {}  {}  {}",
            shown(&source.id),
            if source.kind == "main" {
                "workspace"
            } else {
                "mounted"
            },
            if source.available {
                "available"
            } else {
                "unavailable"
            }
        );
    }
    let watch = &report.watch;
    let mut watching = if watch.recursive {
        format!("{}, one recursive stream per source", watch.backend)
    } else {
        format!("{}, a watch per folder", watch.backend)
    };
    let _ = write!(watching, "; at most {} paths per process", watch.max_paths);
    if let Some(system) = &watch.system {
        let _ = write!(
            watching,
            "; the kernel allows {} watches and {} instances per user",
            system.max_user_watches, system.max_user_instances
        );
    }
    let _ = writeln!(out, "watching: {watching}");
    if !report.skills.is_empty() {
        let _ = writeln!(out, "agent skill:");
        for skill in &report.skills {
            let place = match skill.place.as_str() {
                "agents" => "~/.agents/skills",
                "claude" => "~/.claude/skills",
                other => other,
            };
            let state = match skill.state.as_str() {
                "absent" => "not installed",
                "current" => "artidir's, current",
                "stale" => {
                    "artidir's, from another version: install it again in the app (Settings › Agents › Install Agent Skill…)"
                }
                "unmanaged" => "not artidir's, so artidir leaves it alone",
                other => other,
            };
            let _ = writeln!(out, "  {}  {place}  {state}", shown(&skill.place));
        }
    }

    let mut left: Vec<(&str, &Temporary)> = Vec::new();
    if let Some(temporary) = &report.state.temporary {
        left.extend(temporary.iter().map(|t| ("machine state", t)));
    }
    for source in &report.sources {
        if let Some(temporary) = &source.temporary {
            left.extend(temporary.iter().map(|t| (source.id.as_str(), t)));
        }
    }
    if left.is_empty() {
        let _ = writeln!(out, "temporary files: none");
    } else {
        let _ = writeln!(
            out,
            "temporary files, left by writes that stopped before their rename \
             (artidir never removes them; remove one once no artidir is writing):"
        );
        for (place, t) in left {
            let path = if t.folder == "." {
                shown(&t.name).into_owned()
            } else {
                format!("{}/{}", shown(&t.folder), shown(&t.name))
            };
            let place = shown(place);
            let modified = t
                .modified
                .as_deref()
                .map(|m| format!("  modified {m}"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  {place}  {path}  {}  {} byte{}{modified}",
                t.kind,
                t.bytes,
                if t.bytes == 1 { "" } else { "s" }
            );
        }
    }

    if report
        .sources
        .iter()
        .any(|s| s.entry_links.as_ref().is_some_and(|l| !l.is_empty()))
    {
        let _ = writeln!(
            out,
            "folders whose entry is a link out of their source or to nothing \
             (each shows as a plain folder, yet takes no new file from an agent's \
             or a device's grant, in it or below it; remove the link, or replace \
             it with a file):"
        );
        for source in &report.sources {
            let place = shown(&source.id);
            for folder in source.entry_links.iter().flatten() {
                if folder == "." {
                    let _ = writeln!(
                        out,
                        "  {place}  .  its top, so a device writes no documents in it"
                    );
                } else {
                    let _ = writeln!(out, "  {place}  {}", shown(folder));
                }
            }
            if let Some(more) = source.entry_links_more {
                let _ = writeln!(out, "  {place}  and {more} more");
            }
        }
    }

    if !report.issues.is_empty() {
        let _ = writeln!(out, "issues:");
        for issue in &report.issues {
            issue_line(&mut out, issue);
        }
    }
    summary_line(&mut out, &report.summary);
    out
}

pub fn run(json: bool) -> ExitCode {
    let (state, workspace) = match state_dir().and_then(|state| Ok((state, workspace()?))) {
        Ok((Some(state), Some(workspace))) => (state, workspace),
        Ok(_) => {
            return Failure::Internal(
                "no home folder, so no machine state to look at".to_owned(),
                Some(machine_state()),
            )
            .report("doctor", json);
        }
        Err(failure) => return failure.report("doctor", json),
    };
    let home = match home() {
        Ok(home) => home,
        Err(failure) => return failure.report("doctor", json),
    };
    let report = report::doctor(&Ctx::background(), &state, &workspace, home.as_deref());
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
