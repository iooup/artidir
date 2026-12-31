//! A device's `history.plan`, `history.undo`, and `history.restore`
//! (decision 54): each file judged by the check the device's own
//! `file.write` or `file.create` of it would meet, a file removed only
//! when a run it selects made it, unchanged since, in the `data/` of an
//! app it may write, and every write recorded as the device's.

use super::*;

/// A test secret, never a real one.
const SECRET: &str = "00000000000000000000000000000000000000000000000000000000000000a1";
const E: &str = "main:apps/desk/data/e.json";
const LOG: &str = "main:apps/journal/data/log.json";
const MADE: &str = "main:apps/journal/data/made.json";
const THEIRS: &str = "main:apps/journal/data/receipts.json";
const CODE: &str = "main:apps/desk/extra.js";
const RULES: &str = "main:notes/AGENTS.md";
const TODO: &str = "main:notes/todo.md";

/// [`lab`], with a second app, `apps/journal`, which the device is not
/// given, and whose manifest names receipts of its own.
fn world() -> (Harness, Arc<FakeClock>) {
    let (h, clock) = lab();
    h.s.file("root/apps/journal/app.html", "<p>");
    h.s.file(
        "root/apps/journal/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" } }"#,
    );
    h.s.file("root/apps/journal/data/log.json", "{\"log\":0}");
    h.s.file(
        "root/apps/journal/data/receipts.json",
        "{\"version\":1,\"items\":[]}",
    );
    (h, clock)
}

/// The device `Test phone`, given `apps/desk` and documents in its record,
/// authenticated and minted as the listener mints it.
fn phone(h: &Harness) -> Principal {
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000a1", "name": "Test phone",
        "secret": crate::rpc::secret_digest(SECRET),
        "apps": ["main:apps/desk"], "documents": true
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let record = settings.authenticate(SECRET).expect("its own secret");
    h.d.mint_device(&Ctx::background(), record)
}

/// What the device is answered: the whole response, a result or an
/// error.
fn as_phone(h: &Harness, who: &Principal, method: &str, params: Value) -> Value {
    answered(h, &Ctx::background(), who, method, &params)
}

/// An agent that edits the data of every app, writes the files of
/// `apps/desk`, and makes files directly in `main:notes`.
fn night<'h>(h: &'h Harness, clock: &Arc<FakeClock>) -> Agent<'h> {
    let grants = McpGrants {
        apps: vec!["main:apps".into()],
        edit: vec!["main:apps".into()],
        code: vec!["main:apps/desk".into()],
        create: vec!["main:notes".into()],
        ..McpGrants::default()
    };
    Agent::granted(h, Some(clock), "night-1", &grants)
}

/// The night's run: in the desk's data, the device's, a replace, a create,
/// a delete, and its receipts; the desk's code; the journal's data and
/// its receipts; an instruction file and a document in `main:notes`.
fn the_night(agent: &Agent<'_>) {
    agent.write(A, "{\"n\":1}");
    agent.create(B, "{\"b\":1}");
    agent.delete(C);
    agent.write(RECEIPTS, RECEIPT);
    agent.create(CODE, "x");
    agent.write(LOG, "{\"log\":1}");
    agent.create(MADE, "{\"made\":1}");
    agent.write(THEIRS, RECEIPT);
    agent.create(RULES, "rules\n");
    agent.create(TODO, "todo\n");
}

fn sorted(mut list: Vec<(String, String)>) -> Vec<(String, String)> {
    list.sort();
    list
}

/// The file `target` in `answer`'s files.
fn file<'a>(answer: &'a Value, target: &str) -> &'a Value {
    answer["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["ref"] == target)
        .unwrap_or_else(|| panic!("{target} in {answer}"))
}

