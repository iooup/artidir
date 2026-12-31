//! What the macOS watcher makes of the events FSEvents tells, fed by hand
//! for files whose state each test sets. FSEvents tells a path with every
//! flag it gathered since the path's history began, so one later change of
//! metadata alone comes as `Created|Modified|XattrMod|IsFile`, which
//! `notify` splits into the three events `carried` makes.

use super::*;
use crate::testing::{Scratch, ctx, permissions_refuse, rel};
use notify::EventKind;
use notify::event::{
    CreateKind, DataChange, Flag, MetadataKind, ModifyKind, RemoveKind, RenameMode,
};
use std::fs::{self, FileTimes, Permissions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

/// A root at `s`'s `root/` and what its watched folders held.
struct Watched {
    s: Scratch,
    root: Root,
    base: Vec<u8>,
    seen: Seen,
}

impl Watched {
    fn new(s: Scratch) -> Watched {
        Watched::with_room(s, ROOT_ENTRIES_MAX)
    }

    /// One whose root remembers at most `room` entries.
    fn with_room(s: Scratch, room: usize) -> Watched {
        let root = s.root();
        let base = root.real_path().unwrap();
        let seen = Seen::with_room(root.try_clone().unwrap(), room);
        Watched {
            s,
            root,
            base,
            seen,
        }
    }

    /// One more watch of the folder at `at`, as a subscription makes it:
    /// listed first, then watched (`RootWatcher::watch_folder`).
    fn watch(&self, at: &str, now: SystemTime) {
        let listed = self.list(at, now);
        self.watch_listed(at, listed, now);
    }

    /// The folder at `at` as it is listed before its watch.
    fn list(&self, at: &str, now: SystemTime) -> Option<Listed> {
        Listed::folders(&ctx(), &self.root, &[rel(at)], now).pop()
    }

    /// One more watch of the folder at `at`, taking `listed`: none, as a
    /// watcher started again watches it.
    fn watch_listed(&self, at: &str, listed: Option<Listed>, now: SystemTime) {
        let open = self.root.open_dir(&ctx(), &rel(at)).unwrap();
        self.seen.watch(&rel(at), &open, listed, now);
    }

    fn path(&self, at: &str) -> PathBuf {
        self.s.root_path().join(at)
    }

    /// What the watcher reports of an event of `kind` naming `at`.
    fn feed(&self, kind: EventKind, at: &str, now: SystemTime) -> Option<Event> {
        let mut path = self.base.clone();
        path.push(b'/');
        path.extend_from_slice(at.as_bytes());
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&path));
        let event = notify::Event::new(kind).add_path(path);
        self.seen.report(&self.base, Ok(event), now)
    }

    /// What the watcher reports of the events of a flag set carried from
    /// the file's making, naming `at`, in the order `notify` sends them.
    fn carried(&self, at: &str, now: SystemTime) -> Vec<Option<Event>> {
        carried()
            .into_iter()
            .map(|kind| self.feed(kind, at, now))
            .collect()
    }

    /// The rels those events report.
    fn told(&self, at: &str, now: SystemTime) -> Vec<Rel> {
        let mut told = Vec::new();
        for event in self.carried(at, now) {
            match event {
                Some(Event::Changed(rels)) => told.extend(rels),
                Some(Event::Same(_)) | None => {}
                other => panic!("{other:?}"),
            }
        }
        told.dedup();
        told
    }
}

/// The events `notify` makes of `Created|Modified|XattrMod|IsFile`.
fn carried() -> Vec<EventKind> {
    vec![
        EventKind::Create(CreateKind::File),
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::Extended)),
        EventKind::Modify(ModifyKind::Data(DataChange::Content)),
    ]
}

fn changed(names: &[&str]) -> Vec<Rel> {
    names.iter().map(|n| rel(n)).collect()
}

fn set_times(path: &PathBuf, times: FileTimes) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_times(times)
        .unwrap();
}

#[test]
fn metadata_alone_is_not_told_whatever_flags_it_carries() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    // The flags of the file's making, told after its folder was seen: the
    // source still hears of the change, and no subscriber.
    assert_eq!(
        w.carried("data/a.json", now),
        vec![
            Some(Event::Same(changed(&["data/a.json"]))),
            None,
            Some(Event::Same(changed(&["data/a.json"])))
        ]
    );
    fs::set_permissions(w.path("data/a.json"), Permissions::from_mode(0o600)).unwrap();
    set_times(
        &w.path("data/a.json"),
        FileTimes::new().set_accessed(now + Duration::from_secs(60)),
    );
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

