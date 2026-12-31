//! Subscriptions, coalescing, generations, and recovery, on a watch whose
//! events and times the test gives (`Watch::by_hand`). The tests that use
//! the system's watcher wait for it, bounded, and ask only that what must
//! arrive arrives: how many invalidations a burst of real events makes is
//! the system's timing, and the hand-fed tests hold the coalescing.
//!
//! A slow machine may give the system's watcher longer than `PATIENCE`:
//! `ARTIDIR_WATCH_PATIENCE_SECS=60 cargo test -p artidir-core watch`.

use super::*;
use crate::limits::as_usize;
use crate::testing::{Scratch, ctx, main_ref, rel};
use std::sync::mpsc::Receiver;

const WINDOW: Duration = Duration::from_millis(50);
/// How long a test waits for the system's watcher, at least.
const PATIENCE: Duration = Duration::from_secs(10);

/// `PATIENCE`, or longer when `ARTIDIR_WATCH_PATIENCE_SECS` says so.
fn patience() -> Duration {
    std::env::var("ARTIDIR_WATCH_PATIENCE_SECS")
        .ok()
        .and_then(|secs| secs.trim().parse().ok())
        .map(Duration::from_secs)
        .map_or(PATIENCE, |asked| asked.max(PATIENCE))
}

fn watch(max_paths: usize) -> (Watch, Receiver<Invalidation>, Receiver<SourceId>) {
    let (watch, invalidations, _, sources) = heard(max_paths);
    (watch, invalidations, sources)
}

/// A watch with the system's watchers, and what it tells.
fn heard(
    max_paths: usize,
) -> (
    Watch,
    Receiver<Invalidation>,
    Receiver<Health>,
    Receiver<SourceId>,
) {
    let (delivered, invalidations) = mpsc::channel();
    let (told, health) = mpsc::channel();
    let (touched, sources) = mpsc::channel();
    let watch = Watch::with_limits(
        move |notice| {
            let _ = match notice {
                Notice::Invalidated(i) => delivered.send(i).map_err(|_| ()),
                Notice::Health(h, _) => told.send(h).map_err(|_| ()),
            };
        },
        move |s: &SourceId, touch: Touch<'_>| {
            if touch != Touch::Began {
                let _ = touched.send(s.clone());
            }
        },
        WINDOW,
        max_paths,
    );
    (watch, invalidations, health, sources)
}

/// A watch whose events the test feeds, untouched by the system's.
fn by_hand(max_paths: usize) -> Watch {
    Watch::by_hand(WINDOW, max_paths)
}

fn shell() -> Principal {
    Principal::shell()
}

fn refs(texts: &[&str]) -> Vec<Ref> {
    texts.iter().map(|t| main_ref(t)).collect()
}

fn changed(rels: &[&str]) -> Event {
    Event::Changed(rels.iter().map(|r| rel(r)).collect())
}

#[test]
fn a_watch_that_begins_is_told_before_any_change() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let (told, touches) = mpsc::channel();
    let watch = Watch::new(
        |_| {},
        move |source: &SourceId, touch: Touch<'_>| {
            let _ = told.send((source.clone(), touch == Touch::Began));
        },
    );
    let target = Target::Files(refs(&["data/a.json"]));
    watch
        .subscribe(&ctx(), &shell(), &Arc::new(s.root()), &target, &|_| true)
        .unwrap();
    // The system may tell of the file made just before, too.
    let began = std::iter::from_fn(|| touches.recv_timeout(Duration::from_secs(10)).ok())
        .find(|(_, began)| *began);
    assert_eq!(began, Some((SourceId::main(), true)));
}

#[test]
fn a_burst_in_one_window_is_one_invalidation_with_the_next_generation() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let target = Target::Files(refs(&["data/a.json", "data/b.json"]));
    let (id, generation) = watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    assert_eq!(generation, 0);
    let shared = &watch.shared;
    let t0 = Instant::now();
    shared.note(key(&root), &changed(&["data/a.json"]), t0);
    shared.note(
        key(&root),
        &changed(&["data/b.json", "data/other.json"]),
        t0 + Duration::from_millis(10),
    );
    assert!(shared.due(t0 + Duration::from_millis(49)).is_empty());
    assert_eq!(
        shared.next_due(t0 + Duration::from_millis(20)),
        Some(Duration::from_millis(30))
    );
    let first = shared.due(t0 + WINDOW);
    assert_eq!(
        first,
        [Invalidation {
            owner: shell(),
            subscription: id.clone(),
            generation: 1,
            refs: refs(&["data/a.json", "data/b.json"]),
            reason: Reason::External,
        }]
    );
    assert!(shared.due(t0 + WINDOW * 3).is_empty(), "nothing pending");
    let t1 = t0 + WINDOW * 4;
    shared.note(key(&root), &changed(&["data/a.json"]), t1);
    let second = shared.due(t1 + WINDOW);
    assert_eq!(
        (second[0].generation, &second[0].refs),
        (2, &refs(&["data/a.json"]))
    );
}