/// The night's files as the device sees them: what it may write, judged
/// as the shell's would be; every other file `refused`, with the op its
/// own call would be refused.
fn as_the_device_sees_the_night() -> Vec<(String, String)> {
    sorted(pairs(&[
        (A, "restore"),
        (B, "remove"),
        (C, "restore"),
        (RECEIPTS, "receipts"),
        (CODE, "refused"),
        (LOG, "refused"),
        (MADE, "refused"),
        (THEIRS, "refused"),
        (RULES, "refused"),
        (TODO, "refused"),
    ]))
}

fn refusals(answer: &Value) {
    for (target, op) in [
        (CODE, "delete"),
        (LOG, "write"),
        (MADE, "delete"),
        (THEIRS, "write"),
        (RULES, "delete"),
        (TODO, "delete"),
    ] {
        let error = &file(answer, target)["error"];
        assert_eq!(error["reason"], "forbidden", "{target}: {answer}");
        assert_eq!(error["op"], op, "{target}: {answer}");
        assert_eq!(error["ref"], target, "{target}: {answer}");
    }
}

#[test]
fn a_device_undoes_a_run_where_it_may_write_and_is_refused_elsewhere() {
    let (h, clock) = world();
    let phone = phone(&h);
    the_night(&night(&h, &clock));

    let plan = as_phone(&h, &phone, "history.plan", json!({"run": "night-1"}));
    assert_eq!(
        sorted(states(&plan["result"])),
        as_the_device_sees_the_night(),
        "{plan}"
    );
    refusals(&plan["result"]);

    tick(&clock);
    let undone = as_phone(&h, &phone, "history.undo", json!({"run": "night-1"}));
    let undone = &undone["result"];
    assert_eq!(
        sorted(states(undone)),
        as_the_device_sees_the_night(),
        "{undone}"
    );
    refusals(undone);
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":0}")
    );
    assert!(!h.s.exists("root/apps/desk/data/b.json"));
    assert_eq!(
        h.s.text("root/apps/desk/data/c.json").as_deref(),
        Some("{\"c\":0}")
    );
    for (rel, left) in [
        ("apps/desk/data/receipts.json", RECEIPT),
        ("apps/desk/extra.js", "x"),
        ("apps/journal/data/log.json", "{\"log\":1}"),
        ("apps/journal/data/made.json", "{\"made\":1}"),
        ("apps/journal/data/receipts.json", RECEIPT),
        ("notes/AGENTS.md", "rules\n"),
        ("notes/todo.md", "todo\n"),
    ] {
        assert_eq!(
            h.s.text(&format!("root/{rel}")).as_deref(),
            Some(left),
            "{rel} stays as the run left it"
        );
    }

    // The writes are the device's, under the name the user gave it, in
    // the run the core minted.
    let run = undone["run"].as_str().unwrap().to_owned();
    assert!(run.starts_with("undo-"), "{run}");
    let listed = h.ok("history.list", json!({ "run": run }));
    let entries = listed["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "{listed}");
    assert!(
        entries
            .iter()
            .all(|e| e["principal"] == "device" && e["by"] == "Test phone"),
        "{listed}"
    );

    // The shell's same plan is as it was: what the device left, it may
    // put back.
    let shell = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        sorted(states(&shell)),
        sorted(pairs(&[
            (A, "undone"),
            (B, "undone"),
            (C, "undone"),
            (RECEIPTS, "receipts"),
            (CODE, "remove"),
            (LOG, "restore"),
            (MADE, "remove"),
            (THEIRS, "receipts"),
            (RULES, "remove"),
            (TODO, "remove"),
        ])),
        "{shell}"
    );

    // The device undoes its undo.
    tick(&clock);
    let redone = as_phone(&h, &phone, "history.undo", json!({ "run": run }));
    assert_eq!(
        sorted(states(&redone["result"])),
        pairs(&[(A, "restore"), (B, "restore"), (C, "remove")]),
        "{redone}"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":1}")
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/b.json").as_deref(),
        Some("{\"b\":1}")
    );
    assert!(!h.s.exists("root/apps/desk/data/c.json"));
}

