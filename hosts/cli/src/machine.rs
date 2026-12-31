//! Where a command finds its sources and machine state
//! (`spec/refs-and-storage.md` §1, §6), and the calls it makes into the
//! core, in-process, as its own principal.

use crate::terminal::shown;
use crate::{EXIT_INTERNAL, EXIT_REFUSED, EXIT_USAGE, Sources};
use artidir_core::report::{self, REPORT_VERSION, Reader, Refusal};
use artidir_core::rpc::{Config, ConfigError, Ctx, Dispatcher, Principal, SourceConfig};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Where machine state and the workspace are found (`spec/cli.md` §4): the
/// core's hint where machine state cannot be opened, which `doctor` gives
/// with `state_unopened`.
pub fn machine_state() -> &'static str {
    ConfigError::State.hint().unwrap_or_default()
}

/// Why a command could not finish (`spec/cli.md` §2.2, §3).
pub enum Failure {
    /// The core refused: its error's `data` (exit 1).
    Refused(Value),
    /// The verb refused on its own, as `take` and `settle` do: its `data`,
    /// a reason of the core's with the fields that reason carries, the line
    /// that says why, and the next step where one helps (exit 1).
    Decided {
        data: Value,
        line: String,
        hint: Option<&'static str>,
    },
    /// An argument outside every known source, as given (exit 1,
    /// `unavailable`).
    Outside(String),
    /// An argument that is not a Ref of a known source (exit 1,
    /// `invalid_ref`).
    InvalidRef(String),
    /// An argument the command cannot use (exit 2).
    Usage(String),
    /// The command cannot run here — no machine state, say — with the
    /// hint that says why, when there is one (exit 3, `internal`).
    Internal(String, Option<&'static str>),
}

impl Failure {
    /// Says so. With `json`, one JSON object on standard output,
    /// `{ reportVersion, error }`: the reason, the fields `spec/api.md` §5
    /// gives it, and a hint where one helps — never the argument, which may
    /// be a native path. Otherwise a line on standard error, shown as text
    /// output shows a name (`terminal::shown`), since it may hold an
    /// argument or a Ref someone else wrote, and the hint after it on a
    /// line of its own, `hint: `. A usage error is that line either way.
    pub fn report(self, verb: &str, json: bool) -> ExitCode {
        self.said(verb, json, true)
    }

    /// Says so in the reason's line alone, `artidir <verb>: <why>`: for
    /// the core helper and the device listener, whose last line before the
    /// exit the desktop app keeps as why they cannot start (`spec/cli.md`
    /// §2.2).
    pub fn report_line(self, verb: &str) -> ExitCode {
        self.said(verb, false, false)
    }

