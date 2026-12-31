//! `core/manifest`: every rule of `spec/format.md` §3, §4, and §7, and every
//! file in `spec/examples/`.

use super::{ICON_SHAPES, Manifest, Place, Severity, State, code, is_host};
use crate::limits::as_usize;
use crate::limits::{FOLDERS_MAX, KEYS_MAX_PER_APP, MANIFEST_MAX_SCHEMAS, NETWORK_MAX_DOMAINS};
use crate::testing::rel;
use serde_json::json;
use std::fs;
use std::path::Path;

fn parse(text: &str) -> Manifest {
    Manifest::parse(text.as_bytes())
}

/// The codes and pointers of a manifest's issues.
fn issues(manifest: &Manifest) -> Vec<(&'static str, Option<&str>)> {
    manifest
        .issues
        .iter()
        .map(|i| (i.code, i.at.as_deref()))
        .collect()
}

fn ignored_with(text: &str, code: &str) {
    let manifest = parse(text);
    assert_eq!(manifest.state, State::Ignored, "{text}");
    assert!(
        manifest.issues.iter().any(|i| i.code == code),
        "{text}: {:?}",
        manifest.issues
    );
}

#[test]
fn every_example_loads_as_its_name_says() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/examples");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    assert!(names.len() >= 9, "{names:?}");
    for name in names {
        let manifest = Manifest::parse(&fs::read(dir.join(&name)).unwrap());
        let wanted = if name.starts_with("valid-") {
            State::Valid
        } else {
            assert!(name.starts_with("invalid-"), "{name}");
            State::Ignored
        };
        assert_eq!(manifest.state, wanted, "{name}: {:?}", manifest.issues);
    }
}

#[test]
fn each_invalid_example_says_why() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/examples");
    let read = |name: &str| Manifest::parse(&fs::read(dir.join(name)).unwrap());
    for (name, code, at) in [
        ("invalid-version.json", code::VERSION_UNSUPPORTED, "/arti"),
        (
            "invalid-schemas-not-object.json",
            code::FIELD_INVALID,
            "/schemas",
        ),
        (
            "invalid-network-with-scheme.json",
            code::NETWORK_INVALID,
            "/network/0",
        ),
        (
            "invalid-hidden-schema-path.json",
            code::PATH_INVALID,
            "/schemas/board.json",
        ),
        (
            "invalid-pattern-braces.json",
            code::PATTERN_INVALID,
            "/schemas/{log,archive}.json",
        ),
        (
            "invalid-agent-expect-months.json",
            code::FIELD_INVALID,
            "/agent/expect",
        ),
        (
            "invalid-folder-name.json",
            code::FIELD_INVALID,
            "/folders/My Photos",
        ),
        (
            "invalid-folder-suggest-path.json",
            code::PATH_INVALID,
            "/folders/photos/suggest",
        ),
        (
            "invalid-tile-pointer.json",
            code::FIELD_INVALID,
            "/tile/line",
        ),
        (
            "invalid-outbox-without-folder.json",
            code::FIELD_INVALID,
            "/outbox",
        ),
        (
            "invalid-waiting-file-not-json.json",
            code::FIELD_INVALID,
            "/waiting/file",
        ),
        (
            "invalid-waiting-answers-unknown.json",
            code::FIELD_INVALID,
            "/waiting/answers",
        ),
        (
            "invalid-catalog-waiting-not-object.json",
            code::FIELD_INVALID,
            "/catalog/waiting",
        ),
    ] {
        assert_eq!(issues(&read(name)), [(code, Some(at))], "{name}");
    }
}

#[test]
fn a_valid_manifest_is_normalized() {
    let manifest = parse(
        r##"{ "arti": 2, "name": "Tasks", "desc": "d", "icon": "kanban", "accent": "#3F4FD8",
             "tags": ["daily"], "schemas": { "board.json": "schemas/board.v1.json",
             "archive/*.json": "schemas/card.v1.json" }, "network": ["api.example.com"],
             "unknown": { "kept": true } }"##,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    assert_eq!(manifest.issues, []);
    assert_eq!(
        serde_json::Value::Object(manifest.normalized(true).unwrap()),
        json!({
            "arti": 2, "name": "Tasks", "desc": "d", "icon": "kanban", "accent": "#3f4fd8",
            "tags": ["daily"], "entry": "app.html",
            "schemas": [
                { "match": "board.json", "schema": "schemas/board.v1.json" },
                { "match": "archive/*.json", "schema": "schemas/card.v1.json" }
            ],
            "network": ["api.example.com"]
        })
    );
    assert_eq!(manifest.entry(), rel("app.html"));
}

