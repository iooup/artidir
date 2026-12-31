//! `artidir-keys`: reads what it needs of the environment, once, and hands
//! it to the commands as values (decision 53). It reads these and nothing
//! else, and never the path of a program to start:
//!
//! - `HOME`, and `XDG_CONFIG_HOME` elsewhere than on a Mac: where its
//!   folder is, beside artidir's machine state.
//! - `ARTIDIR_BY` and `ARTIDIR_RUN`: who a run says it is, for the log.
//! - `DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR`: where the Secret
//!   Service's tool finds the session's bus.

use artidir_keys::commands::{self, Io, USAGE_TEXT};
use artidir_keys::context::{Context, SystemEnv};
use artidir_keys::problem::{CANNOT, USAGE};
use std::ffi::OsString;
use std::process::ExitCode;
use std::time::SystemTime;

fn main() -> ExitCode {
    let args: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(OsString::into_string)
        .collect::<Result<_, _>>()
    {
        Ok(args) => args,
        Err(_) => {
            eprintln!("artidir-keys: an argument is not text\n{USAGE_TEXT}");
            return ExitCode::from(USAGE);
        }
    };
    let env = SystemEnv {
        home: std::env::var_os("HOME"),
        xdg_config_home: std::env::var_os("XDG_CONFIG_HOME"),
        by: std::env::var_os("ARTIDIR_BY"),
        run: std::env::var_os("ARTIDIR_RUN"),
        bus: std::env::var_os("DBUS_SESSION_BUS_ADDRESS"),
        runtime: std::env::var_os("XDG_RUNTIME_DIR"),
        stdin_terminal: rustix::termios::isatty(std::io::stdin()),
    };
    let uid = rustix::process::geteuid().as_raw();
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    let Some(ctx) = Context::system(env, uid) else {
        if args.first().is_some_and(|v| v == "version") {
            println!("artidir-keys {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        eprintln!("artidir-keys: HOME names no folder");
        return ExitCode::from(CANNOT);
    };
    let now = artidir_base::time::unix(SystemTime::now());
    let io = Io {
        out: &mut stdout,
        err: &mut stderr,
        input: Box::new(std::io::stdin()),
    };
    ExitCode::from(commands::run(&ctx, &args, now, io))
}
