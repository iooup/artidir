//! `core/shape`: the three shapes of `spec/format.md` §3.5 — an outbox
//! file, the receipts file, and the waiting file
//! ([decision 46](../../docs/decisions.md#46-tile-and-outbox)).
//!
//! Each is a JSON Schema of the format, `spec/schemas/<shape>.v1.schema.json`,
//! compiled into the core, and four rules no schema can state: an outbox
//! file's `id` is its name without `.json`, an answer's is the one its
//! item and digest give, no two items that wait share an id, and no two
//! options of one item do. A shape only narrows what may be written to the
//! file an app's manifest names for it, as a schema does (`core/schema`);
//! nothing here reads a file or runs anything. A reader judges the waiting
//! file by every rule but the two an item alone breaks, which leave that
//! item unreadable and the rest of the list as it is ([`check_read`]).

use crate::store::Rejection;
use jsonschema::{Draft, PatternOptions, Validator};
use serde_json::Value;
use std::sync::OnceLock;

/// One of the format's shapes for a file in an app's `data/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    /// One thing the user asks of the app's agents.
    Outbox,
    /// What became of each outbox file.
    Receipts,
    /// What the app's agents wait for from the user.
    Waiting,
}

impl Shape {
    /// The pointer, into the manifest, of the member that names the file
    /// or the folder: where `check` reports a file that breaks its shape.
    pub(crate) fn at(self) -> &'static str {
        match self {
            Shape::Outbox => "/outbox/folder",
            Shape::Receipts => "/outbox/receipts",
            Shape::Waiting => "/waiting/file",
        }
    }

    /// The schema's text, as the specification holds it.
    fn schema(self) -> &'static str {
        match self {
            Shape::Outbox => include_str!("../../spec/schemas/outbox.v1.schema.json"),
            Shape::Receipts => include_str!("../../spec/schemas/receipts.v1.schema.json"),
            Shape::Waiting => include_str!("../../spec/schemas/waiting.v1.schema.json"),
        }
    }

    /// The schema, compiled once as an app's schema is (`core/schema`):
    /// draft 2020-12, patterns on the linear-time engine. None if it does
    /// not build, which the tests rule out.
    fn validator(self) -> Option<&'static Validator> {
        static OUTBOX: OnceLock<Option<Validator>> = OnceLock::new();
        static RECEIPTS: OnceLock<Option<Validator>> = OnceLock::new();
        static WAITING: OnceLock<Option<Validator>> = OnceLock::new();
        let cell = match self {
            Shape::Outbox => &OUTBOX,
            Shape::Receipts => &RECEIPTS,
            Shape::Waiting => &WAITING,
        };
        cell.get_or_init(|| build(&serde_json::from_str(self.schema()).ok()?))
            .as_ref()
    }

    /// The schema as a reader judges the file: for the waiting file, the
    /// schema without the rule an option's empty text breaks, which only
    /// its item is unreadable for; for the others, [`Shape::validator`].
    /// None if it does not build, or the rule is not where it is taken
    /// from, which the tests rule out: a reader then reads no such file.
    fn read_validator(self) -> Option<&'static Validator> {
        static WAITING: OnceLock<Option<Validator>> = OnceLock::new();
        if self != Shape::Waiting {
            return self.validator();
        }
        WAITING
            .get_or_init(|| {
                let mut document: Value = serde_json::from_str(self.schema()).ok()?;
                document
                    .pointer_mut(OPTION_TEXT)?
                    .as_object_mut()?
                    .remove("minLength")?;
                build(&document)
            })
            .as_ref()
    }
}

/// Where the waiting file's schema holds an option's `text`.
const OPTION_TEXT: &str = "/properties/items/items/properties/options/items/properties/text";

/// A shape's schema, compiled as an app's schema is (`core/schema`):
/// draft 2020-12, patterns on the linear-time engine.
fn build(document: &Value) -> Option<Validator> {
    jsonschema::options()
        .with_draft(Draft::Draft202012)
        .with_pattern_options(PatternOptions::regex())
        .build(document)
        .ok()
}

/// Whether `value`, the content of the file named `name`, has the shape
/// `shape`: the first failure against its schema, as a mapped schema's is
/// told; and for an outbox file an `id` that is not its name without
/// `.json`, or, for an answer, not the id its `item` and `digest` give
/// (`spec/format.md` §3.5), each at `/id` with the keyword `const`. A shape that
/// could not be built keeps its files read-only: without it, writes fail
/// closed.
pub(crate) fn check(shape: Shape, name: &str, value: &Value) -> Result<(), Rejection> {
    let validator = shape.validator().ok_or(Rejection::ReadOnly)?;
    keys(shape, validator, name, value)?;
    if shape == Shape::Waiting {
        repeated_option(value)?;
    }
    Ok(())
}

