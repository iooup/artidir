//! The read of a moment (decision 49), against a history a fake clock
//! dates, by one rule for every file: as the disk holds it where no record
//! follows the moment; else what the last record at or before it left or
//! saw, or the first after it replaced or saw. The entry a page opens with
//! is what the last record at or before the moment left or saw wherever
//! one is held. A moment history no longer holds, or before it first
//! recorded the source, is unknown, and a read writes nothing.

use super::super::{History, PrincipalKind, RECORD_FAILS, ref_mark};
use super::{At, KeptBytes, LISTED, Wanted, Was};
use crate::clock::fake::FakeClock;
use crate::fsroot::Root;
use crate::refs::{Ref, Rel, SourceId};
use crate::store::{self, Revision};
use crate::testing::{DAY, HELLO, MINE, STALE, Scratch, all, ctx, main_ref, rel, rev};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const MINUTE: Duration = Duration::from_secs(60);

struct Env {
    s: Scratch,
    clock: Arc<FakeClock>,
    history: History,
    root: Root,
    root_path: PathBuf,
}

impl Env {
    fn new() -> Env {
        Env::with(|history| history)
    }

    fn with(configure: impl FnOnce(History) -> History) -> Env {
        let s = Scratch::new();
        let clock = Arc::new(FakeClock::at_day(DAY));
        let history = History::open(&ctx(), &s.path.join("state/history"), clock.clone()).unwrap();
        let history = configure(history);
        let root = s.root();
        let root_path = s.root_path();
        let env = Env {
            s,
            clock,
            history,
            root,
            root_path,
        };
        // History's first record of the source, at the clock's start: the
        // past is held from it.
        env.s.file("root/start.md", "start\n");
        env.seen("start.md");
        env
    }

    /// An Env whose history holds no record of the source yet.
    fn bare() -> Env {
        let s = Scratch::new();
        let clock = Arc::new(FakeClock::at_day(DAY));
        let history = History::open(&ctx(), &s.path.join("state/history"), clock.clone()).unwrap();
        let root = s.root();
        let root_path = s.root_path();
        Env {
            s,
            clock,
            history,
            root,
            root_path,
        }
    }

    /// The moment `minutes` after the fake clock's start, to the second.
    fn at(&self, minutes: u64) -> At {
        At::second(DAY * 86_400 + minutes * 60)
    }

    fn replace(&self, path: &str, content: &str, base: &Revision) -> Revision {
        let keeper = self
            .history
            .recording(PrincipalKind::Shell, &self.root_path);
        store::replace(
            &ctx(),
            &self.root,
            &rel(path),
            content.as_bytes(),
            base,
            &all,
            &keeper,
        )
        .unwrap()
        .revision
    }

    fn create(&self, path: &str, content: &str) -> Revision {
        let keeper = self
            .history
            .recording(PrincipalKind::Guest, &self.root_path);
        store::create(
            &ctx(),
            &self.root,
            &rel(path),
            content.as_bytes(),
            None,
            &all,
            &keeper,
        )
        .unwrap()
        .revision
    }

    fn delete(&self, path: &str, base: &Revision) {
        let keeper = self
            .history
            .recording(PrincipalKind::Shell, &self.root_path);
        store::delete(&ctx(), &self.root, &rel(path), base, &all, &keeper).unwrap();
    }

    /// What `path` was at `at`, read as one file.
    fn was(&self, path: &str, at: At) -> Was {
        self.read(path, at, false)
    }

    /// What `path` was at `at`, read as the entry a page is opened with.
    fn was_entry(&self, path: &str, at: At) -> Was {
        self.read(path, at, true)
    }

    fn read(&self, path: &str, at: At, entry: bool) -> Was {
        let target = main_ref(path);
        self.history
            .since(
                &ctx(),
                &SourceId::main(),
                &self.root_path,
                at,
                Wanted::Files(std::slice::from_ref(&target)),
                entry.then_some(&target),
            )
            .unwrap()
            .was(&self.history, &ctx(), &self.root_path, &target)
    }

    /// What history says at `at` of the files below `folder`, the source's
    /// own folder when it is empty.
    fn below(&self, folder: &str, at: At) -> super::Since {
        self.below_with(folder, at, None)
    }

