//! `inbox.send` (`spec/api.md` §3,
//! [decision 52](../../../../docs/decisions.md#52-sending-between-apps)):
//! one text file, word for word, in the folder an app's manifest names for
//! what it takes (`spec/format.md` §3.8), and what `catalog.apps` says of
//! that folder. It grants nothing: the file is created as `file.create`
//! creates it, through the entry walk and with the watch's echo, kept to
//! the app's `data/`, and only by a caller that may write that `data/`.

use super::waiting::{App, open_app, refusal};
use super::{Result, create_within, data_folder_of, entry_unknown};
use crate::catalog::{Item, Named};
use crate::fsroot::{FsError, Root};
use crate::limits::{DATA_FILES, INBOX_SEND, INBOX_SEND_MAX_BYTES};
use crate::manifest::{INBOX_DESC_MAX_CHARS, Inbox, State};
use crate::policy::{self, Op};
use crate::refs::Ref;
use crate::rpc::api::{EntryInbox, ErrorReason, InboxSendParams, InboxSendResult};
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use crate::schema::Memo;
use crate::tile::one_line;
use artidir_base::time;
use serde_json::value::RawValue;
use std::sync::Arc;

/// `inbox.send`: the text in a new file of the app's inbox, named by the
/// time in UTC and the first free suffix, refused in the order
/// `spec/api.md` §3 gives.
pub(super) fn inbox_send(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: InboxSendParams = call.params()?;
    let app = call.parse_ref(&params.to)?;
    let (root, manifest, opened) = open_app(call, &app)?;
    let not_found = || RpcError::not_found(&app);
    let inbox = manifest
        .inbox
        .as_ref()
        .filter(|_| manifest.state == State::Valid)
        .ok_or_else(not_found)?;
    let (Some(folder), Some(data)) = (opened.data_ref(&inbox.folder), opened.data.clone()) else {
        return Err(not_found());
    };
    let size = u64::try_from(params.text.len()).unwrap_or(u64::MAX);
    if size > INBOX_SEND_MAX_BYTES {
        return Err(RpcError::too_large(INBOX_SEND, size));
    }
    if !holds_text(&params.text) {
        return Err(RpcError::invalid_params(
            "/text",
            "not text a file taken holds",
        ));
    }
    let stamp = stamp(call);
    let named = |n: u64| folder.join(&name(&stamp, n, inbox)).ok();
    let first = named(1).ok_or_else(not_found)?;
    if let Some(refused) = refused(call, root, &opened, &folder, &first, &mut Memo::default())? {
        return Err(refused);
    }
    // The first name nothing holds. A name something holds is skipped by
    // one lookup; one taken between the lookup and the create, or one the
    // lookup could not tell, by the create's own `exists`. Any other
    // answer is the create's to give, so what the disk refuses is refused
    // as `file.create` refuses it. No more names than `data/` may hold
    // files are tried.
    for n in 1..=DATA_FILES.value.saturating_add(1) {
        let file = named(n).ok_or_else(not_found)?;
        match root.stat(call.ctx, file.rel()) {
            Ok(_) => continue,
            Err(FsError::Stopped(stop)) => return Err(RpcError::stopped(stop)),
            Err(_) => {}
        }
        let made = create_within(
            call,
            &file,
            params.text.as_bytes(),
            |root| data_folder_of(call, root, &file, Op::Create),
            &data,
        );
        match made {
            Ok(revision) => {
                return reply(&InboxSendResult {
                    r#ref: file.to_string(),
                    revision: revision.to_string(),
                });
            }
            Err(error) if error.reason == ErrorReason::Exists => {}
            Err(error) => return Err(error),
        }
    }
    Err(RpcError::too_large(
        DATA_FILES,
        DATA_FILES.value.saturating_add(1),
    ))
}

/// What `catalog.apps` gives of the inbox of the app `item`: the folder's
/// Ref as listed, what it takes on one line, and whether this caller may
/// send there now, judged as `inbox.send` judges before it writes. None
/// when the app names no inbox, the caller may not read the app, whose
/// manifest says it, or no Ref names the folder.
pub(super) fn entry_inbox(
    call: &Call<'_>,
    root: &Arc<Root>,
    item: &Item,
) -> Result<Option<EntryInbox>> {
    let Some(inbox) = item.manifest.as_ref().and_then(|m| m.inbox.as_ref()) else {
        return Ok(None);
    };
    let may_read = |target: &Ref| policy::check(call.capability, Op::Read, target).is_ok();
    if !may_read(&item.target) || !may_read(&item.resolved) {
        return Ok(None);
    }
    let app = App::new(call, root, item.target.clone(), &item.resolved)?;
    let Some(folder) = app.data_ref(&inbox.folder) else {
        return Ok(None);
    };
    let may_send = match folder.join(&name("00000000-000000", 1, inbox)) {
        Ok(probe) => refused(call, root, &app, &folder, &probe, &mut Memo::default())?.is_none(),
        Err(_) => false,
    };
    Ok(Some(EntryInbox {
        desc: inbox
            .desc
            .as_deref()
            .and_then(|desc| one_line(desc, INBOX_DESC_MAX_CHARS)),
        may_send,
        r#ref: folder.to_string(),
    }))
}

