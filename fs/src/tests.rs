//! Secure resolution (`spec/refs-and-storage.md` §3, decision 15) against real
//! directories. Listings are compared sorted; nothing depends on the order
//! the system returns entries in.

use super::away::{self, Asked};
use super::{Durability, EntryKind, FsError, Kind, Listed, Root, lock_answer, rel_below};
use crate::Stop;
use crate::testing::{Cancelled, Scratch, ctx, main_ref, rel};
use artidir_base::limits::as_usize;
use artidir_base::refs::{Ref, Rel, SourceId};
use std::fs;
use std::io::Read;
use std::time::{Duration, Instant};

fn read(root: &Root, path: &str) -> Result<(String, Ref), FsError> {
    let mut open = root.open_file(&ctx(), &rel(path))?;
    let mut text = String::new();
    open.file.read_to_string(&mut text).unwrap();
    Ok((text, open.meta.resolved))
}

fn names(entries: &[Listed]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn a_regular_file_opens_with_its_own_ref() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    let root = s.root();
    assert_eq!(root.source(), &SourceId::main());
    let (text, resolved) = read(&root, "notes/hello.md").unwrap();
    assert_eq!(text, "hello\n");
    assert_eq!(resolved, main_ref("notes/hello.md"));
    let meta = root.stat(&ctx(), &rel("notes/hello.md")).unwrap();
    assert_eq!(meta.kind, Kind::File);
    assert_eq!(meta.size, 6);
    assert!(meta.modified.is_some());
    assert!(meta.downloaded);
    assert_eq!(meta.resolved, main_ref("notes/hello.md"));
}

#[test]
fn folders_and_the_root_resolve_to_themselves() {
    let s = Scratch::new();
    s.dir("root/notes");
    let root = s.root();
    let notes = root.open_dir(&ctx(), &rel("notes")).unwrap();
    assert_eq!(notes.resolved(), &main_ref("notes"));
    let top = root.open_dir(&ctx(), &Rel::root()).unwrap();
    assert_eq!(top.resolved(), &main_ref("."));
    let meta = root.stat(&ctx(), &rel("notes")).unwrap();
    assert_eq!(meta.kind, Kind::Folder);
    assert_eq!(meta.resolved, main_ref("notes"));
}

#[test]
fn a_symlink_inside_the_root_reports_what_it_reaches() {
    // Case A-017: the requested Ref is inside a guest's scope, the resolved
    // Ref is not, and the dispatcher checks both.
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.file("root/apps/tasks/attachments/readme.md", "attachment\n");
    s.symlink(
        "root/apps/tasks/attachments/leak.md",
        "../../../notes/hello.md",
    );
    let root = s.root();
    let (text, resolved) = read(&root, "apps/tasks/attachments/leak.md").unwrap();
    assert_eq!(text, "hello\n");
    assert_eq!(resolved, main_ref("notes/hello.md"));
    let (_, own) = read(&root, "apps/tasks/attachments/readme.md").unwrap();
    assert_eq!(own, main_ref("apps/tasks/attachments/readme.md"));
}

#[test]
fn a_symlinked_folder_inside_the_root_resolves_through_it() {
    let s = Scratch::new();
    s.file("root/real/a.md", "a");
    s.symlink("root/link", "real");
    s.symlink("root/chain", "link");
    let root = s.root();
    assert_eq!(read(&root, "link/a.md").unwrap().1, main_ref("real/a.md"));
    assert_eq!(read(&root, "chain/a.md").unwrap().1, main_ref("real/a.md"));
    let dir = root.open_dir(&ctx(), &rel("chain")).unwrap();
    assert_eq!(dir.resolved(), &main_ref("real"));
}

#[test]
fn symlinks_that_leave_the_root_are_forbidden() {
    let s = Scratch::new();
    s.file("outside.md", "secret");
    s.file("root/notes/hello.md", "hello\n");
    // Case A-003.
    s.symlink("root/notes/escape.md", "/etc/hosts");
    s.symlink("root/notes/up.md", "../../outside.md");
    s.symlink("root/notes/out", "../..");
    let root = s.root();
    for path in ["notes/escape.md", "notes/up.md", "notes/out/outside.md"] {
        assert_eq!(read(&root, path).err(), Some(FsError::Forbidden), "{path}");
        assert_eq!(
            root.stat(&ctx(), &rel(path)).err(),
            Some(FsError::Forbidden),
            "{path}"
        );
    }
    assert_eq!(
        root.open_dir(&ctx(), &rel("notes/out")).err(),
        Some(FsError::Forbidden)
    );
}

#[test]
fn an_absolute_symlink_is_forbidden_even_when_it_points_inside() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.symlink("root/abs.md", s.root_path().join("notes/hello.md"));
    let root = s.root();
    assert_eq!(read(&root, "abs.md").err(), Some(FsError::Forbidden));
}

#[test]
fn a_symlink_to_a_hidden_entry_is_forbidden() {
    let s = Scratch::new();
    s.file("root/.secret/x.md", "x");
    s.symlink("root/a.md", ".secret/x.md");
    s.symlink("root/d", ".secret");
    let root = s.root();
    assert_eq!(read(&root, "a.md").err(), Some(FsError::Forbidden));
    assert_eq!(
        root.open_dir(&ctx(), &rel("d")).err(),
        Some(FsError::Forbidden)
    );
}

#[test]
fn a_symlink_loop_is_forbidden() {
    let s = Scratch::new();
    s.symlink("root/a", "b");
    s.symlink("root/b", "a");
    let root = s.root();
    assert_eq!(read(&root, "a").err(), Some(FsError::Forbidden));
}

#[test]
fn missing_objects_are_not_found() {
    let s = Scratch::new();
    s.file("root/a.md", "a");
    s.symlink("root/dangling.md", "gone.md");
    let root = s.root();
    for path in ["missing.md", "no/such/dir.md", "a.md/x", "dangling.md"] {
        assert_eq!(read(&root, path).err(), Some(FsError::NotFound), "{path}");
    }
}

