//! The rules of an outbox's receipts that `artidir take` and `artidir
//! settle` keep (`spec/cli.md` §2.4, `spec/format.md` §3.5,
//! [decision 48](../../../docs/decisions.md#48-taking-an-outbox)):
//! which outbox file is taken, what is refused or expired on the way, and
//! what the receipts become. Nothing here reads or writes a file: the verbs
//! (`take.rs`) read, decide here, and write once. A receipt the verb does
//! not change keeps the text it was read as, and so does every member of
//! the file and of a receipt it sets that it does not set itself.

use artidir_core::report::{Fate, judged, kept, outbox_stem};
use artidir_core::rpc::parse_rfc3339;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;
use serde_json::value::RawValue;
use std::collections::BTreeSet;
use std::fmt;

/// At most this many receipts, and outbox files with one: the receipts
/// shape's `maxItems`.
pub const RECEIPTS_MAX: usize = 200;
/// A receipt's `note`, at most, in characters.
pub const NOTE_MAX_CHARS: usize = 500;
/// A receipt's `by`, at most, in characters.
pub const BY_MAX_CHARS: usize = 64;

/// Whether `text` is an outbox file's id, `^[a-z0-9][a-z0-9-]{0,63}$`.
pub fn is_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    (1..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Whether `text` is a kind, `^[a-z][a-z0-9-]{0,31}$`.
pub fn is_kind(text: &str) -> bool {
    let bytes = text.as_bytes();
    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// The id an outbox file's name gives: the name without its `.json`, in
/// any spelling that folds to it, as its shape and a write of it read the
/// name; none when that is not an id, since no receipt could name it.
pub fn id_of(name: &str) -> Option<&str> {
    outbox_stem(name).filter(|stem| is_id(stem))
}

/// An instant, to order and age `at`: seconds since the epoch, then
/// nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Instant {
    pub seconds: i64,
    pub nanos: u32,
}

/// The instant an RFC 3339 time with an offset names, its fraction
/// included.
pub fn instant(text: &str) -> Option<Instant> {
    let seconds = parse_rfc3339(text)?;
    let nanos = match text.get(19..).and_then(|rest| rest.strip_prefix('.')) {
        Some(fraction) => {
            let digits: String = fraction
                .chars()
                .take_while(char::is_ascii_digit)
                .take(9)
                .collect();
            format!("{digits:0<9}").parse().ok()?
        }
        None => 0,
    };
    Some(Instant { seconds, nanos })
}

/// An outbox file with no receipt, as the verb read it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub id: String,
    pub read: Read,
}

/// What reading an outbox file gave: no more than the order of the files
/// and an answer's test need, so a take holds one file's text at a time.
#[derive(Debug, Clone)]
pub enum Read {
    /// It could not be read now — not downloaded, or refused: left for a
    /// later take.
    Unread,
    /// It is not its shape, or too large to read: why, for its note.
    Misshaped(String),
    /// It has its shape: when it was asked, its kind, and for an answer
    /// the item it answers and that item's digest.
    Asked {
        at: Instant,
        kind: String,
        answer: Option<(String, String)>,
    },
}

/// What waits for the user, as the verb read the waiting file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waiting {
    /// The app names no waiting file, or no file is there.
    Nothing,
    /// The file is there and is not JSON, or not its shape.
    Unreadable,
    /// The file could not be read now — refused, not downloaded, or not a
    /// file: what it holds cannot be told, so no answer is given or
    /// expired.
    Unknown,
    /// Each item's id and digest.
    Items(Vec<(String, String)>),
}

/// The outbox's files as the verb listed them: their ids, and whether the
/// listing saw every one.
pub struct Listing {
    pub present: BTreeSet<String>,
    /// False when the listing stopped at its bound: a file it did not see
    /// may hold a receipt, so none is dropped.
    pub complete: bool,
}

/// What a take is held to.
pub struct Rules<'a> {
    /// The kinds it takes; every kind when empty.
    pub kinds: &'a BTreeSet<String>,
    /// The oldest a file may be when taken: in seconds, and as given.
    pub max_age: Option<(i64, &'a str)>,
    /// Now, and as the receipts write it.
    pub now: Instant,
    pub at: &'a str,
    /// Who takes, for each receipt's `by`.
    pub by: Option<&'a str>,
}

