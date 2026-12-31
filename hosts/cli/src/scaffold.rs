//! `artidir scaffold <template> <dest> [--name N] [--style bare|kit]
//! [--dry-run] [--json]` (`spec/cli.md` §1): a new app from an embedded
//! template, made only where nothing is — the core stages it beside `dest`
//! and publishes it with a no-replace rename, so nothing is ever written
//! over. `dest` is a Ref or a path,
//! named as given, never as an absolute path.

use crate::check::folder_of;
use crate::machine::Failure;
use crate::{EXIT_REFUSED, EXIT_USAGE, Sources};
use artidir_core::report::REPORT_VERSION;
use artidir_core::rpc::{Ctx, ScaffoldError, Style, scaffold, scaffold_check, scaffold_files};
use clap::ValueEnum;
use serde_json::json;
use std::process::ExitCode;

/// `--style`.
#[derive(Clone, Copy, ValueEnum)]
pub enum StyleArg {
    /// The template's own look.
    Bare,
    /// The kit's house style, on the host's tokens.
    Kit,
}

/// What to make: from which template, where, and what its manifest says.
pub struct Request<'a> {
    pub template: &'a str,
    pub dest: &'a str,
    pub name: Option<&'a str>,
    pub style: StyleArg,
}

pub fn run(request: &Request<'_>, dry_run: bool, json: bool, sources: &Sources) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_default();
    let (named, dest) = match folder_of(request.dest, &cwd, &mut None, sources) {
        Ok(folder) => folder,
        Err(failure) => return failure.report("scaffold", json),
    };
    let name = request
        .name
        .map(str::to_owned)
        .or_else(|| dest.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let style = match request.style {
        StyleArg::Bare => Style::Bare,
        StyleArg::Kit => Style::Kit,
    };
    let files = match scaffold_files(request.template, &name, style) {
        Ok(files) => files,
        Err(error) => return refused(&named, &error, json),
    };
    let created = if dry_run {
        if let Err(error) = scaffold_check(&Ctx::background(), &dest) {
            return refused(&named, &error, json);
        }
        false
    } else {
        if let Err(error) = scaffold(&Ctx::background(), &dest, &files) {
            return refused(&named, &error, json);
        }
        true
    };
    if json {
        let listed: Vec<_> = files
            .iter()
            .map(|(rel, bytes)| json!({"file": rel, "bytes": bytes.len()}))
            .collect();
        let out = json!({
            "reportVersion": REPORT_VERSION,
            "template": request.template,
            "dest": named,
            "created": created,
            "files": listed,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else {
        let verb = if created { "created" } else { "would create" };
        println!(
            "{verb} {}/ from {}:",
            crate::terminal::shown(&named),
            request.template
        );
        for (rel, bytes) in &files {
            println!("  {rel}  {} bytes", bytes.len());
        }
    }
    ExitCode::SUCCESS
}

/// Why nothing was made: `exists` is a refusal (exit 1), reported as JSON
/// with `--json`; anything else is a usage error (exit 2).
fn refused(named: &str, error: &ScaffoldError, json: bool) -> ExitCode {
    let named = crate::terminal::shown(named);
    match error {
        ScaffoldError::Exists if json => {
            let failure = Failure::Refused(json!({"reason": "exists"}));
            failure.report("scaffold", true)
        }
        ScaffoldError::Exists => {
            eprintln!("artidir scaffold: {named}: {error}");
            ExitCode::from(EXIT_REFUSED)
        }
        ScaffoldError::UnknownTemplate(_) | ScaffoldError::Unusable(_) => {
            eprintln!("artidir scaffold: {named}: {error}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}