#[test]
fn only_regular_files_open_as_files_and_only_folders_as_folders() {
    let s = Scratch::new();
    s.file("root/a.md", "a");
    s.dir("root/folder");
    let fifo = s.root_path().join("pipe");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    let root = s.root();
    assert_eq!(read(&root, "folder").err(), Some(FsError::IsFolder));
    // Opening a FIFO would block until a writer came; it is refused first.
    assert_eq!(read(&root, "pipe").err(), Some(FsError::NotRegular));
    assert_eq!(
        root.stat(&ctx(), &rel("pipe")).err(),
        Some(FsError::NotRegular)
    );
    assert_eq!(
        root.open_dir(&ctx(), &rel("a.md")).err(),
        Some(FsError::NotAFolder)
    );
}

#[test]
fn listing_is_sorted_and_hides_what_cannot_be_named() {
    let s = Scratch::new();
    s.file("outside.md", "secret");
    s.file("root/b.md", "bb");
    s.file("root/a.md", "a");
    s.file("root/.hidden.md", "h");
    s.dir("root/.git");
    s.dir("root/folder");
    s.file("root/back\\slash.md", "x");
    s.file("root/new\nline.md", "x");
    s.symlink("root/link.md", "b.md");
    s.symlink("root/escape.md", "../outside.md");
    s.symlink("root/dangling.md", "gone.md");
    s.symlink("root/linked", "folder");
    let root = s.root();
    let listing = root.list(&ctx(), &Rel::root(), 100).unwrap();
    assert_eq!(
        names(&listing.entries),
        ["a.md", "b.md", "escape.md", "folder", "link.md", "linked"]
    );
    let by_name = |name: &str| listing.entries.iter().find(|e| e.name == name).unwrap();
    assert_eq!(by_name("a.md").kind, EntryKind::File);
    assert_eq!(by_name("a.md").size, 1);
    assert!(!by_name("a.md").symlink);
    assert!(by_name("a.md").modified.is_some());
    assert_eq!(by_name("folder").kind, EntryKind::Folder);
    assert_eq!(by_name("link.md").kind, EntryKind::File);
    assert_eq!(by_name("link.md").size, 2);
    assert!(by_name("link.md").symlink);
    assert_eq!(by_name("linked").kind, EntryKind::Folder);
    assert!(by_name("linked").symlink);
    assert_eq!(by_name("escape.md").kind, EntryKind::Forbidden);
    assert_eq!(by_name("escape.md").size, 0);
    assert_eq!(by_name("escape.md").modified, None);
    // The backslash name, the control character, and the dangling link.
    assert_eq!(listing.skipped, 3);
    assert!(!listing.truncated);
}

