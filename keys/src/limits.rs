//! The limits `spec/limits.md` gives artidir-keys, in its table of its own,
//! and the bounds this program keeps for itself.
//!
//! They are the program's own, not the core's, so they are here and not in
//! `base/limits`; `cargo xtask check` holds [`LIMITS`] to that table,
//! reading this file as text. Each value is written as a plain number for
//! that reason.

/// The limits of `spec/limits.md`'s table for artidir-keys, by the names it
/// gives them.
pub const LIMITS: [(&str, u64); 3] = [
    ("KeysRequestMaxBytes", 1_048_576),
    ("KeysResponseMaxBytes", 4_194_304),
    ("KeysSendMaxSeconds", 30),
];

/// The value [`LIMITS`] gives `name`. A name it does not hold is no
/// position in it, so the build fails there.
const fn limit(name: &str) -> u64 {
    let mut i = 0;
    while i < LIMITS.len() && !same(LIMITS[i].0, name) {
        i += 1;
    }
    LIMITS[i].1
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// `KeysRequestMaxBytes`: the body one `send` sends. One byte past it, and
/// nothing is sent.
pub const KEYS_REQUEST_MAX_BYTES: u64 = limit("KeysRequestMaxBytes");

/// `KeysResponseMaxBytes`: the body of the answer. One byte past it, and
/// `curl` is ended and nothing of the answer is passed on.
pub const KEYS_RESPONSE_MAX_BYTES: u64 = limit("KeysResponseMaxBytes");

/// `KeysSendMaxSeconds`: how long `curl` may take, and how long a body may
/// take to arrive on standard input. Past it, `curl` is ended with its
/// process group.
pub const KEYS_SEND_MAX_SECONDS: u64 = limit("KeysSendMaxSeconds");

/// The longest key: a header's value must fit well inside what a server
/// takes.
pub const KEY_MAX_BYTES: usize = 8192;

/// How long a keychain's tool may take to give or to take a key, outside
/// `add`, where it waits for the user's typing.
pub const TOOL_MAX_SECONDS: u64 = 60;

/// What is read of a tool's or of `curl`'s error output.
pub const ERRORS_MAX_BYTES: usize = 8192;

/// The bindings file, the keys file, and the log, as read.
pub const FILE_MAX_BYTES: u64 = 4 * 1_048_576;

/// The keys a user may name.
pub const KEYS_MAX: usize = 256;

/// The headers a binding may let a caller set, beside `Content-Type` and
/// `Accept`.
pub const ALLOW_MAX: usize = 16;

/// The headers one `send` may set.
pub const HEADERS_MAX: usize = 32;

/// A header's value as a caller sets it, and a binding's form.
pub const HEADER_VALUE_MAX_BYTES: usize = 1024;

/// A path, query included.
pub const PATH_MAX_BYTES: usize = 8192;

/// Who a call is for, as declared: `--for`, `ARTIDIR_BY`, `ARTIDIR_RUN`.
pub const WHO_MAX_BYTES: usize = 256;

/// The uses a cut of the log keeps at most: the newest.
pub const LOG_KEPT: usize = 1000;