#[test]
fn what_is_inert_on_its_kind_is_left_out_of_the_normalized_manifest() {
    let manifest = parse(
        r#"{ "arti": 2, "name": "Both", "entry": "main.html",
             "schemas": { "board.json": "schemas/board.v1.json" }, "network": ["api.example.com"],
             "folders": { "labs": {} }, "tile": { "file": "status.json" },
             "outbox": { "folder": "outbox" }, "waiting": { "file": "waiting.json" },
             "inbox": { "folder": "inbox" }, "catalog": { "waiting": {} },
             "sort": "name", "agent": { "fills": ["main:apps/tasks/data"] } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let keys = |app: bool| {
        let mut keys: Vec<String> = manifest.normalized(app).unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    // On an app, `sort` and an agent's card are inert (`spec/format.md` §3).
    assert_eq!(
        keys(true),
        [
            "arti", "catalog", "entry", "folders", "inbox", "name", "network", "outbox", "schemas",
            "tags", "tile", "waiting"
        ]
    );
    // On a folder, every app field is.
    assert_eq!(keys(false), ["agent", "arti", "name", "sort", "tags"]);
}

#[test]
fn the_smallest_manifest_is_valid_and_names_the_default_entry() {
    let manifest = parse(r#"{ "arti": 2 }"#);
    assert_eq!(manifest.state, State::Valid);
    assert_eq!(manifest.entry(), rel("app.html"));
    let named = parse(r#"{ "arti": 2, "entry": "dist/index.html" }"#);
    assert_eq!(named.entry(), rel("dist/index.html"));
    assert_eq!(Manifest::absent().state, State::Absent);
    assert_eq!(Manifest::absent().entry(), rel("app.html"));
}

#[test]
fn text_that_is_not_one_json_object_is_ignored() {
    for text in [
        "{ not json",
        "",
        "[]",
        "2",
        "\"arti\"",
        "null",
        "{\"arti\": 2} {}",
    ] {
        ignored_with(text, code::JSON_INVALID);
    }
    // A byte order mark is not JSON text.
    let mut bom = vec![0xef, 0xbb, 0xbf];
    bom.extend_from_slice(br#"{ "arti": 2 }"#);
    assert_eq!(Manifest::parse(&bom).issues[0].code, code::JSON_INVALID);
    ignored_with("{ \"arti\": 2, \"name\": \"\u{0}\" ", code::JSON_INVALID);
}

#[test]
fn a_member_named_twice_makes_the_manifest_untrustworthy() {
    // Readers disagree on which value wins; the core reads neither.
    ignored_with(
        r#"{ "arti": 2, "entry": "a.html", "entry": "b.html" }"#,
        code::JSON_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "schemas": { "a.json": "s/a.json", "a.json": "s/b.json" } }"#,
        code::JSON_INVALID,
    );
}

#[test]
fn only_version_2_is_read() {
    for text in [
        r#"{ "arti": 1, "type": "app", "name": "Old" }"#,
        r#"{ "arti": 1.0 }"#,
        r#"{ "arti": 3 }"#,
        r#"{ "name": "no version" }"#,
        r#"{ "arti": "2" }"#,
        r#"{ "arti": null }"#,
        r#"{ "arti": 2.5 }"#,
    ] {
        ignored_with(text, code::VERSION_UNSUPPORTED);
    }
    assert_eq!(parse(r#"{ "arti": 2.0 }"#).state, State::Valid, "2.0 is 2");
}

#[test]
fn a_manifest_above_its_cap_is_ignored() {
    let max = as_usize::MANIFEST_MAX_BYTES;
    let padding = " ".repeat(max);
    let text = format!("{{ \"arti\": 2 }}{padding}");
    assert_eq!(text.len(), max + 13);
    assert_eq!(issues(&parse(&text)), [(code::TOO_LARGE, None)]);
    let fits = format!("{{ \"arti\": 2 }}{}", &padding[..max - 13]);
    assert_eq!(parse(&fits).state, State::Valid);
}

#[test]
fn schemas_follow_the_pattern_and_path_rules_and_their_cap() {
    let many: Vec<String> = (0..=MANIFEST_MAX_SCHEMAS)
        .map(|i| format!("\"f{i}.json\": \"schemas/s.json\""))
        .collect();
    let text = format!("{{ \"arti\": 2, \"schemas\": {{ {} }} }}", many.join(", "));
    assert_eq!(
        issues(&parse(&text)),
        [(code::SCHEMAS_TOO_MANY, Some("/schemas"))]
    );
    let long = "a".repeat(as_usize::PATTERN_MAX_BYTES + 1);
    let text = format!("{{ \"arti\": 2, \"schemas\": {{ \"{long}\": \"schemas/s.json\" }} }}");
    assert_eq!(parse(&text).issues[0].code, code::PATTERN_TOO_LONG);
    ignored_with(
        r#"{ "arti": 2, "schemas": { "a/../b.json": "s.json" } }"#,
        code::PATTERN_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "schemas": { "/b.json": "s.json" } }"#,
        code::PATTERN_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "schemas": { "b.json": "../s.json" } }"#,
        code::PATH_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "schemas": { "b.json": "/abs/s.json" } }"#,
        code::PATH_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "schemas": { "b.json": 5 } }"#,
        code::PATH_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "schemas": { "b.json": "." } }"#,
        code::PATH_INVALID,
    );
    ignored_with(r#"{ "arti": 2, "schemas": "s.json" }"#, code::FIELD_INVALID);
    ignored_with(
        r#"{ "arti": 2, "entry": "../app.html" }"#,
        code::PATH_INVALID,
    );
    ignored_with(r#"{ "arti": 2, "entry": "." }"#, code::PATH_INVALID);
    ignored_with(
        r#"{ "arti": 2, "entry": ["app.html"] }"#,
        code::PATH_INVALID,
    );
    ignored_with(r#"{ "arti": 2, "entry": ".app.html" }"#, code::PATH_INVALID);
}

#[test]
fn every_error_is_reported_not_only_the_first() {
    let manifest = parse(
        r#"{ "arti": 2, "entry": "../x", "network": ["A.example"], "schemas": { "{a}": "s.json" } }"#,
    );
    let mut codes: Vec<&str> = manifest.issues.iter().map(|i| i.code).collect();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            code::NETWORK_INVALID,
            code::PATH_INVALID,
            code::PATTERN_INVALID
        ]
    );
}

#[test]
fn a_schema_inside_data_is_unavailable_but_not_an_error() {
    let manifest = parse(
        r#"{ "arti": 2, "schemas": { "a.json": "data/a.schema.json", "b.json": "Data/b.schema.json", "c.json": "schemas/c.json" } }"#,
    );
    assert_eq!(manifest.state, State::Valid);
    assert_eq!(
        issues(&manifest),
        [
            (code::SCHEMA_UNAVAILABLE, Some("/schemas/a.json")),
            (code::SCHEMA_UNAVAILABLE, Some("/schemas/b.json")),
        ]
    );
    assert!(
        manifest
            .issues
            .iter()
            .all(|i| i.severity == Severity::Warning)
    );
    let flags: Vec<bool> = manifest.schemas.iter().map(|m| m.in_data).collect();
    assert_eq!(flags, [true, true, false], "in any spelling");
}

#[test]
fn the_first_matching_key_in_manifest_order_applies_in_any_spelling() {
    let manifest = parse(
        r#"{ "arti": 2, "schemas": { "z/*.json": "s/z.json", "board.json": "s/board.json", "*.json": "s/any.json", "a/*.json": "s/a.json" } }"#,
    );
    let schema = |rel: &str| {
        manifest
            .schema_for(rel)
            .map(|m| m.schema.as_str().to_owned())
    };
    assert_eq!(schema("board.json").as_deref(), Some("s/board.json"));
    assert_eq!(
        schema("Board.JSON").as_deref(),
        Some("s/board.json"),
        "a schema narrows, so it folds"
    );
    assert_eq!(schema("other.json").as_deref(), Some("s/any.json"));
    assert_eq!(schema("z/1.json").as_deref(), Some("s/z.json"));
    assert_eq!(schema("a/1.json").as_deref(), Some("s/a.json"));
    assert_eq!(schema("notes/1.md"), None);
}

#[test]
fn network_lists_host_names_only_within_its_cap() {
    for host in ["api.example.com", "a.bc", "x-1.example.org", "1.example.io"] {
        assert!(is_host(host), "{host}");
    }
    for host in [
        "https://api.example.com",
        "api.example.com:443",
        "api.example.com/x",
        "*.example.com",
        "API.example.com",
        "localhost",
        "example.c",
        "example.1com",
        "-a.example.com",
        "a-.example.com",
        "a..com",
        "",
        ".example.com",
        "example.com.",
    ] {
        assert!(!is_host(host), "{host}");
    }
    assert!(!is_host(&format!("{}.com", "a".repeat(64))));
    ignored_with(
        r#"{ "arti": 2, "network": "api.example.com" }"#,
        code::NETWORK_INVALID,
    );
    ignored_with(r#"{ "arti": 2, "network": [5] }"#, code::NETWORK_INVALID);
    let many: Vec<String> = (0..=NETWORK_MAX_DOMAINS)
        .map(|i| format!("\"h{i}.example.com\""))
        .collect();
    let text = format!("{{ \"arti\": 2, \"network\": [{}] }}", many.join(","));
    assert_eq!(
        issues(&parse(&text)),
        [(code::NETWORK_TOO_MANY, Some("/network"))]
    );
}

#[test]
fn presentation_fields_are_checked_and_clamped() {
    let accent = |value: &str| parse(&format!("{{ \"arti\": 2, \"accent\": {value} }}"));
    assert_eq!(accent("\"#AbC\"").accent.as_deref(), Some("#abc"));
    assert_eq!(accent("\"#a1b2c3\"").accent.as_deref(), Some("#a1b2c3"));
    for ignored in [
        "\"red\"",
        "\"#abcd\"",
        "\"#ggg\"",
        "\"rgb(0,0,0)\"",
        "\"#abc;x\"",
    ] {
        let manifest = accent(ignored);
        assert_eq!(
            manifest.state,
            State::Valid,
            "anything else is ignored, not invalid"
        );
        assert_eq!(manifest.accent, None, "{ignored}");
    }
    ignored_with(r#"{ "arti": 2, "accent": 5 }"#, code::FIELD_INVALID);
    assert_eq!(parse(r#"{ "arti": 2, "icon": "no-such-icon" }"#).icon, None);
    assert_eq!(
        parse(r#"{ "arti": 2, "icon": "flame" }"#).icon.as_deref(),
        Some("flame")
    );
    // The names for common subjects are portable too (`spec/format.md`
    // §3).
    for icon in [
        "trend", "pie", "target", "flag", "bookmark", "pencil", "idea", "school", "pulse",
        "fitness", "travel", "gift", "key", "bell", "link", "paint", "camera", "news", "terminal",
        "work", "game", "food", "spark", "archive",
    ] {
        let manifest = parse(&format!(r#"{{ "arti": 2, "icon": "{icon}" }}"#));
        assert_eq!(manifest.icon.as_deref(), Some(icon), "{icon}");
    }
    ignored_with(r#"{ "arti": 2, "name": 5 }"#, code::FIELD_INVALID);
    ignored_with(
        &format!("{{ \"arti\": 2, \"name\": \"{}\" }}", "é".repeat(201)),
        code::FIELD_INVALID,
    );
    assert_eq!(
        parse(&format!(
            "{{ \"arti\": 2, \"name\": \"{}\" }}",
            "é".repeat(200)
        ))
        .state,
        State::Valid,
        "the name's cap counts characters"
    );
    ignored_with(
        &format!("{{ \"arti\": 2, \"desc\": \"{}\" }}", "d".repeat(2001)),
        code::FIELD_INVALID,
    );
    ignored_with(r#"{ "arti": 2, "tags": "daily" }"#, code::FIELD_INVALID);
    ignored_with(r#"{ "arti": 2, "tags": [1] }"#, code::FIELD_INVALID);
    let tags: Vec<String> = (0..33).map(|i| format!("\"t{i}\"")).collect();
    ignored_with(
        &format!("{{ \"arti\": 2, \"tags\": [{}] }}", tags.join(",")),
        code::FIELD_INVALID,
    );
    ignored_with(
        &format!("{{ \"arti\": 2, \"tags\": [\"{}\"] }}", "é".repeat(65)),
        code::FIELD_INVALID,
    );
    assert_eq!(
        parse(&format!(
            "{{ \"arti\": 2, \"tags\": [\"{}\"] }}",
            "ب".repeat(64)
        ))
        .state,
        State::Valid,
        "64 characters, not bytes: a two-byte script gets the room Latin does"
    );
    ignored_with(r#"{ "arti": 2, "sort": "size" }"#, code::FIELD_INVALID);
}

#[test]
fn withdrawn_fields_and_fields_that_do_not_apply_are_inert() {
    let manifest =
        parse(r#"{ "arti": 2, "views": [], "type": "app", "sort": "name", "network": [] }"#);
    assert_eq!(manifest.state, State::Valid);
    let codes = |app: bool| -> Vec<(String, String)> {
        manifest
            .issues_for(app)
            .into_iter()
            .map(|i| (i.code.to_owned(), i.at.unwrap_or_default()))
            .collect()
    };
    let inert = |at: &str| (code::FIELD_INERT.to_owned(), at.to_owned());
    assert_eq!(
        codes(true),
        [inert("/views"), inert("/type"), inert("/sort")]
    );
    assert_eq!(
        codes(false),
        [inert("/views"), inert("/type"), inert("/network")]
    );
    assert!(
        manifest
            .issues_for(true)
            .iter()
            .all(|i| i.severity == Severity::Advisory)
    );
}

#[test]
fn every_field_without_a_meaning_is_inert() {
    // `spec/format.md` §3: names this format gives no meaning, reported and
    // granted nothing.
    let manifest = parse(
        r#"{ "arti": 2, "type": "app", "data": ["a.json"], "live": ["a.json"], "protocol": 1,
             "include": ["../x"], "exclude": ["../x/y"], "views": [], "view": "./v.html" }"#,
    );
    assert_eq!(manifest.state, State::Valid);
    let at: Vec<String> = manifest
        .issues_for(true)
        .into_iter()
        .filter(|i| i.code == code::FIELD_INERT)
        .map(|i| i.at.unwrap_or_default())
        .collect();
    assert_eq!(
        at,
        [
            "/type",
            "/data",
            "/live",
            "/protocol",
            "/include",
            "/exclude",
            "/views",
            "/view"
        ]
    );
    ignored_with(
        r#"{ "arti": "1", "type": "app" }"#,
        code::VERSION_UNSUPPORTED,
    );
}

#[test]
fn a_pointer_escapes_slashes_and_tildes() {
    let manifest = parse(r#"{ "arti": 2, "schemas": { "a~/{b}.json": "s.json" } }"#);
    assert_eq!(
        manifest.issues[0].at.as_deref(),
        Some("/schemas/a~0~1{b}.json")
    );
}

#[test]
fn the_check_holds_for_the_examples_and_edge_cases() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/examples");
    // The manifests' examples, not the folder of run records' beside them.
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            super::check::any_bytes(&fs::read(path).unwrap());
        }
    }
    for text in [
        "",
        "{",
        "[]",
        r#"{"arti":1}"#,
        r#"{"arti":2,"schemas":{"**":"s.json"}}"#,
    ] {
        super::check::any_bytes(text.as_bytes());
    }
}

#[test]
fn an_agent_card_is_read_and_normalized_on_a_folder() {
    let manifest = parse(
        r#"{ "arti": 2, "name": "Bank import", "agent": {
             "fills": ["main:apps/budget/data/inbox", "other:notes/a.md"],
             "expect": "P31D", "where": "this-mac", "runner": "launchd script",
             "uses": ["Gmail"], "later": { "kept": true } } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let agent = manifest.agent.as_ref().unwrap();
    assert_eq!(agent.fills.len(), 2);
    assert_eq!(agent.expect.as_ref().unwrap().minutes, 31 * 24 * 60);
    assert_eq!(agent.place, Some(Place::ThisMac));
    let normalized = serde_json::Value::Object(manifest.normalized(false).unwrap());
    assert_eq!(
        normalized["agent"],
        json!({
            "fills": ["main:apps/budget/data/inbox", "other:notes/a.md"],
            "expect": "P31D", "where": "this-mac", "runner": "launchd script",
            "uses": ["Gmail"]
        }),
        "unknown members are left out"
    );
    let bare = parse(r#"{ "arti": 2, "agent": { "fills": ["main:apps/a/data"] } }"#);
    assert_eq!(
        serde_json::Value::Object(bare.normalized(false).unwrap())["agent"],
        json!({ "fills": ["main:apps/a/data"], "uses": [] }),
        "uses defaults to []; an agent without expect works on request"
    );
}

#[test]
fn a_fill_may_keep_an_expect_of_its_own() {
    let manifest = parse(
        r#"{ "arti": 2, "agent": { "expect": "PT1H", "fills": [
             "main:apps/a/data/status.json",
             { "ref": "main:apps/a/data/reports", "expect": "P1W", "later": 1 } ] } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let agent = manifest.agent.as_ref().unwrap();
    assert_eq!(agent.fills[0].expect, None);
    assert_eq!(
        agent.fills[0].expect(agent).unwrap().text,
        "PT1H",
        "the card's"
    );
    assert_eq!(agent.fills[1].expect(agent).unwrap().minutes, 7 * 24 * 60);
    assert_eq!(
        serde_json::Value::Object(manifest.normalized(false).unwrap())["agent"]["fills"],
        json!([
            "main:apps/a/data/status.json",
            { "ref": "main:apps/a/data/reports", "expect": "P1W" }
        ]),
        "a fill alone stays a Ref; unknown members are left out"
    );
    let plain = parse(r#"{ "arti": 2, "agent": { "fills": [{ "ref": "main:apps/a/data" }] } }"#);
    assert_eq!(
        serde_json::Value::Object(plain.normalized(false).unwrap())["agent"]["fills"],
        json!(["main:apps/a/data"]),
        "an object without its own expect is the Ref alone"
    );
}

#[test]
fn an_agent_card_on_an_app_is_inert() {
    let manifest = parse(r#"{ "arti": 2, "agent": { "fills": ["main:apps/a/data"] } }"#);
    assert_eq!(manifest.state, State::Valid);
    let inert: Vec<_> = manifest
        .issues_for(true)
        .into_iter()
        .map(|i| (i.code, i.severity, i.at))
        .collect();
    assert_eq!(
        inert,
        [(
            code::FIELD_INERT,
            Severity::Advisory,
            Some("/agent".to_owned())
        )]
    );
    assert!(manifest.issues_for(false).is_empty());
    assert!(!manifest.normalized(true).unwrap().contains_key("agent"));
}

#[test]
fn a_malformed_agent_card_makes_the_manifest_ignored() {
    for (text, code, at) in [
        (r#""me""#, code::FIELD_INVALID, "/agent"),
        (r#"{}"#, code::FIELD_INVALID, "/agent"),
        (r#"{ "fills": [] }"#, code::FIELD_INVALID, "/agent/fills"),
        (
            r#"{ "fills": "main:a" }"#,
            code::FIELD_INVALID,
            "/agent/fills",
        ),
        (
            r#"{ "fills": ["apps/a"] }"#,
            code::PATH_INVALID,
            "/agent/fills/0",
        ),
        (
            r#"{ "fills": ["main:a", "main:."] }"#,
            code::PATH_INVALID,
            "/agent/fills/1",
        ),
        (
            r#"{ "fills": ["main:../a"] }"#,
            code::PATH_INVALID,
            "/agent/fills/0",
        ),
        (
            r#"{ "fills": ["main:a/.hidden"] }"#,
            code::PATH_INVALID,
            "/agent/fills/0",
        ),
        (
            r#"{ "fills": ["Main:a"] }"#,
            code::PATH_INVALID,
            "/agent/fills/0",
        ),
        (r#"{ "fills": [7] }"#, code::PATH_INVALID, "/agent/fills/0"),
        (
            r#"{ "fills": [{ "expect": "P1D" }] }"#,
            code::PATH_INVALID,
            "/agent/fills/0/ref",
        ),
        (
            r#"{ "fills": [{ "ref": "main:." }] }"#,
            code::PATH_INVALID,
            "/agent/fills/0/ref",
        ),
        (
            r#"{ "fills": ["main:a", { "ref": "main:b", "expect": "P1M" }] }"#,
            code::FIELD_INVALID,
            "/agent/fills/1/expect",
        ),
        (
            r#"{ "fills": ["main:a"], "expect": "P1M" }"#,
            code::FIELD_INVALID,
            "/agent/expect",
        ),
        (
            r#"{ "fills": ["main:a"], "expect": 60 }"#,
            code::FIELD_INVALID,
            "/agent/expect",
        ),
        (
            r#"{ "fills": ["main:a"], "where": "Cloud" }"#,
            code::FIELD_INVALID,
            "/agent/where",
        ),
        (
            r#"{ "fills": ["main:a"], "uses": "Gmail" }"#,
            code::FIELD_INVALID,
            "/agent/uses",
        ),
        (
            r#"{ "fills": ["main:a"], "runner": 1 }"#,
            code::FIELD_INVALID,
            "/agent/runner",
        ),
    ] {
        let text = format!(r#"{{ "arti": 2, "agent": {text} }}"#);
        let manifest = parse(&text);
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert_eq!(issues(&manifest), [(code, Some(at))], "{text}");
        assert!(manifest.agent.is_none(), "{text}");
    }
    ignored_with(
        r#"{ "arti": 2, "agent": { "fills": ["main:a"], "fills": ["main:b"] } }"#,
        code::JSON_INVALID,
    );
}

#[test]
fn an_agent_card_keeps_its_bounds() {
    let refs = |n: usize| {
        (0..n)
            .map(|i| format!("\"main:a/{i}\""))
            .collect::<Vec<_>>()
    };
    let words = |n: usize, len: usize| {
        (0..n)
            .map(|_| format!("\"{}\"", "u".repeat(len)))
            .collect::<Vec<_>>()
    };
    let card = |members: String| parse(&format!(r#"{{ "arti": 2, "agent": {{ {members} }} }}"#));
    let fills = |n| format!(r#""fills": [{}]"#, refs(n).join(", "));
    assert_eq!(card(fills(32)).state, State::Valid);
    assert_eq!(
        issues(&card(fills(33))),
        [(code::FIELD_INVALID, Some("/agent/fills"))]
    );
    let uses = |n, len| {
        format!(
            r#""fills": ["main:a"], "uses": [{}]"#,
            words(n, len).join(", ")
        )
    };
    assert_eq!(card(uses(32, 64)).state, State::Valid);
    assert_eq!(
        issues(&card(uses(33, 1))),
        [(code::FIELD_INVALID, Some("/agent/uses"))]
    );
    assert_eq!(
        issues(&card(uses(1, 65))),
        [(code::FIELD_INVALID, Some("/agent/uses"))]
    );
    let arabic = |len| format!(r#""fills": ["main:a"], "uses": ["{}"]"#, "ب".repeat(len));
    assert_eq!(
        card(arabic(64)).state,
        State::Valid,
        "64 characters, not bytes"
    );
    assert_eq!(
        issues(&card(arabic(65))),
        [(code::FIELD_INVALID, Some("/agent/uses"))]
    );
    let runner = |len| format!(r#""fills": ["main:a"], "runner": "{}""#, "é".repeat(len));
    assert_eq!(
        card(runner(200)).state,
        State::Valid,
        "200 characters, not bytes"
    );
    assert_eq!(
        issues(&card(runner(201))),
        [(code::FIELD_INVALID, Some("/agent/runner"))]
    );
}

#[test]
fn the_contract_guides_card_is_a_valid_card() {
    let guide = crate::guest::GUIDE;
    let section = &guide[guide.find("## An agent that fills an app").unwrap()..];
    let start = section.find("```json\n").unwrap() + "```json\n".len();
    let end = start + section[start..].find("```").unwrap();
    let manifest = parse(&section[start..end]);
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let agent = manifest.agent.as_ref().unwrap();
    assert_eq!(agent.fills.len(), 1);
    assert_eq!(agent.expect.as_ref().unwrap().minutes, 24 * 60);
    assert!(manifest.issues_for(false).is_empty());
}

#[test]
fn the_contract_guides_manifest_is_valid_and_all_of_it_applies_to_an_app() {
    let guide = crate::guest::GUIDE;
    let section = &guide[guide.find("## The manifest").unwrap()..];
    let start = section.find("```json\n").unwrap() + "```json\n".len();
    let end = start + section[start..].find("```").unwrap();
    let manifest = parse(&section[start..end]);
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    assert!(manifest.issues_for(true).is_empty());
    let normalized = manifest.normalized(true).unwrap();
    assert_eq!(normalized["icon"], "book", "one of the portable names");
    assert_eq!(manifest.schemas.len(), 2);
}

#[test]
fn folder_requests_are_read_in_name_order_and_grant_nothing() {
    let manifest = parse(
        r#"{ "arti": 2, "folders": {
             "notes": { "write": false, "more": 1 },
             "labs": { "desc": "The labs to show", "suggest": "main:apps", "write": true }
           } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let names: Vec<&str> = manifest.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["labs", "notes"]);
    assert_eq!(
        serde_json::Value::Object(manifest.normalized(true).unwrap())["folders"],
        json!([
            { "name": "labs", "desc": "The labs to show", "suggest": "main:apps", "write": true },
            { "name": "notes" }
        ]),
        "a member this format gives no meaning is left out"
    );
    let unclear = parse(r#"{ "arti": 2, "folders": { "notes": { "write": "yes" } } }"#);
    assert_eq!(unclear.state, State::Ignored);
    assert_eq!(unclear.issues[0].code, code::FIELD_INVALID);
    assert!(
        parse(r#"{ "arti": 2 }"#)
            .normalized(true)
            .unwrap()
            .get("folders")
            .is_none(),
        "absent when it asks for none"
    );
}

/// A path in the manifest stays in the app's own `data/`: any other
/// database is the user's to choose.
#[test]
fn a_database_request_names_a_file_of_the_app_s_own_or_asks_for_one() {
    for (request, code) in [
        (json!({ "file": "../ledger.db" }), code::PATH_INVALID),
        (json!({ "file": "/ledger.db" }), code::PATH_INVALID),
        (json!({ "file": ".ledger.db" }), code::PATH_INVALID),
        (json!({ "suggest": "ledger.db" }), code::PATH_INVALID),
        (
            json!({ "file": "a.db", "suggest": "main:lab/a.db" }),
            code::FIELD_INVALID,
        ),
        (json!("a.db"), code::FIELD_INVALID),
    ] {
        let text = json!({ "arti": 2, "databases": { "ledger": request } }).to_string();
        ignored_with(&text, code);
    }
    let twice = r#"{ "arti": 2, "databases": { "a": {}, "a": { "file": "a.db" } } }"#;
    ignored_with(twice, code::JSON_INVALID);
}

#[test]
fn folders_on_a_folder_are_inert() {
    let manifest = parse(r#"{ "arti": 2, "folders": { "labs": {} } }"#);
    assert!(
        manifest
            .issues_for(false)
            .iter()
            .any(|i| i.code == code::FIELD_INERT && i.at.as_deref() == Some("/folders"))
    );
    assert!(manifest.normalized(false).unwrap().get("folders").is_none());
    assert!(manifest.issues_for(true).is_empty());
}

#[test]
fn a_folder_request_that_breaks_the_format_ignores_the_manifest() {
    for name in [
        "Labs",
        "1labs",
        "-labs",
        "la bs",
        "labs_2",
        "",
        &"a".repeat(33),
    ] {
        ignored_with(
            &json!({ "arti": 2, "folders": { name: {} } }).to_string(),
            code::FIELD_INVALID,
        );
    }
    for name in ["a", "labs-2", &"a".repeat(32)] {
        let text = json!({ "arti": 2, "folders": { name: {} } }).to_string();
        assert_eq!(parse(&text).state, State::Valid, "{name}");
    }
    ignored_with(r#"{ "arti": 2, "folders": [] }"#, code::FIELD_INVALID);
    ignored_with(
        r#"{ "arti": 2, "folders": { "labs": "main:apps" } }"#,
        code::FIELD_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "folders": { "labs": { "desc": 5 } } }"#,
        code::FIELD_INVALID,
    );
    let long = json!({ "arti": 2, "folders": { "labs": { "desc": "d".repeat(201) } } });
    ignored_with(&long.to_string(), code::FIELD_INVALID);
    for suggest in [
        "../apps",
        "apps",
        "main:.",
        "main:/apps",
        "main:.hidden",
        "",
    ] {
        let text = json!({ "arti": 2, "folders": { "labs": { "suggest": suggest } } });
        ignored_with(&text.to_string(), code::PATH_INVALID);
    }
    ignored_with(
        r#"{ "arti": 2, "folders": { "labs": {}, "labs": {} } }"#,
        code::JSON_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "folders": { "labs": { "desc": "a", "desc": "b" } } }"#,
        code::JSON_INVALID,
    );
}

#[test]
fn a_folder_request_s_issue_points_at_it() {
    let manifest =
        parse(r#"{ "arti": 2, "folders": { "ok": {}, "Bad/Name": {}, "x": { "suggest": 5 } } }"#);
    assert_eq!(
        issues(&manifest),
        [
            (code::FIELD_INVALID, Some("/folders/Bad~1Name")),
            (code::PATH_INVALID, Some("/folders/x/suggest")),
        ]
    );
}

#[test]
fn at_most_folders_max_requests() {
    let requests = |count: u64| {
        let members: serde_json::Map<String, serde_json::Value> =
            (0..count).map(|i| (format!("f{i}"), json!({}))).collect();
        json!({ "arti": 2, "folders": members }).to_string()
    };
    assert_eq!(parse(&requests(FOLDERS_MAX)).state, State::Valid);
    ignored_with(&requests(FOLDERS_MAX + 1), code::FOLDERS_TOO_MANY);
}

/// `keys` (`spec/format.md` §3.9): each request names one of the app's
/// own hosts and may say why; it is normalized in name order, and inert
/// on a folder.
#[test]
fn a_key_request_names_one_of_the_apps_own_hosts() {
    let manifest = parse(
        r#"{ "arti": 2, "network": ["api.example.com", "b.example.org"],
             "keys": { "summaries": { "host": "api.example.com", "desc": "To summarize", "later": 1 },
                       "maps": { "host": "b.example.org" } } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let normalized = manifest.normalized(true).unwrap();
    assert_eq!(
        normalized["keys"],
        json!([
            { "name": "maps", "host": "b.example.org" },
            { "name": "summaries", "host": "api.example.com", "desc": "To summarize" },
        ])
    );
    assert!(!manifest.normalized(false).unwrap().contains_key("keys"));
    assert_eq!(
        issues(&Manifest {
            issues: manifest.issues_for(false),
            ..manifest.clone()
        }),
        [
            (code::FIELD_INERT, Some("/network")),
            (code::FIELD_INERT, Some("/keys"))
        ]
    );
    // The member may come before `network`: the host is judged once every
    // member is read.
    let first = parse(
        r#"{ "arti": 2, "keys": { "k": { "host": "api.example.com" } }, "network": ["api.example.com"] }"#,
    );
    assert_eq!(first.state, State::Valid, "{:?}", first.issues);
}

#[test]
fn a_key_request_that_breaks_the_format_makes_the_manifest_ignored() {
    let at = |text: &str| {
        let manifest = parse(text);
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert!(manifest.keys.is_empty());
        issues(&manifest)
            .into_iter()
            .map(|(code, at)| (code, at.map(str::to_owned)))
            .collect::<Vec<_>>()
    };
    let invalid = |pointer: &str| vec![(code::FIELD_INVALID, Some(pointer.to_owned()))];
    assert_eq!(
        at(r#"{ "arti": 2, "network": ["a.example"], "keys": { "k": { "host": "b.example" } } }"#),
        invalid("/keys/k/host"),
        "a key adds no reach: its host is one of network's"
    );
    assert_eq!(
        at(r#"{ "arti": 2, "keys": { "k": { "host": "a.example" } } }"#),
        invalid("/keys/k/host")
    );
    assert_eq!(
        at(r#"{ "arti": 2, "network": ["a.example"], "keys": { "k": {} } }"#),
        invalid("/keys/k"),
        "a host is required"
    );
    for host in [
        json!("https://a.example"),
        json!("A.example"),
        json!("*.example"),
        json!(5),
    ] {
        let text =
            json!({ "arti": 2, "network": ["a.example"], "keys": { "k": { "host": host } } });
        assert_eq!(at(&text.to_string()), invalid("/keys/k/host"), "{host}");
    }
    assert_eq!(
        at(
            r#"{ "arti": 2, "network": ["a.example"], "keys": { "Bad": { "host": "a.example" } } }"#
        ),
        invalid("/keys/Bad")
    );
    assert_eq!(
        at(r#"{ "arti": 2, "network": ["a.example"], "keys": { "k": "a.example" } }"#),
        invalid("/keys/k")
    );
    assert_eq!(at(r#"{ "arti": 2, "keys": [] }"#), invalid("/keys"));
    let long = json!({ "arti": 2, "network": ["a.example"],
        "keys": { "k": { "host": "a.example", "desc": "d".repeat(201) } } });
    assert_eq!(at(&long.to_string()), invalid("/keys/k/desc"));
    ignored_with(
        r#"{ "arti": 2, "network": ["a.example"], "keys": { "k": { "host": "a.example" }, "k": { "host": "a.example" } } }"#,
        code::JSON_INVALID,
    );
    ignored_with(
        r#"{ "arti": 2, "network": ["a.example"], "keys": { "k": { "host": "a.example", "host": "a.example" } } }"#,
        code::JSON_INVALID,
    );
}

#[test]
fn at_most_keys_max_per_app_requests() {
    let requests = |count: u64| {
        let members: serde_json::Map<String, serde_json::Value> = (0..count)
            .map(|i| (format!("k{i}"), json!({ "host": "a.example" })))
            .collect();
        json!({ "arti": 2, "network": ["a.example"], "keys": members }).to_string()
    };
    assert_eq!(parse(&requests(KEYS_MAX_PER_APP)).state, State::Valid);
    ignored_with(&requests(KEYS_MAX_PER_APP + 1), code::KEYS_TOO_MANY);
}

#[test]
fn a_tile_names_a_json_file_in_data_and_two_pointers() {
    let manifest = parse(r#"{ "arti": 2, "tile": { "file": "status.json" } }"#);
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let tile = manifest.tile.as_ref().unwrap();
    assert_eq!(
        (tile.file.as_str(), tile.line.as_str(), tile.count.as_str()),
        ("status.json", "/line", "/count")
    );
    let manifest = parse(
        r#"{ "arti": 2, "tile": { "file": "books/Now.JSON", "line": "/a~1b/0/~0", "count": "",
             "later": true } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let normalized = manifest.normalized(true).unwrap();
    assert_eq!(
        normalized["tile"],
        json!({ "file": "books/Now.JSON", "line": "/a~1b/0/~0", "count": "" })
    );
    assert_eq!(manifest.tile.as_ref().unwrap().shape, None);
    // On a folder a tile is inert, and left out.
    assert!(!manifest.normalized(false).unwrap().contains_key("tile"));
    assert_eq!(
        issues(&Manifest {
            issues: manifest.issues_for(false),
            ..manifest.clone()
        }),
        [(code::FIELD_INERT, Some("/tile"))]
    );
    assert_eq!(manifest.issues_for(true), []);
}

#[test]
fn a_tile_names_the_shape_its_values_are_drawn_in() {
    let tile = |text: &str| {
        let manifest = parse(&format!(
            r#"{{ "arti": 2, "tile": {{ "file": "now.json", {text} }} }}"#
        ));
        assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
        assert_eq!(manifest.issues, [], "{text}");
        manifest.normalized(true).unwrap()["tile"].clone()
    };
    assert_eq!(
        tile(r#""shape": "rings""#),
        json!({ "file": "now.json", "line": "/line", "count": "/count",
                "shape": "rings", "values": "/values" })
    );
    assert_eq!(
        tile(r#""shape": "bars", "values": "/week/0""#)["values"],
        "/week/0"
    );
    // A name this format does not know leaves the app its glyph, and the
    // app writable, as an unknown icon does; so do values without a shape.
    for text in [r#""shape": "sculpture""#, r#""values": "/week""#] {
        assert_eq!(
            tile(text),
            json!({ "file": "now.json", "line": "/line", "count": "/count" }),
            "{text}"
        );
    }
    let names: Vec<&str> = ICON_SHAPES.iter().map(|shape| shape.name).collect();
    assert!(names.is_sorted(), "{names:?}");
}

/// The specification's table and the authoring guide's say what each shape
/// draws, and how many values of it, as the core draws them.
#[test]
fn the_documents_name_every_shape_and_how_much_it_draws() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for document in ["spec/format.md", "core/src/guest/guide.md"] {
        let text = std::fs::read_to_string(repo.join(document)).unwrap();
        let rows: Vec<(String, String)> = text
            .lines()
            .map(str::trim)
            .filter_map(|line| {
                let cells: Vec<&str> = line.trim_matches('|').split(" | ").map(str::trim).collect();
                let name = cells[0].strip_prefix('`')?.strip_suffix('`')?;
                let most = cells.last()?.parse::<usize>().ok()?;
                (cells.len() == 4).then(|| (name.to_owned(), most.to_string()))
            })
            .collect();
        let drawn: Vec<(String, String)> = ICON_SHAPES
            .iter()
            .map(|shape| (shape.name.to_owned(), shape.most.to_string()))
            .collect();
        assert_eq!(rows, drawn, "{document}");
        for shape in ICON_SHAPES.iter().filter(|shape| shape.least < 0) {
            assert!(
                text.contains(&format!("-1 in `{}`", shape.name))
                    || text.contains("from -1 to 1, up or down from the middle"),
                "{document}: {} draws below 0",
                shape.name
            );
        }
    }
}

/// An icon is no reason to lock an app: a drawing that cannot be drawn is
/// left out, and the manifest says where it goes wrong.
#[test]
fn a_drawing_that_cannot_be_drawn_leaves_the_app_writable() {
    let manifest = parse(
        r#"{ "arti": 2, "tile": { "file": "now.json" }, "drawing": [
             { "d": "m64 45v-16", "line": 10, "value": 0 }, { "d": "M9 9h9z", "light": "dim" } ] }"#,
    );
    assert_eq!(manifest.issues_for(true), []);
    let normalized = manifest.normalized(true).unwrap();
    assert_eq!(
        normalized["drawing"],
        json!([
            { "d": "M 64 45 L 64 29", "line": 10.0, "light": "lit", "value": 0 },
            { "d": "M 9 9 L 18 9 Z", "light": "dim" }
        ])
    );
    assert_eq!(normalized["tile"]["values"], "/values");
    // On a folder it is inert, and left out.
    assert_eq!(manifest.issues_for(false)[0].code, code::FIELD_INERT);
    assert!(!manifest.normalized(false).unwrap().contains_key("drawing"));

    let broken = parse(r#"{ "arti": 2, "name": "Kept", "drawing": [{ "d": "<svg/>" }] }"#);
    assert_eq!(broken.state, State::Valid);
    let issue = &broken.issues[0];
    assert_eq!(
        (issue.code, issue.severity),
        (code::DRAWING_INVALID, Severity::Advisory)
    );
    assert_eq!(issue.at.as_deref(), Some("/drawing/0/d"));
    assert!(!broken.normalized(true).unwrap().contains_key("drawing"));
}

#[test]
fn a_tile_that_breaks_the_format_ignores_the_manifest() {
    for (text, code, at) in [
        (
            r#""tile": { "file": "now.json", "shape": 5 }"#,
            code::FIELD_INVALID,
            "/tile/shape",
        ),
        (
            r#""tile": { "file": "now.json", "shape": "bars", "values": "week" }"#,
            code::FIELD_INVALID,
            "/tile/values",
        ),
        (r#""tile": "status.json""#, code::FIELD_INVALID, "/tile"),
        (r#""tile": {}"#, code::FIELD_INVALID, "/tile"),
        (
            r#""tile": { "line": "/line" }"#,
            code::FIELD_INVALID,
            "/tile",
        ),
        (r#""tile": { "file": 5 }"#, code::PATH_INVALID, "/tile/file"),
        (
            r#""tile": { "file": "" }"#,
            code::PATH_INVALID,
            "/tile/file",
        ),
        (
            r#""tile": { "file": "../status.json" }"#,
            code::PATH_INVALID,
            "/tile/file",
        ),
        (
            r#""tile": { "file": "/status.json" }"#,
            code::PATH_INVALID,
            "/tile/file",
        ),
        (
            r#""tile": { "file": ".status.json" }"#,
            code::PATH_INVALID,
            "/tile/file",
        ),
        (
            r#""tile": { "file": "status.txt" }"#,
            code::FIELD_INVALID,
            "/tile/file",
        ),
        (
            r#""tile": { "file": "status" }"#,
            code::FIELD_INVALID,
            "/tile/file",
        ),
        (
            r#""tile": { "file": "s.json", "line": "line" }"#,
            code::FIELD_INVALID,
            "/tile/line",
        ),
        (
            r#""tile": { "file": "s.json", "line": 3 }"#,
            code::FIELD_INVALID,
            "/tile/line",
        ),
        (
            r#""tile": { "file": "s.json", "count": "/a~2" }"#,
            code::FIELD_INVALID,
            "/tile/count",
        ),
        (
            r#""tile": { "file": "s.json", "count": "/a~" }"#,
            code::FIELD_INVALID,
            "/tile/count",
        ),
        (
            r#""tile": { "file": "a.json", "file": "b.json" }"#,
            code::JSON_INVALID,
            "/tile",
        ),
    ] {
        let manifest = parse(&format!(r#"{{ "arti": 2, {text} }}"#));
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert_eq!(issues(&manifest), [(code, Some(at))], "{text}");
        assert!(manifest.tile.is_none(), "{text}");
    }
    let long = format!("/{}", "a".repeat(256));
    ignored_with(
        &json!({ "arti": 2, "tile": { "file": "s.json", "line": long } }).to_string(),
        code::FIELD_INVALID,
    );
    let fits = format!("/{}", "a".repeat(255));
    let manifest =
        parse(&json!({ "arti": 2, "tile": { "file": "s.json", "line": fits } }).to_string());
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
}

#[test]
fn an_outbox_and_what_waits_name_their_files_in_data() {
    let manifest = parse(
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" },
             "waiting": { "file": "state/waiting.json" } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let normalized = manifest.normalized(true).unwrap();
    assert_eq!(
        normalized["outbox"],
        json!({ "folder": "outbox", "receipts": "receipts.json" })
    );
    assert_eq!(
        normalized["waiting"],
        json!({ "file": "state/waiting.json" })
    );
    let on_a_folder = manifest.normalized(false).unwrap();
    assert!(!on_a_folder.contains_key("outbox") && !on_a_folder.contains_key("waiting"));
    assert_eq!(
        manifest
            .issues_for(false)
            .iter()
            .map(|i| (i.code, i.at.as_deref()))
            .collect::<Vec<_>>(),
        [
            (code::FIELD_INERT, Some("/outbox")),
            (code::FIELD_INERT, Some("/waiting"))
        ]
    );
    // Each stands without the other, and receipts are optional.
    let alone = parse(r#"{ "arti": 2, "outbox": { "folder": "asks/out" } }"#);
    assert_eq!(alone.state, State::Valid, "{:?}", alone.issues);
    assert_eq!(
        alone.normalized(true).unwrap()["outbox"],
        json!({ "folder": "asks/out" })
    );
    let waits = parse(r#"{ "arti": 2, "waiting": { "file": "waiting.json" } }"#);
    assert_eq!(waits.state, State::Valid, "{:?}", waits.issues);
    assert!(!waits.waiting.unwrap().window);
}

#[test]
fn an_outbox_holds_its_files_and_nothing_else() {
    let manifest = parse(r#"{ "arti": 2, "outbox": { "folder": "asks/out" } }"#);
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    for stray in [
        "asks/out",
        "asks/out/notes.txt",
        "asks/out/a-1.json/x.txt",
        "asks/out/sub/m-1.json",
        "ASKS/Out/sub/m-1.json",
    ] {
        assert!(manifest.stray_in_outbox(stray), "{stray}");
    }
    for file in [
        "asks/out/m-1.json",
        "asks/out/M-1.JSON",
        "asks/outer/x.txt",
        "asks/x.txt",
        "board.json",
    ] {
        assert!(!manifest.stray_in_outbox(file), "{file}");
    }
    assert!(!parse(r#"{ "arti": 2 }"#).stray_in_outbox("outbox/x.txt"));
}

#[test]
fn an_app_may_say_that_only_a_window_answers_it() {
    let manifest = parse(
        r#"{ "arti": 2, "outbox": { "folder": "outbox" },
             "waiting": { "file": "waiting.json", "answers": "window" } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    assert!(manifest.waiting.as_ref().unwrap().window);
    assert_eq!(
        manifest.normalized(true).unwrap()["waiting"],
        json!({ "file": "waiting.json", "answers": "window" })
    );
    // A value the format does not know lifts nothing: the manifest is
    // ignored, and the app is read-only.
    for answers in [
        r#""windows""#,
        r#""Window""#,
        r#""anyone""#,
        r#""""#,
        "true",
        "null",
        r#"["window"]"#,
    ] {
        let text = format!(
            r#"{{ "arti": 2, "waiting": {{ "file": "waiting.json", "answers": {answers} }} }}"#
        );
        let manifest = parse(&text);
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert_eq!(
            issues(&manifest),
            [(code::FIELD_INVALID, Some("/waiting/answers"))],
            "{text}"
        );
    }
    let twice = parse(
        r#"{ "arti": 2, "waiting": { "file": "w.json", "answers": "window", "answers": "window" } }"#,
    );
    assert_eq!(twice.state, State::Ignored);
    assert_eq!(issues(&twice), [(code::JSON_INVALID, Some("/waiting"))]);
}

#[test]
fn a_shape_applies_to_the_files_the_manifest_names_in_any_spelling() {
    use crate::shape::Shape;
    let manifest = parse(
        r#"{ "arti": 2, "outbox": { "folder": "Asks/Out", "receipts": "receipts.json" },
             "waiting": { "file": "state/waiting.json" } }"#,
    );
    for (rel, shape) in [
        ("Asks/Out/m-1.json", Some(Shape::Outbox)),
        ("asks/out/M-1.JSON", Some(Shape::Outbox)),
        ("Asks/Out/drafts/m-1.json", None),
        ("Asks/Out/notes.md", None),
        ("Asks/Out", None),
        ("Asks/m-1.json", None),
        ("other/Asks/Out/m-1.json", None),
        ("m-1.json", None),
        ("receipts.json", Some(Shape::Receipts)),
        ("RECEIPTS.json", Some(Shape::Receipts)),
        ("state/receipts.json", None),
        ("state/waiting.json", Some(Shape::Waiting)),
        ("State/Waiting.Json", Some(Shape::Waiting)),
        ("waiting.json", None),
    ] {
        assert_eq!(manifest.shape_for(rel), shape, "{rel}");
    }
    assert_eq!(parse(r#"{ "arti": 2 }"#).shape_for("outbox/m-1.json"), None);
    assert_eq!(Manifest::absent().shape_for("receipts.json"), None);
}

#[test]
fn an_outbox_or_a_waiting_file_that_breaks_the_format_ignores_the_manifest() {
    for (text, code, at) in [
        (r#""outbox": []"#, code::FIELD_INVALID, "/outbox"),
        (r#""outbox": {}"#, code::FIELD_INVALID, "/outbox"),
        (
            r#""outbox": { "receipts": "receipts.json" }"#,
            code::FIELD_INVALID,
            "/outbox",
        ),
        (
            r#""outbox": { "folder": "a\\b" }"#,
            code::PATH_INVALID,
            "/outbox/folder",
        ),
        (
            r#""outbox": { "folder": "out/" }"#,
            code::PATH_INVALID,
            "/outbox/folder",
        ),
        (
            r#""outbox": { "folder": "out", "receipts": "../r.json" }"#,
            code::PATH_INVALID,
            "/outbox/receipts",
        ),
        (
            r#""outbox": { "folder": "out", "receipts": "receipts.md" }"#,
            code::FIELD_INVALID,
            "/outbox/receipts",
        ),
        (
            r#""outbox": { "folder": "out", "folder": "other" }"#,
            code::JSON_INVALID,
            "/outbox",
        ),
        (r#""waiting": true"#, code::FIELD_INVALID, "/waiting"),
        (r#""waiting": {}"#, code::FIELD_INVALID, "/waiting"),
        (
            r#""waiting": { "file": "waiting" }"#,
            code::FIELD_INVALID,
            "/waiting/file",
        ),
        (
            r#""waiting": { "file": ".waiting.json" }"#,
            code::PATH_INVALID,
            "/waiting/file",
        ),
        // One file never has two shapes.
        (
            r#""outbox": { "folder": "out", "receipts": "out/receipts.json" }"#,
            code::FIELD_INVALID,
            "/outbox/receipts",
        ),
        (
            r#""outbox": { "folder": "Out", "receipts": "out/deep/r.json" }"#,
            code::FIELD_INVALID,
            "/outbox/receipts",
        ),
        (
            r#""waiting": { "file": "OUT/w.json" }, "outbox": { "folder": "out" }"#,
            code::FIELD_INVALID,
            "/waiting/file",
        ),
        (
            r#""outbox": { "folder": "out", "receipts": "r.json" }, "waiting": { "file": "R.JSON" }"#,
            code::FIELD_INVALID,
            "/waiting/file",
        ),
    ] {
        let manifest = parse(&format!(r#"{{ "arti": 2, {text} }}"#));
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert_eq!(issues(&manifest), [(code, Some(at))], "{text}");
        assert!(
            manifest.outbox.is_none() && manifest.waiting.is_none(),
            "{text}"
        );
    }
    // A folder whose name only begins like the outbox's is outside it.
    let beside = parse(
        r#"{ "arti": 2, "outbox": { "folder": "out", "receipts": "outer/r.json" },
             "waiting": { "file": "out.json" } }"#,
    );
    assert_eq!(beside.state, State::Valid, "{:?}", beside.issues);
}

#[test]
fn an_inbox_names_one_folder_in_data_and_what_it_takes() {
    let manifest = parse(
        r#"{ "arti": 2, "inbox": { "folder": "inbox", "ext": "md", "desc": "Something to do",
             "from": "anyone" } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    let inbox = manifest.inbox.clone().unwrap();
    assert_eq!(
        (inbox.folder, inbox.ext, inbox.desc.as_deref()),
        (rel("inbox"), "md", Some("Something to do"))
    );
    assert_eq!(
        manifest.normalized(true).unwrap()["inbox"],
        json!({ "folder": "inbox", "ext": "md", "desc": "Something to do" }),
        "a member this format gives no meaning is left out"
    );
    // On a folder it is inert, as every app field is.
    assert!(!manifest.normalized(false).unwrap().contains_key("inbox"));
    assert_eq!(
        manifest
            .issues_for(false)
            .iter()
            .map(|i| (i.code, i.at.as_deref()))
            .collect::<Vec<_>>(),
        [(code::FIELD_INERT, Some("/inbox"))]
    );
    // Without `ext` it takes text files, and `desc` is optional.
    let plain = parse(r#"{ "arti": 2, "inbox": { "folder": "Notes to file" } }"#);
    assert_eq!(plain.state, State::Valid, "{:?}", plain.issues);
    assert_eq!(
        plain.normalized(true).unwrap()["inbox"],
        json!({ "folder": "Notes to file", "ext": "txt" })
    );
    // Beside an outbox whose folder is another, and a desc of 200
    // characters.
    let beside = parse(
        &json!({ "arti": 2, "outbox": { "folder": "inbox-out" },
                 "inbox": { "folder": "inbox", "desc": "a".repeat(200) } })
        .to_string(),
    );
    assert_eq!(beside.state, State::Valid, "{:?}", beside.issues);
}

#[test]
fn an_inbox_that_breaks_the_format_ignores_the_manifest() {
    let long = "a".repeat(201);
    for (text, code, at) in [
        (
            r#""inbox": "inbox""#.to_owned(),
            code::FIELD_INVALID,
            "/inbox",
        ),
        (r#""inbox": {}"#.to_owned(), code::FIELD_INVALID, "/inbox"),
        (
            r#""inbox": { "desc": "Something to do" }"#.to_owned(),
            code::FIELD_INVALID,
            "/inbox",
        ),
        (
            r#""inbox": { "folder": "../inbox" }"#.to_owned(),
            code::PATH_INVALID,
            "/inbox/folder",
        ),
        (
            r#""inbox": { "folder": ".inbox" }"#.to_owned(),
            code::PATH_INVALID,
            "/inbox/folder",
        ),
        (
            r#""inbox": { "folder": "" }"#.to_owned(),
            code::PATH_INVALID,
            "/inbox/folder",
        ),
        // One segment, so the folder lies directly in `data/`.
        (
            r#""inbox": { "folder": "in/box" }"#.to_owned(),
            code::FIELD_INVALID,
            "/inbox/folder",
        ),
        (
            r#""inbox": { "folder": "inbox", "ext": "json" }"#.to_owned(),
            code::FIELD_INVALID,
            "/inbox/ext",
        ),
        (
            r#""inbox": { "folder": "inbox", "ext": "TXT" }"#.to_owned(),
            code::FIELD_INVALID,
            "/inbox/ext",
        ),
        (
            r#""inbox": { "folder": "inbox", "desc": 3 }"#.to_owned(),
            code::FIELD_INVALID,
            "/inbox/desc",
        ),
        (
            format!(r#""inbox": {{ "folder": "inbox", "desc": "{long}" }}"#),
            code::FIELD_INVALID,
            "/inbox/desc",
        ),
        (
            r#""inbox": { "folder": "inbox", "folder": "other" }"#.to_owned(),
            code::JSON_INVALID,
            "/inbox",
        ),
        // A text file in the outbox folder is no outbox file.
        (
            r#""outbox": { "folder": "Asks" }, "inbox": { "folder": "asks" }"#.to_owned(),
            code::FIELD_INVALID,
            "/inbox/folder",
        ),
    ] {
        let manifest = parse(&format!(r#"{{ "arti": 2, {text} }}"#));
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert_eq!(issues(&manifest), [(code, Some(at))], "{text}");
        assert!(manifest.inbox.is_none(), "{text}");
    }
}

#[test]
fn a_list_request_is_read_and_normalized_on_an_app_and_grants_nothing() {
    let manifest = parse(
        r#"{ "arti": 2, "catalog": {
             "agents": { "desc": "a list this format does not know" },
             "waiting": { "desc": "The questions to show on one page", "write": true }
           } }"#,
    );
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
    assert_eq!(
        manifest.catalog.len(),
        1,
        "a list it does not know is ignored"
    );
    assert_eq!(manifest.catalog[0].name, "waiting");
    assert_eq!(
        serde_json::Value::Object(manifest.normalized(true).unwrap())["catalog"],
        json!({ "waiting": { "desc": "The questions to show on one page" } }),
        "a member this format gives no meaning is left out"
    );
    assert!(manifest.issues_for(true).is_empty());
    // On a folder it is inert, as every app field is.
    assert!(manifest.normalized(false).unwrap().get("catalog").is_none());
    assert!(
        manifest
            .issues_for(false)
            .iter()
            .any(|i| i.code == code::FIELD_INERT && i.at.as_deref() == Some("/catalog"))
    );
    // A request with nothing in it asks; a catalog with none asks for none.
    let bare = parse(r#"{ "arti": 2, "catalog": { "waiting": {} } }"#);
    assert_eq!(
        serde_json::Value::Object(bare.normalized(true).unwrap())["catalog"],
        json!({ "waiting": {} })
    );
    let none = parse(r#"{ "arti": 2, "catalog": {} }"#);
    assert_eq!(none.state, State::Valid);
    assert!(none.catalog.is_empty());
    assert!(none.normalized(true).unwrap().get("catalog").is_none());
}

#[test]
fn a_list_request_that_breaks_the_format_ignores_the_manifest() {
    let long = "x".repeat(201);
    for (text, code, at) in [
        (
            r#"{ "arti": 2, "catalog": ["waiting"] }"#.to_owned(),
            code::FIELD_INVALID,
            "/catalog",
        ),
        (
            r#"{ "arti": 2, "catalog": { "waiting": true } }"#.to_owned(),
            code::FIELD_INVALID,
            "/catalog/waiting",
        ),
        (
            r#"{ "arti": 2, "catalog": { "waiting": { "desc": 3 } } }"#.to_owned(),
            code::FIELD_INVALID,
            "/catalog/waiting/desc",
        ),
        (
            format!(r#"{{ "arti": 2, "catalog": {{ "waiting": {{ "desc": "{long}" }} }} }}"#),
            code::FIELD_INVALID,
            "/catalog/waiting/desc",
        ),
        (
            r#"{ "arti": 2, "catalog": { "waiting": {}, "waiting": {} } }"#.to_owned(),
            code::JSON_INVALID,
            "/catalog",
        ),
        (
            r#"{ "arti": 2, "catalog": { "waiting": { "desc": "a", "desc": "b" } } }"#.to_owned(),
            code::JSON_INVALID,
            "/catalog/waiting",
        ),
    ] {
        let manifest = parse(&text);
        assert_eq!(manifest.state, State::Ignored, "{text}");
        assert_eq!(issues(&manifest), [(code, Some(at))], "{text}");
    }
    // 200 characters, counted as characters, is the most.
    let most = "س".repeat(200);
    let manifest = parse(&format!(
        r#"{{ "arti": 2, "catalog": {{ "waiting": {{ "desc": "{most}" }} }} }}"#
    ));
    assert_eq!(manifest.state, State::Valid, "{:?}", manifest.issues);
}