    /// [`Env::below`], with `entry` the entry a page is opened with.
    fn below_with(&self, folder: &str, at: At, entry: Option<&str>) -> super::Since {
        let folder = if folder.is_empty() {
            Ref::new(SourceId::main(), Rel::root())
        } else {
            main_ref(folder)
        };
        let entry = entry.map(main_ref);
        self.history
            .since(
                &ctx(),
                &SourceId::main(),
                &self.root_path,
                at,
                Wanted::Below(&folder),
                entry.as_ref(),
            )
            .unwrap()
    }

    /// The record files of `path` under the activity folder, oldest first.
    fn records_of(&self, path: &str) -> Vec<PathBuf> {
        let mark = ref_mark(&main_ref(path).to_string());
        let mut found: Vec<PathBuf> = std::fs::read_dir(self.s.path.join("state/history/activity"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.split('-').nth(2).is_some_and(|m| m.starts_with(&mark)))
            })
            .collect();
        found.sort();
        found
    }

    fn seen(&self, path: &str) {
        let bytes = self.s.text(&format!("root/{path}")).unwrap();
        self.history.seen(
            &ctx(),
            &self.root_path,
            &main_ref(path),
            bytes.as_bytes(),
            PrincipalKind::Shell,
        );
    }
}

#[test]
fn a_file_is_what_the_records_around_the_moment_say() {
    let env = Env::new();
    env.s.file("root/notes/a.md", "hello\n");
    env.clock.advance(MINUTE);
    let mine = env.replace("notes/a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    env.replace("notes/a.md", "stale\n", &mine);
    assert_eq!(env.was("notes/a.md", env.at(0)), Was::Held(rev(HELLO)));
    assert_eq!(
        env.was("notes/a.md", env.at(1)),
        Was::Held(rev(MINE)),
        "a moment holds every record made in its second"
    );
    assert_eq!(env.was("notes/a.md", env.at(2)), Was::Now);
    assert_eq!(env.was("notes/b.md", env.at(0)), Was::Now, "no record");
}

#[test]
fn a_file_made_after_the_moment_was_not_there_and_one_removed_was() {
    let env = Env::new();
    env.s.dir("root/notes");
    env.clock.advance(MINUTE);
    let made = env.create("notes/new.md", "mine\n");
    env.clock.advance(MINUTE);
    env.delete("notes/new.md", &made);
    assert_eq!(env.was("notes/new.md", env.at(0)), Was::Absent);
    assert_eq!(env.was("notes/new.md", env.at(1)), Was::Held(rev(MINE)));
    assert_eq!(env.was("notes/new.md", env.at(2)), Was::Now);
    assert_eq!(
        env.history.kept(&ctx(), &rev(MINE)),
        Some(b"mine\n".to_vec())
    );
    assert_eq!(env.history.kept_size(&ctx(), &rev(MINE)), Some(5));
    assert_eq!(env.history.kept_size(&ctx(), &rev(STALE)), None);
}

/// Writes of one millisecond are read in the order of their chain, never
/// of their records' names.
#[test]
fn writes_of_one_millisecond_follow_their_chain() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    let third = env.replace("a.md", "third\n", &mine);
    env.clock.advance(MINUTE);
    env.replace("a.md", "fourth\n", &third);
    assert_eq!(env.was("a.md", env.at(0)), Was::Held(rev(HELLO)));
    assert_eq!(
        env.was("a.md", env.at(1)),
        Was::Held(Revision::of(b"third\n")),
        "the last of one millisecond by its chain"
    );
    assert_eq!(env.was("a.md", env.at(2)), Was::Now);
}