#[test]
fn a_folder_covers_its_entries_and_itself_but_nothing_deeper() {
    let s = Scratch::new();
    s.dir("root/apps/sub");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("apps")),
            &|_| true,
        )
        .unwrap();
    let shared = &watch.shared;
    let t0 = Instant::now();
    shared.note(
        key(&root),
        &changed(&["apps/sub/app.html", "notes/x.md"]),
        t0,
    );
    assert!(shared.due(t0 + WINDOW).is_empty(), "deeper, or elsewhere");
    shared.note(key(&root), &changed(&["apps/new", "apps"]), t0);
    assert_eq!(shared.due(t0 + WINDOW)[0].refs, refs(&["apps", "apps/new"]));
    let many: Vec<String> = (0..=REFS_MAX).map(|n| format!("apps/{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    shared.note(key(&root), &changed(&many), t0);
    assert_eq!(
        shared.due(t0 + WINDOW)[0].refs,
        refs(&["apps"]),
        "the folder alone"
    );
}

#[test]
fn lost_events_and_failures_invalidate_everything_covered_as_a_rescan() {
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let target = Target::Files(refs(&["data/a.json", "data/b.json"]));
    watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    let shared = &watch.shared;
    for event in [Event::Rescan, Event::Failed("gone".into())] {
        let t0 = Instant::now();
        shared.note(key(&root), &changed(&["data/a.json"]), t0);
        shared.note(key(&root), &event, t0);
        let out = shared.due(t0 + WINDOW);
        assert_eq!(out[0].reason, Reason::Rescan, "{event:?}");
        assert_eq!(out[0].refs, refs(&["data/a.json", "data/b.json"]));
    }
}

#[test]
fn targets_resolve_through_the_root_and_are_named_as_subscribed() {
    let s = Scratch::new();
    s.file("root/data/real.json", "{}");
    s.symlink("root/data/link.json", "real.json");
    s.symlink("root/data/out.json", "../../outside.json");
    s.file("outside.json", "{}");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let subscribe = |target: Target| {
        watch
            .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
            .map(|_| ())
    };
    assert_eq!(
        subscribe(Target::Files(refs(&["data/later.json"]))),
        Ok(()),
        "a file its folder will hold"
    );
    assert_eq!(
        subscribe(Target::Files(refs(&["nowhere/x.json"]))),
        Err(WatchError::Fs(FsError::NotFound))
    );
    assert_eq!(
        subscribe(Target::Files(refs(&["data"]))),
        Err(WatchError::Fs(FsError::IsFolder))
    );
    assert_eq!(
        subscribe(Target::Folder(main_ref("data/real.json"))),
        Err(WatchError::Fs(FsError::NotAFolder))
    );
    assert_eq!(
        subscribe(Target::Files(refs(&["data/out.json"]))),
        Err(WatchError::Fs(FsError::Forbidden)),
        "never outside the root"
    );
    subscribe(Target::Files(refs(&["data/link.json"]))).unwrap();
    let t0 = Instant::now();
    watch
        .shared
        .note(key(&root), &changed(&["data/real.json"]), t0);
    let out = watch.shared.due(t0 + WINDOW);
    assert_eq!(
        out[0].refs,
        refs(&["data/link.json"]),
        "named as subscribed"
    );
}

#[test]
fn watch_max_paths_counts_each_file_and_folder_and_frees_them_on_unsubscribe() {
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let watch = by_hand(3);
    let files = Target::Files(refs(&["data/a", "data/b"]));
    let (id, _) = watch
        .subscribe(&ctx(), &shell(), &root, &files, &|_| true)
        .unwrap();
    let folder = Target::Folder(main_ref("data"));
    watch
        .subscribe(&ctx(), &shell(), &root, &folder, &|_| true)
        .unwrap();
    assert_eq!(watch.paths(), 3);
    assert_eq!(
        watch.subscribe(&ctx(), &shell(), &root, &folder, &|_| true),
        Err(WatchError::Limit)
    );
    let guest = Principal::guest("g1");
    assert!(!watch.unsubscribe(&guest, &id), "another owner's");
    assert!(!watch.unsubscribe(&shell(), "w999"));
    assert!(!watch.unsubscribe(&shell(), "nonsense"));
    assert!(watch.unsubscribe(&shell(), &id));
    assert!(!watch.unsubscribe(&shell(), &id), "once");
    assert_eq!(watch.paths(), 1);
    watch
        .subscribe(&ctx(), &guest, &root, &files, &|_| true)
        .unwrap();
    watch.unsubscribe_all(&guest);
    assert_eq!(watch.paths(), 1);
}

#[test]
fn a_recheck_ends_only_what_its_owner_may_no_longer_watch() {
    let s = Scratch::new();
    s.dir("root/data");
    s.dir("root/notes");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let guest = Principal::guest("g1");
    let folder = |rel: &str| Target::Folder(main_ref(rel));
    let (data, _) = watch
        .subscribe(&ctx(), &guest, &root, &folder("data"), &|_| true)
        .unwrap();
    let (notes, _) = watch
        .subscribe(&ctx(), &guest, &root, &folder("notes"), &|_| true)
        .unwrap();
    let (shells, _) = watch
        .subscribe(&ctx(), &shell(), &root, &folder("notes"), &|_| true)
        .unwrap();
    watch.recheck(&guest, &|r: &Ref| r.rel().as_str().starts_with("data"));
    assert!(
        !watch.unsubscribe(&guest, &notes),
        "no longer covered: ended"
    );
    assert!(watch.unsubscribe(&guest, &data), "still covered: kept");
    assert!(
        watch.unsubscribe(&shell(), &shells),
        "another owner's: kept"
    );
    assert_eq!(watch.paths(), 0);
}

#[test]
fn a_retired_root_stops_once_no_subscription_uses_it() {
    let s = Scratch::new();
    s.dir("root/data");
    let (used, unused) = (Arc::new(s.root()), Arc::new(s.root()));
    let watch = by_hand(16);
    let target = Target::Files(refs(&["data/a.json"]));
    let (id, _) = watch
        .subscribe(&ctx(), &shell(), &used, &target, &|_| true)
        .unwrap();
    let (other, _) = watch
        .subscribe(&ctx(), &shell(), &unused, &target, &|_| true)
        .unwrap();
    assert!(watch.unsubscribe(&shell(), &other));
    assert_eq!(watch.roots(), 2, "a root in the table stays watched");
    watch
        .expect(&unused, &rel("data/a.json"), None, &shell())
        .settle();
    watch.retire(&unused);
    assert_eq!(watch.roots(), 1, "unused: stopped at once");
    assert_eq!(watch.writes(), 0, "its writes forgotten with it");
    watch.retire(&used);
    assert_eq!(watch.roots(), 1, "in use: kept");
    assert!(watch.unsubscribe(&shell(), &id));
    assert_eq!(watch.roots(), 0, "stopped with its last subscription");
}

#[test]
fn the_worker_is_joined_when_the_watch_is_dropped() {
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let (watch, _, _) = watch(16);
    let alive = watch.alive();
    assert!(
        !alive.load(Ordering::SeqCst),
        "no thread before a subscription"
    );
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("data")),
            &|_| true,
        )
        .unwrap();
    assert!(alive.load(Ordering::SeqCst));
    drop(watch);
    assert!(!alive.load(Ordering::SeqCst), "joined, not left running");
}

/// The invalidations that arrive within `patience()` of the first, until
/// the line is quiet for `quiet`.
fn arrivals(received: &Receiver<Invalidation>, quiet: Duration) -> Vec<Invalidation> {
    let mut out = Vec::new();
    let Ok(first) = received.recv_timeout(patience()) else {
        return out;
    };
    out.push(first);
    while let Ok(next) = received.recv_timeout(quiet) {
        out.push(next);
    }
    out
}