/// One item of the receipts: its text, as it was read or as the verb wrote
/// it, with the id and status it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub text: String,
    pub id: Option<String>,
    pub status: Option<String>,
}

impl Receipt {
    /// An item as the receipts file holds it.
    pub fn read(raw: &RawValue) -> Receipt {
        let text = raw.get().to_owned();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let field = |key: &str| value[key].as_str().map(str::to_owned);
        Receipt {
            id: field("id"),
            status: field("status"),
            text,
        }
    }
}

/// What a take decided.
#[derive(Debug, Default)]
pub struct Decision {
    /// The receipts' new items, newest first, when anything changed.
    pub items: Option<Vec<Receipt>>,
    /// The candidate it took, by its index.
    pub taken: Option<usize>,
    /// No receipt could be added while a file waited: the outbox is full.
    pub full: bool,
}

/// Decides one take (`spec/cli.md` §2.4). `listing` holds the ids of the
/// outbox's files, `candidates` those without a receipt in name order, and
/// `items` the receipts' items; `waiting` reads the waiting file, at most
/// once, and only for an answer.
///
/// Each candidate that is not its shape is refused. Then, of the kinds
/// the rules name, the oldest by `at` and then by name: one older than the
/// rules' age, and an answer to what no longer waits as it was shown, is
/// expired, an answer whose waiting file cannot be read now is left for a
/// later take, and the first other one is taken, `pending`. A receipt may
/// be dropped when its file is gone, the listing saw every file, and it is
/// not `pending`; no receipt is added while `RECEIPTS_MAX` cannot be. When
/// the items would then be more than `RECEIPTS_MAX`, those that may go are
/// dropped, the oldest first.
pub fn decide(
    listing: &Listing,
    candidates: &[Candidate],
    items: &[Receipt],
    waiting: &mut dyn FnMut() -> Waiting,
    rules: &Rules<'_>,
) -> Decision {
    let mut held = items.iter().filter(|item| !may_go(item, listing)).count();
    let mut new = Vec::new();
    let mut decision = Decision::default();
    let receipt =
        |id: &str, status: &str, note: Option<&str>| receipt(id, status, rules.at, note, rules.by);
    for candidate in candidates {
        if let Read::Misshaped(why) = &candidate.read {
            if held >= RECEIPTS_MAX {
                decision.full = true;
                break;
            }
            new.push(receipt(&candidate.id, "refused", Some(why)));
            held += 1;
        }
    }
    let mut asked: Vec<(Instant, &str, usize)> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| match &candidate.read {
            Read::Asked { at, kind, .. }
                if rules.kinds.is_empty() || rules.kinds.contains(kind) =>
            {
                Some((*at, candidate.id.as_str(), index))
            }
            _ => None,
        })
        .collect();
    asked.sort();
    let mut seen = None;
    for (at, id, index) in asked {
        if held >= RECEIPTS_MAX {
            decision.full = true;
            break;
        }
        let Read::Asked { answer, .. } = &candidates[index].read else {
            continue;
        };
        let expired = match (rules.max_age, answer) {
            (Some((seconds, text)), _)
                if rules.now.seconds.saturating_sub(at.seconds) > seconds =>
            {
                Some(format!("It was older than {text} when taken."))
            }
            (_, Some((item, digest))) => {
                let waits = seen.get_or_insert_with(&mut *waiting);
                match stale(item, digest, waits) {
                    Answer::Waits => None,
                    Answer::Stale(why) => Some(why.to_owned()),
                    Answer::CannotTell => continue,
                }
            }
            (_, None) => None,
        };
        held += 1;
        match expired {
            Some(why) => new.push(receipt(id, "expired", Some(&why))),
            None => {
                new.push(receipt(id, "pending", None));
                decision.taken = Some(index);
                break;
            }
        }
    }
    if !new.is_empty() {
        new.reverse();
        new.extend(items.iter().cloned());
        prune(&mut new, listing);
        decision.items = Some(new);
    }
    decision
}

