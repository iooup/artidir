//! History (`spec/refs-and-storage.md` §8): kept bytes, activity, restore,
//! `seen`, and pruning, with a fake clock. Bytes files get their dates set
//! explicitly, so nothing depends on the real clock.

use super::{
    Act, Entry, Filter, History, Kept, NameKey, PrincipalKind, Pruned, Reach, RestoreError,
    RestoreGuards, declared, reach, ref_mark, run_id, run_mark,
};
use crate::clock::Clock;
use crate::clock::fake::FakeClock;
use crate::fsroot::Root;
use crate::limits::HISTORY_MAX_AGE_DAYS;
use crate::limits::as_usize;
use crate::refs::SourceId;
use crate::store::{self, Revision, StoreError};
use crate::testing::{DAY, HELLO, MINE, STALE, Scratch, all, ctx, main_ref, rel, rev};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const HOUR: Duration = Duration::from_secs(3600);
const MINUTE: Duration = Duration::from_secs(60);

fn start() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(DAY * 86_400)
}

struct Env {
    s: Scratch,
    clock: Arc<FakeClock>,
    history: History,
    root: Root,
    root_path: PathBuf,
}

/// What a restore by the shell is held to in `env`: nothing narrows it.
fn by_the_shell(env: &Env) -> RestoreGuards<'_> {
    RestoreGuards {
        allow: &all,
        check: &|_, _| Ok(()),
        keeper: env.history.recording(PrincipalKind::Shell, &env.root_path),
        echo: &crate::store::NoEcho,
    }
}

impl Env {
    fn new() -> Env {
        Env::with(|history| history)
    }

    fn with(configure: impl FnOnce(History) -> History) -> Env {
        Env::seeded(|_| {}, configure)
    }

    /// An `Env` whose scratch folder `seed` fills before history opens.
    fn seeded(seed: impl FnOnce(&Scratch), configure: impl FnOnce(History) -> History) -> Env {
        let s = Scratch::new();
        seed(&s);
        let clock = Arc::new(FakeClock::at_day(DAY));
        let history = History::open(&ctx(), &s.path.join("state/history"), clock.clone()).unwrap();
        let history = configure(history);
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

    fn roots(&self) -> impl Fn(&SourceId) -> Option<PathBuf> + '_ {
        |id: &SourceId| id.is_main().then(|| self.root_path.clone())
    }

    fn list(&self, target: Option<&str>) -> Vec<Entry> {
        let target = target.map(main_ref);
        self.history
            .list(
                &ctx(),
                &Filter {
                    target: target.as_ref(),
                    ..Filter::default()
                },
                100,
                &self.roots(),
                &|_, _| true,
            )
            .unwrap()
    }

    fn replace(&self, path: &str, content: &str, base: &Revision) -> Revision {
        let keeper = self
            .history
            .recording(PrincipalKind::Shell, &self.root_path);
        let written = store::replace(
            &ctx(),
            &self.root,
            &rel(path),
            content.as_bytes(),
            base,
            &all,
            &keeper,
        )
        .unwrap();
        written.revision
    }

    fn bytes_path(&self, revision: &Revision) -> PathBuf {
        let hex = revision.as_str().strip_prefix("sha256:").unwrap();
        self.s.path.join("state/history/bytes").join(hex)
    }

    /// Dates a kept bytes file, as if it had been kept at `time`.
    fn date_bytes(&self, revision: &Revision, time: SystemTime) {
        date(&self.bytes_path(revision), time);
    }

    /// Holds what `path` has now, as a look at the disk does, and dates
    /// what that wrote, and nothing else, as of the fake clock's now.
    fn hold(&self, path: &str, content: &[u8]) {
        let files = [
            self.bytes_path(&Revision::of(content)),
            self.held_path(path),
        ];
        let dates = || files.each_ref().map(|file| modified(file));
        let before = dates();
        self.history
            .hold(&ctx(), &self.root_path, &main_ref(path), Some(content));
        for ((file, before), after) in files.iter().zip(before).zip(dates()) {
            if after != before {
                date(file, self.clock.now());
            }
        }
    }

    fn held_path(&self, path: &str) -> PathBuf {
        let root = self.root_path.to_string_lossy();
        let marker = super::marker_of(&root, &main_ref(path).to_string());
        self.s.path.join("state/history/held").join(marker)
    }

    /// What the newest records of `path` name, newest first: the act, and
    /// what the file was before and after it.
    fn told(&self, path: &str) -> Vec<(Act, Option<Revision>, Option<Revision>)> {
        self.list(Some(path))
            .into_iter()
            .map(|e| (e.act, e.before, e.after))
            .collect()
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Dates the file at `path`.
fn date(path: &Path, time: SystemTime) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(time).unwrap();
}

fn entry(at: SystemTime, path: &str, act: Act, before: Option<&str>, after: Option<&str>) -> Entry {
    Entry {
        at,
        target: main_ref(path),
        act,
        actor: PrincipalKind::Shell,
        before: before.map(rev),
        after: after.map(rev),
        available: false,
        history: None,
        by: None,
        run: None,
        proposed: None,
        app: None,
    }
}

#[test]
fn opening_creates_the_history_folders() {
    let env = Env::new();
    for folder in ["bytes", "activity", "seen"] {
        assert!(env.s.exists(&format!("state/history/{folder}")), "{folder}");
    }
}

#[test]
fn a_replace_keeps_the_old_bytes_and_records_a_write() {
    let env = Env::new();
    env.s.file("root/notes/hello.md", "hello\n");
    env.replace("notes/hello.md", "mine\n", &rev(HELLO));
    let kept = std::fs::read(env.bytes_path(&rev(HELLO))).unwrap();
    assert_eq!(kept, b"hello\n");
    assert_eq!(
        env.list(Some("notes/hello.md")),
        [Entry {
            available: true,
            history: Some(Kept::Kept),
            ..entry(
                start(),
                "notes/hello.md",
                Act::Write,
                Some(HELLO),
                Some(MINE)
            )
        }]
    );
}

#[test]
fn a_deleted_file_is_restored_from_history() {
    // Case A-038.
    let env = Env::new();
    env.s.file("root/notes/hello.md", "hello\n");
    let keeper = env.history.recording(PrincipalKind::Shell, &env.root_path);
    store::delete(
        &ctx(),
        &env.root,
        &rel("notes/hello.md"),
        &rev(HELLO),
        &all,
        &keeper,
    )
    .unwrap();
    let listed = env.list(Some("notes/hello.md"));
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].act, listed[0].actor, listed[0].available),
        (Act::Delete, PrincipalKind::Shell, true)
    );
    env.clock.advance(HOUR);
    let restored = env
        .history
        .restore(
            &ctx(),
            &env.root,
            &rel("notes/hello.md"),
            &rev(HELLO),
            None,
            by_the_shell(&env),
        )
        .unwrap();
    assert_eq!(restored.revision, rev(HELLO));
    assert_eq!(env.s.text("root/notes/hello.md").unwrap(), "hello\n");
    let listed = env.list(Some("notes/hello.md"));
    assert_eq!(
        listed.iter().map(|e| e.act).collect::<Vec<_>>(),
        [Act::Restore, Act::Delete],
        "newest first"
    );
    assert_eq!(listed[0].at, start() + HOUR);
    assert_eq!(listed[0].after, Some(rev(HELLO)));
    assert_eq!(listed[0].before, None);
}