/// Why a file the caller would send to `target`, in the inbox `folder` of
/// `app`, would be refused before it is made: a caller that may not write
/// the app's `data/` as a whole, such as a device that may make documents
/// but was not given the app; what [`refusal`] says of a create there; or
/// the entry walk a grant judged at the write asks
/// (`spec/capabilities.md` §1). None when nothing refuses it so far; what
/// only the create can tell is left to it.
fn refused(
    call: &Call<'_>,
    root: &Arc<Root>,
    app: &App,
    folder: &Ref,
    target: &Ref,
    memo: &mut Memo,
) -> Result<Option<RpcError>> {
    let writes = app
        .data
        .as_ref()
        .is_some_and(|data| policy::check(call.capability, Op::Write, data).is_ok());
    if !writes {
        return Ok(Some(call.refused(target, Op::Create)));
    }
    if let Some(refused) = refusal(call, root, app, folder, target, memo)? {
        return Ok(Some(refused));
    }
    let walks = policy::walks(call.capability, Op::Create, target, false);
    match crate::catalog::walks_find(call.ctx, root, target, &walks) {
        Ok(Named::No) => Ok(None),
        Ok(Named::Entry | Named::Code) => Ok(Some(call.refused(target, Op::Create))),
        Ok(Named::Unknown) => Ok(Some(entry_unknown(call, target, Op::Create))),
        Err(stop) => Err(RpcError::stopped(stop)),
    }
}

/// Whether `text` is text a file an inbox takes holds (`spec/api.md` §3):
/// at least one character, no control character but tab, line feed, and
/// carriage return, and nothing that hides from the user what it says.
fn holds_text(text: &str) -> bool {
    !text.is_empty()
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        && !hides(text)
}

/// The flags a tag sequence may draw: those Unicode recommends
/// (`RGI_Emoji_Tag_Sequence`, Emoji 18.0), England, Scotland, and Wales,
/// as the letters their tags spell. Any other draws a plain black flag
/// and hides its tags.
const FLAG_TAGS: [&str; 3] = ["gbeng", "gbsct", "gbwls"];

/// Whether `text` holds what the backstop refuses as showing the user
/// other than what an agent reads (`spec/api.md` §3): an override that
/// reverses what follows it, a tag character outside the flags of
/// [`FLAG_TAGS`], two variation selectors in a row, or a carriage return
/// before anything but a line feed. It is the backstop's list, not every
/// way text hides: the joiners, the marks of direction, the isolates, and
/// the embeddings that real text needs stay, and they can still carry or
/// reorder what is shown, which the window's rule makes visible.
fn hides(text: &str) -> bool {
    let tag = |c: char| ('\u{E0000}'..='\u{E007F}').contains(&c);
    let selector = |c: char| matches!(c, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}');
    let longest = FLAG_TAGS.iter().map(|t| t.len()).max().unwrap_or(0);
    let mut chars = text.chars().peekable();
    let mut before = None;
    while let Some(c) = chars.next() {
        match c {
            '\u{202D}' | '\u{202E}' => return true,
            '\r' if chars.peek() != Some(&'\n') => return true,
            // The black flag, then the tags of a flag it may draw, ended by
            // the cancel tag.
            '\u{1F3F4}' if chars.peek().is_some_and(|&next| tag(next)) => {
                let mut spelled = String::new();
                loop {
                    match chars.next() {
                        Some('\u{E007F}') => break,
                        Some(t @ '\u{E0020}'..='\u{E007E}') if spelled.len() < longest => {
                            spelled.extend(char::from_u32(u32::from(t) - 0xE0000));
                        }
                        _ => return true,
                    }
                }
                if !FLAG_TAGS.contains(&spelled.as_str()) {
                    return true;
                }
            }
            c if tag(c) => return true,
            c if selector(c) && before.is_some_and(selector) => return true,
            _ => {}
        }
        before = Some(c);
    }
    false
}

/// The time of the call in UTC, as a file taken is named:
/// `YYYYMMDD-HHMMSS`.
fn stamp(call: &Call<'_>) -> String {
    let digits: String = time::rfc3339(time::unix(call.dispatcher.now()))
        .chars()
        .filter(char::is_ascii_digit)
        .collect();
    let (day, clock) = digits.split_at(digits.len().saturating_sub(6));
    format!("{day}-{clock}")
}

/// The `n`th name for a file taken at `stamp`: the stamp alone, then with
/// `-2`, `-3`, …, and the inbox's extension.
fn name(stamp: &str, n: u64, inbox: &Inbox) -> String {
    if n == 1 {
        format!("{stamp}.{}", inbox.ext)
    } else {
        format!("{stamp}-{n}.{}", inbox.ext)
    }
}