#[test]
fn listing_reports_other_kinds_and_lists_through_symlinked_folders() {
    let s = Scratch::new();
    s.file("root/real/a.md", "a");
    s.symlink("root/link", "real");
    let made = std::process::Command::new("mkfifo")
        .arg(s.root_path().join("real/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    let root = s.root();
    let listing = root.list(&ctx(), &rel("link"), 100).unwrap();
    assert_eq!(names(&listing.entries), ["a.md", "pipe"]);
    assert_eq!(listing.entries[1].kind, EntryKind::Other);
}

#[cfg(target_os = "linux")]
#[test]
fn listing_skips_names_that_are_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let s = Scratch::new();
    s.file("root/a.md", "a");
    let name = std::ffi::OsStr::from_bytes(b"\xff.md");
    fs::write(s.root_path().join(name), "x").unwrap();
    let listing = s.root().list(&ctx(), &Rel::root(), 100).unwrap();
    assert_eq!(names(&listing.entries), ["a.md"]);
    assert_eq!(listing.skipped, 1);
}

#[test]
fn listing_stops_at_its_bound() {
    let s = Scratch::new();
    for name in ["a.md", "b.md", "c.md"] {
        s.file(&format!("root/{name}"), "x");
    }
    let root = s.root();
    let listing = root.list(&ctx(), &Rel::root(), 2).unwrap();
    assert_eq!(listing.entries.len(), 2);
    assert!(listing.truncated);
    let all = root.list(&ctx(), &Rel::root(), 3).unwrap();
    assert_eq!(all.entries.len(), 3);
    assert!(!all.truncated);
}

/// A folder's own files: no folder, symlink, hidden name, or name a Ref
/// cannot hold; sizes and dates only when asked; bounded.
#[test]
fn a_folder_lists_its_own_regular_files() {
    let s = Scratch::new();
    s.file("root/box/a.json", "abc");
    s.file("root/box/b.json", "x");
    s.file("root/box/.tmp", "x");
    s.file("root/box/back\\slash.json", "x");
    s.dir("root/box/sub");
    s.symlink("root/box/link.json", "a.json");
    let open = s.root().open_dir(&ctx(), &rel("box")).unwrap();
    let (mut files, truncated) = open.files(&ctx(), 10, true).unwrap();
    files.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(!truncated);
    assert_eq!(names(&files), ["a.json", "b.json"]);
    assert_eq!(files[0].size, 3);
    assert!(files[0].modified.is_some());
    assert!(
        files
            .iter()
            .all(|f| f.kind == EntryKind::File && !f.symlink)
    );
    let (bare, _) = open.files(&ctx(), 10, false).unwrap();
    assert!(bare.iter().all(|f| f.size == 0 && f.modified.is_none()));
    let (one, truncated) = open.files(&ctx(), 1, false).unwrap();
    assert_eq!((one.len(), truncated), (1, true));
}

#[test]
fn a_count_takes_the_files_a_listing_would_and_never_follows_a_link() {
    let s = Scratch::new();
    s.file("outside.md", "secret");
    s.file("root/data/a.md", "a");
    s.file("root/data/deep/er/b.md", "b");
    s.file("root/data/.hidden.md", "h");
    s.file("root/data/.git/config", "x");
    s.file("root/data/back\\slash.md", "x");
    s.symlink("root/data/link.md", "a.md");
    s.symlink("root/data/linked", "deep");
    s.symlink("root/data/escape.md", "../../outside.md");
    let made = std::process::Command::new("mkfifo")
        .arg(s.root_path().join("data/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    let root = s.root();
    assert_eq!(
        root.count_files(&ctx(), &rel("data"), 10, &|_| true),
        Ok((2, false))
    );
    assert_eq!(
        root.count_files(&ctx(), &rel("data/deep"), 10, &|_| true),
        Ok((1, false))
    );
    // The folder counted may be reached through a link, and is checked
    // where it resolves.
    let resolved = std::cell::RefCell::new(Vec::new());
    let refuse = |r: &Ref| {
        resolved.borrow_mut().push(r.clone());
        false
    };
    assert_eq!(
        root.count_files(&ctx(), &rel("data/linked"), 10, &refuse),
        Ok((0, false))
    );
    assert_eq!(*resolved.borrow(), [main_ref("data/deep")]);
    assert_eq!(
        root.count_files(&ctx(), &rel("data/linked"), 10, &|_| true),
        Ok((1, false))
    );
}

#[test]
fn a_count_stops_past_its_bound_and_a_missing_folder_holds_nothing() {
    let s = Scratch::new();
    for name in ["a.md", "b.md", "c/d.md"] {
        s.file(&format!("root/data/{name}"), "x");
    }
    let root = s.root();
    assert_eq!(
        root.count_files(&ctx(), &rel("data"), 3, &|_| true),
        Ok((3, false))
    );
    assert_eq!(
        root.count_files(&ctx(), &rel("data"), 2, &|_| true),
        Ok((2, true))
    );
    assert_eq!(
        root.count_files(&ctx(), &rel("gone"), 2, &|_| true),
        Ok((0, false))
    );
    assert_eq!(
        root.count_files(&ctx(), &rel("data/a.md"), 2, &|_| true),
        Ok((0, false))
    );
}

/// A full volume or quota, and what the system refuses — a read-only
/// volume, the file's permissions, macOS's privacy settings — are failures
/// of their own, never a bug's I/O error; cap-std's escape, a refusal with
/// no system error, stays `Forbidden`.
#[test]
fn a_full_volume_and_a_refusal_of_the_system_are_failures_of_their_own() {
    use rustix::io::Errno;
    let of = |errno: Errno| FsError::from(std::io::Error::from_raw_os_error(errno.raw_os_error()));
    assert_eq!(of(Errno::NOSPC), FsError::StorageFull);
    assert_eq!(of(Errno::DQUOT), FsError::StorageFull);
    assert_eq!(of(Errno::ROFS), FsError::Denied);
    assert_eq!(of(Errno::ACCESS), FsError::Denied);
    assert_eq!(of(Errno::PERM), FsError::Denied);
    assert!(matches!(of(Errno::IO), FsError::Io(_)));
    let escape = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert_eq!(FsError::from(escape), FsError::Forbidden);
}

#[test]
fn a_root_that_cannot_be_opened_is_unavailable() {
    let s = Scratch::new();
    s.file("root/a.md", "a");
    for path in [s.path.join("missing"), s.root_path().join("a.md")] {
        assert_eq!(
            Root::open(&ctx(), SourceId::main(), &path).err(),
            Some(FsError::Unavailable)
        );
    }
}

#[test]
fn a_root_opened_through_a_symlink_still_resolves_refs() {
    let s = Scratch::new();
    s.file("root/notes/a.md", "a");
    s.symlink("alias", "root");
    let root = Root::open(&ctx(), SourceId::main(), &s.path.join("alias")).unwrap();
    assert_eq!(read(&root, "notes/a.md").unwrap().1, main_ref("notes/a.md"));
}

#[test]
fn rename_never_replaces() {
    let s = Scratch::new();
    s.file("root/data/.artidir-tmp-0123456789abcdef", "new");
    s.file("root/data/taken.md", "old");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    assert_eq!(
        data.rename_no_replace(&ctx(), ".artidir-tmp-0123456789abcdef", "taken.md"),
        Err(FsError::Exists)
    );
    assert_eq!(
        fs::read_to_string(s.path.join("root/data/taken.md")).unwrap(),
        "old"
    );
    data.rename_no_replace(&ctx(), ".artidir-tmp-0123456789abcdef", "fresh.md")
        .unwrap();
    assert_eq!(read(&root, "data/fresh.md").unwrap().0, "new");
    assert!(
        !s.path
            .join("root/data/.artidir-tmp-0123456789abcdef")
            .exists()
    );
}

#[test]
fn rename_takes_names_not_paths() {
    let s = Scratch::new();
    s.file("root/data/x.md", "x");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    for (from, to) in [
        ("x.md", "../y.md"),
        ("x.md", "sub/y.md"),
        ("x.md", ".hidden"),
        ("x.md", ""),
        ("../x.md", "y.md"),
        ("", "y.md"),
        (".", "y.md"),
        ("..", "y.md"),
    ] {
        assert_eq!(
            data.rename_no_replace(&ctx(), from, to),
            Err(FsError::InvalidName),
            "{from:?} -> {to:?}"
        );
    }
}

#[test]
fn files_and_folders_flush_at_both_levels() {
    let s = Scratch::new();
    s.file("root/data/a.md", "a");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    let open = root.open_file(&ctx(), &rel("data/a.md")).unwrap();
    for durability in [Durability::Ordered, Durability::Full] {
        super::sync(&ctx(), &open.file, durability).unwrap();
        data.sync(&ctx(), durability).unwrap();
    }
}

#[test]
fn a_stopped_context_stops_every_operation() {
    let s = Scratch::new();
    s.file("root/a.md", "a");
    let root = s.root();
    let stopped = Cancelled;
    let cancelled = Some(FsError::Stopped(Stop::Cancelled));
    assert_eq!(root.open_file(&stopped, &rel("a.md")).err(), cancelled);
    assert_eq!(root.stat(&stopped, &rel("a.md")).err(), cancelled);
    assert_eq!(root.open_dir(&stopped, &Rel::root()).err(), cancelled);
    assert_eq!(root.list(&stopped, &Rel::root(), 10).err(), cancelled);
    assert_eq!(
        Root::open(&stopped, SourceId::main(), &s.root_path()).err(),
        cancelled
    );
}

#[test]
fn a_path_below_the_root_becomes_a_rel() {
    assert_eq!(rel_below(b"/w", b"/w"), Some(Rel::root()));
    assert_eq!(rel_below(b"/w", b"/w/a/b.md"), Some(rel("a/b.md")));
    assert_eq!(rel_below(b"/", b"/a/b.md"), Some(rel("a/b.md")));
    assert_eq!(
        rel_below(b"/w", b"/wx/a.md"),
        None,
        "a sibling that shares a prefix"
    );
    assert_eq!(rel_below(b"/w", b"/other/a.md"), None);
    assert_eq!(rel_below(b"/w", b"/w/.git/config"), None, "hidden");
    assert_eq!(rel_below(b"/w", b"/w/a\xff"), None, "not UTF-8");
    assert_eq!(rel_below(b"/w/a", b"/w"), None, "above the root");
}

#[test]
fn a_file_replaced_after_opening_never_resolves_to_its_successor() {
    use std::os::fd::AsFd;
    let s = Scratch::new();
    s.file("root/a.md", "first");
    let root = s.root();
    let open = root.open_file(&ctx(), &rel("a.md")).unwrap();
    let identity = open.file.metadata().unwrap();
    fs::remove_file(s.root_path().join("a.md")).unwrap();
    s.file("root/a.md", "second");
    let resolved = root.resolve(open.file.as_fd(), &identity);
    assert!(
        matches!(resolved, Ok(None) | Err(FsError::Forbidden)),
        "{resolved:?}"
    );
    // Opening again reaches the successor, with its own identity checked.
    let (text, _) = read(&root, "a.md").unwrap();
    assert_eq!(text, "second");
}

#[test]
fn another_spelling_resolves_to_the_stored_name() {
    // APFS ignores case and normalization when it looks a name up; the
    // resolved Ref is then the name as stored, so authority sees the real
    // object (decision 15). A filesystem that tells spellings apart finds
    // nothing.
    let s = Scratch::new();
    s.file("root/notes/Hello.md", "x");
    s.file("root/caf\u{e9}/a.md", "x");
    let root = s.root();
    for (spelling, stored) in [
        ("Notes/hello.md", "notes/Hello.md"),
        ("NOTES/HELLO.MD", "notes/Hello.md"),
        ("cafe\u{301}/a.md", "caf\u{e9}/a.md"),
    ] {
        match read(&root, spelling) {
            Ok((_, resolved)) => assert_eq!(resolved, main_ref(stored), "{spelling:?}"),
            Err(error) => assert_eq!(error, FsError::NotFound, "{spelling:?}"),
        }
    }
}

#[test]
fn a_folder_has_one_identity_whatever_reaches_it() {
    let s = Scratch::new();
    s.dir("root/real");
    s.dir("root/other");
    s.symlink("root/link", "real");
    let root = s.root();
    let real = root.open_dir(&ctx(), &rel("real")).unwrap();
    let link = root.open_dir(&ctx(), &rel("link")).unwrap();
    let other = root.open_dir(&ctx(), &rel("other")).unwrap();
    assert_eq!(real.identity(), link.identity());
    assert_ne!(real.identity(), other.identity());
}

#[test]
fn a_folder_lock_excludes_every_other_holder() {
    // `flock` belongs to an open description, so two opens of one folder
    // exclude each other even inside one process.
    let s = Scratch::new();
    s.dir("root/data");
    let root = s.root();
    let first = root.open_dir(&ctx(), &rel("data")).unwrap();
    let second = root.open_dir(&ctx(), &rel("data")).unwrap();
    assert_eq!(first.try_lock(&ctx()), Ok(true));
    assert_eq!(second.try_lock(&ctx()), Ok(false));
    drop(first);
    // A process another test spawns meanwhile starts with a copy of every
    // descriptor and closes it only at its exec, so the lock may outlive
    // `first` for a moment. It must still come free.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut freed = second.try_lock(&ctx());
    while freed == Ok(false) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
        freed = second.try_lock(&ctx());
    }
    assert_eq!(freed, Ok(true));
}

/// A volume that keeps no locks answers `flock` with ENOTSUP or EOPNOTSUPP,
/// one value on Linux and two on macOS; both are `Io(Unsupported)`, as std
/// reads the one on Linux, so a caller treats the volume alike everywhere.
/// Any other failure keeps its own kind.
#[test]
fn a_volume_without_locks_is_unsupported_on_every_system() {
    use rustix::io::Errno;
    use std::io::ErrorKind;
    let unsupported = Err(FsError::Io(ErrorKind::Unsupported));
    assert_eq!(lock_answer(Err(Errno::NOTSUP)), unsupported);
    assert_eq!(lock_answer(Err(Errno::OPNOTSUPP)), unsupported);
    assert_eq!(lock_answer(Ok(())), Ok(true));
    assert_eq!(lock_answer(Err(Errno::WOULDBLOCK)), Ok(false));
    assert!(
        matches!(lock_answer(Err(Errno::IO)), Err(FsError::Io(kind)) if kind != ErrorKind::Unsupported)
    );
    assert_eq!(lock_answer(Err(Errno::ACCESS)), Err(FsError::Denied));
}

#[test]
fn a_file_opens_by_name_inside_its_folder_without_following_links() {
    let s = Scratch::new();
    s.file("root/data/a.md", "a");
    s.file("root/notes/n.md", "n");
    s.symlink("root/data/link.md", "../notes/n.md");
    s.dir("root/data/sub");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    let mut open = data.open_file(&ctx(), "a.md").unwrap();
    let mut text = String::new();
    open.file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "a");
    assert_eq!(open.meta.resolved, main_ref("data/a.md"));
    assert_eq!(
        data.open_file(&ctx(), "link.md").err(),
        Some(FsError::Forbidden)
    );
    assert_eq!(data.open_file(&ctx(), "sub").err(), Some(FsError::IsFolder));
    assert_eq!(
        data.open_file(&ctx(), "gone.md").err(),
        Some(FsError::NotFound)
    );
    for name in ["", ".", "..", "a/b", ".hidden"] {
        assert_eq!(
            data.open_file(&ctx(), name).err(),
            Some(FsError::InvalidName),
            "{name:?}"
        );
    }
}

#[test]
fn new_files_take_the_mode_they_are_given() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.dir("root/data");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    let mut file = data
        .create_new(&ctx(), ".artidir-tmp-00000000000000aa", 0o640)
        .unwrap();
    file.write_all(b"x").unwrap();
    let path = s.root_path().join("data/.artidir-tmp-00000000000000aa");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
        0o640
    );
    assert_eq!(
        data.create_new(&ctx(), ".artidir-tmp-00000000000000aa", 0o640)
            .err(),
        Some(FsError::Exists)
    );
    // A symlink in the way is never followed.
    s.symlink("root/data/.artidir-tmp-00000000000000bb", "../outside.md");
    assert!(
        data.create_new(&ctx(), ".artidir-tmp-00000000000000bb", 0o600)
            .is_err()
    );
    assert!(!s.path.join("outside.md").exists());
    assert!(
        Rel::parse("data/.artidir-tmp-00000000000000aa").is_err(),
        "a hidden name is not addressable by Ref"
    );
}

