//! `history.plan` and `history.undo`: a run's writes, judged and put back
//! file by file, and what an undo must never do.

use super::*;
use crate::clock::fake::FakeClock;
use crate::history::Touched;
use crate::limits::as_usize;
use crate::refs::Ref;
use crate::rpc::McpGrants;
use crate::rpc::api::{METHODS, UndoState};
use crate::rpc::dispatch::Call;
use crate::rpc::handlers::undo::put_back;
use serde_json::value::RawValue;
use std::time::Duration;

mod device;

/// A harness on [`desk`] whose clock moves a second before each write an
/// [`Agent`] makes, and when [`tick`] says.
fn lab() -> (Harness, Arc<FakeClock>) {
    let s = Scratch::new();
    desk(&s);
    let clock = Arc::new(FakeClock::at_day(DAY));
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
    (Harness { s, d }, clock)
}

fn tick(clock: &FakeClock) {
    clock.advance(Duration::from_secs(1));
}

/// An app `apps/desk` whose manifest names an outbox and its receipts, and
/// whose data holds `a.json`, `c.json`, and `receipts.json`; a note
/// outside every app.
fn desk(s: &Scratch) {
    s.file("root/apps/desk/app.html", "<p>");
    s.file(
        "root/apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" } }"#,
    );
    s.file("root/apps/desk/data/a.json", "{\"n\":0}");
    s.file("root/apps/desk/data/c.json", "{\"c\":0}");
    s.file(
        "root/apps/desk/data/receipts.json",
        "{\"version\":1,\"items\":[]}",
    );
    s.file("root/notes/other.json", "{\"other\":true}");
}

const A: &str = "main:apps/desk/data/a.json";
const B: &str = "main:apps/desk/data/b.json";
const C: &str = "main:apps/desk/data/c.json";
const RECEIPTS: &str = "main:apps/desk/data/receipts.json";
const D: &str = "main:apps/desk/data/d.json";

/// An agent that writes the desk's data under a run.
struct Agent<'h> {
    h: &'h Harness,
    clock: Option<Arc<FakeClock>>,
    who: Principal,
    ctx: Ctx,
}

impl Agent<'_> {
    fn new<'h>(h: &'h Harness, clock: Option<&Arc<FakeClock>>, run: &str) -> Agent<'h> {
        let grants = McpGrants {
            apps: vec!["main:apps/desk".into()],
            edit: vec!["main:apps/desk".into()],
            ..McpGrants::default()
        };
        Agent::granted(h, clock, run, &grants)
    }

    /// An agent with `grants`.
    fn granted<'h>(
        h: &'h Harness,
        clock: Option<&Arc<FakeClock>>,
        run: &str,
        grants: &McpGrants,
    ) -> Agent<'h> {
        let who = h.d.mint_mcp(&Ctx::background(), "agent", grants).unwrap();
        Agent {
            h,
            clock: clock.cloned(),
            who,
            ctx: Ctx::background().declaring("lab").running(run),
        }
    }

    fn call(&self, method: &str, params: Value) -> Value {
        if let Some(clock) = &self.clock {
            tick(clock);
        }
        let answer = answered(self.h, &self.ctx, &self.who, method, &params);
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        answer["result"].clone()
    }

    fn write(&self, target: &str, content: &str) {
        let base = self.h.ok("file.read", json!({ "ref": target }))["revision"].clone();
        self.call(
            "file.write",
            json!({"ref": target, "content": content, "baseRevision": base}),
        );
    }

    fn create(&self, target: &str, content: &str) {
        self.call("file.create", json!({"ref": target, "content": content}));
    }

    fn delete(&self, target: &str) {
        let base = self.h.ok("file.read", json!({ "ref": target }))["revision"].clone();
        self.call("file.delete", json!({"ref": target, "baseRevision": base}));
    }
}

