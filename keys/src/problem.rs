//! Why a command did not do what it says, in words, with the exit code it
//! ends with and a short code a program can read (`--json`).

/// The exit codes.
pub(crate) const OK: u8 = 0;
/// It refused, and said why.
pub(crate) const REFUSED: u8 = 1;
/// A usage error.
pub const USAGE: u8 = 2;
/// It could not: a store, a file, or `curl` failed.
pub const CANNOT: u8 = 3;
/// `send`: the service answered, with a status that is not 2xx.
pub(crate) const ANSWERED: u8 = 4;

/// Why a command stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    pub(crate) exit: u8,
    pub(crate) code: &'static str,
    pub(crate) words: String,
}

impl Problem {
    pub(crate) fn refused(code: &'static str, words: impl Into<String>) -> Problem {
        Problem {
            exit: REFUSED,
            code,
            words: words.into(),
        }
    }

    pub(crate) fn usage(words: impl Into<String>) -> Problem {
        Problem {
            exit: USAGE,
            code: "usage",
            words: words.into(),
        }
    }

    pub(crate) fn cannot(code: &'static str, words: impl Into<String>) -> Problem {
        Problem {
            exit: CANNOT,
            code,
            words: words.into(),
        }
    }
}
