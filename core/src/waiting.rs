//! `core/waiting`: what an app's agents wait for from the user, as the
//! core gathers it and answers it
//! ([decision 47](../../docs/decisions.md#47-what-waits),
//! `spec/format.md` §3.5, `spec/api.md` §3): the id of an answer, the
//! items of a waiting file, the statuses its receipts hold, the file an
//! answer is, the text a window shows, and the rule by which an app says
//! that only a window answers it.
//!
//! Everything a waiting file and its receipts hold is untrusted text. The
//! keys a window sends back — an item's `id` and `digest`, an option's
//! `id` — are kept exactly as the file holds them, so the id of an answer
//! comes out the same in every host; what a window shows is cleaned as a
//! tile's line is ([`one_line`], [`text`]).

use crate::catalog;
use crate::ctx::Ctx;
use crate::fsroot::{FsError, Root};
use crate::manifest::State;
use crate::refs::Rel;
use crate::report::{Fate, judged};
use crate::scope::fold;
use crate::shape::Shape;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;

/// The format's own outbox kind: an answer to an item of the waiting file.
pub(crate) const ANSWER: &str = "answer";

/// The longest title, and the longest text of an option, in characters
/// (`schemas/waiting.v1.schema.json`).
const TITLE_MAX_CHARS: usize = 200;

/// The id of the answer to the item `item` at `digest` (`spec/format.md` §3.5): `a-`,
/// then the first 32 hexadecimal digits of the SHA-256 of the UTF-8 of
/// `item`, one zero byte, and the UTF-8 of `digest`. 34 characters of the
/// outbox id's grammar, so a second answer to the same item at the same
/// digest names the same file.
pub(crate) fn answer_id(item: &str, digest: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(item.as_bytes());
    hash.update([0u8]);
    hash.update(digest.as_bytes());
    let sum = hash.finalize();
    let mut id = String::with_capacity(34);
    id.push_str("a-");
    for byte in sum.iter().take(16) {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// Whether `id` has an answer's form: `a-`, then 32 lowercase hexadecimal
/// digits (`spec/format.md` §3.5). An outbox file so named is an answer,
/// and an answer is so named.
pub(crate) fn is_answer_id(id: &str) -> bool {
    id.strip_prefix("a-").is_some_and(|hex| {
        hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether `name`, a file's name, is an answer's: [`is_answer_id`] and
/// `.json`, in any spelling a filesystem may treat as the same, since the
/// rule it serves only narrows.
pub(crate) fn is_answer_name(name: &str) -> bool {
    fold(name).strip_suffix(".json").is_some_and(is_answer_id)
}

/// What answer an item takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Yes or no.
    Allow,
    /// One of its options, or several with `multi`.
    Choose,
    /// Text.
    Text,
    /// It is settled elsewhere, and is only shown.
    See,
}

/// One option of an item of kind `choose`, as the file holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) id: String,
    pub(crate) text: String,
}

/// One item of a waiting file, as the file holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// Whether it can be read: none of its options has an empty text, and
    /// no two share an id (`spec/format.md` §3.5). One that cannot is
    /// shown without its options and takes no answer.
    pub(crate) readable: bool,
    pub(crate) id: String,
    pub(crate) digest: String,
    pub(crate) since: String,
    pub(crate) title: String,
    pub(crate) kind: Kind,
    pub(crate) detail: Option<String>,
    pub(crate) options: Option<Vec<Choice>>,
    pub(crate) multi: Option<bool>,
}

/// The items of `value`, a waiting file that has its shape as a reader
/// judges it, in the file's order. An item that is not one is passed
/// over, which the shape rules out.
pub(crate) fn items(value: &Value) -> Vec<Item> {
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    items.iter().filter_map(item).collect()
}

fn item(value: &Value) -> Option<Item> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let kind = match value.get("kind").and_then(Value::as_str)? {
        "allow" => Kind::Allow,
        "choose" => Kind::Choose,
        "text" => Kind::Text,
        "see" => Kind::See,
        _ => return None,
    };
    let options = match value.get("options") {
        None => None,
        Some(options) => Some(
            options
                .as_array()?
                .iter()
                .map(|option| {
                    Some(Choice {
                        id: option.get("id")?.as_str()?.to_owned(),
                        text: option.get("text")?.as_str()?.to_owned(),
                    })
                })
                .collect::<Option<Vec<Choice>>>()?,
        ),
    };
    let readable = options.as_deref().is_none_or(|options| {
        options.iter().enumerate().all(|(i, option)| {
            !option.text.is_empty() && !options[..i].iter().any(|o| o.id == option.id)
        })
    });
    Some(Item {
        readable,
        id: text("id")?,
        digest: text("digest")?,
        since: text("since")?,
        title: text("title")?,
        kind,
        detail: text("detail"),
        options,
        multi: value.get("multi").and_then(Value::as_bool),
    })
}

/// What became of an outbox file (`spec/format.md` §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Pending,
    Done,
    Failed,
    Refused,
    Expired,
    Unknown,
}

impl Status {
    /// Any status but `pending`.
    pub(crate) fn settled(self) -> bool {
        self != Status::Pending
    }
}

