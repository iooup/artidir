//! The watcher iOS uses, run on macOS: each kind of change is reported by
//! the name of what changed, as FSEvents and inotify report it; vnodes stay
//! within their budget; a folder that goes or moves is followed; the
//! thread ends with the watcher. Each test waits for the kqueue, bounded.

use super::*;
use crate::testing::{Scratch, ctx, rel};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// How long a test waits for the kqueue.
const PATIENCE: Duration = Duration::from_secs(10);

fn started(s: &Scratch, budget: usize) -> (KqueueWatcher, Receiver<Event>) {
    let (sent, events) = mpsc::channel();
    let watcher = KqueueWatcher::with_budget(&s.root(), budget, move |event| {
        let _ = sent.send(event);
    })
    .unwrap();
    (watcher, events)
}

/// What was reported until each of `expected` was, sorted; what arrived
/// before them is part of it, so a name reported wrongly shows.
fn heard(events: &Receiver<Event>, expected: &[&str]) -> Vec<String> {
    heard_after(events, expected, &[])
}

/// As `heard`, after a step that changed `before`: one of those names
/// heard again is that change, not this one. A file made and then
/// written is reported as it appears and again as it is written, and on
/// a busy machine the second report comes after its step has heard the
/// first.
fn heard_after(events: &Receiver<Event>, expected: &[&str], before: &[&str]) -> Vec<String> {
    let deadline = Instant::now() + PATIENCE;
    let mut seen = BTreeSet::new();
    while !expected.iter().all(|name| seen.contains(*name)) {
        match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Event::Changed(rels)) => seen.extend(
                rels.iter()
                    .map(Rel::as_str)
                    .filter(|name| expected.contains(name) || !before.contains(name))
                    .map(str::to_owned),
            ),
            Ok(other) => panic!("{other:?}"),
            Err(_) => break,
        }
    }
    seen.into_iter().collect()
}

