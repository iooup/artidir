//! Exact JSON text: re-indenting, pointers, and members changed one by
//! one.

use super::{
    MemberAt, Members, PointerError, items_of, members_of, pointer, pointer_to, reindent,
    set_member, with_member, with_value, without_member,
};
use proptest::prelude::*;
use serde_json::Value;

#[test]
fn only_whitespace_changes() {
    assert_eq!(
        reindent(r#"{"version": 1, "columns":[],"n":9007199254740993}"#),
        "{\n  \"version\": 1,\n  \"columns\": [],\n  \"n\": 9007199254740993\n}\n"
    );
    assert_eq!(
        reindent(
            "{\n  \"arti\": 2,\n  \"name\": \"Tasks\",\n  \"schemas\": { \"board.json\": \"schemas/board.v1.json\" }\n}\n"
        ),
        "{\n  \"arti\": 2,\n  \"name\": \"Tasks\",\n  \"schemas\": {\n    \"board.json\": \"schemas/board.v1.json\"\n  }\n}\n"
    );
    assert_eq!(reindent(" [ ] "), "[]\n");
    assert_eq!(reindent("{ }"), "{}\n");
    assert_eq!(
        reindent("1.50e+3"),
        "1.50e+3\n",
        "number literals keep their spelling"
    );
    assert_eq!(
        reindent(r#"["a, b: {c}", "\"q\\", "\u00e9", "é", true, null]"#),
        "[\n  \"a, b: {c}\",\n  \"\\\"q\\\\\",\n  \"\\u00e9\",\n  \"é\",\n  true,\n  null\n]\n",
        "escapes and structural characters inside strings stay"
    );
    assert_eq!(
        reindent(r#"{"z": 1, "a": [1, [2, {}]]}"#),
        "{\n  \"z\": 1,\n  \"a\": [\n    1,\n    [\n      2,\n      {}\n    ]\n  ]\n}\n",
        "key order stays"
    );
}

#[test]
fn a_pointer_names_the_exact_text_of_a_value() {
    let text = r#"{ "a": { "b~/c": [10, 1.50, {"d": "x"}] }, "e": 9007199254740993, "": 0 }"#;
    assert_eq!(pointer(text, ""), Ok(text.trim()));
    assert_eq!(pointer(text, "/e"), Ok("9007199254740993"));
    assert_eq!(pointer(text, "/a/b~0~1c/1"), Ok("1.50"));
    assert_eq!(pointer(text, "/a/b~0~1c/2"), Ok(r#"{"d": "x"}"#));
    assert_eq!(pointer(text, "/a/b~0~1c/2/d"), Ok(r#""x""#));
    assert_eq!(pointer(text, "/"), Ok("0"), "the empty member name");
    assert_eq!(pointer(text, "/a/b~0~1c/3"), Err(PointerError::Missing));
    assert_eq!(pointer(text, "/a/b~0~1c/01"), Err(PointerError::Missing));
    assert_eq!(pointer(text, "/a/b~0~1c/-"), Err(PointerError::Missing));
    assert_eq!(pointer(text, "/nope"), Err(PointerError::Missing));
    assert_eq!(pointer(text, "/e/x"), Err(PointerError::Missing));
    assert_eq!(pointer(text, "a"), Err(PointerError::Invalid));
    assert_eq!(pointer(text, "/a~2"), Err(PointerError::Invalid));
    assert_eq!(pointer("[]", "/0"), Err(PointerError::Missing));
    assert_eq!(
        pointer(r#"{"k\"ey": 1}"#, "/k\"ey"),
        Ok("1"),
        "keys compare decoded"
    );
    assert_eq!(pointer(r#"{"\u0041": 1}"#, "/A"), Ok("1"));
}

fn json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        any::<f64>()
            .prop_filter("finite", |f| f.is_finite())
            .prop_map(Value::from),
        ".*".prop_map(Value::String),
    ];
    leaf.prop_recursive(4, 32, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map(".*", inner, 0..6)
                .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn reindenting_keeps_the_value_and_is_stable(value in json(), pretty in any::<bool>()) {
        let text = if pretty {
            serde_json::to_string_pretty(&value).unwrap()
        } else {
            serde_json::to_string(&value).unwrap()
        };
        let once = reindent(&text);
        prop_assert_eq!(serde_json::from_str::<Value>(&once).unwrap(), value.clone());
        prop_assert_eq!(reindent(&once), once.clone());
        prop_assert!(once.ends_with('\n') && !once.ends_with("\n\n"));
        if let Value::Object(map) = &value {
            for (key, member) in map {
                let token = key.replace('~', "~0").replace('/', "~1");
                let found = pointer(&text, &format!("/{token}")).unwrap();
                prop_assert_eq!(&serde_json::from_str::<Value>(found).unwrap(), member);
            }
        }
    }
}

#[test]
fn a_member_is_set_where_it_stands_or_added_last() {
    assert_eq!(
        set_member(
            r#"{ "arti": 2, "name": "Tasks", "x": [1] }"#,
            "name",
            r#""Copy""#
        )
        .unwrap(),
        r#"{ "arti": 2, "name": "Copy", "x": [1] }"#
    );
    assert_eq!(
        set_member(r#"{ "arti": 2 }"#, "name", r#""N""#).unwrap(),
        r#"{ "arti": 2, "name": "N" }"#
    );
    assert_eq!(
        set_member("{}", "name", r#""N""#).unwrap(),
        r#"{"name": "N"}"#
    );
    assert_eq!(
        set_member(r#"{"a": {"name": 1}, "name": {"deep": [2]}}"#, "name", "3").unwrap(),
        r#"{"a": {"name": 1}, "name": 3}"#,
        "only the top-level member"
    );
    assert_eq!(set_member("[1]", "name", "1"), None);
}

const CARD: &str = "{\n  \"arti\": 2,\n  \"x\": [1, {\"a\": \"}\\\"\"}],\n  \"agent\": {\n    \"fills\": [\"main:a\", { \"ref\": \"main:b\", \"expect\": \"P8D\" }],\n    \"expect\": \"P1D\",\n    \"runner\": \"by hand\"\n  }\n}\n";

fn agent_at(text: &str) -> usize {
    let (members, _) = members_of(text.as_bytes(), 0).unwrap();
    members
        .iter()
        .find(|m: &&MemberAt| m.name == "agent")
        .unwrap()
        .value
        .start
}

#[test]
fn members_and_items_are_found_where_they_lie() {
    let (members, end) = members_of(CARD.as_bytes(), 0).unwrap();
    assert_eq!(end, CARD.len() - 1);
    let names: Vec<&str> = members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["arti", "x", "agent"]);
    assert_eq!(&CARD[members[0].value.clone()], "2");
    assert_eq!(&CARD[members[1].value.clone()], "[1, {\"a\": \"}\\\"\"}]");
    let (items, _) = items_of(CARD.as_bytes(), members[1].value.start).unwrap();
    assert_eq!(items.len(), 2);
}

#[test]
fn an_edit_changes_one_member_and_keeps_every_other_byte() {
    let at = agent_at(CARD);
    let (members, _) = members_of(CARD.as_bytes(), at).unwrap();
    let expect = members.iter().position(|m| m.name == "expect").unwrap();
    let runner = members.iter().position(|m| m.name == "runner").unwrap();
    let set = with_value(CARD, at, runner, "\"a companion\"").unwrap();
    assert_eq!(set, CARD.replace("\"by hand\"", "\"a companion\""));
    let dropped = without_member(CARD, at, expect).unwrap();
    assert_eq!(dropped, CARD.replace("    \"expect\": \"P1D\",\n", ""));
    let last = without_member(&set, at, runner).unwrap();
    assert_eq!(last, set.replace(",\n    \"runner\": \"a companion\"", ""));
    let added = with_member(&last, at, "runner", "\"r\"").unwrap();
    assert_eq!(added, set.replace("\"a companion\"", "\"r\""));
    let one_line = "{\"a\":1}";
    assert_eq!(
        with_member(one_line, 0, "b", "2").unwrap(),
        "{\"a\":1,\"b\":2}"
    );
    assert_eq!(without_member(one_line, 0, 0).unwrap(), "{}");
}

#[test]
fn a_key_is_read_as_json_reads_it_and_a_text_cut_short_is_malformed() {
    let text = "{\"\\u0061gent\": {}}";
    let (members, _) = members_of(text.as_bytes(), 0).unwrap();
    assert_eq!(members[0].name, "agent");
    for wrong in [
        "{\"a\" 1}",
        "{\"a\": 1",
        "{\"a\": }",
        "{\"a\": 1,}",
        "{\"a",
        "[1, 2",
        "{1: 2}",
    ] {
        let at = 0;
        let read = if wrong.starts_with('[') {
            items_of(wrong.as_bytes(), at).map(|_| ())
        } else {
            members_of(wrong.as_bytes(), at).map(|_| ())
        };
        assert!(read.is_err(), "{wrong}");
    }
    assert!(members_of(b"[]", 0).is_err());
    assert!(items_of(b"{}", 0).is_err());
}

#[test]
fn members_come_in_order_each_named_once_and_a_pointer_escapes_its_names() {
    let read = |text: &str| serde_json::from_str::<Members>(text).map(|m| m.0);
    let members = read(r#"{"b":1,"a":[2]}"#)
        .expect("an object")
        .expect("members");
    let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["b", "a"]);
    assert_eq!(members.get(1).map(|(_, raw)| raw.get()), Some("[2]"));
    assert!(read(r#"{"a":1,"a":2}"#).is_err(), "a name written twice");
    for other in ["[]", "1", "\"a\"", "null", "true"] {
        assert!(read(other).is_ok_and(|m| m.is_none()), "{other}");
    }
    assert_eq!(pointer_to(&["agent", "a/b~c"]), "/agent/a~1b~0c");
    assert_eq!(pointer_to(&[]), "");
}
