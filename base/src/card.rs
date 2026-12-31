//! An agent's card (`spec/format.md` §3.1): the `agent` member of a
//! folder's `arti.json`, read as the core's manifest reads it and as
//! `artidir-run` reads the card of an agent it enables. Untrusted text
//! that describes an agent and grants nothing: its `fills` reach nothing.
//!
//! Each problem found names where, as a JSON Pointer from the manifest's
//! root, in the order the card's members are written; the manifest makes
//! each its issue.

use crate::duration::minutes;
use crate::jsontext::{Members, pointer_to};
use crate::refs::Ref;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

/// The most Refs a card fills.
pub const FILLS_MAX: usize = 32;
/// The most names a card's `uses` holds.
pub const USES_MAX: usize = 32;
/// The longest name in `uses`, in characters.
pub const USE_MAX_CHARS: usize = 64;
/// The longest `runner`, in characters.
pub const RUNNER_MAX_CHARS: usize = 200;

/// Where an agent runs (`spec/format.md` §3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    ThisMac,
    Cloud,
    Provider,
}

impl Place {
    pub fn parse(text: &str) -> Option<Place> {
        match text {
            "this-mac" => Some(Place::ThisMac),
            "cloud" => Some(Place::Cloud),
            "provider" => Some(Place::Provider),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Place::ThisMac => "this-mac",
            Place::Cloud => "cloud",
            Place::Provider => "provider",
        }
    }
}

/// The longest an agent lets pass between its writes: `expect` as written,
/// and in minutes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expect {
    pub text: String,
    pub minutes: u32,
}

/// One Ref an agent's card fills (`spec/format.md` §3.1): written as the
/// Ref alone, or as `{ "ref", "expect" }` when that Ref keeps a rhythm of
/// its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    pub target: Ref,
    /// Its own expectation, over the card's.
    pub expect: Option<Expect>,
}

impl Fill {
    /// The expectation that holds it: its own, or the card's.
    pub fn expect<'a>(&'a self, card: &'a Agent) -> Option<&'a Expect> {
        self.expect.as_ref().or(card.expect.as_ref())
    }
}

/// An agent's card (`spec/format.md` §3.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// The Refs it writes, as written.
    pub fills: Vec<Fill>,
    /// None when it works on request.
    pub expect: Option<Expect>,
    pub place: Option<Place>,
    pub runner: Option<String>,
    pub uses: Vec<String>,
}

impl Agent {
    /// The card as `manifest.normalized` gives it, `uses` defaulting to
    /// `[]` (`spec/api.md` §3).
    pub fn normalized(&self) -> Map<String, Value> {
        let mut out = Map::new();
        let fills = self.fills.iter().map(|fill| match &fill.expect {
            None => Value::from(fill.target.to_string()),
            Some(expect) => {
                let mut own = Map::new();
                own.insert("ref".to_owned(), Value::from(fill.target.to_string()));
                own.insert("expect".to_owned(), Value::from(expect.text.clone()));
                Value::Object(own)
            }
        });
        out.insert("fills".to_owned(), Value::Array(fills.collect()));
        if let Some(expect) = &self.expect {
            out.insert("expect".to_owned(), Value::from(expect.text.clone()));
        }
        if let Some(place) = self.place {
            out.insert("where".to_owned(), Value::from(place.as_str()));
        }
        if let Some(runner) = &self.runner {
            out.insert("runner".to_owned(), Value::from(runner.clone()));
        }
        out.insert("uses".to_owned(), Value::from(self.uses.clone()));
        out
    }
}

/// What is wrong with a card, and where: a JSON Pointer from the
/// manifest's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Not JSON as a manifest is read: a member named twice
    /// (`json_invalid`).
    Json(String),
    /// A member that is not what it must be (`field_invalid`).
    Field(String),
    /// A fill that is not a Ref, or names a source's root
    /// (`path_invalid`).
    Path(String),
}

