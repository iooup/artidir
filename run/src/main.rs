//! `artidir-run`: reads the places it is given from the environment, once,
//! and hands them to the commands as values (decision 51).
//!
//! - `ARTIDIR_RUN_HOME`: the companion's own folder, for its list, its
//!   state, and its logs.
//! - `ARTIDIR`: the `artidir` program it asks.
//! - `ARTIDIR_RUN_SERVICE_DIR`, `ARTIDIR_RUN_SERVICE_MANAGER`: where
//!   `install` writes the service's file, and the program it runs to load
//!   it (`launchctl` on a Mac, `systemctl` on Linux).
//! - `ARTIDIR_STATE_DIR`, `ARTIDIR_WORKSPACE`: passed to every run, as the
//!   `artidir` command reads them.

use artidir_run::artidir::Artidir;
use artidir_run::commands::{self, CANNOT, Context, Out, USAGE, USAGE_TEXT};
use artidir_run::install::{Install, Manager, named_program};
use artidir_run::service::Runs;
use std::ffi::OsString;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

/// How long the service waits between two looks.
const LOOK: Duration = Duration::from_secs(1);

/// Where `artidir` is found when `ARTIDIR` does not name it: where the
/// skill's `run/run.sh` looks, then `PATH`.
const ARTIDIR_PLACES: [&str; 6] = [
    "/usr/local/bin",
    "/opt/homebrew/bin",
    "/usr/bin",
    "/bin",
    "/Applications/artidir.app/Contents/MacOS",
    "",
];

/// The variables a run is given beside its `PATH`, when this program was
/// given them.
const RUN_VARIABLES: [&str; 7] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "ARTIDIR_STATE_DIR",
    "ARTIDIR_WORKSPACE",
];

/// The variables the service is given as `install` was.
const SERVICE_VARIABLES: [&str; 4] = [
    "ARTIDIR_RUN_HOME",
    "ARTIDIR",
    "ARTIDIR_STATE_DIR",
    "ARTIDIR_WORKSPACE",
];

fn var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

fn is_mac() -> bool {
    cfg!(target_os = "macos")
}

fn artidir_program(home: &Path) -> PathBuf {
    if let Some(program) = var("ARTIDIR") {
        return PathBuf::from(program);
    }
    let local = home.join(".local/bin");
    let path: Vec<PathBuf> = var("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    std::iter::once(local)
        .chain(
            ARTIDIR_PLACES
                .iter()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
        )
        .chain(path)
        .map(|dir| dir.join("artidir"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("artidir"))
}

/// The effective user's id: the owner of a file this program makes.
fn effective_uid() -> Option<u32> {
    let dir = std::env::temp_dir();
    let path = dir.join(format!(
        ".artidir-run-uid-{}-{}",
        std::process::id(),
        artidir_run::service::random_hex(8)
    ));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    let uid = file.metadata().ok().map(|m| m.uid());
    let _ = std::fs::remove_file(&path);
    uid
}

fn context(home_dir: &Path, uid: u32) -> Context {
    let home = var("ARTIDIR_RUN_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if is_mac() {
                home_dir.join("Library/Application Support/artidir-run")
            } else {
                var("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home_dir.join(".config"))
                    .join("artidir-run")
            }
        });
    let manager = if is_mac() {
        Manager::Launchd
    } else {
        Manager::Systemd
    };
    let dir = var("ARTIDIR_RUN_SERVICE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            if is_mac() {
                home_dir.join("Library/LaunchAgents")
            } else {
                var("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home_dir.join(".config"))
                    .join("systemd/user")
            }
        });
    let program = var("ARTIDIR_RUN_SERVICE_MANAGER")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(manager.command()));
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .unwrap_or_else(|_| PathBuf::from("artidir-run"));
    let exe = named_program(
        exe,
        &[home_dir.join(".local/bin"), PathBuf::from("/usr/local/bin")],
    );
    let mut env: Vec<(OsString, OsString)> = RUN_VARIABLES
        .iter()
        .filter_map(|name| var(name).map(|v| (OsString::from(name), v)))
        .collect();
    env.push(("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()));
    let service_env = SERVICE_VARIABLES
        .iter()
        .filter_map(|name| var(name).map(|v| ((*name).to_owned(), v)))
        .collect();
    Context {
        artidir: Artidir {
            program: artidir_program(home_dir),
        },
        runs: Runs {
            shell: PathBuf::from("/bin/sh"),
            env,
        },
        install: Install {
            manager,
            dir,
            program,
            exe,
            home: home.clone(),
            env: service_env,
            uid,
        },
        home,
        uid,
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(OsString::into_string)
        .collect::<Result<_, _>>()
    {
        Ok(args) => args,
        Err(_) => {
            eprintln!("artidir-run: an argument is not text");
            return ExitCode::from(USAGE);
        }
    };
    let mut stdout = std::io::stdout();
    let mut stderr = std::io::stderr();
    let mut out = Out {
        out: &mut stdout,
        err: &mut stderr,
    };
    let Some((verb, rest)) = args.split_first() else {
        eprintln!("{USAGE_TEXT}");
        return ExitCode::from(USAGE);
    };
    if verb == "version" {
        println!("artidir-run {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some(home_dir) = var("HOME").map(PathBuf::from).filter(|h| h.is_absolute()) else {
        eprintln!("artidir-run: HOME names no folder");
        return ExitCode::from(CANNOT);
    };
    let Some(uid) = effective_uid() else {
        eprintln!("artidir-run: the user it runs as could not be read");
        return ExitCode::from(CANNOT);
    };
    let ctx = context(&home_dir, uid);
    let now = || artidir_base::time::unix(SystemTime::now());
    let code = match verb.as_str() {
        "enable" => commands::enable(&ctx, rest, now(), &mut out),
        "disable" => commands::disable(&ctx, rest, &mut out),
        "start" => commands::start(&ctx, rest, &mut out),
        "status" => commands::status(&ctx, rest, &mut out),
        "install" => commands::service_file(&ctx, rest, true, &mut out),
        "uninstall" => commands::service_file(&ctx, rest, false, &mut out),
        "serve" if rest.is_empty() => commands::serve(&ctx, &mut out, |service| {
            service.tick(SystemTime::now());
            std::thread::sleep(LOOK);
            true
        }),
        _ => {
            eprintln!("{USAGE_TEXT}");
            USAGE
        }
    };
    ExitCode::from(code)
}