    fn said(self, verb: &str, json: bool, hinted: bool) -> ExitCode {
        let (mut error, line, hint, code) = match self {
            Failure::Refused(data) => {
                // A reply without a reason is the core's fault, not the
                // caller's: it is `internal`, never `"error": null`.
                let data = if data["reason"].is_string() {
                    data
                } else {
                    json!({"reason": "internal"})
                };
                let line = refusal(&data);
                let hint = hint(verb, &data);
                (data, line, hint, EXIT_REFUSED)
            }
            Failure::Decided { data, line, hint } => {
                (data, line, hint.map(str::to_owned), EXIT_REFUSED)
            }
            Failure::Outside(text) => (
                json!({"reason": "unavailable"}),
                format!("unavailable: {text}: outside every known source"),
                Some(
                    "Name a file inside a known source, or a Ref such as main:apps/<app>/data/<file>; artidir doctor lists the sources.".to_owned(),
                ),
                EXIT_REFUSED,
            ),
            Failure::InvalidRef(text) => (
                json!({"reason": "invalid_ref"}),
                format!("invalid_ref: {text}"),
                Some(
                    "A Ref is <source>:<path> in a known source; artidir doctor lists the sources.".to_owned(),
                ),
                EXIT_REFUSED,
            ),
            Failure::Usage(text) => {
                eprintln!("artidir {verb}: {}", shown(&text));
                return ExitCode::from(EXIT_USAGE);
            }
            Failure::Internal(text, hint) => (
                json!({"reason": "internal"}),
                text,
                hint.map(str::to_owned),
                EXIT_INTERNAL,
            ),
        };
        if json {
            if let (Some(hint), Some(fields)) = (hint, error.as_object_mut()) {
                fields.insert("hint".to_owned(), json!(hint));
            }
            let out = json!({"reportVersion": REPORT_VERSION, "error": error});
            let text = serde_json::to_string_pretty(&out).unwrap_or_default();
            // A closed standard output is exit 3, never a panic.
            let mut stdout = std::io::stdout().lock();
            if writeln!(stdout, "{text}")
                .and_then(|()| stdout.flush())
                .is_err()
            {
                return ExitCode::from(EXIT_INTERNAL);
            }
        } else {
            eprintln!("artidir {verb}: {}", shown(&line));
            // The next step, the sentence `--json` gives in `hint`, on a
            // line of its own, so a window that shows the reason's line
            // keeps it.
            if let Some(hint) = hint.filter(|_| hinted) {
                eprintln!("hint: {hint}");
            }
        }
        ExitCode::from(code)
    }
}

/// Writes what a verb gives on standard output. What it wrote stays
/// written: when the output is closed, exit 3, never a panic
/// (`spec/cli.md` §3).
pub fn emit(text: &str) -> ExitCode {
    let mut out = std::io::stdout().lock();
    if out
        .write_all(text.as_bytes())
        .and_then(|()| out.flush())
        .is_err()
    {
        return ExitCode::from(EXIT_INTERNAL);
    }
    ExitCode::SUCCESS
}

/// A report as `--json` prints it: pretty, on its own line.
pub fn pretty(value: &Value) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

/// The next step after a refusal of the core's by `verb`, where there is
/// one, from the table the MCP host reads too (`spec/cli.md` §2.2).
fn hint(verb: &str, data: &Value) -> Option<String> {
    report::hint(Reader::Cli(verb), Refusal::of(data))
}

/// The machine-state folder: `ARTIDIR_STATE_DIR`, else the platform's
/// (`~/Library/Application Support/artidir` on macOS, `$XDG_CONFIG_HOME/artidir`
/// or `~/.config/artidir` elsewhere); none without a home folder. An empty
/// `ARTIDIR_STATE_DIR`, or an empty `HOME` it is built from, is refused
/// (`spec/cli.md` §4).
pub fn state_dir() -> Result<Option<PathBuf>, Failure> {
    if let Some(dir) = named("ARTIDIR_STATE_DIR")? {
        return Ok(Some(dir));
    }
    let Some(home) = home()? else {
        return Ok(None);
    };
    if cfg!(target_os = "macos") {
        return Ok(Some(home.join("Library/Application Support/artidir")));
    }
    Ok(Some(config_home(&home).join("artidir")))
}

/// The default workspace folder: `ARTIDIR_WORKSPACE`, else `~/ArtidirSpace`;
/// none without a home folder. An empty `ARTIDIR_WORKSPACE`, or an empty
/// `HOME` it is built from, is refused.
pub fn workspace() -> Result<Option<PathBuf>, Failure> {
    if let Some(dir) = named("ARTIDIR_WORKSPACE")? {
        return Ok(Some(dir));
    }
    Ok(home()?.map(|home| home.join("ArtidirSpace")))
}

/// The home folder `HOME` names; none when it is unset. Empty, it is
/// refused as the variables of artidir's own are.
pub fn home() -> Result<Option<PathBuf>, Failure> {
    named("HOME")
}

/// `XDG_CONFIG_HOME` where it names an absolute path, else `~/.config`:
/// the XDG Base Directory specification says an empty or relative value
/// is ignored, so none names the folder the command runs in.
fn config_home(home: &Path) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|config| config.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

/// The folder the variable `var` names, if it is set. Set and empty, or
/// only spaces, it names none: read as a path, it would name the folder
/// the command runs in, or one below it, and machine state or a workspace
/// would be made there.
fn named(var: &str) -> Result<Option<PathBuf>, Failure> {
    match std::env::var_os(var) {
        Some(dir) if blank(&dir) => Err(empty(var)),
        dir => Ok(dir.map(PathBuf::from)),
    }
}

/// Empty, or only spaces.
fn blank(value: &OsStr) -> bool {
    value.as_encoded_bytes().iter().all(u8::is_ascii_whitespace)
}

/// The refusal of a variable set and empty.
fn empty(var: &str) -> Failure {
    Failure::Internal(
        format!("{var} is empty or only spaces, so it names no folder: unset it, or name a folder"),
        Some(machine_state()),
    )
}

/// The writer `put` names when `--by` does not: `ARTIDIR_BY`, so an agent a
/// runner starts with it set names itself (`spec/cli.md` §1). Empty, or not
/// UTF-8, it names no one.
pub fn writer_from_env() -> Option<String> {
    std::env::var("ARTIDIR_BY")
        .ok()
        .filter(|name| !name.trim().is_empty())
}

/// The run `put`, `take`, and `settle` name when `--run` does not:
/// `ARTIDIR_RUN`, so the writes of one run of an agent a runner starts with
/// it set are undone together (`spec/cli.md` §4). Empty, or not UTF-8, it
/// names none.
pub fn run_from_env() -> Option<String> {
    std::env::var("ARTIDIR_RUN")
        .ok()
        .filter(|id| !id.trim().is_empty())
}

/// Who writes, as the CLI declares it with each call: the name history
/// keeps as who wrote, and the run the write belongs to. Each is shown as
/// declared, and grants nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct Writer<'a> {
    pub by: Option<&'a str>,
    pub run: Option<&'a str>,
}