/// The entry a page is opened with is the page artidir had by then: what
/// the last record at or before the moment wrote or saw, so a page changed
/// past the core since reads as seen, whether or not a record follows the
/// moment, and a listing told the entry reads it so too. Any other read of
/// a file changed past the core between the records around the moment,
/// the entry's file too, is unknown.
#[test]
fn an_entry_is_the_page_artidir_had_and_a_file_changed_past_the_core_is_unknown() {
    let env = Env::new();
    env.s.file("root/app/app.html", "v1\n");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    env.s.file("root/app/app.html", "v2\n");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    let v1 = Revision::of(b"v1\n");
    let v2 = Revision::of(b"v2\n");
    assert_eq!(
        env.was_entry("app/app.html", env.at(0)),
        Was::Held(v1.clone())
    );
    assert_eq!(
        env.was("app/app.html", env.at(0)),
        Was::Unknown,
        "changed past the core between the two seen"
    );
    assert_eq!(
        env.was_entry("app/app.html", env.at(1)),
        Was::Held(v2.clone()),
        "the page seen last, which the disk still holds"
    );
    env.s.file("root/app/app.html", "v3\n");
    assert_eq!(
        env.was_entry("app/app.html", env.at(1)),
        Was::Held(v2.clone()),
        "a page changed past the core since, and not seen since, is the page artidir had"
    );
    assert_eq!(
        env.was("app/app.html", env.at(1)),
        Was::Now,
        "any other read of it, as the disk holds it"
    );
    let listing = env.below_with("app", env.at(1), Some("app/app.html"));
    assert_eq!(
        listing.was(
            &env.history,
            &ctx(),
            &env.root_path,
            &main_ref("app/app.html")
        ),
        Was::Held(v2.clone()),
        "a listing told the entry reads it as its open does"
    );
    env.replace("app/app.html", "v4\n", &Revision::of(b"v3\n"));
    assert_eq!(
        env.was_entry("app/app.html", env.at(1)),
        Was::Held(v2),
        "the last page artidir had, though the next record replaced v3"
    );
    assert_eq!(env.was("app/app.html", env.at(1)), Was::Unknown);
    let since = env.below("app", env.at(1));
    assert_eq!(
        since.was(
            &env.history,
            &ctx(),
            &env.root_path,
            &main_ref("app/app.html")
        ),
        Was::Unknown,
        "a listing reads it as a read does"
    );

    env.s.file("root/data.md", "hello\n");
    env.clock.advance(MINUTE);
    env.replace("data.md", "mine\n", &rev(HELLO));
    env.s.file("root/data.md", "stale\n");
    env.clock.advance(MINUTE);
    env.replace("data.md", "fourth\n", &Revision::of(b"stale\n"));
    assert_eq!(env.was("data.md", env.at(2)), Was::Held(rev(HELLO)));
    assert_eq!(
        env.was("data.md", env.at(3)),
        Was::Unknown,
        "what it was between its records is not known"
    );
    assert_eq!(env.was("data.md", env.at(4)), Was::Now);
}

#[test]
fn a_page_first_seen_after_the_moment_is_what_that_record_saw() {
    let env = Env::new();
    env.s.file("root/app/app.html", "hello\n");
    env.clock.advance(MINUTE);
    env.seen("app/app.html");
    assert_eq!(env.was("app/app.html", env.at(0)), Was::Held(rev(HELLO)));
    env.clock.advance(MINUTE);
    env.replace("app/app.html", "mine\n", &rev(HELLO));
    assert_eq!(env.was("app/app.html", env.at(1)), Was::Held(rev(HELLO)));
    assert_eq!(env.was("app/app.html", env.at(2)), Was::Now);
}

/// A moment before a Ref's own cut, or before its source's reach, is
/// never guessed.
#[test]
fn a_moment_history_no_longer_holds_is_unknown() {
    let env = Env::with(|h| h.with_counts(2, 1000));
    env.s.file("root/busy.json", "0\n");
    env.s.file("root/quiet.md", "hello\n");
    let mut base = Revision::of(b"0\n");
    for n in 1..=4 {
        env.clock.advance(MINUTE);
        base = env.replace("busy.json", &format!("{n}\n"), &base);
    }
    env.replace("quiet.md", "mine\n", &rev(HELLO));
    env.history.prune(&ctx()).unwrap();
    assert_eq!(env.was("busy.json", env.at(1)), Was::Unknown, "cut");
    assert_eq!(
        env.was("busy.json", env.at(2)),
        Was::Held(Revision::of(b"2\n")),
        "the cut's own second is held"
    );
    assert_eq!(
        env.was("quiet.md", env.at(1)),
        Was::Held(rev(HELLO)),
        "a cut is that Ref's alone"
    );
    let since = env.below("", env.at(1));
    assert_eq!(
        since.was(&env.history, &ctx(), &env.root_path, &main_ref("busy.json")),
        Was::Unknown
    );
    assert_eq!(
        since.was(&env.history, &ctx(), &env.root_path, &main_ref("quiet.md")),
        Was::Held(rev(HELLO))
    );
}

