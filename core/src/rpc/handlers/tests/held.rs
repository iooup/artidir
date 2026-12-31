//! What an app's own files held is kept when a program other than the core
//! replaces it on disk (`spec/refs-and-storage.md` §8), through the watch.

use super::*;
use std::time::{Duration, Instant};

/// The apps of [`apps`], watched as the desktop's rail and an open app's
/// window watch them: on Linux only a folder asked for is heard of.
fn watched() -> Harness {
    let h = Harness::with(apps);
    let h = Harness {
        s: h.s,
        d: h.d.with_holding(),
    };
    for dir in ["main:apps", "main:apps/tasks", "main:apps/tasks/schemas"] {
        h.ok("watch.subscribe", json!({ "dir": dir }));
    }
    h
}

/// Waits, at most 10 seconds, until `done` gives something.
fn until<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(found) = done() {
            return found;
        }
        assert!(Instant::now() < end, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The entries history lists, of `target` or of all.
fn entries(h: &Harness, target: Option<&str>) -> Vec<Value> {
    let params = target.map_or(json!({}), |target| json!({ "ref": target }));
    h.ok("history.list", params)["entries"]
        .as_array()
        .unwrap()
        .clone()
}

/// How many versions history holds with no record.
fn held(h: &Harness) -> usize {
    let Ok(held) = std::fs::read_dir(h.s.path.join("state/history/held")) else {
        return 0;
    };
    held.filter(|entry| {
        let name = entry.as_ref().unwrap().file_name();
        !name.as_encoded_bytes().starts_with(b".")
    })
    .count()
}

#[test]
fn an_app_s_own_file_replaced_on_disk_is_put_back_from_history() {
    let h = watched();
    let manifest = h.s.text("root/apps/tasks/arti.json").unwrap();
    // app.html, arti.json, and the schema of apps/tasks; app.html and
    // arti.json of apps/readonly, though its manifest is ignored.
    until("every own file is held", || (held(&h) == 5).then_some(()));
    assert!(entries(&h, None).is_empty(), "holding is no activity");

    h.s.file("root/apps/tasks/arti.json", "{ broken");
    h.s.file("root/apps/tasks/data/board.json", "{ \"version\": 2 }");
    let target = "main:apps/tasks/arti.json";
    // What was there, and what the look found in its place.
    let told = until("the change is recorded", || {
        Some(entries(&h, Some(target))).filter(|told| told.len() == 2)
    });
    assert_eq!(told[0]["after"], revision_of("{ broken"));
    let entry = &told[1];
    assert_eq!(entry["op"], "seen");
    assert_eq!(entry["after"], revision_of(&manifest));
    assert_eq!(entry["available"], true);
    assert_eq!(entry.get("by"), None, "nobody is named");
    assert_eq!(entries(&h, None).len(), 2, "that change alone, not data's");
    h.ok(
        "history.restore",
        json!({"ref": target, "revision": revision_of(&manifest), "baseRevision": revision_of("{ broken")}),
    );
    assert_eq!(h.s.text("root/apps/tasks/arti.json").unwrap(), manifest);
}

#[test]
fn an_app_s_own_file_removed_on_disk_is_put_back_from_history() {
    let h = watched();
    until("every own file is held", || (held(&h) == 5).then_some(()));
    let target = "main:apps/tasks/schemas/board.v1.json";
    let schema = h.s.text("root/apps/tasks/schemas/board.v1.json").unwrap();
    std::fs::remove_file(h.s.path.join("root/apps/tasks/schemas/board.v1.json")).unwrap();
    until("the removal is recorded", || {
        entries(&h, Some(target)).pop()
    });
    h.ok(
        "history.restore",
        json!({"ref": target, "revision": revision_of(&schema)}),
    );
    assert_eq!(
        h.s.text("root/apps/tasks/schemas/board.v1.json").unwrap(),
        schema
    );
}