/// A removal needs all three: a run the device selects made the file, the
/// file is as the run left it, and it is in the `data/` of an app the
/// device may write. Each fails in turn here, the others holding.
#[test]
fn a_device_removes_only_a_file_a_run_it_selects_made_unchanged_in_its_apps_data() {
    let (h, clock) = world();
    let phone = phone(&h);
    the_night(&night(&h, &clock));

    // Not a run: a writer's records selected by its name, a run's
    // never among them, remove nothing for a device: neither a file the
    // device made itself, nor one a writer made without a run. The
    // shell's same selection removes both.
    tick(&clock);
    let made = as_phone(
        &h,
        &phone,
        "file.create",
        json!({"ref": D, "content": "{\"d\":1}"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    let mut unnamed = night(&h, &clock);
    unnamed.ctx = Ctx::background().declaring("lab");
    unnamed.create(E, "{\"e\":1}");
    for (by, target) in [("Test phone", D), ("lab", E)] {
        let selection = json!({"by": by, "since": "2000-01-01T00:00:00Z"});
        let plan = as_phone(&h, &phone, "history.plan", selection.clone());
        assert_eq!(
            states(&plan["result"]),
            pairs(&[(target, "refused")]),
            "{by}: {plan}"
        );
        assert_eq!(file(&plan["result"], target)["error"]["op"], "delete");
        tick(&clock);
        let undone = as_phone(&h, &phone, "history.undo", selection.clone());
        assert_eq!(
            states(&undone["result"]),
            pairs(&[(target, "refused")]),
            "{by}: {undone}"
        );
        let shell = h.ok("history.plan", selection);
        assert_eq!(states(&shell), pairs(&[(target, "remove")]), "{by}");
    }
    assert!(h.s.exists("root/apps/desk/data/d.json"));
    assert!(h.s.exists("root/apps/desk/data/e.json"));

    // Not in the data of an app it may write: the desk's code, the
    // journal's data, a document.
    for target in [CODE, MADE, TODO] {
        let plan = as_phone(
            &h,
            &phone,
            "history.plan",
            json!({"run": "night-1", "refs": [target]}),
        );
        assert_eq!(
            states(&plan["result"]),
            pairs(&[(target, "refused")]),
            "{plan}"
        );
    }

    // Changed since the run.
    tick(&clock);
    let base = h.ok("file.read", json!({ "ref": B }))["revision"].clone();
    h.ok(
        "file.write",
        json!({"ref": B, "content": "{\"b\":2}", "baseRevision": base}),
    );
    tick(&clock);
    let changed = as_phone(
        &h,
        &phone,
        "history.undo",
        json!({"run": "night-1", "refs": [B]}),
    );
    assert_eq!(
        states(&changed["result"]),
        pairs(&[(B, "changed")]),
        "{changed}"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/b.json").as_deref(),
        Some("{\"b\":2}")
    );
}

/// A device removes a file only while the newest record of it is the
/// selected run's, not only while it holds the bytes the run left: a file
/// the device made again itself, with the same bytes, after an undo
/// removed it is `refused` with `delete`. The shell's undo, which goes by
/// the bytes, still removes it (decision 54).
#[test]
fn a_device_removes_no_file_written_since_the_run_though_it_holds_its_bytes() {
    let (h, clock) = world();
    let phone = phone(&h);
    the_night(&night(&h, &clock));
    let selection = json!({"run": "night-1", "refs": [B]});
    tick(&clock);
    let undone = as_phone(&h, &phone, "history.undo", selection.clone());
    assert_eq!(
        states(&undone["result"]),
        pairs(&[(B, "remove")]),
        "{undone}"
    );
    assert!(!h.s.exists("root/apps/desk/data/b.json"));
    tick(&clock);
    let made = as_phone(
        &h,
        &phone,
        "file.create",
        json!({"ref": B, "content": "{\"b\":1}"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    tick(&clock);
    let plan = as_phone(&h, &phone, "history.plan", selection.clone());
    assert_eq!(states(&plan["result"]), pairs(&[(B, "refused")]), "{plan}");
    assert_eq!(file(&plan["result"], B)["error"]["op"], "delete", "{plan}");
    let again = as_phone(&h, &phone, "history.undo", selection.clone());
    assert_eq!(
        states(&again["result"]),
        pairs(&[(B, "refused")]),
        "{again}"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/b.json").as_deref(),
        Some("{\"b\":1}"),
        "the file it made stays"
    );
    let shell = h.ok("history.plan", selection);
    assert_eq!(states(&shell), pairs(&[(B, "remove")]), "{shell}");
}

/// A device's undo goes on only while the device still holds what it was
/// given, asked between its files and before each change: once it no
/// longer does, the undo stops where it is, `cancelled`; what it put back
/// stays put back and recorded, and nothing more is written (decision 40);
/// the error names the undo's run and the files
/// it handled. Here the grant is gone once the first file, `a.json`, is
/// put back.
#[test]
fn a_device_s_undo_stops_between_files_once_its_grant_is_gone() {
    let (h, clock) = world();
    let phone = phone(&h);
    the_night(&night(&h, &clock));
    let before = records(&h);
    let first = h.s.path.join("root/apps/desk/data/a.json");
    let ctx = Ctx::background()
        .standing(move || std::fs::read_to_string(&first).ok().as_deref() != Some("{\"n\":0}"));
    tick(&clock);
    let stopped = answered(&h, &ctx, &phone, "history.undo", &json!({"run": "night-1"}));
    assert_eq!(
        stopped["error"]["data"]["reason"], "unavailable",
        "{stopped}"
    );
    assert_eq!(stopped["error"]["data"]["detail"], "cancelled", "{stopped}");
    let data = &stopped["error"]["data"];
    let run = data["run"].as_str().expect("the undo's run");
    let files = data["files"].as_array().expect("what it did");
    assert_eq!(files.len(), 1, "{stopped}");
    assert_eq!(files[0]["ref"], "main:apps/desk/data/a.json", "{stopped}");
    assert_eq!(files[0]["state"], "restore", "{stopped}");
    assert!(files[0]["revision"].is_string(), "{stopped}");
    let undone = h.ok("history.list", json!({"run": run}));
    assert!(
        undone.to_string().contains("apps/desk/data/a.json"),
        "{undone}"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":0}"),
        "the first file is put back"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/b.json").as_deref(),
        Some("{\"b\":1}"),
        "nothing after it is removed"
    );
    assert!(!h.s.exists("root/apps/desk/data/c.json"), "nor made again");
    assert_eq!(records(&h), before + 1, "what it put back is recorded");
}

/// `refs` that name a file the device may not write refuse its whole
/// undo before anything is judged, as any call's Refs are checked against
/// its op; its plan, a read, shows such a file `refused`. `refs` that name
/// its app's receipts put them back.
#[test]
fn a_device_s_undo_names_only_files_it_may_write() {
    let (h, clock) = world();
    let phone = phone(&h);
    the_night(&night(&h, &clock));
    let kept = records(&h);
    for target in [LOG, THEIRS] {
        let refused = as_phone(
            &h,
            &phone,
            "history.undo",
            json!({"run": "night-1", "refs": [A, target]}),
        );
        assert_eq!(
            refused["error"]["data"]["reason"], "forbidden",
            "{target}: {refused}"
        );
        assert_eq!(refused["error"]["data"]["ref"], target, "{refused}");
        let plan = as_phone(
            &h,
            &phone,
            "history.plan",
            json!({"run": "night-1", "refs": [A, target]}),
        );
        assert_eq!(
            sorted(states(&plan["result"])),
            sorted(pairs(&[(A, "restore"), (target, "refused")])),
            "{plan}"
        );
    }
    assert_eq!(records(&h), kept, "nothing written");
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":1}")
    );
    tick(&clock);
    let named = as_phone(
        &h,
        &phone,
        "history.undo",
        json!({"run": "night-1", "refs": [A, RECEIPTS, TODO]}),
    );
    assert_eq!(
        sorted(states(&named["result"])),
        sorted(pairs(&[
            (A, "restore"),
            (RECEIPTS, "restore"),
            (TODO, "refused")
        ])),
        "{named}"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/receipts.json").as_deref(),
        Some("{\"version\":1,\"items\":[]}")
    );
    assert_eq!(h.s.text("root/notes/todo.md").as_deref(), Some("todo\n"));
}

/// The shell's undo of the night, undone by the device: the document the
/// shell removed is made again, as the device's own `file.create` would
/// make it; the instruction file is not.
#[test]
fn a_device_undoes_the_shell_s_undo_only_where_it_may_make_the_file() {
    let (h, clock) = world();
    let phone = phone(&h);
    let agent = night(&h, &clock);
    agent.create(RULES, "rules\n");
    agent.create(TODO, "todo\n");
    tick(&clock);
    let shell = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        sorted(states(&shell)),
        sorted(pairs(&[(RULES, "remove"), (TODO, "remove")]))
    );
    let run = shell["run"].as_str().unwrap().to_owned();
    tick(&clock);
    let undone = as_phone(&h, &phone, "history.undo", json!({ "run": run }));
    let undone = &undone["result"];
    assert_eq!(
        sorted(states(undone)),
        sorted(pairs(&[(RULES, "refused"), (TODO, "restore")])),
        "{undone}"
    );
    assert_eq!(file(undone, RULES)["error"]["op"], "create");
    assert_eq!(h.s.text("root/notes/todo.md").as_deref(), Some("todo\n"));
    assert!(!h.s.exists("root/notes/AGENTS.md"));
    let listed = h.ok("history.list", json!({"ref": TODO, "limit": 1}));
    assert_eq!(listed["entries"][0]["principal"], "device", "{listed}");
    assert_eq!(listed["entries"][0]["by"], "Test phone", "{listed}");
}

/// `history.restore` by a device: a kept revision written back as its
/// own `file.write` or `file.create` would write it, recorded as its
/// restore; refused where that call would be refused, through a link, and
/// by the app's rules.
#[test]
fn a_device_restores_where_its_own_write_would_and_nowhere_else() {
    let (h, clock) = world();
    let phone = phone(&h);
    the_night(&night(&h, &clock));
    let restore = |params: Value| as_phone(&h, &phone, "history.restore", params);

    // A replace in its app's data.
    tick(&clock);
    let current = revision_of("{\"n\":1}");
    let restored = restore(json!({"ref": A, "revision": revision_of("{\"n\":0}"),
        "baseRevision": current}));
    assert_eq!(
        restored["result"]["revision"],
        revision_of("{\"n\":0}"),
        "{restored}"
    );
    let listed = h.ok("history.list", json!({"ref": A, "limit": 1}));
    assert_eq!(
        (
            &listed["entries"][0]["op"],
            &listed["entries"][0]["principal"],
            &listed["entries"][0]["by"]
        ),
        (&json!("restore"), &json!("device"), &json!("Test phone")),
        "{listed}"
    );

    // A create: a document made again, never an instruction file.
    tick(&clock);
    for target in [RULES, TODO] {
        let base = h.ok("file.read", json!({ "ref": target }))["revision"].clone();
        h.ok("file.delete", json!({"ref": target, "baseRevision": base}));
    }
    let rules = restore(json!({"ref": RULES, "revision": revision_of("rules\n")}));
    assert_eq!(rules["error"]["data"]["reason"], "forbidden", "{rules}");
    assert_eq!(
        rules["error"]["data"]["op"], "write",
        "the method's op: {rules}"
    );
    assert!(!h.s.exists("root/notes/AGENTS.md"));
    let todo = restore(json!({"ref": TODO, "revision": revision_of("todo\n")}));
    assert_eq!(todo["result"]["revision"], revision_of("todo\n"), "{todo}");

    // Outside its apps, and another app's receipts.
    for (target, before, after) in [
        (LOG, "{\"log\":0}", "{\"log\":1}"),
        (THEIRS, "{\"version\":1,\"items\":[]}", RECEIPT),
    ] {
        let refused = restore(json!({"ref": target, "revision": revision_of(before),
            "baseRevision": revision_of(after)}));
        assert_eq!(
            refused["error"]["data"]["reason"], "forbidden",
            "{target}: {refused}"
        );
        assert_eq!(refused["error"]["data"]["op"], "write", "{refused}");
    }
    assert_eq!(
        h.s.text("root/apps/journal/data/log.json").as_deref(),
        Some("{\"log\":1}")
    );

    // A link put where its app's file was, to the journal's.
    std::fs::remove_file(h.s.path.join("root/apps/desk/data/a.json")).unwrap();
    h.s.symlink("root/apps/desk/data/a.json", "../../journal/data/log.json");
    let linked = restore(json!({"ref": A, "revision": revision_of("{\"n\":1}"),
        "baseRevision": revision_of("{\"log\":1}")}));
    assert_eq!(linked["error"]["data"]["reason"], "forbidden", "{linked}");
    assert_eq!(
        h.s.text("root/apps/journal/data/log.json").as_deref(),
        Some("{\"log\":1}"),
        "never written through the link"
    );

    // The app's rules: c.json's schema now refuses what the run deleted.
    h.s.file(
        "root/apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" }, "schemas": { "c.json": "schemas/c.json" } }"#,
    );
    h.s.file(
        "root/apps/desk/schemas/c.json",
        r#"{ "type": "object", "required": ["d"] }"#,
    );
    let ruled = restore(json!({"ref": C, "revision": revision_of("{\"c\":0}")}));
    assert_eq!(
        ruled["error"]["data"]["reason"], "schema_violation",
        "{ruled}"
    );
    assert!(!h.s.exists("root/apps/desk/data/c.json"));
}