/// Parses `id=path`.
pub fn source(text: &str) -> Result<SourceConfig, String> {
    let (id, path) = text
        .split_once('=')
        .ok_or_else(|| format!("a source is id=path, not {text:?}"))?;
    Ok(SourceConfig {
        id: id.to_owned(),
        root: PathBuf::from(path),
    })
}

/// The core over the given sources, or machine state's. A `--source` it
/// cannot use is a usage error.
pub fn dispatcher(sources: &Sources) -> Result<Dispatcher, Failure> {
    core(config(&sources.sources, None, None)?)
}

/// What the core is started with: the given sources (`id=path`), or
/// machine state's and the default workspace. `state` and `workspace`, when
/// given, stand in for the platform's folders (the core helper's flags for
/// tests). A source that is not `id=path` is a usage error.
pub fn config(
    sources: &[String],
    state: Option<PathBuf>,
    workspace: Option<PathBuf>,
) -> Result<Config, Failure> {
    let no_home =
        |what: &str| Failure::Internal(format!("no home folder for {what}"), Some(machine_state()));
    let state = match state {
        Some(dir) => dir,
        None => state_dir()?.ok_or_else(|| no_home("machine state"))?,
    };
    if !sources.is_empty() {
        return Ok(Config {
            sources: sources
                .iter()
                .map(|s| source(s))
                .collect::<Result<_, _>>()
                .map_err(Failure::Usage)?,
            state: Some(state),
            workspace: None,
        });
    }
    let workspace = match workspace {
        Some(dir) => dir,
        None => self::workspace()?.ok_or_else(|| no_home("the workspace"))?,
    };
    Ok(Config {
        sources: Vec::new(),
        state: Some(state),
        workspace: Some(workspace),
    })
}

/// The core over `config`: a machine-state folder it cannot open is
/// `internal`, a source it cannot use a usage error.
pub fn core(config: Config) -> Result<Dispatcher, Failure> {
    Dispatcher::new(config).map_err(|error| match error {
        // The core's own hint, the one `doctor` gives with the issue that
        // says a start would stop so: `--json` carries no words but it.
        ConfigError::State => Failure::Internal(error.to_string(), error.hint()),
        ConfigError::SourceId(_)
        | ConfigError::DuplicateSource(_)
        | ConfigError::Overlap(..)
        | ConfigError::MachineState(_)
        | ConfigError::OverlapUnknown(_) => Failure::Usage(error.to_string()),
        ConfigError::Workspace => Failure::Usage(format!("{error}. {}", machine_state())),
    })
}

/// The Ref a command-line argument names: a Ref when it reads as one of a
/// known source and names no existing path; otherwise a path inside a
/// known source (`spec/cli.md` §4).
pub fn target(d: &Dispatcher, text: &str) -> Result<String, Failure> {
    let path = Path::new(text);
    if reads_as_ref(text) && !path.exists() {
        return Ok(text.to_owned());
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| Failure::Internal(format!("no current folder: {e}"), None))?
            .join(path)
    };
    d.ref_of_path(&absolute)
        .ok_or_else(|| Failure::Outside(text.to_owned()))
}

/// Whether an argument reads as a Ref: a source id, then `:`.
pub fn reads_as_ref(text: &str) -> bool {
    text.split_once(':').is_some_and(|(id, _)| {
        !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// Calls `method` as `principal`: its result, or its error's `data`.
pub fn call(
    d: &Dispatcher,
    principal: &Principal,
    method: &str,
    params: Value,
) -> Result<Value, Value> {
    call_by(d, principal, Writer::default(), method, params)
}

/// Calls `method` as `principal`, which declares the name and the run of
/// `writer` for history to keep with its writes (`put --by`, `--run`): its
/// result, or its error's `data`, read as [`Dispatcher::values`] reads
/// them.
pub fn call_by(
    d: &Dispatcher,
    principal: &Principal,
    writer: Writer<'_>,
    method: &str,
    params: Value,
) -> Result<Value, Value> {
    let mut ctx = Ctx::background();
    if let Some(name) = writer.by {
        ctx = ctx.declaring(name);
    }
    if let Some(id) = writer.run {
        ctx = ctx.running(id);
    }
    Dispatcher::values(&d.invoke(&ctx, principal, method, &params.to_string()))
}

/// A refusal on standard error: its reason and what it says.
fn refusal(data: &Value) -> String {
    let reason = data["reason"].as_str().unwrap_or("internal");
    let mut extra: Vec<String> = data
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "reason")
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    extra.sort();
    if extra.is_empty() {
        reason.to_owned()
    } else {
        format!("{reason} ({})", extra.join(", "))
    }
}
