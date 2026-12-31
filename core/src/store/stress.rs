//! Concurrency and fault tests (`spec/refs-and-storage.md` §5.1): writers
//! on one file from many threads, through several spellings of its name,
//! and from two processes; a write interrupted between its flush and its
//! rename.
//!
//! A write is serialized when no two writers are ever inside the locked
//! section at once — checked through `Keeper::keep`, which runs there — and
//! no update is lost: every writer increments a counter file by read and
//! replace, retrying on `conflict`, so a stale base that succeeded would
//! show as a missing increment.
//!
//! The process tests run this test binary again for one child test, which
//! does nothing unless its environment variable is set.

use super::{Change, Keeper, Revision, StoreError, read, replace};
use crate::ctx::Ctx;
use crate::fsroot::Root;
use crate::refs::{Rel, SourceId};
use crate::testing::{Scratch, all, ctx, rel};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const WRITER_ROOT: &str = "ARTIDIR_TEST_WRITER_ROOT";
const WRITER_MARK: &str = "ARTIDIR_TEST_WRITER_MARK";
const WRITER_ROUNDS: &str = "ARTIDIR_TEST_WRITER_ROUNDS";
const DYING_ROOT: &str = "ARTIDIR_TEST_DYING_ROOT";
/// The exit code of a child that dies between its flush and its rename.
const DIED: i32 = 3;

/// Adds one byte to `file` by read and replace, retrying on conflict.
fn increment(root: &Root, file: &Rel, keeper: &dyn Keeper) {
    loop {
        let now = read(&ctx(), root, file, crate::limits::READ, &all).unwrap();
        let mut next = now.bytes;
        next.push(b'x');
        match replace(&ctx(), root, file, &next, &now.revision, &all, keeper) {
            Ok(_) => return,
            Err(StoreError::Conflict { .. }) => continue,
            Err(other) => panic!("{other:?}"),
        }
    }
}

/// Counts the writers inside the locked section of this process at once.
#[derive(Default)]
struct Overlap {
    inside: AtomicUsize,
    most: AtomicUsize,
}

impl Keeper for Overlap {
    fn keep(&self, _ctx: &Ctx, _bytes: &[u8], _revision: &Revision) -> bool {
        let now = self.inside.fetch_add(1, Ordering::SeqCst) + 1;
        self.most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1));
        self.inside.fetch_sub(1, Ordering::SeqCst);
        true
    }

    fn record(&self, _ctx: &Ctx, _change: &Change<'_>) {}
}

/// Detects writers of several processes inside the locked section at once:
/// each holds a marker file created exclusively, and leaves a note when the
/// marker is already there.
struct AcrossProcesses {
    marker: PathBuf,
}

impl Keeper for AcrossProcesses {
    fn keep(&self, _ctx: &Ctx, _bytes: &[u8], _revision: &Revision) -> bool {
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.marker);
        match held {
            Ok(_) => {
                std::thread::sleep(Duration::from_millis(1));
                std::fs::remove_file(&self.marker).unwrap();
            }
            Err(_) => {
                let note = self
                    .marker
                    .with_extension(format!("overlap-{}", std::process::id()));
                std::fs::write(note, "").unwrap();
            }
        }
        true
    }

    fn record(&self, _ctx: &Ctx, _change: &Change<'_>) {}
}

#[test]
fn writers_on_many_threads_serialize_and_lose_nothing() {
    let s = Scratch::new();
    s.file("root/data/count.txt", "");
    let root = s.root();
    let overlap = Overlap::default();
    let (threads, rounds) = (8, 20);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                for _ in 0..rounds {
                    increment(&root, &rel("data/count.txt"), &overlap);
                }
            });
        }
    });
    assert_eq!(overlap.most.load(Ordering::SeqCst), 1);
    assert_eq!(
        s.text("root/data/count.txt").unwrap().len(),
        threads * rounds
    );
    assert!(
        s.names("root/data")
            .iter()
            .all(|n| !n.starts_with(".artidir-tmp-"))
    );
}

