//! Reads, replaces, creates, and deletes (`spec/refs-and-storage.md` §4–5)
//! against real directories, with a recording history keeper.

use super::{
    Change, HELD_HERE, Keeper, LOCK_FAILS, NEW_FILE_MODE, NoHistory, Op, Revision, StoreError,
    claim, create, delete, lock, read, read_in, replace, settle, temp_name,
};
use crate::ctx::{Ctx, Stop};
use crate::fsroot::FsError;
use crate::limits::as_usize;
use crate::limits::{DATA_MAX_DEPTH, Limit, WRITE_MAX_BYTES};
use crate::refs::Ref;
use crate::testing::{HELLO, MINE, STALE, Scratch, all, ctx, main_ref, rel, rev};
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const EMPTY: &str = "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// One `keep`: the bytes offered, their revision, and what the watched file
/// held on disk at that moment.
type Kept = (Vec<u8>, Revision, Option<String>);
/// One recorded change: op, target, before, after, kept.
type Recorded = (Op, Ref, Option<Revision>, Option<Revision>, Option<bool>);

/// A keeper that remembers what it saw.
#[derive(Default)]
struct Recorder {
    watch: Option<PathBuf>,
    refuse: bool,
    kept: RefCell<Vec<Kept>>,
    changes: RefCell<Vec<Recorded>>,
}

impl Keeper for Recorder {
    fn keep(&self, _ctx: &Ctx, bytes: &[u8], revision: &Revision) -> bool {
        let on_disk = self
            .watch
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok());
        self.kept
            .borrow_mut()
            .push((bytes.to_vec(), revision.clone(), on_disk));
        !self.refuse
    }

    fn record(&self, _ctx: &Ctx, change: &Change<'_>) {
        self.changes.borrow_mut().push((
            change.op,
            change.target.clone(),
            change.before.cloned(),
            change.after.cloned(),
            change.kept,
        ));
    }
}

/// A writer waiting for a file another holds asks its context, a device's
/// question included, with the process-wide `HELD` let go: every writer of
/// the process waits on that lock, and the question may read the disk.
#[test]
fn a_waiting_claim_asks_its_context_with_no_process_wide_lock_held() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let key = (u64::MAX, u64::MAX - 7);
    let first = claim(&ctx(), key).unwrap();
    let (asked, under) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (counting, seeing) = (Arc::clone(&asked), Arc::clone(&under));
    let waiter = std::thread::spawn(move || {
        let device = ctx().standing(move || {
            counting.fetch_add(1, Ordering::SeqCst);
            if HELD_HERE.get() {
                seeing.store(true, Ordering::SeqCst);
            }
            true
        });
        claim(&device, key).map(drop)
    });
    let start = Instant::now();
    while asked.load(Ordering::SeqCst) < 3 && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        asked.load(Ordering::SeqCst) >= 3,
        "the waiter asks while it waits"
    );
    drop(first);
    assert!(waiter.join().unwrap().is_ok());
    assert!(!under.load(Ordering::SeqCst), "asked under HELD");
}

/// Temporary files left in a folder of the scratch directory.
/// A folder on a volume without locks holds no write to wait for: a write
/// there takes no lock either. Nor does a folder no longer there. A lock
/// that fails otherwise, as one past the process's files, may be one a
/// write holds: what the folder held is not known. A stop is an error.
#[test]
fn a_folder_whose_lock_fails_holds_no_write_to_wait_for() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let root = s.root();
    let unsupported = || FsError::Io(std::io::ErrorKind::Unsupported);
    LOCK_FAILS.set(Some(unsupported()));
    assert!(matches!(settle(&ctx(), &root, &rel("notes")), Ok(true)));
    assert!(matches!(settle(&ctx(), &root, &rel("gone")), Ok(true)));
    for failed in [
        FsError::Io(std::io::ErrorKind::Other),
        FsError::Denied,
        FsError::Unsupported,
    ] {
        LOCK_FAILS.set(Some(failed));
        assert!(matches!(settle(&ctx(), &root, &rel("notes")), Ok(false)));
    }
    LOCK_FAILS.set(Some(unsupported()));
    let written = replace(
        &ctx(),
        &root,
        &rel("notes/hello.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &NoHistory,
    );
    assert!(written.is_err(), "{written:?}");
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "hello\n");
    LOCK_FAILS.set(Some(FsError::Stopped(Stop::Cancelled)));
    assert!(matches!(
        settle(&ctx(), &root, &rel("notes")),
        Err(StoreError::Fs(FsError::Stopped(_)))
    ));
    assert!(matches!(settle(&ctx(), &root, &rel("notes")), Ok(true)));
}