/// An external write reaches its subscriber; how many invalidations the
/// system's events make of it is their timing (coalescing is held by
/// `a_burst_in_one_window_is_one_invalidation_with_the_next_generation`).
#[test]
fn an_external_write_reaches_its_subscriber() {
    let s = Scratch::new();
    s.file("root/data/board.json", "{}");
    let root = Arc::new(s.root());
    let (watch, received, _) = watch(16);
    let target = Target::Files(refs(&["data/board.json"]));
    let (id, _) = watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    // FSEvents may report what happened just before its stream started.
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    s.file("root/data/board.json", "{ \"n\": 1 }");
    let out = arrivals(&received, Duration::from_millis(300));
    assert!(!out.is_empty(), "the write is seen");
    for invalidation in &out {
        assert_eq!(
            (
                &invalidation.subscription,
                &invalidation.refs,
                invalidation.reason
            ),
            (&id, &refs(&["data/board.json"]), Reason::External)
        );
    }
}

/// A program that fills a database keeps it open, and FSEvents tells a
/// write only when its file is closed.
#[test]
fn a_write_to_a_file_its_program_keeps_open_reaches_the_subscriber() {
    let s = Scratch::new();
    s.file("root/data/a.db", "one");
    s.file("root/data/a.db-wal", "");
    let root = Arc::new(s.root());
    let (watch, received, _) = watch(16);
    let target = Target::Held(refs(&["data/a.db", "data/a.db-wal"]));
    let _ = watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    let mut log = std::fs::File::options()
        .append(true)
        .open(s.path.join("root/data/a.db-wal"))
        .unwrap();
    for n in 1..=2 {
        std::io::Write::write_all(&mut log, b"a commit").unwrap();
        let out = received
            .recv_timeout(patience())
            .expect("the write is seen");
        assert_eq!(out.refs, refs(&["data/a.db-wal"]), "write {n}");
    }
    drop(log);
}

#[test]
fn an_atomic_replace_is_seen_through_the_folder() {
    let s = Scratch::new();
    s.file("root/data/board.json", "{}");
    let root = Arc::new(s.root());
    let (watch, received, _) = watch(16);
    let target = Target::Files(refs(&["data/board.json"]));
    watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    s.file("root/data/board.tmp", "{ \"n\": 2 }");
    std::fs::rename(
        s.path.join("root/data/board.tmp"),
        s.path.join("root/data/board.json"),
    )
    .unwrap();
    let out = arrivals(&received, Duration::from_millis(300));
    assert!(!out.is_empty(), "the replace is seen");
    assert!(
        out.iter().all(|i| i.refs == refs(&["data/board.json"])),
        "{out:?}"
    );
}

#[test]
fn a_folder_subscription_sees_an_app_another_process_creates() {
    let s = Scratch::new();
    s.dir("root/apps");
    let root = Arc::new(s.root());
    let (watch, received, _) = watch(16);
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("apps")),
            &|_| true,
        )
        .unwrap();
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    s.file("root/apps/new/app.html", "<p>");
    let out = arrivals(&received, Duration::from_millis(300));
    assert!(!out.is_empty());
    assert!(
        out.iter().any(|i| i.refs.contains(&main_ref("apps/new"))),
        "{out:?}"
    );
}

/// Every invalidation that arrives until one names `named`, that one
/// included, waiting at most `patience()`. The system's watcher tells the
/// changes under one root in the order they were made, so what changed
/// before `named` was written has been told by then.
fn until_named(received: &Receiver<Invalidation>, named: &Ref) -> Vec<Invalidation> {
    let deadline = Instant::now() + patience();
    let mut out = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(next) = received.recv_timeout(left) else {
            break;
        };
        let found = next.refs.contains(named);
        out.push(next);
        if found {
            return out;
        }
    }
    panic!("{named} was never told: {out:?}");
}

/// A new mode for a file made moments before is its metadata alone, and
/// reaches no one, though FSEvents tells it with the flags of the file's
/// making, data and all (`spec/events.md` §1). The files written before and
/// after it are told, in order, and nothing names it between them.
#[test]
fn a_new_mode_for_a_file_just_made_reaches_no_one() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let (watch, received, _) = watch(16);
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("data")),
            &|_| true,
        )
        .unwrap();
    // FSEvents may report what happened just before its stream started.
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    let made = main_ref("data/made.json");
    s.file("root/data/made.json", "{}");
    s.file("root/data/before.json", "{}");
    let told = until_named(&received, &main_ref("data/before.json"));
    assert!(told.iter().any(|i| i.refs.contains(&made)), "{told:?}");
    std::fs::set_permissions(
        s.path.join("root/data/made.json"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    s.file("root/data/after.json", "{}");
    let told = until_named(&received, &main_ref("data/after.json"));
    assert!(
        told.iter().all(|i| !i.refs.contains(&made)),
        "the new mode is told as a change: {told:?}"
    );
}

/// A subscription looks at its folders before it takes the watch's state:
/// while one listing is held as long as a large folder's on a slow volume,
/// another source's change still reaches its subscriber.
#[cfg(target_os = "macos")]
#[test]
fn a_folder_being_listed_holds_up_no_other_source() {
    use crate::fsroot::watcher::Hold;
    let one = Scratch::new();
    let two = Scratch::new();
    one.dir("root/listed-slowly");
    two.file("root/data/board.json", "{}");
    let first = Arc::new(one.root());
    let work = SourceId::parse("work").unwrap();
    let second = Arc::new(Root::open(&ctx(), work.clone(), &two.root_path()).unwrap());
    let (watch, received, _) = watch(16);
    let board = Ref::new(work, rel("data/board.json"));
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &second,
            &Target::Files(vec![board.clone()]),
            &|_| true,
        )
        .unwrap();
    // FSEvents may report what happened just before its stream started.
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    let (began, go) = Hold::next("listed-slowly");
    std::thread::scope(|scope| {
        let (watch, first) = (&watch, &first);
        let listing = scope.spawn(move || {
            watch.subscribe(
                &ctx(),
                &shell(),
                first,
                &Target::Folder(main_ref("listed-slowly")),
                &|_| true,
            )
        });
        assert_eq!(began.recv_timeout(patience()), Ok(()), "the listing began");
        two.file("root/data/board.json", "{ \"n\": 1 }");
        until_named(&received, &board);
        drop(go);
        assert!(listing.join().unwrap().is_ok());
    });
}

