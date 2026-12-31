//! `artidir take` and `artidir settle` (`spec/cli.md` §1,
//! [decision 48](../../../docs/decisions.md#48-taking-an-outbox)):
//! an app's outbox file taken once, and what became of it. Each is a `get`
//! and a `put` in one: it mints what `artidir get` on the app's folder and
//! `artidir put` on its receipts file would, reads, decides by the rules in
//! `outbox.rs`, and replaces the receipts once under the revision it read,
//! reading again when another writer was first. It runs nothing: what
//! reads the file it prints is another process.

use crate::Sources;
use crate::machine::{Failure, Writer, call, call_by, dispatcher, emit, pretty, target};
use crate::outbox::{
    self, Candidate, Listing, RECEIPTS_MAX, Read, Receipt, Rules, Unsettled, Waiting,
};
use crate::time;
use artidir_core::report::{FileShape, REPORT_VERSION, outbox_stem, shape_failure};
use artidir_core::rpc::{
    CliGrants, Ctx, Dispatcher, Principal, from_base64, parse_duration_minutes,
};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::process::ExitCode;

/// How many times, in all, a verb reads the receipts and decides: it reads
/// again when another writer replaced them first, and past this it refuses
/// with `busy`.
const READS: usize = 16;

/// What became of an outbox file, as `settle` sets it: any status but
/// `pending` (`spec/format.md` §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Status {
    Done,
    Failed,
    Refused,
    Expired,
    Unknown,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Done => "done",
            Status::Failed => "failed",
            Status::Refused => "refused",
            Status::Expired => "expired",
            Status::Unknown => "unknown",
        }
    }
}

/// What `take` is asked.
pub struct Take<'a> {
    pub app: &'a str,
    pub kinds: &'a [String],
    pub max_age: Option<&'a str>,
    pub by: Option<&'a str>,
    /// The run history keeps with the receipts' write: `ARTIDIR_RUN`.
    pub run: Option<&'a str>,
    pub now: Option<&'a str>,
}

/// What `settle` is asked.
pub struct Settle<'a> {
    pub app: &'a str,
    pub id: &'a str,
    pub status: &'a str,
    pub note: Option<&'a str>,
    pub by: Option<&'a str>,
    /// The run history keeps with the receipts' write: `ARTIDIR_RUN`.
    pub run: Option<&'a str>,
    pub now: Option<&'a str>,
}

pub fn take(request: &Take<'_>, json: bool, sources: &Sources) -> ExitCode {
    match taking(request, || dispatcher(sources), &mut || {}) {
        Ok(taken) if json => emit(&pretty(&json!({
            "reportVersion": REPORT_VERSION,
            "id": taken.id,
            "ref": taken.r#ref,
            "revision": taken.revision,
            "content": taken.content,
        }))),
        Ok(taken) => emit(&taken.content),
        Err(failure) => failure.report("take", json),
    }
}

pub fn settle(request: &Settle<'_>, json: bool, sources: &Sources) -> ExitCode {
    match settling(request, || dispatcher(sources), &mut || {}) {
        Ok((receipts, revision)) if json => emit(&pretty(&json!({
            "reportVersion": REPORT_VERSION,
            "id": request.id,
            "status": request.status,
            "ref": receipts,
            "revision": revision,
        }))),
        Ok((_, revision)) => emit(&format!("{revision}\n")),
        Err(failure) => failure.report("settle", json),
    }
}

/// The outbox file a take gave: its id, Ref, revision, and text.
struct Taken {
    id: String,
    r#ref: String,
    revision: String,
    content: String,
}

/// Where an app's outbox is, by Ref.
struct Places {
    folder: String,
    receipts: String,
    waiting: Option<String>,
}