#[test]
fn rename_replaces_remove_unlinks_and_create_dir_never_clobbers() {
    let s = Scratch::new();
    s.file("root/data/.artidir-tmp-00000000000000cc", "new");
    s.file("root/data/a.md", "old");
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    data.rename(&ctx(), ".artidir-tmp-00000000000000cc", "a.md")
        .unwrap();
    assert_eq!(read(&root, "data/a.md").unwrap().0, "new");
    data.remove_file(&ctx(), "a.md").unwrap();
    assert_eq!(read(&root, "data/a.md").err(), Some(FsError::NotFound));
    assert_eq!(data.remove_file(&ctx(), "a.md"), Err(FsError::NotFound));
    data.create_dir(&ctx(), "cards").unwrap();
    assert_eq!(data.create_dir(&ctx(), "cards"), Err(FsError::Exists));
    assert_eq!(
        root.open_dir(&ctx(), &rel("data/cards"))
            .unwrap()
            .resolved(),
        &main_ref("data/cards")
    );
    assert!(data.remove_file(&ctx(), "cards").is_err(), "not a file");
    for name in ["../x", "a/b", ".hidden", ""] {
        assert_eq!(data.create_dir(&ctx(), name), Err(FsError::InvalidName));
        assert_eq!(
            data.rename(&ctx(), "cards", name),
            Err(FsError::InvalidName)
        );
    }
    assert_eq!(data.remove_file(&ctx(), "../x"), Err(FsError::InvalidName));
}