/// Each file's state in `answer`'s files, by Ref.
fn states(answer: &Value) -> Vec<(String, String)> {
    answer["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["ref"].as_str().unwrap().to_owned(),
                f["state"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

/// The activity records in machine state.
fn records(h: &Harness) -> usize {
    h.s.names("state/history/activity").len()
}

/// A run that replaced `a.json` twice, created `b.json`, and deleted
/// `c.json`.
fn ran<'h>(h: &'h Harness, clock: Option<&Arc<FakeClock>>) -> Agent<'h> {
    let agent = Agent::new(h, clock, "night-1");
    agent.write(A, "{\"n\":1}");
    agent.write(A, "{\"n\":2}");
    agent.create(B, "{\"b\":1}");
    agent.delete(C);
    agent
}

#[test]
fn a_run_is_planned_and_undone_file_by_file_and_an_undo_is_a_run() {
    let (h, clock) = lab();
    // Another run's file, and one no run wrote, which the undo never
    // writes.
    Agent::new(&h, Some(&clock), "night-0").create(D, "{\"d\":0}");
    ran(&h, Some(&clock));
    tick(&clock);
    let base = h.ok("file.read", json!({ "ref": D }))["revision"].clone();
    h.ok(
        "file.write",
        json!({"ref": D, "content": "{\"d\":1}", "baseRevision": base}),
    );
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[(A, "restore"), (B, "remove"), (C, "restore")])
    );
    assert_eq!(plan["truncated"], false);
    let a = &plan["files"][0];
    assert_eq!(
        a["before"],
        revision_of("{\"n\":0}"),
        "what the first replaced"
    );
    assert_eq!(a["after"], revision_of("{\"n\":2}"), "what the last left");
    assert_eq!(a["current"], revision_of("{\"n\":2}"));
    assert!(plan["files"][1].get("before").is_none(), "made by the run");
    assert!(
        plan["files"][2].get("after").is_none(),
        "deleted by the run"
    );
    assert!(plan["files"][2].get("current").is_none(), "no file now");
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":2}"),
        "a plan changes nothing"
    );

    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    let run = undone["run"].as_str().unwrap().to_owned();
    assert!(
        run.starts_with("undo-") && run.len() == 21,
        "a run the core named: {run}"
    );
    assert_eq!(
        states(&undone),
        pairs(&[(A, "restore"), (B, "remove"), (C, "restore")])
    );
    assert_eq!(undone["files"][0]["revision"], revision_of("{\"n\":0}"));
    assert!(undone["files"][1].get("revision").is_none());
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":0}")
    );
    assert!(!h.s.exists("root/apps/desk/data/b.json"));
    assert_eq!(
        h.s.text("root/apps/desk/data/c.json").as_deref(),
        Some("{\"c\":0}")
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/d.json").as_deref(),
        Some("{\"d\":1}"),
        "another run's file stays"
    );
    assert_eq!(
        h.s.text("root/notes/other.json").as_deref(),
        Some("{\"other\":true}"),
        "a file no run wrote stays"
    );
    let listed = h.ok("history.list", json!({ "run": run }));
    let entries = listed["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "{listed}");
    assert!(
        entries
            .iter()
            .all(|e| e["principal"] == "shell" && e.get("by").is_none()),
        "{listed}"
    );

    // Undone twice: nothing more is written.
    tick(&clock);
    let kept = records(&h);
    let again = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&again),
        pairs(&[(A, "undone"), (B, "undone"), (C, "undone")])
    );
    assert_eq!(records(&h), kept, "no write");

    // The undo, undone, puts back what it took away.
    tick(&clock);
    let redone = h.ok("history.undo", json!({ "run": run }));
    assert_eq!(
        states(&redone),
        pairs(&[(A, "restore"), (B, "restore"), (C, "remove")])
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":2}")
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/b.json").as_deref(),
        Some("{\"b\":1}")
    );
    assert!(!h.s.exists("root/apps/desk/data/c.json"));
}

/// `spec/events.md` §3: a window that closes while an undo writes waits
/// for each of its writes — a restore over a file, a removal, and a
/// restore of a file that is gone — and then hears them as `self`, as
/// `watch.rs` holds for the other writes.
#[test]
fn an_undo_s_writes_are_the_core_s_own_however_soon_each_change_is_seen() {
    let (mut h, clock) = lab();
    watch_by_hand(&mut h);
    let (guest, _) = open_guest(&h, "main:apps/desk");
    h.as_(
        &guest,
        "watch.subscribe",
        json!({"dir": "main:apps/desk/data"}),
    )
    .unwrap();
    ran(&h, Some(&clock));
    tick(&clock);
    let heard = heard_at_each_change(&h, || {
        h.ok("history.undo", json!({"run": "night-1"}));
    });
    assert_eq!(heard, [told(&guest.id, &[A, B, C], "self")]);
}

/// A file someone wrote since the run is `changed`; one another writer
/// wrote between the run's writes is `mixed`; both are left as they are,
/// whether the writes were a second apart or in the same millisecond.
#[test]
fn a_file_written_since_or_between_is_left_as_it_is() {
    for ticking in [true, false] {
        let (h, clock) = lab();
        let clock = ticking.then_some(&clock);
        let agent = ran(&h, clock);
        let shell_write = |target: &str, content: &str| {
            if let Some(clock) = clock {
                tick(clock);
            }
            let base = h.ok("file.read", json!({ "ref": target }))["revision"].clone();
            h.ok(
                "file.write",
                json!({"ref": target, "content": content, "baseRevision": base}),
            );
        };
        shell_write(A, "{\"n\":9}");
        shell_write(B, "{\"b\":2}");
        agent.write(B, "{\"b\":3}");
        let plan = h.ok("history.plan", json!({"run": "night-1"}));
        assert_eq!(
            states(&plan),
            pairs(&[(A, "changed"), (B, "mixed"), (C, "restore")]),
            "ticking: {ticking}"
        );
        assert_eq!(plan["files"][0]["current"], revision_of("{\"n\":9}"));
        let undone = h.ok("history.undo", json!({"run": "night-1"}));
        assert_eq!(
            states(&undone),
            pairs(&[(A, "changed"), (B, "mixed"), (C, "restore")])
        );
        assert_eq!(
            h.s.text("root/apps/desk/data/a.json").as_deref(),
            Some("{\"n\":9}")
        );
        assert_eq!(
            h.s.text("root/apps/desk/data/b.json").as_deref(),
            Some("{\"b\":3}")
        );
    }
}

