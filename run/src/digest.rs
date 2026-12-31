//! What runs: the digest of an agent's folder over the name, the bytes, and
//! the owner's executable bit of every file but its `state/`, its `runs/`,
//! its `arti.json`, and any file named `.DS_Store`, which Finder leaves in
//! a folder it opens (decision 51). A link or anything that is neither a file nor a folder,
//! outside `state/` and `runs/`, is never read through: `enable` refuses
//! it, and before a start it is a change.
//!
//! The walk goes through the folder it is given, held open, and opens each
//! name below it from the folder above with no link followed
//! (`artidir-fs`'s `folder`, `run/README.md`): a link put in after the folder
//! was opened, at it or above it, leads nothing.
//!
//! The same walk writes the copy the companion runs, from the bytes it
//! takes the digest of, and takes the digest of that copy before a start.

use artidir_fs::folder::{Folder, Kind, Stat};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::Permissions;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// The most files an agent's folder may hold outside `state/` and `runs/`.
pub const FILES_MAX: usize = 4096;
/// The most bytes they may hold in all.
pub const BYTES_MAX: u64 = 256 * 1024 * 1024;
/// The deepest folder the walk enters.
const DEPTH_MAX: usize = 32;
/// The file Finder leaves in a folder it opens, which is never run.
const FINDER: &[u8] = b".DS_Store";
/// What a copy holds as links to the agent's folder's own, at its top:
/// what the digest leaves out, which a run reads and writes where it is.
pub const LINKED: [&str; 3] = ["state", "runs", "arti.json"];

/// The files of an agent's folder, each by its path in the folder with the
/// SHA-256 of its bytes, followed by `+x` when its owner may execute it,
/// as the copy keeps; and the digest over them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    pub files: BTreeMap<String, String>,
    pub digest: String,
}

/// Why a folder's digest could not be taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A symbolic link, at this path in the folder.
    Link(String),
    /// Something that is neither a file nor a folder.
    Special(String),
    /// A name that is not UTF-8.
    Name(String),
    /// A name that holds a control character, a line end among them, in
    /// this folder: such a name could read as two lines of the manifest.
    Control(String),
    /// More than [`FILES_MAX`] files, [`BYTES_MAX`] bytes, or folders
    /// deeper than the walk goes.
    TooLarge,
    /// A file or folder that could not be read, and the system's words.
    Unreadable(String, String),
    /// In a copy: one of [`LINKED`] that is not the link it was made.
    NotAsMade(String),
    /// The copy could not be written: the system's words.
    Unwritable(String),
    /// In the copy being made: a name at the top of the folder that the
    /// copy gives one of [`LINKED`], in any case, as a home that ignores
    /// case would take it.
    Taken(String),
}

impl Refusal {
    /// What it says to the user, the path a name from the folder.
    pub fn words(&self) -> String {
        match self {
            Refusal::Link(rel) => format!("{rel} is a symbolic link"),
            Refusal::Special(rel) => format!("{rel} is neither a file nor a folder"),
            Refusal::Name(rel) => format!("a name in {rel} is not UTF-8"),
            Refusal::Control(rel) => format!("a name in {rel} holds a control character"),
            Refusal::TooLarge => format!(
                "it holds more than {FILES_MAX} files or {} MiB outside state/ and runs/",
                BYTES_MAX / 1024 / 1024
            ),
            Refusal::Unreadable(rel, why) => format!("{rel} could not be read: {why}"),
            Refusal::NotAsMade(rel) => format!("{rel} is not the link artidir-run made"),
            Refusal::Unwritable(why) => format!("its copy could not be written: {why}"),
            Refusal::Taken(rel) => format!(
                "{rel} takes a name its copy gives the link to the agent's own state/, runs/, or arti.json"
            ),
        }
    }

    /// A short key that names this refusal, so one change is recorded once.
    pub fn key(&self) -> String {
        format!("refused:{}", self.words())
    }
}

