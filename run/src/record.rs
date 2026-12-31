//! The run record the companion writes when it will not start an agent
//! (`run/README.md`): a new file in the agent's `runs/`, created once, of the
//! run shape (`spec/format.md` §3.2), as the templates' `record.py`
//! writes one. It is written in the agent's folder held open
//! (`artidir-fs`'s `folder`), and nothing is written through a link.

use artidir_base::text::{cleaned, clip, kept};
use artidir_base::time::{rfc3339, stamp};
use artidir_fs::folder::{Folder, Kind};
use serde_json::json;
use std::ffi::OsStr;
use std::io::Write;

/// The job the companion's records name.
pub const JOB: &str = "artidir-run";
/// The longest note a record holds, in characters.
const NOTE_MAX: usize = 500;

/// Creates a failed record in `runs/` of the agent's folder held at
/// `folder`, at `now`, with `note`, making `runs/` when it is not there;
/// its name, or why none was written.
pub fn write_failed(folder: &Folder, now: i64, note: &str) -> Result<String, String> {
    let name = OsStr::new("runs");
    match folder.stat(name) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            folder
                .create_folder(name, 0o777)
                .map_err(|e| format!("runs/ could not be made: {e}"))?;
        }
        Err(e) => return Err(format!("runs/ could not be read: {e}")),
        Ok(stat) if stat.kind != Kind::Folder => {
            return Err("runs/ is not a folder: a link, or a file".to_owned());
        }
        Ok(_) => {}
    }
    let runs = folder
        .folder(name)
        .map_err(|_| "runs/ is not a folder: a link, or a file".to_owned())?;
    let record = json!({
        "version": 1,
        "start": rfc3339(now),
        "end": rfc3339(now),
        "outcome": "failed",
        "job": JOB,
        "note": noted(note),
    });
    let bytes = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n";
    for n in 0..100 {
        let name = if n == 0 {
            format!("{}-{JOB}.json", stamp(now))
        } else {
            format!("{}-{JOB}_{n:02}.json", stamp(now))
        };
        match runs.create_new(OsStr::new(&name), 0o666) {
            Ok(mut file) => {
                file.write_all(bytes.as_bytes())
                    .and_then(|()| file.sync_all())
                    .map_err(|e| format!("{name} could not be written: {e}"))?;
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("a record could not be made: {e}")),
        }
    }
    Err("a hundred records already start in this second".to_owned())
}

/// `note` as a record keeps it: on one line, without what the rule that
/// shows text writes out, cut to `NOTE_MAX`, and cleaned again, since a
/// cut can leave a joiner without what it joins.
fn noted(note: &str) -> String {
    kept(&clip(&cleaned(note), NOTE_MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_one_line_cut_to_its_bound_and_cleaned_again() {
        assert_eq!(noted("exit 2\n\u{202e}gone"), "exit 2 gone");
        let family = "\u{1f468}\u{200d}\u{1f469}";
        let pad = "a".repeat(NOTE_MAX - 3);
        let cut = noted(&format!("{pad}{family}bb"));
        assert_eq!(cut, format!("{pad}\u{1f468}…"));
    }
}
