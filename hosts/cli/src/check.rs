//! `artidir check <dir>... [--strict] [--json]` (`spec/cli.md` §1–3): each
//! folder on its own, reported path-free.

use crate::machine::{self, Failure};
use crate::{Sources, terminal};
use artidir_core::report::{self, Report};
use artidir_core::rpc::{Ctx, Dispatcher};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

/// How an argument is named in the report: as given, normalized to a
/// relative path when possible, and never absolute.
pub fn shown(arg: &Path, cwd: &Path) -> String {
    let path = if arg.is_absolute() {
        match arg.strip_prefix(cwd) {
            Ok(rest) => rest.to_path_buf(),
            Err(_) => PathBuf::from(arg.file_name().unwrap_or_default()),
        }
    } else {
        arg.to_path_buf()
    };
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
            Component::ParentDir => Some("..".to_owned()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// The report as text: one line per artifact, one per issue, then the
/// summary. Folder names are whatever is on disk and pointers may carry a
/// manifest's keys, so both are shown through `terminal::shown`.
pub fn text(report: &Report) -> String {
    let mut out = String::new();
    for result in &report.results {
        for artifact in &result.artifacts {
            let rel = if artifact.rel == "." {
                result.root.clone()
            } else if result.root == "." {
                artifact.rel.clone()
            } else {
                format!("{}/{}", result.root, artifact.rel)
            };
            let state = artifact
                .manifest
                .as_ref()
                .map_or("absent", |m| m.state.as_str());
            let _ = writeln!(
                out,
                "{}  {}  manifest {state}",
                terminal::shown(&rel),
                artifact.kind
            );
            for issue in &artifact.issues {
                terminal::issue_line(&mut out, issue);
            }
        }
    }
    terminal::summary_line(&mut out, &report.summary);
    out
}

/// Where a folder argument is, and how the report names it: a Ref of a
/// known source as given, when it reads as one and names no path that
/// exists; otherwise a path, shown as `shown` shows it. The core resolves
/// a Ref only when one is given, so a path needs no machine state.
pub fn folder_of(
    arg: &str,
    cwd: &Path,
    core: &mut Option<Dispatcher>,
    sources: &Sources,
) -> Result<(String, PathBuf), Failure> {
    let path = Path::new(arg);
    if !machine::reads_as_ref(arg) || path.exists() {
        return Ok((shown(path, cwd), path.to_path_buf()));
    }
    if core.is_none() {
        *core = Some(machine::dispatcher(sources)?);
    }
    let d = core
        .as_ref()
        .ok_or_else(|| Failure::Internal("no core".to_owned(), None))?;
    let native = d
        .path_of_ref(arg)
        .ok_or_else(|| Failure::InvalidRef(arg.to_owned()))?;
    Ok((arg.to_owned(), native))
}

pub fn run(dirs: &[String], strict: bool, json: bool, sources: &Sources) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut core = None;
    let mut folders: Vec<(String, PathBuf)> = Vec::new();
    for dir in dirs {
        match folder_of(dir, &cwd, &mut core, sources) {
            Ok(folder) => folders.push(folder),
            Err(failure) => return failure.report("check", json),
        }
    }
    let report = match report::check(&Ctx::background(), &folders) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("artidir check: {error}");
            return ExitCode::from(crate::EXIT_USAGE);
        }
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        print!("{}", text(&report));
    }
    if strict && report.summary.errors > 0 {
        ExitCode::from(crate::EXIT_REFUSED)
    } else {
        ExitCode::SUCCESS
    }
}
