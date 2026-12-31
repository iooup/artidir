//! The params validator against the real schema.

use super::{Invalid, KEYWORDS, Schema, escape};
use serde_json::{Value, json};

fn schema() -> &'static Schema {
    Schema::embedded().unwrap()
}

fn check(method: &str, params: Value) -> Result<(), Invalid> {
    schema().check(method, &params)
}

fn invalid_at(method: &str, params: Value) -> String {
    match check(method, params) {
        Err(Invalid::Params { pointer, .. }) => pointer,
        other => panic!("{method}: {other:?}"),
    }
}

#[test]
fn the_validator_knows_every_keyword_the_params_use() {
    let root = &schema().root;
    let mut pending: Vec<&Value> = root["methods"]
        .as_object()
        .unwrap()
        .values()
        .map(|m| &m["params"])
        .chain(root["$defs"].as_object().unwrap().values())
        .collect();
    while let Some(value) = pending.pop() {
        if let Value::Object(map) = value {
            for (key, child) in map {
                assert!(KEYWORDS.contains(&key.as_str()), "unknown keyword {key}");
                match key.as_str() {
                    "properties" => pending.extend(child.as_object().unwrap().values()),
                    "items" | "additionalProperties" => pending.push(child),
                    "oneOf" | "allOf" => pending.extend(child.as_array().unwrap()),
                    _ => {}
                }
            }
        }
    }
}

#[test]
fn a_ref_param_is_required_typed_and_patterned() {
    assert_eq!(check("file.read", json!({"ref": "main:a.md"})), Ok(()));
    assert_eq!(invalid_at("file.read", json!({})), "/ref");
    assert_eq!(invalid_at("file.read", json!({"ref": 5})), "/ref");
    // The pattern admits `..`: the Ref grammar refuses it later, as
    // `invalid_ref` (case A-002).
    assert_eq!(
        check("file.read", json!({"ref": "main:../outside.md"})),
        Ok(())
    );
    for bad in ["main:a\\b", "main:a\u{1}b", "Main:a", "nosource", "main:"] {
        assert_eq!(
            check("file.read", json!({"ref": bad})),
            Err(Invalid::Ref {
                pointer: "/ref".into()
            }),
            "{bad:?}"
        );
    }
    assert_eq!(
        invalid_at("file.read", json!({"ref": "main:a", "encoding": "utf16"})),
        "/encoding"
    );
    assert_eq!(
        check("file.read", json!({"ref": "main:a", "later": true})),
        Ok(()),
        "unknown params pass"
    );
}

#[test]
fn numbers_strings_and_lists_keep_their_bounds() {
    assert_eq!(
        invalid_at("catalog.list", json!({"ref": "main:.", "limit": 0})),
        "/limit"
    );
    assert_eq!(
        invalid_at("catalog.list", json!({"ref": "main:.", "limit": 1001})),
        "/limit"
    );
    assert_eq!(
        invalid_at("catalog.list", json!({"ref": "main:.", "limit": 1.5})),
        "/limit"
    );
    assert_eq!(
        check("catalog.list", json!({"ref": "main:.", "limit": 1000.0})),
        Ok(())
    );
    assert_eq!(
        invalid_at("catalog.search", json!({"query": "q".repeat(257)})),
        "/query"
    );
    // Lengths count characters, not bytes.
    assert_eq!(
        check("catalog.search", json!({"query": "م".repeat(256)})),
        Ok(())
    );
    let files: Vec<Value> = (0..33).map(|i| json!({"file": format!("f{i}")})).collect();
    assert_eq!(
        invalid_at("app.create", json!({"name": "x", "files": files})),
        "/files"
    );
    assert_eq!(
        invalid_at(
            "app.create",
            json!({"name": "x", "files": [{"file": "a"}, {"text": "b"}]})
        ),
        "/files/1/file"
    );
    assert_eq!(invalid_at("app.create", json!({"name": ""})), "/name");
}

#[test]
fn alternatives_take_exactly_one() {
    assert_eq!(
        check("watch.subscribe", json!({"refs": ["main:a"]})),
        Ok(())
    );
    assert_eq!(
        check("watch.subscribe", json!({"dir": "main:apps"})),
        Ok(())
    );
    assert_eq!(
        invalid_at(
            "watch.subscribe",
            json!({"refs": ["main:a"], "dir": "main:b"})
        ),
        ""
    );
    assert_eq!(invalid_at("watch.subscribe", json!({})), "");
    assert_eq!(invalid_at("watch.subscribe", json!({"refs": []})), "");
    assert_eq!(
        check("watch.subscribe", json!({"dir": "main:a\\b"})),
        Err(Invalid::Ref {
            pointer: "/dir".into()
        })
    );
    assert_eq!(
        check("prefs.set", json!({"patch": {}, "baseRevision": null})),
        Ok(())
    );
    assert_eq!(
        check("prefs.set", json!({"patch": {"theme": "dark"}})),
        Ok(())
    );
    assert_eq!(
        invalid_at(
            "prefs.set",
            json!({"patch": {}, "baseRevision": "sha256:xyz"})
        ),
        "/baseRevision"
    );
    assert_eq!(invalid_at("prefs.set", json!({"patch": []})), "/patch");
}

#[test]
fn params_are_an_object() {
    assert_eq!(check("core.hello", json!({})), Ok(()));
    assert_eq!(invalid_at("core.hello", json!([])), "");
    assert_eq!(invalid_at("core.hello", json!(null)), "");
    assert!(check("no.such", json!({})).is_err());
}

#[test]
fn ref_params_are_found_from_the_schema() {
    let s = schema();
    assert_eq!(s.ref_params("file.read"), [("ref".to_owned(), false)]);
    assert_eq!(
        s.ref_params("history.list"),
        [("app".to_owned(), false), ("ref".to_owned(), false)]
    );
    assert_eq!(
        s.ref_params("watch.subscribe"),
        [("refs".to_owned(), true), ("dir".to_owned(), false)]
    );
    assert!(s.ref_params("source.list").is_empty());
    assert!(s.ref_params("app.create").is_empty());
}

#[test]
fn pointers_escape_their_tokens() {
    assert_eq!(escape("a/b~c"), "a~1b~0c");
}
