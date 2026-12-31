//! What named agents propose, as a window sees and answers it (decision 50):
//! an accept is the accepter's own write, checked again, landing
//! only at the Ref the proposal names; history keeps whose bytes they
//! were and the run they were made in.

use super::propose::{ANSWER, desk};
use super::*;
use crate::policy::PrincipalKind;
use crate::rpc::McpGrants;
use crate::rpc::api::METHODS;

const BOARD: &str = "main:apps/tasks/data/board.json";
const ORIGINAL: &str = "{ \"version\": 1 }";

fn scout(h: &Harness) -> Principal {
    let apps = vec!["main:apps/tasks".to_owned(), "main:apps/desk".to_owned()];
    let grants = McpGrants {
        agent: Some("scout".into()),
        apps: apps.clone(),
        propose_edit: apps.clone(),
        propose_code: apps,
        ..McpGrants::default()
    };
    h.d.mint_mcp(&Ctx::background(), "x", &grants).unwrap()
}

/// What `who` is answered for `method`, the call naming `run`.
fn in_run(h: &Harness, who: &Principal, run: &str, method: &str, params: Value) -> Value {
    answered(h, &Ctx::background().running(run), who, method, &params)
}

/// `scout` proposes `content` for the board, in `run`; the proposal's id.
fn propose_board(h: &Harness, who: &Principal, content: &str, run: &str) -> String {
    let kept = in_run(
        h,
        who,
        run,
        "file.write",
        json!({"ref": BOARD, "content": content, "baseRevision": revision_of(ORIGINAL)}),
    );
    kept["result"]["proposal"]
        .as_str()
        .unwrap_or_else(|| panic!("a proposal: {kept}"))
        .to_owned()
}

fn listed(h: &Harness, params: Value) -> Value {
    h.ok("proposals.list", params)
}

fn accepted(h: &Harness, ids: &[&str]) -> Vec<Value> {
    h.ok("proposals.accept", json!({"ids": ids}))["proposals"]
        .as_array()
        .unwrap()
        .clone()
}

/// A test secret, never a real one.
const SECRET: &str = "00000000000000000000000000000000000000000000000000000000000000a2";

/// The device `Test phone`, given `apps/tasks`, authenticated and minted
/// as the listener mints it.
fn phone(h: &Harness) -> Principal {
    let record = json!({"version": 1, "on": true, "port": 7790, "devices": [{
        "id": "d-00000000000000a2", "name": "Test phone",
        "secret": crate::rpc::secret_digest(SECRET), "apps": ["main:apps/tasks"]
    }]});
    h.s.file("state/devices.json", &record.to_string());
    let settings = h.d.device_settings(&Ctx::background());
    let record = settings.authenticate(SECRET).expect("its own secret");
    h.d.mint_device(&Ctx::background(), record)
}

/// `spec/events.md` §3: an accept's write is its accepter's, known to the
/// watch before its change. A window that closes between the change and
/// the accept's answer — as one does when the flush and the history record
/// that follow outlast `WatchCoalesceMs` — waits for it: the device that
/// accepts hears nothing of its own write, as a writer hears nothing of
/// its own, and every other subscriber hears it as `self`. A replace, a
/// create, and a delete.
#[test]
fn an_accepted_write_is_its_accepters_own_however_soon_its_change_is_seen() {
    let mut h = Harness::with(apps);
    watch_by_hand(&mut h);
    let scout = scout(&h);
    let phone = phone(&h);
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let data = json!({"dir": "main:apps/tasks/data"});
    for who in [&guest, &phone] {
        h.as_(who, "watch.subscribe", data.clone()).unwrap();
    }
    h.ok("watch.subscribe", data);
    let new = "main:apps/tasks/data/new.json";
    let by_the_phone =
        |refs: &[&str]| vec![told(&guest.id, refs, "self"), told("shell", refs, "self")];
    let proposal = |method: &str, params: Value| {
        let kept = in_run(&h, &scout, "r", method, params);
        kept["result"]["proposal"]
            .as_str()
            .unwrap_or_else(|| panic!("a proposal: {kept}"))
            .to_owned()
    };
    let accept = |id: &str| {
        let answer = h
            .as_(&phone, "proposals.accept", json!({"ids": [id]}))
            .unwrap();
        assert_eq!(answer["proposals"][0]["state"], "accepted", "{answer}");
    };

    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let heard = heard_at_each_change(&h, || accept(&id));
    assert_eq!(heard, by_the_phone(&[BOARD]), "a replace");
    let id = proposal(
        "file.create",
        json!({"ref": new, "content": "{\"version\":1}"}),
    );
    let heard = heard_at_each_change(&h, || accept(&id));
    assert_eq!(heard, by_the_phone(&[new]), "a create");
    let id = proposal(
        "file.delete",
        json!({"ref": new, "baseRevision": revision_of("{\"version\":1}")}),
    );
    let heard = heard_at_each_change(&h, || accept(&id));
    assert_eq!(heard, by_the_phone(&[new]), "a delete");
    assert!(!h.s.exists("root/apps/tasks/data/new.json"));
}

