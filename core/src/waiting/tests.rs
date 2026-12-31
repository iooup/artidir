use super::{
    Choice, Given, Item, Kind, Status, answer_file, answer_id, fits, is_answer, items, one_line,
    statuses, text,
};
use crate::shape::{self, Shape};
use serde_json::{Value, json};

/// The two vectors the client's helper tests too, so the core and the kit
/// name one answer the same file (decision 47).
#[test]
fn an_answer_is_named_by_what_it_answers() {
    assert_eq!(
        answer_id("run-42", "sha256:9f2c"),
        "a-72449e00c33658fb97246f6bf6663dd5"
    );
    assert_eq!(
        answer_id("سؤال 1", "v2"),
        "a-29bf18dfb2a28e8090b21c4634cda9ad"
    );
    // The zero byte keeps the two apart: the same text split elsewhere is
    // another item.
    assert_ne!(answer_id("ab", "c"), answer_id("a", "bc"));
    // A new digest is a new answer.
    assert_ne!(
        answer_id("run-42", "sha256:9f2c"),
        answer_id("run-42", "v3")
    );
    let id = answer_id("x", "y");
    assert_eq!(id.len(), 34);
    assert!(
        id.starts_with("a-")
            && id[2..]
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{id}"
    );
}

fn item(kind: Kind) -> Item {
    Item {
        readable: true,
        id: "q".to_owned(),
        digest: "d".to_owned(),
        since: "2026-12-19T10:14:00Z".to_owned(),
        title: "Which?".to_owned(),
        kind,
        detail: None,
        options: (kind == Kind::Choose).then(|| {
            vec![
                Choice {
                    id: "a".to_owned(),
                    text: "A".to_owned(),
                },
                Choice {
                    id: "b".to_owned(),
                    text: "B".to_owned(),
                },
            ]
        }),
        multi: None,
    }
}

#[test]
fn an_answer_holds_what_its_item_takes() {
    let choice = |ids: &[&str]| Given::Choice(ids.iter().map(|s| (*s).to_owned()).collect());
    assert_eq!(fits(&item(Kind::Allow), &Given::Allow(false)), Ok(()));
    assert_eq!(fits(&item(Kind::Text), &Given::Text(String::new())), Ok(()));
    assert_eq!(fits(&item(Kind::Choose), &choice(&["b"])), Ok(()));
    assert_eq!(fits(&item(Kind::Allow), &choice(&["a"])), Err("/choice"));
    assert_eq!(fits(&item(Kind::Text), &Given::Allow(true)), Err("/allow"));
    assert_eq!(
        fits(&item(Kind::Choose), &Given::Text("a".to_owned())),
        Err("/text")
    );
    // One option, known, once, unless the item takes several.
    assert_eq!(fits(&item(Kind::Choose), &choice(&["c"])), Err("/choice"));
    assert_eq!(
        fits(&item(Kind::Choose), &choice(&["a", "b"])),
        Err("/choice")
    );
    assert_eq!(fits(&item(Kind::Choose), &choice(&[])), Err("/choice"));
    let mut multi = item(Kind::Choose);
    multi.multi = Some(true);
    assert_eq!(fits(&multi, &choice(&["a", "b"])), Ok(()));
    assert_eq!(fits(&multi, &choice(&["a", "a"])), Err("/choice"));
    assert_eq!(fits(&multi, &choice(&["A"])), Err("/choice"));
    // What is only shown takes no answer at all.
    for given in [Given::Allow(true), Given::Text("ok".to_owned())] {
        assert_eq!(fits(&item(Kind::See), &given), Err("/item"));
    }
}

#[test]
fn an_answer_s_file_has_the_outbox_shape_and_is_named_by_its_id() {
    for given in [
        Given::Allow(true),
        Given::Choice(vec!["a".to_owned(), "b".to_owned()]),
        Given::Text("Run it\nthen stop".to_owned()),
    ] {
        let bytes = answer_file("run-42", "sha256:9f2c", "2026-12-19T10:15:00Z", &given);
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let name = format!("{}.json", answer_id("run-42", "sha256:9f2c"));
        assert_eq!(
            shape::check(Shape::Outbox, &name, &value),
            Ok(()),
            "{value}"
        );
        assert!(is_answer(&value));
        assert!(bytes.ends_with(b"}\n"));
    }
    let bytes = answer_file(
        "run-42",
        "sha256:9f2c",
        "2026-12-19T10:15:00Z",
        &Given::Allow(false),
    );
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "{\n  \"version\": 1,\n  \"id\": \"a-72449e00c33658fb97246f6bf6663dd5\",\n  \"at\": \"2026-12-19T10:15:00Z\",\n  \"kind\": \"answer\",\n  \"item\": \"run-42\",\n  \"digest\": \"sha256:9f2c\",\n  \"allow\": false\n}\n"
    );
    assert!(!is_answer(&json!({ "kind": "message" })));
    assert!(!is_answer(&json!({ "kind": ["answer"] })));
    assert!(!is_answer(&json!({ "Kind": "answer" })));
}