/// Takes one file: the core is opened once the arguments are found good,
/// and `before_write` runs before each replace of the receipts, where a
/// test plays another writer.
fn taking(
    request: &Take<'_>,
    open: impl FnOnce() -> Result<Dispatcher, Failure>,
    before_write: &mut dyn FnMut(),
) -> Result<Taken, Failure> {
    if let Some(kind) = request.kinds.iter().find(|kind| !outbox::is_kind(kind)) {
        return Err(Failure::Usage(format!(
            "--kind {kind:?} is not a kind: a lowercase letter, then lowercase letters, digits, and hyphens, at most 32"
        )));
    }
    let max_age = match request.max_age {
        Some(text) => Some(
            parse_duration_minutes(text)
                .map(|minutes| (i64::from(minutes) * 60, text))
                .ok_or_else(|| {
                    Failure::Usage(format!(
                        "--max-age {text:?} is not a duration written as a card's expect is, such as PT30M or P1D"
                    ))
                })?,
        ),
        None => None,
    };
    let now = clock(request.now)?;
    let at = time::utc(now);
    let by = request.by.and_then(outbox::by);
    let kinds: BTreeSet<String> = request.kinds.iter().cloned().collect();
    let d = open()?;
    let app = target(&d, request.app)?;
    let (principal, places) = outbox_of(&d, &app)?;
    // A create refused with `exists`, then no file to read: something that
    // is not a file stands where the receipts are named.
    let mut stands = false;
    for _ in 0..READS {
        let receipts = receipts(&d, &principal, &places.receipts)?;
        if stands && receipts.revision.is_none() {
            return Err(not_a_file(&places.receipts));
        }
        let (files, complete) = listing(&d, &principal, &places.folder)?;
        let listing = Listing {
            present: files.iter().map(|(id, _)| id.clone()).collect(),
            complete,
        };
        let receipted: BTreeSet<&str> = receipts
            .items
            .iter()
            .filter_map(|item| item.id.as_deref())
            .collect();
        // Each file is read and judged, and only what the order and an
        // answer's test need is kept: the one taken is read again.
        let mut candidates = Vec::new();
        let mut judged = Vec::new();
        for (id, at_ref) in files
            .iter()
            .filter(|(id, _)| !receipted.contains(id.as_str()))
        {
            if let Some((read, revision)) = read_asked(&d, &principal, at_ref) {
                candidates.push(Candidate {
                    id: id.clone(),
                    read,
                });
                judged.push((at_ref.as_str(), revision));
            }
        }
        if candidates.is_empty() {
            return Err(nothing(&places.folder));
        }
        let rules = Rules {
            kinds: &kinds,
            max_age,
            now: outbox::Instant {
                seconds: i64::try_from(now).unwrap_or(i64::MAX),
                nanos: 0,
            },
            at: &at,
            by: by.as_deref(),
        };
        let mut waiting = || read_waiting(&d, &principal, places.waiting.as_deref());
        let decision = outbox::decide(&listing, &candidates, &receipts.items, &mut waiting, &rules);
        // The file taken as it was judged, or decide again.
        let taken = match decision.taken {
            Some(index) => {
                let (at_ref, revision) = &judged[index];
                match read_again(&d, &principal, at_ref, revision) {
                    Some(content) => Some(Taken {
                        id: candidates[index].id.clone(),
                        r#ref: (*at_ref).to_owned(),
                        revision: revision.clone(),
                        content,
                    }),
                    None => continue,
                }
            }
            None => None,
        };
        if let Some(items) = &decision.items {
            let text = outbox::receipts_text(&receipts.members, items);
            before_write();
            let writer = Writer {
                by: request.by,
                run: request.run,
            };
            match replace(
                &d,
                &principal,
                writer,
                &places.receipts,
                receipts.revision.as_deref(),
                &text,
            ) {
                Ok(_) => {}
                Err(data) if again(&data) => {
                    stands = receipts.revision.is_none() && data["reason"] == "exists";
                    continue;
                }
                Err(data) => return Err(Failure::Refused(data)),
            }
        }
        if let Some(taken) = taken {
            return Ok(taken);
        }
        if decision.full {
            return Err(full());
        }
        return Err(nothing(&places.folder));
    }
    Err(kept_changing("take"))
}