#[cfg(target_os = "macos")]
#[test]
fn the_source_stream_names_the_source_whose_files_change() {
    let s = Scratch::new();
    s.dir("root/notes");
    let root = Arc::new(s.root());
    let (watch, _, touched) = watch(16);
    watch.follow(&root).unwrap();
    while touched.recv_timeout(Duration::from_millis(300)).is_ok() {}
    s.file("root/notes/deep/new.md", "x");
    assert_eq!(touched.recv_timeout(patience()), Ok(SourceId::main()));
}

#[test]
fn reasons_merge_toward_the_strongest_and_keep_their_wire_names() {
    assert_eq!(Reason::Own.max(Reason::External), Reason::External);
    assert_eq!(Reason::External.max(Reason::Rescan), Reason::Rescan);
    assert_eq!(
        [Reason::Own, Reason::External, Reason::Rescan].map(Reason::as_str),
        ["self", "external", "rescan"]
    );
}

#[test]
fn the_core_s_own_write_is_self_for_others_and_nothing_for_its_writer() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    s.file("root/data/b.json", "{}");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let guest = Principal::guest("g1");
    let both = Target::Files(refs(&["data/a.json", "data/b.json"]));
    watch
        .subscribe(&ctx(), &shell(), &root, &both, &|_| true)
        .unwrap();
    watch
        .subscribe(&ctx(), &guest, &root, &both, &|_| true)
        .unwrap();
    let a = rel("data/a.json");
    let round = |event: Event| {
        let t0 = Instant::now();
        watch.shared.note(key(&root), &event, t0);
        let mut out: Vec<(Principal, Vec<Ref>, Reason)> = watch
            .shared
            .due(t0 + WINDOW)
            .into_iter()
            .map(|i| (i.owner, i.refs, i.reason))
            .collect();
        out.sort_by_key(|(owner, _, _)| owner.kind != crate::policy::PrincipalKind::Shell);
        out
    };

    s.file("root/data/a.json", "1");
    watch
        .expect(&root, &a, Some(Revision::of(b"1")), &shell())
        .settle();
    assert_eq!(
        round(changed(&["data/a.json"])),
        [(guest.clone(), refs(&["data/a.json"]), Reason::Own)],
        "the writer hears nothing; others hear self"
    );
    assert_eq!(
        round(changed(&["data/a.json"])),
        [(guest.clone(), refs(&["data/a.json"]), Reason::Own)],
        "a second event of the same write is still its echo"
    );

    s.file("root/data/b.json", "2");
    assert_eq!(
        round(changed(&["data/a.json", "data/b.json"])),
        [
            (shell(), refs(&["data/b.json"]), Reason::External),
            (
                guest.clone(),
                refs(&["data/a.json", "data/b.json"]),
                Reason::External
            )
        ],
        "an external change in the same window"
    );

    s.file("root/data/a.json", "3");
    assert_eq!(
        round(changed(&["data/a.json"])),
        [
            (shell(), refs(&["data/a.json"]), Reason::External),
            (guest.clone(), refs(&["data/a.json"]), Reason::External)
        ],
        "other bytes than the core wrote"
    );

    std::fs::remove_file(s.path.join("root/data/a.json")).unwrap();
    watch.expect(&root, &a, None, &guest).settle();
    assert_eq!(
        round(changed(&["data/a.json"])),
        [(shell(), refs(&["data/a.json"]), Reason::Own)],
        "a delete of the core's own"
    );
}

#[test]
fn writes_to_a_root_nothing_watches_are_not_kept() {
    let s = Scratch::new();
    s.file("root/a.md", "x");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    watch
        .expect(&root, &rel("a.md"), Some(Revision::of(b"x")), &shell())
        .settle();
    assert!(locked(&watch.shared.writes).paths.is_empty());
}

#[test]
fn a_real_self_write_reaches_others_as_self_and_never_its_writer() {
    let s = Scratch::new();
    s.file("root/data/board.json", "{}");
    let root = Arc::new(s.root());
    let (watch, received, _) = watch(16);
    let guest = Principal::guest("g1");
    let target = Target::Files(refs(&["data/board.json"]));
    watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    watch
        .subscribe(&ctx(), &guest, &root, &target, &|_| true)
        .unwrap();
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    let expecting = watch.expect(
        &root,
        &rel("data/board.json"),
        Some(Revision::of(b"{ \"n\": 1 }")),
        &guest,
    );
    s.file("root/data/.artidir-tmp-00000000000000aa", "{ \"n\": 1 }");
    std::fs::rename(
        s.path.join("root/data/.artidir-tmp-00000000000000aa"),
        s.path.join("root/data/board.json"),
    )
    .unwrap();
    expecting.settle();
    let out = arrivals(&received, Duration::from_millis(300));
    assert!(
        out.iter()
            .any(|i| i.owner == shell() && i.reason == Reason::Own),
        "the shell hears self: {out:?}"
    );
    assert!(
        !out.iter().any(|i| i.owner == guest),
        "the writer hears nothing: {out:?}"
    );
}

/// A watch fed by hand on which the shell and a guest both watch `files`.
fn watched_by_two(s: &Scratch, files: &[&str]) -> (Arc<Root>, Watch, Principal) {
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let guest = Principal::guest("g1");
    let target = Target::Files(refs(files));
    for owner in [shell(), guest.clone()] {
        watch
            .subscribe(&ctx(), &owner, &root, &target, &|_| true)
            .unwrap();
    }
    (root, watch, guest)
}

/// What a window that a change of `rels` opens at `t0` says as it closes:
/// each owner it tells, the shell first, and the reason.
fn closed(watch: &Watch, root: &Arc<Root>, rels: &[&str], t0: Instant) -> Vec<(Principal, Reason)> {
    watch.shared.note(key(root), &changed(rels), t0);
    closing(watch, t0 + WINDOW)
}

/// What the windows open say at `now`, as [`closed`] gives it.
fn closing(watch: &Watch, now: Instant) -> Vec<(Principal, Reason)> {
    let mut out: Vec<(Principal, Reason)> = watch
        .shared
        .due(now)
        .into_iter()
        .map(|i| (i.owner, i.reason))
        .collect();
    out.sort_by_key(|(owner, _)| owner.kind != crate::policy::PrincipalKind::Shell);
    out
}

/// What the windows still open say once they close.
fn still(watch: &Watch) -> Vec<(Principal, Reason)> {
    closing(watch, Instant::now() + WINDOW)
}