/// What the waiting file says of an answer.
enum Answer {
    /// What it answers waits as it was shown.
    Waits,
    /// It is not given: why.
    Stale(&'static str),
    /// The waiting file cannot be read now.
    CannotTell,
}

fn stale(item: &str, digest: &str, waiting: &Waiting) -> Answer {
    match waiting {
        Waiting::Nothing => Answer::Stale("Nothing waits for an answer."),
        Waiting::Unreadable => Answer::Stale("The waiting file is not JSON, or not its shape."),
        Waiting::Unknown => Answer::CannotTell,
        Waiting::Items(items) => match items.iter().find(|(id, _)| id == item) {
            None => Answer::Stale("What it answers no longer waits."),
            Some((_, now)) if now != digest => {
                Answer::Stale("What it answers changed after it was shown.")
            }
            Some(_) => Answer::Waits,
        },
    }
}

/// Whether a receipt may be dropped to make room: its outbox file is gone,
/// the listing saw every file, and it is not `pending`, which its worker
/// ends at its next start.
fn may_go(item: &Receipt, listing: &Listing) -> bool {
    listing.complete
        && item.status.as_deref() != Some("pending")
        && item
            .id
            .as_deref()
            .is_none_or(|id| !listing.present.contains(id))
}

/// Drops the receipts that may go, the oldest first, while there are more
/// than `RECEIPTS_MAX`.
fn prune(items: &mut Vec<Receipt>, listing: &Listing) {
    while items.len() > RECEIPTS_MAX {
        match items.iter().rposition(|item| may_go(item, listing)) {
            Some(index) => {
                items.remove(index);
            }
            None => break,
        }
    }
}

/// A JSON string.
fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// A receipt written on one line: its id, status, and when it was set,
/// with its note cleaned and who set it.
fn receipt(id: &str, status: &str, at: &str, note: Option<&str>, by: Option<&str>) -> Receipt {
    let mut fields = vec![
        ("id", quote(id)),
        ("status", quote(status)),
        ("at", quote(at)),
    ];
    if let Some(note) = note.and_then(self::note) {
        fields.push(("note", quote(&note)));
    }
    if let Some(by) = by {
        fields.push(("by", quote(by)));
    }
    Receipt {
        text: object(fields.iter().map(|(key, value)| (*key, value.as_str()))),
        id: Some(id.to_owned()),
        status: Some(status.to_owned()),
    }
}

/// An object on one line from its members, each value as JSON text.
fn object<'a>(members: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let fields: Vec<String> = members
        .map(|(key, value)| format!("{}:{value}", quote(key)))
        .collect();
    format!("{{{}}}", fields.join(","))
}

/// Why `settle` sets nothing (`spec/cli.md` §2.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsettled {
    /// The id has no receipt.
    NoReceipt,
    /// Its receipt is settled already, with this status.
    Settled(String),
}

/// The receipts with the `pending` receipt of `id` set to `status` at
/// `at`, with `note` (cleaned) or none, and `by` when given; it comes
/// first, as the newest. Its other members keep their text, and every
/// other receipt is as it was.
pub fn settle(
    items: &[Receipt],
    id: &str,
    status: &str,
    at: &str,
    note: Option<&str>,
    by: Option<&str>,
) -> Result<Vec<Receipt>, Unsettled> {
    let index = items
        .iter()
        .position(|item| item.id.as_deref() == Some(id))
        .ok_or(Unsettled::NoReceipt)?;
    match items[index].status.as_deref() {
        Some("pending") => {}
        other => return Err(Unsettled::Settled(other.unwrap_or_default().to_owned())),
    }
    let members = members(&items[index].text).ok_or(Unsettled::NoReceipt)?;
    let kept = |key: &str| {
        members
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.get().to_owned())
    };
    const SET: [&str; 5] = ["id", "status", "at", "note", "by"];
    let mut fields = vec![
        ("id", kept("id").unwrap_or_else(|| quote(id))),
        ("status", quote(status)),
        ("at", quote(at)),
    ];
    if let Some(note) = note.and_then(self::note) {
        fields.push(("note", quote(&note)));
    }
    if let Some(by) = by.map(quote).or_else(|| kept("by")) {
        fields.push(("by", by));
    }
    let rest = members
        .iter()
        .filter(|(key, _)| !SET.contains(&key.as_str()))
        .map(|(key, value)| (key.as_str(), value.get()));
    let text = object(
        fields
            .iter()
            .map(|(key, value)| (*key, value.as_str()))
            .chain(rest),
    );
    let mut settled: Vec<Receipt> = items.to_vec();
    settled.remove(index);
    settled.insert(
        0,
        Receipt {
            text,
            id: Some(id.to_owned()),
            status: Some(status.to_owned()),
        },
    );
    Ok(settled)
}