/// Settles one receipt: the receipts' Ref and new revision. The core is
/// opened, and `before_write` runs, as in `taking`.
fn settling(
    request: &Settle<'_>,
    open: impl FnOnce() -> Result<Dispatcher, Failure>,
    before_write: &mut dyn FnMut(),
) -> Result<(String, String), Failure> {
    if !outbox::is_id(request.id) {
        return Err(Failure::Usage(format!(
            "{:?} is not an outbox file's id: lowercase letters, digits, and hyphens, at most 64",
            request.id
        )));
    }
    let at = time::utc(clock(request.now)?);
    let by = request.by.and_then(outbox::by);
    let d = open()?;
    let app = target(&d, request.app)?;
    let (principal, places) = outbox_of(&d, &app)?;
    for _ in 0..READS {
        let receipts = receipts(&d, &principal, &places.receipts)?;
        let items = outbox::settle(
            &receipts.items,
            request.id,
            request.status,
            &at,
            request.note,
            by.as_deref(),
        )
        .map_err(|why| unsettled(request.id, &why, &receipts))?;
        let text = outbox::receipts_text(&receipts.members, &items);
        before_write();
        let writer = Writer {
            by: request.by,
            run: request.run,
        };
        match replace(
            &d,
            &principal,
            writer,
            &places.receipts,
            receipts.revision.as_deref(),
            &text,
        ) {
            Ok(revision) => return Ok((places.receipts, revision)),
            Err(data) if again(&data) => {}
            Err(data) => return Err(Failure::Refused(data)),
        }
    }
    Err(kept_changing("settle"))
}

/// Seconds since the epoch: `--now`, or the system's clock.
fn clock(now: Option<&str>) -> Result<u64, Failure> {
    match now {
        Some(text) => time::rfc3339(text)
            .ok_or_else(|| Failure::Usage(format!("--now {text:?} is not an RFC 3339 time"))),
        None => Ok(time::now()),
    }
}

/// Mints the `cli` principal for what the command line names: `read` and
/// `list` of `named`, and `put`'s grant of one file (`spec/capabilities.md`
/// §3).
fn mint(d: &Dispatcher, named: Vec<String>, put: Option<String>) -> Result<Principal, Failure> {
    let grants = CliGrants {
        named,
        put,
        ..CliGrants::default()
    };
    d.mint_cli(&Ctx::background(), &grants)
        .map_err(|error| Failure::InvalidRef(error.to_string()))
}

/// The app's outbox, from its valid manifest as the core reads it, and the
/// principal that reads the app and writes its receipts file.
fn outbox_of(d: &Dispatcher, app: &str) -> Result<(Principal, Places), Failure> {
    let reader = mint(d, vec![app.to_owned()], None)?;
    let inspected =
        call(d, &reader, "artifact.inspect", json!({ "ref": app })).map_err(Failure::Refused)?;
    let normalized = &inspected["manifest"]["normalized"];
    let outbox = &normalized["outbox"];
    let (true, Some(folder), Some(receipts)) = (
        inspected["kind"] == "app",
        outbox["folder"].as_str(),
        outbox["receipts"].as_str(),
    ) else {
        return Err(Failure::Decided {
            data: json!({ "reason": "unsupported" }),
            line: format!(
                "unsupported: {app} is not an app whose valid arti.json names outbox.folder and outbox.receipts"
            ),
            hint: Some(
                "take and settle work an app whose arti.json names its outbox and receipts, such as \"outbox\": { \"folder\": \"outbox\", \"receipts\": \"receipts.json\" }; artidir check on the app's folder says whether its manifest is valid.",
            ),
        });
    };
    let data = join(app, "data");
    let places = Places {
        folder: join(&data, folder),
        receipts: join(&data, receipts),
        waiting: normalized["waiting"]["file"]
            .as_str()
            .map(|file| join(&data, file)),
    };
    let principal = mint(d, vec![app.to_owned()], Some(places.receipts.clone()))?;
    Ok((principal, places))
}

/// `rel` below the folder `base` names.
fn join(base: &str, rel: &str) -> String {
    let base = base.trim_end_matches('/');
    match base.strip_suffix(":.") {
        Some(source) => format!("{source}:{rel}"),
        None => format!("{base}/{rel}"),
    }
}

/// The receipts file as read: its revision and text when it is there, its
/// members in order, each as its text, and its items.
struct Receipts {
    revision: Option<String>,
    text: Option<String>,
    members: Vec<(String, Box<RawValue>)>,
    items: Vec<Receipt>,
}

