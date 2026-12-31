//! `watch.subscribe` and `watch.unsubscribe`, and the notifications
//! they bring.

use super::*;

/// The next notification within 10 seconds, as JSON.
fn next(received: &std::sync::mpsc::Receiver<crate::rpc::Notification>) -> Option<Value> {
    received
        .recv_timeout(std::time::Duration::from_secs(10))
        .ok()
        .map(|n| serde_json::from_str(n.text()).unwrap())
}

/// Whether nothing arrives within half a second.
fn quiet(received: &std::sync::mpsc::Receiver<crate::rpc::Notification>) -> bool {
    received
        .recv_timeout(std::time::Duration::from_millis(500))
        .is_err()
}

#[test]
fn a_subscription_s_invalidations_reach_its_owner_and_its_own_writes_do_not() {
    let h = Harness::with(|s| s.file("root/notes/hello.md", "hello\n"));
    let shell = Principal::shell();
    let received = h.d.notifications(&shell);
    let subscribed = h.ok("watch.subscribe", json!({"refs": ["main:notes/hello.md"]}));
    assert_eq!(subscribed["generation"], 0);
    let id = subscribed["subscription"].clone();
    h.s.file("root/notes/hello.md", "changed\n");
    let first = next(&received).unwrap();
    assert_eq!(
        first,
        json!({"jsonrpc": "2.0", "method": "watch.invalidated", "params": {
            "subscription": id, "generation": 1, "refs": ["main:notes/hello.md"], "reason": "external"}})
    );
    assert!(quiet(&received), "one per window");
    h.ok(
        "file.write",
        json!({"ref": "main:notes/hello.md", "content": "mine\n", "baseRevision": revision_of("changed\n")}),
    );
    assert!(quiet(&received), "never its writer's own");
    h.s.file("root/notes/hello.md", "again\n");
    assert_eq!(
        next(&received).unwrap()["params"]["generation"],
        2,
        "no gap"
    );
    h.ok("watch.unsubscribe", json!({"subscription": id}));
    h.ok("watch.unsubscribe", json!({"subscription": "w999"}));
    h.s.file("root/notes/hello.md", "after\n");
    assert!(quiet(&received), "unsubscribed");
}

/// `spec/events.md` §1 and §3: a change of the source table keeps the
/// stream of each source whose folder is unchanged, so a write after a
/// mount is still its writer's own; a source that leaves the table stops
/// its stream once no subscription uses it.
#[test]
fn a_mount_keeps_each_source_s_stream_and_an_unmount_ends_its_own() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.file("disk/b.md", "disk");
    let d = machine(&s);
    let received = d.notifications(&Principal::shell());
    let id = shell_call(
        &d,
        "watch.subscribe",
        json!({"refs": ["main:notes/hello.md"]}),
    )["result"]["subscription"]
        .clone();
    assert_eq!(d.watch.roots(), 1);
    shell_call(
        &d,
        "source.mount",
        json!({"path": s.path.join("disk").to_str().unwrap()}),
    );
    assert_eq!(next(&received).unwrap()["method"], "source.changed");
    assert_eq!(d.watch.roots(), 1, "the workspace keeps its stream");
    shell_call(
        &d,
        "file.write",
        json!({"ref": "main:notes/hello.md", "content": "mine\n", "baseRevision": revision_of("hello\n")}),
    );
    assert!(quiet(&received), "never its writer's own");
    s.file("root/notes/hello.md", "theirs\n");
    let heard = next(&received).unwrap();
    assert_eq!(
        (&heard["params"]["generation"], &heard["params"]["reason"]),
        (&json!(1), &json!("external"))
    );
    let disk =
        shell_call(&d, "watch.subscribe", json!({"refs": ["disk:b.md"]}))["result"]["subscription"]
            .clone();
    assert_eq!(d.watch.roots(), 2);
    shell_call(&d, "source.unmount", json!({"id": "disk"}));
    assert_eq!(d.watch.roots(), 2, "in use until its subscription ends");
    shell_call(&d, "watch.unsubscribe", json!({"subscription": disk}));
    assert_eq!(d.watch.roots(), 1, "gone with its last subscription");
    shell_call(&d, "watch.unsubscribe", json!({"subscription": id}));
    assert_eq!(d.watch.roots(), 1, "a source in the table keeps its stream");
}