/// Before history's first record of a source under its folder, it was not
/// recording that folder: a moment there is unknown, and one with no
/// record at all holds nothing.
#[test]
fn the_past_begins_at_the_first_record_of_its_source() {
    let env = Env::bare();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    assert_eq!(env.was("a.md", env.at(0)), Was::Unknown, "no record yet");
    env.clock.advance(MINUTE);
    env.replace("a.md", "mine\n", &rev(HELLO));
    assert_eq!(
        env.was("a.md", env.at(1)),
        Was::Unknown,
        "before the first record, though it says what it replaced"
    );
    assert_eq!(env.was("a.md", env.at(2)), Was::Now);
    let reach = env
        .history
        .past_reach(&ctx(), &SourceId::main(), &env.root_path, false)
        .unwrap();
    assert_eq!(reach.moment(), Some((DAY * 86_400 + 120) * 1000));
}

/// A prune that takes a record after the activity was listed is seen: the
/// reach is read after the records, and the prune kept its moment first.
/// Here age takes the first two records, the one that says what the file
/// was at the moment among them.
#[test]
fn a_prune_that_races_a_read_makes_its_moment_unknown() {
    let env = Env::with(|h| h.with_limits(u64::MAX, MINUTE * 3));
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE * 2);
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE * 4);
    env.replace("a.md", "stale\n", &mine);
    fn prune(history: &History) {
        history.prune(&ctx()).unwrap();
    }
    LISTED.with(|hook| hook.set(Some(prune)));
    assert_eq!(
        env.was("a.md", env.at(1)),
        Was::Unknown,
        "never the state after the record the prune took"
    );
    assert_eq!(env.was("a.md", env.at(6)), Was::Now);
}

/// A prune that takes a file's oldest versions while a read of it runs
/// keeps that file's cut first, and the read sees it: unknown, never what
/// the next record replaced.
#[test]
fn a_prune_of_a_files_versions_that_races_a_read_makes_its_moment_unknown() {
    let env = Env::with(|h| h.with_counts(2, u64::MAX));
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    let stale = env.replace("a.md", "stale\n", &mine);
    env.clock.advance(MINUTE);
    env.replace("a.md", "last\n", &stale);
    assert_eq!(
        env.was("a.md", env.at(0)),
        Was::Held(rev(HELLO)),
        "held before the prune"
    );
    fn prune(history: &History) {
        history.prune(&ctx()).unwrap();
    }
    LISTED.with(|hook| hook.set(Some(prune)));
    assert_eq!(
        env.was("a.md", env.at(0)),
        Was::Unknown,
        "never what the record after the one the prune took replaced"
    );
    assert_eq!(
        env.was("start.md", env.at(0)),
        Was::Now,
        "the rest of the source is held"
    );
    assert_eq!(env.was("a.md", env.at(2)), Was::Held(stale));
}

/// A look kept by an older core, which knew no first record, is read
/// again, never taken as one that found none.
#[test]
fn a_look_an_older_core_kept_is_looked_again() {
    let env = Env::new();
    // A record well after the first, past where a look reads again.
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE * 5);
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    let reach = |keep| {
        env.history
            .past_reach(&ctx(), &SourceId::main(), &env.root_path, keep)
            .unwrap()
    };
    let held = reach(true);
    let moves = env.s.path.join("state/history/moves");
    let mut kept: Vec<_> = std::fs::read_dir(&moves)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    kept.sort();
    let [marker] = kept.as_slice() else {
        panic!("one look kept: {kept:?}");
    };
    let mut old: serde_json::Value =
        serde_json::from_slice(&std::fs::read(marker).unwrap()).unwrap();
    old["version"] = 1.into();
    old.as_object_mut().unwrap().remove("began");
    std::fs::write(marker, serde_json::to_vec(&old).unwrap()).unwrap();
    // Another process, which learned nothing of its own.
    let fresh =
        History::open(&ctx(), &env.s.path.join("state/history"), env.clock.clone()).unwrap();
    assert_eq!(
        fresh
            .past_reach(&ctx(), &SourceId::main(), &env.root_path, false)
            .unwrap(),
        held
    );
    assert!(env.at(0).held(held), "held from the first record");
}