/// Within one millisecond, history keeps no order of its own: a write of
/// another writer's in the millisecond of the run's last counts as made
/// since only when it left what the run left. So the shell's removal in
/// the millisecond of the device's restore leaves the device's undo of
/// that restore free to remove the file. Where a write that left those
/// bytes shares the millisecond, which came last cannot be told, and the
/// device's removal is refused: its own create, after its undo removed
/// the run's file, and its first create of a file it restores.
#[test]
fn a_device_s_removal_in_one_millisecond_goes_by_what_each_write_left() {
    let (h, clock) = world();
    let phone = phone(&h);
    // The shell removes what the device made; the device restores it in
    // the same millisecond, and then undoes its restore.
    let made = as_phone(
        &h,
        &phone,
        "file.create",
        json!({"ref": E, "content": "{\"e\":1}"}),
    );
    assert!(made["result"]["revision"].is_string(), "{made}");
    tick(&clock);
    let shell = h.ok(
        "history.undo",
        json!({"by": "Test phone", "since": "2000-01-01T00:00:00Z"}),
    );
    assert_eq!(states(&shell), pairs(&[(E, "remove")]), "{shell}");
    let back = as_phone(&h, &phone, "history.undo", json!({"run": shell["run"]}));
    assert_eq!(states(&back["result"]), pairs(&[(E, "restore")]), "{back}");
    let undo = json!({"run": back["result"]["run"]});
    let removed = as_phone(&h, &phone, "history.undo", undo);
    assert_eq!(
        states(&removed["result"]),
        pairs(&[(E, "remove")]),
        "{removed}"
    );
    assert!(!h.s.exists("root/apps/desk/data/e.json"));

    // A run makes a file; the device removes it and makes it again, all in
    // one millisecond: its undo of the run removes nothing.
    let night = Agent::new(&h, None, "night-2");
    night.create(B, "{\"b\":1}");
    let selection = json!({"run": "night-2"});
    let undone = as_phone(&h, &phone, "history.undo", selection.clone());
    assert_eq!(
        states(&undone["result"]),
        pairs(&[(B, "remove")]),
        "{undone}"
    );
    as_phone(
        &h,
        &phone,
        "file.create",
        json!({"ref": B, "content": "{\"b\":1}"}),
    );
    let again = as_phone(&h, &phone, "history.undo", selection);
    assert_eq!(
        states(&again["result"]),
        pairs(&[(B, "refused")]),
        "{again}"
    );
    assert!(h.s.exists("root/apps/desk/data/b.json"));

    // The device makes a file, the shell removes it, the device restores
    // it, all in one millisecond: whether its first create or its restore
    // came last cannot be told, so its undo of the restore removes nothing.
    tick(&clock);
    as_phone(
        &h,
        &phone,
        "file.create",
        json!({"ref": D, "content": "{\"d\":1}"}),
    );
    let since = json!({"by": "Test phone", "refs": [D], "since": "2000-01-01T00:00:00Z"});
    let shell = h.ok("history.undo", since);
    assert_eq!(states(&shell), pairs(&[(D, "remove")]), "{shell}");
    let back = as_phone(&h, &phone, "history.undo", json!({"run": shell["run"]}));
    assert_eq!(states(&back["result"]), pairs(&[(D, "restore")]), "{back}");
    let undo = json!({"run": back["result"]["run"]});
    let kept = as_phone(&h, &phone, "history.undo", undo.clone());
    assert_eq!(states(&kept["result"]), pairs(&[(D, "refused")]), "{kept}");
    assert_eq!(file(&kept["result"], D)["error"]["op"], "delete", "{kept}");
    assert!(h.s.exists("root/apps/desk/data/d.json"));
    let shell = h.ok("history.plan", undo);
    assert_eq!(states(&shell), pairs(&[(D, "remove")]), "{shell}");
}