#[test]
fn restoring_over_a_file_needs_its_current_revision() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    let restore = |base: &str| {
        env.history.restore(
            &ctx(),
            &env.root,
            &rel("a.md"),
            &rev(HELLO),
            Some(&rev(base)),
            by_the_shell(&env),
        )
    };
    assert!(matches!(
        restore(STALE),
        Err(RestoreError::Store(StoreError::Conflict { .. }))
    ));
    assert_eq!(env.s.text("root/a.md").unwrap(), "mine\n");
    restore(MINE).unwrap();
    assert_eq!(env.s.text("root/a.md").unwrap(), "hello\n");
    // Without a base, the file must be gone.
    let over = env.history.restore(
        &ctx(),
        &env.root,
        &rel("a.md"),
        &rev(MINE),
        None,
        by_the_shell(&env),
    );
    assert!(matches!(
        over,
        Err(RestoreError::Store(StoreError::Fs(
            crate::fsroot::FsError::Exists
        )))
    ));
}

#[test]
fn restore_needs_a_record_made_under_this_root_and_intact_bytes() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    let elsewhere = Path::new("/elsewhere/workspace");
    let keeper = env.history.recording(PrincipalKind::Shell, elsewhere);
    store::replace(
        &ctx(),
        &env.root,
        &rel("a.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &keeper,
    )
    .unwrap();
    let restore = |revision: &Revision| {
        env.history.restore(
            &ctx(),
            &env.root,
            &rel("a.md"),
            revision,
            Some(&rev(MINE)),
            by_the_shell(&env),
        )
    };
    assert!(
        !env.list(Some("a.md"))[0].available,
        "made under another root"
    );
    assert!(matches!(
        restore(&rev(HELLO)),
        Err(RestoreError::NotRecorded)
    ));
    assert!(matches!(
        restore(&Revision::of(b"never kept")),
        Err(RestoreError::NotRecorded)
    ));
    // Recorded here, then the bytes go missing or change.
    env.replace("a.md", "again\n", &rev(MINE));
    std::fs::write(env.bytes_path(&rev(MINE)), "tampered").unwrap();
    assert!(matches!(
        restore_at(&env, &rev(MINE), &Revision::of(b"again\n")),
        Err(RestoreError::Gone)
    ));
    std::fs::remove_file(env.bytes_path(&rev(MINE))).unwrap();
    assert!(matches!(
        restore_at(&env, &rev(MINE), &Revision::of(b"again\n")),
        Err(RestoreError::Gone)
    ));
    assert_eq!(env.s.text("root/a.md").unwrap(), "again\n");
    assert!(!env.list(Some("a.md"))[0].available, "the bytes are gone");
}

/// `history.read` (decision 49): the bytes of a revision recorded for
/// that Ref under this root, while they match their digest, as they were;
/// reading records nothing.
#[test]
fn a_kept_revision_is_read_where_it_was_recorded_and_while_it_is_intact() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/b.md", "hello\n");
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    let read = |path: &str, revision: &Revision, root: &Path| {
        env.history
            .read(&ctx(), root, &main_ref(path), revision)
            .map(|bytes| String::from_utf8(bytes).unwrap())
    };
    let here = env.root_path.clone();
    assert_eq!(read("a.md", &rev(HELLO), &here), Ok("hello\n".to_owned()));
    // What the write left is recorded, and kept only once a later write
    // or a look keeps it.
    assert!(matches!(
        read("a.md", &mine, &here),
        Err(RestoreError::Gone)
    ));
    // Recorded for another Ref, under another root, or never.
    for (path, revision, root) in [
        ("b.md", rev(HELLO), here.as_path()),
        ("a.md", rev(HELLO), Path::new("/elsewhere/workspace")),
        ("a.md", Revision::of(b"never kept"), here.as_path()),
    ] {
        assert!(
            matches!(read(path, &revision, root), Err(RestoreError::NotRecorded)),
            "{path} {revision}"
        );
    }
    std::fs::write(env.bytes_path(&rev(HELLO)), "tampered").unwrap();
    assert!(matches!(
        read("a.md", &rev(HELLO), &here),
        Err(RestoreError::Gone)
    ));
    assert_eq!(env.list(None).len(), 1, "reading recorded nothing");
}

fn restore_at(
    env: &Env,
    revision: &Revision,
    base: &Revision,
) -> Result<store::Written, RestoreError> {
    env.history.restore(
        &ctx(),
        &env.root,
        &rel("a.md"),
        revision,
        Some(base),
        by_the_shell(env),
    )
}

#[test]
fn a_create_is_recorded_without_bytes() {
    let env = Env::new();
    env.s.dir("root/notes");
    let keeper = env.history.recording(PrincipalKind::Guest, &env.root_path);
    store::create(
        &ctx(),
        &env.root,
        &rel("notes/new.md"),
        b"mine\n",
        None,
        &all,
        &keeper,
    )
    .unwrap();
    assert_eq!(
        env.list(Some("notes/new.md")),
        [Entry {
            actor: PrincipalKind::Guest,
            ..entry(start(), "notes/new.md", Act::Create, None, Some(MINE))
        }]
    );
}

#[test]
fn a_write_goes_on_when_history_cannot_keep_the_bytes() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    let bytes = env.s.path.join("state/history/bytes");
    std::fs::remove_dir(&bytes).unwrap();
    std::fs::write(&bytes, "not a folder").unwrap();
    env.replace("a.md", "mine\n", &rev(HELLO));
    assert_eq!(env.s.text("root/a.md").unwrap(), "mine\n");
    let listed = env.list(Some("a.md"));
    assert_eq!(listed[0].history, Some(Kept::Skipped));
    assert!(!listed[0].available);
}

#[test]
fn listing_without_a_ref_shows_recent_activity_in_available_sources() {
    let env = Env::new();
    env.s.dir("root/notes");
    for name in ["a.md", "b.md", "c.md"] {
        let keeper = env.history.recording(PrincipalKind::Shell, &env.root_path);
        let path = format!("notes/{name}");
        store::create(&ctx(), &env.root, &rel(&path), b"x", None, &all, &keeper).unwrap();
        env.clock.advance(HOUR);
    }
    // A source that is no longer available.
    env.s.dir("docs/notes");
    let docs = Root::open(
        &ctx(),
        SourceId::parse("docs").unwrap(),
        &env.s.path.join("docs"),
    )
    .unwrap();
    let docs_path = env.s.path.join("docs");
    let keeper = env.history.recording(PrincipalKind::Cli, &docs_path);
    store::create(&ctx(), &docs, &rel("notes/d.md"), b"x", None, &all, &keeper).unwrap();
    let recent = env
        .history
        .list(&ctx(), &Filter::default(), 2, &env.roots(), &|_, _| true)
        .unwrap();
    let refs: Vec<String> = recent.iter().map(|e| e.target.to_string()).collect();
    assert_eq!(refs, ["main:notes/c.md", "main:notes/b.md"]);
    assert_eq!(env.list(Some("notes/a.md")).len(), 1);
}

#[test]
fn an_entry_is_recorded_once_per_revision_it_shows() {
    // Case A-052, from the history side: `guest.open` and `app.entry` call it.
    let env = Env::new();
    let entry_ref = main_ref("apps/journal/app.html");
    let seen = |bytes: &[u8], root: &Path| {
        env.history
            .seen(&ctx(), root, &entry_ref, bytes, PrincipalKind::Shell);
    };
    seen(b"<p>one</p>", &env.root_path);
    seen(b"<p>one</p>", &env.root_path);
    let one = Revision::of(b"<p>one</p>");
    let listed = env.list(Some("apps/journal/app.html"));
    assert_eq!(
        listed,
        [Entry {
            available: true,
            history: Some(Kept::Kept),
            ..entry(
                start(),
                "apps/journal/app.html",
                Act::Seen,
                None,
                Some(one.as_str())
            )
        }]
    );
    env.clock.advance(HOUR);
    seen(b"<p>two</p>", &env.root_path);
    seen(b"<p>one</p>", Path::new("/elsewhere/workspace"));
    assert_eq!(env.list(Some("apps/journal/app.html")).len(), 3);
}