#[test]
fn an_accepted_proposal_is_the_accepters_write_with_the_agent_and_its_run() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let content = "{\"version\":1,\"n\":2}";
    let id = propose_board(&h, &scout, content, "nightly-1");

    let list = listed(&h, json!({}));
    assert_eq!(list["truncated"], false, "{list}");
    let entry = &list["proposals"][0];
    assert_eq!(
        (
            &entry["id"],
            &entry["agent"],
            &entry["ref"],
            &entry["op"],
            &entry["state"]
        ),
        (
            &json!(id),
            &json!("scout"),
            &json!(BOARD),
            &json!("write"),
            &json!("waiting")
        ),
        "{list}"
    );
    assert_eq!(entry["base"], revision_of(ORIGINAL), "{entry}");
    assert_eq!(entry["revision"], revision_of(content), "{entry}");
    assert_eq!(
        (&entry["size"], &entry["run"]),
        (&json!(19), &json!("nightly-1"))
    );
    assert!(entry["at"].is_string(), "{entry}");
    assert_eq!(entry["app"], "main:apps/tasks", "{entry}");

    let read = h.ok("proposals.read", json!({"id": id}));
    assert_eq!(
        read,
        json!({"id": id, "ref": BOARD, "app": "main:apps/tasks", "size": 19,
            "encoding": "utf8", "content": content})
    );

    let done = accepted(&h, &[&id]);
    assert_eq!(
        done,
        vec![json!({"id": id, "state": "accepted", "revision": revision_of(content)})]
    );
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").as_deref(),
        Some(content)
    );
    assert_eq!(listed(&h, json!({}))["proposals"], json!([]), "dropped");
    let again = accepted(&h, &[&id]);
    assert_eq!(again, vec![json!({"id": id, "state": "gone"})]);

    // History says whose bytes they were and the run they were made in;
    // the write is the shell's, which names no `by`.
    let entries = h.ok("history.list", json!({"ref": BOARD}))["entries"].clone();
    let entry = &entries[0];
    assert_eq!(
        (
            &entry["op"],
            &entry["principal"],
            &entry["proposed"],
            &entry["run"]
        ),
        (
            &json!("write"),
            &json!("shell"),
            &json!("scout"),
            &json!("nightly-1")
        ),
        "{entries}"
    );
    assert_eq!(entry.get("by"), None, "{entry}");
    // A selection by the agent's name takes what was accepted from it.
    let by = h.ok("history.list", json!({"by": "scout"}))["entries"].clone();
    assert_eq!(by.as_array().map(Vec::len), Some(1), "{by}");
    // And an accepted run is undone as any run is.
    let plan = h.ok("history.plan", json!({"run": "nightly-1"}));
    assert_eq!(plan["files"][0]["ref"], BOARD, "{plan}");
    let undone = h.ok("history.undo", json!({"run": "nightly-1"}));
    assert_eq!(undone["files"][0]["state"], "restore", "{undone}");
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").as_deref(),
        Some(ORIGINAL)
    );
}

/// A proposal made over the caller's earlier one but guarded by the disk,
/// as a view's save is, was made where its caller read the disk: it is
/// based there, and waits, though the disk moved since the first.
#[test]
fn a_proposal_guarded_by_the_disk_is_based_where_its_caller_read_it() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let first = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let moved = "{ \"version\": 1, \"moved\": true }";
    h.s.file("root/apps/tasks/data/board.json", moved);
    let saved = tool(
        &h,
        &scout,
        "arti_save",
        json!({"app": "main:apps/tasks", "file": "data/board.json",
            "data": {"version": 1, "n": 3}, "baseRevision": revision_of(moved)}),
    )
    .unwrap();
    let second = saved["proposal"].as_str().unwrap();
    assert_ne!(second, first, "a later version has its own id");
    let list = listed(&h, json!({}));
    assert_eq!(list["proposals"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["proposals"][0]["state"], "waiting", "{list}");
    let done = accepted(&h, &[second]);
    assert_eq!(done[0]["state"], "accepted", "{done:?}");
    let written = h.s.text("root/apps/tasks/data/board.json").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&written).unwrap(),
        json!({"version": 1, "n": 3})
    );
}

/// A folder now where a proposal's file was, or a file that cannot be
/// read, makes it stale and leaves the list as it is.
#[test]
fn a_proposal_whose_file_cannot_be_read_is_stale_and_listed() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let board = h.s.root_path().join("apps/tasks/data/board.json");
    std::fs::remove_file(&board).unwrap();
    std::fs::create_dir(&board).unwrap();
    let list = listed(&h, json!({}));
    assert_eq!(
        (&list["proposals"][0]["id"], &list["proposals"][0]["state"]),
        (&json!(id), &json!("stale")),
        "{list}"
    );
}

/// A proposal whose bytes are gone while its record is there is damaged,
/// never taken for one that is not there.
#[test]
fn a_proposal_whose_bytes_are_gone_is_damaged_not_absent() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let bytes = h.s.path.join(format!("state/proposals/scout/{id}.bytes"));
    std::fs::remove_file(bytes).unwrap();
    let (why, _) = h.fails("proposals.read", json!({"id": id}));
    assert_eq!(why, "internal");
}