/// A restore with no base makes the file, and a refusal of it names
/// `write`, the method's op, as every refusal of `history.restore` does,
/// also for a capability that may write a file there but not make one,
/// which no device's grants give today.
#[test]
fn a_restore_that_may_not_make_the_file_names_write() {
    let (h, clock) = world();
    the_night(&night(&h, &clock));
    let writer = Principal::device("d-00000000000000b2");
    h.d.mint(Capability {
        principal: writer.clone(),
        grants: vec![
            Grant::new(
                SourceId::main(),
                Rel::root(),
                OpSet::of(&[Op::Read, Op::List]),
            ),
            Grant::new(
                SourceId::main(),
                Rel::parse("apps/desk/data").unwrap(),
                OpSet::of(&[Op::Write]),
            ),
        ],
        hosts: Vec::new(),
        agent: None,
    });
    tick(&clock);
    let made = as_phone(
        &h,
        &writer,
        "history.restore",
        json!({"ref": C, "revision": revision_of("{\"c\":0}")}),
    );
    assert_eq!(made["error"]["data"]["reason"], "forbidden", "{made}");
    assert_eq!(
        made["error"]["data"]["op"], "write",
        "the method's op: {made}"
    );
    assert!(!h.s.exists("root/apps/desk/data/c.json"));
}