/// What a look learned is kept in memory for the process, so a read of
/// the past, which keeps nothing on disk, reads only the records made
/// since the last look, less the minute a record may be published late.
#[test]
fn a_read_of_the_past_looks_only_at_the_records_since_the_last_look() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE * 5);
    env.replace("a.md", "mine\n", &rev(HELLO));
    let reach = || {
        env.history
            .past_reach(&ctx(), &SourceId::main(), &env.root_path, false)
            .unwrap()
    };
    let first = reach();
    assert!(
        !env.s.path.join("state/history/moves").exists(),
        "kept nowhere on disk"
    );
    // The first record, long before the last look, is read no more.
    let [start] = env.records_of("start.md").try_into().unwrap();
    std::fs::write(&start, b"[]").unwrap();
    assert_eq!(reach(), first);
}

/// Kept bytes over a read's cap are too large only once their digest is
/// their revision's: bytes kept wrong are not kept, whatever their size.
#[test]
fn kept_bytes_past_the_cap_are_too_large_only_when_they_are_whole() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    env.replace("a.md", "mine\n", &rev(HELLO));
    let cap = |value| crate::limits::Limit {
        name: "ReadMaxBytes",
        value,
    };
    let kept = |value| env.history.kept_within(&ctx(), &rev(HELLO), cap(value));
    assert_eq!(kept(6), KeptBytes::Bytes(b"hello\n".to_vec()));
    assert_eq!(kept(5), KeptBytes::TooLarge(6));
    let bytes = env
        .s
        .path
        .join("state/history/bytes")
        .join(rev(HELLO).hex());
    std::fs::write(&bytes, "hullo\n").unwrap();
    assert_eq!(kept(5), KeptBytes::Not, "never too large when kept wrong");
    assert_eq!(kept(6), KeptBytes::Not);
    assert_eq!(
        env.history.kept_within(&ctx(), &rev(MINE), cap(100)),
        KeptBytes::Not,
        "none kept"
    );
}

/// A read of the past keeps nothing of what it learned: no file of history
/// is written.
#[test]
fn a_read_of_the_past_writes_nothing() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    env.replace("a.md", "mine\n", &rev(HELLO));
    let files = |env: &Env| {
        let mut all: Vec<String> = walk(&env.s.path.join("state/history"));
        all.sort();
        all
    };
    let before = files(&env);
    assert_eq!(env.was("a.md", env.at(0)), Was::Held(rev(HELLO)));
    env.below("", env.at(0));
    assert_eq!(files(&env), before);
    env.history
        .past_reach(&ctx(), &SourceId::main(), &env.root_path, true)
        .unwrap();
    assert_ne!(
        files(&env),
        before,
        "the opener's look keeps what it learned"
    );
}

/// Every file below `dir`, with its size.
fn walk(dir: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk(&path));
        } else {
            let size = entry.metadata().unwrap().len();
            found.push(format!("{} {size}", path.display()));
        }
    }
    found
}

