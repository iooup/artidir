//! What `enable` takes (`run/README.md`): the rules an agent's folder meets
//! when it is enabled, and again each time a folder the companion follows
//! is taken anew. They read the folder held open and what `artidir`
//! reports of it, and change nothing.

use crate::artidir::{Artidir, Got};
use crate::card::{self, Card};
use crate::place::{self, Source};
use artidir_base::card::{Agent, Place};
use artidir_base::refs::{Ref, Rel};
use artidir_fs::folder::{Folder, Kind};
use serde_json::Value;
use std::ffi::OsString;
use std::path::Path;

/// An agent's folder that meets the rules.
pub struct Judged {
    pub card: Card,
    pub agent: Agent,
    pub source: Source,
}

/// Reads the agent's folder held at `held`, whose real path is `folder`:
/// what it is, or the rule it breaks, in words. With `follow`, it must also
/// be one the companion may follow.
pub fn judge(
    artidir: &Artidir,
    held: &Folder,
    folder: &Path,
    follow: bool,
) -> Result<Judged, String> {
    // artidir reads no card in a hidden folder, and the file beside each
    // copy that a run holds has a hidden name: a copy never meets it.
    if folder
        .file_name()
        .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
    {
        return Err(
            "its name begins with a dot, and artidir reads no hidden folder: rename it".to_owned(),
        );
    }
    let card = card::read(held).map_err(|e| format!("not an agent's folder: {}", e.0))?;
    let run_sh = held
        .folder("run".as_ref())
        .and_then(|run| run.stat("run.sh".as_ref()));
    if !run_sh.is_ok_and(|s| s.kind == Kind::File) {
        return Err("not an agent's folder: it has no run/run.sh".to_owned());
    }
    let checked = artidir.check(folder)?;
    if !checked.valid {
        return Err(
            "artidir check does not find its arti.json valid; run artidir check on the folder"
                .to_owned(),
        );
    }
    // A card artidir finds valid reads here as the core reads it; one
    // that does not is an artidir and a companion that disagree.
    let agent = card.parsed().ok_or(
        "its agent card is not one this artidir-run reads as artidir does; run artidir check on the folder",
    )?;
    let elsewhere = match agent.place {
        None | Some(Place::ThisMac) => None,
        Some(Place::Cloud) => Some("the cloud"),
        Some(Place::Provider) => Some("a provider's product"),
    };
    if let Some(place) = elsewhere {
        return Err(format!(
            "its card says it runs in {place}, not on this machine"
        ));
    }
    let source = place::source_of(artidir, folder)?;
    if follow && let Some(why) = reachable(artidir, held, &source, &checked.apps)? {
        return Err(format!(
            "it cannot follow this folder: {why}, so what runs could be changed by an agent, a device, or a page the user let write there"
        ));
    }
    Ok(Judged {
        card,
        agent,
        source,
    })
}

/// Where a grant of the core could write in the agent's folder (decision
/// 51), which following would then run; none when no grant reaches it. An
/// app's files are in reach of who may change that app, and a folder's
/// `data/` of who may add files to it (`spec/capabilities.md` §1); no
/// grant reaches the rest of a folder that holds an agent's card.
fn reachable(
    artidir: &Artidir,
    held: &Folder,
    source: &Source,
    apps: &[String],
) -> Result<Option<String>, String> {
    match apps.first().map(String::as_str) {
        Some(".") => return Ok(Some("it is an app".to_owned())),
        Some(app) => return Ok(Some(format!("it holds an app, {app}"))),
        None => {}
    }
    let names = held
        .names()
        .map_err(|e| format!("the folder could not be read: {e}"))?;
    if names
        .iter()
        .any(|name| name.eq_ignore_ascii_case("data") && is_folder(held, name))
    {
        return Ok(Some("it holds a data folder".to_owned()));
    }
    let mut above = source.agent.rel().parent();
    while let Some(rel) = above {
        let at = Ref::new(source.id.clone(), rel.clone());
        match app_at(artidir, &at)? {
            App::No => {}
            App::Yes => return Ok(Some(format!("it lies in an app, {at}"))),
            App::Unknown => {
                return Ok(Some(format!(
                    "{at} above it could be an app, and its arti.json cannot be read"
                )));
            }
        }
        above = rel.parent();
    }
    Ok(None)
}

fn is_folder(held: &Folder, name: &OsString) -> bool {
    held.stat(name).is_ok_and(|s| s.kind == Kind::Folder)
}

enum App {
    No,
    Yes,
    Unknown,
}

/// Whether the folder at `folder` is an app: it holds `app.html`, or a
/// manifest that names an entry, there yet or not.
fn app_at(artidir: &Artidir, folder: &Ref) -> Result<App, String> {
    let file = |name: &str| -> Result<Option<Option<String>>, String> {
        let rel = folder.rel().join(name).unwrap_or_else(|_| Rel::root());
        let named = OsString::from(Ref::new(folder.source().clone(), rel).to_string());
        Ok(match artidir.get(&named)? {
            Got::Refused { reason, .. } if reason == "not_found" => None,
            Got::Refused { .. } => Some(None),
            Got::File { content, .. } => Some(content),
        })
    };
    if let Some(manifest) = file("arti.json")? {
        let manifest: Option<Value> = manifest.and_then(|text| serde_json::from_str(&text).ok());
        match manifest.as_ref().and_then(Value::as_object) {
            None => return Ok(App::Unknown),
            Some(manifest) if manifest.contains_key("entry") => return Ok(App::Yes),
            Some(_) => {}
        }
    }
    Ok(match file("app.html")? {
        None => App::No,
        Some(_) => App::Yes,
    })
}