/// A write no record names, between the run's writes on a file — an
/// editor's save, a write whose record was lost, one recorded under
/// another Ref of the same file — breaks the chain of what each of the
/// run's writes replaced, and the file is `mixed`: an undo never puts back
/// over what no record of the run wrote.
#[test]
fn a_write_no_record_names_between_the_run_s_makes_the_file_mixed() {
    let (h, clock) = lab();
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    h.s.file("root/apps/desk/data/a.json", "{\"n\":\"theirs\"}");
    agent.write(A, "{\"n\":2}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "mixed")]));
    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(states(&undone), pairs(&[(A, "mixed")]));
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":2}")
    );
}

const RECEIPT: &str = "{\"version\":1,\"items\":[{\"id\":\"m-1\",\"status\":\"done\",\"at\":\"2026-09-28T00:00:00Z\"}]}";

#[test]
fn a_receipts_file_stays_unless_the_user_names_it() {
    let (h, clock) = lab();
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(RECEIPTS, RECEIPT);
    agent.write(A, "{\"n\":1}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[(A, "restore"), (RECEIPTS, "receipts")])
    );
    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&undone),
        pairs(&[(A, "restore"), (RECEIPTS, "receipts")])
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/receipts.json").as_deref(),
        Some(RECEIPT),
        "the receipts stay"
    );
    tick(&clock);
    let named = h.ok(
        "history.undo",
        json!({"run": "night-1", "refs": [RECEIPTS]}),
    );
    assert_eq!(
        states(&named),
        pairs(&[(RECEIPTS, "restore")]),
        "refs narrow"
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/receipts.json").as_deref(),
        Some("{\"version\":1,\"items\":[]}")
    );
}

/// The file the manifest's receipts path reaches through a link in the
/// app's data is the receipts file still.
#[test]
fn a_receipts_file_reached_through_a_link_stays_too() {
    let (h, clock) = lab();
    h.s.file(
        "root/apps/desk/data/r2.json",
        "{\"version\":1,\"items\":[]}",
    );
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write("main:apps/desk/data/r2.json", RECEIPT);
    std::fs::remove_file(h.s.path.join("root/apps/desk/data/receipts.json")).unwrap();
    h.s.symlink("root/apps/desk/data/receipts.json", "r2.json");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[("main:apps/desk/data/r2.json", "receipts")])
    );
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&undone),
        pairs(&[("main:apps/desk/data/r2.json", "receipts")])
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/r2.json").as_deref(),
        Some(RECEIPT)
    );
}

/// An agent that edits the data of every app in `main:apps/`, and the
/// files of `apps/desk`.
fn broad<'h>(h: &'h Harness, clock: &Arc<FakeClock>) -> Agent<'h> {
    let grants = McpGrants {
        apps: vec!["main:apps".into()],
        edit: vec!["main:apps".into()],
        code: vec!["main:apps/desk".into()],
        ..McpGrants::default()
    };
    Agent::granted(h, Some(clock), "night-1", &grants)
}

/// A record holds the Ref a write resolved to: a receipts file written
/// through a linked `data/`, or through a link at the named path, is found
/// where the app's named path resolves now, and stays.
#[test]
fn a_receipts_file_is_found_where_the_named_path_resolves() {
    // The desk's `data/` is a link to another app's.
    let (h, clock) = lab();
    h.s.file("root/apps/other/app.html", "<p>");
    h.s.file("root/apps/other/data/a.json", "{\"n\":0}");
    h.s.file(
        "root/apps/other/data/receipts.json",
        "{\"version\":1,\"items\":[]}",
    );
    std::fs::remove_dir_all(h.s.path.join("root/apps/desk/data")).unwrap();
    h.s.symlink("root/apps/desk/data", "../other/data");
    let agent = broad(&h, &clock);
    agent.write(RECEIPTS, RECEIPT);
    agent.write(A, "{\"n\":1}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[
            ("main:apps/other/data/a.json", "restore"),
            ("main:apps/other/data/receipts.json", "receipts"),
        ])
    );
    tick(&clock);
    h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        h.s.text("root/apps/other/data/receipts.json").as_deref(),
        Some(RECEIPT)
    );

    // The named path is a link out of the desk's `data/`.
    let (h, clock) = lab();
    h.s.file("root/apps/other/app.html", "<p>");
    h.s.file(
        "root/apps/other/data/r.json",
        "{\"version\":1,\"items\":[]}",
    );
    std::fs::remove_file(h.s.path.join("root/apps/desk/data/receipts.json")).unwrap();
    h.s.symlink(
        "root/apps/desk/data/receipts.json",
        "../../other/data/r.json",
    );
    let agent = broad(&h, &clock);
    agent.write(RECEIPTS, RECEIPT);
    let r = "main:apps/other/data/r.json";
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(r, "receipts")]));
    tick(&clock);
    h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        h.s.text("root/apps/other/data/r.json").as_deref(),
        Some(RECEIPT)
    );
    let named = h.ok("history.plan", json!({"run": "night-1", "refs": [r]}));
    assert_eq!(
        states(&named),
        pairs(&[(r, "restore")]),
        "named, it is put back as any file"
    );
}