#[test]
fn one_reading_tells_each_file_of_a_folder_since_a_moment() {
    let env = Env::new();
    env.s.file("root/data/kept.md", "hello\n");
    env.s.file("root/data/changed.md", "hello\n");
    env.s.file("root/data/gone.md", "hello\n");
    env.s.file("root/other/far.md", "hello\n");
    env.s.dir("root/data/sub");
    env.clock.advance(MINUTE);
    env.replace("data/changed.md", "mine\n", &rev(HELLO));
    env.delete("data/gone.md", &rev(HELLO));
    env.create("data/sub/new.md", "stale\n");
    env.replace("other/far.md", "mine\n", &rev(HELLO));
    let since = env.below("data", env.at(0));
    let was = |path: &str| since.was(&env.history, &ctx(), &env.root_path, &main_ref(path));
    assert_eq!(was("data/kept.md"), Was::Now);
    assert_eq!(was("data/changed.md"), Was::Held(rev(HELLO)));
    assert_eq!(was("data/gone.md"), Was::Held(rev(HELLO)));
    assert_eq!(was("data/sub/new.md"), Was::Absent);
    assert_eq!(was("other/far.md"), Was::Now, "outside the folder read");
    let mut below: Vec<String> = since
        .below(&main_ref("data"))
        .map(ToString::to_string)
        .collect();
    below.sort();
    assert_eq!(
        below,
        [
            "main:data/changed.md",
            "main:data/gone.md",
            "main:data/sub/new.md"
        ]
    );
    let later = env.below("data", env.at(1));
    assert_eq!(later.below(&main_ref("data")).count(), 0);
}

/// A record of a file that is there and is not a record makes that
/// file's past unknown where it may be the last at or before the moment;
/// and since it may have been made under another folder of the source,
/// every moment before it is unknown too.
#[test]
fn a_record_that_is_not_one_makes_its_files_past_unknown() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/b.md", "hello\n");
    env.clock.advance(MINUTE);
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    let b = env.replace("b.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    let stale = env.replace("a.md", "stale\n", &mine);
    env.clock.advance(MINUTE);
    env.replace("a.md", "fourth\n", &stale);
    env.replace("b.md", "stale\n", &b);
    let records = env.records_of("a.md");
    assert_eq!(records.len(), 3, "{records:?}");
    // The record of the second minute, the last at or before at(2).
    std::fs::write(&records[1], b"{ not a record").unwrap();
    assert_eq!(
        env.was("a.md", env.at(2)),
        Was::Unknown,
        "the last record at or before the moment is not read past"
    );
    assert_eq!(
        env.was("b.md", env.at(2)),
        Was::Held(rev(MINE)),
        "another file's"
    );
    let listing = env.below("", env.at(2));
    let was = |path: &str| listing.was(&env.history, &ctx(), &env.root_path, &main_ref(path));
    assert_eq!(
        was("a.md"),
        Was::Unknown,
        "a listing reads it as a read does"
    );
    assert_eq!(was("b.md"), Was::Held(rev(MINE)));
    assert_eq!(env.was("a.md", env.at(1)), Was::Unknown, "before it");
    assert_eq!(
        env.was("b.md", env.at(1)),
        Was::Unknown,
        "before it, any file"
    );
    assert_eq!(env.was("a.md", env.at(3)), Was::Now, "after it all");
}

/// A record there that cannot be read fails the reading, and the look at
/// the source's records, so that what it says is never guessed.
#[test]
fn a_record_that_cannot_be_read_fails_the_reading() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    env.replace("a.md", "mine\n", &rev(HELLO));
    let target = main_ref("a.md");
    let since = |at| {
        env.history.since(
            &ctx(),
            &SourceId::main(),
            &env.root_path,
            at,
            Wanted::Files(std::slice::from_ref(&target)),
            None,
        )
    };
    RECORD_FAILS.set(true);
    assert!(since(env.at(0)).is_err(), "a record after the moment");
    RECORD_FAILS.set(true);
    assert!(
        env.history
            .past_reach(&ctx(), &SourceId::main(), &env.root_path, false)
            .is_err(),
        "the look"
    );
    assert!(!RECORD_FAILS.take());
    assert_eq!(env.was("a.md", env.at(0)), Was::Held(rev(HELLO)));
}

/// A record that is not one may have been made under another folder of
/// the source: the past is held from its time, and the look kept says so.
#[test]
fn a_record_that_is_not_one_moves_the_reach_to_its_time() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE * 2);
    env.replace("a.md", "mine\n", &rev(HELLO));
    let [record] = env.records_of("a.md").try_into().unwrap();
    std::fs::write(&record, b"[]").unwrap();
    for keep in [true, false] {
        let reach = env
            .history
            .past_reach(&ctx(), &SourceId::main(), &env.root_path, keep)
            .unwrap();
        assert!(!env.at(1).held(reach), "before it: {reach:?}");
        assert!(env.at(2).held(reach), "from it: {reach:?}");
    }
}