/// A run outside its grammar is dropped from a proposal, as from a
/// write's record: the proposal is kept with no run, listed, and
/// accepted, and the agent proposes again over it.
#[test]
fn a_run_out_of_its_grammar_is_dropped_from_a_proposal() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "Nightly 4");
    let list = listed(&h, json!({}));
    assert_eq!(list["truncated"], false, "{list}");
    let entry = &list["proposals"][0];
    assert_eq!(entry["id"], json!(id), "{list}");
    assert_eq!(entry.get("run"), None, "{list}");
    let again = in_run(
        &h,
        &scout,
        &"x".repeat(65),
        "file.write",
        json!({"ref": BOARD, "content": "{\"version\":1,\"n\":3}",
            "baseRevision": revision_of("{\"version\":1,\"n\":2}")}),
    );
    let second = again["result"]["proposal"]
        .as_str()
        .unwrap_or_else(|| panic!("{again}"))
        .to_owned();
    let done = accepted(&h, &[&second]);
    assert_eq!(done[0]["state"], "accepted", "{done:?}");
}

/// An agent's folder in the store that is a link is never followed: the
/// agent it names proposes nothing through it, and the folder it leads to
/// keeps every proposal and its bytes. A record that names a door no
/// agent comes through is no proposal.
#[test]
fn the_store_follows_no_link_and_takes_no_door_but_an_agents() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let store = h.s.path.join("state/proposals");
    std::os::unix::fs::symlink("scout", store.join("alice")).unwrap();
    let apps = vec!["main:apps/tasks".to_owned()];
    let alice =
        h.d.mint_mcp(
            &Ctx::background(),
            "y",
            &McpGrants {
                agent: Some("alice".into()),
                apps: apps.clone(),
                propose_edit: apps,
                ..McpGrants::default()
            },
        )
        .unwrap();
    let (why, _) = h
        .as_(
            &alice,
            "file.write",
            json!({"ref": BOARD, "content": "{\"version\":1,\"n\":9}",
                "baseRevision": revision_of(ORIGINAL)}),
        )
        .unwrap_err();
    assert_eq!(why, "internal", "a linked folder is refused");
    let read = h.ok("proposals.read", json!({"id": id}));
    assert_eq!(read["content"], "{\"version\":1,\"n\":2}", "{read}");
    std::fs::remove_file(store.join("alice")).unwrap();

    let record = std::fs::read_dir(store.join("scout"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .unwrap();
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains("\"principal\":\"mcp\""), "{text}");
    std::fs::write(
        &record,
        text.replace("\"principal\":\"mcp\"", "\"principal\":\"shell\""),
    )
    .unwrap();
    let list = listed(&h, json!({}));
    assert_eq!(list["proposals"], json!([]), "{list}");
    assert_eq!(list["unreadable"][0]["agent"], "scout", "{list}");
    assert_eq!(list["truncated"], false, "{list}");
}

/// The Agents settings as the shell writes them, `named` holding `sets`;
/// the new revision.
fn set_named(h: &Harness, sets: Value) -> String {
    let base = h.ok("access.get", json!({}))["revision"].clone();
    let set = h.ok(
        "access.set",
        json!({"access": {"version": 1, "named": sets}, "baseRevision": base}),
    );
    set["revision"].as_str().unwrap().to_owned()
}