/// A run that changed the manifest is judged against the manifest as it
/// was before it too, gathered before the undo puts the manifest back.
#[test]
fn a_manifest_the_selection_changed_still_names_its_receipts() {
    let (h, clock) = lab();
    let agent = broad(&h, &clock);
    agent.write(RECEIPTS, RECEIPT);
    agent.write(
        "main:apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "other.json" } }"#,
    );
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[
            ("main:apps/desk/arti.json", "restore"),
            (RECEIPTS, "receipts")
        ])
    );
    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&undone),
        pairs(&[
            ("main:apps/desk/arti.json", "restore"),
            (RECEIPTS, "receipts")
        ])
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/receipts.json").as_deref(),
        Some(RECEIPT)
    );
}

/// Under an app whose manifest is ignored, what its outbox names is not
/// known, and a write to its `data/` is refused as read-only: the plan
/// says so, and the undo writes nothing.
#[test]
fn a_file_of_an_app_whose_manifest_is_ignored_is_refused() {
    let (h, clock) = lab();
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    h.s.file("root/apps/desk/arti.json", "{ not json");
    for method in ["history.plan", "history.undo"] {
        let answer = h.ok(method, json!({"run": "night-1"}));
        assert_eq!(states(&answer), pairs(&[(A, "refused")]), "{method}");
        assert_eq!(answer["files"][0]["error"]["detail"], "read_only");
    }
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":1}")
    );
}

/// When a source's apps cannot all be read — its scan stops at a bound —
/// no file of it is known not to be receipts: each is refused, unless the
/// user names it.
#[test]
fn a_source_whose_apps_cannot_all_be_read_is_refused_unless_named() {
    let (h, clock) = lab();
    let deep = "d/".repeat(as_usize::SCAN_MAX_DEPTH + 1);
    h.s.file(&format!("root/deep/{deep}x.md"), "x");
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "refused")]));
    assert_eq!(plan["files"][0]["error"]["reason"], "too_large");
    let named = h.ok("history.plan", json!({"run": "night-1", "refs": [A]}));
    assert_eq!(states(&named), pairs(&[(A, "restore")]));
}

#[test]
fn an_undo_writes_nothing_through_a_link_put_where_the_run_wrote() {
    let (h, clock) = lab();
    ran(&h, Some(&clock));
    // Where a.json and b.json were, a link to the note outside the app,
    // which holds what the run left in a.json.
    h.s.file("root/notes/other.json", "{\"n\":2}");
    for rel in ["apps/desk/data/a.json", "apps/desk/data/b.json"] {
        std::fs::remove_file(h.s.path.join("root").join(rel)).unwrap();
        h.s.symlink(&format!("root/{rel}"), "../../../notes/other.json");
    }
    let plan = h.ok("history.plan", json!({"run": "night-1", "refs": [A, B]}));
    assert_eq!(states(&plan), pairs(&[(A, "refused"), (B, "refused")]));
    assert_eq!(plan["files"][0]["error"]["reason"], "forbidden");
    assert_eq!(plan["files"][0]["error"]["detail"], "link");
    let undone = h.ok("history.undo", json!({"run": "night-1", "refs": [A, B]}));
    assert_eq!(states(&undone), pairs(&[(A, "refused"), (B, "refused")]));
    assert_eq!(
        h.s.text("root/notes/other.json").as_deref(),
        Some("{\"n\":2}"),
        "the file a link reaches is never written"
    );
    assert!(h.s.exists("root/notes/other.json"), "nor deleted");
    // Where the run deleted c.json, a link to a file that is not there:
    // the create clobbers nothing, so the link stays and nothing is made
    // where it points.
    h.s.symlink("root/apps/desk/data/c.json", "../../../notes/made.json");
    let undone = h.ok("history.undo", json!({"run": "night-1", "refs": [C]}));
    assert_eq!(states(&undone), pairs(&[(C, "changed")]), "{undone}");
    assert!(!h.s.exists("root/notes/made.json"), "nothing made there");
}

#[test]
fn a_revision_no_longer_kept_is_gone_and_a_refused_write_says_why() {
    let (h, clock) = lab();
    ran(&h, Some(&clock));
    let kept = revision_of("{\"n\":0}");
    std::fs::remove_file(
        h.s.path
            .join("state/history/bytes")
            .join(kept.strip_prefix("sha256:").unwrap()),
    )
    .unwrap();
    // c.json's schema now refuses what the run deleted.
    h.s.file(
        "root/apps/desk/arti.json",
        r#"{ "arti": 2, "outbox": { "folder": "outbox", "receipts": "receipts.json" }, "schemas": { "c.json": "schemas/c.json" } }"#,
    );
    h.s.file(
        "root/apps/desk/schemas/c.json",
        r#"{ "type": "object", "required": ["d"] }"#,
    );
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[(A, "gone"), (B, "remove"), (C, "restore")])
    );
    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&undone),
        pairs(&[(A, "gone"), (B, "remove"), (C, "refused")])
    );
    assert_eq!(undone["files"][2]["error"]["reason"], "schema_violation");
    assert!(!h.s.exists("root/apps/desk/data/c.json"));
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":2}")
    );
}