#[test]
fn metadata_reports_the_permission_bits() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.file("root/a.md", "a");
    fs::set_permissions(
        s.root_path().join("a.md"),
        fs::Permissions::from_mode(0o604),
    )
    .unwrap();
    let meta = s.root().stat(&ctx(), &rel("a.md")).unwrap();
    assert_eq!(meta.mode, 0o604);
}

#[test]
fn a_listed_symlink_may_climb_above_its_folder_and_stay_inside() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.symlink(
        "root/apps/tasks/attachments/leak.md",
        "../../../notes/hello.md",
    );
    s.symlink(
        "root/apps/tasks/attachments/out.md",
        "../../../../outside.md",
    );
    s.file("outside.md", "o");
    let listing = s
        .root()
        .list(&ctx(), &rel("apps/tasks/attachments"), 10)
        .unwrap();
    assert_eq!(listing.resolved, main_ref("apps/tasks/attachments"));
    let kind = |name: &str| {
        listing
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .kind
    };
    assert_eq!(kind("leak.md"), EntryKind::File);
    assert_eq!(kind("out.md"), EntryKind::Forbidden);
}

/// A listing learns what an entry is in the folder it lists. Only a
/// symlink is looked up from the source root, since it may reach anywhere
/// in it.
#[test]
fn a_listing_looks_up_only_its_symlinks_from_the_root() {
    let s = Scratch::new();
    s.file("root/notes/hello.md", "hello\n");
    s.file("root/apps/tasks/data/a.json", "{}");
    s.file("root/apps/tasks/data/b.json", "[1]");
    s.dir("root/apps/tasks/data/2026");
    s.symlink("root/apps/tasks/data/link.md", "../../../notes/hello.md");
    let root = s.root();
    let before = super::looked_up();
    let listing = root.list(&ctx(), &rel("apps/tasks/data"), 10).unwrap();
    assert_eq!(super::looked_up() - before, 1, "the symlink alone");
    let seen: Vec<(&str, EntryKind, bool, u64)> = listing
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.kind, e.symlink, e.size))
        .collect();
    assert_eq!(
        seen,
        [
            ("2026", EntryKind::Folder, false, 0),
            ("a.json", EntryKind::File, false, 2),
            ("b.json", EntryKind::File, false, 3),
            ("link.md", EntryKind::File, true, 6),
        ]
    );
    assert!(listing.entries.iter().all(|e| e.modified.is_some()));
}

/// Reads `rel` in `folder`, the open folder its parent reached: the text
/// and the resolved Ref, and whether the root opened it.
fn read_in(
    root: &Root,
    folder: &super::OpenDir,
    rel: &Rel,
) -> Result<(String, Ref, bool), FsError> {
    let before = super::opened_from_root();
    let mut open = root.open_file_in(&ctx(), folder, rel)?;
    let mut text = String::new();
    open.file.read_to_string(&mut text).unwrap();
    Ok((text, open.meta.resolved, super::opened_from_root() > before))
}