fn leftovers(s: &Scratch, folder: &str) -> Vec<String> {
    s.names(folder)
        .into_iter()
        .filter(|n| n.starts_with(".artidir-tmp-"))
        .collect()
}

#[test]
fn a_revision_is_the_sha256_of_the_exact_bytes() {
    assert_eq!(Revision::of(b"").as_str(), EMPTY);
    assert_eq!(Revision::of(b"hello\n").to_string(), HELLO);
    assert_eq!(Revision::parse(HELLO), Some(Revision::of(b"hello\n")));
    let hex = HELLO.strip_prefix("sha256:").unwrap();
    for bad in [
        String::new(),
        hex.to_owned(),
        format!("SHA256:{hex}"),
        format!("sha1:{hex}"),
        format!("sha256:{}", hex.to_uppercase()),
        format!("sha256:{}", &hex[1..]),
        format!("sha256:{hex}0"),
        format!("sha256:{}", "g".repeat(64)),
    ] {
        assert_eq!(Revision::parse(&bad), None, "{bad:?}");
    }
}

#[test]
fn temporary_names_are_hidden_random_and_distinct() {
    let names: std::collections::BTreeSet<String> = (0..1000).map(|_| temp_name()).collect();
    assert_eq!(names.len(), 1000);
    for name in &names {
        let hex = name.strip_prefix(".artidir-tmp-").unwrap();
        assert_eq!(hex.len(), 16);
        assert!(
            hex.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
    }
}

#[test]
fn read_returns_the_exact_bytes_and_their_revision() {
    // Case A-001.
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let root = s.root();
    let got = read(
        &ctx(),
        &root,
        &rel("notes/hello.md"),
        crate::limits::READ,
        &all,
    )
    .unwrap();
    assert_eq!(got.bytes, b"hello\n");
    assert_eq!(got.revision, rev(HELLO));
    assert_eq!(got.resolved, main_ref("notes/hello.md"));
}

#[test]
fn read_asks_about_what_it_opened_before_reading() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.symlink("root/apps/a/leak.md", "../../notes/hello.md");
    let root = s.root();
    let asked = RefCell::new(Vec::new());
    let deny = |r: &Ref| {
        asked.borrow_mut().push(r.clone());
        false
    };
    assert_eq!(
        read(
            &ctx(),
            &root,
            &rel("apps/a/leak.md"),
            crate::limits::READ,
            &deny
        )
        .err(),
        Some(StoreError::Forbidden)
    );
    assert_eq!(asked.into_inner(), [main_ref("notes/hello.md")]);
}

/// A read in the open folder that its file's parent reached asks about
/// where the file resolved before reading, as a read from the root does:
/// a link put there after the folder was listed reaches nothing its
/// caller may not read.
#[test]
fn a_read_in_an_open_folder_asks_about_what_it_opened_before_reading() {
    let s = Scratch::new();
    s.file("root/apps/a/data/x.json", "{}");
    s.file("root/apps/b/data/secret.json", "{}");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("apps/a/data")).unwrap();
    let x = rel("apps/a/data/x.json");
    let asked = RefCell::new(Vec::new());
    let only_a = |r: &Ref| {
        asked.borrow_mut().push(r.clone());
        r.rel().is_within(&rel("apps/a"))
    };
    let got = read_in(&ctx(), &root, Some(&data), &x, crate::limits::READ, &only_a).unwrap();
    assert_eq!(
        (got.bytes.as_slice(), got.resolved),
        (&b"{}"[..], main_ref(x.as_str()))
    );
    let at = s.root_path().join(x.as_str());
    std::fs::remove_file(&at).unwrap();
    std::os::unix::fs::symlink("../../b/data/secret.json", &at).unwrap();
    assert_eq!(
        read_in(&ctx(), &root, Some(&data), &x, crate::limits::READ, &only_a).err(),
        Some(StoreError::Forbidden)
    );
    assert_eq!(
        asked.into_inner(),
        [main_ref(x.as_str()), main_ref("apps/b/data/secret.json")]
    );
}