#[test]
fn new_bytes_or_a_new_date_are_told_once() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    w.s.file("root/data/a.json", "{ \"n\": 1 }");
    assert_eq!(w.told("data/a.json", now), changed(&["data/a.json"]));
    assert_eq!(w.told("data/a.json", now), changed(&[]), "told once");
    // Same size, another date: a listing shows the date.
    let date = fs::metadata(w.path("data/a.json"))
        .unwrap()
        .modified()
        .unwrap();
    set_times(
        &w.path("data/a.json"),
        FileTimes::new().set_modified(date + Duration::from_millis(1500)),
    );
    assert_eq!(w.told("data/a.json", now), changed(&["data/a.json"]));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

#[test]
fn a_file_made_replaced_or_removed_after_its_folder_was_seen_is_told_once() {
    let s = Scratch::new();
    s.dir("root/data");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    w.s.file("root/data/a.json", "{}");
    assert_eq!(w.told("data/a.json", now), changed(&["data/a.json"]));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
    // The same bytes by rename: another file.
    w.s.file("root/data/a.tmp", "{}");
    fs::rename(w.path("data/a.tmp"), w.path("data/a.json")).unwrap();
    assert_eq!(w.told("data/a.json", now), changed(&["data/a.json"]));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
    fs::remove_file(w.path("data/a.json")).unwrap();
    let removed = EventKind::Remove(RemoveKind::File);
    assert_eq!(
        w.feed(removed, "data/a.json", now),
        Some(Event::Changed(changed(&["data/a.json"])))
    );
    // Not there, as when last seen: something may have come and gone
    // between, and been read. The event's kind tells.
    assert_eq!(
        w.feed(removed, "data/a.json", now),
        Some(Event::Changed(changed(&["data/a.json"])))
    );
}

/// A file made and gone between two looks, as a lock file or an atomic
/// save's temporary file is, may have been listed by a subscriber in
/// between: both its events are told, judged after it is gone.
#[test]
fn a_file_made_and_gone_before_it_was_looked_at_is_told() {
    let s = Scratch::new();
    s.dir("root/data");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    w.s.file("root/data/x.tmp", "{}");
    fs::remove_file(w.path("data/x.tmp")).unwrap();
    assert_eq!(
        w.feed(EventKind::Create(CreateKind::File), "data/x.tmp", now),
        Some(Event::Changed(changed(&["data/x.tmp"])))
    );
    assert_eq!(
        w.feed(EventKind::Remove(RemoveKind::File), "data/x.tmp", now),
        Some(Event::Changed(changed(&["data/x.tmp"])))
    );
    // Its metadata alone, as ever, is not.
    assert_eq!(
        w.feed(
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Extended)),
            "data/x.tmp",
            now
        ),
        None
    );
}

/// Accepted (`spec/events.md` §1): a file renamed away and back between
/// two looks keeps its identity, size, and date, as a file an atomic save
/// put in place just before keeps its own, whose carried rename it cannot
/// be told from. The name it was away at is told by its kind.
#[test]
fn a_file_renamed_away_and_back_between_looks_is_not_told_again() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::rename(w.path("data/a.json"), w.path("data/a.bak")).unwrap();
    fs::rename(w.path("data/a.bak"), w.path("data/a.json")).unwrap();
    let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
    assert_eq!(
        w.feed(renamed, "data/a.json", now),
        Some(Event::Same(changed(&["data/a.json"])))
    );
    assert_eq!(
        w.feed(renamed, "data/a.bak", now),
        Some(Event::Changed(changed(&["data/a.bak"])))
    );
    assert_eq!(
        w.feed(renamed, "data/a.json", now),
        Some(Event::Same(changed(&["data/a.json"])))
    );
}

