//! `artidir adopt <page> <dest> [--name N] [--dry-run] [--json]`
//! (`spec/cli.md` §1): a lone page made an app — its bytes become the
//! entry of a new folder, made only where nothing is, as `scaffold` makes
//! one: staged beside `dest` and published with a no-replace rename, so
//! nothing is ever written over. The page stays where it was (decision 55).
//! `page` and `dest` are each a Ref or a path, named as given, never as an
//! absolute path.

use crate::check::folder_of;
use crate::machine::Failure;
use crate::{EXIT_REFUSED, EXIT_USAGE, Sources};
use artidir_core::report::REPORT_VERSION;
use artidir_core::rpc::{Ctx, ScaffoldError, adopt_files, scaffold, scaffold_check};
use serde_json::json;
use std::process::ExitCode;

/// What to make: from which page, where, and what its manifest says.
pub struct Request<'a> {
    pub page: &'a str,
    pub dest: &'a str,
    pub name: Option<&'a str>,
}

pub fn run(request: &Request<'_>, dry_run: bool, json: bool, sources: &Sources) -> ExitCode {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut core = None;
    let (page_named, page) = match folder_of(request.page, &cwd, &mut core, sources) {
        Ok(found) => found,
        Err(failure) => return failure.report("adopt", json),
    };
    let (named, dest) = match folder_of(request.dest, &cwd, &mut core, sources) {
        Ok(found) => found,
        Err(failure) => return failure.report("adopt", json),
    };
    let name = request
        .name
        .map(str::to_owned)
        .or_else(|| dest.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let ctx = Ctx::background();
    let files = match adopt_files(&ctx, &page, &name) {
        Ok(files) => files,
        Err(error) => return refused(&page_named, &error, json),
    };
    let created = if dry_run {
        if let Err(error) = scaffold_check(&ctx, &dest) {
            return refused(&named, &error, json);
        }
        false
    } else {
        if let Err(error) = scaffold(&ctx, &dest, &files) {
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
            "page": page_named,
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
            crate::terminal::shown(&page_named)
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
            failure.report("adopt", true)
        }
        ScaffoldError::Exists => {
            eprintln!("artidir adopt: {named}: {error}");
            ExitCode::from(EXIT_REFUSED)
        }
        ScaffoldError::UnknownTemplate(_) | ScaffoldError::Unusable(_) => {
            eprintln!("artidir adopt: {named}: {error}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}
