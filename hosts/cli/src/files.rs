//! `artidir get`, `artidir put`, and `artidir delete` (`spec/cli.md` §1):
//! read a file, or write or delete one inside an app's `data/` exactly as
//! a guest save or remove does — the JSON and schema checks, the
//! parent-directory lock, and history — as the `cli` principal, which may
//! touch only what the command line names.

use crate::machine::{Failure, Writer, call, call_by, dispatcher, emit, pretty, target};
use crate::terminal::shown;
use crate::{EXIT_INTERNAL, Sources};
use artidir_core::report::REPORT_VERSION;
use artidir_core::rpc::{CliGrants, Ctx, MintError, base64, from_base64};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;

pub fn get(text: &str, json: bool, sources: &Sources) -> ExitCode {
    match read(text, sources) {
        Ok(read) if json => emit(&pretty(&json!({
            "reportVersion": REPORT_VERSION,
            "ref": read["ref"],
            "revision": read["revision"],
            "encoding": read["encoding"],
            "content": read["content"],
        }))),
        Ok(read) => {
            let content = read["content"].as_str().unwrap_or_default();
            let bytes = if read["encoding"] == "base64" {
                from_base64(content).unwrap_or_default()
            } else {
                content.as_bytes().to_vec()
            };
            let mut out = std::io::stdout().lock();
            if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                return ExitCode::from(EXIT_INTERNAL);
            }
            ExitCode::SUCCESS
        }
        Err(failure) => failure.report("get", json),
    }
}

/// The `file.read` result for the file `text` names.
fn read(text: &str, sources: &Sources) -> Result<Value, Failure> {
    let d = dispatcher(sources)?;
    let target = target(&d, text)?;
    let grants = CliGrants {
        named: vec![target.clone()],
        ..CliGrants::default()
    };
    let principal = d
        .mint_cli(&Ctx::background(), &grants)
        .map_err(|error| Failure::InvalidRef(error.to_string()))?;
    call(&d, &principal, "file.read", json!({ "ref": target })).map_err(Failure::Refused)
}

/// What `put` is asked to write: the file, the revision it replaces or
/// a create, where the content comes from, and, with `--propose --as`, the
/// agent whose proposal it is.
pub struct Put<'a> {
    pub target: &'a str,
    pub base: Option<&'a str>,
    pub create: bool,
    pub from: Option<&'a Path>,
    pub agent: Option<&'a str>,
}

pub fn put(put: &Put<'_>, writer: Writer<'_>, json: bool, sources: &Sources) -> ExitCode {
    match write(put, writer, sources) {
        // What it wrote, or kept as a proposal, stays, as `take`'s receipt
        // does, whatever the output takes.
        Ok(result) if result["proposal"].is_string() => {
            if json {
                emit(&pretty(
                    &json!({"reportVersion": REPORT_VERSION, "ref": result["ref"], "proposal": result["proposal"]}),
                ))
            } else {
                emit(&format!(
                    "{}\n",
                    result["proposal"].as_str().unwrap_or_default()
                ))
            }
        }
        Ok(result) if json => emit(&pretty(
            &json!({"reportVersion": REPORT_VERSION, "ref": result["ref"], "revision": result["revision"]}),
        )),
        Ok(result) => emit(&format!(
            "{}\n",
            result["revision"].as_str().unwrap_or_default()
        )),
        Err(failure) => failure.report("put", json),
    }
}

/// The `file.write` or `file.create` result for the file `put` names.
fn write(put: &Put<'_>, writer: Writer<'_>, sources: &Sources) -> Result<Value, Failure> {
    let Put {
        target: text,
        base,
        create,
        from,
        agent,
    } = *put;
    let d = dispatcher(sources)?;
    let target = target(&d, text)?;
    // The content: the bytes of a local file the user names, or of
    // standard input; neither is a workspace path. A file --from names
    // that cannot be read is a usage error.
    let content = match from {
        Some(path) => std::fs::read(path).map_err(|error| {
            Failure::Usage(format!("cannot read the file --from names: {error}"))
        })?,
        None => {
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes).map_err(|error| {
                Failure::Internal(format!("cannot read standard input: {error}"), None)
            })?;
            bytes
        }
    };
    let grants = CliGrants {
        put: Some(target.clone()),
        propose: agent.map(str::to_owned),
        ..CliGrants::default()
    };
    let op = if base.is_some() && !create {
        "write"
    } else {
        "create"
    };
    let principal = d
        .mint_cli(&Ctx::background(), &grants)
        .map_err(|error| match error {
            MintError::InvalidName(_) => Failure::Usage(error.to_string()),
            MintError::UnknownAgent(_) => Failure::Decided {
                data: json!({"reason": "forbidden", "ref": target, "op": op, "detail": "not_granted"}),
                line: format!("forbidden: {error}"),
                hint: Some(
                    "Name an agent whose set artidir's Settings › Agents holds, or put without --propose.",
                ),
            },
            MintError::InvalidRef(_) => Failure::InvalidRef(error.to_string()),
            // `put` mints from no agent's places, under a context that is
            // never stopped.
            MintError::Stopped => Failure::Internal(error.to_string(), None),
        })?;
    let (encoding, content) = match String::from_utf8(content) {
        Ok(text) => ("utf8", text),
        Err(error) => ("base64", base64(error.as_bytes())),
    };
    let outcome = match (base, create) {
        (Some(base), false) => call_by(
            &d,
            &principal,
            writer,
            "file.write",
            json!({"ref": target, "content": content, "encoding": encoding, "baseRevision": base}),
        ),
        _ => call_by(
            &d,
            &principal,
            writer,
            "file.create",
            json!({"ref": target, "content": content, "encoding": encoding}),
        ),
    };
    outcome.map_err(Failure::Refused)
}

/// `artidir delete`: the file `text` names, at the revision `base`, as
/// `arti_delete` deletes it, under the grant `delete` mints, which history
/// keeps as `writer` declares.
pub fn delete(
    text: &str,
    base: &str,
    writer: Writer<'_>,
    json: bool,
    sources: &Sources,
) -> ExitCode {
    match remove(text, base, writer, sources) {
        // What it deleted stays deleted whatever the output takes.
        Ok(target) if json => emit(&pretty(
            &json!({"reportVersion": REPORT_VERSION, "ref": target}),
        )),
        Ok(target) => emit(&format!("deleted {}\n", shown(&target))),
        Err(failure) => failure.report("delete", json),
    }
}

/// The `file.delete` of the file `delete` names; the Ref it deleted.
fn remove(
    text: &str,
    base: &str,
    writer: Writer<'_>,
    sources: &Sources,
) -> Result<String, Failure> {
    let d = dispatcher(sources)?;
    let target = target(&d, text)?;
    let grants = CliGrants {
        delete: Some(target.clone()),
        ..CliGrants::default()
    };
    let principal = d
        .mint_cli(&Ctx::background(), &grants)
        .map_err(|error| Failure::InvalidRef(error.to_string()))?;
    call_by(
        &d,
        &principal,
        writer,
        "file.delete",
        json!({"ref": target, "baseRevision": base}),
    )
    .map_err(Failure::Refused)?;
    Ok(target)
}