/// A set the settings did not hold by its name begins with no proposals,
/// and a set the user removes takes its own with it. A set the user
/// changes keeps its own.
#[test]
fn a_set_new_to_its_name_inherits_no_proposals() {
    let h = Harness::with(apps);
    let proposer = json!({"scout": {"apps": [
        {"ref": "main:apps/tasks", "visible": true, "edit": "propose"}]}});
    let minted = |h: &Harness| {
        let ctx = Ctx::background();
        let grants = h.d.agent_settings(&ctx, Some("scout")).grants;
        h.d.mint_mcp(&ctx, "x", &grants).unwrap()
    };
    set_named(&h, proposer.clone());
    let scout = minted(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");

    let changed = json!({"scout": {"readAll": true, "apps": [
        {"ref": "main:apps/tasks", "visible": true, "edit": "propose"}]}});
    set_named(&h, changed);
    assert_eq!(listed(&h, json!({}))["proposals"][0]["id"], json!(id));
    let read = h
        .as_(&minted(&h), "file.read", json!({"ref": BOARD}))
        .unwrap();
    assert_eq!(read["proposal"], json!(id), "a changed set keeps its own");

    set_named(&h, json!({"other": {"readAll": true}}));
    assert_eq!(
        listed(&h, json!({}))["proposals"],
        json!([]),
        "a removed set takes its proposals with it"
    );
    assert!(
        crate::testing::tree(&h.s.path.join("state/proposals/scout")).is_empty(),
        "nothing of it is left"
    );
    // Left by a set removed when the store could not drop it, a proposal
    // is not the next set's of that name.
    set_named(&h, proposer.clone());
    let scout = minted(&h);
    propose_board(&h, &scout, "{\"version\":1,\"n\":3}", "r");
    h.s.file(
        "state/agents.json",
        &serde_json::to_string(&json!({"version": 1, "named": {}})).unwrap(),
    );
    set_named(&h, proposer);
    let scout = minted(&h);
    let read = h.as_(&scout, "file.read", json!({"ref": BOARD})).unwrap();
    assert_eq!(read.get("proposal"), None, "{read}");
    assert_eq!(read["content"], ORIGINAL);
    assert_eq!(listed(&h, json!({}))["proposals"], json!([]));
}

/// An accept judges the file again as a proposal of the level it was made
/// under would be judged now, never by the set as it is: a file proposed
/// as data that became its app's entry, a create of the entry its
/// manifest names now, and code proposed in a folder that is no app now
/// are `stale`, with the level as the detail, and written nowhere; one
/// that still fits is written.
#[test]
fn an_accept_judges_the_file_by_the_level_it_was_proposed_under() {
    let h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/tasks/data/view.html", "<p>old");
    });
    let scout = scout(&h);
    let kept = |method: &str, params: Value| {
        let kept = in_run(&h, &scout, "r", method, params);
        kept["result"]["proposal"]
            .as_str()
            .unwrap_or_else(|| panic!("a proposal: {kept}"))
            .to_owned()
    };
    let made = |r: &str| kept("file.create", json!({"ref": r, "content": "<p>new"}));
    let view = kept(
        "file.write",
        json!({"ref": "main:apps/tasks/data/view.html", "content": "<p>new",
               "baseRevision": revision_of("<p>old")}),
    );
    let note = made("main:apps/tasks/data/note.md");
    let entry = made("main:apps/tasks/data/entry.html");
    let style = made("main:apps/tasks/style.css");
    let manifest = |entry: &str| {
        h.s.file(
            "root/apps/tasks/arti.json",
            &format!(
                r#"{{ "arti": 2, "entry": "{entry}", "schemas": {{ "board.json": "schemas/board.v1.json" }} }}"#
            ),
        );
    };
    let stale = |id: &str| {
        let answered = accepted(&h, &[id]);
        assert_eq!(answered[0]["state"], "stale", "{answered:?}");
        assert_eq!(answered[0]["detail"], "level", "{answered:?}");
    };

    manifest("data/view.html");
    stale(&view);
    assert_eq!(
        std::fs::read_to_string(h.s.path.join("root/apps/tasks/data/view.html")).unwrap(),
        "<p>old"
    );
    let answered = accepted(&h, &[&note]);
    assert_eq!(answered[0]["state"], "accepted", "{answered:?}");

    // Its entry missing, the folder is no app.
    manifest("data/entry.html");
    stale(&entry);
    assert!(!h.s.path.join("root/apps/tasks/data/entry.html").exists());
    stale(&style);
    assert!(!h.s.path.join("root/apps/tasks/style.css").exists());
}

/// A record this core cannot read, here a later version's, never fails
/// its agent's read or listing: it is passed over, and the disk shows. A
/// window, the shell, lists it as what it is, by an id made from its
/// file's name, and `proposals.reject` removes it; it reads and accepts
/// nothing of it, and a device is not shown it.
#[test]
fn a_record_it_cannot_read_never_fails_its_agent_and_a_window_removes_it() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let folder = h.s.path.join("state/proposals/scout");
    let record = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .unwrap();
    let text = std::fs::read_to_string(&record).unwrap();
    std::fs::write(&record, text.replace(r#""version":1"#, r#""version":2"#)).unwrap();

    let read = h.as_(&scout, "file.read", json!({"ref": BOARD})).unwrap();
    assert_eq!(read["content"], ORIGINAL, "{read}");
    assert_eq!(read.get("proposal"), None, "{read}");
    let listing = h
        .as_(
            &scout,
            "catalog.list",
            json!({"ref": "main:apps/tasks/data"}),
        )
        .unwrap();
    assert!(listing.to_string().contains("board.json"), "{listing}");

    let list = listed(&h, json!({}));
    assert_eq!(list["proposals"], json!([]), "{list}");
    assert_eq!(list["truncated"], false, "{list}");
    let unread = list["unreadable"].as_array().unwrap().clone();
    assert_eq!(unread.len(), 1, "{list}");
    assert_eq!(unread[0]["agent"], "scout");
    let unread = unread[0]["id"].as_str().unwrap().to_owned();
    assert!(crate::proposals::is_id(&unread) && unread != id, "{unread}");
    let (reason, _) = h.fails("proposals.read", json!({"id": unread}));
    assert_eq!(reason, "internal");
    let answered = accepted(&h, &[&unread]);
    assert_eq!(answered[0]["state"], "refused", "{answered:?}");
    assert!(record.exists());

    h.ok("proposals.reject", json!({"ids": [unread]}));
    assert!(!record.exists());
    let list = listed(&h, json!({}));
    assert_eq!(list.get("unreadable"), None, "{list}");
    assert_eq!(list["proposals"], json!([]), "{list}");
}

/// What age dropped is swept when a window lists, for every agent, as at
/// that agent's own next proposal: an agent that proposes no more leaves
/// nothing behind.
#[test]
fn a_window_s_list_sweeps_what_age_dropped_for_every_agent() {
    let clock = Arc::new(crate::clock::fake::FakeClock::at_day(crate::testing::DAY));
    let s = Scratch::new();
    apps(&s);
    let d = Dispatcher::with_clock(
        Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: s.root_path(),
            }],
            state: Some(s.path.join("state")),
            workspace: None,
        },
        clock.clone(),
    )
    .unwrap();
    let h = Harness { s, d };
    let scout = scout(&h);
    propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let folder = h.s.path.join("state/proposals/scout");
    assert_eq!(
        crate::testing::tree(&folder).len(),
        2,
        "a record and its bytes"
    );
    clock.advance(std::time::Duration::from_secs(
        (crate::limits::PROPOSALS_MAX_AGE_DAYS + 1) * 24 * 60 * 60,
    ));
    assert_eq!(listed(&h, json!({}))["proposals"], json!([]));
    assert!(crate::testing::tree(&folder).is_empty(), "swept");
}