fn overwrite(s: &Scratch, at: &str, text: &str) {
    let mut file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(s.path.join(at))
        .unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

fn held(watcher: &KqueueWatcher) -> usize {
    locked(&watcher.shared.state).vnodes.held
}

#[test]
fn each_kind_of_change_is_reported_by_the_name_of_what_changed() {
    let s = Scratch::new();
    for name in ["a", "b", "c", "d"] {
        s.file(&format!("root/data/{name}.json"), "{}\n");
    }
    let (mut watcher, events) = started(&s, 64);
    let root = s.root();
    assert_eq!(
        watcher
            .watch_folder(&ctx(), &root, &rel("data"), Look::default())
            .unwrap(),
        rel("data")
    );

    s.file("root/data/new.json", "{}\n");
    assert_eq!(heard(&events, &["data/new.json"]), ["data/new.json"]);

    overwrite(&s, "root/data/c.json", "{\"c\":2}\n");
    assert_eq!(
        heard_after(&events, &["data/c.json"], &["data/new.json"]),
        ["data/c.json"],
        "in place"
    );

    // As the core and most editors save: a hidden file, renamed over.
    s.file("root/data/.artidir-tmp-c", "{\"c\":3}\n");
    fs::rename(
        s.path.join("root/data/.artidir-tmp-c"),
        s.path.join("root/data/c.json"),
    )
    .unwrap();
    assert_eq!(
        heard_after(&events, &["data/c.json"], &["data/c.json"]),
        ["data/c.json"],
        "replaced"
    );

    s.file("elsewhere/c.json", "{\"c\":4}\n");
    fs::rename(
        s.path.join("elsewhere/c.json"),
        s.path.join("root/data/c.json"),
    )
    .unwrap();
    assert_eq!(
        heard_after(&events, &["data/c.json"], &["data/c.json"]),
        ["data/c.json"],
        "replaced from outside the root"
    );

    let mut appended = OpenOptions::new()
        .append(true)
        .open(s.path.join("root/data/b.json"))
        .unwrap();
    appended.write_all(b"more\n").unwrap();
    drop(appended);
    assert_eq!(
        heard_after(&events, &["data/b.json"], &["data/c.json"]),
        ["data/b.json"],
        "appended"
    );

    fs::remove_file(s.path.join("root/data/a.json")).unwrap();
    assert_eq!(
        heard_after(&events, &["data/a.json"], &["data/b.json"]),
        ["data/a.json"]
    );

    fs::rename(
        s.path.join("root/data/d.json"),
        s.path.join("root/data/e.json"),
    )
    .unwrap();
    assert_eq!(
        heard_after(&events, &["data/d.json", "data/e.json"], &["data/a.json"]),
        ["data/d.json", "data/e.json"]
    );

    s.dir("root/data/sub");
    assert_eq!(
        heard_after(&events, &["data/sub"], &["data/d.json", "data/e.json"]),
        ["data/sub"]
    );

    // A change inside a folder below is not this folder's, so `data/sub`
    // heard here would be wrong: nothing is set aside for it.
    s.file("root/data/sub/x.json", "{}\n");
    overwrite(&s, "root/data/e.json", "{\"e\":1}\n");
    assert_eq!(heard(&events, &["data/e.json"]), ["data/e.json"]);
    s.file("root/data/last.json", "{}\n");
    assert_eq!(
        heard_after(&events, &["data/last.json"], &["data/e.json"]),
        ["data/last.json"]
    );
}

#[test]
fn the_root_itself_is_watched_by_its_entries() {
    let s = Scratch::new();
    s.file("root/welcome.md", "# Hi\n");
    let (mut watcher, events) = started(&s, 64);
    watcher
        .watch_folder(&ctx(), &s.root(), &Rel::root(), Look::default())
        .unwrap();
    overwrite(&s, "root/welcome.md", "# Hello\n");
    assert_eq!(heard(&events, &["welcome.md"]), ["welcome.md"]);
    s.dir("root/apps");
    assert_eq!(heard(&events, &["apps"]), ["apps"]);
}

#[test]
fn vnodes_stay_within_their_budget_and_a_folder_asked_for_again_is_compared() {
    let s = Scratch::new();
    for name in ["a", "b", "c", "d", "e"] {
        s.file(&format!("root/data/{name}.json"), "{}\n");
    }
    let (mut watcher, events) = started(&s, 3);
    let root = s.root();
    watcher
        .watch_folder(&ctx(), &root, &rel("data"), Look::default())
        .unwrap();
    assert_eq!(held(&watcher), 3, "the folder and two of its files");

    // Of the files written in place, those without a vnode show once a
    // subscription asks for the folder again (`spec/events.md` §5).
    for name in ["a", "b", "c", "d", "e"] {
        overwrite(&s, &format!("root/data/{name}.json"), "{\"x\":1}\n");
    }
    watcher
        .watch_folder(&ctx(), &root, &rel("data"), Look::default())
        .unwrap();
    let all = [
        "data/a.json",
        "data/b.json",
        "data/c.json",
        "data/d.json",
        "data/e.json",
    ];
    assert_eq!(heard(&events, &all), all);

    watcher.unwatch_folder(&rel("data"));
    assert_eq!(held(&watcher), 3, "one subscription still asks");
    watcher.unwatch_folder(&rel("data"));
    assert_eq!(held(&watcher), 0);
    assert!(locked(&watcher.shared.state).vnodes.tokens.is_empty());
}

#[test]
fn a_folder_deleted_is_reported_and_watched_again_when_asked() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}\n");
    let (mut watcher, events) = started(&s, 64);
    let root = s.root();
    watcher
        .watch_folder(&ctx(), &root, &rel("data"), Look::default())
        .unwrap();

    fs::remove_dir_all(s.path.join("root/data")).unwrap();
    assert!(heard(&events, &["data"]).contains(&"data".to_owned()));
    assert_eq!(held(&watcher), 0, "nothing is watched where nothing is");

    // Compared with what was last seen there: a.json too, when the folder
    // went before its emptying was seen.
    s.file("root/data/b.json", "{}\n");
    watcher
        .watch_folder(&ctx(), &root, &rel("data"), Look::default())
        .unwrap();
    let again = heard(&events, &["data/b.json"]);
    assert!(
        again
            .iter()
            .all(|name| ["data/a.json", "data/b.json"].contains(&name.as_str())),
        "{again:?}"
    );
    s.file("root/data/c.json", "{}\n");
    assert_eq!(heard(&events, &["data/c.json"]), ["data/c.json"]);
}

#[test]
fn a_folder_another_takes_the_place_of_is_followed_there() {
    let s = Scratch::new();
    s.dir("root/data");
    s.file("root/other/x.json", "{}\n");
    let (mut watcher, events) = started(&s, 64);
    watcher
        .watch_folder(&ctx(), &s.root(), &rel("data"), Look::default())
        .unwrap();

    fs::rename(s.path.join("root/other"), s.path.join("root/data")).unwrap();
    assert_eq!(
        heard(&events, &["data", "data/x.json"]),
        ["data", "data/x.json"]
    );
    s.file("root/data/y.json", "{}\n");
    assert_eq!(heard(&events, &["data/y.json"]), ["data/y.json"]);
}

#[test]
fn the_root_moved_is_still_watched() {
    let s = Scratch::new();
    let (mut watcher, events) = started(&s, 64);
    watcher
        .watch_folder(&ctx(), &s.root(), &Rel::root(), Look::default())
        .unwrap();
    fs::rename(s.path.join("root"), s.path.join("moved")).unwrap();
    s.file("moved/notes.md", "# Notes\n");
    let heard = heard(&events, &["notes.md"]);
    assert!(heard.contains(&"notes.md".to_owned()), "{heard:?}");
}

#[test]
fn the_thread_is_joined_when_the_watcher_is_dropped() {
    let s = Scratch::new();
    let watcher = KqueueWatcher::start(&s.root(), |_| {}).unwrap();
    let budget = locked(&watcher.shared.state).vnodes.budget;
    assert!((1..=VNODES_MAX).contains(&budget), "{budget}");
    let shared = Arc::clone(&watcher.shared);
    assert_eq!(
        Arc::strong_count(&shared),
        3,
        "the watcher, its thread, and this test"
    );
    drop(watcher);
    assert_eq!(Arc::strong_count(&shared), 1, "joined, not left running");
}