/// A page put back on disk to one artidir saw before is seen again: what
/// a `seen` is judged against is the newest record of the page, a `seen`
/// or a write, never every page ever seen.
#[test]
fn a_page_put_back_to_one_seen_before_is_seen_again() {
    let env = Env::new();
    let v1 = Revision::of(b"v1\n");
    env.s.file("root/app/app.html", "v1\n");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    env.s.file("root/app/app.html", "v2\n");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    env.s.file("root/app/app.html", "v1\n");
    env.seen("app/app.html");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    let v3 = env.replace("app/app.html", "v3\n", &v1);
    assert_eq!(
        env.was("app/app.html", env.at(2)),
        Was::Held(v1.clone()),
        "put back after a seen"
    );
    assert_eq!(
        env.records_of("app/app.html").len(),
        4,
        "seen once each time"
    );
    env.clock.advance(MINUTE);
    env.s.file("root/app/app.html", "v1\n");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    env.replace("app/app.html", "v4\n", &v1);
    assert_eq!(
        env.was("app/app.html", env.at(4)),
        Was::Held(v1),
        "put back after a write"
    );
    assert_eq!(
        env.was_entry("app/app.html", env.at(3)),
        Was::Held(v3),
        "between"
    );
}

/// Where no record follows the moment, a file reads as the disk holds it,
/// whatever its records before the moment say, and none of them is read:
/// one that is not a record leaves it as it is. The entry a page opens
/// with is read from the last of them, so that one makes it unknown.
#[test]
fn only_the_entry_is_read_from_the_records_before_the_moment() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    let stale = env.replace("a.md", "stale\n", &mine);
    env.clock.advance(MINUTE);
    env.s.file("root/a.md", "past the core\n");
    assert_eq!(env.was("a.md", env.at(3)), Was::Now);
    assert_eq!(
        env.was_entry("a.md", env.at(3)),
        Was::Held(stale),
        "the last it wrote"
    );
    let records = env.records_of("a.md");
    assert_eq!(records.len(), 2, "{records:?}");
    std::fs::write(&records[1], b"{ not a record").unwrap();
    assert_eq!(
        env.was("a.md", env.at(3)),
        Was::Now,
        "its records before the moment are not read"
    );
    assert_eq!(
        env.was_entry("a.md", env.at(3)),
        Was::Unknown,
        "the entry's last record is not read past"
    );
}

/// The entry a page opens with, where the last record at or before the
/// moment removed it, was not there, whatever the disk holds now; one
/// history holds no record of is as the disk holds it.
#[test]
fn an_entry_removed_by_its_last_record_was_not_there() {
    let env = Env::new();
    env.s.file("root/page.html", "hello\n");
    env.s.file("root/other.html", "hello\n");
    env.clock.advance(MINUTE);
    env.delete("page.html", &rev(HELLO));
    env.clock.advance(MINUTE);
    env.s.file("root/page.html", "past the core\n");
    assert_eq!(env.was_entry("page.html", env.at(1)), Was::Absent);
    assert_eq!(env.was("page.html", env.at(1)), Was::Now);
    assert_eq!(
        env.was_entry("other.html", env.at(1)),
        Was::Now,
        "no record of it"
    );
}

/// A marker that cannot be written leaves the page seen all the same:
/// the record is made, and the past after it shows that page.
#[test]
fn a_seen_whose_marker_cannot_be_written_is_recorded_all_the_same() {
    let env = Env::new();
    let v1 = Revision::of(b"v1\n");
    env.s.file("root/app/app.html", "v1\n");
    std::fs::remove_dir_all(env.s.path.join("state/history/seen")).unwrap();
    env.s.file("state/history/seen", "not a folder\n");
    env.seen("app/app.html");
    env.clock.advance(MINUTE);
    env.replace("app/app.html", "v2\n", &v1);
    assert_eq!(
        env.records_of("app/app.html").len(),
        2,
        "the seen, then the write"
    );
    assert_eq!(env.was("app/app.html", env.at(0)), Was::Held(v1), "seen");
}