#[test]
fn pruning_drops_what_is_older_than_the_age_cap() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.date_bytes(&rev(HELLO), start());
    env.clock
        .advance(Duration::from_secs(HISTORY_MAX_AGE_DAYS * 86_400) + HOUR);
    env.replace("a.md", "again\n", &rev(MINE));
    env.date_bytes(
        &rev(MINE),
        start() + Duration::from_secs(HISTORY_MAX_AGE_DAYS * 86_400) + HOUR,
    );
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    let listed = env.list(Some("a.md"));
    assert_eq!(listed.len(), 1, "the old record went");
    assert_eq!(listed[0].before, Some(rev(MINE)));
    assert!(listed[0].available);
    assert!(!env.bytes_path(&rev(HELLO)).exists(), "the old bytes went");
}

#[test]
fn bytes_kept_again_are_as_old_as_the_last_time() {
    // The content a write replaces was kept before, for a write 29 days
    // earlier: the undo of today's write lasts as any other's does.
    let env = Env::new();
    let day = Duration::from_secs(86_400);
    env.s.file("root/a.md", "hello\n");
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    env.replace("a.md", "hello\n", &mine);
    env.date_bytes(&rev(HELLO), start());
    env.clock.advance(day * 29);
    env.replace("a.md", "stale\n", &rev(HELLO));
    env.clock.advance(day * 2);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    let listed = env.list(Some("a.md"));
    assert_eq!(listed[0].before, Some(rev(HELLO)));
    assert!(listed[0].available, "a write two days old is undone");
}

#[test]
fn a_version_held_for_months_is_there_when_the_disk_changes() {
    let day = Duration::from_secs(86_400);
    let page = b"<p>one</p>";
    // Looked at each day the app runs, or once and never again.
    for (looks, there) in [(true, true), (false, false)] {
        let env = Env::new();
        env.hold("a/app.html", page);
        for _ in 0..46 {
            env.clock.advance(day);
            if looks {
                env.hold("a/app.html", page);
            }
            assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
        }
        assert!(env.told("a/app.html").is_empty(), "holding is no activity");
        let target = main_ref("a/app.html");
        let changed = Some(b"<p>two</p>".as_slice());
        env.history.hold(&ctx(), &env.root_path, &target, changed);
        let told = env.told("a/app.html");
        if !there {
            assert!(told.is_empty(), "{told:?}");
            continue;
        }
        let one = Revision::of(page);
        let two = Revision::of(b"<p>two</p>");
        assert_eq!(
            told,
            [
                (Act::Seen, None, Some(two)),
                (Act::Seen, None, Some(one.clone())),
            ]
        );
        env.date_bytes(&one, env.clock.now());
        env.clock.advance(day * 29);
        assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
        assert!(env.list(Some("a/app.html"))[1].available);
    }
}

#[test]
fn what_is_held_and_stays_is_written_again_once_a_day() {
    let env = Env::new();
    env.hold("a/arti.json", b"{}");
    let marker = env.held_path("a/arti.json");
    env.clock.advance(HOUR);
    env.hold("a/arti.json", b"{}");
    assert_eq!(modified(&marker), Some(start()), "not within a day");
    env.clock.advance(HOUR * 23);
    env.hold("a/arti.json", b"{}");
    assert_eq!(modified(&marker), Some(env.clock.now()));
}

#[test]
fn a_version_replaced_on_disk_is_told_before_what_followed_it() {
    let one = || Some(Revision::of(b"one\n"));
    let two = || Some(Revision::of(b"two\n"));
    // Changed on disk, then written through the core before any look.
    let env = Env::new();
    env.hold("a/README.md", b"one\n");
    env.s.file("root/a/README.md", "two\n");
    env.clock.advance(HOUR);
    let three = env.replace("a/README.md", "three\n", &two().unwrap());
    assert_eq!(
        env.told("a/README.md"),
        [(Act::Write, two(), Some(three)), (Act::Seen, None, one()),]
    );
    assert!(!env.held_path("a/README.md").exists());
    // Changed on disk, then opened before any look.
    env.hold("a/app.html", b"one\n");
    env.clock.advance(HOUR);
    env.history.seen(
        &ctx(),
        &env.root_path,
        &main_ref("a/app.html"),
        b"two\n",
        PrincipalKind::Shell,
    );
    assert_eq!(
        env.told("a/app.html"),
        [(Act::Seen, None, two()), (Act::Seen, None, one())]
    );
}

#[test]
fn pruning_keeps_the_newest_bytes_within_the_size_cap() {
    let env = Env::with(|h| h.with_limits(10, Duration::from_secs(30 * 86_400)));
    env.s.file("root/a.md", "aaaaa\n");
    // A minute apart: ordered records, and within one pruning interval.
    let a = Revision::of(b"aaaaa\n");
    let b = env.replace("a.md", "bbbbb\n", &a);
    env.clock.advance(MINUTE);
    let c = env.replace("a.md", "ccccc\n", &b);
    env.clock.advance(MINUTE);
    env.replace("a.md", "ddddd\n", &c);
    for (i, revision) in [&a, &b, &c].into_iter().enumerate() {
        env.date_bytes(revision, start() + HOUR * u32::try_from(i).unwrap());
    }
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert!(!env.bytes_path(&a).exists());
    assert!(!env.bytes_path(&b).exists());
    assert!(env.bytes_path(&c).exists(), "6 bytes fit in 10");
    let listed = env.list(Some("a.md"));
    assert_eq!(listed.len(), 3, "records stay");
    let available: Vec<bool> = listed.iter().map(|e| e.available).collect();
    assert_eq!(available, [true, false, false]);
}

/// One Ref that changes often never takes another's undo: each Ref keeps
/// its newest `HistoryMaxVersions` versions first, their records and their
/// bytes, and only then does the store's size cap reach anyone's
/// (`spec/refs-and-storage.md` §8).
#[test]
fn pruning_keeps_each_ref_s_newest_versions_first() {
    let env = Env::with(|h| h.with_counts(2, 1000));
    env.s.file("root/busy.json", "0\n");
    env.s.file("root/quiet.md", "q0\n");
    let mut base = Revision::of(b"0\n");
    let mut kept = vec![base.clone()];
    for n in 1..=4 {
        env.clock.advance(MINUTE);
        base = env.replace("busy.json", &format!("{n}\n"), &base);
        kept.push(base.clone());
    }
    env.clock.advance(MINUTE);
    let quiet = Revision::of(b"q0\n");
    env.replace("quiet.md", "q1\n", &quiet);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    // busy.json kept 0, 1, 2, and 3 as it changed; its newest two stay.
    assert!(!env.bytes_path(&kept[0]).exists() && !env.bytes_path(&kept[1]).exists());
    assert!(env.bytes_path(&kept[2]).exists() && env.bytes_path(&kept[3]).exists());
    assert!(env.bytes_path(&quiet).exists(), "another Ref's undo stays");
    let available: Vec<bool> = env
        .list(Some("busy.json"))
        .iter()
        .map(|e| e.available)
        .collect();
    assert_eq!(
        available,
        [true, true],
        "its older records go with their bytes"
    );
}

/// The activity keeps its newest `HistoryMaxRecords` records, so a listing
/// of it is never cut short by its own size.
#[test]
fn pruning_keeps_the_newest_records_within_their_cap() {
    let env = Env::with(|h| h.with_counts(1000, 3));
    env.s.file("root/a.md", "0\n");
    let mut base = Revision::of(b"0\n");
    for n in 1..=5 {
        env.clock.advance(MINUTE);
        base = env.replace("a.md", &format!("{n}\n"), &base);
    }
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    let listed = env.list(Some("a.md"));
    assert_eq!(listed.len(), 3, "the newest three");
    assert_eq!(listed[0].after, Some(base));
}