#[test]
fn every_spelling_of_one_file_takes_the_same_lock() {
    let s = Scratch::new();
    s.file("root/notes/count.txt", "");
    s.symlink("root/alias", "notes");
    let main = s.root();
    let docs = Root::open(
        &ctx(),
        SourceId::parse("docs").unwrap(),
        &s.root_path().join("notes"),
    )
    .unwrap();
    // Another source, a symlinked folder, and, where the filesystem ignores
    // case, another case.
    let mut spellings: Vec<(&Root, Rel)> = vec![
        (&main, rel("notes/count.txt")),
        (&docs, rel("count.txt")),
        (&main, rel("alias/count.txt")),
    ];
    if s.exists("root/NOTES/COUNT.TXT") {
        spellings.push((&main, rel("NOTES/COUNT.TXT")));
    }
    let overlap = Overlap::default();
    let rounds = 25;
    std::thread::scope(|scope| {
        for (root, file) in &spellings {
            let overlap = &overlap;
            scope.spawn(move || {
                for _ in 0..rounds {
                    increment(root, file, overlap);
                }
            });
        }
    });
    assert_eq!(overlap.most.load(Ordering::SeqCst), 1);
    assert_eq!(
        s.text("root/notes/count.txt").unwrap().len(),
        spellings.len() * rounds
    );
}

/// The child of `writers_in_two_processes_serialize`.
#[test]
fn child_process_writer() {
    let Ok(root) = std::env::var(WRITER_ROOT) else {
        return;
    };
    let marker = PathBuf::from(std::env::var(WRITER_MARK).unwrap());
    let rounds: usize = std::env::var(WRITER_ROUNDS).unwrap().parse().unwrap();
    let root = Root::open(&ctx(), SourceId::main(), Path::new(&root)).unwrap();
    let keeper = AcrossProcesses { marker };
    for _ in 0..rounds {
        increment(&root, &rel("count.txt"), &keeper);
    }
}

fn child(test: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([test, "--exact", "--test-threads=1", "--quiet"]);
    command
}

#[test]
fn writers_in_two_processes_serialize() {
    let s = Scratch::new();
    s.file("root/count.txt", "");
    let marker = s.path.join("inside");
    let rounds = 20;
    let mut children: Vec<_> = (0..2)
        .map(|_| {
            child("store::stress::child_process_writer")
                .env(WRITER_ROOT, s.root_path())
                .env(WRITER_MARK, &marker)
                .env(WRITER_ROUNDS, rounds.to_string())
                .spawn()
                .unwrap()
        })
        .collect();
    let root = s.root();
    let keeper = AcrossProcesses {
        marker: marker.clone(),
    };
    for _ in 0..rounds {
        increment(&root, &rel("count.txt"), &keeper);
    }
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    assert_eq!(s.text("root/count.txt").unwrap().len(), 3 * rounds);
    let overlaps: Vec<String> = s
        .names(".")
        .into_iter()
        .filter(|n| n.contains("overlap"))
        .collect();
    assert!(overlaps.is_empty(), "{overlaps:?}");
}

/// Exits the process in `keep`, which runs after the temporary file is
/// written and flushed and before the rename.
struct DiesBeforeRename;

impl Keeper for DiesBeforeRename {
    fn keep(&self, _ctx: &Ctx, _bytes: &[u8], _revision: &Revision) -> bool {
        std::process::exit(DIED)
    }