/// Reads the receipts. A file that is not there holds none; one that is
/// not JSON, or not its shape, stops the verb, which leaves it as it is.
fn receipts(d: &Dispatcher, principal: &Principal, at_ref: &str) -> Result<Receipts, Failure> {
    let read = match call(d, principal, "file.read", json!({ "ref": at_ref })) {
        Ok(read) => read,
        Err(data) if data["reason"] == "not_found" => {
            return Ok(Receipts {
                revision: None,
                text: None,
                members: Vec::new(),
                items: Vec::new(),
            });
        }
        Err(data) => return Err(Failure::Refused(data)),
    };
    const MEND: &str = "The receipts file is not its shape, so take and settle leave it as it is: artidir check on the app's folder says where. Mend it, then run the verb again.";
    let text = text_of(&read).map_err(|offset| Failure::Decided {
        data: json!({ "reason": "invalid_json", "offset": offset }),
        line: format!("invalid_json: {at_ref} is not UTF-8 text (offset {offset})"),
        hint: Some(MEND),
    })?;
    let value: Value = serde_json::from_str(&text).map_err(|error| {
        let offset = offset_of(&text, error.line(), error.column());
        Failure::Decided {
            data: json!({ "reason": "invalid_json", "offset": offset }),
            line: format!("invalid_json: {at_ref} is not JSON (offset {offset})"),
            hint: Some(MEND),
        }
    })?;
    let name = at_ref.rsplit(['/', ':']).next().unwrap_or_default();
    if let Some(failure) = shape_failure(FileShape::Receipts, name, &value) {
        return Err(Failure::Decided {
            line: format!(
                "schema_violation: {at_ref} breaks its shape at {:?} ({})",
                failure.pointer, failure.keyword
            ),
            data: json!({ "reason": "schema_violation", "pointer": failure.pointer, "keyword": failure.keyword }),
            hint: Some(MEND),
        });
    }
    // Its shape holds an object whose items are an array: each is kept as
    // the text it was, for a receipt the verb does not change is not
    // rewritten.
    let members = outbox::members(&text).unwrap_or_default();
    let items = members
        .iter()
        .rev()
        .find(|(key, _)| key == "items")
        .and_then(|(_, items)| serde_json::from_str::<Vec<Box<RawValue>>>(items.get()).ok())
        .unwrap_or_default()
        .iter()
        .map(|item| Receipt::read(item))
        .collect();
    Ok(Receipts {
        revision: read["revision"].as_str().map(str::to_owned),
        text: Some(text),
        members,
        items,
    })
}

/// A read's content as text; the offset of the first byte that is not
/// UTF-8 otherwise.
fn text_of(read: &Value) -> Result<String, usize> {
    let content = read["content"].as_str().unwrap_or_default();
    if read["encoding"] != "base64" {
        return Ok(content.to_owned());
    }
    String::from_utf8(from_base64(content).unwrap_or_default())
        .map_err(|error| error.utf8_error().valid_up_to())
}

/// The byte offset of `line` and `column`, each counted from 1, as
/// `serde_json` reports where a text stops being JSON.
fn offset_of(text: &str, line: usize, column: usize) -> usize {
    let before: usize = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum();
    (before + column.saturating_sub(1)).min(text.len())
}

/// The outbox's files by id, in name order, each with its Ref: the files
/// directly in the folder, as `catalog.list` lists them, whose names are an
/// id and `.json`; and whether the listing saw every entry. No folder means
/// no file.
fn listing(
    d: &Dispatcher,
    principal: &Principal,
    folder: &str,
) -> Result<(Vec<(String, String)>, bool), Failure> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut complete = true;
    let mut cursor: Option<String> = None;
    loop {
        let mut params = json!({ "ref": folder });
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let page = match call(d, principal, "catalog.list", params) {
            Ok(page) => page,
            Err(data) if data["reason"] == "not_found" => return Ok((found, complete)),
            Err(data) => return Err(Failure::Refused(data)),
        };
        if page["truncated"] == true {
            complete = false;
        }
        for entry in page["entries"].as_array().into_iter().flatten() {
            let Some(at_ref) = entry["ref"].as_str().filter(|_| entry["kind"] == "file") else {
                continue;
            };
            let name = at_ref.rsplit(['/', ':']).next().unwrap_or_default();
            if let Some(id) = outbox::id_of(name)
                && !found.iter().any(|(seen, _)| seen == id)
            {
                found.push((id.to_owned(), at_ref.to_owned()));
            }
        }
        cursor = page["cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            return Ok((found, complete));
        }
    }
}