/// `spec/events.md` §3: a window that names a path the core is writing
/// waits for the write to end, before its change and after it, and a
/// window on another path does not; once the write succeeds, its change is
/// the core's own.
#[test]
fn a_window_on_a_path_being_written_waits_for_the_write_to_end() {
    let s = Scratch::new();
    s.file("root/data/a.json", "0");
    s.file("root/data/b.json", "0");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json"]);
    let other = Principal::guest("g2");
    watch
        .subscribe(
            &ctx(),
            &other,
            &root,
            &Target::Files(refs(&["data/b.json"])),
            &|_| true,
        )
        .unwrap();
    let a = rel("data/a.json");
    let t0 = Instant::now();
    let heard = |rel: &str| closed(&watch, &root, &[rel], t0);

    let expecting = watch.expect(&root, &a, Some(Revision::of(b"1")), &shell());
    assert_eq!(heard("data/a.json"), [], "before its change, it waits");
    s.file("root/data/a.json", "1");
    assert_eq!(heard("data/a.json"), [], "after its change, it still waits");
    assert_eq!(
        heard("data/b.json"),
        [(other, Reason::External)],
        "a window on another path does not"
    );
    assert_eq!(
        watch.shared.next_due(t0 + WINDOW),
        Some(HOLD_MAX),
        "a window that waits is due when it may wait no longer"
    );
    expecting.settle();
    assert_eq!(
        still(&watch),
        [(guest, Reason::Own)],
        "settled: self for others, nothing for its writer"
    );
}

/// A window waits for writes under way at most `HOLD_MAX` past its close,
/// however many follow one another; a path still being written then is
/// someone else's. A success is the core's own for `WRITE_TTL`.
#[test]
fn a_window_waits_a_bounded_time_and_a_success_ages() {
    let s = Scratch::new();
    s.file("root/data/a.json", "1");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json"]);
    let a = rel("data/a.json");
    let theirs = [
        (shell(), Reason::External),
        (guest.clone(), Reason::External),
    ];
    watch
        .expect(&root, &a, Some(Revision::of(b"1")), &shell())
        .settle();
    let later = Instant::now() + WRITE_TTL;
    assert_eq!(
        closed(&watch, &root, &["data/a.json"], later),
        theirs,
        "a success past its time"
    );

    let t0 = Instant::now();
    let first = watch.expect(&root, &a, Some(Revision::of(b"2")), &shell());
    s.file("root/data/a.json", "2");
    assert_eq!(closed(&watch, &root, &["data/a.json"], t0), [], "waits");
    first.settle();
    let second = watch.expect(&root, &a, Some(Revision::of(b"3")), &shell());
    s.file("root/data/a.json", "3");
    assert_eq!(
        closing(&watch, t0 + WINDOW + HOLD_MAX / 2),
        [],
        "waits for the next write"
    );
    assert_eq!(
        closing(&watch, t0 + WINDOW + HOLD_MAX),
        theirs,
        "no longer: a path still being written is someone else's"
    );
    second.settle();
}

/// A write withdrawn — stopped, or failed before or after its change —
/// leaves the last success as it was and hides nothing.
#[test]
fn a_withdrawn_write_leaves_the_last_success_and_hides_nothing() {
    let s = Scratch::new();
    s.file("root/data/a.json", "1");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json"]);
    let a = rel("data/a.json");
    let heard = || closed(&watch, &root, &["data/a.json"], Instant::now());
    let theirs = [
        (shell(), Reason::External),
        (guest.clone(), Reason::External),
    ];

    watch
        .expect(&root, &a, Some(Revision::of(b"1")), &guest)
        .settle();
    let expecting = watch.expect(&root, &a, Some(Revision::of(b"2")), &shell());
    assert_eq!(heard(), [], "waits for the shell's write");
    drop(expecting);
    assert_eq!(
        still(&watch),
        [(shell(), Reason::Own)],
        "withdrawn before its change: the guest's success stays"
    );
    s.file("root/data/a.json", "2");
    assert_eq!(heard(), theirs, "what the withdrawn write would have left");

    let expecting = watch.expect(&root, &a, Some(Revision::of(b"3")), &shell());
    s.file("root/data/a.json", "3");
    assert_eq!(heard(), [], "waits");
    drop(expecting);
    assert_eq!(
        still(&watch),
        theirs,
        "withdrawn after its change, as when its flush fails"
    );
    drop(watch.expect(&root, &a, None, &shell()));
    std::fs::remove_file(s.path.join("root/data/a.json")).unwrap();
    assert_eq!(heard(), theirs, "a delete after a delete withdrawn");
    assert_eq!(watch.writes(), 0, "nothing kept");
}

/// Someone else puts back the bytes of the core's last success while the
/// core's next write is under way, after its change: once that write
/// succeeds, the path holds other bytes than it left, and everyone hears
/// it, its writer too.
#[test]
fn bytes_put_back_while_the_core_writes_are_someone_else_s() {
    use crate::store::{Guards, NoHistory};
    let s = Scratch::new();
    s.file("root/data/a.json", "0");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json"]);
    let a = rel("data/a.json");
    let writer = shell();
    let echo = watch.echo(&root, &writer);
    let guards = Guards {
        allow: &|_| true,
        check: &store::unchecked,
        keeper: &NoHistory,
        echo: &echo,
    };
    store::replace_checked(&ctx(), &root, &a, b"1", &Revision::of(b"0"), guards).unwrap();
    assert_eq!(
        closed(&watch, &root, &["data/a.json"], Instant::now()),
        [(guest.clone(), Reason::Own)],
        "the first write"
    );
    let seer = watch.seer();
    let path = s.path.join("root/data/a.json");
    let during = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let into = std::rc::Rc::clone(&during);
    store::at_each_change(
        move |target| {
            std::fs::write(&path, "1").unwrap();
            into.borrow_mut().extend(seer.see(target));
            Ok(())
        },
        || {
            store::replace_checked(&ctx(), &root, &a, b"2", &Revision::of(b"1"), guards).unwrap();
        },
    );
    assert_eq!(during.take(), [], "the window waits for the write");
    assert_eq!(
        still(&watch),
        [(shell(), Reason::External), (guest, Reason::External)]
    );
}