/// A writer's name as a receipt keeps it: without the characters the rule
/// that shows text writes out, trimmed, and cut to `BY_MAX_CHARS`, then
/// cleaned again, so a cut leaves no joiner without what it joins; none
/// when nothing is left.
pub fn by(name: &str) -> Option<String> {
    let clean = cut(kept(name).trim(), BY_MAX_CHARS);
    let clean = kept(&clean);
    let clean = clean.trim_end();
    (!clean.is_empty()).then(|| clean.to_owned())
}

/// A note as a receipt keeps it, cleaned as a writer's name is: a line
/// break or a tab is a space, the other characters the rule writes out are
/// dropped, and it is trimmed, cut to `NOTE_MAX_CHARS`, and cleaned again;
/// none when nothing is left.
pub fn note(text: &str) -> Option<String> {
    let clean: String = judged(&text.replace("\r\n", "\n"))
        .filter_map(|(c, fate)| match (c, fate) {
            (c, Fate::Out) if c.is_whitespace() => Some(' '),
            (_, Fate::Out) => None,
            (c, Fate::Kept) => Some(c),
        })
        .collect();
    let clean = kept(&cut(clean.trim(), NOTE_MAX_CHARS));
    let clean = clean.trim_end();
    (!clean.is_empty()).then(|| clean.to_owned())
}

/// `text`, cut to `max` characters.
pub fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// An object's members in the order its text gives them, each value as
/// its text: none when the text is not an object.
pub fn members(text: &str) -> Option<Vec<(String, Box<RawValue>)>> {
    serde_json::from_str::<Members>(text).ok().map(|m| m.0)
}

struct Members(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder;
        impl<'de> Visitor<'de> for InOrder {
            type Value = Members;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry::<String, Box<RawValue>>()? {
                    members.push(member);
                }
                Ok(Members(members))
            }
        }
        deserializer.deserialize_map(InOrder)
    }
}