/// Reads one outbox file and judges it by its shape: what the judgment
/// keeps of it, and the revision it judged. None when it is gone.
fn read_asked(d: &Dispatcher, principal: &Principal, at_ref: &str) -> Option<(Read, String)> {
    let read = match call(d, principal, "file.read", json!({ "ref": at_ref })) {
        Ok(read) => read,
        Err(data) if data["reason"] == "not_found" => return None,
        Err(data) if data["reason"] == "too_large" => {
            let why = "It is too large to read.".to_owned();
            return Some((Read::Misshaped(why), String::new()));
        }
        Err(_) => return Some((Read::Unread, String::new())),
    };
    let revision = read["revision"].as_str().unwrap_or_default().to_owned();
    let judged = match text_of(&read) {
        Ok(text) => judge(at_ref, &text),
        Err(_) => Read::Misshaped("It is not JSON.".to_owned()),
    };
    Some((judged, revision))
}

/// The file taken, read again: its text while it is still the revision
/// that was judged; none when it changed, went, or cannot be read now.
fn read_again(
    d: &Dispatcher,
    principal: &Principal,
    at_ref: &str,
    revision: &str,
) -> Option<String> {
    let read = call(d, principal, "file.read", json!({ "ref": at_ref })).ok()?;
    if read["revision"] != revision {
        return None;
    }
    text_of(&read).ok()
}

/// An outbox file's text judged by its shape.
fn judge(at_ref: &str, text: &str) -> Read {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Read::Misshaped("It is not JSON.".to_owned());
    };
    let name = at_ref.rsplit(['/', ':']).next().unwrap_or_default();
    if let Some(failure) = shape_failure(FileShape::Outbox, name, &value) {
        // `format.md` §3.5: an id is its name, an answer's is the one its
        // item and digest give, and a file named as an answer is one.
        let named = value["id"].as_str().is_some() && value["id"].as_str() == outbox_stem(name);
        let why = match (failure.pointer.as_str(), failure.keyword.as_str()) {
            ("/id", "const") if named => {
                "Its id is not the one its item and digest give.".to_owned()
            }
            ("/id", "const") => "Its id is not its name.".to_owned(),
            ("/kind", "const") => "It is named as an answer and is not one.".to_owned(),
            (pointer, keyword) => {
                let place = if pointer.is_empty() {
                    "the file"
                } else {
                    pointer
                };
                format!("It is not an outbox file: {place} fails {keyword}.")
            }
        };
        return Read::Misshaped(why);
    }
    let Some(at) = value["at"].as_str().and_then(outbox::instant) else {
        return Read::Misshaped("Its at is not a time.".to_owned());
    };
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let kind = text("kind");
    let answer = (kind == "answer").then(|| (text("item"), text("digest")));
    Read::Asked { at, kind, answer }
}

/// What waits for the user, from the waiting file the app names. Only a
/// file that is absent, not JSON, or not its shape says nothing waits; one
/// that cannot be read now — refused, not downloaded, not a file — says
/// nothing at all.
fn read_waiting(d: &Dispatcher, principal: &Principal, at_ref: Option<&str>) -> Waiting {
    let Some(at_ref) = at_ref else {
        return Waiting::Nothing;
    };
    let read = match call(d, principal, "file.read", json!({ "ref": at_ref })) {
        Ok(read) => read,
        Err(data) if data["reason"] == "not_found" => return Waiting::Nothing,
        Err(_) => return Waiting::Unknown,
    };
    let Some(value) = text_of(&read)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Waiting::Unreadable;
    };
    let name = at_ref.rsplit(['/', ':']).next().unwrap_or_default();
    if shape_failure(FileShape::Waiting, name, &value).is_some() {
        return Waiting::Unreadable;
    }
    Waiting::Items(
        value["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                let text = |key: &str| item[key].as_str().unwrap_or_default().to_owned();
                (text("id"), text("digest"))
            })
            .collect(),
    )
}