/// One Ref that changes often never takes another's records: its records
/// older than its newest `HistoryMaxVersions` kept versions go with their
/// bytes, before the records' cap reaches another Ref's. An agent that
/// wrote a few files thousands of times a day had pushed every other app's
/// records out, and a revision with no record cannot be restored.
#[test]
fn pruning_drops_a_busy_ref_s_old_records_before_another_ref_s() {
    let env = Env::with(|h| h.with_counts(2, 4));
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/busy.json", "0\n");
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    let mut base = Revision::of(b"0\n");
    for n in 1..=5 {
        env.clock.advance(MINUTE);
        base = env.replace("busy.json", &format!("{n}\n"), &base);
    }
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 3, .. })
    ));
    assert_eq!(
        env.list(Some("a.md")).len(),
        1,
        "the quiet file's record stays"
    );
    let busy: Vec<Option<Revision>> = env
        .list(Some("busy.json"))
        .iter()
        .map(|e| e.after.clone())
        .collect();
    assert_eq!(busy.len(), 2, "the busy file's newest two stay");
    assert_eq!(busy[0], Some(base));
    assert_eq!(
        restore_at(&env, &rev(HELLO), &mine).map(|w| w.revision),
        Ok(rev(HELLO)),
        "the quiet file can still be undone"
    );
}

/// Every artidir process on the machine prunes on one clock: a prune by
/// any of them — the desktop's helper, `artidir mcp`, an `artidir put` —
/// holds off the others for `PRUNE_EVERY`, where each process kept its own
/// time and a new `put` pruned every time.
#[test]
fn a_prune_by_another_process_holds_this_one_off() {
    let env = Env::new();
    let other =
        History::open(&ctx(), &env.s.path.join("state/history"), env.clock.clone()).unwrap();
    assert!(matches!(other.prune(&ctx()), Ok(Pruned::Done { .. })));
    env.s.file("root/a.md", "hello\n");
    env.clock.advance(MINUTE);
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    assert_eq!(env.history.prunes(), 0, "pruned a minute ago, by another");
    env.clock.advance(super::PRUNE_EVERY);
    env.replace("a.md", "again\n", &mine);
    assert_eq!(env.history.prunes(), 1, "due again");
}

#[test]
fn pruning_leaves_the_store_to_whoever_holds_it() {
    let env = Env::new();
    let state = Root::open(
        &ctx(),
        SourceId::parse("state").unwrap(),
        &env.s.path.join("state/history"),
    )
    .unwrap();
    let held = state.open_dir(&ctx(), &crate::refs::Rel::root()).unwrap();
    assert_eq!(held.try_lock(&ctx()), Ok(true));
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Busy)));
    drop(held);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
}

#[test]
fn a_durable_write_prunes_when_pruning_is_due() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.date_bytes(&rev(HELLO), start());
    env.clock
        .advance(Duration::from_secs(HISTORY_MAX_AGE_DAYS * 86_400) + HOUR);
    env.replace("a.md", "again\n", &rev(MINE));
    assert_eq!(env.list(Some("a.md")).len(), 1);
    assert!(!env.bytes_path(&rev(HELLO)).exists());
}

#[test]
fn a_record_names_its_time_and_never_its_root() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    let names = env.s.names("state/history/activity");
    assert_eq!(names.len(), 1);
    let parts: Vec<&str> = names[0].strip_suffix(".json").unwrap().split('-').collect();
    assert_eq!(parts[0], format!("{:016}", DAY * 86_400_000));
    assert_eq!(parts[1].len(), 16, "random");
    // The start of the SHA-256 of `main:a.md`, then of the bytes it kept.
    assert_eq!(&parts[2..], ["56e2bbee", "5891b5b5"]);
    // The record keeps its root on this machine, for `available`.
    let text = env
        .s
        .text(&format!("state/history/activity/{}", names[0]))
        .unwrap();
    assert!(text.contains("\"root\""));
    let created = env.s.path.join("root/b.md");
    let keeper = env.history.recording(PrincipalKind::Shell, &env.root_path);
    store::create(
        &ctx(),
        &env.root,
        &rel("b.md"),
        b"new\n",
        None,
        &all,
        &keeper,
    )
    .unwrap();
    assert!(created.exists());
    let names = env.s.names("state/history/activity");
    let create = names.iter().find(|n| n.contains("-27ddcf98")).unwrap();
    assert!(create.ends_with("-27ddcf98.json"), "kept nothing: {create}");
}

/// The records of a history from before names carried marks are read as
/// they were: by every look-up, and by the prune.
#[test]
fn a_record_named_before_its_marks_is_still_read() {
    let env = Env::with(|h| h.with_counts(1, 1000));
    env.s.file("root/a.md", "hello\n");
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    let activity = env.s.path.join("state/history/activity");
    let marked = env.s.names("state/history/activity").remove(0);
    let (ms, rest) = marked.split_once('-').unwrap();
    let older = format!("{ms}-{}.json", &rest[..16]);
    std::fs::rename(activity.join(&marked), activity.join(&older)).unwrap();
    assert_eq!(env.list(Some("a.md")).len(), 1);
    let found = env
        .history
        .latest_changes(&ctx(), &[main_ref("a.md")], &env.roots())
        .unwrap();
    assert_eq!(
        found.get(&main_ref("a.md")),
        Some(&(PrincipalKind::Shell, Some(mine.clone())))
    );
    env.clock.advance(MINUTE);
    let again = env.replace("a.md", "again\n", &mine);
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 1, .. })
    ));
    assert_eq!(
        env.s.names("state/history/activity").len(),
        1,
        "the older record was read, and is beyond a.md's one version"
    );
    assert!(!env.bytes_path(&rev(HELLO)).exists());
    assert_eq!(
        restore_at(&env, &mine, &again).map(|w| w.revision),
        Ok(mine)
    );
}

/// A name's marks only pass records over: a record read is checked whole,
/// so one whose name bears another Ref's mark is never taken for it.
#[test]
fn a_record_s_marks_pass_it_over_and_never_stand_for_it() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/b.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    let activity = env.s.path.join("state/history/activity");
    let name = env.s.names("state/history/activity").remove(0);
    // a.md's record, under b.md's mark.
    let posing = name.replace("-56e2bbee-", "-27ddcf98-");
    std::fs::rename(activity.join(&name), activity.join(&posing)).unwrap();
    assert!(env.list(Some("b.md")).is_empty(), "read, and a.md's");
    assert!(env.list(Some("a.md")).is_empty(), "passed over by name");
    assert_eq!(env.list(None).len(), 1, "every record without a Ref");
}

/// Bytes a Ref's records beyond its versions kept stay while a record of
/// another Ref still names them, though the prune never reads it.
#[test]
fn pruning_keeps_bytes_another_ref_s_record_kept() {
    let env = Env::with(|h| h.with_counts(2, 1000));
    env.s.file("root/quiet.md", "0\n");
    env.s.file("root/busy.json", "0\n");
    let zero = Revision::of(b"0\n");
    env.replace("quiet.md", "q\n", &zero);
    let mut base = zero.clone();
    let mut kept = vec![base.clone()];
    for n in 1..=4 {
        env.clock.advance(MINUTE);
        base = env.replace("busy.json", &format!("{n}\n"), &base);
        kept.push(base.clone());
    }
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done {
            records: 2,
            bytes: 1
        })
    ));
    assert!(env.bytes_path(&zero).exists(), "quiet.md's undo");
    assert!(!env.bytes_path(&kept[1]).exists(), "busy.json's alone");
    assert!(env.list(Some("quiet.md"))[0].available);
}