/// A file opens by its name in the folder that its parent reached: no
/// folder above it is resolved again, and it resolves where that folder
/// did, after in-root symlinks, with what opening it from the root gives.
#[test]
fn a_file_opens_in_its_open_folder_where_the_folder_resolved() {
    let s = Scratch::new();
    s.file("root/apps/a/data/real/x.json", "{}");
    s.symlink("root/apps/a/data/link", "real");
    let root = s.root();
    for folder in ["apps/a/data/real", "apps/a/data/link"] {
        let dir = root.open_dir(&ctx(), &rel(folder)).unwrap();
        let file = rel(&format!("{folder}/x.json"));
        let (text, resolved, from_root) = read_in(&root, &dir, &file).unwrap();
        assert_eq!(text, "{}");
        assert_eq!(resolved, main_ref("apps/a/data/real/x.json"), "{folder}");
        assert!(!from_root, "{folder}: opened in its folder");
        let opened = root.open_file_in(&ctx(), &dir, &file).unwrap().meta;
        assert_eq!(opened, root.open_file(&ctx(), &file).unwrap().meta);
    }
}

/// A walk gives each folder it lists still open. A name that became a
/// link after the walk opens as from the root, where the link reaches,
/// for the caller to check there; never at the name's own Ref.
#[test]
fn a_link_swapped_in_after_the_walk_opens_where_it_reaches() {
    let s = Scratch::new();
    s.file("root/apps/a/data/x.json", "\"a\"");
    s.file("root/apps/b/data/secret.json", "\"b\"");
    s.file("outside.json", "\"out\"");
    let root = s.root();
    let ctx = ctx();
    let mut walk = root.walk(&ctx, &rel("apps/a/data"), super::Bounds::scan(), &|_| true);
    let reached = walk.next().unwrap();
    assert_eq!(
        names(&reached.listing.as_ref().unwrap().entries),
        ["x.json"]
    );
    let folder = reached.folder.as_ref().unwrap();
    let x = rel("apps/a/data/x.json");
    let at = s.root_path().join(x.as_str());
    fs::remove_file(&at).unwrap();
    std::os::unix::fs::symlink("../../b/data/secret.json", &at).unwrap();
    let (text, resolved, from_root) = read_in(&root, folder, &x).unwrap();
    assert_eq!(
        (text.as_str(), resolved),
        ("\"b\"", main_ref("apps/b/data/secret.json"))
    );
    assert!(from_root, "a link is resolved from the root");
    fs::remove_file(&at).unwrap();
    std::os::unix::fs::symlink("../../../../outside.json", &at).unwrap();
    assert_eq!(read_in(&root, folder, &x).err(), Some(FsError::Forbidden));
    // A file put in its place, as an atomic save does, opens in the folder.
    fs::remove_file(&at).unwrap();
    s.file("root/apps/a/data/x.json", "\"saved\"");
    let (text, resolved, from_root) = read_in(&root, folder, &x).unwrap();
    assert_eq!(
        (text.as_str(), resolved),
        ("\"saved\"", main_ref(x.as_str()))
    );
    assert!(!from_root);
}

/// A folder that moved between its listing and the read is never read at
/// its old Ref: the read goes to the root, which finds what is there now.
#[test]
fn a_folder_moved_after_the_walk_is_never_read_at_its_old_ref() {
    let s = Scratch::new();
    s.file("root/apps/a/data/sub/x.json", "\"a\"");
    s.dir("root/apps/b/data");
    let root = s.root();
    let ctx = ctx();
    let x = rel("apps/a/data/sub/x.json");
    let mut walk = root.walk(&ctx, &rel("apps/a/data"), super::Bounds::scan(), &|_| true);
    let _top = walk.next().unwrap();
    let reached = walk.next().unwrap();
    assert_eq!(reached.rel, rel("apps/a/data/sub"));
    let sub = reached.folder.as_ref().unwrap();
    // Into another app's data: its old Ref names nothing now.
    let path = |rel: &str| s.root_path().join(rel);
    fs::rename(path("apps/a/data/sub"), path("apps/b/data/sub")).unwrap();
    assert_eq!(read_in(&root, sub, &x).err(), Some(FsError::NotFound));
    // A new folder at the old Ref is read there, not the one that moved.
    s.file("root/apps/a/data/sub/x.json", "\"new\"");
    let (text, resolved, from_root) = read_in(&root, sub, &x).unwrap();
    assert_eq!((text.as_str(), resolved), ("\"new\"", main_ref(x.as_str())));
    assert!(from_root);
    // So is a folder whose ancestor moved.
    let held = root.open_dir(&ctx, &rel("apps/a/data/sub")).unwrap();
    fs::rename(path("apps/a"), path("apps/c")).unwrap();
    assert_eq!(read_in(&root, &held, &x).err(), Some(FsError::NotFound));
}

/// A root is the folder it opened, not its path: when that folder moves
/// and another takes its place between the walk and the read, a file is
/// read in the folder the walk left open as from the root, in the folder
/// the root holds, at the same Ref.
#[test]
fn a_root_moved_and_replaced_after_the_walk_reads_what_it_holds() {
    let s = Scratch::new();
    s.file("root/apps/a/data/x.json", "\"held\"");
    let root = s.root();
    let identity = root.identity();
    let ctx = ctx();
    let x = rel("apps/a/data/x.json");
    let mut walk = root.walk(&ctx, &rel("apps/a/data"), super::Bounds::scan(), &|_| true);
    let reached = walk.next().unwrap();
    let folder = reached.folder.as_ref().unwrap();
    let moved = s.root_path().with_file_name("moved");
    fs::rename(s.root_path(), &moved).unwrap();
    s.file("root/apps/a/data/x.json", "\"other\"");
    let (text, resolved, from_root) = read_in(&root, folder, &x).unwrap();
    assert_eq!(
        (text.as_str(), resolved),
        ("\"held\"", main_ref(x.as_str()))
    );
    assert!(!from_root, "the file opens in its folder");
    let opened = root.open_file_in(&ctx, folder, &x).unwrap().meta;
    assert_eq!(opened, root.open_file(&ctx, &x).unwrap().meta);
    assert_eq!(root.identity(), identity);
}

