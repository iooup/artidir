//! The next step after a refusal (`spec/cli.md` §2.2, `spec/mcp.md` §3):
//! one table that `artidir` and the MCP host both read. Each says a step
//! in its own words — the command line names a verb and its flags, an MCP
//! client a tool and its arguments — and those words are the only place
//! the two differ, but for the one reason whose cause differs by principal.

use crate::limits::DATA_FILES;

/// Who reads a hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader<'a> {
    /// `artidir` running this verb.
    Cli(&'a str),
    /// An MCP client.
    Mcp,
}

/// What a refusal says that its hint depends on: its `reason`, and the
/// `detail` and `cap` it carries (`spec/api.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal<'a> {
    pub reason: &'a str,
    pub detail: Option<&'a str>,
    pub cap: Option<&'a str>,
}

impl<'a> Refusal<'a> {
    /// What a refusal's `data` says, as both hosts read it: a reply
    /// without a string `reason` is the core's fault, so `internal`.
    pub fn of(data: &'a serde_json::Value) -> Refusal<'a> {
        Refusal {
            reason: data["reason"].as_str().unwrap_or("internal"),
            detail: data["detail"].as_str(),
            cap: data["cap"].as_str(),
        }
    }
}

/// The next step after `refusal`, in the words of `reader`, where one
/// helps.
pub fn hint(reader: Reader<'_>, refusal: Refusal<'_>) -> Option<String> {
    let words = match reader {
        Reader::Cli(_) => &CLI,
        Reader::Mcp => &MCP,
    };
    HINTS
        .iter()
        .find(|row| row.matches(reader, refusal))
        .map(|row| words.fill(row.text))
}

/// What each reader calls a step. The hints say each step in these words
/// alone, so a hint reads the same to both but for them.
struct Words {
    /// Reading a file with its revision.
    read: &'static str,
    /// Writing again over the revision a conflict carries.
    retry: &'static str,
    /// Replacing a file with the revision read.
    base: &'static str,
    /// Checking an app.
    check: &'static str,
    /// Writing again.
    again: &'static str,
}

const CLI: Words = Words {
    read: "artidir get --json",
    retry: "put again with --base",
    base: "--base",
    check: "artidir check on the app's folder",
    again: "put again",
};

const MCP: Words = Words {
    read: "arti_read",
    retry: "try again with baseRevision",
    base: "that revision as baseRevision",
    check: "arti_check on the app",
    again: "try again",
};

impl Words {
    fn fill(&self, text: &str) -> String {
        text.replace("{read}", self.read)
            .replace("{retry}", self.retry)
            .replace("{base}", self.base)
            .replace("{check}", self.check)
            .replace("{again}", self.again)
    }
}

/// Whom a hint is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    Both,
    /// `artidir` running this verb, a step only it has or a cause only its
    /// principal meets.
    Cli(&'static str),
    /// An MCP client, a cause only its principal meets.
    Mcp,
}

/// A hint and the refusals it follows: a `detail` or `cap` of `None`
/// matches any. The first row that matches is the hint.
struct Row {
    reason: &'static str,
    detail: Option<&'static str>,
    cap: Option<&'static str>,
    to: For,
    text: &'static str,
}

impl Row {
    fn matches(&self, reader: Reader<'_>, refusal: Refusal<'_>) -> bool {
        let reads = match (self.to, reader) {
            (For::Both, _) | (For::Mcp, Reader::Mcp) => true,
            (For::Cli(only), Reader::Cli(verb)) => only == verb,
            _ => false,
        };
        reads
            && self.reason == refusal.reason
            && self.detail.is_none_or(|d| refusal.detail == Some(d))
            && self.cap.is_none_or(|c| refusal.cap == Some(c))
    }
}

const fn row(reason: &'static str, detail: Option<&'static str>, text: &'static str) -> Row {
    Row {
        reason,
        detail,
        cap: None,
        to: For::Both,
        text,
    }
}

const HINTS: [Row; 13] = [
    Row {
        to: For::Cli("delete"),
        ..row(
            "conflict",
            None,
            "The file changed after that revision, and it stays. Read it as it is now with artidir get --json, and if it should still go, delete again with --base set to current.revision.",
        )
    },
    row(
        "conflict",
        None,
        "The file changed after that revision. Apply the change to the file as it is now (current, or {read}), then {retry} set to current.revision.",
    ),
    Row {
        to: For::Cli("scaffold"),
        ..row(
            "exists",
            None,
            "Something is at the destination already, and scaffold writes over nothing: name a folder that is not there.",
        )
    },
    row(
        "exists",
        None,
        "The file exists. Read its revision with {read}, then replace it with {base}.",
    ),
    row(
        "forbidden",
        Some("read_only"),
        "The app keeps this file read-only: its arti.json is ignored, or the file's schema cannot be read. {check} says what to fix.",
    ),
    // What a principal is granted is where the two differ: the command
    // line's is fixed, an agent's is the user's to choose.
    Row {
        to: For::Cli("put"),
        ..row(
            "forbidden",
            Some("not_granted"),
            "artidir put writes only a file inside an app's data/ folder, never its entry.",
        )
    },
    Row {
        to: For::Cli("delete"),
        ..row(
            "forbidden",
            Some("not_granted"),
            "artidir delete removes only a file inside an app's data/ folder, never its entry or the receipts of an outbox.",
        )
    },
    Row {
        to: For::Mcp,
        ..row(
            "forbidden",
            Some("not_granted"),
            "The user has not let agents do this here: what agents may reach is chosen in artidir's Settings › Agents, and arti_sources lists it.",
        )
    },
    row(
        "forbidden",
        Some("link"),
        "A symbolic link on the way leaves the source or loops. Name the file where it lies.",
    ),
    row(
        "forbidden",
        Some("entry_unknown"),
        "artidir cannot tell whether this file is, or would be, an app's page or code, which this write may not touch: a folder above it cannot be read now, its arti.json is not valid, or the page a folder names is a symbolic link to nothing. {check} that holds it says what to fix, to whoever may read that folder; or write the file elsewhere.",
    ),
    Row {
        cap: Some(DATA_FILES.name),
        ..row(
            "too_large",
            None,
            "The app's data/ folder holds as many files as artidir allows. Remove older files from it, or keep fewer, then {again}.",
        )
    },
    row(
        "unavailable",
        Some("storage_full"),
        "The disk, or the quota on it, is full. Free space, then try again.",
    ),
    row(
        "unavailable",
        Some("denied"),
        "The system refuses the access: the volume is read-only, or the file's permissions or macOS's privacy settings forbid it.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(reason: &'static str, detail: Option<&'static str>) -> Refusal<'static> {
        Refusal {
            reason,
            detail,
            cap: None,
        }
    }

    #[test]
    fn each_reader_gets_the_same_step_in_its_own_words() {
        let conflict = refused("conflict", None);
        assert_eq!(
            hint(Reader::Cli("put"), conflict).as_deref(),
            Some(
                "The file changed after that revision. Apply the change to the file as it is now (current, or artidir get --json), then put again with --base set to current.revision."
            )
        );
        assert_eq!(
            hint(Reader::Mcp, conflict).as_deref(),
            Some(
                "The file changed after that revision. Apply the change to the file as it is now (current, or arti_read), then try again with baseRevision set to current.revision."
            )
        );
        assert!(
            hint(Reader::Cli("delete"), conflict)
                .is_some_and(|h| h.ends_with("delete again with --base set to current.revision.")),
            "a delete's conflict asks for no change to apply"
        );
        let read_only = refused("forbidden", Some("read_only"));
        assert!(
            hint(Reader::Mcp, read_only)
                .is_some_and(|h| h.ends_with(" arti_check on the app says what to fix."))
        );
        let full = Refusal {
            cap: Some("DataMaxFiles"),
            ..refused("too_large", None)
        };
        assert!(hint(Reader::Mcp, full).is_some_and(|h| h.ends_with(", then try again.")));
        assert_eq!(hint(Reader::Mcp, refused("too_large", None)), None);
    }

    #[test]
    fn a_step_only_one_reader_has_is_for_it_alone() {
        let exists = refused("exists", None);
        assert!(
            hint(Reader::Cli("scaffold"), exists).is_some_and(|h| h.contains("scaffold writes"))
        );
        assert!(
            hint(Reader::Cli("put"), exists).is_some_and(|h| h.starts_with("The file exists."))
        );
        assert!(hint(Reader::Mcp, exists).is_some_and(|h| h.starts_with("The file exists.")));
        let not_granted = refused("forbidden", Some("not_granted"));
        assert!(hint(Reader::Cli("put"), not_granted).is_some_and(|h| h.contains("data/")));
        assert!(
            hint(Reader::Cli("delete"), not_granted)
                .is_some_and(|h| h.starts_with("artidir delete removes only"))
        );
        assert_eq!(hint(Reader::Cli("get"), not_granted), None);
        assert!(hint(Reader::Mcp, not_granted).is_some_and(|h| h.contains("Settings › Agents")));
        assert_eq!(hint(Reader::Mcp, refused("internal", None)), None);
    }

    /// A refusal's `data` gives its reason, `detail`, and `cap`. Data
    /// without a string reason is the core's fault, `internal`, and still
    /// says what else it carries.
    #[test]
    fn a_refusal_is_read_from_its_data() {
        let data = serde_json::json!({
            "reason": "too_large", "cap": "DataMaxFiles", "detail": "files", "ref": "main:a"
        });
        assert_eq!(
            Refusal::of(&data),
            Refusal {
                reason: "too_large",
                detail: Some("files"),
                cap: Some("DataMaxFiles"),
            }
        );
        let no_reason = serde_json::json!({"reason": 7, "detail": "deadline"});
        assert_eq!(
            Refusal::of(&no_reason),
            Refusal {
                detail: Some("deadline"),
                ..refused("internal", None)
            }
        );
        for data in [serde_json::json!({}), serde_json::Value::Null] {
            assert_eq!(Refusal::of(&data), refused("internal", None), "{data}");
        }
    }

    /// A row for one reader alone is a verb only `artidir` has, a delete's
    /// conflict, which has no change to apply again, or the one reason
    /// whose cause differs by principal; every word that differs between
    /// the readers is filled.
    #[test]
    fn the_readers_differ_only_where_they_must() {
        for row in &HINTS {
            match row.to {
                For::Both => {}
                For::Cli("scaffold") => assert_eq!(row.reason, "exists"),
                For::Cli("delete") if row.reason == "conflict" => assert_eq!(row.detail, None),
                For::Cli(_) | For::Mcp => {
                    assert_eq!((row.reason, row.detail), ("forbidden", Some("not_granted")));
                }
            }
            for words in [&CLI, &MCP] {
                let filled = words.fill(row.text);
                assert!(!filled.contains('{') && !filled.contains('}'), "{filled}");
            }
        }
    }
}