#[test]
fn the_latest_change_of_each_target_is_found_in_one_pass() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/b.md", "hello\n");
    env.s.file("root/c.md", "hello\n");
    let mine = env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    env.replace("a.md", "hello\n", &mine);
    env.clock.advance(MINUTE);
    // Seen records no change; a record under another root is not this
    // file's.
    env.history.seen(
        &ctx(),
        &env.root_path,
        &main_ref("a.md"),
        b"seen\n",
        PrincipalKind::Guest,
    );
    let elsewhere = env
        .history
        .recording(PrincipalKind::Mcp, Path::new("/elsewhere"));
    store::replace(
        &ctx(),
        &env.root,
        &rel("b.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &elsewhere,
    )
    .unwrap();
    let targets = [main_ref("a.md"), main_ref("b.md"), main_ref("c.md")];
    let found = env
        .history
        .latest_changes(&ctx(), &targets, &env.roots())
        .unwrap();
    assert_eq!(
        found.get(&main_ref("a.md")),
        Some(&(PrincipalKind::Shell, Some(rev(HELLO)))),
        "the newest write, not the seen record after it"
    );
    assert!(
        !found.contains_key(&main_ref("b.md")),
        "made under another root"
    );
    assert!(
        !found.contains_key(&main_ref("c.md")),
        "never written by the core"
    );
}

#[test]
fn a_write_keeps_the_name_its_writer_declared() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    let keeper = env
        .history
        .recording(PrincipalKind::Cli, &env.root_path)
        .by(Some(" notes\u{7}-agent\u{202e} "));
    store::replace(
        &ctx(),
        &env.root,
        &rel("a.md"),
        b"mine\n",
        &rev(HELLO),
        &all,
        &keeper,
    )
    .unwrap();
    let listed = env.list(Some("a.md"));
    assert_eq!(listed[0].actor, PrincipalKind::Cli);
    assert_eq!(listed[0].by.as_deref(), Some("notes-agent"));
    let names = env.s.names("state/history/activity");
    let text = env
        .s
        .text(&format!("state/history/activity/{}", names[0]))
        .unwrap();
    assert!(text.contains(r#""by":"notes-agent""#), "{text}");
}

#[test]
fn a_write_without_a_declared_name_records_none() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    assert_eq!(env.list(Some("a.md"))[0].by, None);
    let names = env.s.names("state/history/activity");
    let text = env
        .s
        .text(&format!("state/history/activity/{}", names[0]))
        .unwrap();
    assert!(!text.contains("\"by\""), "{text}");
}

#[test]
fn a_name_read_back_is_cleaned_again() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    let names = env.s.names("state/history/activity");
    let path = format!("state/history/activity/{}", names[0]);
    let text = env.s.text(&path).unwrap();
    let edited = text.replacen('}', r#","by":"evil\u202e\u0000name"}"#, 1);
    std::fs::write(env.s.path.join(&path), edited).unwrap();
    assert_eq!(env.list(Some("a.md"))[0].by.as_deref(), Some("evilname"));
}

#[test]
fn a_declared_name_loses_controls_and_layout_marks_and_is_bounded() {
    assert_eq!(declared("Claude Code"), Some("Claude Code".to_owned()));
    assert_eq!(declared("  وكيل البحث  "), Some("وكيل البحث".to_owned()));
    assert_eq!(
        declared("a\tb\nc\u{85}d\u{200b}e\u{200f}f\u{2066}g\u{2028}h\u{feff}i"),
        Some("abcdefghi".to_owned())
    );
    assert_eq!(declared(" \u{7}\u{202e} "), None);
    assert_eq!(declared(""), None);
    // The joiners Persian and emoji need stay where they mean something; a
    // soft hyphen and a joiner between Latin letters go, as from all text a
    // person reads (`report::judged`).
    assert_eq!(
        declared("نامه\u{200c}ها \u{ad}x\u{200d}y"),
        Some("نامه\u{200c}ها xy".to_owned())
    );
    assert_eq!(
        declared("Kitchen \u{2764}\u{fe0f} phone\u{fe0f}"),
        Some("Kitchen \u{2764}\u{fe0f} phone".to_owned())
    );
    let bound = as_usize::WRITER_NAME_MAX_BYTES;
    let long = "و".repeat(bound);
    let kept = declared(&long).unwrap();
    assert_eq!(kept.len(), bound, "cut at a character boundary");
    assert!(kept.chars().all(|c| c == 'و'));
    let odd = format!("a{}", "و".repeat(bound));
    assert_eq!(declared(&odd).unwrap().len(), bound - 1);
    // A cut between a joiner and what it joins drops the joiner too, so
    // the name is the same when the record is read and cleaned again.
    let family = "\u{1f468}\u{200d}\u{1f469}";
    let joined = format!("{}{family}", "a".repeat(bound - 7));
    let cut = declared(&joined).unwrap();
    assert_eq!(cut, format!("{}\u{1f468}", "a".repeat(bound - 7)));
    assert_eq!(declared(&cut), Some(cut));
}

#[test]
fn a_run_s_id_has_the_grammar_of_an_outbox_id() {
    for id in ["nightly-2026-12-19", "0", "a-", "mcp-0123456789abcdef"] {
        assert_eq!(run_id(id).as_deref(), Some(id));
    }
    let longest = format!("a{}", "b".repeat(63));
    assert_eq!(run_id(&longest), Some(longest.clone()));
    let too_long = format!("{longest}c");
    for wrong in [
        "",
        "-a",
        "Nightly",
        "a_b",
        "a b",
        " a",
        "a\n",
        "é",
        too_long.as_str(),
    ] {
        assert_eq!(run_id(wrong), None, "{wrong:?}");
    }
}

/// Writes `path`, which holds `hello\n`, as `keeper` records it.
fn write_as(env: &Env, path: &str, keeper: &super::Recording<'_>) {
    store::replace(
        &ctx(),
        &env.root,
        &rel(path),
        b"mine\n",
        &rev(HELLO),
        &all,
        keeper,
    )
    .unwrap();
}