/// A restore with no base in an app whose `data/` is a link out of the
/// source is refused as a link where it counts the folder's files, naming
/// `write`, the method's op, as every refusal of `history.restore` does.
#[test]
fn a_restore_into_a_linked_data_folder_names_write() {
    let (h, clock) = world();
    the_night(&night(&h, &clock));
    h.s.file("root/apps/linked/app.html", "<p>");
    h.s.dir("outside");
    h.s.symlink("root/apps/linked/data", h.s.path.join("outside"));
    tick(&clock);
    let (reason, data) = h.fails(
        "history.restore",
        json!({"ref": "main:apps/linked/data/c.json", "revision": revision_of("{\"c\":0}")}),
    );
    assert_eq!(
        (reason.as_str(), &data["detail"]),
        ("forbidden", &json!("link")),
        "{data}"
    );
    assert_eq!(data["op"], "write", "the method's op: {data}");
    assert!(!h.s.exists("outside/c.json"));
}

/// A file of a source the device does not read is never named to it: its
/// plan and its undo leave it out, before the bound counts, and the undo
/// leaves it as the run left it.
#[test]
fn a_device_never_hears_of_a_file_it_may_not_read() {
    let (h, clock) = with_other();
    h.s.file("other/x.json", "{}");
    in_other(&h, "other", "night-1");
    Agent::new(&h, Some(&clock), "night-1").write(A, "{\"n\":1}");
    let phone = phone(&h);
    for method in ["history.plan", "history.undo"] {
        tick(&clock);
        let answer = as_phone(&h, &phone, method, json!({"run": "night-1"}));
        assert_eq!(
            states(&answer["result"]),
            pairs(&[(A, "restore")]),
            "{method}: {answer}"
        );
        assert!(!answer.to_string().contains("other:"), "{answer}");
    }
    assert_eq!(h.s.text("other/x.json").as_deref(), Some("{\"o\":1}"));
    let shell = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(shell["files"][1]["ref"], OTHER, "the shell hears of it");
}