/// Reads the card `raw`, the value of a manifest's `agent` member: the
/// card when its `fills` are valid, and each problem found, in order.
/// Unknown members are ignored; a member named twice is a problem, as at
/// the manifest's top.
pub fn parse(raw: &RawValue) -> (Option<Agent>, Vec<Problem>) {
    let mut problems = Vec::new();
    let at = pointer_to(&["agent"]);
    let members = match serde_json::from_str::<Members>(raw.get()) {
        Ok(Members(Some(members))) => members,
        Ok(Members(None)) => return (None, vec![Problem::Field(at)]),
        Err(_) => return (None, vec![Problem::Json(at)]),
    };
    let mut card = Agent {
        fills: Vec::new(),
        expect: None,
        place: None,
        runner: None,
        uses: Vec::new(),
    };
    let mut fills_read = None;
    for (key, raw) in &members {
        let at = pointer_to(&["agent", key]);
        let Ok(value) = serde_json::from_str::<Value>(raw.get()) else {
            problems.push(Problem::Json(at));
            continue;
        };
        match key.as_str() {
            "fills" => fills_read = fills(&value, at, &mut problems),
            "expect" => match expect(&value) {
                Some(expect) => card.expect = Some(expect),
                None => problems.push(Problem::Field(at)),
            },
            "where" => match value.as_str().and_then(Place::parse) {
                Some(place) => card.place = Some(place),
                None => problems.push(Problem::Field(at)),
            },
            "runner" => match value.as_str() {
                Some(text) if text.chars().count() <= RUNNER_MAX_CHARS => {
                    card.runner = Some(text.to_owned());
                }
                _ => problems.push(Problem::Field(at)),
            },
            "uses" => match strings(&value, USES_MAX, USE_MAX_CHARS) {
                Some(uses) => card.uses = uses,
                None => problems.push(Problem::Field(at)),
            },
            _ => {}
        }
    }
    match fills_read {
        Some(fills) => {
            card.fills = fills;
            (Some(card), problems)
        }
        None if !members.iter().any(|(key, _)| key == "fills") => {
            problems.push(Problem::Field(pointer_to(&["agent"])));
            (None, problems)
        }
        None => (None, problems),
    }
}

/// `fills`: one to 32 Refs, none of them a source's root, each alone or as
/// `{ "ref", "expect"? }`; other members of such an object are ignored, as
/// the card's are.
fn fills(value: &Value, at: String, problems: &mut Vec<Problem>) -> Option<Vec<Fill>> {
    let items = value
        .as_array()
        .filter(|items| (1..=FILLS_MAX).contains(&items.len()));
    let Some(items) = items else {
        problems.push(Problem::Field(at));
        return None;
    };
    let mut fills = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let index = i.to_string();
        let (target, at_ref) = match item {
            Value::Object(members) => (
                members.get("ref"),
                pointer_to(&["agent", "fills", &index, "ref"]),
            ),
            _ => (Some(item), pointer_to(&["agent", "fills", &index])),
        };
        let Some(target) = target
            .and_then(Value::as_str)
            .and_then(|text| Ref::parse(text).ok())
            .filter(|fill| !fill.rel().is_root())
        else {
            problems.push(Problem::Path(at_ref));
            continue;
        };
        let own = match item.get("expect") {
            None => None,
            Some(value) => match expect(value) {
                Some(expect) => Some(expect),
                None => {
                    problems.push(Problem::Field(pointer_to(&[
                        "agent", "fills", &index, "expect",
                    ])));
                    continue;
                }
            },
        };
        fills.push(Fill {
            target,
            expect: own,
        });
    }
    (fills.len() == items.len()).then_some(fills)
}

/// An array of at most `max` strings of at most `max_chars` characters each.
fn strings(value: &Value, max: usize, max_chars: usize) -> Option<Vec<String>> {
    let items = value.as_array().filter(|items| items.len() <= max)?;
    items
        .iter()
        .map(|item| {
            item.as_str()
                .filter(|text| text.chars().count() <= max_chars)
                .map(str::to_owned)
        })
        .collect()
}

/// An `expect` as written and in minutes, from a JSON value; none when it
/// is not a string [`minutes`] accepts.
fn expect(value: &Value) -> Option<Expect> {
    let text = value.as_str()?;
    Some(Expect {
        text: text.to_owned(),
        minutes: minutes(text)?,
    })
}

#[cfg(test)]
mod tests;