/// A cap of five bytes, by a name of its own.
const FIVE: Limit = Limit::new("Five", 5);

#[test]
fn reads_above_their_bound_are_too_large() {
    let s = Scratch::new();
    s.file("root/a.md", "hello\n");
    s.dir("root/folder");
    let root = s.root();
    assert_eq!(
        read(&ctx(), &root, &rel("a.md"), FIVE, &all).err(),
        Some(StoreError::TooLarge {
            limit: FIVE,
            actual: 6
        })
    );
    assert!(read(&ctx(), &root, &rel("a.md"), Limit::new("Six", 6), &all).is_ok());
    assert_eq!(
        read(&ctx(), &root, &rel("folder"), FIVE, &all).err(),
        Some(StoreError::Fs(FsError::IsFolder))
    );
    assert_eq!(
        read(&ctx(), &root, &rel("gone.md"), FIVE, &all).err(),
        Some(StoreError::Fs(FsError::NotFound))
    );
}

#[test]
fn replace_with_the_current_revision_writes_and_keeps_the_mode() {
    // Case A-005.
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let path = s.root_path().join("notes/hello.md");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let root = s.root();
    let history = Recorder {
        watch: Some(path.clone()),
        ..Recorder::default()
    };
    let written = replace(
        &ctx(),
        &root,
        &rel("notes/hello.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &history,
    )
    .unwrap();
    assert_eq!(written.revision, rev(MINE));
    assert_eq!(written.resolved, main_ref("notes/hello.md"));
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "mine\n");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o640);
    assert!(leftovers(&s, "root/notes").is_empty());
    // History kept the old bytes while they were still on disk.
    let kept = history.kept.into_inner();
    assert_eq!(
        kept,
        [(b"hello\n".to_vec(), rev(HELLO), Some("hello\n".to_owned()))]
    );
    assert_eq!(
        history.changes.into_inner(),
        [(
            Op::Replace,
            main_ref("notes/hello.md"),
            Some(rev(HELLO)),
            Some(rev(MINE)),
            Some(true)
        )]
    );
}

#[test]
fn a_stale_base_is_a_conflict_and_the_file_is_unchanged() {
    // Case A-004.
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let root = s.root();
    let history = Recorder::default();
    let result = replace(
        &ctx(),
        &root,
        &rel("notes/hello.md"),
        b"mine\n",
        &rev(STALE),
        &all,
        &history,
    );
    assert_eq!(
        result.err(),
        Some(StoreError::Conflict {
            current: rev(HELLO),
            content: Some(b"hello\n".to_vec())
        })
    );
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "hello\n");
    assert!(history.kept.into_inner().is_empty());
    assert!(history.changes.into_inner().is_empty());
    assert!(leftovers(&s, "root/notes").is_empty());
}

#[test]
fn a_conflict_leaves_out_content_above_the_write_cap() {
    let s = Scratch::new();
    let big = vec![b'a'; as_usize::WRITE_MAX_BYTES + 1];
    s.bytes("root/big.txt", &big);
    let root = s.root();
    let result = replace(
        &ctx(),
        &root,
        &rel("big.txt"),
        b"x",
        &rev(STALE),
        &all,
        &NoHistory,
    );
    assert_eq!(
        result.err(),
        Some(StoreError::Conflict {
            current: Revision::of(&big),
            content: None
        })
    );
}

#[test]
fn writes_above_the_cap_are_refused_and_change_nothing() {
    // Case A-008.
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let root = s.root();
    let huge = vec![b'a'; as_usize::WRITE_MAX_BYTES + 1];
    let too_large = Some(StoreError::TooLarge {
        limit: crate::limits::WRITE,
        actual: WRITE_MAX_BYTES + 1,
    });
    let replaced = replace(
        &ctx(),
        &root,
        &rel("notes/hello.md"),
        &huge,
        &rev(HELLO),
        &all,
        &NoHistory,
    );
    assert_eq!(replaced.err(), too_large);
    let created = create(
        &ctx(),
        &root,
        &rel("notes/huge.txt"),
        &huge,
        None,
        &all,
        &NoHistory,
    );
    assert_eq!(created.err(), too_large);
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "hello\n");
    assert!(!s.exists("root/notes/huge.txt"));
    assert!(leftovers(&s, "root/notes").is_empty());
}