/// Replaces the receipts under `base`, or creates them when there was no
/// file: the new revision, or the core's refusal.
fn replace(
    d: &Dispatcher,
    principal: &Principal,
    writer: Writer<'_>,
    at_ref: &str,
    base: Option<&str>,
    text: &str,
) -> Result<String, Value> {
    let written = match base {
        Some(base) => call_by(
            d,
            principal,
            writer,
            "file.write",
            json!({ "ref": at_ref, "content": text, "baseRevision": base }),
        ),
        None => call_by(
            d,
            principal,
            writer,
            "file.create",
            json!({ "ref": at_ref, "content": text }),
        ),
    }?;
    Ok(written["revision"].as_str().unwrap_or_default().to_owned())
}

/// Whether another writer was first, so the verb reads again.
fn again(data: &Value) -> bool {
    data["reason"] == "conflict" || data["reason"] == "exists"
}

fn nothing(folder: &str) -> Failure {
    Failure::Decided {
        data: json!({ "reason": "not_found", "ref": folder }),
        line: format!("not_found: nothing to take in {folder}"),
        hint: None,
    }
}

fn full() -> Failure {
    Failure::Decided {
        data: json!({ "reason": "too_large", "limit": RECEIPTS_MAX }),
        line: format!(
            "too_large: {RECEIPTS_MAX} outbox files have receipts, and none is taken until the app removes settled ones"
        ),
        hint: Some(
            "The outbox is full: 200 of its files have receipts. Open the app, whose page removes the files whose receipts are settled, then take again.",
        ),
    }
}

/// Other writers replaced the receipts each of the `READS` times the verb
/// read them: nothing is decided, and the verb may run again.
fn kept_changing(verb: &str) -> Failure {
    Failure::Decided {
        data: json!({ "reason": "busy" }),
        line: format!("busy: the receipts changed each of the {READS} times {verb} read them"),
        hint: Some(
            "Other writers kept replacing the receipts file. Run the verb again in a moment.",
        ),
    }
}

/// The receipts could not be created, for something is there, and there is
/// no file to read: a link to nothing, say.
fn not_a_file(receipts: &str) -> Failure {
    Failure::Decided {
        data: json!({ "reason": "exists", "ref": receipts }),
        line: format!("exists: {receipts} is there, but not as a file the verb can read"),
        hint: Some(
            "Something that is not a file the app's data holds, such as a link to nothing, stands where the app's arti.json names its receipts. Remove it, then run the verb again.",
        ),
    }
}

/// Why `settle` set nothing, with the receipts as they are.
fn unsettled(id: &str, why: &Unsettled, receipts: &Receipts) -> Failure {
    let mut data = json!({ "reason": "conflict" });
    if let (Some(revision), Some(text)) = (&receipts.revision, &receipts.text) {
        data["current"] = json!({ "revision": revision, "content": text });
    }
    let line = match why {
        Unsettled::NoReceipt => format!("conflict: {id} has no receipt"),
        Unsettled::Settled(status) => format!("conflict: {id} is {status}, not pending"),
    };
    Failure::Decided {
        data,
        line,
        hint: Some(
            "Only a pending receipt is settled. This id was never taken, or is settled already: a run that was declared stopped is settled unknown, and its work is not to be finished.",
        ),
    }
}

#[cfg(test)]
mod tests {
    //! Another writer between a verb's read and its replace, played by the
    //! hook each verb runs before it writes: the verb reads again, and
    //! past `READS` reads it refuses with `busy`.

    use super::*;
    use artidir_core::rpc::{Config, SourceConfig};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const AT: &str = "2026-12-19T10:00:00Z";

    /// A scratch workspace with `main:apps/desk`, whose manifest names an
    /// outbox; removed when dropped.
    struct Desk(PathBuf);

    impl Desk {
        fn new() -> Desk {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "artidir-take-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("ws/apps/desk/data/outbox")).unwrap();
            std::fs::create_dir_all(dir.join("state")).unwrap();
            std::fs::write(dir.join("ws/apps/desk/app.html"), "<!doctype html><p>d</p>").unwrap();
            std::fs::write(
                dir.join("ws/apps/desk/arti.json"),
                r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" } }"#,
            )
            .unwrap();
            Desk(dir)
        }

        fn ask(&self, id: &str) {
            let file = json!({ "version": 1, "id": id, "at": AT, "kind": "message" });
            std::fs::write(self.outbox(id), file.to_string()).unwrap();
        }

        fn outbox(&self, id: &str) -> PathBuf {
            self.0.join(format!("ws/apps/desk/data/outbox/{id}.json"))
        }

