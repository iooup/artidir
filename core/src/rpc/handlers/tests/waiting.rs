//! `catalog.waiting`, `waiting.answer`, and `waiting.prune`: what the
//! conformance cases cannot hold, the bytes an answer is made of on a
//! clock the test sets, the list's bound, answers made at once, and what
//! a prune leaves.

use super::super::waiting::remove;
use super::*;
use crate::limits::as_usize::WAITING_LIST_MAX_ITEMS;
use crate::refs::Ref;
use crate::rpc::api::{ErrorReason, METHODS};
use crate::rpc::dispatch::Call;
use serde_json::value::RawValue;

const DESK: &str = r#"{"arti": 2, "name": "Desk", "outbox": {"folder": "outbox", "receipts": "receipts.json"}, "waiting": {"file": "waiting.json"}}"#;

/// A waiting file of `n` items of kind `allow`, `item-0` up.
fn waiting(n: usize) -> String {
    let items: Vec<Value> = (0..n)
        .map(|i| {
            json!({"id": format!("item-{i}"), "digest": "d1", "since": "2026-09-27T10:00:00Z",
                   "title": format!("Item {i}"), "kind": "allow"})
        })
        .collect();
    json!({"version": 1, "items": items}).to_string()
}

fn desk(s: &Scratch, at: &str, items: usize) {
    s.file(&format!("root/apps/{at}/app.html"), "<p>desk</p>");
    s.file(&format!("root/apps/{at}/arti.json"), DESK);
    s.file(
        &format!("root/apps/{at}/data/waiting.json"),
        &waiting(items),
    );
}

#[test]
fn an_answer_is_made_once_of_the_bytes_the_format_gives() {
    let h = Harness::with(|s| desk(s, "desk", 1));
    let made = h.ok(
        "waiting.answer",
        json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": false}),
    );
    let id = crate::waiting::answer_id("item-0", "d1");
    let rel = format!("apps/desk/data/outbox/{id}.json");
    assert_eq!(made["ref"], format!("main:{rel}"));
    let expected = format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"at\": \"2026-09-28T00:00:00Z\",\n  \"kind\": \"answer\",\n  \"item\": \"item-0\",\n  \"digest\": \"d1\",\n  \"allow\": false\n}}\n"
    );
    assert_eq!(h.s.text(&format!("root/{rel}")).unwrap(), expected);
    assert_eq!(made["revision"], revision_of(&expected));
    let (reason, data) = h.fails(
        "waiting.answer",
        json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": true}),
    );
    assert_eq!((reason.as_str(), &data["ref"]), ("exists", &made["ref"]));
    assert_eq!(h.s.text(&format!("root/{rel}")).unwrap(), expected);
    let listed = h.ok("catalog.waiting", json!({}));
    let answer = &listed["apps"][0]["items"][0]["answer"];
    assert_eq!(answer["id"], id);
    assert_eq!(answer["by"], "shell");
    assert_eq!(answer.get("status"), None);
}