/// Each id the receipts file `value` holds, with its status when it is one
/// of the format's, the newest — the first — when one is held twice. Read
/// as each item allows: any id held counts, whatever its status says, so a
/// receipts file that breaks its shape still says which ids were taken; an
/// item whose `id` is not a string is passed over.
pub(crate) fn statuses(value: &Value) -> HashMap<String, Option<Status>> {
    let mut held = HashMap::new();
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return held;
    };
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let status = match item.get("status").and_then(Value::as_str) {
            Some("pending") => Some(Status::Pending),
            Some("done") => Some(Status::Done),
            Some("failed") => Some(Status::Failed),
            Some("refused") => Some(Status::Refused),
            Some("expired") => Some(Status::Expired),
            Some("unknown") => Some(Status::Unknown),
            _ => None,
        };
        held.entry(id.to_owned()).or_insert(status);
    }
    held
}

/// The value an answer holds: one of `allow`, `choice`, or `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Given {
    Allow(bool),
    Choice(Vec<String>),
    Text(String),
}

/// Whether `given` is what `item` takes; otherwise the pointer, into the
/// params of `waiting.answer`, of what is not: `allow` for an item of kind
/// `allow`, `choice` of the ids of its options — each once, one unless it
/// is `multi` — for one of kind `choose`, `text` for one of kind `text`,
/// and nothing for one of kind `see`.
pub(crate) fn fits(item: &Item, given: &Given) -> Result<(), &'static str> {
    match (item.kind, given) {
        (Kind::Allow, Given::Allow(_)) | (Kind::Text, Given::Text(_)) => Ok(()),
        (Kind::Choose, Given::Choice(chosen)) => {
            let known = |id: &String| item.options.iter().flatten().any(|option| &option.id == id);
            let once = chosen
                .iter()
                .enumerate()
                .all(|(i, id)| !chosen[..i].contains(id));
            let many = item.multi == Some(true) || chosen.len() == 1;
            if chosen.iter().all(known) && once && many && !chosen.is_empty() {
                Ok(())
            } else {
                Err("/choice")
            }
        }
        (Kind::See, _) => Err("/item"),
        (_, Given::Allow(_)) => Err("/allow"),
        (_, Given::Choice(_)) => Err("/choice"),
        (_, Given::Text(_)) => Err("/text"),
    }
}

/// The bytes of the outbox file that answers `item` at `digest` with
/// `given`, asked at `at` (RFC 3339 with an offset): the format's
/// envelope, its id by [`answer_id`], as indented JSON with a final line
/// break.
pub(crate) fn answer_file(item: &str, digest: &str, at: &str, given: &Given) -> Vec<u8> {
    #[derive(Serialize)]
    struct Answer<'a> {
        version: u32,
        id: &'a str,
        at: &'a str,
        kind: &'a str,
        item: &'a str,
        digest: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        allow: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        choice: Option<&'a [String]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        text: Option<&'a str>,
    }
    let id = answer_id(item, digest);
    let answer = Answer {
        version: 1,
        id: &id,
        at,
        kind: ANSWER,
        item,
        digest,
        allow: match given {
            Given::Allow(allow) => Some(*allow),
            _ => None,
        },
        choice: match given {
            Given::Choice(chosen) => Some(chosen),
            _ => None,
        },
        text: match given {
            Given::Text(text) => Some(text),
            _ => None,
        },
    };
    let mut bytes = serde_json::to_vec_pretty(&answer).unwrap_or_default();
    bytes.push(b'\n');
    bytes
}

/// Whether `value` is an outbox file of kind `answer`.
pub(crate) fn is_answer(value: &Value) -> bool {
    value.get("kind").and_then(Value::as_str) == Some(ANSWER)
}

/// Whether an app whose `data/` holds the file at `rel`, by a manifest
/// that is valid, says that only a window answers it, and the file is in
/// its outbox (`spec/format.md` §3.5). Found as a write's shape is, in any
/// spelling a filesystem may treat as the same, since the rule only
/// narrows.
pub(crate) fn window_only(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<bool, FsError> {
    let owners = catalog::data_owners(ctx, root, rel)?;
    Ok(owners.iter().any(|owner| {
        let manifest = owner.folder.manifest();
        manifest.state == State::Valid
            && manifest.waiting.as_ref().is_some_and(|w| w.window)
            && manifest.shape_for(owner.below.as_str()) == Some(Shape::Outbox)
    }))
}

/// An item's title or an option's text as a window shows it: one line
/// that moves and hides nothing ([`crate::tile::one_line`]), at most the
/// 200 characters its shape allows. Empty when nothing is left.
pub(crate) fn one_line(text: &str) -> String {
    crate::tile::one_line(text, TITLE_MAX_CHARS).unwrap_or_default()
}

/// An item's `detail` as a window shows it: its lines kept, each line
/// break (CR LF, CR, LF, U+0085, U+2028, U+2029) one `\n`, every other
/// control character a space, the other characters the rule that shows
/// text writes out dropped, and the ends trimmed. None when nothing is
/// left.
pub(crate) fn text(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = judged(text).peekable();
    while let Some((c, fate)) = chars.next() {
        match c {
            '\r' => {
                if chars.peek().map(|&(next, _)| next) == Some('\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\n' | '\u{85}' | '\u{2028}' | '\u{2029}' => out.push('\n'),
            c if c.is_control() => out.push(' '),
            _ if fate == Fate::Out => {}
            c => out.push(c),
        }
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests;