#[test]
fn a_write_names_its_run_and_an_id_out_of_grammar_is_dropped() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/b.md", "hello\n");
    let cli = || env.history.recording(PrincipalKind::Cli, &env.root_path);
    write_as(&env, "a.md", &cli().running(Some("nightly-1")));
    write_as(&env, "b.md", &cli().running(Some("Nightly 1")));
    assert_eq!(
        env.s.text("root/b.md").as_deref(),
        Some("mine\n"),
        "the write goes on"
    );
    assert_eq!(env.list(Some("a.md"))[0].run.as_deref(), Some("nightly-1"));
    assert_eq!(env.list(Some("b.md"))[0].run, None);
    let names = env.s.names("state/history/activity");
    let text = |name: &str| {
        env.s
            .text(&format!("state/history/activity/{name}"))
            .unwrap()
    };
    let named: Vec<&String> = names.iter().filter(|n| n.contains('~')).collect();
    assert_eq!(named.len(), 1, "{names:?}");
    assert!(
        named[0].ends_with(&format!("~{}.json", super::run_mark("nightly-1"))),
        "{}",
        named[0]
    );
    assert!(text(named[0]).contains(r#""run":"nightly-1""#));
    let unnamed = names.iter().find(|n| !n.contains('~')).unwrap();
    assert!(!text(unnamed).contains("\"run\""));
}

#[test]
fn a_run_read_back_is_checked_again() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    let names = env.s.names("state/history/activity");
    let path = format!("state/history/activity/{}", names[0]);
    let text = env.s.text(&path).unwrap();
    let edited = text.replacen('}', r#","run":"Not\u202eA-Run"}"#, 1);
    std::fs::write(env.s.path.join(&path), edited).unwrap();
    assert_eq!(env.list(Some("a.md"))[0].run, None);
}

#[test]
fn a_writers_name_is_matched_by_its_key() {
    let env = Env::new();
    for path in ["a.md", "b.md", "c.md"] {
        env.s.file(&format!("root/{path}"), "hello\n");
    }
    let cli = |by: &str| {
        env.history
            .recording(PrincipalKind::Cli, &env.root_path)
            .by(Some(by))
    };
    // As a core whose rule kept no selector kept the name, and as one
    // keeps it now.
    write_as(&env, "a.md", &cli("Kitchen \u{2764} phone"));
    env.clock.advance(MINUTE);
    write_as(&env, "b.md", &cli("Kitchen \u{2764}\u{fe0f} phone"));
    env.clock.advance(MINUTE);
    write_as(&env, "c.md", &cli("Kitchen phone"));
    let listed = |by: &str| -> Vec<String> {
        let by = NameKey::of(&declared(by).unwrap());
        let filter = Filter {
            by: Some(&by),
            ..Filter::default()
        };
        env.history
            .list(&ctx(), &filter, 100, &env.roots(), &|_, _| true)
            .unwrap()
            .iter()
            .map(|e| e.target.rel().to_string())
            .collect()
    };
    for by in [
        "Kitchen \u{2764} phone",
        "Kitchen \u{2764}\u{fe0f} phone",
        "Kitchen \u{2764}\u{fe0e} phone",
    ] {
        assert_eq!(listed(by), ["b.md", "a.md"], "{by:?}");
    }
    assert_eq!(listed("Kitchen phone"), ["c.md"]);
    // Each entry still shows the name as it was kept.
    let shown: Vec<Option<String>> = env
        .history
        .list(&ctx(), &Filter::default(), 100, &env.roots(), &|_, _| true)
        .unwrap()
        .into_iter()
        .map(|e| e.by)
        .collect();
    assert_eq!(
        shown,
        [
            Some("Kitchen phone".to_owned()),
            Some("Kitchen \u{2764}\u{fe0f} phone".to_owned()),
            Some("Kitchen \u{2764} phone".to_owned())
        ]
    );
}

#[test]
fn history_list_narrows_by_run_by_name_and_span() {
    let env = Env::new();
    for path in ["a.md", "b.md", "c.md", "d.md"] {
        env.s.file(&format!("root/{path}"), "hello\n");
    }
    let start = i64::try_from(DAY * 86_400_000).unwrap();
    let minute = i64::try_from(MINUTE.as_millis()).unwrap();
    let cli = |by: &str| {
        env.history
            .recording(PrincipalKind::Cli, &env.root_path)
            .by(Some(by))
    };
    write_as(&env, "a.md", &cli("lab").running(Some("r1")));
    env.clock.advance(MINUTE);
    write_as(&env, "b.md", &cli("lab").running(Some("r2")));
    env.clock.advance(MINUTE);
    write_as(&env, "c.md", &cli("other"));
    env.clock.advance(MINUTE);
    env.replace("d.md", "mine\n", &rev(HELLO));
    let listed = |filter: Filter<'_>| -> Vec<String> {
        env.history
            .list(&ctx(), &filter, 100, &env.roots(), &|_, _| true)
            .unwrap()
            .iter()
            .map(|e| e.target.rel().to_string())
            .collect()
    };
    let none = Filter::default();
    assert_eq!(listed(none), ["d.md", "c.md", "b.md", "a.md"]);
    let run = |id| Filter {
        run: Some(id),
        ..none
    };
    assert_eq!(listed(run("r1")), ["a.md"]);
    assert_eq!(listed(run("r2")), ["b.md"]);
    assert!(listed(run("r3")).is_empty());
    let (lab, other) = (NameKey::of("lab"), NameKey::of("other"));
    let by = |key| Filter {
        by: Some(key),
        ..none
    };
    assert_eq!(listed(by(&lab)), ["b.md", "a.md"]);
    assert_eq!(listed(by(&other)), ["c.md"]);
    let span = Filter {
        since: Some(start + minute),
        until: Some(start + 2 * minute),
        ..none
    };
    assert_eq!(listed(span), ["c.md", "b.md"], "both ends held");
    let since = Filter {
        since: Some(start + 2 * minute + 1),
        ..none
    };
    assert_eq!(listed(since), ["d.md"]);
    let b = main_ref("b.md");
    let r1_of_b = Filter {
        target: Some(&b),
        run: Some("r1"),
        ..none
    };
    assert!(listed(r1_of_b).is_empty());
}

/// A name's run mark only passes records over: a record read is checked
/// whole, so one whose name bears another run's mark is never taken for it.
#[test]
fn a_run_s_mark_passes_a_record_over_and_never_stands_for_it() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    let keeper = env
        .history
        .recording(PrincipalKind::Cli, &env.root_path)
        .running(Some("r1"));
    write_as(&env, "a.md", &keeper);
    let activity = env.s.path.join("state/history/activity");
    let name = env.s.names("state/history/activity").remove(0);
    let posing = name.replace(&super::run_mark("r1"), &super::run_mark("r2"));
    std::fs::rename(activity.join(&name), activity.join(&posing)).unwrap();
    let listed = |id| {
        let filter = Filter {
            run: Some(id),
            ..Filter::default()
        };
        env.history
            .list(&ctx(), &filter, 100, &env.roots(), &|_, _| true)
            .unwrap()
            .len()
    };
    assert_eq!(listed("r1"), 0, "passed over by name");
    assert_eq!(listed("r2"), 0, "read, and r1's");
    assert_eq!(env.list(Some("a.md")).len(), 1, "read by its Ref");
}

/// The moment history's records begin (`spec/refs-and-storage.md` §8),
/// in milliseconds.
fn ms(time: SystemTime) -> u64 {
    crate::clock::unix_ms(time)
}

/// How far back `env`'s history holds every write of `main`, made under
/// the folder `main` is now.
fn reach(env: &Env) -> Reach {
    env.history
        .reach(&ctx(), &SourceId::main(), &env.root_path)
        .unwrap()
}

fn reach_of(env: &Env, path: &str) -> Reach {
    env.history
        .reach_of(&ctx(), &main_ref(path), &env.root_path)
        .unwrap()
}

/// The file `begins` names, to see whether a prune wrote it again.
fn begins_file(env: &Env) -> u64 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(env.s.path.join("state/history/begins"))
        .unwrap()
        .ino()
}

/// A new history keeps that it took nothing when it opens, so a write's
/// own prune has nothing to keep while nothing goes.
#[test]
fn history_that_took_nothing_holds_every_write() {
    let env = Env::new();
    let opened = begins_file(&env);
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    assert_eq!(env.history.prunes(), 1, "the write's own prune ran");
    assert_eq!(reach(&env), Reach::default());
    env.clock.advance(HOUR);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert_eq!(reach(&env), Reach::default(), "a prune that took nothing");
    assert_eq!(begins_file(&env), opened, "and wrote nothing");
    assert_eq!(reach_of(&env, "a.md"), Reach::default());
    assert!(reach(&env).holds(0));
}

/// The moment for all is the newest record age took: a past at it is
/// held, one a millisecond before it is not.
#[test]
fn age_moves_the_moment_to_the_newest_record_it_took() {
    let env = Env::with(|h| h.with_limits(u64::MAX, HOUR));
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE * 40);
    env.replace("a.md", "again\n", &rev(MINE));
    // An hour after the first record, and twenty minutes before the
    // second's turn.
    env.clock.advance(MINUTE * 30);
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 1, .. })
    ));
    let first = ms(start());
    assert_eq!(reach(&env).moment(), Some(first));
    assert!(reach(&env).holds(first));
    assert!(!reach(&env).holds(first - 1));
    assert_eq!(reach_of(&env, "a.md").moment(), Some(first));
}