/// Someone else unlinks a file while the core's delete of it is under
/// way, and that delete then stops or finds nothing: the unlink is theirs.
#[test]
fn an_unlink_beside_a_delete_that_stops_is_someone_else_s() {
    let s = Scratch::new();
    s.file("root/data/a.json", "1");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json"]);
    let a = rel("data/a.json");
    let expecting = watch.expect(&root, &a, None, &shell());
    std::fs::remove_file(s.path.join("root/data/a.json")).unwrap();
    assert_eq!(
        closed(&watch, &root, &["data/a.json"], Instant::now()),
        [],
        "waits for the delete"
    );
    drop(expecting);
    assert_eq!(
        still(&watch),
        [(shell(), Reason::External), (guest, Reason::External)]
    );
}

/// A write begun while no subscription watched its root makes a window of
/// one that starts while it is under way wait for it; once it succeeds it
/// is kept only while a subscription watches its root.
#[test]
fn a_write_begun_before_its_root_was_watched_is_the_core_s_own() {
    let s = Scratch::new();
    s.file("root/data/a.json", "0");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let a = rel("data/a.json");
    let expecting = watch.expect(&root, &a, Some(Revision::of(b"1")), &shell());
    let guest = Principal::guest("g1");
    let target = Target::Files(refs(&["data/a.json"]));
    watch
        .subscribe(&ctx(), &guest, &root, &target, &|_| true)
        .unwrap();
    s.file("root/data/a.json", "1");
    assert_eq!(
        closed(&watch, &root, &["data/a.json"], Instant::now()),
        [],
        "waits"
    );
    expecting.settle();
    assert_eq!(still(&watch), [(guest, Reason::Own)], "settled");
    let elsewhere = Arc::new(s.root());
    let under_way = watch.expect(&elsewhere, &a, None, &shell());
    assert_eq!(watch.under_way(), 1, "under way, though nothing watches it");
    under_way.settle();
    assert_eq!(
        (watch.under_way(), watch.writes()),
        (0, 1),
        "a success where nothing watches is not kept"
    );
}

/// The worker looks again at a window that waits for a write the moment
/// the write ends, withdrawn or settled, not when the wait runs out: here
/// the wait is an hour.
#[test]
fn a_window_waiting_for_a_write_is_sent_when_the_write_ends() {
    let s = Scratch::new();
    s.file("root/data/a.json", "1");
    let root = Arc::new(s.root());
    let (delivered, received) = mpsc::channel();
    let watch = Watch::fed(
        move |notice| {
            if let Notice::Invalidated(i) = notice {
                let _ = delivered.send((i.owner, i.reason));
            }
        },
        WINDOW,
        Duration::from_secs(3600),
    );
    let guest = Principal::guest("g1");
    let target = Target::Files(refs(&["data/a.json"]));
    for owner in [shell(), guest.clone()] {
        watch
            .subscribe(&ctx(), &owner, &root, &target, &|_| true)
            .unwrap();
    }
    let a = rel("data/a.json");
    let ends: [(bool, Vec<(Principal, Reason)>); 2] = [
        (
            false,
            vec![
                (shell(), Reason::External),
                (guest.clone(), Reason::External),
            ],
        ),
        (true, vec![(guest.clone(), Reason::Own)]),
    ];
    let holds = watch.on_hold();
    for (settles, expected) in ends {
        let expecting = watch.expect(&root, &a, Some(Revision::of(b"1")), &shell());
        watch.inject(&root, changed(&["data/a.json"]));
        holds
            .recv_timeout(patience())
            .expect("the window waited for the write");
        if settles {
            expecting.settle();
        } else {
            drop(expecting);
        }
        let mut heard: Vec<(Principal, Reason)> = expected
            .iter()
            .map(|_| {
                received
                    .recv_timeout(patience())
                    .expect("sent when the write ended")
            })
            .collect();
        heard.sort_by_key(|(owner, _)| owner.kind != crate::policy::PrincipalKind::Shell);
        assert_eq!(heard, expected, "settled: {settles}");
        while holds.try_recv().is_ok() {}
    }
}

/// A write through the store whose folder's flush fails after its change
/// is withdrawn there: what it left is someone else's, to everyone.
#[test]
fn a_write_whose_flush_fails_after_its_change_is_someone_else_s() {
    use crate::store::{Guards, NoHistory};
    let s = Scratch::new();
    s.file("root/data/a.json", "0");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json"]);
    let a = rel("data/a.json");
    let writer = shell();
    let echo = watch.echo(&root, &writer);
    let guards = Guards {
        allow: &|_| true,
        check: &store::unchecked,
        keeper: &NoHistory,
        echo: &echo,
    };
    store::replace_checked(&ctx(), &root, &a, b"1", &Revision::of(b"0"), guards).unwrap();
    assert_eq!(
        closed(&watch, &root, &["data/a.json"], Instant::now()),
        [(guest.clone(), Reason::Own)],
        "the first write"
    );
    let seer = watch.seer();
    let during = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let into = std::rc::Rc::clone(&during);
    let failed = store::at_each_change(
        move |target| {
            into.borrow_mut().extend(seer.see(target));
            Err(FsError::Io(std::io::ErrorKind::Other))
        },
        || store::replace_checked(&ctx(), &root, &a, b"2", &Revision::of(b"1"), guards),
    );
    assert_eq!(
        failed.map(drop),
        Err(StoreError::Fs(FsError::Io(std::io::ErrorKind::Other)))
    );
    assert_eq!(during.take(), [], "the window waits for the write");
    assert_eq!(watch.under_way(), 0, "withdrawn");
    assert_eq!(
        still(&watch),
        [(shell(), Reason::External), (guest, Reason::External)]
    );
}

/// A write takes the lock of the records alone: it is made while another
/// thread holds the watch's state, as a watcher that starts or recovers
/// does.
#[test]
fn a_write_never_waits_for_the_watch_s_state() {
    let s = Scratch::new();
    s.file("root/data/a.json", "1");
    let (root, watch, _) = watched_by_two(&s, &["data/a.json"]);
    let a = rel("data/a.json");
    let (done, finished) = mpsc::channel();
    std::thread::scope(|scope| {
        let state = locked(&watch.shared.state);
        let (watch, root, a) = (&watch, &root, &a);
        scope.spawn(move || {
            watch
                .expect(root, a, Some(Revision::of(b"1")), &shell())
                .settle();
            drop(watch.expect(root, a, None, &shell()));
            let _ = done.send(());
        });
        let waited = finished.recv_timeout(patience());
        drop(state);
        assert_eq!(waited, Ok(()), "a write waited for the state");
    });
    assert_eq!(
        watch.writes(),
        1,
        "the success is kept: the root is watched"
    );
}