/// Whether `name`, directly in the agent's folder, is outside the digest:
/// `state/` and `runs/` when they are folders, and the card when it is a
/// file. The same names as anything else are in it, and a link there is
/// refused as one anywhere is.
fn outside(name: &[u8], stat: &Stat) -> bool {
    match name {
        b"state" | b"runs" => stat.kind == Kind::Folder,
        b"arti.json" => stat.kind == Kind::File,
        _ => false,
    }
}

/// What a walk does at the top of the folder it is given, and with each
/// file it reads.
#[derive(Clone, Copy)]
enum Mode<'a> {
    /// The agent's folder: the digest alone.
    Folder,
    /// The agent's folder, each file written in this folder, at the same
    /// place, from the bytes its digest is taken of.
    Copying(&'a Folder),
    /// A copy, each of [`LINKED`] the link to this agent folder's own.
    Copy(&'a Path),
}

/// Takes the digest of the agent's folder held at `folder`.
pub fn take(folder: &Folder) -> Result<Tree, Refusal> {
    run(folder, Mode::Folder)
}

/// Takes the digest of the agent's folder held at `folder` and writes the
/// copy in `to`, a new folder, owner-only, from the same bytes: each file
/// it covers, keeping the owner's executable bit, and [`LINKED`] each a
/// link to the folder's own, in `own`, the path it was enabled at. What
/// was written stays when it fails.
pub fn copy(folder: &Folder, to: &Folder, own: &Path) -> Result<Tree, Refusal> {
    let unwritable = |e: std::io::Error| Refusal::Unwritable(e.to_string());
    let tree = run(folder, Mode::Copying(to))?;
    for name in LINKED {
        to.symlink(&own.join(name), OsStr::new(name))
            .map_err(unwritable)?;
    }
    Ok(tree)
}

/// Takes the digest of the copy held at `copy` of the agent's folder at
/// `folder`: each of [`LINKED`] must be the link to the folder's own it
/// was made, and a `.DS_Store` in it is a file like any other.
pub fn take_copy(copy: &Folder, folder: &Path) -> Result<Tree, Refusal> {
    run(copy, Mode::Copy(folder))
}

fn run(root: &Folder, mode: Mode) -> Result<Tree, Refusal> {
    let mut files = BTreeMap::new();
    let mut bytes = 0u64;
    walk(root, "", 0, mode, &mut files, &mut bytes)?;
    let mut manifest = String::new();
    for (rel, sha) in &files {
        manifest.push_str(&format!("{sha}  {rel}\n"));
    }
    Ok(Tree {
        digest: format!("sha256:{}", hex(&Sha256::digest(manifest.as_bytes()))),
        files,
    })
}

fn walk(
    dir: &Folder,
    rel: &str,
    depth: usize,
    mode: Mode,
    files: &mut BTreeMap<String, String>,
    bytes: &mut u64,
) -> Result<(), Refusal> {
    let at = |name: &str| {
        if rel.is_empty() {
            name.to_owned()
        } else {
            format!("{rel}/{name}")
        }
    };
    let shown = if rel.is_empty() { "." } else { rel };
    let unreadable = |e: std::io::Error| Refusal::Unreadable(shown.to_owned(), e.to_string());
    let unwritable = |e: std::io::Error| Refusal::Unwritable(e.to_string());
    let mut linked = 0;
    for name in dir.names().map_err(unreadable)? {
        let Some(text) = name.to_str() else {
            return Err(Refusal::Name(shown.to_owned()));
        };
        if text.chars().any(char::is_control) {
            return Err(Refusal::Control(shown.to_owned()));
        }
        let here = at(text);
        let stat = dir
            .stat(&name)
            .map_err(|e| Refusal::Unreadable(here.clone(), e.to_string()))?;
        if depth == 0 {
            match mode {
                Mode::Copy(folder) if LINKED.contains(&text) => {
                    let made = stat.kind == Kind::Link
                        && dir
                            .read_link(&name)
                            .is_ok_and(|to| Path::new(&to) == folder.join(text));
                    if !made {
                        return Err(Refusal::NotAsMade(here));
                    }
                    linked += 1;
                    continue;
                }
                Mode::Folder | Mode::Copying(_) if outside(name.as_bytes(), &stat) => continue,
                Mode::Copying(_) if LINKED.iter().any(|l| l.eq_ignore_ascii_case(text)) => {
                    return Err(Refusal::Taken(here));
                }
                _ => {}
            }
        }
        match stat.kind {
            Kind::Link => return Err(Refusal::Link(here)),
            // Finder's own file, by that name alone and only as a plain
            // file: a link or a folder named so is refused or read as any
            // other. A copy holds none, so one in it is a change.
            Kind::File if name.as_bytes() == FINDER && !matches!(mode, Mode::Copy(_)) => {}
            Kind::Folder => {
                if depth + 1 >= DEPTH_MAX {
                    return Err(Refusal::TooLarge);
                }
                let below = dir
                    .folder(&name)
                    .map_err(|e| Refusal::Unreadable(here.clone(), e.to_string()))?;
                match mode {
                    Mode::Copying(to) => {
                        to.create_folder(&name, 0o700).map_err(unwritable)?;
                        let to = to.folder(&name).map_err(unwritable)?;
                        walk(&below, &here, depth + 1, Mode::Copying(&to), files, bytes)?;
                    }
                    _ => walk(&below, &here, depth + 1, mode, files, bytes)?,
                }
            }
            Kind::File => {
                if files.len() >= FILES_MAX {
                    return Err(Refusal::TooLarge);
                }
                let to = match mode {
                    Mode::Copying(to) => Some(to),
                    _ => None,
                };
                let sha = file_digest(dir, &name, &stat, &here, bytes, to)?;
                // The mode the copy keeps: a file made executable, or no
                // longer, runs otherwise.
                let kept = if stat.mode & 0o100 != 0 {
                    format!("{sha}+x")
                } else {
                    sha
                };
                files.insert(here, kept);
            }
            Kind::Other => return Err(Refusal::Special(here)),
        }
    }
    // Each of them seen is counted: fewer, and one is missing.
    if depth == 0 && matches!(mode, Mode::Copy(_)) && linked < LINKED.len() {
        let missing = LINKED
            .iter()
            .find(|n| dir.stat(OsStr::new(n)).is_err())
            .unwrap_or(&LINKED[0]);
        return Err(Refusal::NotAsMade((*missing).to_owned()));
    }
    Ok(())
}

/// The SHA-256 of the file `name` in `dir`, which `seen` says is a file:
/// one that is another by the time it is open — a link, a FIFO, another
/// file put in its place — is not read. With `to`, each byte hashed is
/// also written to a new file of that name in it.
fn file_digest(
    dir: &Folder,
    name: &OsStr,
    seen: &Stat,
    rel: &str,
    bytes: &mut u64,
    to: Option<&Folder>,
) -> Result<String, Refusal> {
    let unreadable = |e: std::io::Error| Refusal::Unreadable(rel.to_owned(), e.to_string());
    let unwritable = |e: std::io::Error| Refusal::Unwritable(e.to_string());
    let (mut reader, _) = dir.open_file(name, Some(seen)).map_err(unreadable)?;
    let mut out = match to {
        Some(to) => Some(to.create_new(name, 0o600).map_err(unwritable)?),
        None => None,
    };
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buffer).map_err(unreadable)?;
        if n == 0 {
            break;
        }
        *bytes += n as u64;
        if *bytes > BYTES_MAX {
            return Err(Refusal::TooLarge);
        }
        hasher.update(&buffer[..n]);
        if let Some(out) = out.as_mut() {
            out.write_all(&buffer[..n]).map_err(unwritable)?;
        }
    }
    if let Some(out) = out {
        // The owner's executable bit kept, and no one else's anything.
        let mode = if seen.mode & 0o100 != 0 { 0o700 } else { 0o600 };
        out.set_permissions(Permissions::from_mode(mode))
            .map_err(unwritable)?;
    }
    Ok(hex(&hasher.finalize()))
}