#[test]
fn replace_needs_an_existing_regular_file() {
    let s = Scratch::new();
    s.dir("root/folder");
    let root = s.root();
    for (path, error) in [
        ("gone.md", FsError::NotFound),
        ("folder", FsError::IsFolder),
    ] {
        let result = replace(
            &ctx(),
            &root,
            &rel(path),
            b"x",
            &rev(EMPTY),
            &all,
            &NoHistory,
        );
        assert_eq!(result.err(), Some(StoreError::Fs(error)), "{path}");
    }
    assert!(!s.exists("root/gone.md"));
}

#[test]
fn replace_through_an_in_root_symlink_changes_its_target() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.symlink("root/link.md", "notes/hello.md");
    let root = s.root();
    let written = replace(
        &ctx(),
        &root,
        &rel("link.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &NoHistory,
    )
    .unwrap();
    assert_eq!(written.resolved, main_ref("notes/hello.md"));
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "mine\n");
    let link = std::fs::symlink_metadata(s.root_path().join("link.md")).unwrap();
    assert!(link.file_type().is_symlink(), "the link stays a link");
}

#[test]
fn a_denied_write_changes_nothing() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.symlink("root/apps/a/data/leak.md", "../../../notes/hello.md");
    s.dir("root/apps/a/data");
    let root = s.root();
    let only_apps = |r: &Ref| r.rel().is_within(&rel("apps"));
    let history = Recorder::default();
    let replaced = replace(
        &ctx(),
        &root,
        &rel("apps/a/data/leak.md"),
        b"x",
        &rev(HELLO),
        &only_apps,
        &history,
    );
    assert_eq!(replaced.err(), Some(StoreError::Forbidden));
    let deleted = delete(
        &ctx(),
        &root,
        &rel("apps/a/data/leak.md"),
        &rev(HELLO),
        &only_apps,
        &history,
    );
    assert_eq!(deleted.err(), Some(StoreError::Forbidden));
    let created = create(
        &ctx(),
        &root,
        &rel("notes/new.md"),
        b"x",
        None,
        &only_apps,
        &history,
    );
    assert_eq!(created.err(), Some(StoreError::Forbidden));
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "hello\n");
    assert!(!s.exists("root/notes/new.md"));
    assert!(history.kept.into_inner().is_empty());
    assert!(history.changes.into_inner().is_empty());
}

#[test]
fn a_write_goes_on_when_history_cannot_keep_the_bytes() {
    let s = Scratch::new();
    s.file("root/a.md", "hello\n");
    let root = s.root();
    let history = Recorder {
        refuse: true,
        ..Recorder::default()
    };
    replace(
        &ctx(),
        &root,
        &rel("a.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &history,
    )
    .unwrap();
    assert_eq!(s.text("root/a.md").unwrap(), "mine\n");
    let changes = history.changes.into_inner();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].4, Some(false));
}