/// The records stay bounded: past `WRITES_MAX` paths the oldest successes
/// go, down to three quarters of it, and a write under way never does.
#[test]
fn the_records_stay_bounded_and_keep_every_write_under_way() {
    let s = Scratch::new();
    s.dir("root/data");
    let (root, watch, _) = watched_by_two(&s, &["data/a.json"]);
    let under_way = watch.expect(&root, &rel("data/first.json"), None, &shell());
    for i in 0..=WRITES_MAX {
        watch
            .expect(
                &root,
                &rel(&format!("data/{i}.json")),
                Some(Revision::of(b"x")),
                &shell(),
            )
            .settle();
    }
    let kept = watch.writes();
    assert!(
        (WRITES_MAX * 3 / 4..=WRITES_MAX).contains(&kept),
        "{kept} paths kept"
    );
    assert_eq!(watch.under_way(), 1, "the write under way is kept");
    let newest = (key(&root), rel(&format!("data/{WRITES_MAX}.json")));
    assert!(
        locked(&watch.shared.writes).paths.contains_key(&newest),
        "the newest success is kept"
    );
    drop(under_way);
}

/// A write through the store that fails or stops leaves no record behind
/// it, wherever it fails or stops: a create that meets a file, and each
/// step a replace, a create, and a delete can be stopped at. Someone
/// else's change afterwards is theirs; each write that is answered is the
/// core's own.
#[test]
fn a_write_that_fails_or_stops_leaves_no_record() {
    use crate::ctx::Stop;
    use crate::store::{Folders, Guards, NoHistory};
    let s = Scratch::new();
    s.file("root/data/a.json", "1");
    let (root, watch, guest) = watched_by_two(&s, &["data/a.json", "data/b.json"]);
    let a = rel("data/a.json");
    let b = rel("data/b.json");
    let writer = shell();
    let echo = watch.echo(&root, &writer);
    let guards = Guards {
        allow: &|_| true,
        check: &store::unchecked,
        keeper: &NoHistory,
        echo: &echo,
    };
    let heard = |rel: &str| closed(&watch, &root, &[rel], Instant::now());
    let theirs = [
        (shell(), Reason::External),
        (guest.clone(), Reason::External),
    ];

    let met = store::create_checked(&ctx(), &root, &a, b"2", Folders::NONE, guards);
    assert_eq!(met, Err(StoreError::Fs(FsError::Exists)));
    assert_eq!(watch.under_way(), 0, "a create that met a file");
    s.file("root/data/a.json", "2");
    assert_eq!(
        heard("data/a.json"),
        theirs,
        "what that create would have left"
    );

    type Write<'w> = Box<dyn Fn(&Ctx) -> Result<(), StoreError> + 'w>;
    let writes: [(&str, &str, Write<'_>); 3] = [
        (
            "a replace",
            "data/a.json",
            Box::new(|ctx| {
                store::replace_checked(ctx, &root, &a, b"3", &Revision::of(b"2"), guards).map(drop)
            }),
        ),
        (
            "a create",
            "data/b.json",
            Box::new(|ctx| {
                store::create_checked(ctx, &root, &b, b"4", Folders::NONE, guards).map(drop)
            }),
        ),
        (
            "a delete",
            "data/b.json",
            Box::new(|ctx| {
                store::delete_checked(ctx, &root, &b, &Revision::of(b"4"), guards).map(drop)
            }),
        ),
    ];
    for (what, path, write) in &writes {
        let mut passed = 0;
        loop {
            let stopping = Ctx::stopping_after(passed);
            match write(&stopping) {
                Ok(()) => break,
                Err(error) => assert_eq!(
                    error,
                    StoreError::Fs(FsError::Stopped(Stop::Cancelled)),
                    "{what} after {passed} checks"
                ),
            }
            assert_eq!(watch.under_way(), 0, "{what} stopped after {passed} checks");
            passed += 1;
            assert!(passed < 1_000, "{what} never finished");
        }
        assert!(passed > 0, "{what}: a stop fell before it finished");
        assert_eq!(watch.under_way(), 0, "{what} answered");
        assert_eq!(
            heard(path),
            [(guest.clone(), Reason::Own)],
            "{what} answered"
        );
    }
}

#[test]
fn a_failed_watcher_starts_again_and_its_subscribers_rescan() {
    let s = Scratch::new();
    s.file("root/data/board.json", "{}");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let target = Target::Files(refs(&["data/board.json", "data/new.json"]));
    let (id, _) = watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    assert_eq!(watch.starts(), 1);
    let t0 = Instant::now();
    assert_eq!(watch.shared.recover(key(&root), t0), None, "still running");
    assert_eq!(watch.starts(), 2, "started once more");
    assert_eq!(
        watch.shared.due(t0 + WINDOW),
        [Invalidation {
            owner: shell(),
            subscription: id,
            generation: 1,
            refs: refs(&["data/board.json", "data/new.json"]),
            reason: Reason::Rescan,
        }]
    );
}

/// The system's watcher started again after a failure reports changes.
#[test]
fn a_restarted_watcher_reports_changes() {
    let s = Scratch::new();
    s.file("root/data/board.json", "{}");
    let root = Arc::new(s.root());
    let (watch, received, _, _) = heard(16);
    let target = Target::Files(refs(&["data/board.json"]));
    let (id, _) = watch
        .subscribe(&ctx(), &shell(), &root, &target, &|_| true)
        .unwrap();
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    watch.inject(&root, Event::Failed("lost".into()));
    let out = arrivals(&received, Duration::from_millis(300));
    assert!(
        out.iter()
            .any(|i| i.subscription == id && i.reason == Reason::Rescan),
        "{out:?}"
    );
    assert_eq!(watch.starts(), 2, "started once more");
    s.file("root/data/board.json", "{ \"n\": 1 }");
    let out = arrivals(&received, Duration::from_millis(300));
    assert!(
        out.iter().any(|i| i.reason == Reason::External),
        "the new watcher reports: {out:?}"
    );
}

/// A restart that is slow to start the watcher — fseventsd is busy — still
/// leaves watching the folders again its whole time: a folder that is
/// there is not lost for want of time.
#[test]
fn a_slow_restart_leaves_the_folders_their_whole_time() {
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let (watch, _, _, _) = heard(16);
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("data")),
            &|_| true,
        )
        .unwrap();
    // The failure was heard well before the watcher started again.
    let heard = Instant::now().checked_sub(DIGEST_TIMEOUT * 2).unwrap();
    assert_eq!(
        watch.shared.recover(key(&root), heard),
        None,
        "still running"
    );
}