#[test]
fn the_records_cap_moves_the_moment_to_the_newest_record_it_took() {
    let env = Env::with(|h| h.with_counts(1000, 2));
    env.s.file("root/a.md", "0\n");
    let mut base = Revision::of(b"0\n");
    for n in 1..=3 {
        env.clock.advance(MINUTE);
        base = env.replace("a.md", &format!("{n}\n"), &base);
    }
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 1, .. })
    ));
    assert_eq!(reach(&env).moment(), Some(ms(start() + MINUTE)));
}

/// A Ref whose older records `HistoryMaxVersions` took keeps the moment of
/// the newest of them; another Ref, and the source, keep theirs. Once the
/// moment for all passes it, it goes.
#[test]
fn a_versions_cut_keeps_a_moment_for_that_ref_alone() {
    let env = Env::with(|h| h.with_counts(2, 1000));
    env.s.file("root/busy.json", "0\n");
    env.s.file("root/quiet.md", "q0\n");
    let mut base = Revision::of(b"0\n");
    for n in 1..=4 {
        env.clock.advance(MINUTE);
        base = env.replace("busy.json", &format!("{n}\n"), &base);
    }
    env.replace("quiet.md", "q1\n", &Revision::of(b"q0\n"));
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 2, .. })
    ));
    let cut = ms(start() + MINUTE * 2);
    assert_eq!(reach_of(&env, "busy.json").moment(), Some(cut));
    assert!(reach_of(&env, "busy.json").holds(cut));
    assert!(!reach_of(&env, "busy.json").holds(cut - 1));
    assert_eq!(reach_of(&env, "quiet.md"), Reach::default());
    assert_eq!(reach(&env), Reach::default(), "the source keeps its own");
    let cuts = env.s.path.join("state/history/cuts");
    assert_eq!(std::fs::read_dir(&cuts).unwrap().count(), 1);

    env.clock
        .advance(Duration::from_secs(HISTORY_MAX_AGE_DAYS * 86_400) + HOUR);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    let all = ms(start() + MINUTE * 4);
    assert_eq!(reach(&env).moment(), Some(all), "age took the rest");
    assert_eq!(reach_of(&env, "busy.json").moment(), Some(all));
    assert_eq!(
        std::fs::read_dir(&cuts).unwrap().count(),
        0,
        "the moment for all stands for the cut"
    );
}

/// Before history kept its moment, a prune that ran may have taken
/// records: its time is the moment, and a prune now keeps it, never the
/// later time of its own run.
#[test]
fn a_prune_before_history_kept_its_moment_leaves_its_time() {
    let env = Env::seeded(|s| s.file("state/history/pruned", "12345"), |h| h);
    assert_eq!(reach(&env).moment(), Some(12345), "kept when it opened");
    std::fs::remove_file(env.s.path.join("state/history/begins")).unwrap();
    assert_eq!(reach(&env).moment(), Some(12345), "or read where it was");
    env.clock.advance(HOUR);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert_eq!(reach(&env).moment(), Some(12345), "and kept by a prune");
    // Opening again never writes over a kept moment.
    env.s
        .file("state/history/begins", r#"{"version":1,"moment":99999}"#);
    let again =
        History::open(&ctx(), &env.s.path.join("state/history"), env.clock.clone()).unwrap();
    assert_eq!(
        again
            .reach(&ctx(), &SourceId::main(), &env.root_path)
            .unwrap()
            .moment(),
        Some(99999)
    );
}

/// A moment that cannot be read is never taken as earlier than it was:
/// the last prune's time, or now.
#[test]
fn a_moment_that_cannot_be_read_holds_from_the_last_prune_or_now() {
    let env = Env::new();
    env.s.file("state/history/begins", "{ not json");
    assert_eq!(reach(&env).moment(), Some(ms(start())));
    env.s.file("state/history/pruned", "12345");
    assert_eq!(reach(&env).moment(), Some(12345));
}

/// A prune by a process that keeps no moment, an older core's, leaves
/// only its time: the moment for all holds from it, and a prune of this
/// core keeps it.
#[test]
fn an_older_core_s_prune_holds_the_moment_from_its_time() {
    let env = Env::new();
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert_eq!(reach(&env).moment(), None, "this core's prune took nothing");
    env.clock.advance(MINUTE);
    let older = ms(start()) + 60_000;
    env.s.file("state/history/pruned", &older.to_string());
    assert_eq!(reach(&env).moment(), Some(older));
    env.clock.advance(MINUTE);
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert_eq!(reach(&env).moment(), Some(older), "kept");
}

/// A folder of cuts that cannot be opened proves no Ref was left whole:
/// each Ref's reach holds from the last prune, or now.
#[test]
fn cuts_that_cannot_be_opened_hold_from_the_last_prune_or_now() {
    let env = Env::new();
    env.s.file("state/history/cuts", "");
    assert_eq!(reach_of(&env, "a.md").moment(), Some(ms(start())));
}

/// Records go only once the moment that stands for them is kept: when
/// it cannot be, they stay.
#[test]
fn records_stay_when_the_moment_for_them_cannot_be_kept() {
    let env = Env::with(|h| h.with_limits(u64::MAX, HOUR).with_counts(2, 1000));
    env.s.file("root/a.md", "hello\n");
    env.s.file("root/busy.json", "0\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE * 50);
    let mut base = Revision::of(b"0\n");
    for n in 1..=4 {
        env.clock.advance(MINUTE);
        base = env.replace("busy.json", &format!("{n}\n"), &base);
    }
    env.clock.advance(MINUTE * 10);
    // a.md's record is older than an hour now, and busy.json's are not. Neither moment can be
    // kept: where each would be written, something else stands.
    let begins = env.s.path.join("state/history/begins");
    let _ = std::fs::remove_file(&begins);
    env.s.file("state/history/begins/x", "");
    env.s.file("state/history/cuts", "");
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 0, .. })
    ));
    assert_eq!(env.list(Some("a.md")).len(), 1, "age took nothing");
    assert_eq!(env.list(Some("busy.json")).len(), 4, "the cut took nothing");
    // With the cut kept, the Ref's older records go; the moment for all
    // still cannot be kept, so what age would take stays.
    std::fs::remove_file(env.s.path.join("state/history/cuts")).unwrap();
    assert!(matches!(
        env.history.prune(&ctx()),
        Ok(Pruned::Done { records: 2, .. })
    ));
    assert_eq!(env.list(Some("a.md")).len(), 1);
    assert_eq!(env.list(Some("busy.json")).len(), 2);
    assert_eq!(
        env.history
            .cut(&ctx(), &env.root_path, &main_ref("busy.json")),
        Some(ms(start() + MINUTE * 52)),
        "the Ref's moment is kept"
    );
    assert_eq!(
        reach_of(&env, "busy.json").moment(),
        Some(ms(crate::clock::Clock::now(env.clock.as_ref()))),
        "a moment for all that cannot be read holds from the last prune"
    );
}

