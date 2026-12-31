use super::*;
use crate::testing::Scratch;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::process::Command;

fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

/// A secret file as a user might make one: the text, then `mode`.
fn loose(s: &Scratch, rel: &str, mode: u32) -> std::path::PathBuf {
    s.file(rel, "a secret\n");
    let path = s.path.join(rel);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

#[test]
fn a_secret_made_is_the_owner_s_alone_and_reads_back() {
    let s = Scratch::new();
    let path = s.path.join("mcp.token");
    write_secret(&path, b"a secret\n").unwrap();
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(read_secret(&path, 64).unwrap(), b"a secret\n");
    assert_eq!(read_secret(&path, 3), Err(SecretError::TooLarge));
    assert_eq!(
        write_secret(&path, b"another\n"),
        Err(SecretError::Exists),
        "never replaced"
    );
    assert_eq!(read_secret(&path, 64).unwrap(), b"a secret\n");
    assert_eq!(s.names("."), ["mcp.token", "root"], "no staging left");
}

#[test]
fn only_a_regular_file_of_this_user_s_that_no_one_else_may_open_is_read() {
    let s = Scratch::new();
    assert_eq!(
        read_secret(&s.path.join("absent"), 64),
        Err(SecretError::Absent)
    );
    let fine = loose(&s, "fine", 0o600);
    assert!(read_secret(&fine, 64).is_ok());
    assert!(read_secret(&loose(&s, "read-only", 0o400), 64).is_ok());
    for (name, mode) in [("group", 0o640), ("others", 0o604), ("write", 0o620)] {
        assert_eq!(
            read_secret(&loose(&s, name, mode), 64),
            Err(SecretError::Shared),
            "{name}"
        );
    }
    s.symlink("link", &fine);
    assert_eq!(
        read_secret(&s.path.join("link"), 64),
        Err(SecretError::Link)
    );
    s.dir("folder");
    assert_eq!(
        read_secret(&s.path.join("folder"), 64),
        Err(SecretError::NotRegular)
    );
    let pipe = s.path.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        read_secret(&pipe, 64),
        Err(SecretError::NotRegular),
        "opened without waiting for a writer"
    );
    // Another user's, which this one may read: still not this user's —
    // root's, or, when the test runs as root (as a container's first user
    // does), one made here and given to nobody.
    let others = if std::fs::metadata(&fine).unwrap().uid() == 0 {
        let given = loose(&s, "given", 0o600);
        std::os::unix::fs::chown(&given, Some(65_534), None).unwrap();
        given
    } else {
        Path::new("/etc/hosts").to_path_buf()
    };
    assert_eq!(read_secret(&others, 1 << 20), Err(SecretError::NotYours));
}

#[test]
fn a_secret_s_missing_folders_are_made_for_its_owner_alone() {
    let s = Scratch::new();
    let deep = s.path.join("missing/deeper/mcp.token");
    write_secret(&deep, b"a secret\n").unwrap();
    assert_eq!(mode_of(&s.path.join("missing")), 0o700);
    assert_eq!(mode_of(&s.path.join("missing/deeper")), 0o700);
    assert_eq!(read_secret(&deep, 64).unwrap(), b"a secret\n");
    // A folder that exists keeps its mode.
    s.dir("open");
    std::fs::set_permissions(s.path.join("open"), std::fs::Permissions::from_mode(0o755)).unwrap();
    write_secret(&s.path.join("open/mcp.token"), b"x").unwrap();
    assert_eq!(mode_of(&s.path.join("open")), 0o755);
    // A file where a folder should be is no folder.
    s.file("plain", "x");
    assert!(matches!(
        write_secret(&s.path.join("plain/mcp.token"), b"x"),
        Err(SecretError::Io(_))
    ));
}

#[test]
fn a_secret_is_never_written_through_a_link() {
    let s = Scratch::new();
    s.dir("dir");
    let link = s.path.join("link.token");
    s.symlink("link.token", s.path.join("dir/target"));
    assert_eq!(
        write_secret(&link, b"x"),
        Err(SecretError::Exists),
        "a dangling link is never written through"
    );
    assert!(!s.exists("dir/target"));
    assert_eq!(
        s.names("."),
        ["dir", "link.token", "root"],
        "no staging left"
    );
}