#[test]
fn a_writer_s_records_over_a_span_are_selected_without_a_run_s() {
    let (h, clock) = lab();
    let named = Agent::new(&h, Some(&clock), "night-1");
    named.write(A, "{\"n\":1}");
    let mut unnamed = Agent::new(&h, Some(&clock), "x");
    unnamed.ctx = Ctx::background().declaring("lab");
    unnamed.write(C, "{\"c\":1}");
    let plan = h.ok(
        "history.plan",
        json!({"by": " lab ", "since": "2000-01-01T00:00:00Z"}),
    );
    assert_eq!(states(&plan), pairs(&[(C, "restore")]), "a run's are not");
    for (by, since) in [
        ("lab", "2999-01-01T00:00:00Z"),
        ("other", "2000-01-01T00:00:00Z"),
    ] {
        let none = h.ok("history.plan", json!({"by": by, "since": since}));
        assert!(states(&none).is_empty(), "{by} {since}: {none}");
    }
    let until = h.ok(
        "history.plan",
        json!({"by": "lab", "since": "2000-01-01T00:00:00Z", "until": "2000-01-02T00:00:00Z"}),
    );
    assert!(states(&until).is_empty(), "{until}");
}

/// A client started as an agent writes under that agent's name, from the
/// command line, whatever name the client declares; a name that is not
/// one an agent can be started as mints nothing (`spec/mcp.md` §2), and a
/// client started without one keeps the name it declares.
#[test]
fn an_agent_s_writes_carry_its_name_and_never_the_one_its_client_declares() {
    let (h, clock) = lab();
    let mut grants = McpGrants {
        apps: vec!["main:apps/desk".into()],
        edit: vec!["main:apps/desk".into()],
        agent: Some("scout".into()),
        ..McpGrants::default()
    };
    let mut scout = Agent::granted(&h, Some(&clock), "x", &grants);
    scout.ctx = Ctx::background().declaring("lab");
    scout.write(A, "{\"n\":1}");
    for name in ["../Lab", "Lab", "", "lab/x"] {
        grants.agent = Some(name.into());
        assert_eq!(
            h.d.mint_mcp(&Ctx::background(), "agent", &grants),
            Err(crate::rpc::MintError::InvalidName(name.into()))
        );
    }
    grants.agent = None;
    let mut other = Agent::granted(&h, Some(&clock), "x", &grants);
    other.ctx = Ctx::background().declaring("lab");
    other.write(C, "{\"c\":1}");
    let since = "2000-01-01T00:00:00Z";
    let by_scout = h.ok("history.plan", json!({"by": "scout", "since": since}));
    assert_eq!(states(&by_scout), pairs(&[(A, "restore")]));
    let by_lab = h.ok("history.plan", json!({"by": "lab", "since": since}));
    assert_eq!(states(&by_lab), pairs(&[(C, "restore")]));
    let listed = h.ok("history.list", json!({"ref": A}));
    assert_eq!(listed["entries"][0]["by"], "scout", "{listed}");
}

#[test]
fn a_selection_is_a_run_or_a_writer_from_a_moment() {
    let h = Harness::with(desk);
    for params in [
        json!({}),
        json!({"run": "night-1", "by": "lab", "since": "2000-01-01T00:00:00Z"}),
        json!({"run": "night-1", "until": "2000-01-01T00:00:00Z"}),
        json!({"by": "lab"}),
        json!({"by": "\u{202e}", "since": "2000-01-01T00:00:00Z"}),
        json!({"by": "lab", "since": "yesterday"}),
        json!({"run": "Night 1"}),
        json!({"run": "night-1", "refs": []}),
    ] {
        for method in ["history.plan", "history.undo"] {
            let (why, data) = h.fails(method, params.clone());
            assert_eq!(why, "invalid_params", "{method} {params}: {data}");
        }
    }
}

#[test]
fn an_undo_past_its_bound_is_refused_whole_and_a_plan_lists_to_it() {
    let bound = as_usize::HISTORY_UNDO_MAX_FILES;
    let h = Harness::with(|s| {
        desk(s);
        s.file("root/many/z.txt", "z");
    });
    let many = Agent {
        who: h
            .d
            .mint_mcp(
                &Ctx::background(),
                "many",
                &McpGrants {
                    read_all: true,
                    create: vec!["main:many".into()],
                    ..McpGrants::default()
                },
            )
            .unwrap(),
        ..Agent::new(&h, None, "big")
    };
    for n in 0..=bound {
        many.create(&format!("main:many/{n:04}.md"), "x");
    }
    let plan = h.ok("history.plan", json!({"run": "big"}));
    assert_eq!(plan["files"].as_array().unwrap().len(), bound);
    assert_eq!(plan["truncated"], true);
    assert_eq!(plan["files"][0]["ref"], "main:many/0000.md", "first by Ref");
    let kept = records(&h);
    let (why, data) = h.fails("history.undo", json!({"run": "big"}));
    assert_eq!(
        (why.as_str(), &data["cap"], &data["actual"]),
        (
            "too_large",
            &json!("HistoryUndoMaxFiles"),
            &json!(bound + 1)
        )
    );
    assert_eq!(records(&h), kept, "nothing undone");
    assert!(h.s.exists("root/many/0000.md"));
    let narrowed = h.ok(
        "history.undo",
        json!({"run": "big", "refs": ["main:many/0000.md"]}),
    );
    assert_eq!(states(&narrowed), pairs(&[("main:many/0000.md", "remove")]));
    assert!(!h.s.exists("root/many/0000.md"));
}