/// `access.get` names each entry, of the shared set and every named set,
/// that names nothing now: no app's folder is there for an app entry,
/// nothing for a folder entry, which may name a file, or no source of its
/// id is mounted. A window can show it; the settings stay as written.
#[test]
fn the_settings_say_which_entries_name_nothing_now() {
    let h = Harness::with(apps);
    let base = h.ok("access.get", json!({}))["revision"].clone();
    h.ok(
        "access.set",
        json!({"access": {"version": 1,
            "apps": [{"ref": "main:apps/tasks", "visible": true}],
            "folders": [{"ref": "elsewhere:notes"}],
            "named": {"scout": {"apps": [
                {"ref": "main:apps/gone", "visible": true, "edit": "propose"},
                {"ref": "main:apps/tasks/data/board.json", "visible": true},
                {"ref": "main:apps/tasks", "visible": true}],
                "folders": [{"ref": "main:apps/tasks/arti.json"},
                    {"ref": "main:apps/tasks/gone.md"}]}}},
            "baseRevision": base}),
    );
    let got = h.ok("access.get", json!({}));
    assert_eq!(
        got["missing"],
        json!([
            "elsewhere:notes",
            "main:apps/gone",
            "main:apps/tasks/data/board.json",
            "main:apps/tasks/gone.md"
        ]),
        "{got}"
    );
    assert_eq!(
        got["access"]["named"]["scout"]["apps"][0]["ref"],
        "main:apps/gone"
    );
}

/// Settings that do not parse hold no name, as minting reads them: a set
/// written over them begins with no proposals.
#[test]
fn settings_that_do_not_parse_hold_no_name() {
    let h = Harness::with(apps);
    let proposer = json!({"scout": {"apps": [
        {"ref": "main:apps/tasks", "visible": true, "edit": "propose"}]}});
    set_named(&h, proposer.clone());
    let ctx = Ctx::background();
    let grants = h.d.agent_settings(&ctx, Some("scout")).grants;
    let scout = h.d.mint_mcp(&ctx, "x", &grants).unwrap();
    propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    h.s.file("state/agents.json", "{ oops");
    set_named(&h, proposer);
    assert_eq!(listed(&h, json!({}))["proposals"], json!([]));
}

#[test]
fn a_stale_proposal_stays_and_reject_drops_what_the_caller_may_write() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let made = in_run(
        &h,
        &scout,
        "r",
        "file.create",
        json!({"ref": "main:apps/tasks/data/new.json", "content": "{\"version\":1}"}),
    );
    let made = made["result"]["proposal"].as_str().unwrap().to_owned();
    // The file moves on, and a file is made where a create was proposed.
    h.ok(
        "file.write",
        json!({"ref": BOARD, "content": "{\"version\":1,\"n\":9}", "baseRevision": revision_of(ORIGINAL)}),
    );
    h.ok(
        "file.create",
        json!({"ref": "main:apps/tasks/data/new.json", "content": "{\"version\":1,\"x\":1}"}),
    );
    let list = listed(&h, json!({}));
    let states: Vec<&Value> = list["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["state"])
        .collect();
    assert_eq!(states, [&json!("stale"), &json!("stale")], "{list}");
    let done = accepted(&h, &[&id, &made]);
    assert_eq!(
        done,
        vec![
            json!({"id": id, "state": "stale", "detail": "changed"}),
            json!({"id": made, "state": "stale", "detail": "changed"})
        ]
    );
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").as_deref(),
        Some("{\"version\":1,\"n\":9}"),
        "a stale proposal writes nothing"
    );
    assert_eq!(
        listed(&h, json!({}))["proposals"].as_array().map(Vec::len),
        Some(2)
    );
    assert_eq!(
        h.ok(
            "proposals.reject",
            json!({"ids": [id, made, "p-0000000000000000"]})
        ),
        json!({})
    );
    assert_eq!(listed(&h, json!({}))["proposals"], json!([]));
}