#[test]
fn the_list_stops_at_waiting_list_max_items_and_says_so() {
    let apps = WAITING_LIST_MAX_ITEMS / 100 + 1;
    // Named so that their order is the order of their numbers.
    let name = |i: usize| format!("desk-{i:02}");
    let h = Harness::with(|s| {
        for i in 0..apps {
            desk(s, &name(i), 100);
        }
    });
    let listed = h.ok("catalog.waiting", json!({}));
    let shown: usize = listed["apps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|app| app["items"].as_array().unwrap().len())
        .sum();
    assert_eq!(shown, WAITING_LIST_MAX_ITEMS);
    assert_eq!(listed["truncated"], true);
    // The apps in the order catalog.apps lists them, each listed though
    // the bound left it no item, and the items in their file's order.
    let names: Vec<&str> = listed["apps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|app| app["app"].as_str().unwrap())
        .collect();
    let wanted: Vec<String> = (0..apps)
        .map(|i| format!("main:apps/{}", name(i)))
        .collect();
    assert_eq!(names, wanted);
    // Past the bound an app's file is not read: its Refs alone, for a
    // window to read.
    let past = &listed["apps"][apps - 1];
    assert_eq!(past["items"], json!([]));
    assert_eq!(
        past["waiting"],
        json!({"ref": format!("main:apps/{}/data/waiting.json", name(apps - 1))})
    );
    assert_eq!(past["mayAnswer"], true);
    let ids: Vec<&str> = listed["apps"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    let wanted: Vec<String> = (0..100).map(|i| format!("item-{i}")).collect();
    assert_eq!(ids, wanted);
    let fewer = Harness::with(|s| desk(s, "desk", 100));
    assert_eq!(fewer.ok("catalog.waiting", json!({}))["truncated"], false);
}

#[test]
fn prune_finds_each_answer_by_its_id_and_leaves_what_is_not_settled() {
    let h = Harness::with(|s| desk(s, "desk", 3));
    let mut ids = Vec::new();
    for i in 0..3 {
        let made = h.ok(
            "waiting.answer",
            json!({"app": "main:apps/desk", "item": format!("item-{i}"), "digest": "d1", "allow": true}),
        );
        ids.push(
            made["ref"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".json")
                .to_owned(),
        );
    }
    h.s.file(
        "root/apps/desk/data/outbox/m-1.json",
        r#"{"version": 1, "id": "m-1", "at": "2026-09-27T10:00:00Z", "kind": "message"}"#,
    );
    let receipts = json!({"version": 1, "items": [
        {"id": ids[0], "status": "done", "at": "2026-09-28T00:01:00Z"},
        {"id": ids[1], "status": "pending", "at": "2026-09-28T00:01:00Z"},
        {"id": "m-1", "status": "done", "at": "2026-09-28T00:01:00Z"},
        {"id": ids[2], "status": "failed", "at": "2026-09-28T00:01:00Z"},
        {"id": ids[2], "status": "pending", "at": "2026-09-28T00:00:30Z"}
    ]});
    h.s.file("root/apps/desk/data/receipts.json", &receipts.to_string());
    let pruned = h.ok("waiting.prune", json!({"app": "main:apps/desk"}));
    assert_eq!(pruned["removed"], 2);
    let outbox = "root/apps/desk/data/outbox";
    assert!(!h.s.exists(&format!("{outbox}/{}.json", ids[0])));
    assert!(h.s.exists(&format!("{outbox}/{}.json", ids[1])));
    assert!(!h.s.exists(&format!("{outbox}/{}.json", ids[2])));
    assert!(h.s.exists(&format!("{outbox}/m-1.json")));
    assert_eq!(
        h.ok("waiting.prune", json!({"app": "main:apps/desk"}))["removed"],
        0
    );
}

/// A prune that stops part way says how many it removed.
#[test]
fn a_prune_stopped_part_way_says_how_many_it_removed() {
    let h = Harness::with(|s| desk(s, "desk", 2));
    let mut paths = Vec::new();
    let mut items = Vec::new();
    for i in 0..2 {
        let made = h.ok(
            "waiting.answer",
            json!({"app": "main:apps/desk", "item": format!("item-{i}"), "digest": "d1", "allow": true}),
        );
        let rel = made["ref"]
            .as_str()
            .unwrap()
            .trim_start_matches("main:")
            .to_owned();
        let id = rel
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".json")
            .to_owned();
        items.push(json!({"id": id, "status": "done", "at": "2026-09-28T00:01:00Z"}));
        paths.push(h.s.path.join("root").join(rel));
    }
    h.s.file(
        "root/apps/desk/data/receipts.json",
        &json!({"version": 1, "items": items}).to_string(),
    );
    // Stops once either answer is gone.
    let ctx = Ctx::background().standing(move || paths.iter().all(|p| p.exists()));
    let stopped = answered(
        &h,
        &ctx,
        &Principal::shell(),
        "waiting.prune",
        &json!({"app": "main:apps/desk"}),
    );
    assert_eq!(stopped["error"]["data"]["detail"], "cancelled", "{stopped}");
    assert_eq!(stopped["error"]["data"]["removed"], 1, "{stopped}");
    assert_eq!(
        h.ok("waiting.prune", json!({"app": "main:apps/desk"}))["removed"],
        1,
        "calling it again finishes it"
    );
}

#[test]
fn answers_made_at_once_make_one_file() {
    let h = Harness::with(|s| desk(s, "desk", 1));
    let answers: Vec<Result<Value, (String, Value)>> = std::thread::scope(|scope| {
        let calls: Vec<_> = [true, false, true, false, true, false]
            .into_iter()
            .map(|allow| {
                let h = &h;
                scope.spawn(move || {
                    h.as_(
                        &Principal::shell(),
                        "waiting.answer",
                        json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": allow}),
                    )
                })
            })
            .collect();
        calls.into_iter().map(|call| call.join().unwrap()).collect()
    });
    let made: Vec<&Value> = answers.iter().filter_map(|a| a.as_ref().ok()).collect();
    assert_eq!(made.len(), 1, "{answers:?}");
    for refused in answers.iter().filter_map(|a| a.as_ref().err()) {
        assert_eq!(refused.0, "exists", "{refused:?}");
        assert_eq!(refused.1["ref"], made[0]["ref"]);
    }
    let rel = made[0]["ref"].as_str().unwrap().trim_start_matches("main:");
    let bytes = h.s.text(&format!("root/{rel}")).unwrap();
    assert_eq!(made[0]["revision"], revision_of(&bytes));
}

/// `n` settled answers in the outbox of `apps/desk`, each with its receipt,
/// newest first.
fn settled_answers(h: &Harness, n: usize) -> Vec<String> {
    let mut receipts = Vec::new();
    let mut ids = Vec::new();
    for i in 0..n {
        let item = format!("item-{i}");
        let id = crate::waiting::answer_id(&item, "d1");
        h.s.file(
            &format!("root/apps/desk/data/outbox/{id}.json"),
            &json!({"version": 1, "id": id, "at": "2026-09-27T10:00:00Z", "kind": "answer",
                    "item": item, "digest": "d1", "allow": true})
            .to_string(),
        );
        receipts.push(json!({"id": id, "status": "done", "at": "2026-09-28T00:01:00Z"}));
        ids.push(id);
    }
    h.s.file(
        "root/apps/desk/data/receipts.json",
        &json!({"version": 1, "items": receipts}).to_string(),
    );
    ids
}

#[test]
fn a_prune_removes_what_the_receipts_settle_at_most_their_bound() {
    // The receipts hold at most 200 ids, and one call removes them all.
    let h = Harness::with(|s| desk(s, "desk", 1));
    let ids = settled_answers(&h, 200);
    assert_eq!(
        h.ok("waiting.prune", json!({"app": "main:apps/desk"}))["removed"],
        200
    );
    for id in &ids {
        assert!(!h.s.exists(&format!("root/apps/desk/data/outbox/{id}.json")));
    }
    // Receipts past their bound are not their shape, and settle nothing.
    let h = Harness::with(|s| desk(s, "desk", 1));
    let ids = settled_answers(&h, 201);
    assert_eq!(
        h.ok("waiting.prune", json!({"app": "main:apps/desk"}))["removed"],
        0
    );
    assert!(h.s.exists(&format!("root/apps/desk/data/outbox/{}.json", ids[0])));
}

#[test]
fn a_prune_skips_an_answer_larger_than_the_bound_it_reads() {
    let h = Harness::with(|s| desk(s, "desk", 1));
    let ids = settled_answers(&h, 2);
    let large = format!("root/apps/desk/data/outbox/{}.json", ids[1]);
    let padding = "x".repeat(usize::try_from(crate::limits::WAITING_FILE.value).unwrap());
    h.s.file(
        &large,
        &json!({"version": 1, "id": ids[1], "at": "2026-09-27T10:00:00Z", "kind": "answer",
                "item": "item-1", "digest": "d1", "allow": true, "pad": padding})
        .to_string(),
    );
    assert_eq!(
        h.ok("waiting.prune", json!({"app": "main:apps/desk"}))["removed"],
        1
    );
    assert!(h.s.exists(&large));
}

/// `f` given a call of `waiting.prune` by the shell, as the dispatcher
/// would make it.
fn as_a_prune<T>(h: &Harness, f: impl FnOnce(&Call<'_>) -> T) -> T {
    let ctx = Ctx::background();
    let sources = h.d.snapshot();
    let capability = Capability::shell(sources.iter().map(|s| s.id.clone()));
    let method = METHODS.iter().find(|m| m.name == "waiting.prune").unwrap();
    let params = RawValue::from_string("{}".to_owned()).unwrap();
    f(&Call {
        ctx: &ctx,
        principal: &Principal::shell(),
        capability: &capability,
        params: &params,
        method,
        dispatcher: &h.d,
        sources: &sources,
    })
}

#[test]
fn a_prune_leaves_an_answer_that_changed_or_went_since_it_was_read() {
    let h = Harness::with(|s| desk(s, "desk", 1));
    let ids = settled_answers(&h, 1);
    let rel = format!("apps/desk/data/outbox/{}.json", ids[0]);
    let file = Ref::new(SourceId::main(), Rel::parse(&rel).unwrap());
    let data = Ref::new(SourceId::main(), Rel::parse("apps/desk/data").unwrap());
    let read = Revision::of(h.s.text(&format!("root/{rel}")).unwrap().as_bytes());
    // Changed since it was read: left, and no failure.
    let stale = Revision::of(b"what was read before");
    assert!(!as_a_prune(&h, |call| remove(call, &file, &stale, &data)).unwrap());
    assert!(h.s.exists(&format!("root/{rel}")));
    // As read: removed. Gone since: left, and no failure.
    assert!(as_a_prune(&h, |call| remove(call, &file, &read, &data)).unwrap());
    assert!(!as_a_prune(&h, |call| remove(call, &file, &read, &data)).unwrap());
    // One that resolves outside the app's data/ is refused, and stays.
    let id = crate::waiting::answer_id("item-9", "d1");
    let elsewhere = format!("root/apps/desk/{id}.json");
    h.s.file(&elsewhere, "{}");
    let rel = format!("apps/desk/data/outbox/{id}.json");
    h.s.symlink(&format!("root/{rel}"), format!("../../{id}.json"));
    let file = Ref::new(SourceId::main(), Rel::parse(&rel).unwrap());
    let refused = as_a_prune(&h, |call| remove(call, &file, &Revision::of(b"{}"), &data))
        .expect_err("a link out of data/");
    assert_eq!(refused.reason, ErrorReason::Forbidden);
    assert!(h.s.exists(&elsewhere));
}

#[test]
fn an_app_s_data_is_its_own_in_any_spelling_the_disk_treats_as_one() {
    let h = Harness::with(|s| {
        s.file("root/apps/desk/app.html", "<p>desk</p>");
        s.file("root/apps/desk/arti.json", DESK);
        s.file("root/apps/desk/Data/waiting.json", &waiting(1));
    });
    let listed = h.ok("catalog.waiting", json!({}));
    let desk = &listed["apps"][0];
    assert_eq!(desk["mayAnswer"], true);
    if h.s.exists("root/apps/desk/data/waiting.json") {
        // A disk that folds case: `Data/` is the app's data/.
        assert_eq!(desk["waiting"]["state"], "valid");
        let made = h.ok(
            "waiting.answer",
            json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": true}),
        );
        let id = crate::waiting::answer_id("item-0", "d1");
        assert_eq!(made["ref"], format!("main:apps/desk/data/outbox/{id}.json"));
        assert!(h.s.exists(&format!("root/apps/desk/Data/outbox/{id}.json")));
    } else {
        // One that does not: `Data/` is another folder, and data/ is not there yet.
        assert_eq!(desk["waiting"].get("state"), None);
    }
}

/// A waiting file whose second item has an option with an empty text and
/// whose third has two options under one id, among items that can be
/// read.
fn flawed() -> Value {
    let item = |id: &str, options: Value| {
        json!({"id": id, "digest": "d1", "since": "2026-09-27T10:00:00Z", "title": format!("Pick {id}"),
               "detail": "One line", "kind": "choose", "options": options, "multi": true})
    };
    json!({"version": 1, "items": [
        item("good", json!([{"id": "a", "text": "A"}, {"id": "b", "text": "B"}])),
        item("empty", json!([{"id": "a", "text": "A"}, {"id": "b", "text": ""}])),
        item("twice", json!([{"id": "a", "text": "A"}, {"id": "a", "text": "B"}])),
        {"id": "yes", "digest": "d1", "since": "2026-09-27T10:00:00Z", "title": "Run it", "kind": "allow"}
    ]})
}

#[test]
fn an_item_whose_options_cannot_be_read_is_listed_unreadable_and_takes_no_answer() {
    let h = Harness::with(|s| {
        desk(s, "desk", 0);
        s.file("root/apps/desk/data/waiting.json", &flawed().to_string());
    });
    // A page reads the file as valid, so its client gives the items.
    let grants = crate::rpc::McpGrants {
        apps: vec!["main:apps/desk".into()],
        ..Default::default()
    };
    let agent = h.d.mint_mcp(&Ctx::background(), "c", &grants).unwrap();
    let file = json!({"ref": "main:apps/desk/data/waiting.json"});
    let read = tool(&h, &agent, "arti_read", file).unwrap();
    assert_eq!(read["state"], "valid");
    let listed = h.ok("catalog.waiting", json!({}));
    let app = &listed["apps"][0];
    assert_eq!(
        app["waiting"]["state"], "valid",
        "the rest of the list is read"
    );
    let items = app["items"].as_array().unwrap();
    let ids: Vec<&str> = items.iter().map(|i| i["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["good", "empty", "twice", "yes"], "each in its place");
    for item in &items[1..3] {
        assert_eq!(item["unreadable"], true);
        assert_eq!(item.get("options"), None);
        assert_eq!(item.get("multi"), None);
        assert_eq!(
            (&item["title"], &item["detail"]),
            (
                &json!(format!("Pick {}", item["id"].as_str().unwrap())),
                &json!("One line")
            )
        );
    }
    for item in [&items[0], &items[3]] {
        assert_eq!(item.get("unreadable"), None);
    }
    assert_eq!(items[0]["options"].as_array().unwrap().len(), 2);
    for id in ["empty", "twice"] {
        let (reason, data) = h.fails(
            "waiting.answer",
            json!({"app": "main:apps/desk", "item": id, "digest": "d1", "choice": ["a"]}),
        );
        assert_eq!(
            (reason.as_str(), &data["pointer"], &data["detail"]),
            ("invalid_params", &json!("/item"), &json!("unreadable")),
            "{id}"
        );
    }
    assert!(
        !h.s.path.join("root/apps/desk/data/outbox").exists(),
        "nothing made"
    );
    h.ok(
        "waiting.answer",
        json!({"app": "main:apps/desk", "item": "good", "digest": "d1", "choice": ["a", "b"]}),
    );
    h.ok(
        "waiting.answer",
        json!({"app": "main:apps/desk", "item": "yes", "digest": "d1", "allow": true}),
    );
}

#[test]
fn a_waiting_file_with_an_empty_option_text_or_an_options_id_twice_is_not_written() {
    let h = Harness::with(|s| desk(s, "desk", 1));
    let file = "main:apps/desk/data/waiting.json";
    let base = h.ok("file.read", json!({"ref": file}))["revision"].clone();
    let mut empty = flawed();
    empty["items"].as_array_mut().unwrap().remove(2);
    let mut twice = flawed();
    twice["items"].as_array_mut().unwrap().remove(1);
    for (value, pointer, keyword) in [
        (empty, "/items/1/options/1/text", "minLength"),
        (twice, "/items/1/options/1/id", "uniqueItems"),
    ] {
        let (reason, data) = h.fails(
            "file.write",
            json!({"ref": file, "content": value.to_string(), "baseRevision": base}),
        );
        assert_eq!(
            (reason.as_str(), &data["pointer"], &data["keyword"]),
            ("schema_violation", &json!(pointer), &json!(keyword))
        );
    }
    assert_eq!(
        h.s.text("root/apps/desk/data/waiting.json").unwrap(),
        waiting(1)
    );
}

/// What the disk refuses on the way to the outbox is refused as
/// `file.create` refuses it, never taken for a link out of `data/`: the
/// folder itself on macOS, the file in it on Linux; the list still reads.
#[test]
fn an_outbox_the_system_will_not_enter_is_refused_as_file_create_refuses_it() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::with(|s| {
        desk(s, "desk", 1);
        s.dir("root/apps/desk/data/outbox");
    });
    let outbox = h.s.root_path().join("apps/desk/data/outbox");
    std::fs::set_permissions(&outbox, std::fs::Permissions::from_mode(0o644)).unwrap();
    let answered = h.fails(
        "waiting.answer",
        json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": true}),
    );
    let listed = h.ok("catalog.waiting", json!({}));
    std::fs::set_permissions(&outbox, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        (answered.0.as_str(), &answered.1["detail"]),
        ("unavailable", &json!("denied")),
        "{answered:?}"
    );
    assert!(listed["apps"].is_array(), "{listed}");
}

/// What the disk refuses on the way to the outbox is never taken for a
/// link out of `data/` by a prune either: the folder refused itself
/// (macOS) answers as `file.delete` would, and a prune that cannot reach
/// the answer in it (Linux) removes nothing; the answer stays.
#[test]
fn a_prune_of_an_outbox_the_system_will_not_enter_is_never_a_link() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::with(|s| desk(s, "desk", 1));
    let made = h.ok(
        "waiting.answer",
        json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": true}),
    );
    let id = crate::waiting::answer_id("item-0", "d1");
    let receipts = json!({"version": 1, "items": [
        {"id": id, "status": "done", "at": "2026-09-28T00:01:00Z"}
    ]});
    h.s.file("root/apps/desk/data/receipts.json", &receipts.to_string());
    let outbox = h.s.root_path().join("apps/desk/data/outbox");
    std::fs::set_permissions(&outbox, std::fs::Permissions::from_mode(0o644)).unwrap();
    let pruned = h.as_(
        &Principal::shell(),
        "waiting.prune",
        json!({"app": "main:apps/desk"}),
    );
    std::fs::set_permissions(&outbox, std::fs::Permissions::from_mode(0o755)).unwrap();
    match &pruned {
        Err((reason, data)) => assert_eq!(
            (reason.as_str(), &data["detail"]),
            ("unavailable", &json!("denied")),
            "{data}"
        ),
        Ok(result) => assert_eq!(result["removed"], 0, "{result}"),
    }
    if cfg!(target_os = "macos") {
        assert!(pruned.is_err(), "macOS refuses the folder itself");
    }
    let rel = made["ref"].as_str().unwrap().trim_start_matches("main:");
    assert!(h.s.exists(&format!("root/{rel}")), "the answer stays");
}