#[cfg(target_os = "macos")]
fn chmod(args: &[&str], path: &Path) {
    let done = Command::new("chmod").args(args).arg(path).status().unwrap();
    assert!(done.success(), "chmod {args:?}");
}

/// The ACL entries `ls` shows under the file or folder itself.
#[cfg(target_os = "macos")]
fn acl_entries(path: &Path) -> usize {
    let listed = Command::new("ls").arg("-led").arg(path).output().unwrap();
    String::from_utf8_lossy(&listed.stdout).lines().count() - 1
}

/// What another user could reach in `folder` that has an ACL: its entries,
/// and what the folders among them hold unless they are private — mode
/// 0700 without an ACL, which no one else may enter.
#[cfg(target_os = "macos")]
fn reachable_with_acl(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if acl_entries(&path) > 0 {
            found.push(path.display().to_string());
        } else if meta.is_dir() && meta.permissions().mode() & 0o077 != 0 {
            found.extend(reachable_with_acl(&path));
        }
    }
    found
}

#[cfg(target_os = "macos")]
#[test]
fn nothing_others_can_reach_has_an_acl_while_a_secret_is_made() {
    // A file made where others inherit an ACL, and stripped of it only once
    // it has its own name, leaves a descriptor with another user who opened
    // it in between. The hook runs the moment the new file has a name.
    use std::cell::RefCell;
    use std::rc::Rc;
    let s = Scratch::new();
    s.dir("shared");
    let shared = s.path.join("shared");
    chmod(
        &[
            "+a",
            "everyone allow read,write,list,search,add_file,add_subdirectory,file_inherit,directory_inherit",
        ],
        &shared,
    );
    let seen: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let (watched, looked) = (shared.clone(), Rc::clone(&seen));
    CREATED.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            looked.borrow_mut().push(reachable_with_acl(&watched));
        }));
    });
    let made = shared.join("mcp.token");
    let result = write_secret(&made, b"a secret\n");
    CREATED.with(|hook| *hook.borrow_mut() = None);
    result.unwrap();
    let seen = seen.borrow();
    assert!(!seen.is_empty(), "the hook ran");
    assert!(
        seen.iter().all(Vec::is_empty),
        "reachable with an ACL while made: {seen:?}"
    );
    assert_eq!(acl_entries(&made), 0);
    assert_eq!(read_secret(&made, 64).unwrap(), b"a secret\n");
    assert_eq!(s.names("shared"), ["mcp.token"], "no staging left");
}

#[cfg(target_os = "macos")]
#[test]
fn an_access_control_list_is_refused_and_never_inherited() {
    let s = Scratch::new();
    let path = loose(&s, "acl", 0o600);
    chmod(&["+a", "everyone allow read,write"], &path);
    assert_eq!(read_secret(&path, 64), Err(SecretError::Acl));
    chmod(&["-N"], &path);
    assert!(read_secret(&path, 64).is_ok());
    // A deny entry is an ACL too: refused, as any entry is.
    chmod(&["+a", "everyone deny write"], &path);
    assert_eq!(read_secret(&path, 64), Err(SecretError::Acl));

    s.dir("shared");
    let shared = s.path.join("shared");
    chmod(&["+a", "everyone allow read,write,file_inherit"], &shared);
    let made = shared.join("mcp.token");
    write_secret(&made, b"a secret\n").unwrap();
    assert_eq!(acl_entries(&made), 0, "the inherited entry is gone");
    assert_eq!(mode_of(&made), 0o600);
    assert_eq!(read_secret(&made, 64).unwrap(), b"a secret\n");

    // Folders made below one whose ACL they would inherit carry none.
    s.dir("inheriting");
    let inheriting = s.path.join("inheriting");
    chmod(
        &[
            "+a",
            "everyone allow read,write,list,add_file,file_inherit,directory_inherit",
        ],
        &inheriting,
    );
    let deep = inheriting.join("a/b/mcp.token");
    write_secret(&deep, b"a secret\n").unwrap();
    for folder in ["a", "a/b"] {
        assert_eq!(acl_entries(&inheriting.join(folder)), 0, "{folder}");
        assert_eq!(mode_of(&inheriting.join(folder)), 0o700, "{folder}");
    }
    assert_eq!(acl_entries(&deep), 0);
}