/// `f` given a call of `history.undo` by the shell, as the dispatcher
/// would make it.
fn as_an_undo<T>(h: &Harness, f: impl FnOnce(&Call<'_>) -> T) -> T {
    let ctx = Ctx::background();
    let sources = h.d.snapshot();
    let capability = Capability::shell(sources.iter().map(|s| s.id.clone()));
    let method = METHODS.iter().find(|m| m.name == "history.undo").unwrap();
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

/// What the run [`ran`] did to each file: `a.json` replaced, `b.json`
/// made, `c.json` deleted.
fn touched() -> [Touched; 3] {
    let at = |text: &str| Ref::parse(text).unwrap();
    let rev = |text: &str| Some(Revision::of(text.as_bytes()));
    [
        Touched {
            target: at(A),
            before: rev("{\"n\":0}"),
            after: rev("{\"n\":2}"),
            mixed: false,
            elsewhere: false,
            last: 0,
        },
        Touched {
            target: at(B),
            before: None,
            after: rev("{\"b\":1}"),
            mixed: false,
            elsewhere: false,
            last: 0,
        },
        Touched {
            target: at(C),
            before: rev("{\"c\":0}"),
            after: None,
            mixed: false,
            elsewhere: false,
            last: 0,
        },
    ]
}

/// The state and the refusal's detail of putting `t` back now.
fn put(h: &Harness, t: &Touched) -> (UndoState, Option<Value>) {
    let history = h.d.history.as_ref().unwrap();
    let done = as_an_undo(h, |call| put_back(call, history, t, "undo-test")).unwrap();
    (
        done.state,
        done.error
            .map(|e| e.get("detail").cloned().unwrap_or_default()),
    )
}

/// The undo's own write, which an undo makes after it judged the file,
/// refuses a link put where the run wrote: one to a file in the workspace,
/// one out of it, and a linked folder above the file. Nothing is written
/// where a link points.
#[test]
fn an_undo_s_write_refuses_a_link_put_there_after_it_judged() {
    let link = Some(json!("link"));
    let (h, clock) = lab();
    ran(&h, Some(&clock));
    let [a, b, c] = touched();
    // In the workspace: what each link reaches holds what the run left.
    h.s.file("root/notes/a.json", "{\"n\":2}");
    h.s.file("root/notes/b.json", "{\"b\":1}");
    for (rel, to) in [("a.json", "a.json"), ("b.json", "b.json")] {
        std::fs::remove_file(h.s.path.join("root/apps/desk/data").join(rel)).unwrap();
        h.s.symlink(
            &format!("root/apps/desk/data/{rel}"),
            format!("../../../notes/{to}"),
        );
    }
    assert_eq!(put(&h, &a), (UndoState::Refused, link.clone()), "replace");
    assert_eq!(put(&h, &b), (UndoState::Refused, link.clone()), "delete");
    assert_eq!(h.s.text("root/notes/a.json").as_deref(), Some("{\"n\":2}"));
    assert!(h.s.exists("root/notes/b.json"));
    // Out of the workspace.
    std::fs::write(h.s.path.join("outside.json"), "{\"n\":2}").unwrap();
    std::fs::remove_file(h.s.path.join("root/apps/desk/data/a.json")).unwrap();
    h.s.symlink("root/apps/desk/data/a.json", h.s.path.join("outside.json"));
    assert_eq!(put(&h, &a).0, UndoState::Refused);
    assert_eq!(
        std::fs::read_to_string(h.s.path.join("outside.json")).unwrap(),
        "{\"n\":2}"
    );
    // A linked folder above each file: the app's data/ is elsewhere in
    // the workspace, holding what the run left.
    std::fs::remove_dir_all(h.s.path.join("root/apps/desk/data")).unwrap();
    h.s.file("root/notes/elsewhere/a.json", "{\"n\":2}");
    h.s.file("root/notes/elsewhere/b.json", "{\"b\":1}");
    h.s.symlink("root/apps/desk/data", "../../notes/elsewhere");
    for t in [&a, &b, &c] {
        assert_eq!(put(&h, t), (UndoState::Refused, link.clone()), "{t:?}");
    }
    assert_eq!(
        h.s.text("root/notes/elsewhere/a.json").as_deref(),
        Some("{\"n\":2}")
    );
    assert!(h.s.exists("root/notes/elsewhere/b.json"));
    assert!(!h.s.exists("root/notes/elsewhere/c.json"));
}

/// A `lab` whose history keeps `versions` versions of each Ref, and its
/// records `max_age` long.
fn kept(versions: u64, max_age: Duration) -> (Harness, Arc<FakeClock>) {
    let (mut h, clock) = lab();
    h.keep_history(|history| {
        history
            .with_counts(versions, 1000)
            .with_limits(u64::MAX, max_age)
    });
    (h, clock)
}

fn prune(h: &Harness) {
    let pruned = h.d.history.as_ref().unwrap().prune(&Ctx::background());
    assert!(
        matches!(pruned, Ok(crate::history::Pruned::Done { .. })),
        "{pruned:?}"
    );
}

const HOUR: Duration = Duration::from_secs(3600);

/// When a prune took a run's first records on a file, what its first
/// record still held replaced is a state the run left part way: the file
/// is `gone`, and an undo leaves it, where it would have put that state
/// back as the one before the run.
#[test]
fn a_file_whose_run_records_a_prune_took_is_gone() {
    let (h, clock) = kept(2, HOUR * 1000);
    let agent = Agent::new(&h, Some(&clock), "night-1");
    for n in 1..=4 {
        agent.write(A, &format!("{{\"n\":{n}}}"));
    }
    agent.create(B, "{\"b\":1}");
    for n in 2..=4 {
        agent.write(B, &format!("{{\"b\":{n}}}"));
    }
    agent.write(C, "{\"c\":1}");
    prune(&h);
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(
        states(&plan),
        pairs(&[(A, "gone"), (B, "gone"), (C, "restore")])
    );
    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&undone),
        pairs(&[(A, "gone"), (B, "gone"), (C, "restore")])
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/a.json").as_deref(),
        Some("{\"n\":4}")
    );
    assert_eq!(
        h.s.text("root/apps/desk/data/b.json").as_deref(),
        Some("{\"b\":4}")
    );
}