/// A device's restore makes no file a manifest names as its app's entry,
/// as its own `file.create` makes none (`spec/capabilities.md` §1): it is
/// refused, naming `write`, and nothing is made.
#[test]
fn a_device_s_restore_makes_no_file_a_manifest_names_as_its_entry() {
    let (h, clock) = world();
    let phone = phone(&h);
    const TODAY: &str = "main:diary/data/days/today.md";
    h.s.dir("root/diary/data/days");
    let made = h.ok("file.create", json!({"ref": TODAY, "content": "today\n"}));
    tick(&clock);
    h.ok(
        "file.delete",
        json!({"ref": TODAY, "baseRevision": made["revision"]}),
    );
    h.s.file(
        "root/diary/arti.json",
        r#"{ "arti": 2, "entry": "data/days/Today.md" }"#,
    );
    tick(&clock);
    let restored = as_phone(
        &h,
        &phone,
        "history.restore",
        json!({"ref": TODAY, "revision": revision_of("today\n")}),
    );
    assert_eq!(
        restored["error"]["data"]["reason"], "forbidden",
        "{restored}"
    );
    assert_eq!(restored["error"]["data"]["op"], "write", "{restored}");
    assert!(!h.s.exists("root/diary/data/days/today.md"));
    let other = as_phone(
        &h,
        &phone,
        "file.create",
        json!({"ref": "main:diary/data/days/other.md", "content": "x"}),
    );
    assert!(
        other.get("result").is_some(),
        "a document beside it: {other}"
    );
}