#[test]
fn the_list_narrows_by_agent_and_folder_and_a_proposed_delete_reads_empty() {
    let h = Harness::with(|s| {
        apps(s);
        desk(s);
    });
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let gone = in_run(
        &h,
        &scout,
        "r",
        "file.delete",
        json!({"ref": "main:apps/desk/data/waiting.json",
            "baseRevision": revision_of(r#"{"version": 1, "items": []}"#)}),
    );
    let gone = gone["result"]["proposal"].as_str().unwrap().to_owned();
    let ids = |params: Value| -> Vec<String> {
        listed(&h, params)["proposals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        ids(json!({"app": "main:apps/tasks"})),
        std::slice::from_ref(&id)
    );
    assert_eq!(
        ids(json!({"app": "main:apps/desk"})),
        std::slice::from_ref(&gone)
    );
    assert_eq!(ids(json!({"agent": "other"})), Vec::<String>::new());
    assert_eq!(ids(json!({"agent": "scout"})).len(), 2);
    let delete = &listed(&h, json!({"app": "main:apps/desk"}))["proposals"][0];
    assert_eq!(
        (
            delete["op"].as_str(),
            delete.get("size"),
            delete.get("revision")
        ),
        (Some("delete"), None, None),
        "{delete}"
    );
    assert_eq!(
        h.ok("proposals.read", json!({"id": gone})),
        json!({"id": gone, "ref": "main:apps/desk/data/waiting.json",
            "app": "main:apps/desk", "size": 0, "encoding": "utf8", "content": ""})
    );
    let (why, _) = h.fails("proposals.read", json!({"id": "p-0000000000000000"}));
    assert_eq!(why, "not_found");
    let done = accepted(&h, &[&gone]);
    assert_eq!(done, vec![json!({"id": gone, "state": "accepted"})]);
    assert!(!h.s.exists("root/apps/desk/data/waiting.json"));
}

/// The bytes are the agent's: an accept meets the rules of the agent's
/// door, the rule that only a window answers an app among them, whoever
/// accepts.
#[test]
fn an_accept_meets_the_rules_of_the_agents_door() {
    let h = Harness::with(|s| {
        apps(s);
        desk(s);
        s.file(
            "root/apps/desk/arti.json",
            r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"},
                "waiting": {"file": "waiting.json"}}"#,
        );
    });
    let scout = scout(&h);
    let kept = in_run(
        &h,
        &scout,
        "r",
        "file.create",
        json!({"ref": ANSWER, "content": json!({"version": 1,
            "id": "a-72449e00c33658fb97246f6bf6663dd5", "at": "2026-12-19T10:15:00Z",
            "kind": "answer", "item": "run-42", "digest": "sha256:9f2c", "allow": false})
            .to_string()}),
    );
    let id = kept["result"]["proposal"]
        .as_str()
        .unwrap_or_else(|| panic!("kept while any door answers: {kept}"))
        .to_owned();
    // The app now says only a window answers it.
    h.s.file(
        "root/apps/desk/arti.json",
        r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"},
            "waiting": {"file": "waiting.json", "answers": "window"}}"#,
    );
    let done = accepted(&h, &[&id]);
    assert_eq!(done[0]["state"], "refused", "{done:?}");
    assert_eq!(
        (&done[0]["error"]["reason"], &done[0]["error"]["detail"]),
        (&json!("forbidden"), &json!("window")),
        "{done:?}"
    );
    assert!(!h.s.exists("root/apps/desk/data/outbox"), "nothing written");
    assert_eq!(
        listed(&h, json!({}))["proposals"][0]["id"],
        json!(id),
        "a refused proposal stays"
    );
}

/// A caller that may read a proposal's file but not list the folder of
/// its app is not given the app; the shell, which may, is.
#[test]
fn the_app_is_given_only_to_a_caller_that_may_list_its_folder() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let board = Rel::parse("apps/tasks/data/board.json").unwrap();
    let reader = Principal::device("d-00000000000000aa");
    h.d.mint(Capability {
        principal: reader.clone(),
        grants: vec![
            Grant::new(SourceId::main(), board.clone(), OpSet::of(&[Op::Read])).files(vec![board]),
        ],
        hosts: Vec::new(),
        agent: None,
    });
    let listed = h.as_(&reader, "proposals.list", json!({})).unwrap();
    assert_eq!(listed["proposals"][0]["id"], json!(id), "{listed}");
    assert_eq!(listed["proposals"][0].get("app"), None, "{listed}");
    let read = h.as_(&reader, "proposals.read", json!({"id": id})).unwrap();
    assert_eq!(read.get("app"), None, "{read}");
    let shown = listed_app(&h);
    assert_eq!(shown, json!("main:apps/tasks"));
}

/// The app the shell is shown for the newest proposal.
fn listed_app(h: &Harness) -> Value {
    listed(h, json!({}))["proposals"][0]["app"].clone()
}

/// `artidir put --propose --as` (`spec/cli.md` §1): minted only for a
/// name the Agents settings hold, its write is never a write, and its
/// proposal is accepted under the rules of the CLI's door.
#[test]
fn a_cli_proposal_is_one_held_names_and_meets_the_clis_door() {
    let h = Harness::with(|s| {
        apps(s);
        desk(s);
        s.file(
            "root/apps/desk/arti.json",
            r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"},
                "waiting": {"file": "waiting.json"}}"#,
        );
    });
    let cli = |target: &str, name: &str| {
        h.d.mint_cli(
            &Ctx::background(),
            &crate::rpc::CliGrants {
                put: Some(target.into()),
                propose: Some(name.into()),
                ..crate::rpc::CliGrants::default()
            },
        )
    };
    let refused = |r: Result<Principal, crate::rpc::MintError>| match r {
        Err(error) => error.to_string(),
        Ok(_) => panic!("minted"),
    };
    assert!(refused(cli(BOARD, "scout")).contains("no agent named scout"));
    assert!(refused(cli(BOARD, "Scout")).contains("not an agent's name"));
    h.s.file(
        "state/agents.json",
        r#"{"version": 1, "named": {"scout": {}}}"#,
    );
    assert!(refused(cli(BOARD, "other")).contains("no agent named other"));

    let before = h.s.text("root/apps/tasks/data/board.json");
    let put = cli(BOARD, "scout").unwrap();
    let kept = in_run(
        &h,
        &put,
        "r-1",
        "file.write",
        json!({"ref": BOARD, "content": "{\"version\":1,\"n\":2}",
            "baseRevision": revision_of(ORIGINAL)}),
    );
    let id = kept["result"]["proposal"]
        .as_str()
        .unwrap_or_else(|| panic!("a proposal: {kept}"))
        .to_owned();
    assert_eq!(kept["result"].get("revision"), None, "{kept}");
    assert_eq!(h.s.text("root/apps/tasks/data/board.json"), before);
    let entry = &listed(&h, json!({}))["proposals"][0];
    assert_eq!(
        (&entry["id"], &entry["agent"], &entry["run"], &entry["app"]),
        (
            &json!(id),
            &json!("scout"),
            &json!("r-1"),
            &json!("main:apps/tasks")
        ),
        "{entry}"
    );
    let (why, _) = h
        .as_(
            &put,
            "file.write",
            json!({"ref": "main:apps/tasks/data/other.json", "content": "{}",
                "baseRevision": revision_of(ORIGINAL)}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "only the file the command line names");

    let answer = cli(ANSWER, "scout").unwrap();
    let kept = h
        .as_(
            &answer,
            "file.create",
            json!({"ref": ANSWER, "content": json!({"version": 1,
            "id": "a-72449e00c33658fb97246f6bf6663dd5", "at": "2026-12-19T10:15:00Z",
            "kind": "answer", "item": "run-42", "digest": "sha256:9f2c", "allow": false})
            .to_string()}),
        )
        .unwrap();
    let answered = kept["proposal"].as_str().unwrap().to_owned();
    assert!(!h.s.exists("root/apps/desk/data/outbox"), "nothing written");
    h.s.file(
        "root/apps/desk/arti.json",
        r#"{"arti": 2, "outbox": {"folder": "outbox", "receipts": "receipts.json"},
            "waiting": {"file": "waiting.json", "answers": "window"}}"#,
    );
    let done = accepted(&h, &[&answered]);
    assert_eq!(
        (&done[0]["state"], &done[0]["error"]["detail"]),
        (&json!("refused"), &json!("window")),
        "{done:?}"
    );
    assert!(!h.s.exists("root/apps/desk/data/outbox"), "nothing written");
    // The file the command line named lands, judged by the app `put`'s
    // grant was minted for.
    let done = accepted(&h, &[&id]);
    assert_eq!(done[0]["state"], "accepted", "{done:?}");
    assert_eq!(
        h.s.text("root/apps/tasks/data/board.json").as_deref(),
        Some("{\"version\":1,\"n\":2}")
    );
}