#[test]
fn create_writes_a_new_file_and_never_replaces() {
    // Case A-006.
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let root = s.root();
    let history = Recorder::default();
    let written = create(
        &ctx(),
        &root,
        &rel("notes/new.md"),
        b"mine\n",
        None,
        &all,
        &history,
    )
    .unwrap();
    assert_eq!(written.revision, rev(MINE));
    assert_eq!(written.resolved, main_ref("notes/new.md"));
    assert_eq!(s.text("root/notes/new.md").unwrap(), "mine\n");
    let mode = std::fs::metadata(s.root_path().join("notes/new.md"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o7777, NEW_FILE_MODE);
    let again = create(
        &ctx(),
        &root,
        &rel("notes/hello.md"),
        b"mine\n",
        None,
        &all,
        &history,
    );
    assert_eq!(again.err(), Some(StoreError::Fs(FsError::Exists)));
    assert_eq!(s.text("root/notes/hello.md").unwrap(), "hello\n");
    assert!(leftovers(&s, "root/notes").is_empty());
    assert!(
        history.kept.into_inner().is_empty(),
        "a create keeps no bytes"
    );
    assert_eq!(
        history.changes.into_inner(),
        [(
            Op::Create,
            main_ref("notes/new.md"),
            None,
            Some(rev(MINE)),
            None
        )]
    );
}

#[test]
fn create_makes_no_folders_unless_inside_a_data_folder() {
    let s = Scratch::new();
    s.dir("root/apps/notes");
    let root = s.root();
    let plain = create(
        &ctx(),
        &root,
        &rel("notes/a.md"),
        b"x",
        None,
        &all,
        &NoHistory,
    );
    assert_eq!(plain.err(), Some(StoreError::Fs(FsError::NotFound)));
    assert!(!s.exists("root/notes"));
    // Case A-032: `data/` itself and every folder below it are created.
    let data = rel("apps/notes/data");
    create(
        &ctx(),
        &root,
        &rel("apps/notes/data/2026/09/today.md"),
        b"# Today\n",
        Some(&data),
        &all,
        &NoHistory,
    )
    .unwrap();
    assert_eq!(
        s.text("root/apps/notes/data/2026/09/today.md").unwrap(),
        "# Today\n"
    );
    let outside = create(
        &ctx(),
        &root,
        &rel("apps/notes/today.md"),
        b"x",
        Some(&data),
        &all,
        &NoHistory,
    );
    assert_eq!(outside.err(), Some(StoreError::Forbidden));
}

#[test]
fn folders_below_data_stop_at_the_depth_cap() {
    let s = Scratch::new();
    s.dir("root/apps/notes/data");
    let root = s.root();
    let data = rel("apps/notes/data");
    let depth = as_usize::DATA_MAX_DEPTH;
    let deep = |levels: usize| {
        let folders = vec!["d"; levels].join("/");
        rel(&format!("apps/notes/data/{folders}/x.md"))
    };
    let refused = create(
        &ctx(),
        &root,
        &deep(depth + 1),
        b"x",
        Some(&data),
        &all,
        &NoHistory,
    );
    assert_eq!(
        refused.err(),
        Some(StoreError::TooLarge {
            limit: crate::limits::DATA_DEPTH,
            actual: DATA_MAX_DEPTH + 1
        })
    );
    assert!(!s.exists("root/apps/notes/data/d"), "nothing is created");
    create(
        &ctx(),
        &root,
        &deep(depth),
        b"x",
        Some(&data),
        &all,
        &NoHistory,
    )
    .unwrap();
}

#[test]
fn folder_creation_asks_before_each_folder() {
    let s = Scratch::new();
    s.dir("root/apps/notes/data");
    s.file("root/apps/notes/data/file", "x");
    let root = s.root();
    let data = rel("apps/notes/data");
    let not_secret = |r: &Ref| !r.rel().is_within(&rel("apps/notes/data/secret"));
    let denied = create(
        &ctx(),
        &root,
        &rel("apps/notes/data/secret/deeper/x.md"),
        b"x",
        Some(&data),
        &not_secret,
        &NoHistory,
    );
    assert_eq!(denied.err(), Some(StoreError::Forbidden));
    assert!(!s.exists("root/apps/notes/data/secret"));
    let through_file = create(
        &ctx(),
        &root,
        &rel("apps/notes/data/file/x.md"),
        b"x",
        Some(&data),
        &all,
        &NoHistory,
    );
    assert_eq!(
        through_file.err(),
        Some(StoreError::Fs(FsError::NotAFolder))
    );
}

#[test]
fn delete_with_the_current_revision_removes_and_keeps_the_bytes() {
    let s = Scratch::new();
    s.file("root/apps/a/data/x.md", "hello\n");
    let root = s.root();
    let history = Recorder::default();
    let target = delete(
        &ctx(),
        &root,
        &rel("apps/a/data/x.md"),
        &rev(HELLO),
        &all,
        &history,
    )
    .unwrap();
    assert_eq!(target, main_ref("apps/a/data/x.md"));
    assert!(!s.exists("root/apps/a/data/x.md"));
    assert!(s.exists("root/apps/a/data"), "the folder stays");
    assert_eq!(history.kept.into_inner()[0].0, b"hello\n");
    assert_eq!(
        history.changes.into_inner(),
        [(
            Op::Delete,
            main_ref("apps/a/data/x.md"),
            Some(rev(HELLO)),
            None,
            Some(true)
        )]
    );
}

#[test]
fn a_stale_delete_is_a_conflict() {
    // Case A-036.
    let s = Scratch::new();
    s.file("root/a.md", "hello\n");
    s.dir("root/folder");
    let root = s.root();
    assert_eq!(
        delete(&ctx(), &root, &rel("a.md"), &rev(STALE), &all, &NoHistory).err(),
        Some(StoreError::Conflict {
            current: rev(HELLO),
            content: None
        })
    );
    assert!(s.exists("root/a.md"));
    assert_eq!(
        delete(&ctx(), &root, &rel("folder"), &rev(EMPTY), &all, &NoHistory).err(),
        Some(StoreError::Fs(FsError::IsFolder))
    );
    assert!(s.exists("root/folder"));
}

#[test]
fn a_folder_lock_waits_for_its_holder_under_any_spelling() {
    let s = Scratch::new();
    s.dir("root/data");
    s.symlink("root/alias", "data");
    let root = s.root();
    let held = lock(&ctx(), root.open_dir(&ctx(), &rel("data")).unwrap()).unwrap();
    let soon = Ctx::with_deadline(Instant::now() + Duration::from_millis(50));
    let waiting = lock(&soon, root.open_dir(&ctx(), &rel("alias")).unwrap());
    assert_eq!(
        waiting.err(),
        Some(StoreError::Fs(FsError::Stopped(Stop::DeadlineExceeded)))
    );
    drop(held);
    assert!(lock(&ctx(), root.open_dir(&ctx(), &rel("alias")).unwrap()).is_ok());
}

#[test]
fn concurrent_writers_lose_no_update() {
    let s = Scratch::new();
    s.file("root/data/count.txt", "");
    let root = s.root();
    let (threads, rounds) = (4, 25);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                for _ in 0..rounds {
                    loop {
                        let file = rel("data/count.txt");
                        let now = read(&ctx(), &root, &file, crate::limits::READ, &all).unwrap();
                        let mut next = now.bytes.clone();
                        next.push(b'x');
                        match replace(&ctx(), &root, &file, &next, &now.revision, &all, &NoHistory)
                        {
                            Ok(_) => break,
                            Err(StoreError::Conflict { .. }) => continue,
                            Err(other) => panic!("{other:?}"),
                        }
                    }
                }
            });
        }
    });
    assert_eq!(
        s.text("root/data/count.txt").unwrap().len(),
        threads * rounds
    );
    assert!(leftovers(&s, "root/data").is_empty());
}