        fn receipts(&self) -> PathBuf {
            self.0.join("ws/apps/desk/data/receipts.json")
        }

        fn statuses(&self) -> Vec<(String, String)> {
            let file: Value =
                serde_json::from_slice(&std::fs::read(self.receipts()).unwrap()).unwrap();
            file["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| (i["id"].to_string(), i["status"].to_string()))
                .collect()
        }

        fn core(&self) -> Result<Dispatcher, Failure> {
            Ok(Dispatcher::new(Config {
                sources: vec![SourceConfig {
                    id: "main".into(),
                    root: self.0.join("ws"),
                }],
                state: Some(self.0.join("state")),
                workspace: None,
            })
            .unwrap())
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn take() -> Take<'static> {
        Take {
            app: "main:apps/desk",
            kinds: &[],
            max_age: None,
            by: Some("worker"),
            run: None,
            now: Some(AT),
        }
    }

    fn reason(failure: Failure) -> Value {
        match failure {
            Failure::Decided { data, .. } | Failure::Refused(data) => data["reason"].clone(),
            _ => Value::Null,
        }
    }

    /// Another taker writes its receipts before this one's create, then
    /// before its replace: each time it reads again, finds the file taken,
    /// and takes the next.
    #[test]
    fn a_taker_second_to_write_reads_again_and_takes_the_next_file() {
        let desk = Desk::new();
        desk.ask("m-1");
        desk.ask("m-2");
        desk.ask("m-3");
        let other = |ids: &[&str]| {
            let items: Vec<Value> = ids
                .iter()
                .map(|id| json!({ "id": id, "status": "pending", "at": AT, "by": "other" }))
                .collect();
            json!({ "version": 1, "items": items }).to_string()
        };
        let mut writes = 0;
        let taken = taking(&take(), || desk.core(), &mut || {
            writes += 1;
            if writes == 1 {
                std::fs::write(desk.receipts(), other(&["m-1"])).unwrap();
            }
        })
        .unwrap_or_else(|f| panic!("{}", reason(f)));
        assert_eq!(
            (taken.id.as_str(), writes),
            ("m-2", 2),
            "after a create refused"
        );
        let taken = taking(&take(), || desk.core(), &mut || {
            writes += 1;
            if writes == 3 {
                std::fs::write(desk.receipts(), other(&["m-2", "m-1", "m-3"])).unwrap();
            }
        });
        assert_eq!(
            taken.err().map(reason),
            Some(json!("not_found")),
            "after a replace refused, every file is taken"
        );
        assert_eq!(writes, 3);
        assert_eq!(desk.statuses().len(), 3);
    }

    /// Receipts that change before each of the verb's writes: `READS`
    /// reads, then `busy`, and nothing of the verb's written.
    #[test]
    fn past_its_reads_a_verb_refuses_with_busy() {
        let desk = Desk::new();
        desk.ask("m-1");
        let pending =
            json!({ "version": 1, "items": [{ "id": "m-1", "status": "pending", "at": AT }] });
        std::fs::write(desk.receipts(), pending.to_string()).unwrap();
        let writes = std::cell::Cell::new(0);
        let churn = |path: &Path| {
            writes.set(writes.get() + 1);
            let text = format!("{pending}{}", " ".repeat(writes.get()));
            std::fs::write(path, text).unwrap();
        };
        let settle = Settle {
            app: "main:apps/desk",
            id: "m-1",
            status: "done",
            note: None,
            by: None,
            run: None,
            now: Some(AT),
        };
        let receipts = desk.receipts();
        let refused = settling(&settle, || desk.core(), &mut || churn(&receipts));
        assert_eq!(refused.err().map(reason), Some(json!("busy")));
        assert_eq!(writes.get(), READS);
        assert!(desk.statuses()[0].1.contains("pending"));
        desk.ask("m-2");
        let refused = taking(&take(), || desk.core(), &mut || churn(&receipts));
        assert_eq!(refused.err().map(reason), Some(json!("busy")));
        assert_eq!(writes.get(), 2 * READS);
        assert_eq!(desk.statuses().len(), 1, "m-2 is not taken");
        // Once it stops, the verb settles.
        let settled = settling(&settle, || desk.core(), &mut || {});
        assert!(settled.is_ok());
    }
}
