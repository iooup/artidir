//! `artidir open <file or ref>` (`spec/cli.md` §5): hands
//! `artidir://open/<ref>` to the system and returns; nothing waits for the
//! window, and no native path appears in the URL.

use crate::machine::{dispatcher, target};
use crate::{EXIT_REFUSED, Sources};
use artidir_core::rpc::percent_encode;
use std::process::{Command, ExitCode};

/// The URL for a Ref: percent-encoded as a URL path, keeping `:` and `/`.
pub fn url(reference: &str) -> String {
    format!("artidir://open/{}", percent_encode(reference, b":/"))
}

pub fn run(text: &str, print: bool, sources: &Sources) -> ExitCode {
    let reference = match dispatcher(sources).and_then(|d| target(&d, text)) {
        Ok(reference) => reference,
        Err(failure) => return failure.report("open", false),
    };
    let url = url(&reference);
    if print {
        println!("{url}");
        return ExitCode::SUCCESS;
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    match Command::new(opener).arg(&url).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        _ => {
            eprintln!("artidir open: no desktop app took {url}");
            ExitCode::from(EXIT_REFUSED)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::url;

    #[test]
    fn a_ref_becomes_a_url_path() {
        assert_eq!(url("main:apps/tasks"), "artidir://open/main:apps/tasks");
        assert_eq!(
            url("main:notes/My Notes/é.md"),
            "artidir://open/main:notes/My%20Notes/%C3%A9.md"
        );
        assert_eq!(url("main:a?b#c"), "artidir://open/main:a%3Fb%23c");
    }
}
