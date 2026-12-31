//! `artidir core --stdio`: the desktop app's core helper channel
//! (`spec/api.md` §1), bound to standard input and output. One JSON
//! envelope per line each way; standard error carries logs only; the helper
//! exits when its input closes, after the requests already read are
//! answered. Owning standard input is the shell: the channel's service
//! (`artidir-channel`) serves it and the guests it opens. `artidir device`
//! starts one too, and is the shell of its own helper.

use crate::listener_key::{self, ListenerKey};
use crate::machine;
use artidir_channel::{Channel, Host};
use artidir_core::rpc::{Ctx, Dispatcher};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

#[derive(clap::Args)]
pub struct Options {
    /// Serve the helper channel on standard input and output.
    #[arg(long, conflicts_with = "listen")]
    stdio: bool,
    /// Serve devices on a loopback address, such as 127.0.0.1:7790
    /// (decision 40): the device listener.
    #[arg(long, value_name = "ADDRESS")]
    listen: Option<String>,
    /// Sources as `id=path` instead of machine state's (for tests).
    #[arg(long = "source", value_name = "ID=PATH", hide = true)]
    sources: Vec<String>,
    /// The machine-state folder (for tests).
    #[arg(long, value_name = "DIR", hide = true)]
    state: Option<PathBuf>,
    /// The default workspace folder (for tests).
    #[arg(long, value_name = "DIR", hide = true)]
    workspace: Option<PathBuf>,
}

pub fn run(options: &Options) -> ExitCode {
    if let Some(address) = &options.listen {
        return crate::core_listen::run(address, || {
            dispatcher(options)
                .map(|(dispatcher, key)| (with_databases(with_downloads(dispatcher)), key))
        });
    }
    if !options.stdio {
        eprintln!("usage: artidir core --stdio, or artidir core --listen <address>");
        return ExitCode::from(crate::EXIT_USAGE);
    }
    let dispatcher = match dispatcher(options) {
        Ok((dispatcher, key)) => Arc::new(
            with_databases(with_system(dispatcher))
                .with_listener_key(move || ListenerKey::at(&key).map(|key| key.fingerprint())),
        ),
        Err(code) => return code,
    };
    // The desktop's first launch seeds the folder it chooses through
    // `source.setMain`; each start tops a chosen workspace up before the
    // first request, so the shell's first listing already shows it
    // (`spec/refs-and-storage.md` §7). Given sources are never seeded.
    dispatcher.seed_workspace(&Ctx::background());
    match serve(dispatcher, std::io::stdin().lock(), std::io::stdout()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("artidir core: {error}");
            ExitCode::from(crate::EXIT_INTERNAL)
        }
    }
}

/// The core over the sources the options or machine state give, and where
/// machine state keeps the device listener's key. A core that
/// cannot start is the desktop app's to report: the reason's line any
/// command writes, `artidir core: <why>`, alone, since the app keeps the
/// last line before the exit, and exit 3 whatever kept it, a bad
/// `--source` included.
fn dispatcher(options: &Options) -> Result<(Dispatcher, PathBuf), ExitCode> {
    let config = machine::config(
        &options.sources,
        options.state.clone(),
        options.workspace.clone(),
    );
    config
        .and_then(|config| {
            let key = listener_key::path(config.state.as_deref().unwrap_or(Path::new("")));
            Ok((machine::core(config)?, key))
        })
        .map_err(|failure| {
            let _ = failure.report_line("core");
            ExitCode::from(crate::EXIT_INTERNAL)
        })
}

/// A core a person reads through, the desktop's helper and the device
/// listener, asks macOS to bring the one file they open when it is kept in
/// iCloud (`spec/refs-and-storage.md` §3).
#[cfg(target_os = "macos")]
fn with_downloads(dispatcher: Dispatcher) -> Dispatcher {
    dispatcher.with_downloads()
}

#[cfg(not(target_os = "macos"))]
fn with_downloads(dispatcher: Dispatcher) -> Dispatcher {
    dispatcher
}

/// A core a person reads through runs an app's statement on a database in
/// `artidir-query`, the program beside this one (decision 61); without it,
/// `arti_query` answers `unsupported`.
fn with_databases(dispatcher: Dispatcher) -> Dispatcher {
    match crate::query::program() {
        Some(program) => dispatcher.with_query(move |request, within, goes_on| {
            crate::query::run(&program, request, within, goes_on)
        }),
        None => dispatcher,
    }
}

/// What the desktop's helper may ask of macOS: what `with_downloads` asks,
/// and, alone, for `artifact.reveal`, to show a path: `open -R` selects it
/// in the Finder, and `open -b <app>` opens it in the application whose
/// bundle identifier `app` names. Elsewhere the core has no system to ask
/// and answers `unsupported`. Its watch covers the whole workspace, so it
/// holds what the apps' own files have now (§8).
#[cfg(target_os = "macos")]
fn with_system(dispatcher: Dispatcher) -> Dispatcher {
    let dispatcher = with_downloads(dispatcher).with_holding();
    dispatcher.with_reveal(|path, app| {
        let mut open = std::process::Command::new("/usr/bin/open");
        match app {
            Some(app) => open.arg("-b").arg(app),
            None => open.arg("-R"),
        };
        let status = open
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other("open refused"))
        }
    })
}

#[cfg(not(target_os = "macos"))]
fn with_system(dispatcher: Dispatcher) -> Dispatcher {
    dispatcher
}

/// Serves envelopes from `input` until it ends, then answers what it read
/// and returns.
pub fn serve(
    dispatcher: Arc<Dispatcher>,
    input: impl BufRead,
    output: impl Write + Send + 'static,
) -> std::io::Result<()> {
    let mut output = std::io::BufWriter::new(output);
    let channel = Channel::start(dispatcher, Host::shell(), move |line: &str| {
        output.write_all(line.as_bytes())?;
        output.write_all(b"\n")?;
        output.flush()
    })?;
    let mut read = Ok(());
    for text in input.lines() {
        match text {
            Ok(text) => {
                if channel.push(&text).is_err() {
                    break;
                }
            }
            Err(error) => {
                read = Err(error);
                break;
            }
        }
    }
    let written = channel.close();
    read.and(written)
}