#[test]
fn a_guest_watches_its_own_folder_hears_others_as_self_and_ends_when_closed() {
    let h = Harness::with(|s| {
        apps(s);
        s.symlink("root/apps/tasks/data/away.md", "../../../notes/away.md");
        s.file("root/notes/away.md", "x");
    });
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let received = h.d.notifications(&guest);
    let board = "main:apps/tasks/data/board.json";
    h.as_(&guest, "watch.subscribe", json!({"refs": [board]}))
        .unwrap();
    for outside in [
        json!({"refs": ["main:notes/away.md"]}),
        json!({"refs": ["main:apps/tasks/data/away.md"]}),
        json!({"dir": "main:apps"}),
    ] {
        let (why, _) = h
            .as_(&guest, "watch.subscribe", outside.clone())
            .unwrap_err();
        assert_eq!(why, "forbidden", "{outside}");
    }
    h.ok(
        "file.write",
        json!({"ref": board, "content": "{ \"version\": 1 }\n", "baseRevision": revision_of("{ \"version\": 1 }")}),
    );
    let heard = next(&received).unwrap();
    assert_eq!(
        (&heard["params"]["reason"], &heard["params"]["refs"]),
        (&json!("self"), &json!([board])),
        "the shell's write, to the guest"
    );
    h.ok("guest.close", json!({"instance": guest.id}));
    assert!(
        received
            .recv_timeout(std::time::Duration::from_secs(1))
            .is_err()
    );
    let (why, _) = h
        .as_(&guest, "watch.subscribe", json!({"refs": [board]}))
        .unwrap_err();
    assert_eq!(why, "forbidden", "closed");
}

