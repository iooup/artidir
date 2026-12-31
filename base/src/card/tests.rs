use super::{Agent, Place, Problem, parse};
use serde_json::Value;
use serde_json::value::RawValue;

fn read(text: &str) -> (Option<Agent>, Vec<Problem>) {
    let raw = RawValue::from_string(text.to_owned()).expect("JSON");
    parse(&raw)
}

fn field(at: &str) -> Problem {
    Problem::Field(at.to_owned())
}

#[test]
fn a_card_reads_each_member_and_normalizes_with_uses_defaulting_to_none() {
    let (card, problems) = read(
        r#"{"fills":["main:notes/today.md",{"ref":"main:log","expect":"PT2H"}],
            "expect":"P1D","where":"this-mac","runner":"cron","later":true}"#,
    );
    assert_eq!(problems, []);
    let card = card.expect("a card");
    assert_eq!(card.place, Some(Place::ThisMac));
    assert_eq!(card.runner.as_deref(), Some("cron"));
    let [first, second] = card.fills.as_slice() else {
        panic!("two fills");
    };
    assert_eq!(first.expect(&card).map(|e| e.minutes), Some(24 * 60));
    assert_eq!(second.expect(&card).map(|e| e.minutes), Some(120));
    let normalized = Value::Object(card.normalized());
    assert_eq!(
        normalized,
        serde_json::json!({
            "fills": ["main:notes/today.md", {"ref": "main:log", "expect": "PT2H"}],
            "expect": "P1D",
            "where": "this-mac",
            "runner": "cron",
            "uses": [],
        })
    );
}

#[test]
fn each_problem_names_where_in_the_order_the_members_are_written() {
    let (card, problems) = read(
        r#"{"where":"moon","fills":["main:.",{"ref":"main:a","expect":"soon"},{"ref":7}],
            "uses":[1],"runner":3,"expect":"0m"}"#,
    );
    assert!(card.is_none(), "no card without valid fills");
    assert_eq!(
        problems,
        [
            field("/agent/where"),
            Problem::Path("/agent/fills/0".to_owned()),
            field("/agent/fills/1/expect"),
            Problem::Path("/agent/fills/2/ref".to_owned()),
            field("/agent/uses"),
            field("/agent/runner"),
            field("/agent/expect"),
        ]
    );
}

#[test]
fn a_card_that_is_not_an_object_names_a_member_twice_or_fills_nothing_is_none() {
    assert_eq!(read("[]"), (None, vec![field("/agent")]));
    assert_eq!(
        read(r#"{"fills":["main:a"],"fills":["main:b"]}"#),
        (None, vec![Problem::Json("/agent".to_owned())])
    );
    assert_eq!(read(r#"{"where":"cloud"}"#), (None, vec![field("/agent")]));
    assert_eq!(read(r#"{"fills":[]}"#), (None, vec![field("/agent/fills")]));
    let many: Vec<String> = (0..=super::FILLS_MAX)
        .map(|i| format!("\"main:{i}\""))
        .collect();
    let text = format!(r#"{{"fills":[{}]}}"#, many.join(","));
    assert_eq!(read(&text), (None, vec![field("/agent/fills")]));
}

#[test]
fn the_runner_and_uses_are_bounded_in_characters() {
    let runner = "ر".repeat(super::RUNNER_MAX_CHARS);
    let (card, problems) = read(&format!(r#"{{"fills":["main:a"],"runner":"{runner}"}}"#));
    assert_eq!(problems, []);
    assert_eq!(card.and_then(|c| c.runner), Some(runner.clone()));
    let (_, problems) = read(&format!(r#"{{"fills":["main:a"],"runner":"{runner}x"}}"#));
    assert_eq!(problems, [field("/agent/runner")]);
    let long = "u".repeat(super::USE_MAX_CHARS + 1);
    let (card, problems) = read(&format!(r#"{{"fills":["main:a"],"uses":["{long}"]}}"#));
    assert_eq!(problems, [field("/agent/uses")]);
    assert!(
        card.is_some_and(|c| c.uses.is_empty()),
        "a bad use keeps the card"
    );
}

#[test]
fn a_place_reads_and_spells_its_three_names() {
    for place in [Place::ThisMac, Place::Cloud, Place::Provider] {
        assert_eq!(Place::parse(place.as_str()), Some(place));
    }
    assert_eq!(Place::parse("This-Mac"), None);
}