/// A device's undo makes again no file a manifest now names as its app's
/// entry: its plan and its undo show it refused, as its own `file.create`
/// would be, and the file stays removed.
#[test]
fn a_device_s_undo_makes_again_no_file_a_manifest_names_as_its_entry() {
    let (h, clock) = world();
    let phone = phone(&h);
    let agent = night(&h, &clock);
    agent.create(TODO, "todo\n");
    tick(&clock);
    let shell = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(states(&shell), pairs(&[(TODO, "remove")]), "{shell}");
    let run = shell["run"].as_str().unwrap().to_owned();
    h.s.file(
        "root/notes/arti.json",
        r#"{ "arti": 2, "entry": "todo.md" }"#,
    );
    tick(&clock);
    let plan = as_phone(&h, &phone, "history.plan", json!({ "run": run }));
    assert_eq!(
        states(&plan["result"]),
        pairs(&[(TODO, "refused")]),
        "{plan}"
    );
    let undone = as_phone(&h, &phone, "history.undo", json!({ "run": run }));
    let undone = &undone["result"];
    assert_eq!(states(undone), pairs(&[(TODO, "refused")]), "{undone}");
    assert_eq!(
        file(undone, TODO)["error"]["reason"],
        "forbidden",
        "{undone}"
    );
    assert_eq!(file(undone, TODO)["error"]["op"], "create", "{undone}");
    assert!(!h.s.exists("root/notes/todo.md"));
}