/// The receipts file's text: `version` and `items` first, one item a line
/// as each was read or written, then the other members the file held, in
/// their order and as their text, which are its writer's own.
pub fn receipts_text(file: &[(String, Box<RawValue>)], items: &[Receipt]) -> String {
    let version = file
        .iter()
        .rev()
        .find(|(key, _)| key == "version")
        .map_or("1", |(_, value)| value.get());
    let mut text = format!("{{\n  \"version\": {version},\n  \"items\": [");
    for (n, item) in items.iter().enumerate() {
        text.push_str(if n == 0 { "\n    " } else { ",\n    " });
        text.push_str(&item.text);
    }
    text.push_str(if items.is_empty() { "]" } else { "\n  ]" });
    for (key, value) in file {
        if key != "version" && key != "items" {
            text.push_str(&format!(",\n  {}: {}", quote(key), value.get()));
        }
    }
    text.push_str("\n}\n");
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Answers named as `spec/format.md` §3.5 names them: `a-` and the
    // first 32 hexadecimal digits of the SHA-256 of the item, one zero
    // byte, and the digest. `decide` judges no id; the names are real ones.
    /// `run-1` at `d1`.
    const RUN1_D1: &str = "a-4fe0b97154d920a6eb8218f7d75e70b9";
    /// `run-2` at `d1`.
    const RUN2_D1: &str = "a-d995a4832c1704dfe79949b3cb420d5c";
    /// `run-3` at `d3`.
    const RUN3_D3: &str = "a-fee9f1f1b3a6e2427448fc7bab289c6f";

    const AT: &str = "2026-12-19T10:00:00Z";

    fn now() -> Instant {
        instant(AT).unwrap()
    }

    fn asked(id: &str, at: &str, kind: &str) -> Candidate {
        Candidate {
            id: id.to_owned(),
            read: Read::Asked {
                at: instant(at).unwrap(),
                kind: kind.to_owned(),
                answer: None,
            },
        }
    }

    fn answer(id: &str, at: &str, item: &str, digest: &str) -> Candidate {
        let mut c = asked(id, at, "answer");
        if let Read::Asked { answer, .. } = &mut c.read {
            *answer = Some((item.to_owned(), digest.to_owned()));
        }
        c
    }

    fn listing(ids: &[&str]) -> Listing {
        Listing {
            present: ids.iter().map(|id| (*id).to_owned()).collect(),
            complete: true,
        }
    }

    /// A receipt as the receipts file would hold `value`.
    fn r(value: Value) -> Receipt {
        Receipt::read(&RawValue::from_string(value.to_string()).unwrap())
    }

    fn value(item: &Receipt) -> Value {
        serde_json::from_str(&item.text).unwrap()
    }

    fn rules<'a>(kinds: &'a BTreeSet<String>, max_age: Option<(i64, &'a str)>) -> Rules<'a> {
        Rules {
            kinds,
            max_age,
            now: now(),
            at: AT,
            by: Some("worker"),
        }
    }

    fn statuses(items: &[Receipt]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|i| (i.id.clone().unwrap(), i.status.clone().unwrap()))
            .collect()
    }

    fn no_waiting() -> Waiting {
        panic!("only an answer reads the waiting file")
    }

    #[test]
    fn ids_kinds_and_names_read_as_the_shape_says() {
        assert!(is_id("20261219t101500-k3f9") && is_id("0") && is_id(&"a".repeat(64)));
        assert!(!is_id("") && !is_id("-a") && !is_id("A") && !is_id(&"a".repeat(65)));
        assert!(is_kind("message") && is_kind("run-tests") && !is_kind("1st") && !is_kind(""));
        assert_eq!(id_of("m-1.json"), Some("m-1"));
        assert_eq!(id_of("m-1.JSON"), Some("m-1"));
        assert_eq!(id_of("m-1.j\u{17f}on"), Some("m-1"), "as the core folds it");
        assert_eq!(id_of("M-1.json"), None, "no receipt could name it");
        assert_eq!(id_of("m-1.txt"), None);
        assert_eq!(id_of(".json"), None);
        assert!(instant("2026-12-19T10:00:00.5Z") > instant("2026-12-19T10:00:00Z"));
        assert_eq!(
            instant("2026-12-19T13:00:00+03:00"),
            instant("2026-12-19T10:00:00Z")
        );
    }

    #[test]
    fn the_oldest_by_at_and_then_by_name_is_taken_and_every_pending_stays() {
        let kinds = BTreeSet::new();
        let candidates = [
            asked("b", "2026-12-19T09:00:00+03:00", "message"), // 06:00Z
            asked("a", "2026-12-19T07:00:00Z", "message"),
            asked("c", "2026-12-19T06:00:00Z", "message"),
        ];
        let items = vec![r(
            json!({ "id": "x", "status": "pending", "at": "2026-12-19T05:00:00Z" }),
        )];
        let d = decide(
            &listing(&["a", "b", "c", "x"]),
            &candidates,
            &items,
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert_eq!(d.taken, Some(0), "b and c are as old; b is first by name");
        let new = d.items.unwrap();
        assert_eq!(
            statuses(&new),
            [
                ("b".into(), "pending".into()),
                ("x".into(), "pending".into())
            ]
        );
        assert_eq!(
            value(&new[0]),
            json!({ "id": "b", "status": "pending", "at": AT, "by": "worker" })
        );
        assert_eq!(new[1], items[0], "as it was");
        assert!(!d.full);
    }

    #[test]
    fn of_the_kinds_named_only_and_a_file_not_its_shape_is_refused_whatever_its_kind() {
        let kinds: BTreeSet<String> = ["answer".to_owned()].into();
        let candidates = [
            asked("a", "2026-12-19T06:00:00Z", "message"),
            Candidate {
                id: "b".into(),
                read: Read::Misshaped("It is not JSON.".into()),
            },
            Candidate {
                id: "c".into(),
                read: Read::Unread,
            },
        ];
        let d = decide(
            &listing(&["a", "b", "c"]),
            &candidates,
            &[],
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert_eq!(d.taken, None);
        let items = d.items.unwrap();
        assert_eq!(statuses(&items), [("b".into(), "refused".into())]);
        assert_eq!(value(&items[0])["note"], "It is not JSON.");
    }

    #[test]
    fn a_file_too_old_and_an_answer_to_what_changed_expire_before_the_next_is_taken() {
        let kinds = BTreeSet::new();
        let candidates = [
            asked("old", "2026-12-18T09:00:00Z", "message"),
            answer(RUN1_D1, "2026-12-19T09:01:00Z", "run-1", "d1"),
            answer(RUN2_D1, "2026-12-19T09:02:00Z", "run-2", "d1"),
            answer(RUN3_D3, "2026-12-19T09:03:00Z", "run-3", "d3"),
        ];
        let mut reads = 0;
        let mut waiting = || {
            reads += 1;
            Waiting::Items(vec![
                ("run-2".into(), "d2".into()),
                ("run-3".into(), "d3".into()),
            ])
        };
        let d = decide(
            &listing(&["old", RUN1_D1, RUN2_D1, RUN3_D3]),
            &candidates,
            &[],
            &mut waiting,
            &rules(&kinds, Some((3600, "PT1H"))),
        );
        assert_eq!(reads, 1, "the waiting file is read once");
        assert_eq!(d.taken, Some(3));
        let items = d.items.unwrap();
        assert_eq!(
            statuses(&items),
            [
                (RUN3_D3.into(), "pending".into()),
                (RUN2_D1.into(), "expired".into()),
                (RUN1_D1.into(), "expired".into()),
                ("old".into(), "expired".into()),
            ]
        );
        assert_eq!(
            value(&items[3])["note"],
            "It was older than PT1H when taken."
        );
        assert_eq!(value(&items[2])["note"], "What it answers no longer waits.");
        assert_eq!(
            value(&items[1])["note"],
            "What it answers changed after it was shown."
        );
        for (waits, note) in [
            (Waiting::Nothing, "Nothing waits for an answer."),
            (
                Waiting::Unreadable,
                "The waiting file is not JSON, or not its shape.",
            ),
        ] {
            let d = decide(
                &listing(&[RUN1_D1]),
                &[answer(RUN1_D1, AT, "run-1", "d1")],
                &[],
                &mut || waits.clone(),
                &rules(&kinds, None),
            );
            assert_eq!(d.taken, None);
            assert_eq!(value(&d.items.unwrap()[0])["note"], note);
        }
    }

    /// A waiting file that cannot be read now — refused, not downloaded,
    /// not a file — says nothing of an answer: it is neither given nor
    /// expired, and the next file is taken.
    #[test]
    fn an_answer_waits_while_its_waiting_file_cannot_be_read_now() {
        let kinds = BTreeSet::new();
        let candidates = [
            answer(RUN1_D1, "2026-12-19T09:00:00Z", "run-1", "d1"),
            asked("m-1", "2026-12-19T09:30:00Z", "message"),
        ];
        let d = decide(
            &listing(&[RUN1_D1, "m-1"]),
            &candidates,
            &[],
            &mut || Waiting::Unknown,
            &rules(&kinds, None),
        );
        assert_eq!(d.taken, Some(1));
        assert_eq!(
            statuses(&d.items.unwrap()),
            [("m-1".into(), "pending".into())]
        );
        let only: BTreeSet<String> = ["answer".to_owned()].into();
        let d = decide(
            &listing(&[RUN1_D1, "m-1"]),
            &candidates,
            &[],
            &mut || Waiting::Unknown,
            &rules(&only, None),
        );
        assert!(d.taken.is_none() && d.items.is_none() && !d.full);
    }

    #[test]
    fn while_200_outbox_files_have_receipts_none_is_taken() {
        let kinds = BTreeSet::new();
        let mut ids: Vec<String> = (0..RECEIPTS_MAX).map(|n| format!("r{n:03}")).collect();
        let items: Vec<Receipt> = ids
            .iter()
            .map(|id| r(json!({ "id": id, "status": "done", "at": AT })))
            .collect();
        ids.push("new".into());
        let all = Listing {
            present: ids.iter().cloned().collect(),
            complete: true,
        };
        let candidates = [asked("new", AT, "message")];
        let d = decide(
            &all,
            &candidates,
            &items,
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert!(d.full && d.taken.is_none() && d.items.is_none());
        // One file the page removed makes room: its receipt goes, and only
        // it, the oldest of those whose file is gone.
        let mut fewer = all.present.clone();
        fewer.remove("r000");
        let fewer = Listing {
            present: fewer,
            complete: true,
        };
        let d = decide(
            &fewer,
            &candidates,
            &items,
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert_eq!(d.taken, Some(0));
        let kept = d.items.unwrap();
        assert_eq!(kept.len(), RECEIPTS_MAX);
        assert_eq!(kept[0].id.as_deref(), Some("new"));
        assert!(kept.iter().all(|i| i.id.as_deref() != Some("r000")));
        // A listing that stopped at its bound drops nothing: the file of a
        // receipt it did not see may be there.
        let partial = Listing {
            present: fewer.present.clone(),
            complete: false,
        };
        let d = decide(
            &partial,
            &candidates,
            &items,
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert!(d.full && d.taken.is_none() && d.items.is_none());
    }

    /// A `pending` receipt is never dropped, though its file is gone: its
    /// worker ends it at its next start. When no other may go, none is
    /// taken, as at 200.
    #[test]
    fn a_pending_receipt_is_never_dropped_to_make_room() {
        let kinds = BTreeSet::new();
        let mut items: Vec<Receipt> = (0..RECEIPTS_MAX - 1)
            .map(|n| r(json!({ "id": format!("r{n:03}"), "status": "done", "at": AT })))
            .collect();
        items.push(r(json!({ "id": "left", "status": "pending", "at": AT })));
        let mut present: BTreeSet<String> =
            (0..RECEIPTS_MAX - 1).map(|n| format!("r{n:03}")).collect();
        present.insert("new".into());
        let d = decide(
            &Listing {
                present,
                complete: true,
            },
            &[asked("new", AT, "message")],
            &items,
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert!(d.full && d.taken.is_none() && d.items.is_none());
    }

    #[test]
    fn a_receipt_is_dropped_only_when_its_file_is_gone_and_more_than_200_would_remain() {
        let kinds = BTreeSet::new();
        let items: Vec<Receipt> = (0..RECEIPTS_MAX)
            .map(|n| r(json!({ "id": format!("r{n:03}"), "status": "done", "at": AT })))
            .collect();
        // Every file is gone but the new one: one receipt goes, the oldest.
        let d = decide(
            &listing(&["new"]),
            &[asked("new", AT, "message")],
            &items,
            &mut no_waiting,
            &rules(&kinds, None),
        );
        let kept = d.items.unwrap();
        assert_eq!(kept.len(), RECEIPTS_MAX);
        assert_eq!(
            kept.last().unwrap().id.as_deref(),
            Some("r198"),
            "r199, the last, went"
        );
        // Fewer than 200: none goes.
        let d = decide(
            &listing(&["new"]),
            &[asked("new", AT, "message")],
            &[r(json!({ "id": "gone", "status": "done", "at": AT }))],
            &mut no_waiting,
            &rules(&kinds, None),
        );
        assert_eq!(d.items.unwrap().len(), 2);
    }

    #[test]
    fn only_a_pending_receipt_is_settled_and_it_comes_first() {
        let items = vec![
            r(json!({ "id": "a", "status": "done", "at": AT })),
            r(
                json!({ "id": "b", "status": "pending", "at": AT, "note": "old", "by": "taker", "mine": 1 }),
            ),
        ];
        let long = "x".repeat(600);
        let settled = settle(
            &items,
            "b",
            "failed",
            "2026-12-19T11:00:00Z",
            Some(&long),
            None,
        )
        .unwrap();
        let first = value(&settled[0]);
        assert_eq!(first["id"], "b");
        assert_eq!(first["status"], "failed");
        assert_eq!(first["at"], "2026-12-19T11:00:00Z");
        assert_eq!(first["note"].as_str().unwrap().chars().count(), 500);
        assert_eq!((&first["by"], &first["mine"]), (&json!("taker"), &json!(1)));
        assert_eq!(settled[1], items[0], "as it was");
        let quiet = settle(&items, "b", "done", AT, None, Some("worker")).unwrap();
        assert!(
            value(&quiet[0]).get("note").is_none(),
            "a note belongs to its status"
        );
        assert_eq!(value(&quiet[0])["by"], "worker");
        assert_eq!(
            settle(&items, "a", "done", AT, None, None),
            Err(Unsettled::Settled("done".into()))
        );
        assert_eq!(
            settle(&items, "c", "done", AT, None, None),
            Err(Unsettled::NoReceipt)
        );
    }

    /// What the verbs do not set keeps its text: a number past what a
    /// double holds, and the order of members, in the receipt settled, in
    /// every other receipt, and in the file.
    #[test]
    fn what_the_verbs_do_not_set_keeps_its_text() {
        let file = r#"{"mine": 1234567890123456789012345, "version": 1, "items": [
            {"id":"a","status":"pending","at":"2026-12-19T09:00:00Z","z":1.50,"big":1234567890123456789012345,"b":{"y":1,"x":2}},
            { "status": "done", "id": "b", "at": "2026-12-19T09:00:00Z", "n": 1e400 }
          ], "after": [3, 2, 1]}"#;
        let members = members(file).unwrap();
        let raw: Vec<Box<RawValue>> = serde_json::from_str(
            members
                .iter()
                .find(|(key, _)| key == "items")
                .unwrap()
                .1
                .get(),
        )
        .unwrap();
        let items: Vec<Receipt> = raw.iter().map(|item| Receipt::read(item)).collect();
        let settled = settle(&items, "a", "done", AT, Some("ok"), None).unwrap();
        assert_eq!(
            settled[0].text,
            r#"{"id":"a","status":"done","at":"2026-12-19T10:00:00Z","note":"ok","z":1.50,"big":1234567890123456789012345,"b":{"y":1,"x":2}}"#
        );
        assert_eq!(
            settled[1].text,
            r#"{ "status": "done", "id": "b", "at": "2026-12-19T09:00:00Z", "n": 1e400 }"#
        );
        assert_eq!(
            receipts_text(&members, &settled),
            format!(
                "{{\n  \"version\": 1,\n  \"items\": [\n    {},\n    {}\n  ],\n  \"mine\": 1234567890123456789012345,\n  \"after\": [3, 2, 1]\n}}\n",
                settled[0].text, settled[1].text
            )
        );
        assert_eq!(
            receipts_text(&[], &[]),
            "{\n  \"version\": 1,\n  \"items\": []\n}\n"
        );
    }

    #[test]
    fn a_writers_name_and_a_note_are_kept_as_the_shape_allows_and_shown_safely() {
        assert_eq!(by("  desk\u{202e}-agent\n "), Some("desk-agent".into()));
        assert_eq!(by("\u{200b}"), None);
        assert_eq!(by(&"é".repeat(70)).unwrap().chars().count(), 64);
        assert_eq!(
            note("12 passed\r\n3 skipped\u{202e}\u{1b}[31m\tok\u{2028}end "),
            Some("12 passed 3 skipped[31m ok end".into())
        );
        assert_eq!(note(" \n\u{200b} "), None);
        assert_eq!(note(&"é".repeat(600)).unwrap().chars().count(), 500);
        // A cut between a joiner and what it joins drops the joiner too.
        let family = "\u{1f468}\u{200d}\u{1f469}";
        let pad = "a".repeat(BY_MAX_CHARS - 2);
        assert_eq!(
            by(&format!("{pad}{family}")),
            Some(format!("{pad}\u{1f468}"))
        );
        let pad = "a".repeat(NOTE_MAX_CHARS - 2);
        assert_eq!(
            note(&format!("{pad}{family}")),
            Some(format!("{pad}\u{1f468}"))
        );
        let settled = settle(
            &[r(json!({ "id": "a", "status": "pending", "at": AT }))],
            "a",
            "done",
            AT,
            Some("line one\nline two"),
            None,
        )
        .unwrap();
        assert_eq!(value(&settled[0])["note"], "line one line two");
    }
}
