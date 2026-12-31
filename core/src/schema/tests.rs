//! `core/schema`: JSON validity, schemas, and read-only files in `data/`.

use super::{Memo, availability, compile, compiled, guard, is_json, parse_json};
use crate::ctx::{Ctx, Stop};
use crate::fsroot::FsError;
use crate::refs::{Ref, SourceId};
use crate::store::Rejection;
use crate::testing::{Scratch, ctx, main_ref, rel};
use serde_json::json;
use std::sync::Arc;

const CARD: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["title"],
  "properties": { "title": { "type": "string" } }
}"#;

/// An app `apps/notes` whose `cards/*.json` follow a schema.
fn app(s: &Scratch, manifest: &str) -> Arc<crate::fsroot::Root> {
    s.file("root/apps/notes/app.html", "<p>");
    s.file("root/apps/notes/arti.json", manifest);
    s.file("root/apps/notes/schemas/card.v1.json", CARD);
    Arc::new(s.root())
}

const NOTES: &str = r#"{ "arti": 2, "schemas": { "cards/*.json": "schemas/card.v1.json" } }"#;

fn check(root: &Arc<crate::fsroot::Root>, target: &str, content: &str) -> Result<(), Rejection> {
    guard(&ctx(), root, &main_ref(target), Some(content.as_bytes()))
}

fn violation(pointer: &str, keyword: &str) -> Result<(), Rejection> {
    Err(Rejection::Schema {
        pointer: pointer.to_owned(),
        keyword: keyword.to_owned(),
    })
}

#[test]
fn json_must_be_utf8_without_a_mark_and_errors_say_where() {
    assert_eq!(
        parse_json(b"{\"a\": [1, 2]}").unwrap(),
        json!({"a": [1, 2]})
    );
    assert_eq!(
        parse_json(b"{oops").unwrap_err(),
        Rejection::InvalidJson { offset: 1 }
    );
    assert_eq!(
        parse_json(b"{\n  \"a\": 1,\n  x\n}").unwrap_err(),
        Rejection::InvalidJson { offset: 14 }
    );
    assert_eq!(
        parse_json(b"\xef\xbb\xbf{}").unwrap_err(),
        Rejection::InvalidJson { offset: 0 }
    );
    assert_eq!(
        parse_json(b"[\"\xff\"]").unwrap_err(),
        Rejection::InvalidJson { offset: 2 }
    );
    assert!(parse_json(b"").is_err());
    assert!(parse_json(b"{} {}").is_err());
    assert!(is_json("a.json") && is_json("A.JSON") && !is_json("a.json.md"));
}

