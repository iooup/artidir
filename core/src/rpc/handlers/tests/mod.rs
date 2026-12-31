//! The handlers through the dispatcher, each test on a scratch source of
//! its own, in a module for each handler module's methods; the harness
//! and the fixtures they share are here.

use super::super::dispatch::{Config, Dispatcher, SourceConfig};
use crate::ctx::Ctx;
use crate::history::History;
use crate::limits::{
    GROUP_NAME_MAX_BYTES, LAYOUT_APPS_MAX, LAYOUT_GROUPS_MAX, PINS_MAX, READ_MAX_BYTES,
    RECENTS_MAX, SEEN_MAX,
};
use crate::policy::{Capability, Grant, Op, OpSet, Principal};
use crate::refs::{Rel, SourceId};
use crate::store::Revision;
use crate::testing::{DAY, Scratch, on_fake_clock, rpc};
use serde_json::{Value, json};
use std::sync::Arc;

struct Harness {
    s: Scratch,
    d: Dispatcher,
}

impl Harness {
    fn new() -> Harness {
        Harness::with(|_| {})
    }

    fn with(setup: impl FnOnce(&Scratch)) -> Harness {
        let s = Scratch::new();
        setup(&s);
        let d = on_fake_clock(Harness::config(&s));
        Harness { s, d }
    }

    /// The sources and machine state of a harness on `s`.
    fn config(s: &Scratch) -> Config {
        Config {
            sources: vec![
                SourceConfig {
                    id: "main".into(),
                    root: s.root_path(),
                },
                SourceConfig {
                    id: "gone".into(),
                    root: s.path.join("missing"),
                },
            ],
            state: Some(s.path.join("state")),
            workspace: None,
        }
    }

    /// Has the core's history keep what `limited` makes of it.
    fn keep_history(&mut self, limited: impl FnOnce(History) -> History) {
        let history = self.d.history.take().and_then(Arc::into_inner);
        self.d.history = Some(Arc::new(limited(history.expect("history, alone"))));
    }

    fn as_(
        &self,
        principal: &Principal,
        method: &str,
        params: Value,
    ) -> Result<Value, (String, Value)> {
        let response = rpc(&self.d, principal, method, params);
        match response.get("result") {
            Some(result) => Ok(result.clone()),
            None => {
                let data = response["error"]["data"].clone();
                Err((data["reason"].as_str().unwrap().to_owned(), data))
            }
        }
    }

    fn ok(&self, method: &str, params: Value) -> Value {
        self.as_(&Principal::shell(), method, params)
            .unwrap_or_else(|e| panic!("{method}: {e:?}"))
    }

    fn fails(&self, method: &str, params: Value) -> (String, Value) {
        self.as_(&Principal::shell(), method, params)
            .expect_err(method)
    }
}

fn revision_of(text: &str) -> String {
    Revision::of(text.as_bytes()).to_string()
}

/// An app `apps/tasks` whose `data/board.json` follows a schema, and one
/// whose manifest is ignored.
fn apps(s: &Scratch) {
    s.file("root/apps/tasks/app.html", "<p>");
    s.file(
        "root/apps/tasks/arti.json",
        r#"{ "arti": 2, "schemas": { "board.json": "schemas/board.v1.json" } }"#,
    );
    s.file(
        "root/apps/tasks/schemas/board.v1.json",
        r#"{ "type": "object", "required": ["version"], "properties": { "version": { "const": 1 } } }"#,
    );
    s.file("root/apps/tasks/data/board.json", "{ \"version\": 1 }");
    s.file("root/apps/readonly/app.html", "<p>");
    s.file("root/apps/readonly/arti.json", "{ not json");
    s.file("root/apps/readonly/data/state.json", "{}");
    s.file("root/apps/readonly/data/notes.md", "x");
}