/// After `main` moves, the records made under the folder it was are out of
/// reach: the newest of them is its moment, and no other source's.
#[test]
fn a_moved_folder_moves_the_moment_for_its_source_alone() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    env.replace("a.md", "again\n", &rev(MINE));
    let moved = env.s.path.join("elsewhere");
    let now_at = |root: &Path| {
        env.history
            .reach(&ctx(), &SourceId::main(), root)
            .unwrap()
            .moment()
    };
    assert_eq!(now_at(&moved), Some(ms(start() + MINUTE)));
    assert_eq!(now_at(&env.root_path), None, "the folder it was made under");
    let notes = SourceId::parse("notes").unwrap();
    assert_eq!(
        env.history.reach(&ctx(), &notes, &moved).unwrap(),
        Reach::default(),
        "another source's"
    );
    // A record made later under the old folder is read from where the
    // last look stopped.
    env.clock.advance(MINUTE);
    env.replace("a.md", "third\n", &Revision::of(b"again\n"));
    assert_eq!(now_at(&moved), Some(ms(start() + MINUTE * 2)));
    assert_eq!(
        std::fs::read_dir(env.s.path.join("state/history/moves"))
            .unwrap()
            .count(),
        2,
        "one look kept for each source"
    );
}

/// A record is named for its change's time and published a moment later:
/// a look for moved records reads again a little before where it stopped,
/// so one published after a look is still found.
#[test]
fn a_look_for_moved_records_finds_one_published_after_it() {
    let env = Env::new();
    env.s.file("root/a.md", "hello\n");
    env.replace("a.md", "mine\n", &rev(HELLO));
    env.clock.advance(MINUTE);
    env.replace("a.md", "again\n", &rev(MINE));
    assert_eq!(reach(&env), Reach::default(), "all made under its folder");
    // Another process, under the folder `main` was, published this one
    // just now, named for a change half a minute before the last look's
    // newest record.
    let activity = env.s.path.join("state/history/activity");
    let first = env.s.names("state/history/activity").remove(0);
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(activity.join(&first)).unwrap()).unwrap();
    let late = ms(start()) + 30_000;
    record["root"] = serde_json::json!("/elsewhere");
    record["at"] = serde_json::json!(late);
    std::fs::write(
        activity.join(format!("{late:016}-{:016x}.json", 7)),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    assert_eq!(reach(&env).moment(), Some(late));
}

/// The name of a record of `run` on `main:<path>` at `ms`.
fn run_record(ms: u64, n: u64, path: &str, run: &str) -> String {
    format!(
        "{ms:016}-{n:016x}-{}~{}.json",
        ref_mark(&main_ref(path).to_string()),
        run_mark(run)
    )
}

/// Whether `run` lost a record on `main:<path>`, by what `env` holds.
fn lost(env: &Env, path: &str, run: &str) -> bool {
    env.history
        .losses(&ctx())
        .taken(&env.history, &ctx(), &env.root_path, &main_ref(path), run)
}

/// However many runs lost records, a run that lost none is whole: what is
/// kept of them is never cut short to "every run".
#[test]
fn a_run_that_lost_nothing_is_whole_however_many_runs_did() {
    let env = Env::new();
    let names: Vec<String> = (0..5000)
        .map(|n| run_record(1000 + n, n, "a.md", &format!("run-{n}")))
        .collect();
    let gone: BTreeSet<String> = names.iter().filter_map(|n| reach::Live::pair(n)).collect();
    let live = reach::Live::of(names.iter().map(String::as_str), true);
    assert!(
        env.history
            .keep_moment(&ctx(), Some(6000), &gone, &live)
            .is_some()
    );
    assert!(lost(&env, "a.md", "run-7"));
    assert!(lost(&env, "a.md", "run-4999"));
    assert!(!lost(&env, "a.md", "night-new"));
    // When what was kept cannot be read, each run with a record counts,
    // on every Ref: 5,000 runs, and still not one with no record.
    env.s.file("state/history/begins", "not json");
    let none = BTreeSet::new();
    assert!(
        env.history
            .keep_moment(&ctx(), Some(6000), &none, &live)
            .is_some()
    );
    assert!(lost(&env, "b.md", "run-7"));
    assert!(lost(&env, "b.md", "run-4999"));
    assert!(!lost(&env, "b.md", "night-new"));
}

/// A listing cut short at `ScanMaxEntries` may leave out a run's records:
/// nothing kept of a run is dropped then. A whole listing that names no
/// record of the run drops it.
#[test]
fn a_listing_cut_short_drops_nothing_kept_of_a_run() {
    let env = Env::new();
    let old = run_record(1000, 1, "a.md", "run-old");
    let gone: BTreeSet<String> = reach::Live::pair(&old).into_iter().collect();
    let listed = reach::Live::of([old.as_str()], true);
    assert!(
        env.history
            .keep_moment(&ctx(), Some(1000), &gone, &listed)
            .is_some()
    );
    assert!(lost(&env, "a.md", "run-old"));
    let none = BTreeSet::new();
    let cut_short = reach::Live::of([], false);
    assert!(
        env.history
            .keep_moment(&ctx(), Some(1000), &none, &cut_short)
            .is_some()
    );
    assert!(
        lost(&env, "a.md", "run-old"),
        "kept while the listing is cut short"
    );
    let whole = reach::Live::of([], true);
    assert!(
        env.history
            .keep_moment(&ctx(), Some(1000), &none, &whole)
            .is_some()
    );
    assert!(!lost(&env, "a.md", "run-old"), "no record of it is left");
}

/// A prune that cannot leave its time as one that kept its moments leaves
/// no time at all, so it is never read as an older core's.
#[test]
fn a_prune_that_cannot_leave_its_time_as_this_core_s_leaves_none() {
    let env = Env::new();
    env.s.file("state/history/pruned-kept/x", "");
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert!(env.s.text("state/history/pruned").is_none());
    assert_eq!(reach(&env).moment(), None);
}

/// A prune that could not keep its moments leaves its time as an older
/// core's would, never as one that kept them: until a prune keeps them,
/// any run may have lost records.
#[test]
fn a_prune_that_cannot_keep_its_moments_leaves_its_time_as_an_older_core_s() {
    let env = Env::new();
    let begins = env.s.path.join("state/history/begins");
    std::fs::remove_file(&begins).unwrap();
    env.s.file("state/history/begins/x", "");
    assert!(matches!(env.history.prune(&ctx()), Ok(Pruned::Done { .. })));
    assert!(env.s.text("state/history/pruned").is_some());
    assert!(env.s.text("state/history/pruned-kept").is_none());
    assert!(lost(&env, "a.md", "night-new"));
}

/// Past 16,384 pairs, history keeps their runs whole, on every Ref, and
/// still names no run without a record.
#[test]
fn past_its_bound_of_pairs_history_keeps_their_runs_whole() {
    let env = Env::new();
    let names: Vec<String> = (0..17_000)
        .map(|n| run_record(1000 + n, n, "a.md", &format!("run-{n}")))
        .collect();
    let gone: BTreeSet<String> = names.iter().filter_map(|n| reach::Live::pair(n)).collect();
    let live = reach::Live::of(names.iter().map(String::as_str), true);
    assert!(
        env.history
            .keep_moment(&ctx(), Some(20_000), &gone, &live)
            .is_some()
    );
    assert!(lost(&env, "a.md", "run-7"));
    assert!(lost(&env, "b.md", "run-7"), "the run counts on every Ref");
    assert!(!lost(&env, "b.md", "night-new"));
}

/// A moment's file is at most `HistoryMomentMaxBytes`: one that would be
/// larger is not written, so the records it would stand for stay.
#[test]
fn a_moment_past_its_bound_is_not_kept() {
    let env = Env::new();
    env.s.file("state/history/begins", "not json");
    let names: Vec<String> = (0..230_000)
        .map(|n| run_record(1000 + n, n, "a.md", &format!("run-{n}")))
        .collect();
    let live = reach::Live::of(names.iter().map(String::as_str), true);
    let none = BTreeSet::new();
    assert_eq!(
        env.history.keep_moment(&ctx(), Some(300_000), &none, &live),
        None
    );
    assert_eq!(
        env.s.text("state/history/begins").as_deref(),
        Some("not json")
    );
}