#[test]
fn a_write_to_a_mapped_json_file_must_satisfy_its_schema() {
    let s = Scratch::new();
    let root = app(&s, NOTES);
    assert_eq!(
        check(
            &root,
            "apps/notes/data/cards/a.json",
            r#"{"title": "Milk"}"#
        ),
        Ok(())
    );
    assert_eq!(
        check(&root, "apps/notes/data/cards/a.json", r#"{"title": 5}"#),
        violation("/title", "type")
    );
    assert_eq!(
        check(&root, "apps/notes/data/cards/a.json", "{}"),
        violation("", "required")
    );
    assert_eq!(
        check(&root, "apps/notes/data/cards/a.json", "{title"),
        Err(Rejection::InvalidJson { offset: 1 })
    );
    // Unmapped JSON must only be JSON; other files are stored as given.
    assert_eq!(check(&root, "apps/notes/data/x.json", "[1]"), Ok(()));
    assert!(check(&root, "apps/notes/data/x.json", "[1").is_err());
    assert_eq!(check(&root, "apps/notes/data/x.md", "{oops"), Ok(()));
    // Outside an app's data/, nothing is checked.
    assert_eq!(check(&root, "apps/notes/cards/a.json", "{oops"), Ok(()));
    assert_eq!(check(&root, "notes/a.json", "{oops"), Ok(()));
}

#[test]
fn a_schema_narrows_every_spelling_of_its_files() {
    let s = Scratch::new();
    let root = app(&s, NOTES);
    for target in [
        "apps/notes/data/cards/A.JSON",
        "apps/notes/data/Cards/a.json",
        "apps/notes/Data/cards/a.json",
    ] {
        assert_eq!(
            check(&root, target, r#"{"title": 5}"#),
            violation("/title", "type"),
            "{target}"
        );
    }
}

#[test]
fn an_unavailable_schema_or_an_ignored_manifest_makes_json_read_only() {
    for manifest in [
        r#"{ "arti": 2, "schemas": { "cards/*.json": "schemas/missing.json" } }"#,
        r#"{ "arti": 2, "schemas": { "cards/*.json": "data/card.json" } }"#,
        r#"{ "arti": 2, "schemas": { "cards/*.json": "app.html" } }"#,
        r#"{ "arti": 2, "schemas": { "cards/*.json": "schemas/broken.json" } }"#,
        r#"{ "arti": 2, "schemas": { "cards/*.json": "schemas/remote.json" } }"#,
        r#"{ "arti": 2, "schemas": { "cards/*.json": "schemas/lookaround.json" } }"#,
        "{ not json",
    ] {
        let s = Scratch::new();
        let root = app(&s, manifest);
        s.file("root/apps/notes/data/card.json", CARD);
        s.file("root/apps/notes/schemas/broken.json", r#"{ "type": 5 }"#);
        s.file(
            "root/apps/notes/schemas/remote.json",
            r#"{ "$ref": "https://example.com/card.json" }"#,
        );
        s.file(
            "root/apps/notes/schemas/lookaround.json",
            r#"{ "type": "string", "pattern": "^(?=a)" }"#,
        );
        let target = main_ref("apps/notes/data/cards/a.json");
        assert_eq!(
            guard(&ctx(), &root, &target, Some(br#"{"title": "x"}"#)),
            Err(Rejection::ReadOnly),
            "{manifest}"
        );
        assert_eq!(
            guard(&ctx(), &root, &target, None),
            Err(Rejection::ReadOnly),
            "delete"
        );
        let other = main_ref("apps/notes/data/other.md");
        let unmapped_json = main_ref("apps/notes/data/other.json");
        assert_eq!(guard(&ctx(), &root, &other, Some(b"x")), Ok(()), "not JSON");
        if manifest.starts_with('{') && manifest.contains("arti") {
            assert_eq!(
                guard(&ctx(), &root, &unmapped_json, Some(b"{}")),
                Ok(()),
                "unmapped"
            );
        } else {
            assert_eq!(
                guard(&ctx(), &root, &unmapped_json, Some(b"{}")),
                Err(Rejection::ReadOnly),
                "every .json file of an app whose manifest is ignored"
            );
        }
    }
}

#[test]
fn a_ref_may_name_another_schema_in_the_app_folder_and_nothing_else() {
    let s = Scratch::new();
    let root = app(
        &s,
        r#"{ "arti": 2, "schemas": { "list.json": "schemas/list.json", "up.json": "schemas/up.json", "data.json": "schemas/into-data.json", "link.json": "schemas/link.json", "sp.json": "schemas/with space.json", "indata.json": "schemas/indata.json" } }"#,
    );
    s.file(
        "root/apps/notes/schemas/list.json",
        r#"{ "type": "array", "items": { "$ref": "card.v1.json" } }"#,
    );
    s.file(
        "root/apps/notes/schemas/with space.json",
        r#"{ "$ref": "card.v1.json" }"#,
    );
    s.file(
        "root/apps/notes/schemas/up.json",
        r#"{ "$ref": "../../../other/card.json" }"#,
    );
    s.file("root/other/card.json", CARD);
    s.file(
        "root/apps/notes/schemas/into-data.json",
        r#"{ "$ref": "../data/card.json" }"#,
    );
    s.file("root/apps/notes/data/card.json", CARD);
    s.symlink(
        "root/apps/notes/schemas/link.json",
        "../../../other/card.json",
    );
    s.symlink("root/apps/notes/schemas/indata.json", "../data/card.json");
    let data =
        |name: &str, content: &str| check(&root, &format!("apps/notes/data/{name}"), content);
    assert_eq!(data("list.json", r#"[{"title": "a"}]"#), Ok(()));
    assert_eq!(
        data("list.json", r#"[{"title": 1}]"#),
        violation("/0/title", "type")
    );
    assert_eq!(
        data("sp.json", r#"{"title": 1}"#),
        violation("/title", "type")
    );
    // `../` cannot climb out of the app folder: it resolves to a file in
    // the app folder that does not exist.
    assert_eq!(data("up.json", "{}"), Err(Rejection::ReadOnly));
    assert_eq!(data("data.json", "{}"), Err(Rejection::ReadOnly));
    assert_eq!(data("link.json", "{}"), Err(Rejection::ReadOnly));
    assert_eq!(
        data("indata.json", "{}"),
        Err(Rejection::ReadOnly),
        "a link into data/, which the app could rewrite"
    );
}

#[test]
fn nested_apps_apply_the_rules_of_every_app_whose_data_holds_a_file() {
    let s = Scratch::new();
    s.file(
        "root/outer/arti.json",
        r#"{ "arti": 2, "schemas": { "inner/data/*.json": "schemas/card.json" } }"#,
    );
    s.file("root/outer/app.html", "<p>");
    s.file("root/outer/schemas/card.json", CARD);
    s.file(
        "root/outer/data/inner/arti.json",
        r#"{ "arti": 2, "schemas": { "*.json": "schemas/list.json" } }"#,
    );
    s.file("root/outer/data/inner/app.html", "<p>");
    s.file(
        "root/outer/data/inner/schemas/list.json",
        r#"{ "type": "array" }"#,
    );
    let root = Arc::new(s.root());
    let target = "outer/data/inner/data/a.json";
    assert!(
        check(&root, target, r#"{"title": "x"}"#).is_err(),
        "not an array"
    );
    assert!(check(&root, target, "[]").is_err(), "no title");
}

#[test]
fn a_schema_is_compiled_against_the_resolved_app_folder() {
    let s = Scratch::new();
    let root = app(&s, NOTES);
    let app = Ref::new(SourceId::main(), rel("apps/notes"));
    let available = |schema: &str| compile(&ctx(), &root, &app, &rel(schema)).map(|v| v.is_some());
    assert_eq!(available("schemas/card.v1.json"), Ok(true));
    assert_eq!(available("schemas/none.json"), Ok(false));
    assert_eq!(available("data/x.json"), Ok(false));
}

/// A compile that is stopped answers the stop, wherever the stop falls: in
/// the schema's own read or in that of a file it refers to. It is never
/// told as a schema that is unavailable, so no check reads it as a file
/// that is read-only or valid, and a memo does not keep it.
#[test]
fn a_stopped_compile_answers_the_stop_and_is_not_kept() {
    let s = Scratch::new();
    let root = app(&s, NOTES);
    s.file(
        "root/apps/notes/schemas/card.v1.json",
        r#"{ "type": "object", "properties": { "title": { "$ref": "title.json" } } }"#,
    );
    s.file(
        "root/apps/notes/schemas/title.json",
        r#"{ "type": "string" }"#,
    );
    let app = Ref::new(SourceId::main(), rel("apps/notes"));
    let schema = rel("schemas/card.v1.json");
    let mut passed = 0;
    loop {
        let ctx = Ctx::stopping_after(passed);
        match compile(&ctx, &root, &app, &schema) {
            Ok(compiled) => {
                assert!(compiled.is_some(), "stopped after {passed} checks");
                break;
            }
            Err(stop) => assert_eq!(stop, Stop::Cancelled),
        }
        passed += 1;
        assert!(passed < 1_000, "the compile never finished");
    }
    assert!(passed > 2, "a stop fell in each of the two files' reads");

    let card = main_ref("apps/notes/data/cards/a.json");
    let stopped = |passed| {
        let ctx = Ctx::stopping_after(passed);
        let mut memo = Memo::default();
        let judged = (
            memo.guard(&ctx, &root, &card, Some(br#"{"title": 1}"#)),
            memo.conforms(&ctx, &root, &card, &json!({"title": 1})),
        );
        // What the same memo answers once nothing stops it.
        let kept = memo.guard(&Ctx::background(), &root, &card, Some(br#"{"title": 1}"#));
        (judged, kept)
    };
    let whole = (violation("/title", "type"), Ok(false));
    let mut passed = 0;
    loop {
        let (judged, kept) = stopped(passed);
        assert_eq!(kept, whole.0, "a memo stopped after {passed} checks");
        if judged == whole {
            break;
        }
        let (guarded, conforms) = judged;
        assert!(
            matches!(
                guarded,
                Err(Rejection::Fs(FsError::Stopped(Stop::Cancelled)))
            ) || guarded == whole.0,
            "a guard stopped after {passed} checks: {guarded:?}"
        );
        assert!(
            conforms == Err(Stop::Cancelled) || conforms == whole.1,
            "a read stopped after {passed} checks: {conforms:?}"
        );
        passed += 1;
        assert!(passed < 1_000, "the checks never finished");
    }
}

#[test]
fn availability_follows_manifest_order() {
    let s = Scratch::new();
    let root = app(
        &s,
        r#"{ "arti": 2, "schemas": { "a.json": "schemas/card.v1.json", "b.json": "schemas/none.json", "c.json": "data/c.json" } }"#,
    );
    let loaded = crate::catalog::folder(&ctx(), &root, &rel("apps/notes")).unwrap();
    let app = Ref::new(SourceId::main(), rel("apps/notes"));
    assert_eq!(
        availability(&ctx(), &root, &app, loaded.manifest()),
        Ok(vec![true, false, false])
    );
}

/// One memo judges many files as a check alone judges each, in any order,
/// and compiles each schema of each app once: two patterns that name one
/// schema, and a folder that links to an app, share it.
#[test]
fn one_memo_judges_many_files_as_a_check_alone_judges_each() {
    let s = Scratch::new();
    let root = app(
        &s,
        r#"{ "arti": 2, "schemas": {
            "cards/*.json": "schemas/card.v1.json",
            "more/*.json": "schemas/card.v1.json",
            "lost/*.json": "schemas/none.json",
            "decks/*.json": "schemas/deck.json",
            "inner/data/*.json": "schemas/card.v1.json"
        } }"#,
    );
    s.file(
        "root/apps/notes/schemas/deck.json",
        r#"{ "type": "array", "items": { "$ref": "card.v1.json" } }"#,
    );
    s.file("root/apps/notes/data/inner/app.html", "<p>");
    s.file(
        "root/apps/notes/data/inner/arti.json",
        r#"{ "arti": 2, "schemas": { "*.json": "schemas/list.json" } }"#,
    );
    s.file(
        "root/apps/notes/data/inner/schemas/list.json",
        r#"{ "type": "array" }"#,
    );
    s.file("root/apps/broken/app.html", "<p>");
    s.file("root/apps/broken/arti.json", "{ not json");
    s.symlink("root/apps/alias", "notes");
    s.dir("root/plain/data");
    let cases = [
        ("apps/notes/data/cards/a.json", r#"{"title": "x"}"#),
        ("apps/notes/data/cards/b.json", r#"{"title": 1}"#),
        ("apps/notes/data/more/a.json", r#"{"title": "x"}"#),
        ("apps/notes/data/more/b.json", "{}"),
        ("apps/notes/data/lost/a.json", "{}"),
        ("apps/notes/data/decks/a.json", r#"[{"title": "x"}]"#),
        ("apps/notes/data/decks/b.json", r#"[{"title": 1}]"#),
        ("apps/notes/data/free.json", "{}"),
        ("apps/notes/data/free.json", "{ oops"),
        ("apps/notes/data/notes.md", "x"),
        ("apps/notes/data/inner/data/a.json", "[]"),
        ("apps/notes/data/inner/data/b.json", r#"{"title": "x"}"#),
        ("apps/broken/data/a.json", "{}"),
        ("apps/alias/data/cards/a.json", r#"{"title": 1}"#),
        ("plain/data/x.json", "{ oops"),
    ];
    type Judged = (Result<(), Rejection>, Result<(), Rejection>, Option<bool>);
    let alone = |target: &str, content: &str| -> Judged {
        let file = main_ref(target);
        (
            guard(&ctx(), &root, &file, Some(content.as_bytes())),
            guard(&ctx(), &root, &file, None),
            parse_json(content.as_bytes()).ok().map(|value| {
                Memo::default()
                    .conforms(&ctx(), &root, &file, &value)
                    .unwrap()
            }),
        )
    };
    let expected: Vec<Judged> = cases.iter().map(|(t, c)| alone(t, c)).collect();
    assert_eq!(
        expected[13].0,
        violation("/title", "type"),
        "through the link"
    );
    assert_eq!(expected[4].1, Err(Rejection::ReadOnly), "a missing schema");
    assert_eq!(expected[12].1, Err(Rejection::ReadOnly), "an ignored one");
    assert_eq!(expected[10].2, Some(false), "the outer app's rule");
    assert_eq!(expected[11].2, Some(false), "the inner app's rule");

    let before = compiled();
    let mut memo = Memo::default();
    let forward = cases.iter().zip(&expected);
    for ((target, content), expected) in forward.clone().chain(forward.rev()) {
        let file = main_ref(target);
        let judged: Judged = (
            memo.guard(&ctx(), &root, &file, Some(content.as_bytes())),
            memo.guard(&ctx(), &root, &file, None),
            parse_json(content.as_bytes())
                .ok()
                .map(|value| memo.conforms(&ctx(), &root, &file, &value).unwrap()),
        );
        assert_eq!(&judged, expected, "{target}");
    }
    assert_eq!(
        compiled() - before,
        4,
        "the card, the missing one, the deck, and the inner app's list"
    );
}

/// A memo judges every file by the app as it first met it; a check alone
/// reads the manifest and the schema again, as a write does.
#[test]
fn a_memo_keeps_an_app_as_it_first_met_it() {
    let s = Scratch::new();
    let root = app(&s, NOTES);
    let card = main_ref("apps/notes/data/cards/a.json");
    let value = json!({"title": "x"});
    let mut memo = Memo::default();
    assert_eq!(memo.conforms(&ctx(), &root, &card, &value), Ok(true));
    s.file(
        "root/apps/notes/schemas/card.v1.json",
        r#"{ "type": "array" }"#,
    );
    assert_eq!(memo.conforms(&ctx(), &root, &card, &value), Ok(true));
    assert_eq!(
        Memo::default().conforms(&ctx(), &root, &card, &value),
        Ok(false)
    );
    s.file("root/apps/notes/arti.json", "{ not json");
    assert_eq!(memo.guard(&ctx(), &root, &card, None), Ok(()));
    assert_eq!(
        guard(&ctx(), &root, &card, None),
        Err(Rejection::ReadOnly),
        "what a write meets"
    );
}