#[test]
fn after_its_restarts_a_source_stays_unwatched_until_a_subscription_asks_again() {
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let folder = Target::Folder(main_ref("data"));
    let (first, _) = watch
        .subscribe(&ctx(), &shell(), &root, &folder, &|_| true)
        .unwrap();
    let attempts = as_usize::WATCH_RECOVERY_ATTEMPTS;
    watch.fail_next_starts(attempts);
    let t0 = Instant::now();
    assert_eq!(
        watch.shared.recover(key(&root), t0),
        Some(Notice::Health(
            Health {
                state: HealthState::Failed,
                detail: Some("not watching main".into())
            },
            vec![shell()]
        ))
    );
    assert_eq!(
        watch
            .shared
            .due(t0 + WINDOW)
            .iter()
            .map(|i| i.reason)
            .collect::<Vec<_>>(),
        [Reason::Rescan]
    );
    assert_eq!(watch.starts(), 1 + attempts, "bounded");
    assert_eq!(watch.shared.recover(key(&root), t0), None);
    assert_eq!(watch.starts(), 1 + attempts, "no retry of its own");

    let file = Target::Files(refs(&["data/a.json"]));
    watch
        .subscribe(&ctx(), &shell(), &root, &file, &|_| true)
        .unwrap();
    assert_eq!(
        watch.starts(),
        2 + attempts,
        "a new subscription asks again"
    );
    assert_eq!(locked(&watch.shared.state).health, HealthState::Running);
    let out = watch.shared.due(Instant::now() + WINDOW);
    assert!(
        out.iter()
            .any(|i| i.subscription == first && i.reason == Reason::Rescan),
        "what it watches may have changed meanwhile: {out:?}"
    );
}

/// A source whose restarts ran out is watched again by the system's
/// watcher once a new subscription asks.
#[test]
fn a_source_asked_again_after_its_restarts_is_watched_again() {
    let s = Scratch::new();
    s.dir("root/data");
    let root = Arc::new(s.root());
    let (watch, received, health, _) = heard(16);
    let folder = Target::Folder(main_ref("data"));
    let (first, _) = watch
        .subscribe(&ctx(), &shell(), &root, &folder, &|_| true)
        .unwrap();
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    watch.fail_next_starts(as_usize::WATCH_RECOVERY_ATTEMPTS);
    watch.inject(&root, Event::Failed("lost".into()));
    assert_eq!(
        health.recv_timeout(patience()).map(|h| h.state),
        Ok(HealthState::Failed)
    );
    let file = Target::Files(refs(&["data/a.json"]));
    watch
        .subscribe(&ctx(), &shell(), &root, &file, &|_| true)
        .unwrap();
    assert_eq!(
        health.recv_timeout(patience()).map(|h| h.state),
        Ok(HealthState::Running)
    );
    s.file("root/data/new.md", "x");
    let start = Instant::now();
    let mut seen = Vec::new();
    while start.elapsed() < patience() {
        let out = arrivals(&received, Duration::from_millis(300));
        let found = out
            .iter()
            .any(|i| i.subscription == first && i.refs.contains(&main_ref("data/new.md")));
        seen.extend(out);
        if found {
            return;
        }
    }
    panic!("watched again: {seen:?}");
}

#[test]
fn a_subscription_whose_folder_is_gone_after_a_restart_is_degraded() {
    let s = Scratch::new();
    s.dir("root/data");
    s.dir("root/notes");
    let root = Arc::new(s.root());
    let watch = by_hand(16);
    let (gone, _) = watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("data")),
            &|_| true,
        )
        .unwrap();
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &root,
            &Target::Folder(main_ref("notes")),
            &|_| true,
        )
        .unwrap();
    std::fs::remove_dir_all(s.path.join("root/data")).unwrap();
    assert_eq!(
        watch.shared.recover(key(&root), Instant::now()),
        Some(Notice::Health(
            Health {
                state: HealthState::Degraded,
                detail: Some("1 subscriptions lost a folder".into())
            },
            vec![shell()]
        ))
    );
    assert!(watch.unsubscribe(&shell(), &gone));
    assert_eq!(locked(&watch.shared.state).health, HealthState::Running);
}

#[test]
fn one_unwatched_source_of_two_is_degraded_and_both_are_failed() {
    let one = Scratch::new();
    let two = Scratch::new();
    one.dir("root/a");
    two.dir("root/b");
    let first = Arc::new(one.root());
    let second =
        Arc::new(Root::open(&ctx(), SourceId::parse("work").unwrap(), &two.root_path()).unwrap());
    let watch = by_hand(16);
    watch
        .subscribe(
            &ctx(),
            &shell(),
            &first,
            &Target::Folder(main_ref("a")),
            &|_| true,
        )
        .unwrap();
    let b = Ref::new(SourceId::parse("work").unwrap(), rel("b"));
    watch
        .subscribe(&ctx(), &shell(), &second, &Target::Folder(b), &|_| true)
        .unwrap();
    let attempts = as_usize::WATCH_RECOVERY_ATTEMPTS;
    watch.fail_next_starts(attempts);
    let now = Instant::now();
    assert_eq!(
        watch.shared.recover(key(&first), now),
        Some(Notice::Health(
            Health {
                state: HealthState::Degraded,
                detail: Some("not watching main".into())
            },
            vec![shell()]
        ))
    );
    assert_eq!(watch.shared.recover(key(&first), now), None, "once");
    watch.fail_next_starts(attempts);
    assert_eq!(
        watch.shared.recover(key(&second), now),
        Some(Notice::Health(
            Health {
                state: HealthState::Failed,
                detail: Some("not watching main, work".into())
            },
            vec![shell()]
        ))
    );
    let out = watch.shared.due(now + WINDOW);
    assert!(out.iter().all(|i| i.reason == Reason::Rescan) && out.len() == 2);
    assert_eq!(
        [
            HealthState::Running,
            HealthState::Degraded,
            HealthState::Failed
        ]
        .map(HealthState::as_str),
        ["running", "degraded", "failed"]
    );
}