/// A second subscriber's watch keeps what the first was told: what changed
/// since is still to be told to the first.
#[test]
fn a_later_watch_of_a_folder_takes_nothing_as_seen() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    w.s.file("root/data/a.json", "{ \"n\": 1 }");
    w.watch("data", now);
    assert_eq!(w.told("data/a.json", now), changed(&["data/a.json"]));
    // The last watch ends: the flags decide, as for any path no watched
    // folder holds.
    w.seen.unwatch(&rel("data"));
    w.seen.unwatch(&rel("data"));
    assert_eq!(
        w.carried("data/a.json", now),
        vec![
            Some(Event::Changed(changed(&["data/a.json"]))),
            None,
            Some(Event::Changed(changed(&["data/a.json"])))
        ]
    );
    // A first watch again lists the folder as it is.
    w.watch("data", now);
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

/// The events of a path judged by their kinds, as for a path no watched
/// folder holds.
fn by_kind(at: &str) -> Vec<Option<Event>> {
    vec![
        Some(Event::Changed(changed(&[at]))),
        None,
        Some(Event::Changed(changed(&[at]))),
    ]
}

/// A file moved from the folder that was watched into the one in its
/// place keeps its stamp; a subscriber of the folder, told of the folder,
/// may have listed the new one before the file came.
#[test]
fn another_folder_in_place_of_a_watched_one_is_told_and_what_it_holds_follows_its_events() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::rename(w.path("data"), w.path("old")).unwrap();
    w.s.dir("root/data");
    assert_eq!(
        w.feed(EventKind::Create(CreateKind::Folder), "data", now),
        Some(Event::Changed(changed(&["data"])))
    );
    fs::rename(w.path("old/a.json"), w.path("data/a.json")).unwrap();
    assert_eq!(w.carried("data/a.json", now), by_kind("data/a.json"));
    assert_eq!(w.carried("data/a.json", now), by_kind("data/a.json"));
    // Listed again when events are lost.
    let rescan = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
    assert_eq!(w.seen.report(&w.base, Ok(rescan), now), Some(Event::Rescan));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

/// An entry's event may come before its folder's.
#[test]
fn another_folder_in_place_of_a_watched_one_is_found_by_an_entrys_event() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::rename(w.path("data"), w.path("old")).unwrap();
    w.s.dir("root/data");
    fs::rename(w.path("old/a.json"), w.path("data/a.json")).unwrap();
    assert_eq!(w.carried("data/a.json", now), by_kind("data/a.json"));
    assert_eq!(
        w.feed(EventKind::Create(CreateKind::Folder), "data", now),
        Some(Event::Changed(changed(&["data"])))
    );
}

/// The same folder moved away and back may hold what changed while it
/// was away, under another path: its own events keep their kinds.
#[test]
fn a_watched_folder_itself_is_told_by_its_events_kind() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::rename(w.path("data"), w.path("away")).unwrap();
    fs::rename(w.path("away"), w.path("data")).unwrap();
    for (kind, told) in [
        (
            EventKind::Create(CreateKind::Folder),
            Some(Event::Changed(changed(&["data"]))),
        ),
        (
            EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any)),
            Some(Event::Changed(changed(&["data"]))),
        ),
        (
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
            None,
        ),
    ] {
        assert_eq!(w.feed(kind, "data", now), told, "{kind:?}");
    }
    // What it holds is still judged by what it holds.
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

#[test]
fn lost_events_take_what_each_watched_folder_holds_as_seen() {
    let s = Scratch::new();
    s.dir("root/data");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    w.s.file("root/data/a.json", "{}");
    let rescan = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
    assert_eq!(w.seen.report(&w.base, Ok(rescan), now), Some(Event::Rescan));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

/// A volume that keeps dates to the second may leave a later write in the
/// same second with the same date and size.
#[test]
fn a_whole_second_date_is_told_until_it_was_seen_seconds_later() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let second = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    set_times(
        &w.path("data/a.json"),
        FileTimes::new().set_modified(second),
    );
    w.watch("data", second + Duration::from_secs(1));
    let later = second + Duration::from_secs(5);
    assert_eq!(w.told("data/a.json", later), changed(&["data/a.json"]));
    assert_eq!(w.told("data/a.json", later), changed(&[]));
}