/// `spec/events.md` §3: a window that closes between a write's change and
/// its answer — as one does when the flush and the history record that
/// follow a rename outlast `WatchCoalesceMs` — waits for the write, and
/// then hears it as `self`; its writer hears nothing. Each way a write
/// reaches the store: a replace, a create, a delete, a restore over a file
/// and of one that is gone, a tool's save, and an outbox's answer (an
/// undo's are in `undo.rs`).
#[test]
fn a_write_is_the_core_s_own_however_soon_its_change_is_seen() {
    let mut h = Harness::with(|s| {
        apps(s);
        s.file("root/apps/desk/app.html", "<p>");
        s.file(
            "root/apps/desk/arti.json",
            r#"{"arti": 2, "outbox": {"folder": "outbox"}, "waiting": {"file": "waiting.json"}}"#,
        );
        s.file(
            "root/apps/desk/data/waiting.json",
            r#"{"version": 1, "items": [{"id": "item-0", "digest": "d1", "since": "2026-09-27T10:00:00Z", "title": "Item", "kind": "allow"}]}"#,
        );
        s.dir("root/apps/desk/data/outbox");
    });
    watch_by_hand(&mut h);
    let (guest, _) = open_guest(&h, "main:apps/tasks");
    let (desk, _) = open_guest(&h, "main:apps/desk");
    let data = json!({"dir": "main:apps/tasks/data"});
    h.as_(&guest, "watch.subscribe", data.clone()).unwrap();
    h.ok("watch.subscribe", data);
    h.as_(
        &desk,
        "watch.subscribe",
        json!({"dir": "main:apps/desk/data/outbox"}),
    )
    .unwrap();
    let board = "main:apps/tasks/data/board.json";
    let new = "main:apps/tasks/data/new.json";
    let first = revision_of("{ \"version\": 1 }");
    let second = "{ \"version\": 1, \"n\": 2 }\n";
    let by_the_shell = |refs: &[&str]| vec![told(&guest.id, refs, "self")];

    let heard = heard_at_each_change(&h, || {
        h.ok(
            "file.write",
            json!({"ref": board, "content": second, "baseRevision": first}),
        );
    });
    assert_eq!(heard, by_the_shell(&[board]), "a replace");
    let heard = heard_at_each_change(&h, || {
        h.ok("file.create", json!({"ref": new, "content": "{}"}));
    });
    assert_eq!(heard, by_the_shell(&[new]), "a create");
    let heard = heard_at_each_change(&h, || {
        h.ok(
            "file.delete",
            json!({"ref": new, "baseRevision": revision_of("{}")}),
        );
    });
    assert_eq!(heard, by_the_shell(&[new]), "a delete");
    let heard = heard_at_each_change(&h, || {
        h.ok(
            "history.restore",
            json!({"ref": board, "revision": first, "baseRevision": revision_of(second)}),
        );
    });
    assert_eq!(heard, by_the_shell(&[board]), "a restore over a file");
    let heard = heard_at_each_change(&h, || {
        h.ok(
            "history.restore",
            json!({"ref": new, "revision": revision_of("{}")}),
        );
    });
    assert_eq!(
        heard,
        by_the_shell(&[new]),
        "a restore of a file that is gone"
    );
    let heard = heard_at_each_change(&h, || {
        tool(
            &h,
            &guest,
            "arti_save",
            json!({"app": "main:apps/tasks", "file": "data/board.json",
                   "data": {"version": 1}, "baseRevision": first}),
        )
        .unwrap();
    });
    assert_eq!(
        heard,
        [told("shell", &[board], "self")],
        "a tool's save, by the guest"
    );
    let heard = heard_at_each_change(&h, || {
        h.ok(
            "waiting.answer",
            json!({"app": "main:apps/desk", "item": "item-0", "digest": "d1", "allow": true}),
        );
    });
    let answer = format!(
        "main:apps/desk/data/outbox/{}.json",
        crate::waiting::answer_id("item-0", "d1")
    );
    assert_eq!(
        heard,
        [told(&desk.id, &[&answer], "self")],
        "an outbox's answer"
    );
}

#[test]
fn watch_subscribe_takes_refs_of_one_source_that_exist_where_they_must() {
    let h = Harness::with(|s| {
        s.file("root/notes/a.md", "a");
        s.file("other/b.md", "b");
    });
    let (why, data) = h.fails(
        "watch.subscribe",
        json!({"refs": ["main:notes/a.md", "gone:b.md"]}),
    );
    assert_eq!(
        (why.as_str(), &data["pointer"]),
        ("invalid_params", &json!("/refs"))
    );
    let (why, _) = h.fails("watch.subscribe", json!({"refs": ["main:nowhere/a.md"]}));
    assert_eq!(why, "not_found");
    let (why, _) = h.fails("watch.subscribe", json!({"dir": "main:notes/a.md"}));
    assert_eq!(why, "unsupported", "not a folder");
    h.ok("watch.subscribe", json!({"refs": ["main:notes/later.md"]}));
    let (why, _) = h.fails(
        "watch.subscribe",
        json!({"refs": ["main:notes/a.md"], "dir": "main:notes"}),
    );
    assert_eq!(why, "invalid_params");
}

#[test]
fn an_agent_watches_a_visible_app_s_manifest_and_entry_only() {
    let h = Harness::with(apps);
    let agent =
        h.d.mint_mcp(
            &Ctx::background(),
            "c",
            &crate::rpc::McpGrants {
                apps: vec!["main:apps/tasks".into()],
                ..Default::default()
            },
        )
        .unwrap();
    h.as_(
        &agent,
        "watch.subscribe",
        json!({"refs": ["main:apps/tasks/arti.json", "main:apps/tasks/app.html"]}),
    )
    .unwrap();
    let (why, _) = h
        .as_(
            &agent,
            "watch.subscribe",
            json!({"refs": ["main:apps/tasks/data/board.json"]}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden");
}