/// A link put where the proposal names a file, or a folder above it, after
/// it was made: the accept writes nowhere else.
#[test]
fn an_accept_writes_only_at_the_ref_the_proposal_names() {
    let other = "root/apps/tasks/data/other.json";
    for (what, swap) in [
        ("the file", "file"),
        ("a folder above a create", "folder"),
        ("a deleted file", "delete"),
    ] {
        let h = Harness::with(|s| {
            apps(s);
            s.file(other, ORIGINAL);
            s.dir("root/apps/tasks/data/elsewhere");
        });
        let scout = scout(&h);
        let id = match swap {
            "file" => propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r"),
            "folder" => in_run(
                &h,
                &scout,
                "r",
                "file.create",
                json!({"ref": "main:apps/tasks/data/week/mon.json", "content": "{\"version\":1}"}),
            )["result"]["proposal"]
                .as_str()
                .unwrap()
                .to_owned(),
            _ => in_run(
                &h,
                &scout,
                "r",
                "file.delete",
                json!({"ref": BOARD, "baseRevision": revision_of(ORIGINAL)}),
            )["result"]["proposal"]
                .as_str()
                .unwrap()
                .to_owned(),
        };
        match swap {
            "folder" => h.s.symlink("root/apps/tasks/data/week", "elsewhere"),
            _ => {
                std::fs::remove_file(h.s.path.join("root/apps/tasks/data/board.json")).unwrap();
                h.s.symlink("root/apps/tasks/data/board.json", "other.json");
            }
        }
        let done = accepted(&h, &[&id]);
        assert_eq!(done[0]["state"], "refused", "{what}: {done:?}");
        assert_eq!(done[0]["error"]["reason"], "forbidden", "{what}: {done:?}");
        assert_eq!(h.s.text(other).as_deref(), Some(ORIGINAL), "{what}");
        assert!(
            !h.s.exists("root/apps/tasks/data/elsewhere/mon.json"),
            "{what}"
        );
    }
}