/// [`check`], as a reader judges a file: the waiting file passes with an
/// item whose option has an empty text, or whose options share an id,
/// since that item alone is unreadable (`spec/format.md` §3.5). A write is
/// judged by [`check`].
pub(crate) fn check_read(shape: Shape, name: &str, value: &Value) -> Result<(), Rejection> {
    let validator = shape.read_validator().ok_or(Rejection::ReadOnly)?;
    keys(shape, validator, name, value)
}

/// `value` against `validator`, and the rules of the keys an answer is
/// named by: an outbox file's `id`, and the waiting file's items' ids.
fn keys(shape: Shape, validator: &Validator, name: &str, value: &Value) -> Result<(), Rejection> {
    crate::schema::validate(validator, value)?;
    if shape == Shape::Outbox {
        let id = value.get("id").and_then(Value::as_str);
        let text = |key: &str| value.get(key).and_then(Value::as_str);
        let derived = || {
            text("item")
                .zip(text("digest"))
                .map(|(item, digest)| crate::waiting::answer_id(item, digest))
        };
        if id != Some(stem(name))
            || (crate::waiting::is_answer(value) && id != derived().as_deref())
        {
            return Err(Rejection::Schema {
                pointer: "/id".to_owned(),
                keyword: "const".to_owned(),
            });
        }
    }
    if shape == Shape::Waiting {
        repeated_item(value)?;
    }
    Ok(())
}

/// The second item of a waiting file whose `id` an earlier item has, at
/// its `/id` with the keyword `uniqueItems`: an id is the key an answer is
/// named by, so two items under one would share an answer.
fn repeated_item(value: &Value) -> Result<(), Rejection> {
    let items = value.get("items").and_then(Value::as_array);
    let mut seen = std::collections::HashSet::new();
    for (index, item) in items.into_iter().flatten().enumerate() {
        if let Some(id) = item.get("id").and_then(Value::as_str)
            && !seen.insert(id)
        {
            return Err(Rejection::Schema {
                pointer: format!("/items/{index}/id"),
                keyword: "uniqueItems".to_owned(),
            });
        }
    }
    Ok(())
}

