//! The programs artidir-keys starts: the system's `curl`, and the system's
//! own tool for a keychain. Each is started by its absolute path below,
//! never by a search of `PATH`, and never by a path from the environment or
//! a caller: whoever could name the program to start would be handed the
//! key. Only a test build of this crate (`cfg(test)`) can put a stand-in in
//! a program's place ([`crate::context::Context::path`]).

use std::path::Path;

/// The system's `curl`.
pub const CURL: &str = "/usr/bin/curl";
/// The Keychain's own tool, on a Mac.
pub const SECURITY: &str = "/usr/bin/security";
/// The Secret Service's tool, from libsecret, on Linux.
pub const SECRET_TOOL: &str = "/usr/bin/secret-tool";

/// A program artidir-keys starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Curl,
    Security,
    SecretTool,
}

impl Program {
    /// Its path on the system.
    pub(crate) fn system_path(self) -> &'static Path {
        Path::new(match self {
            Program::Curl => CURL,
            Program::Security => SECURITY,
            Program::SecretTool => SECRET_TOOL,
        })
    }
}