#[test]
fn no_agent_cli_or_guest_reaches_proposals() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let all = McpGrants {
        read_all: true,
        apps: vec!["main:apps/tasks".into()],
        edit: vec!["main:apps/tasks".into()],
        ..McpGrants::default()
    };
    let writer = h.d.mint_mcp(&Ctx::background(), "w", &all).unwrap();
    let cli =
        h.d.mint_cli(
            &Ctx::background(),
            &crate::rpc::CliGrants {
                named: vec!["main:apps/tasks".into()],
                put: Some(BOARD.into()),
                ..crate::rpc::CliGrants::default()
            },
        )
        .unwrap();
    for method in METHODS.iter().filter(|m| m.name.starts_with("proposals.")) {
        assert_eq!(
            method.principals,
            [PrincipalKind::Shell, PrincipalKind::Device],
            "{}",
            method.name
        );
        for who in [&scout, &writer, &cli] {
            let (why, _) = h
                .as_(who, method.name, json!({"ids": [id], "id": id}))
                .expect_err(method.name);
            assert_eq!(why, "forbidden", "{}", method.name);
        }
    }
    assert_eq!(listed(&h, json!({}))["proposals"][0]["id"], json!(id));
}

/// An id the scan does not find while a record cannot be read may be that
/// record's: never taken for one that is not there. The record is listed
/// by an id of its own.
#[test]
fn an_id_the_store_cannot_tell_is_refused_never_gone() {
    let h = Harness::with(apps);
    let scout = scout(&h);
    let id = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
    let folder = h.s.path.join("state/proposals/scout");
    let record = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "json"))
        .unwrap();
    std::fs::write(&record, b"{ broken").unwrap();
    let list = listed(&h, json!({}));
    assert_eq!(
        (&list["proposals"], &list["truncated"]),
        (&json!([]), &json!(false))
    );
    assert_eq!(list["unreadable"].as_array().map(Vec::len), Some(1));
    let done = accepted(&h, &[&id]);
    assert_eq!(done[0]["state"], "refused", "{done:?}");
    assert_eq!(done[0]["error"]["reason"], "internal", "{done:?}");
    let (why, _) = h.fails("proposals.reject", json!({"ids": [id]}));
    assert_eq!(why, "internal");
    let (why, _) = h.fails("proposals.read", json!({"id": id}));
    assert_eq!(why, "internal");
}

/// A stop anywhere in an accept of two proposals: each written is named
/// accepted, each not yet written is refused with the stop and stays, and
/// nothing else happens.
#[test]
fn a_stopped_accept_names_what_it_wrote() {
    let mut passed = 0;
    loop {
        let h = Harness::with(apps);
        let scout = scout(&h);
        let first = propose_board(&h, &scout, "{\"version\":1,\"n\":2}", "r");
        let made = in_run(
            &h,
            &scout,
            "r",
            "file.create",
            json!({"ref": "main:apps/tasks/data/new.json", "content": "{\"version\":1}"}),
        );
        let second = made["result"]["proposal"].as_str().unwrap().to_owned();
        let ctx = Ctx::stopping_after(passed);
        let answer = answered(
            &h,
            &ctx,
            &Principal::shell(),
            "proposals.accept",
            &json!({"ids": [first, second]}),
        );
        let stopped = ctx.check().is_err();
        if answer.get("error").is_some() {
            assert_eq!(
                (
                    &answer["error"]["data"]["reason"],
                    &answer["error"]["data"]["detail"]
                ),
                (&json!("unavailable"), &json!("cancelled")),
                "after {passed}: {answer}"
            );
            assert!(h.s.text("root/apps/tasks/data/board.json").as_deref() == Some(ORIGINAL));
            assert!(!h.s.exists("root/apps/tasks/data/new.json"));
        } else {
            let left = listed(&h, json!({}))["proposals"].clone();
            for (state, file, text) in [
                (
                    &answer["result"]["proposals"][0],
                    "board.json",
                    "{\"version\":1,\"n\":2}",
                ),
                (
                    &answer["result"]["proposals"][1],
                    "new.json",
                    "{\"version\":1}",
                ),
            ] {
                let on_disk = h.s.text(&format!("root/apps/tasks/data/{file}"));
                match state["state"].as_str() {
                    Some("accepted") => assert_eq!(on_disk.as_deref(), Some(text), "{answer}"),
                    Some("refused") => {
                        assert_eq!(state["error"]["detail"], "cancelled", "{answer}");
                        assert_ne!(on_disk.as_deref(), Some(text), "{answer}");
                        assert!(
                            left.as_array()
                                .unwrap()
                                .iter()
                                .any(|p| p["id"] == state["id"]),
                            "a proposal not written stays: {answer}"
                        );
                    }
                    other => panic!("after {passed}: {other:?} in {answer}"),
                }
            }
        }
        if !stopped {
            assert_eq!(
                answer["result"]["proposals"][1]["state"], "accepted",
                "no stop reached it: {answer}"
            );
            break;
        }
        passed += 1;
        assert!(passed < 10_000, "the accept never finished");
    }
}
