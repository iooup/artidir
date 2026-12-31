use super::{Folder, Kind};
use crate::testing::Scratch;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn name(text: &str) -> &OsStr {
    OsStr::new(text)
}

#[test]
fn a_folder_lists_every_name_and_says_what_each_is_never_what_a_link_leads_to() {
    let s = Scratch::new();
    s.file("root/b.txt", "b");
    s.file("root/.hidden", "h");
    s.file("root/A.txt", "a");
    s.dir("root/sub");
    s.symlink("root/link", "sub");
    let folder = Folder::open(&s.root_path()).unwrap();
    assert_eq!(
        folder.names().unwrap(),
        [".hidden", "A.txt", "b.txt", "link", "sub"]
    );
    assert_eq!(folder.stat(name("b.txt")).unwrap().kind, Kind::File);
    assert_eq!(folder.stat(name("b.txt")).unwrap().size, 1);
    assert_eq!(folder.stat(name("sub")).unwrap().kind, Kind::Folder);
    assert_eq!(folder.stat(name("link")).unwrap().kind, Kind::Link);
    assert_eq!(folder.read_link(name("link")).unwrap(), "sub");
    assert_eq!(
        folder.real_path().unwrap(),
        fs::canonicalize(s.root_path()).unwrap()
    );
}

#[test]
fn a_name_is_one_entry_and_a_link_is_never_opened_through() {
    let s = Scratch::new();
    s.file("outside/secret.txt", "secret");
    s.dir("root/sub");
    s.symlink("root/up", "../outside");
    s.symlink("root/file", "../outside/secret.txt");
    let folder = Folder::open(&s.root_path()).unwrap();
    for wrong in ["", ".", "..", "sub/..", "../outside"] {
        assert_eq!(
            folder.stat(name(wrong)).err().map(|e| e.kind()),
            Some(std::io::ErrorKind::InvalidInput),
            "{wrong:?}"
        );
    }
    assert!(folder.folder(name("up")).is_err());
    assert!(folder.read(name("file"), 64).is_err());
    assert!(folder.open_file(name("sub"), None).is_err(), "a folder");
    // Nothing is made over a link, nor where it leads.
    assert!(folder.create_new(name("file"), 0o600).is_err());
    assert_eq!(s.names("outside"), ["secret.txt"]);
    assert_eq!(
        fs::read_to_string(s.path.join("outside/secret.txt")).unwrap(),
        "secret"
    );
}

#[test]
fn a_fifo_is_refused_and_nothing_waits_for_a_writer() {
    let s = Scratch::new();
    let made = std::process::Command::new("mkfifo")
        .arg(s.path.join("root/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    let folder = Folder::open(&s.root_path()).unwrap();
    assert_eq!(folder.stat(name("pipe")).unwrap().kind, Kind::Other);
    assert!(folder.read(name("pipe"), 64).is_err());
}

#[test]
fn a_file_is_read_within_its_bound_and_as_it_was_seen() {
    let s = Scratch::new();
    s.file("root/a.txt", "12345");
    s.file("root/b.txt", "other");
    let folder = Folder::open(&s.root_path()).unwrap();
    assert_eq!(folder.read(name("a.txt"), 5).unwrap(), b"12345");
    assert!(folder.read(name("a.txt"), 4).is_err());
    let seen = folder.stat(name("b.txt")).unwrap();
    assert!(folder.open_file(name("a.txt"), Some(&seen)).is_err());
    assert!(folder.open_file(name("b.txt"), Some(&seen)).is_ok());
}

#[test]
fn it_makes_renames_and_removes_by_name_in_itself() {
    let s = Scratch::new();
    let folder = Folder::open(&s.root_path()).unwrap();
    let mut file = folder.create_new(name(".tmp"), 0o600).unwrap();
    file.write_all(b"new").unwrap();
    assert!(
        folder.create_new(name(".tmp"), 0o600).is_err(),
        "no clobber"
    );
    folder.rename(name(".tmp"), name("card.json")).unwrap();
    folder.create_folder(name("made"), 0o700).unwrap();
    folder.symlink(Path::new("/nowhere"), name("ln")).unwrap();
    folder.sync().unwrap();
    assert_eq!(s.names("root"), ["card.json", "ln", "made"]);
    let mode = fs::metadata(s.path.join("root/made"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    let mode = fs::metadata(s.path.join("root/card.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    folder.remove_file(name("ln")).unwrap();
    folder.remove_file(name("card.json")).unwrap();
    assert_eq!(s.names("root"), ["made"]);
}

/// The folder at `at` moved aside to `aside`, and a link to `to` put in
/// its place.
fn swap_for_link(s: &Scratch, at: &str, aside: &str, to: &str) {
    fs::rename(s.path.join(at), s.path.join(aside)).unwrap();
    std::os::unix::fs::symlink(s.path.join(to), s.path.join(at)).unwrap();
}

#[test]
fn a_link_swapped_in_after_the_folder_was_opened_leads_nothing() {
    let s = Scratch::new();
    s.file("root/agent/card.json", "mine");
    s.file("other/card.json", "theirs");
    let folder = Folder::open(&s.path.join("root/agent")).unwrap();
    let real = folder.real_path().unwrap();
    swap_for_link(&s, "root/agent", "root/moved", "other");
    // Read, listed, and written in the folder held, never where the link
    // leads; and where it is now is not where it was.
    assert_eq!(folder.read(name("card.json"), 64).unwrap(), b"mine");
    folder.create_new(name("record.json"), 0o644).unwrap();
    assert_eq!(folder.names().unwrap(), ["card.json", "record.json"]);
    assert_eq!(s.names("other"), ["card.json"]);
    assert_eq!(s.names("root/moved"), ["card.json", "record.json"]);
    assert_ne!(folder.real_path().unwrap(), real);
    // Opened again by its path, the link leads elsewhere, and says so.
    let again = Folder::open(&s.path.join("root/agent")).unwrap();
    assert_ne!(again.real_path().unwrap(), real);
}

#[test]
fn a_link_swapped_in_above_the_folder_after_it_was_opened_leads_nothing() {
    let s = Scratch::new();
    s.file("root/agents/desk/card.json", "mine");
    s.file("other/desk/card.json", "theirs");
    let folder = Folder::open(&s.path.join("root/agents/desk")).unwrap();
    let runs_before = folder.stat(name("card.json")).unwrap();
    swap_for_link(&s, "root/agents", "root/aside", "other");
    folder.create_folder(name("runs"), 0o755).unwrap();
    let runs = folder.folder(name("runs")).unwrap();
    runs.create_new(name("r.json"), 0o644).unwrap();
    assert_eq!(s.names("other/desk"), ["card.json"]);
    assert_eq!(s.names("root/aside/desk/runs"), ["r.json"]);
    assert_eq!(folder.stat(name("card.json")).unwrap(), runs_before);
}