    fn record(&self, _ctx: &Ctx, _change: &Change<'_>) {}
}

/// The child of `a_write_interrupted_before_its_rename_leaves_the_target`.
#[test]
fn child_process_that_dies_before_its_rename() {
    let Ok(root) = std::env::var(DYING_ROOT) else {
        return;
    };
    let root = Root::open(&ctx(), SourceId::main(), Path::new(&root)).unwrap();
    let base = Revision::of(b"old\n");
    let _ = replace(
        &ctx(),
        &root,
        &rel("notes/a.md"),
        b"new\n",
        &base,
        &all,
        &DiesBeforeRename,
    );
}

#[test]
fn a_write_interrupted_before_its_rename_leaves_the_target() {
    let s = Scratch::new();
    s.file("root/notes/a.md", "old\n");
    let status = child("store::stress::child_process_that_dies_before_its_rename")
        .env(DYING_ROOT, s.root_path())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(DIED));
    assert_eq!(s.text("root/notes/a.md").unwrap(), "old\n");
    // The flushed temporary file survives the crash and is never removed
    // automatically (`spec/refs-and-storage.md` §5.3).
    let leftovers: Vec<String> = s
        .names("root/notes")
        .into_iter()
        .filter(|n| n.starts_with(".artidir-tmp-"))
        .collect();
    assert_eq!(leftovers.len(), 1);
    assert_eq!(
        s.text(&format!("root/notes/{}", leftovers[0])).unwrap(),
        "new\n"
    );
    // The next write works and leaves the leftover alone.
    let root = s.root();
    let base = Revision::of(b"old\n");
    replace(
        &ctx(),
        &root,
        &rel("notes/a.md"),
        b"newer\n",
        &base,
        &all,
        &Overlap::default(),
    )
    .unwrap();
    assert_eq!(s.text("root/notes/a.md").unwrap(), "newer\n");
    assert!(s.exists(&format!("root/notes/{}", leftovers[0])));
}

/// Panics in `keep`, between the flush and the rename.
struct PanicsBeforeRename;

impl Keeper for PanicsBeforeRename {
    fn keep(&self, _ctx: &Ctx, _bytes: &[u8], _revision: &Revision) -> bool {
        panic!("between the flush and the rename")
    }

    fn record(&self, _ctx: &Ctx, _change: &Change<'_>) {}
}

#[test]
fn a_panic_before_the_rename_cleans_up_and_releases_the_lock() {
    let s = Scratch::new();
    s.file("root/notes/a.md", "old\n");
    let root = s.root();
    let base = Revision::of(b"old\n");
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        replace(
            &ctx(),
            &root,
            &rel("notes/a.md"),
            b"new\n",
            &base,
            &all,
            &PanicsBeforeRename,
        )
    }));
    assert!(unwound.is_err());
    assert_eq!(s.text("root/notes/a.md").unwrap(), "old\n");
    assert!(
        s.names("root/notes")
            .iter()
            .all(|n| !n.starts_with(".artidir-tmp-"))
    );
    let soon = Ctx::with_deadline(Instant::now() + Duration::from_secs(5));
    replace(
        &soon,
        &root,
        &rel("notes/a.md"),
        b"new\n",
        &base,
        &all,
        &Overlap::default(),
    )
    .unwrap();
    assert_eq!(s.text("root/notes/a.md").unwrap(), "new\n");
}

#[test]
fn reads_during_atomic_saves_never_fail() {
    // An editor or another writer saves by renaming a new file over the
    // old; a read that opened the old one must open again, not fail.
    //
    // The writer pauses between saves, as any real one does. Saves with
    // nothing between them make an object that keeps changing, which the
    // core refuses after a bounded number of opens
    // (`spec/refs-and-storage.md` §3): where a rename costs little, as on
    // Linux, a read met a new file at every one of them.
    let s = Scratch::new();
    s.file("root/notes/a.md", "0");
    let root = s.root();
    let target = s.root_path().join("notes/a.md");
    let temp = s.root_path().join("notes/.save");
    let saving = std::sync::atomic::AtomicBool::new(true);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for i in 0..2000 {
                std::fs::write(&temp, i.to_string()).unwrap();
                std::fs::rename(&temp, &target).unwrap();
                std::thread::sleep(Duration::from_micros(100));
            }
            saving.store(false, Ordering::SeqCst);
        });
        let mut reads = 0;
        while saving.load(Ordering::SeqCst) || reads < 100 {
            let got = read(&ctx(), &root, &rel("notes/a.md"), crate::limits::READ, &all);
            assert!(got.is_ok(), "read {reads}: {:?}", got.err());
            reads += 1;
        }
    });
}