/// A name spelled other than as stored resolves to the name as stored,
/// as from the root (`another_spelling_resolves_to_the_stored_name`).
#[test]
fn a_name_in_another_spelling_in_an_open_folder_resolves_as_stored() {
    let s = Scratch::new();
    s.file("root/notes/Hello.md", "x");
    let root = s.root();
    let notes = root.open_dir(&ctx(), &rel("notes")).unwrap();
    match read_in(&root, &notes, &rel("notes/hello.md")) {
        Ok((_, resolved, _)) => assert_eq!(resolved, main_ref("notes/Hello.md")),
        Err(error) => assert_eq!(error, FsError::NotFound),
    }
}

/// What is not a regular file answers in its folder as from the root,
/// a FIFO without blocking, and a stop stops it.
#[test]
fn only_a_regular_file_opens_in_an_open_folder() {
    let s = Scratch::new();
    s.dir("root/data/folder");
    let made = std::process::Command::new("mkfifo")
        .arg(s.root_path().join("data/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    let root = s.root();
    let data = root.open_dir(&ctx(), &rel("data")).unwrap();
    for (name, error) in [
        ("data/folder", FsError::IsFolder),
        ("data/pipe", FsError::NotRegular),
        ("data/gone.json", FsError::NotFound),
    ] {
        assert_eq!(
            read_in(&root, &data, &rel(name)).err(),
            Some(error),
            "{name}"
        );
    }
    let stopped = Cancelled;
    assert_eq!(
        root.open_file_in(&stopped, &data, &rel("data/folder"))
            .err(),
        Some(FsError::Stopped(Stop::Cancelled))
    );
}

/// The folders above a root are read by `..` from the folder it holds
/// open: nearest first, ending at the top of the system's tree, and they
/// follow the folder where it is moved.
#[test]
fn the_folders_above_a_root_follow_it_where_it_is_moved() {
    use std::os::unix::fs::MetadataExt;
    let s = Scratch::new();
    s.dir("one/two/held");
    s.dir("three");
    let identity = |rel: &str| {
        let meta = fs::metadata(s.path.join(rel)).unwrap();
        (meta.dev(), meta.ino())
    };
    let root = Root::open(&ctx(), SourceId::main(), &s.path.join("one/two/held")).unwrap();
    let above = root.above(&ctx());
    assert!(above.whole, "the walk reaches the top");
    let above = above.folders;
    assert_eq!(
        above[..3],
        [identity("one/two"), identity("one"), identity("")]
    );
    let top = fs::metadata("/").unwrap();
    assert_eq!(
        above.last(),
        Some(&(top.dev(), top.ino())),
        "it ends at the top"
    );
    fs::rename(s.path.join("one/two/held"), s.path.join("three/held")).unwrap();
    assert_eq!(
        root.above(&ctx()).folders[..2],
        [identity("three"), identity("")]
    );
}

/// A folder below a root is found by its names, each a folder reached by
/// its name and never through a link; what is missing, no folder, or a
/// link gives none.
#[test]
fn a_folder_is_found_below_a_root_by_its_names_and_never_through_a_link() {
    use std::ffi::OsStr;
    use std::os::unix::fs::MetadataExt;
    let s = Scratch::new();
    s.dir("top/one/two");
    s.file("top/one/file", "x");
    s.dir("elsewhere/two");
    s.symlink("top/link", s.path.join("elsewhere"));
    let root = Root::open(&ctx(), SourceId::main(), &s.path.join("top")).unwrap();
    let meta = fs::metadata(s.path.join("top/one/two")).unwrap();
    let names = |path: &[&'static str]| -> Vec<&'static OsStr> {
        path.iter().map(|name| OsStr::new(*name)).collect()
    };
    assert_eq!(
        root.identity_at(&ctx(), &names(&["one", "two"])).unwrap(),
        Some((meta.dev(), meta.ino()))
    );
    for missing in [
        &["one", "three"][..],
        &["one", "file"],
        &["link", "two"],
        &["link"],
        &["one", ".."],
        &[".", "one"],
    ] {
        assert_eq!(
            root.identity_at(&ctx(), &names(missing)).unwrap(),
            None,
            "{missing:?}"
        );
    }
}

/// The name `folder` keeps for `name` in the root of `s`, asked after a
/// look-up by `asked`, another spelling of it; none on a volume that tells
/// the two apart, where the test has nothing to show.
#[cfg(target_os = "macos")]
fn spelled_after(
    s: &Scratch,
    folder: &str,
    asked: &str,
    name: &str,
) -> Option<Result<Option<std::ffi::OsString>, FsError>> {
    if !s.exists(&format!("root/{folder}/{asked}")) {
        eprintln!("skip: this volume tells {name:?} and {asked:?} apart");
        return None;
    }
    let dir = s.root().open_dir(&ctx(), &rel(folder)).unwrap();
    Some(dir.spelling(&ctx(), name))
}

/// An entry named in another case is given by the case its folder keeps.
#[cfg(target_os = "macos")]
#[test]
fn spelling_gives_the_case_a_folder_keeps() {
    let s = Scratch::new();
    s.file("root/d/Data.json", "{}");
    if let Some(kept) = spelled_after(&s, "d", "data.json", "DATA.JSON") {
        assert_eq!(kept, Ok(Some("Data.json".into())));
    }
}

/// An entry named in another Unicode form is given in the form its folder
/// keeps.
#[cfg(target_os = "macos")]
#[test]
fn spelling_gives_the_unicode_form_a_folder_keeps() {
    let (composed, decomposed) = ("caf\u{e9}.json", "cafe\u{301}.json");
    let s = Scratch::new();
    s.file(&format!("root/d/{composed}"), "{}");
    if let Some(kept) = spelled_after(&s, "d", decomposed, decomposed) {
        assert_eq!(kept, Ok(Some(composed.into())));
    }
}

/// After a rename that changes only the case, the old spelling still finds
/// the entry, and is given the new one.
#[cfg(target_os = "macos")]
#[test]
fn spelling_after_a_rename_of_case_gives_the_new_case() {
    let s = Scratch::new();
    s.file("root/d/a.json", "{}");
    if !s.exists("root/d/A.json") {
        eprintln!("skip: this volume tells case apart");
        return;
    }
    let dir = s.root().open_dir(&ctx(), &rel("d")).unwrap();
    assert_eq!(dir.spelling(&ctx(), "a.json"), Ok(Some("a.json".into())));
    fs::rename(s.path.join("root/d/a.json"), s.path.join("root/d/A.json")).unwrap();
    fs::metadata(s.path.join("root/d/a.json")).unwrap();
    assert_eq!(dir.spelling(&ctx(), "a.json"), Ok(Some("A.json".into())));
}

/// A file linked again in its own folder is given the name it was asked
/// by, whichever link was looked up last.
#[cfg(target_os = "macos")]
#[test]
fn spelling_gives_each_link_in_a_folder_its_own_name() {
    let s = Scratch::new();
    s.file("root/d/a.json", "{}");
    fs::hard_link(s.path.join("root/d/a.json"), s.path.join("root/d/b.json")).unwrap();
    fs::metadata(s.path.join("root/d/b.json")).unwrap();
    if let Some(kept) = spelled_after(&s, "d", "A.JSON", "A.JSON") {
        assert_eq!(kept, Ok(Some("a.json".into())));
    }
    fs::metadata(s.path.join("root/d/a.json")).unwrap();
    if let Some(kept) = spelled_after(&s, "d", "B.JSON", "B.JSON") {
        assert_eq!(kept, Ok(Some("b.json".into())));
    }
}

/// A file linked again from another folder is given the name its folder
/// keeps, after a look-up through the other link.
#[cfg(target_os = "macos")]
#[test]
fn spelling_gives_a_link_from_another_folder_the_name_its_folder_keeps() {
    let s = Scratch::new();
    s.file("root/d1/a.json", "{}");
    s.dir("root/d2");
    fs::hard_link(s.path.join("root/d1/a.json"), s.path.join("root/d2/b.json")).unwrap();
    fs::metadata(s.path.join("root/d2/b.json")).unwrap();
    if let Some(kept) = spelled_after(&s, "d1", "A.JSON", "A.JSON") {
        assert_eq!(kept, Ok(Some("a.json".into())));
    }
}

/// A folder is given the name its parent keeps.
#[cfg(target_os = "macos")]
#[test]
fn spelling_gives_a_folder_its_name() {
    let s = Scratch::new();
    s.dir("root/d/Sub");
    if let Some(kept) = spelled_after(&s, "d", "sub", "SUB") {
        assert_eq!(kept, Ok(Some("Sub".into())));
    }
}

/// A symlink is given its own name, never its target's.
#[cfg(target_os = "macos")]
#[test]
fn spelling_gives_a_symlink_its_own_name() {
    let s = Scratch::new();
    s.file("root/d/Target.json", "{}");
    s.symlink("root/d/Link", "Target.json");
    if let Some(kept) = spelled_after(&s, "d", "link", "LINK") {
        assert_eq!(kept, Ok(Some("Link".into())));
    }
}

/// Nothing at the name is none, not an error.
#[cfg(target_os = "macos")]
#[test]
fn spelling_of_a_missing_name_is_none() {
    let s = Scratch::new();
    s.dir("root/d");
    let dir = s.root().open_dir(&ctx(), &rel("d")).unwrap();
    assert_eq!(dir.spelling(&ctx(), "nothing.json"), Ok(None));
    assert_eq!(dir.spelling(&ctx(), "a/b"), Err(FsError::InvalidName));
    assert_eq!(
        dir.spelling(&Cancelled, "nothing.json"),
        Err(FsError::Stopped(Stop::Cancelled))
    );
}

#[test]
fn a_file_kept_elsewhere_is_brought_only_when_asked_for_and_never_waited_for_past_its_bound() {
    let s = Scratch::new();
    let root = s.root();
    let at = |name: &str| s.root_path().join(name);
    let names: Vec<String> = (0..=as_usize::DOWNLOADS_MAX)
        .map(|n| format!("{n}.md"))
        .collect();
    s.file("root/note.md", "hello\n");
    away::send(&at("note.md"), Asked::Comes);
    assert_eq!(read(&root, "note.md"), Err(FsError::NotDownloaded));
    let seen = root.stat(&ctx(), &rel("note.md")).unwrap();
    assert!(!seen.downloaded);
    assert_eq!(seen.size, 6, "its size is known before it comes");
    assert_eq!(
        root.download(&Cancelled, &seen),
        Err(FsError::Stopped(Stop::Cancelled))
    );
    assert!(
        away::is(&at("note.md")),
        "nothing asked for a stopped request"
    );
    root.download(&ctx(), &seen).unwrap();
    assert_eq!(read(&root, "note.md").unwrap().0, "hello\n");
    root.download(&ctx(), &seen).unwrap();

    // With no network the system says nothing: each wait ends at its
    // bound, and past `DownloadsMax` none begins.
    let mut waited = Vec::new();
    for name in &names {
        s.file(&format!("root/{name}"), "x");
        away::send(&at(name), Asked::Waits);
        let seen = root.stat(&ctx(), &rel(name)).unwrap();
        let start = Instant::now();
        let answer = root.download_within(&ctx(), &seen, Duration::from_millis(60));
        assert_eq!(answer, Err(FsError::NotDownloaded));
        waited.push(start.elapsed() >= Duration::from_millis(60));
    }
    let (last, before) = waited.split_last().unwrap();
    assert!(before.iter().all(|waited| *waited));
    assert!(!last, "no place left, so no wait");
    for name in &names {
        away::arrive(&at(name));
    }
}