#[test]
fn a_stopped_context_writes_nothing() {
    let s = Scratch::new();
    s.file("root/a.md", "hello\n");
    let root = s.root();
    let stopped = Ctx::background();
    stopped.cancel();
    let cancelled = Some(StoreError::Fs(FsError::Stopped(Stop::Cancelled)));
    assert_eq!(
        replace(
            &stopped,
            &root,
            &rel("a.md"),
            b"x",
            &rev(HELLO),
            &all,
            &NoHistory
        )
        .err(),
        cancelled
    );
    assert_eq!(
        create(&stopped, &root, &rel("b.md"), b"x", None, &all, &NoHistory).err(),
        cancelled
    );
    assert_eq!(s.text("root/a.md").unwrap(), "hello\n");
    assert!(!s.exists("root/b.md"));
}

/// A write stopped at any of its steps is whole or not made. Either it
/// says that it stopped, and then it changed nothing and recorded nothing;
/// or it answers, and then the change is in the folder and recorded once.
/// No stop falls between the rename, or the unlink, and the flush that
/// follows it (`spec/refs-and-storage.md` §5.1 step 6), nor between a
/// change and its answer.
#[test]
fn a_write_stopped_at_any_step_is_whole_or_not_made() {
    type Write<'a> = Box<dyn Fn(&Ctx, &Recorder) -> Result<(), StoreError> + 'a>;
    let s = Scratch::new();
    let root = s.root();
    let writes: [(&str, Write<'_>); 3] = [
        (
            "a replace",
            Box::new(|ctx, keeper| {
                replace(
                    ctx,
                    &root,
                    &rel("a.md"),
                    b"next\n",
                    &rev(HELLO),
                    &all,
                    keeper,
                )
                .map(drop)
            }),
        ),
        (
            "a create",
            Box::new(|ctx, keeper| {
                create(ctx, &root, &rel("b.md"), b"next\n", None, &all, keeper).map(drop)
            }),
        ),
        (
            "a delete",
            Box::new(|ctx, keeper| {
                delete(ctx, &root, &rel("a.md"), &rev(HELLO), &all, keeper).map(drop)
            }),
        ),
    ];
    let held = || (s.text("root/a.md"), s.text("root/b.md"));
    for (what, write) in &writes {
        let mut passed = 0;
        loop {
            s.file("root/a.md", "hello\n");
            let _ = std::fs::remove_file(s.path.join("root/b.md"));
            let before = held();
            let keeper = Recorder::default();
            let ctx = Ctx::stopping_after(passed);
            let outcome = write(&ctx, &keeper);
            let recorded = keeper.changes.borrow().len();
            match &outcome {
                Ok(()) => {
                    assert_ne!(held(), before, "{what} that answered is in the folder");
                    assert_eq!(recorded, 1, "{what} that answered is recorded");
                }
                Err(error) => {
                    assert_eq!(
                        error,
                        &StoreError::Fs(FsError::Stopped(Stop::Cancelled)),
                        "{what} stopped after {passed} checks"
                    );
                    assert_eq!(
                        (held(), recorded),
                        (before, 0),
                        "{what} stopped after {passed} checks said so and changed something"
                    );
                }
            }
            assert!(
                leftovers(&s, "root").is_empty(),
                "{what}: no temporary file"
            );
            // A context that still passes was not stopped: the write ran whole.
            if ctx.check().is_ok() {
                assert_eq!(outcome, Ok(()), "{what}, which no stop reached");
                break;
            }
            passed += 1;
            assert!(passed < 1_000, "{what} never finished");
        }
        assert!(passed > 3, "{what}: a stop fell at each of its steps");
    }
}

/// A staged tree stopped at any of its steps is published whole, flushed
/// and answered, or says that it stopped and leaves nothing: no stop falls
/// between the rename that publishes it (`spec/refs-and-storage.md` §5.2)
/// and its flush.
#[test]
fn a_stage_stopped_at_any_step_is_published_or_leaves_nothing() {
    use super::Stage;
    let s = Scratch::new();
    s.dir("root/apps");
    let root = s.root();
    let mut passed = 0;
    loop {
        let _ = std::fs::remove_dir_all(s.path.join("root/apps/new"));
        let ctx = Ctx::stopping_after(passed);
        let published = root
            .open_dir(&ctx, &rel("apps"))
            .map_err(StoreError::from)
            .and_then(|apps| {
                let mut stage = Stage::new(&ctx, &apps)?;
                stage.add(&ctx, &rel("app.html"), b"<p>")?;
                stage.add(&ctx, &rel("data/log.json"), b"[]")?;
                stage.publish(&ctx, ["new".to_owned()], &all)
            });
        match &published {
            Ok(name) => {
                assert_eq!(name, "new");
                assert_eq!(s.text("root/apps/new/data/log.json").unwrap(), "[]");
            }
            Err(error) => {
                assert_eq!(
                    error,
                    &StoreError::Fs(FsError::Stopped(Stop::Cancelled)),
                    "stopped after {passed} checks"
                );
                assert_eq!(
                    s.names("root/apps"),
                    Vec::<String>::new(),
                    "a stage stopped after {passed} checks said so and left something"
                );
            }
        }
        if ctx.check().is_ok() {
            assert!(published.is_ok(), "a stage that no stop reached");
            break;
        }
        passed += 1;
        assert!(passed < 1_000, "the stage never finished");
    }
    assert!(passed > 5, "a stop fell at each of its steps");
}

mod properties {
    //! Properties of revisions and of the digest guard
    //! (`spec/refs-and-storage.md` §4, §5.1).

    use super::super::{NoHistory, Revision, StoreError, create, read, replace};
    use super::all;
    use crate::testing::{Scratch, ctx, rel};
    use proptest::prelude::*;
    use sha2::{Digest, Sha256};

    fn content() -> impl Strategy<Value = Vec<u8>> {
        prop::collection::vec(any::<u8>(), 0..512)
    }

    proptest! {
        #[test]
        fn a_revision_is_the_lowercase_sha256_of_the_bytes(bytes in content()) {
            let revision = Revision::of(&bytes);
            prop_assert_eq!(revision.as_str().len(), "sha256:".len() + 64);
            prop_assert_eq!(Revision::parse(revision.as_str()), Some(revision.clone()));
            prop_assert_eq!(&Revision::from_digest(&Sha256::digest(&bytes)), &revision);
            prop_assert!(revision.hex().bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        }

        #[test]
        fn different_bytes_have_different_revisions(a in content(), b in content()) {
            prop_assume!(a != b);
            prop_assert_ne!(Revision::of(&a), Revision::of(&b));
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn a_stale_base_always_conflicts(current in content(), next in content(), stale in any::<[u8; 32]>()) {
            let stale = Revision::from_digest(&stale);
            prop_assume!(stale != Revision::of(&current));
            let s = Scratch::new();
            s.bytes("root/a.bin", &current);
            let root = s.root();
            let result = replace(&ctx(), &root, &rel("a.bin"), &next, &stale, &all, &NoHistory);
            prop_assert_eq!(
                result.err(),
                Some(StoreError::Conflict { current: Revision::of(&current), content: Some(current.clone()) })
            );
            prop_assert_eq!(std::fs::read(s.root_path().join("a.bin")).unwrap(), current);
        }

        #[test]
        fn what_is_written_reads_back_with_its_revision(first in content(), second in content()) {
            let s = Scratch::new();
            let root = s.root();
            let file = rel("a.bin");
            let created = create(&ctx(), &root, &file, &first, None, &all, &NoHistory).unwrap();
            prop_assert_eq!(&created.revision, &Revision::of(&first));
            let got = read(&ctx(), &root, &file, crate::limits::READ, &all).unwrap();
            prop_assert_eq!(&got.bytes, &first);
            prop_assert_eq!(&got.revision, &created.revision);
            let replaced = replace(&ctx(), &root, &file, &second, &got.revision, &all, &NoHistory).unwrap();
            prop_assert_eq!(&replaced.revision, &Revision::of(&second));
            let got = read(&ctx(), &root, &file, crate::limits::READ, &all).unwrap();
            prop_assert_eq!(got.bytes, second);
        }
    }
}

#[test]
fn a_staged_tree_is_published_whole_under_the_first_free_name() {
    use super::Stage;
    let s = Scratch::new();
    s.file("root/apps/taken/app.html", "old");
    let root = s.root();
    let apps = root.open_dir(&ctx(), &rel("apps")).unwrap();
    let mut stage = Stage::new(&ctx(), &apps).unwrap();
    stage.add(&ctx(), &rel("app.html"), b"<p>").unwrap();
    stage
        .add(&ctx(), &rel("data/log/today.json"), b"[]")
        .unwrap();
    assert!(matches!(
        stage.add(&ctx(), &rel("app.html"), b"again"),
        Err(StoreError::Fs(FsError::Exists))
    ));
    assert_eq!(
        s.names("root/apps").len(),
        2,
        "the stage is hidden until published"
    );
    let name = stage
        .publish(&ctx(), ["taken".to_owned(), "taken-2".to_owned()], &all)
        .unwrap();
    assert_eq!(name, "taken-2");
    assert_eq!(
        s.text("root/apps/taken/app.html").unwrap(),
        "old",
        "never replaced"
    );
    assert_eq!(s.text("root/apps/taken-2/app.html").unwrap(), "<p>");
    assert_eq!(
        s.text("root/apps/taken-2/data/log/today.json").unwrap(),
        "[]"
    );
    assert_eq!(s.names("root/apps"), ["taken", "taken-2"]);
}

#[test]
fn a_stage_vanishes_unless_published() {
    use super::Stage;
    let s = Scratch::new();
    s.dir("root/apps");
    let root = s.root();
    let apps = root.open_dir(&ctx(), &rel("apps")).unwrap();
    {
        let mut stage = Stage::new(&ctx(), &apps).unwrap();
        stage.add(&ctx(), &rel("a"), b"1").unwrap();
        stage.add(&ctx(), &rel("sub/b"), b"2").unwrap();
    }
    {
        let mut stage = Stage::new(&ctx(), &apps).unwrap();
        stage.add(&ctx(), &rel("one.bin"), b"1").unwrap();
        let refuse = |_: &Ref| false;
        assert!(matches!(
            stage.publish(&ctx(), ["x".to_owned()], &refuse),
            Err(StoreError::Forbidden)
        ));
    }
    assert_eq!(
        s.names("root/apps"),
        Vec::<String>::new(),
        "every stage removed"
    );
}