#[test]
fn the_items_are_the_file_s_own_with_the_keys_as_it_holds_them() {
    let file = json!({ "version": 1, "line": "the app's own", "items": [
        { "id": "run-\u{202e}42", "digest": "sha256:9f2c", "since": "2026-12-19T10:14:00+03:00",
          "title": "Run\tcargo test", "kind": "allow", "session": "s-7" },
        { "id": "q", "digest": "v1", "since": "2026-12-19T10:14:00Z", "title": "Which?",
          "kind": "choose", "options": [ { "id": "a", "text": "A" } ], "multi": true,
          "detail": "more" }
    ] });
    let read = items(&file);
    assert_eq!(read.len(), 2);
    assert_eq!(read[0].id, "run-\u{202e}42");
    assert_eq!(read[0].title, "Run\tcargo test");
    assert_eq!(read[0].kind, Kind::Allow);
    assert_eq!(read[1].options.as_ref().unwrap()[0].id, "a");
    assert_eq!(read[1].multi, Some(true));
    assert_eq!(read[1].detail.as_deref(), Some("more"));
    assert!(read.iter().all(|item| item.readable));
    assert!(items(&json!({ "version": 1 })).is_empty());
}

#[test]
fn an_item_is_unreadable_where_an_option_says_nothing_or_two_share_an_id() {
    let with = |options: Value| {
        json!({ "version": 1, "items": [
            { "id": "q", "digest": "v1", "since": "2026-12-19T10:14:00Z", "title": "Which?",
              "kind": "choose", "options": options }
        ] })
    };
    let readable = |options: Value| items(&with(options))[0].readable;
    assert!(readable(
        json!([{ "id": "a", "text": "A" }, { "id": "b", "text": "B" }])
    ));
    assert!(!readable(
        json!([{ "id": "a", "text": "A" }, { "id": "b", "text": "" }])
    ));
    assert!(!readable(
        json!([{ "id": "a", "text": "A" }, { "id": "a", "text": "B" }])
    ));
    // Ids compare exactly, and a text of a space says something.
    assert!(readable(
        json!([{ "id": "a", "text": " " }, { "id": "A", "text": "B" }])
    ));
}

#[test]
fn receipts_hold_each_id_they_name_and_say_what_became_of_it_the_newest_first() {
    let receipts = json!({ "version": 1, "items": [
        { "id": "m-2", "status": "done", "at": "2026-12-19T10:15:04Z" },
        { "id": "m-1", "status": "pending", "at": "2026-12-19T10:15:00Z" },
        { "id": "m-2", "status": "pending", "at": "2026-12-19T10:14:00Z" },
        { "id": "m-3", "status": "sent", "at": "2026-12-19T10:14:00Z" },
        { "id": "m-4" },
        { "id": 4, "status": "done" }
    ] });
    let held = statuses(&receipts);
    assert_eq!(held.len(), 4);
    assert_eq!(held["m-2"], Some(Status::Done));
    assert_eq!(held["m-1"], Some(Status::Pending));
    // An id held counts whatever its status says: the item it answers was
    // answered, though what became of it is not known.
    assert_eq!(held["m-3"], None);
    assert_eq!(held["m-4"], None);
    assert!(Status::Done.settled() && Status::Unknown.settled() && !Status::Pending.settled());
    assert!(statuses(&json!([])).is_empty());
}

#[test]
fn what_a_window_shows_moves_and_hides_nothing() {
    assert_eq!(
        one_line("  Run\tcargo\u{202e} test\n now  "),
        "Run cargo test now"
    );
    assert_eq!(one_line(" \u{200b} "), "");
    // A title is never cut short of what its shape allows.
    let title = "ت".repeat(200);
    assert_eq!(one_line(&title), title);
    assert_eq!(
        text("  First line\r\nsecond\u{2028}third\rfourth\u{1b}[0m \u{2066}x\u{2069}\t ")
            .as_deref(),
        Some("First line\nsecond\nthird\nfourth [0m x")
    );
    assert_eq!(
        text("طلب\u{200c}ات\n\n  indented").as_deref(),
        Some("طلب\u{200c}ات\n\n  indented")
    );
    assert_eq!(text(" \n\u{feff}\t"), None);
}