/// A prune that took only other runs' records, or a file's records from
/// before the run, leaves the run whole: a file it made is still removed,
/// and a file it replaced is still put back.
#[test]
fn a_run_a_prune_took_nothing_of_is_undone_whole() {
    let (h, clock) = kept(1000, HOUR);
    Agent::new(&h, Some(&clock), "night-0").write(A, "{\"n\":1}");
    clock.advance(HOUR * 2);
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.create(B, "{\"b\":1}");
    agent.write(A, "{\"n\":2}");
    prune(&h);
    assert_eq!(
        h.ok("history.list", json!({"ref": A}))["entries"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "night-0's record went"
    );
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "restore"), (B, "remove")]));
}

/// A writer's selection from a moment at or before the newest record a
/// prune took of a file may have lost records there: the file is `gone`.
/// From a moment after it, history holds every record of the selection.
#[test]
fn a_writer_s_selection_from_before_what_history_holds_is_gone() {
    let (h, clock) = kept(1000, HOUR);
    let mut writer = Agent::new(&h, Some(&clock), "x");
    writer.ctx = Ctx::background().declaring("lab");
    writer.write(A, "{\"n\":1}");
    clock.advance(HOUR * 2);
    writer.write(A, "{\"n\":2}");
    prune(&h);
    let from_long_ago = h.ok(
        "history.plan",
        json!({"by": "lab", "since": "2000-01-01T00:00:00Z"}),
    );
    assert_eq!(states(&from_long_ago), pairs(&[(A, "gone")]));
    let entries = h.ok("history.list", json!({"ref": A}));
    let since = entries["entries"][0]["at"].as_str().unwrap().to_owned();
    let from_then = h.ok("history.plan", json!({"by": "lab", "since": since}));
    assert_eq!(states(&from_then), pairs(&[(A, "restore")]));
}

/// A run that ran longer than history keeps records loses its first ones
/// to age: a file whose run records age took is `gone`, and a file the
/// run wrote only since is put back.
#[test]
fn a_file_whose_run_records_age_took_is_gone() {
    let (h, clock) = kept(1000, HOUR);
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    clock.advance(HOUR * 2);
    agent.write(A, "{\"n\":2}");
    agent.write(C, "{\"c\":1}");
    prune(&h);
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "gone"), (C, "restore")]));
}

/// What history keeps of a run's lost records lasts while it holds any
/// record of the run: a run that goes on writing, and writes again a file
/// age took all its records of, finds the file `gone`, since what its
/// record there replaced is what the run left before.
#[test]
fn a_run_that_writes_again_a_file_age_took_its_records_of_finds_it_gone() {
    let (h, clock) = kept(1000, HOUR);
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    clock.advance(HOUR * 2);
    agent.write(C, "{\"c\":1}");
    prune(&h);
    agent.write(A, "{\"n\":2}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "gone"), (C, "restore")]));
}

/// A run that also wrote a file under another folder of its source finds
/// it `gone` here: what its first record here replaced may be what it
/// left there.
#[test]
fn a_file_the_run_also_wrote_under_another_folder_is_gone() {
    let (h, clock) = lab();
    let history = h.d.history.as_ref().unwrap();
    let there = history
        .recording(
            crate::policy::PrincipalKind::Mcp,
            std::path::Path::new("/elsewhere/workspace"),
        )
        .by(Some("lab"))
        .running(Some("night-1"));
    let was = h.s.text("root/apps/desk/data/a.json").unwrap();
    crate::store::replace(
        &Ctx::background(),
        &h.s.root(),
        &crate::refs::Rel::parse("apps/desk/data/a.json").unwrap(),
        b"{\"n\":1}",
        &Revision::of(was.as_bytes()),
        &crate::testing::all,
        &there,
    )
    .unwrap();
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":2}");
    agent.write(C, "{\"c\":1}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "gone"), (C, "restore")]));
}

/// When what history kept of the runs that lost records cannot be read,
/// every run with a record counts as one that did; a prune keeps that of
/// each, and a run after it is undone whole.
#[test]
fn runs_lost_records_that_cannot_be_read_name_every_run() {
    let (h, clock) = kept(1000, HOUR * 1000);
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    h.s.file("state/history/begins", "not json");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "gone")]));
    prune(&h);
    assert!(
        h.s.text("state/history/begins")
            .is_some_and(|text| text.starts_with('{')),
        "kept again"
    );
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "gone")]), "kept by the prune");
    let later = Agent::new(&h, Some(&clock), "night-2");
    later.write(C, "{\"c\":1}");
    let plan = h.ok("history.plan", json!({"run": "night-2"}));
    assert_eq!(states(&plan), pairs(&[(C, "restore")]));
}