/// [`apps`], with the schema of `apps/tasks` in two files and mapped to
/// every `.json` file of its data: a request can be stopped while the file
/// the schema refers to is read.
fn apps_with_a_schema_in_two_files(s: &Scratch) {
    apps(s);
    s.file(
        "root/apps/tasks/arti.json",
        r#"{ "arti": 2, "schemas": { "*.json": "schemas/board.v1.json" } }"#,
    );
    s.file(
        "root/apps/tasks/schemas/board.v1.json",
        r#"{ "type": "object", "required": ["version"], "properties": { "version": { "$ref": "version.json" } } }"#,
    );
    s.file("root/apps/tasks/schemas/version.json", r#"{ "const": 1 }"#);
}

/// What `who` is answered for `method` under `ctx`: the whole response,
/// a result or an error.
fn answered(h: &Harness, ctx: &Ctx, who: &Principal, method: &str, params: &Value) -> Value {
    let request =
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    serde_json::from_str(h.d.call(ctx, who, &request).text().unwrap()).unwrap()
}

/// Stops a request at each of its steps in turn and returns what it
/// answers when no stop reaches it. `ask` makes the request under the
/// context it is given, and sets its scene first when the request changes
/// it. A stopped request answers that it stopped (`spec/limits.md`,
/// `GuestRequestMaxSecs`), or, where the stop kept it from nothing, what
/// it answers whole: never anything else.
fn stopped_at_each_step(what: &str, mut ask: impl FnMut(&Ctx) -> Value) -> Value {
    let whole = ask(&Ctx::background());
    let mut passed = 0;
    loop {
        let ctx = Ctx::stopping_after(passed);
        let answer = ask(&ctx);
        if answer != whole {
            assert_eq!(
                (
                    &answer["error"]["data"]["reason"],
                    &answer["error"]["data"]["detail"]
                ),
                (&json!("unavailable"), &json!("cancelled")),
                "{what}, stopped after {passed} checks, answered {answer}"
            );
        }
        assert!(
            passed > 0 || answer != whole,
            "{what} checks its context before it answers"
        );
        // A context that still passes was not stopped: the request made
        // fewer checks than it was given, and ran whole.
        if ctx.check().is_ok() {
            assert_eq!(answer, whole, "{what}, which no stop reached");
            return whole;
        }
        passed += 1;
        assert!(passed < 10_000, "{what} never finished");
    }
}

/// Opens `app` as a guest, as the desktop host does, and returns the
/// instance's principal and the `guest.open` result.
fn open_guest(h: &Harness, app: &str) -> (Principal, Value) {
    let opened = h.ok("guest.open", json!({"ref": app}));
    let instance = opened["instance"].as_str().unwrap().to_owned();
    (Principal::guest(&instance), opened)
}

fn tool(
    h: &Harness,
    who: &Principal,
    name: &str,
    arguments: Value,
) -> Result<Value, (String, Value)> {
    h.as_(
        who,
        "tool.call",
        json!({"name": name, "arguments": arguments}),
    )
}

/// Gives `h` a watch fed by hand in place of its own: no system watcher
/// reports anything, and a window closes only when [`heard_at_each_change`]
/// closes it.
fn watch_by_hand(h: &mut Harness) {
    h.d.watch = crate::watch::Watch::by_hand(
        std::time::Duration::from_millis(crate::limits::WATCH_COALESCE_MS),
        crate::limits::as_usize::WATCH_MAX_PATHS,
    );
}

/// What `f`'s writes are heard as by a window that opens on each write's
/// change and closes the moment it is made — after its rename or unlink,
/// before its folder is flushed, history records it, and it is answered —
/// which is the window a slow flush leaves the watcher
/// (`spec/events.md` §3), and then once `f` is done. Each as the owner's
/// id, the Refs, and the reason, in the order heard; `h`'s watch is fed by
/// hand ([`watch_by_hand`]).
fn heard_at_each_change(h: &Harness, f: impl FnOnce()) -> Vec<(String, Vec<String>, String)> {
    let seer = h.d.watch.seer();
    let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let into = std::rc::Rc::clone(&heard);
    let at_change = h.d.watch.seer();
    crate::store::at_each_change(
        move |target| {
            into.borrow_mut().extend(at_change.see(target));
            Ok(())
        },
        f,
    );
    let mut heard = heard.take();
    heard.extend(seer.close());
    heard
        .into_iter()
        .map(|i| {
            (
                i.owner.id,
                i.refs.iter().map(ToString::to_string).collect(),
                i.reason.as_str().to_owned(),
            )
        })
        .collect()
}

/// One invalidation as [`heard_at_each_change`] gives it.
fn told(owner: &str, refs: &[&str], reason: &str) -> (String, Vec<String>, String) {
    (
        owner.to_owned(),
        refs.iter().map(|r| (*r).to_owned()).collect(),
        reason.to_owned(),
    )
}

/// A dispatcher whose sources come from machine state, with the workspace
/// at `root/` by default.
fn machine(s: &Scratch) -> Dispatcher {
    s.machine(s.root_path())
}

fn shell_call(d: &Dispatcher, method: &str, params: Value) -> Value {
    rpc(d, &Principal::shell(), method, params)
}

mod apps;
mod cards;
mod catalog;
mod databases;
mod devices;
mod diagnostics;
mod files;
mod folder_writes;
mod guest;
mod held;
mod inbox;
mod keys;
mod nested;
mod past;
mod proposals;
mod propose;
mod settings;
mod sources;
mod tools;
mod undo;
mod waiting;
mod watch;
