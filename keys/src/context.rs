//! What a command is given: the program's folder, the user it runs as, the
//! environment the keychain's tools are started with, and who a call is
//! for as a run declares it. `main.rs` builds the one [`Context`] the
//! program uses, with [`Context::system`]; nothing in it names a program
//! to start, which [`crate::program`] alone does.

use crate::program::Program;
use crate::terminal::{Terminal, Tty};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What `main.rs` reads of the environment, and nothing more.
#[derive(Debug, Clone, Default)]
pub struct SystemEnv {
    /// `HOME`: where the program's folder is.
    pub home: Option<OsString>,
    /// `XDG_CONFIG_HOME`, beside which the folder is, elsewhere than on a
    /// Mac, as artidir's machine state is.
    pub xdg_config_home: Option<OsString>,
    /// `ARTIDIR_BY` and `ARTIDIR_RUN`: who a run says it is, for the log.
    pub by: Option<OsString>,
    pub run: Option<OsString>,
    /// `DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR`: where the Secret
    /// Service's tool finds the session's bus.
    pub bus: Option<OsString>,
    pub runtime: Option<OsString>,
    /// Whether standard input is a terminal.
    pub stdin_terminal: bool,
}

/// The folder's name.
pub(crate) const FOLDER: &str = "artidir-keys";

/// Who a call is for, as declared. It grants nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Who {
    pub(crate) by: Option<String>,
    pub(crate) run: Option<String>,
}

/// What a command is given.
pub struct Context {
    /// The program's folder: its bindings, its log, and the keys' file
    /// where there is no keychain.
    pub(crate) folder: PathBuf,
    /// The user it runs as, who owns that folder.
    pub(crate) uid: u32,
    /// On a Mac, `add` keeps a key in the Keychain; elsewhere in the Secret
    /// Service where one answers, else in the keys' file.
    pub(crate) mac: bool,
    /// The environment the keychain's tool is started with, beside a fixed
    /// `PATH`.
    pub(crate) security_env: Vec<(OsString, OsString)>,
    pub(crate) secret_tool_env: Vec<(OsString, OsString)>,
    /// Who a run says it is.
    pub(crate) who: Who,
    pub(crate) stdin_terminal: bool,
    /// How long `curl` may take, and a body on standard input.
    pub(crate) send_within: Duration,
    /// How long a keychain's tool may take outside `add`.
    pub(crate) tool_within: Duration,
    #[cfg(test)]
    pub(crate) lab: crate::tests::LabSeams,
}

impl Context {
    /// The context of the program as the system runs it. `None` when `HOME`
    /// names no absolute folder.
    pub fn system(env: SystemEnv, uid: u32) -> Option<Context> {
        let home = env.home.map(PathBuf::from).filter(|h| h.is_absolute())?;
        let mac = cfg!(target_os = "macos");
        let folder = folder(&home, env.xdg_config_home.map(PathBuf::from), mac);
        let text = |v: Option<OsString>| {
            v.and_then(|v| v.into_string().ok())
                .filter(|v| crate::grammar::is_who(v))
        };
        let mut secret_tool_env = Vec::new();
        for (name, value) in [
            ("DBUS_SESSION_BUS_ADDRESS", env.bus),
            ("XDG_RUNTIME_DIR", env.runtime),
        ] {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                secret_tool_env.push((OsString::from(name), value));
            }
        }
        Some(Context {
            folder,
            uid,
            mac,
            security_env: vec![(OsString::from("HOME"), home.into_os_string())],
            secret_tool_env,
            who: Who {
                by: text(env.by),
                run: text(env.run),
            },
            stdin_terminal: env.stdin_terminal,
            send_within: Duration::from_secs(crate::limits::KEYS_SEND_MAX_SECONDS),
            tool_within: Duration::from_secs(crate::limits::TOOL_MAX_SECONDS),
            #[cfg(test)]
            lab: crate::tests::LabSeams::default(),
        })
    }

    /// The path of `program`: always the system's, outside a test build.
    pub fn path(&self, program: Program) -> PathBuf {
        #[cfg(test)]
        if let Some(path) = self.lab.program(program) {
            return path;
        }
        program.system_path().to_path_buf()
    }

    /// Where `add` asks for a key: the terminal, outside a test build.
    pub(crate) fn terminal(&self) -> Box<dyn Terminal> {
        #[cfg(test)]
        if let Some(terminal) = self.lab.terminal() {
            return terminal;
        }
        Box::new(Tty)
    }

    /// Whether it runs as root, which no command but `version` does.
    pub(crate) fn is_root(&self) -> bool {
        self.uid == 0
    }

    /// The program's folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// How long `curl` may take, and a body on standard input.
    pub fn send_within(&self) -> Duration {
        self.send_within
    }
}

/// The program's folder, beside artidir's machine state: on a Mac
/// `~/Library/Application Support/artidir-keys`, elsewhere
/// `$XDG_CONFIG_HOME/artidir-keys` or `~/.config/artidir-keys`.
pub(crate) fn folder(home: &Path, xdg_config_home: Option<PathBuf>, mac: bool) -> PathBuf {
    if mac {
        return home.join("Library/Application Support").join(FOLDER);
    }
    xdg_config_home
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join(FOLDER)
}