/// A prune by an older core keeps no record of the runs it took records
/// of: until this core prunes, any run may have lost one; then each run
/// with a record from before that prune counts, and a run after it is
/// undone whole.
#[test]
fn an_older_core_s_prune_names_the_runs_from_before_it() {
    let (h, clock) = kept(1000, HOUR * 1000);
    let agent = Agent::new(&h, Some(&clock), "night-1");
    agent.write(A, "{\"n\":1}");
    tick(&clock);
    let now = crate::clock::unix_ms(crate::clock::Clock::now(clock.as_ref()));
    h.s.file("state/history/pruned", &now.to_string());
    tick(&clock);
    let later = Agent::new(&h, Some(&clock), "night-2");
    later.write(C, "{\"c\":1}");
    let plan = |run: &str| h.ok("history.plan", json!({ "run": run }));
    assert_eq!(states(&plan("night-2")), pairs(&[(C, "gone")]));
    prune(&h);
    assert_eq!(states(&plan("night-1")), pairs(&[(A, "gone")]));
    assert_eq!(states(&plan("night-2")), pairs(&[(C, "restore")]));
}

const OTHER: &str = "other:x.json";

/// A `lab` with a second source, `other`, whose folder is not there.
fn with_other() -> (Harness, Arc<FakeClock>) {
    let s = Scratch::new();
    desk(&s);
    let clock = Arc::new(FakeClock::at_day(DAY));
    let d = Dispatcher::with_clock(
        Config {
            sources: vec![
                SourceConfig {
                    id: "main".into(),
                    root: s.root_path(),
                },
                SourceConfig {
                    id: "other".into(),
                    root: s.path.join("other"),
                },
            ],
            state: Some(s.path.join("state")),
            workspace: None,
        },
        clock.clone(),
    )
    .unwrap();
    (Harness { s, d }, clock)
}

/// A file of a source that cannot be opened now is listed `refused`,
/// `unavailable`, never left out of the plan, and the undo puts back the
/// rest.
#[test]
fn a_file_of_a_source_that_cannot_be_opened_is_refused() {
    let (h, clock) = with_other();
    // The run wrote `other:x.json` while `other` was open.
    h.s.file("other-then/x.json", "{}");
    in_other(&h, "other-then", "night-1");
    Agent::new(&h, Some(&clock), "night-1").write(A, "{\"n\":1}");
    let plan = h.ok("history.plan", json!({"run": "night-1"}));
    assert_eq!(states(&plan), pairs(&[(A, "restore"), (OTHER, "refused")]));
    assert_eq!(plan["files"][1]["error"]["reason"], "unavailable");
    tick(&clock);
    let undone = h.ok("history.undo", json!({"run": "night-1"}));
    assert_eq!(
        states(&undone),
        pairs(&[(A, "restore"), (OTHER, "refused")])
    );
}

/// A source that cannot be opened when the undo writes refuses its file
/// alone: the call goes on.
#[test]
fn a_file_whose_source_is_gone_at_the_undo_s_write_is_refused() {
    let (h, _) = with_other();
    let t = Touched {
        target: Ref::parse(OTHER).unwrap(),
        before: Some(Revision::of(b"{}")),
        after: Some(Revision::of(b"{\"o\":1}")),
        mixed: false,
        elsewhere: false,
        last: 0,
    };
    let history = h.d.history.as_ref().unwrap();
    let done = as_an_undo(&h, |call| put_back(call, history, &t, "undo-test")).unwrap();
    assert_eq!(done.state, UndoState::Refused);
    assert_eq!(done.error.unwrap()["reason"], "unavailable");
}

/// `other:x.json`, `{}` in the folder `folder` of the scratch, made
/// `{"o":1}` by the run `run`, recorded under `other`'s folder.
fn in_other(h: &Harness, folder: &str, run: &str) {
    let ctx = Ctx::background();
    let other = crate::refs::SourceId::parse("other").unwrap();
    let root = crate::fsroot::Root::open(&ctx, other, &h.s.path.join(folder)).unwrap();
    let history = h.d.history.as_ref().unwrap();
    let recorded = h.s.path.join("other");
    let keeper = history
        .recording(crate::policy::PrincipalKind::Mcp, &recorded)
        .by(Some("lab"))
        .running(Some(run));
    crate::store::replace(
        &ctx,
        &root,
        &crate::refs::Rel::parse("x.json").unwrap(),
        b"{\"o\":1}",
        &Revision::of(b"{}"),
        &crate::testing::all,
        &keeper,
    )
    .unwrap();
}