#[test]
fn a_path_that_cannot_be_looked_at_is_told_by_its_flags() {
    let s = Scratch::new();
    if !permissions_refuse(&s, "a_path_that_cannot_be_looked_at_is_told_by_its_flags") {
        return;
    }
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::set_permissions(w.path("data"), Permissions::from_mode(0o000)).unwrap();
    let told = w.carried("data/a.json", now);
    fs::set_permissions(w.path("data"), Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        told,
        vec![
            Some(Event::Changed(changed(&["data/a.json"]))),
            None,
            Some(Event::Changed(changed(&["data/a.json"])))
        ]
    );
}

/// A volume that folds case finds `a.json` once it is `A.json`: the old
/// spelling is gone all the same, and the new one came.
#[test]
fn a_name_spelled_anew_is_told_by_both_spellings() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    if !s.exists("root/data/A.JSON") {
        eprintln!(
            "skip a_name_spelled_anew_is_told_by_both_spellings: this volume tells case apart"
        );
        return;
    }
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::rename(w.path("data/a.json"), w.path("data/A.json")).unwrap();
    let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
    for at in ["data/a.json", "data/A.json"] {
        assert_eq!(
            w.feed(renamed, at, now),
            Some(Event::Changed(changed(&[at]))),
            "{at}"
        );
    }
    assert_eq!(w.told("data/A.json", now), changed(&[]));
}

/// A file's bytes may come to this device keeping its identity, size, and
/// date: a placeholder downloading, or here a sparse file written in place
/// with its date put back.
#[test]
fn bytes_that_arrive_are_told_though_size_and_date_stay() {
    let s = Scratch::new();
    s.dir("root/data");
    let path = s.root_path().join("data/a.json");
    fs::File::create(&path).unwrap().set_len(16384).unwrap();
    if fs::metadata(&path).unwrap().blocks() != 0 {
        eprintln!(
            "skip bytes_that_arrive_are_told_though_size_and_date_stay: this volume keeps no sparse file"
        );
        return;
    }
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    let date = fs::metadata(&path).unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all(&[b' '; 16384])
        .unwrap();
    set_times(&path, FileTimes::new().set_modified(date));
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), date);
    assert_eq!(w.told("data/a.json", now), changed(&["data/a.json"]));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

/// A folder listed before its watch began, and another in its place by
/// the time the watch begins: none of what that one holds is known.
#[test]
fn a_listing_of_a_folder_since_replaced_is_not_taken() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    let listed = w.list("data", now);
    fs::rename(w.path("data"), w.path("old")).unwrap();
    w.s.dir("root/data");
    fs::rename(w.path("old/a.json"), w.path("data/a.json")).unwrap();
    w.watch_listed("data", listed, now);
    assert_eq!(w.carried("data/a.json", now), by_kind("data/a.json"));
    // Listed again when events are lost.
    let rescan = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
    assert_eq!(w.seen.report(&w.base, Ok(rescan), now), Some(Event::Rescan));
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

/// A folder that could not be looked at before its watch, as one renamed
/// away and back as it was subscribed to, is not listed under the watch's
/// state: none of what it holds is known.
#[test]
fn a_folder_that_could_not_be_listed_before_its_watch_knows_no_entry() {
    let s = Scratch::new();
    let w = Watched::new(s);
    let now = SystemTime::now();
    let listed = w.list("data", now);
    w.s.file("root/data/a.json", "{}");
    w.watch_listed("data", listed, now);
    assert_eq!(w.carried("data/a.json", now), by_kind("data/a.json"));
}

/// A watcher started again watches each folder with no listing: it lists
/// the folder itself.
#[test]
fn a_watch_with_no_listing_lists_the_folder_itself() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch_listed("data", None, now);
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}

/// A root remembers at most so many entries in all: a folder past them
/// holds what is not known, whose events their kinds tell, and a watch
/// that ends makes room.
#[test]
fn a_root_remembers_at_most_its_room() {
    let s = Scratch::new();
    for at in ["data/a.json", "data/b.json", "more/c.json", "more/d.json"] {
        s.file(&format!("root/{at}"), "{}");
    }
    let w = Watched::with_room(s, 3);
    let now = SystemTime::now();
    w.watch("data", now);
    w.watch("more", now);
    assert_eq!(w.told("data/a.json", now), changed(&[]));
    assert_eq!(w.told("more/c.json", now), changed(&[]));
    assert_eq!(w.carried("more/d.json", now), by_kind("more/d.json"));
    // A file made where there is no room left is told by its kinds.
    w.s.file("root/data/x.json", "{}");
    assert_eq!(w.told("data/x.json", now), changed(&["data/x.json"]));
    assert_eq!(w.carried("data/x.json", now), by_kind("data/x.json"));
    // The watch of data/ ends: more/, watched anew, is known whole.
    w.seen.unwatch(&rel("data"));
    w.seen.unwatch(&rel("more"));
    w.watch("more", now);
    assert_eq!(w.told("more/d.json", now), changed(&[]));
}