/// The second option of an item of a waiting file whose `id` an earlier
/// option of that item has, at its `/id` with the keyword `uniqueItems`:
/// an option's id is the key an answer chooses it by. Ids compare exactly,
/// as an item's do.
fn repeated_option(value: &Value) -> Result<(), Rejection> {
    let items = value.get("items").and_then(Value::as_array);
    for (index, item) in items.into_iter().flatten().enumerate() {
        let options = item.get("options").and_then(Value::as_array);
        let mut seen = std::collections::HashSet::new();
        for (at, option) in options.into_iter().flatten().enumerate() {
            if let Some(id) = option.get("id").and_then(Value::as_str)
                && !seen.insert(id)
            {
                return Err(Rejection::Schema {
                    pointer: format!("/items/{index}/options/{at}/id"),
                    keyword: "uniqueItems".to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// A `.json` file's name without its last five characters: its extension,
/// in whatever spelling folds to `.json`.
pub(crate) fn stem(name: &str) -> &str {
    name.char_indices()
        .rev()
        .nth(4)
        .map_or("", |(start, _)| &name[..start])
}

#[cfg(test)]
mod tests {
    use super::{Shape, check, check_read, stem};
    use crate::store::Rejection;
    use serde_json::{Value, json};
    use std::fs;
    use std::path::Path;

    const SHAPES: [Shape; 3] = [Shape::Outbox, Shape::Receipts, Shape::Waiting];

    #[test]
    fn every_shape_builds() {
        for shape in SHAPES {
            assert!(shape.validator().is_some(), "{shape:?}");
            assert!(shape.read_validator().is_some(), "{shape:?}");
        }
    }

    #[test]
    fn an_items_options_are_named_once_each_and_say_something_but_a_reader_still_reads_the_list() {
        let file = |options: Value| {
            json!({ "version": 1, "items": [
                { "id": "q-1", "digest": "d", "since": "2026-12-19T10:15:04Z", "title": "Run it", "kind": "allow" },
                { "id": "q-2", "digest": "d", "since": "2026-12-19T10:15:04Z", "title": "Which?",
                  "kind": "choose", "options": options }
            ] })
        };
        let fine = file(json!([{ "id": "a", "text": "A" }, { "id": "b", "text": "B" }]));
        assert_eq!(check(Shape::Waiting, "waiting.json", &fine), Ok(()));
        let empty = file(json!([{ "id": "a", "text": "A" }, { "id": "b", "text": "" }]));
        assert_eq!(
            check(Shape::Waiting, "waiting.json", &empty),
            Err(Rejection::Schema {
                pointer: "/items/1/options/1/text".to_owned(),
                keyword: "minLength".to_owned()
            })
        );
        let twice = file(json!([{ "id": "a", "text": "A" }, { "id": "a", "text": "B" }]));
        assert_eq!(
            check(Shape::Waiting, "waiting.json", &twice),
            Err(Rejection::Schema {
                pointer: "/items/1/options/1/id".to_owned(),
                keyword: "uniqueItems".to_owned()
            })
        );
        // Ids compare exactly, as an item's do.
        let cased = file(json!([{ "id": "a", "text": "A" }, { "id": "A", "text": "B" }]));
        assert_eq!(check(Shape::Waiting, "waiting.json", &cased), Ok(()));
        // A reader reads each list; the item is what is unreadable.
        for value in [&fine, &empty, &twice] {
            assert_eq!(check_read(Shape::Waiting, "waiting.json", value), Ok(()));
        }
        // Every other rule holds for a reader as for a write.
        let mut long = empty.clone();
        long["items"][0]["title"] = json!("x".repeat(201));
        assert!(check_read(Shape::Waiting, "waiting.json", &long).is_err());
        let mut repeated = fine.clone();
        repeated["items"][1]["id"] = json!("q-1");
        assert!(check_read(Shape::Waiting, "waiting.json", &repeated).is_err());
    }

    /// The shape examples (`spec/examples/shapes/`) are written or refused
    /// as their names say: the second word of a name is the shape.
    #[test]
    fn every_example_is_judged_as_its_name_says() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/examples/shapes");
        let mut names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.ends_with(".json"))
            .collect();
        names.sort();
        assert!(names.len() >= 15, "{names:?}");
        for name in names {
            let shape = match name
                .split('-')
                .nth(1)
                .map(|word| word.trim_end_matches(".json"))
            {
                Some("outbox") => Shape::Outbox,
                Some("receipts") => Shape::Receipts,
                Some("waiting") => Shape::Waiting,
                other => panic!("{name}: {other:?} is no shape"),
            };
            let value: Value = serde_json::from_slice(&fs::read(dir.join(&name)).unwrap()).unwrap();
            // An answer's file is named by what it answers.
            let named = match value["id"].as_str() {
                Some(id) if shape == Shape::Outbox && crate::waiting::is_answer_id(id) => {
                    format!("{id}.json")
                }
                _ => name.clone(),
            };
            let judged = check(shape, &named, &value);
            assert_eq!(
                judged.is_ok(),
                name.starts_with("valid-"),
                "{name}: {judged:?}"
            );
        }
    }

    #[test]
    fn an_outbox_file_is_named_by_its_id() {
        let file = |id: &str| json!({ "version": 1, "id": id, "at": "2026-12-19T10:15:00Z", "kind": "message" });
        assert_eq!(check(Shape::Outbox, "m-1.json", &file("m-1")), Ok(()));
        assert_eq!(check(Shape::Outbox, "m-1.JSON", &file("m-1")), Ok(()));
        for (name, id) in [("m-2.json", "m-1"), ("M-1.json", "m-1"), (".json", "m-1")] {
            assert_eq!(
                check(Shape::Outbox, name, &file(id)),
                Err(Rejection::Schema {
                    pointer: "/id".to_owned(),
                    keyword: "const".to_owned()
                }),
                "{name}"
            );
        }
        // The schema speaks before the name does.
        assert!(matches!(
            check(Shape::Outbox, "Not An Id.json", &file("Not An Id")),
            Err(Rejection::Schema { pointer, .. }) if pointer == "/id"
        ));
        // The receipts and the waiting file have any name.
        assert_eq!(
            check(
                Shape::Receipts,
                "whatever.json",
                &json!({ "version": 1, "items": [] })
            ),
            Ok(())
        );
    }

    #[test]
    fn an_answer_is_named_by_what_it_answers_and_nothing_else_is() {
        let id = crate::waiting::answer_id("run-42", "sha256:9f2c");
        let name = format!("{id}.json");
        let answer = |id: &str| {
            json!({ "version": 1, "id": id, "at": "2026-12-19T10:15:00Z", "kind": "answer",
                    "item": "run-42", "digest": "sha256:9f2c", "allow": true })
        };
        assert_eq!(check(Shape::Outbox, &name, &answer(&id)), Ok(()));
        let id_const = Err(Rejection::Schema {
            pointer: "/id".to_owned(),
            keyword: "const".to_owned(),
        });
        // An answer under another id, of an answer's form or not.
        let other = crate::waiting::answer_id("run-42", "sha256:0000");
        let other_name = format!("{other}.json");
        assert_eq!(check(Shape::Outbox, &other_name, &answer(&other)), id_const);
        assert_eq!(check(Shape::Outbox, "m-1.json", &answer("m-1")), id_const);
        // A file named as an answer is one.
        let message =
            json!({ "version": 1, "id": id, "at": "2026-12-19T10:15:00Z", "kind": "message" });
        assert_eq!(
            check(Shape::Outbox, &name, &message),
            Err(Rejection::Schema {
                pointer: "/kind".to_owned(),
                keyword: "const".to_owned()
            })
        );
    }

    #[test]
    fn a_failure_says_where() {
        let receipts = json!({ "version": 1, "items": [
            { "id": "m-1", "status": "sent", "at": "2026-12-19T10:15:04Z" }
        ] });
        assert_eq!(
            check(Shape::Receipts, "receipts.json", &receipts),
            Err(Rejection::Schema {
                pointer: "/items/0/status".to_owned(),
                keyword: "enum".to_owned()
            })
        );
        let waiting = json!({ "version": 1, "items": [
            { "id": "q", "digest": "d", "since": "2026-12-19T10:15:04Z", "title": "Which?", "kind": "choose" }
        ] });
        assert_eq!(
            check(Shape::Waiting, "waiting.json", &waiting),
            Err(Rejection::Schema {
                pointer: "/items/0".to_owned(),
                keyword: "required".to_owned()
            })
        );
        // A time needs an offset, and a version the core knows.
        let local =
            json!({ "version": 1, "id": "m-1", "at": "2026-12-19T10:15:00", "kind": "message" });
        assert!(matches!(
            check(Shape::Outbox, "m-1.json", &local),
            Err(Rejection::Schema { pointer, .. }) if pointer == "/at"
        ));
        let later = json!({ "version": 2, "items": [] });
        assert!(matches!(
            check(Shape::Waiting, "waiting.json", &later),
            Err(Rejection::Schema { pointer, .. }) if pointer == "/version"
        ));
    }

    #[test]
    fn an_item_s_id_is_a_key_and_its_time_is_bounded() {
        let item = |id: &str, digest: &str, since: &str| json!({ "id": id, "digest": digest, "since": since, "title": "Run it", "kind": "allow" });
        let at = "2026-12-19T10:15:04Z";
        let file = |items: Vec<Value>| json!({ "version": 1, "items": items });
        assert_eq!(
            check(
                Shape::Waiting,
                "waiting.json",
                &file(vec![item("q-1", "d", at), item("q-2", "d", at)])
            ),
            Ok(())
        );
        assert_eq!(
            check(
                Shape::Waiting,
                "waiting.json",
                &file(vec![
                    item("q-1", "d", at),
                    item("q-2", "d", at),
                    item("q-1", "e", at)
                ])
            ),
            Err(Rejection::Schema {
                pointer: "/items/2/id".to_owned(),
                keyword: "uniqueItems".to_owned()
            })
        );
        // U+0000 would let two items' answers share a name.
        for (pointer, bad) in [
            ("/items/0/id", item("q\u{0}d", "x", at)),
            ("/items/0/digest", item("q", "d\u{0}x", at)),
        ] {
            assert_eq!(
                check(Shape::Waiting, "waiting.json", &file(vec![bad])),
                Err(Rejection::Schema {
                    pointer: pointer.to_owned(),
                    keyword: "pattern".to_owned()
                })
            );
        }
        let long = format!("2026-12-19T10:15:04.{}Z", "1".repeat(10));
        assert!(matches!(
            check(Shape::Waiting, "waiting.json", &file(vec![item("q", "d", &long)])),
            Err(Rejection::Schema { pointer, .. }) if pointer == "/items/0/since"
        ));
        let fine = "2026-12-19T10:15:04.123456789+03:00";
        assert_eq!(
            check(
                Shape::Waiting,
                "waiting.json",
                &file(vec![item("q", "d", fine)])
            ),
            Ok(())
        );
    }

    #[test]
    fn members_a_shape_does_not_name_are_the_apps_own() {
        let waiting = json!({ "version": 1, "line": "One build waits", "items": [
            { "id": "run-42", "digest": "d", "since": "2026-12-19T10:15:04Z", "title": "Run it",
              "kind": "allow", "session": "s-7", "command": ["cargo", "test"] }
        ] });
        assert_eq!(check(Shape::Waiting, "waiting.json", &waiting), Ok(()));
    }

    #[test]
    fn a_stem_is_the_name_without_its_extension_in_any_spelling() {
        assert_eq!(stem("m-1.json"), "m-1");
        assert_eq!(stem("m-1.JSON"), "m-1");
        // The long s folds to s, and is two bytes.
        assert_eq!(stem("m-1.j\u{17f}on"), "m-1");
        assert_eq!(stem(".json"), "");
        assert_eq!(stem("json"), "");
    }
}