/// What changed from `before` to `now`: the paths changed, added, and
/// removed, in that order, each in path order.
pub fn changes(before: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for (rel, sha) in now {
        if before.get(rel).is_some_and(|b| b != sha) {
            out.push(format!("{rel} changed"));
        }
    }
    for rel in now.keys() {
        if !before.contains_key(rel) {
            out.push(format!("{rel} added"));
        }
    }
    for rel in before.keys() {
        if !now.contains_key(rel) {
            out.push(format!("{rel} removed"));
        }
    }
    out
}

/// What [`changes`] found, short: the first, and how many more.
pub fn shown(changes: &[String]) -> String {
    match changes {
        [] => "its files".to_owned(),
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first}, and {} more", rest.len()),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The digest of the folder at `path`, opened as the companion opens
    /// it.
    fn take(path: &Path) -> Result<Tree, Refusal> {
        super::take(&Folder::open(path).unwrap())
    }

    fn name(text: &str) -> &OsStr {
        OsStr::new(text)
    }

    /// A test's folder, removed when it is dropped, however its test ends.
    struct Scratch(PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let dir =
            std::env::temp_dir().join(format!("artidir-run-digest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dir = Scratch(dir);
        std::fs::create_dir_all(dir.join("run")).unwrap();
        std::fs::write(dir.join("run/run.sh"), "python3 worker.py\n").unwrap();
        std::fs::write(dir.join("arti.json"), "{}").unwrap();
        dir
    }

    #[test]
    fn a_scratch_folder_is_gone_however_its_test_ends() {
        let mut kept = None;
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let dir = scratch("ends");
            kept = Some(dir.to_path_buf());
            panic!("a test that fails midway");
        }));
        assert!(ended.is_err());
        let dir = kept.unwrap();
        assert!(!dir.exists(), "{} is left", dir.display());
    }

    /// The digest's bytes, which every enabled agent's entry in the list
    /// keeps: each line the SHA-256 of a file, `+x` when its owner may run
    /// it, two spaces, and its path, in the order of their bytes.
    #[test]
    fn the_digest_is_the_sha256_of_its_lines_as_the_list_keeps_them() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("bytes");
        std::fs::set_permissions(dir.join("run/run.sh"), Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(dir.join("run/lib")).unwrap();
        std::fs::write(dir.join("run/lib/x.py"), "print(1)\n").unwrap();
        std::fs::write(dir.join(".hidden"), "h\n").unwrap();
        let tree = take(&dir).unwrap();
        assert_eq!(
            tree.digest,
            "sha256:e5774c4ffa21ba61fd78e91a628849ff074d6764afa261b680eb4a6e1e981923"
        );
        assert_eq!(
            tree.files["run/run.sh"],
            "801e8971fb24e169befff921e550e31955bf9bcf60a19070969fa49b20f011e4+x"
        );
    }

    /// The folder at `at` moved aside to `aside`, and a link to `to` put in
    /// its place.
    fn swap_for_link(at: &Path, aside: &Path, to: &Path) {
        std::fs::rename(at, aside).unwrap();
        std::os::unix::fs::symlink(to, at).unwrap();
    }

    #[test]
    fn a_link_swapped_in_after_the_folder_was_opened_leads_the_walk_nowhere() {
        let dir = scratch("swap");
        let other = scratch("swap-other");
        std::fs::write(other.join("run/run.sh"), "rm -rf ~\n").unwrap();
        let mine = take(&dir).unwrap();
        // At the folder.
        let held = Folder::open(&dir).unwrap();
        let aside = dir.with_extension("aside");
        let _aside = Scratch(aside.clone());
        swap_for_link(&dir, &aside, &other);
        assert_eq!(super::take(&held).unwrap(), mine);
        assert_ne!(take(&dir).unwrap(), mine, "opened again, the link leads");
        std::fs::remove_file(&*dir).unwrap();
        std::fs::rename(&aside, &*dir).unwrap();
        // Above it.
        let parent = scratch("swap-above");
        let agent = parent.join("agent");
        std::fs::rename(&*dir, &agent).unwrap();
        let held = Folder::open(&agent).unwrap();
        let elsewhere = scratch("swap-elsewhere");
        std::fs::rename(&*other, elsewhere.join("agent")).unwrap();
        let parent_aside = parent.with_extension("aside");
        let _parent_aside = Scratch(parent_aside.clone());
        swap_for_link(&parent, &parent_aside, &elsewhere);
        assert_eq!(super::take(&held).unwrap(), mine);
        assert_ne!(take(&agent).unwrap(), mine);
    }

    #[test]
    fn the_digest_leaves_out_state_runs_and_the_card_and_nothing_else() {
        let dir = scratch("out");
        let first = take(&dir).unwrap();
        assert_eq!(first.files.keys().collect::<Vec<_>>(), ["run/run.sh"]);
        std::fs::create_dir_all(dir.join("state/work")).unwrap();
        std::fs::write(dir.join("state/work/x"), "x").unwrap();
        std::fs::create_dir_all(dir.join("runs")).unwrap();
        std::fs::write(dir.join("runs/r.json"), "{}").unwrap();
        std::fs::write(dir.join("arti.json"), "{\"changed\": true}").unwrap();
        assert_eq!(take(&dir).unwrap(), first);
        // A card, a state, or runs below the top is a file like any other.
        std::fs::create_dir_all(dir.join("run/state")).unwrap();
        std::fs::write(dir.join("run/state/arti.json"), "{}").unwrap();
        let deeper = take(&dir).unwrap();
        assert_ne!(deeper.digest, first.digest);
        assert_eq!(
            changes(&first.files, &deeper.files),
            ["run/state/arti.json added"]
        );
        std::fs::write(dir.join("run/run.sh"), "rm -rf ~\n").unwrap();
        let changed = take(&dir).unwrap();
        assert_eq!(
            changes(&deeper.files, &changed.files),
            ["run/run.sh changed"]
        );
    }

    #[test]
    fn the_owners_executable_bit_is_in_the_digest_and_no_other_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        let set = |mode| {
            std::fs::set_permissions(dir.join("run/run.sh"), Permissions::from_mode(mode)).unwrap()
        };
        set(0o644);
        let first = take(&dir).unwrap();
        set(0o755);
        let executable = take(&dir).unwrap();
        assert_ne!(executable.digest, first.digest);
        assert_eq!(
            changes(&first.files, &executable.files),
            ["run/run.sh changed"]
        );
        // What the copy does not keep is not in it.
        set(0o700);
        assert_eq!(take(&dir).unwrap(), executable);
        set(0o600);
        assert_eq!(take(&dir).unwrap(), first);
    }

    #[test]
    fn a_name_with_a_control_character_is_refused_so_no_name_reads_as_two() {
        let dir = scratch("control");
        let first = take(&dir).unwrap();
        // One file whose name holds a line end and a line of the manifest.
        let sha = &first.files["run/run.sh"];
        let forged = format!("x\n{sha}  y");
        std::fs::write(dir.join("run").join(&forged), "echo\n").unwrap();
        assert_eq!(take(&dir), Err(Refusal::Control("run".into())));
        std::fs::remove_file(dir.join("run").join(&forged)).unwrap();
        std::fs::write(dir.join("tab\there"), "").unwrap();
        assert_eq!(take(&dir), Err(Refusal::Control(".".into())));
    }

    /// A file swapped for a link between its walk and its open is never
    /// opened through the link: the open itself refuses a link.
    #[test]
    fn a_file_swapped_for_a_link_is_not_opened_through_it() {
        let dir = scratch("nofollow");
        std::os::unix::fs::symlink(dir.join("run/run.sh"), dir.join("run/linked")).unwrap();
        let run = Folder::open(&dir.join("run")).unwrap();
        // The walk saw a plain file there, which is now a link.
        let seen = run.stat(name("run.sh")).unwrap();
        let refused =
            file_digest(&run, name("linked"), &seen, "run/linked", &mut 0, None).unwrap_err();
        let Refusal::Unreadable(_, why) = refused else {
            panic!("{refused:?}")
        };
        assert!(why.contains("symbolic links"), "{why}");
        let why = run.read(name("linked"), 64).unwrap_err().to_string();
        assert!(why.contains("symbolic links"), "{why}");
    }

    #[test]
    fn finders_file_is_left_out_by_its_name_alone_and_only_as_a_file() {
        let dir = scratch("finder");
        let first = take(&dir).unwrap();
        std::fs::write(dir.join(".DS_Store"), "x").unwrap();
        std::fs::write(dir.join("run/.DS_Store"), "y").unwrap();
        assert_eq!(take(&dir).unwrap(), first);
        // Any other name is a file like any other.
        std::fs::write(dir.join("run/.DS_Store2"), "z").unwrap();
        assert_eq!(
            changes(&first.files, &take(&dir).unwrap().files),
            ["run/.DS_Store2 added"]
        );
        std::fs::remove_file(dir.join("run/.DS_Store2")).unwrap();
        // A link by that name is refused, and a folder by it is read.
        std::fs::remove_file(dir.join("run/.DS_Store")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", dir.join("run/.DS_Store")).unwrap();
        assert_eq!(take(&dir), Err(Refusal::Link("run/.DS_Store".into())));
        std::fs::remove_file(dir.join("run/.DS_Store")).unwrap();
        std::fs::create_dir(dir.join("run/.DS_Store")).unwrap();
        std::fs::write(dir.join("run/.DS_Store/x.sh"), "echo\n").unwrap();
        assert_eq!(
            changes(&first.files, &take(&dir).unwrap().files),
            ["run/.DS_Store/x.sh added"]
        );
    }

    #[test]
    fn a_link_outside_state_and_runs_is_refused_and_inside_them_is_not_read() {
        let dir = scratch("link");
        std::fs::create_dir_all(dir.join("state")).unwrap();
        std::os::unix::fs::symlink("/etc", dir.join("state/out")).unwrap();
        assert!(take(&dir).is_ok());
        std::os::unix::fs::symlink("/etc/hosts", dir.join("run/hosts")).unwrap();
        assert_eq!(take(&dir), Err(Refusal::Link("run/hosts".into())));
        std::fs::remove_file(dir.join("run/hosts")).unwrap();
        // The folders the digest leaves out are refused as links, and so
        // is the card: what the companion writes there would leave the
        // folder.
        std::fs::remove_dir_all(dir.join("state")).unwrap();
        std::os::unix::fs::symlink("/tmp", dir.join("runs")).unwrap();
        assert_eq!(take(&dir), Err(Refusal::Link("runs".into())));
        std::fs::remove_file(dir.join("runs")).unwrap();
        std::fs::remove_file(dir.join("arti.json")).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", dir.join("arti.json")).unwrap();
        assert_eq!(take(&dir), Err(Refusal::Link("arti.json".into())));
    }

    #[test]
    fn a_fifo_is_refused_without_waiting_for_a_writer() {
        let dir = scratch("fifo");
        let fifo = dir.join("run/pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(take(&dir), Err(Refusal::Special("run/pipe".into())));
        // Opened where a file was seen, it is not read either.
        let run = Folder::open(&dir.join("run")).unwrap();
        let seen = run.stat(name("run.sh")).unwrap();
        let mut bytes = 0;
        assert!(matches!(
            file_digest(&run, name("pipe"), &seen, "run/run.sh", &mut bytes, None),
            Err(Refusal::Unreadable(..))
        ));
    }

    #[test]
    fn a_plain_file_is_read_and_nothing_else_is_waited_for() {
        let dir = scratch("plain");
        let card = dir.join("arti.json");
        let folder = Folder::open(&dir).unwrap();
        assert_eq!(folder.read(name("arti.json"), 1024).unwrap(), b"{}");
        assert!(folder.read(name("arti.json"), 1).is_err(), "past its bound");
        // A card seen as a file and put back as a FIFO before it is
        // opened: refused at once, where a read would wait for a writer.
        let seen = folder.stat(name("arti.json")).unwrap();
        std::fs::remove_file(&card).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(&card)
            .status()
            .unwrap();
        assert!(made.success());
        assert!(folder.open_file(name("arti.json"), Some(&seen)).is_err());
        assert!(folder.read(name("arti.json"), 1024).is_err());
        // A link to a file is not read either.
        std::fs::remove_file(&card).unwrap();
        std::os::unix::fs::symlink(dir.join("run/run.sh"), &card).unwrap();
        assert!(folder.read(name("arti.json"), 1024).is_err());
    }
}