/// A volume that folds Unicode's forms finds `café.json` by either form:
/// renamed from one form to the other, the old one is gone all the same,
/// on APFS, which lists a name in the form it was given. HFS+, exFAT, and
/// FAT list either in one form: there the rename changes nothing listed,
/// and is not told.
#[test]
fn a_name_in_another_unicode_form_is_told_by_both_forms() {
    let (composed, decomposed) = ("data/caf\u{e9}.json", "data/cafe\u{301}.json");
    let s = Scratch::new();
    s.file(&format!("root/{composed}"), "{}");
    if !s.exists(&format!("root/{decomposed}")) {
        eprintln!(
            "skip a_name_in_another_unicode_form_is_told_by_both_forms: this volume tells the forms apart"
        );
        return;
    }
    let listed = fs::read_dir(s.root_path().join("data"))
        .unwrap()
        .any(|entry| entry.unwrap().file_name().to_str() == Some("caf\u{e9}.json"));
    if !listed {
        eprintln!(
            "skip a_name_in_another_unicode_form_is_told_by_both_forms: this volume lists either form as one"
        );
        return;
    }
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::rename(w.path(composed), w.path(decomposed)).unwrap();
    let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
    for at in [composed, decomposed] {
        assert_eq!(
            w.feed(renamed, at, now),
            Some(Event::Changed(changed(&[at]))),
            "{at:?}"
        );
    }
    assert_eq!(w.told(decomposed, now), changed(&[]));
}

/// A link is judged by what it holds, itself, and spelled as itself: the
/// file it names is never opened.
#[test]
fn a_link_is_judged_by_itself() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    s.symlink("root/data/link.json", "a.json");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    assert_eq!(w.told("data/link.json", now), changed(&[]));
    fs::remove_file(w.path("data/link.json")).unwrap();
    w.s.symlink("root/data/link.json", "b.json");
    assert_eq!(w.told("data/link.json", now), changed(&["data/link.json"]));
}

/// A FIFO is judged by what it holds, and its name asked of its folder:
/// opened, a FIFO may wait for a writer, and a device act.
#[test]
fn a_fifo_is_judged_by_what_it_holds() {
    let s = Scratch::new();
    s.dir("root/data");
    let made = std::process::Command::new("mkfifo")
        .arg(s.root_path().join("data/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    assert_eq!(w.told("data/pipe", now), changed(&[]));
}

/// A file this user may not read is judged by what it holds: its name is
/// asked of its folder, never of the file.
#[test]
fn a_file_this_user_may_not_read_is_judged_by_what_it_holds() {
    let s = Scratch::new();
    if !permissions_refuse(
        &s,
        "a_file_this_user_may_not_read_is_judged_by_what_it_holds",
    ) {
        return;
    }
    s.file("root/data/a.json", "{}");
    let w = Watched::new(s);
    let now = SystemTime::now();
    w.watch("data", now);
    fs::set_permissions(w.path("data/a.json"), Permissions::from_mode(0o000)).unwrap();
    let told = w.told("data/a.json", now);
    fs::set_permissions(w.path("data/a.json"), Permissions::from_mode(0o644)).unwrap();
    assert_eq!(told, changed(&[]));
}

/// A file linked from another folder is judged by what it holds,
/// whichever of its paths the system keeps for it.
#[test]
fn a_file_linked_from_another_folder_is_judged_by_its_own() {
    let s = Scratch::new();
    s.file("root/data/a.json", "{}");
    s.dir("root/other");
    let w = Watched::new(s);
    fs::hard_link(w.path("data/a.json"), w.path("other/a.json")).unwrap();
    let now = SystemTime::now();
    w.watch("data", now);
    // The system names the file by the link it last found it through.
    fs::metadata(w.path("other/a.json")).unwrap();
    assert_eq!(w.told("data/a.json", now), changed(&[]));
}
