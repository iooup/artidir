//! `artidir logs <appdir>` (`spec/cli.md` §1): what the app's guest last
//! reported, from the machine-local diagnostics log, for coding agents that
//! cannot see the window.

use crate::Sources;
use crate::machine::{Failure, call, dispatcher, target};
use crate::terminal::shown;
use crate::time;
use artidir_core::report::REPORT_VERSION;
use artidir_core::rpc::{CliGrants, Ctx};
use serde_json::{Value, json};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn run(
    app: &str,
    limit: Option<u64>,
    since: Option<&str>,
    as_json: bool,
    sources: &Sources,
) -> ExitCode {
    let (target, since, listed) = match list(app, limit, since, sources) {
        Ok(listed) => listed,
        Err(failure) => return failure.report("logs", as_json),
    };
    let entries: Vec<Value> = listed["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| {
            since.is_none_or(|since| {
                e["at"]
                    .as_str()
                    .and_then(time::rfc3339)
                    .is_some_and(|at| at >= since)
            })
        })
        .cloned()
        .collect();
    if as_json {
        let out = json!({"reportVersion": REPORT_VERSION, "app": target, "entries": entries});
        println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
    } else {
        // Oldest first, as a log reads; one line an entry, since a guest
        // wrote the source and the message (`terminal::shown`).
        for entry in entries.iter().rev() {
            let place = match (entry["source"].as_str(), entry["line"].as_u64()) {
                (Some(source), Some(line)) => format!(" {}:{line}", shown(source)),
                (Some(source), None) => format!(" {}", shown(source)),
                _ => String::new(),
            };
            println!(
                "{} {}{place} {}",
                shown(entry["at"].as_str().unwrap_or_default()),
                shown(entry["level"].as_str().unwrap_or_default()),
                shown(entry["message"].as_str().unwrap_or_default())
            );
        }
    }
    ExitCode::SUCCESS
}

/// The app's Ref, the `--since` cutoff in seconds, and its entries.
fn list(
    app: &str,
    limit: Option<u64>,
    since: Option<&str>,
    sources: &Sources,
) -> Result<(String, Option<u64>, Value), Failure> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let since = match since.map(|s| time::since(s, now).ok_or(s)) {
        None => None,
        Some(Ok(seconds)) => Some(seconds),
        Some(Err(text)) => {
            return Err(Failure::Usage(format!(
                "--since takes an RFC 3339 time, or a duration back from now written as a card's expect is, such as PT2M, not {text:?}"
            )));
        }
    };
    let d = dispatcher(sources)?;
    let target = target(&d, app)?;
    let principal = d
        .mint_cli(
            &Ctx::background(),
            &CliGrants {
                named: vec![target.clone()],
                ..CliGrants::default()
            },
        )
        .map_err(|error| Failure::InvalidRef(error.to_string()))?;
    let mut params = json!({ "ref": target });
    if let Some(limit) = limit {
        params["limit"] = json!(limit.clamp(1, 200));
    }
    let listed = call(&d, &principal, "diagnostics.list", params).map_err(Failure::Refused)?;
    Ok((target, since, listed))
}
