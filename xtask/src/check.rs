//! `cargo xtask check`: repository rules the compiler cannot see
//! (`ARCHITECTURE.md` §4, `docs/dependencies.md`).

use crate::metadata::{cargo_metadata, linked, package, packages, workspace_members};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// A check's result: the problems it found, if any.
pub(crate) type Outcome = Result<(), Vec<String>>;

/// A check that found `problems`: passed when there are none.
pub(crate) fn outcome(problems: Vec<String>) -> Outcome {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// The crate whose dependencies and exports are policed.
const CORE: &str = "artidir-core";
/// The only crate that may depend on the async MCP stack and the HTTP
/// server it runs on (decision 30).
const MCP: &str = "artidir-mcp";
const ASYNC_ONLY_IN_MCP: [&str; 4] = ["rmcp", "tokio", "hyper", "hyper-util"];
/// The companion that starts the agents the user enabled, a program of
/// its own (decision 51).
const RUN: &str = "artidir-run";
/// The program that keeps the keys the user named and sends the requests
/// they are bound to, a program of its own (decision 53).
const KEYS: &str = "artidir-keys";
/// The program that runs one read-only statement on one database, a
/// program of its own (decision 61).
const QUERY: &str = "artidir-query";
/// The file that starts [`QUERY`], for a statement the core allowed: the
/// one place in the workspace that names it to start it.
const QUERY_STARTED_IN: &str = "hosts/cli/src/query.rs";
/// The programs that stand apart, with their own sources, the decision
/// that sets them apart, and the workspace's crates each may link: each
/// links none of the others, none of them links it, and no other program
/// of the workspace names it in a string, as one that started it would,
/// but [`QUERY_STARTED_IN`]. `artidir-keys` and `artidir-query` link
/// [`BASE`] alone, never [`FS`] (decision 56).
const APART: [(&str, &str, &str, &[&str]); 3] = [
    (RUN, "run/src", "decision 51", &[BASE, FS]),
    (KEYS, "keys/src", "decision 53", &[BASE]),
    (QUERY, "query/src", "decision 61", &[BASE]),
];
/// Where the workspace's programs keep their sources.
const PROGRAM_SOURCES: [&str; 8] = [
    "base/src",
    "fs/src",
    "core/src",
    "hosts",
    "conformance/runner/src",
    "run/src",
    "keys/src",
    "query/src",
];
/// The crate of pure code the core and the programs that stand apart
/// share, which decides no authority (decision 56): it links nothing of the
/// workspace, and only they link it.
const BASE: &str = "artidir-base";
/// Where its sources are.
const BASE_SOURCES: &str = "base/src";
/// The crate of the secure roots, the core's and the companion's: it opens,
/// lists, walks, and reads, never through a link that leaves a folder, and
/// holds the one module that may allow unsafe code (decision 56). Of the
/// workspace it links [`BASE`] alone, and only [`CORE`] and [`RUN`] link
/// it.
const FS: &str = "artidir-fs";
/// The crates that may link [`FS`].
const FS_LINKERS: [&str; 2] = [CORE, RUN];
/// What its sources never name: the filesystem, a program, the network,
/// the environment (decision 56). A `use std::{…}` that names one of the
/// four modules counts as naming it.
const BASE_REACHES: [&str; 6] = [
    "std::fs",
    "std::process",
    "std::net",
    "std::os::unix::net",
    "std::env",
    "Command::new",
];
/// The modules of [`BASE_SOURCES`] that may name one of [`BASE_REACHES`],
/// each with the one it may name.
const BASE_REACHES_ALLOWED: [(&str, &str); 0] = [];
/// The variables `artidir-keys` reads, all in its `main.rs`
/// (`keys/README.md`): never the path of a program, nor of its folder but
/// through `HOME`.
const KEYS_ENV: [&str; 6] = [
    "HOME",
    "XDG_CONFIG_HOME",
    "ARTIDIR_BY",
    "ARTIDIR_RUN",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
];
/// The files where `artidir-keys` starts a program, once each, by
/// `Command::new(ctx.path(…))`: a keychain's tool, and `curl`.
const KEYS_COMMAND_SITES: [&str; 2] = ["keys/src/store.rs", "keys/src/commands.rs"];
/// The file where `artidir-keys` builds on `CommandExt`, for a process
/// group of `curl`'s own.
const KEYS_COMMAND_EXT: &str = "keys/src/process.rs";
/// The `cfg` forms `artidir-keys` uses, written without spaces: a seam
/// under `cfg(test)` alone, and the system told apart by `target_os`.
const KEYS_CFG: [&str; 4] = [
    "cfg(test)",
    "cfg(target_os=\"linux\")",
    "cfg(not(target_os=\"linux\"))",
    "cfg!(target_os=\"macos\")",
];

/// The modules `artidir-keys`'s library makes public: what `main.rs` and
/// `keys/tests/released.rs` use. The rest, the request's configuration
/// and the start of a program among them, are its own.
const KEYS_PUBLIC: [&str; 4] = ["commands", "context", "problem", "program"];

/// The names each public module makes public, with `pub` alone: its
/// items, its types' fields, and their methods. A new one is a way into
/// the library from outside, and is added here on purpose.
const KEYS_PUBLIC_ITEMS: [(&str, &[&str]); 4] = [
    (
        "commands",
        &["USAGE_TEXT", "Io", "out", "err", "input", "run"],
    ),
    (
        "context",
        &[
            "SystemEnv",
            "home",
            "xdg_config_home",
            "by",
            "run",
            "bus",
            "runtime",
            "stdin_terminal",
            "Context",
            "system",
            "path",
            "folder",
            "send_within",
        ],
    ),
    ("problem", &["USAGE", "CANNOT"]),
    ("program", &["CURL", "SECURITY", "SECRET_TOOL", "Program"]),
];

/// The words between `pub` and the name of what it makes public.
const ITEM_WORDS: [&str; 12] = [
    "const", "async", "fn", "struct", "enum", "static", "mut", "trait", "union", "mod", "type",
    "use",
];

/// What reaches the network from Rust: none of it in `artidir-keys`.
const NETWORK_TEXT: [&str; 9] = [
    "std::net",
    "os::unix::net",
    "rustix::net",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "UnixStream",
    "UnixListener",
    "ToSocketAddrs",
];
/// Crates that carry network or TLS code: `artidir-keys` links none of
/// them, and it links `rustix` without its `net` feature.
const NETWORK_CRATES: [&str; 14] = [
    "socket2",
    "mio",
    "tokio",
    "hyper",
    "h2",
    "reqwest",
    "ureq",
    "rustls",
    "native-tls",
    "openssl",
    "openssl-sys",
    "curl",
    "curl-sys",
    "quinn",
];
/// The modules `artidir-core` may export (`ARCHITECTURE.md` §4), with
/// `limits`, which it takes from [`BASE`] ([`CORE_REEXPORT`]).
const CORE_EXPORTS: [&str; 2] = ["rpc", "report"];
/// The one export `artidir-core` takes from [`BASE`]: its limits, which
/// the core exports as its own (decision 56).
const CORE_REEXPORT: &str = "pub use artidir_base::limits;";
/// The fuzz entry points, the one other export: only `cargo fuzz` builds
/// them.
const FUZZ_EXPORT: &str = "pub mod fuzz;";
/// What `core/src/rpc.rs` may re-export, as `ARCHITECTURE.md` §4 names it:
/// the generated API types; the dispatcher, its configuration, and its
/// notifications; who calls and what a transport mints; the codecs a host
/// carries content and times with, and writes a Ref into a URI with; and
/// the helpers on a native path a host names, not through a source.
const RPC_EXPORTS: &[&str] = &[
    "api::*",
    "Dispatcher",
    "Config",
    "ConfigError",
    "SourceConfig",
    "Response",
    "Notification",
    "Ctx",
    "Principal",
    "PrincipalKind",
    "CliGrants",
    "McpGrants",
    "MintError",
    "AgentSettings",
    "DeviceSettings",
    "DeviceRecord",
    "secret_digest",
    "base64",
    "from_base64",
    "parse_duration_minutes",
    "parse_rfc3339",
    "percent_encode",
    "scaffold",
    "scaffold_check",
    "scaffold_files",
    "adopt_files",
    "ScaffoldError",
    "Style",
    "read_secret",
    "write_secret",
    "SecretError",
];
const FUZZ_CFG: &str = "#[cfg(fuzzing)]";
/// The one place unsafe code may be allowed.
const UNSAFE_ALLOWED_UNDER: &str = "fs/src/sys";
/// The modules that may call `core/fsroot`'s byte reads and writes
/// (`ARCHITECTURE.md` §4): fsroot itself; the store, the only writer in a
/// source; the catalog, which reads manifests; history, diagnostics, and
/// proposals, which keep the machine's own state.
const FS_WRITERS: [&str; 6] = [
    "core/src/fsroot",
    "core/src/store",
    "core/src/catalog",
    "core/src/history",
    "core/src/diag",
    "core/src/proposals",
];
/// `core/fsroot`'s byte reads and writes, as they are called.
const FS_OPERATIONS: [&str; 10] = [
    ".open_file(",
    ".open_file_in(",
    ".create_new(",
    ".create_file(",
    ".create_dir(",
    "create_dir_all(",
    ".remove_file(",
    ".rename_no_replace(",
    ".create_staging(",
    ".remove_staging(",
];
/// The one other write: the default workspace folder, made before it is a
/// source.
const FS_WRITE_EXCEPTIONS: [(&str, &str); 1] =
    [("core/src/rpc/dispatch/sources.rs", "create_dir_all(")];

pub fn run() -> ExitCode {
    let root = workspace_root();
    let metadata = match cargo_metadata(&root, &[]) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("FAIL  cargo metadata: {e}");
            return ExitCode::FAILURE;
        }
    };
    let results = [
        ("core dependencies", core_dependencies(&root, &metadata)),
        (
            "rmcp, tokio, and hyper only in artidir-mcp",
            async_stack_in_mcp_only(&metadata),
        ),
        (
            "artidir-run stands apart",
            apart(&root, &metadata, &APART[0]),
        ),
        (
            "artidir-keys stands apart",
            apart(&root, &metadata, &APART[1]),
        ),
        (
            "artidir-query stands apart",
            apart(&root, &metadata, &APART[2]),
        ),
        (
            "artidir-keys reads, starts, and links",
            keys_sources(&root, &metadata),
        ),
        (
            "artidir-base links nothing and reaches nothing",
            base_apart(&root, &metadata),
        ),
        (
            "artidir-fs links artidir-base alone, and only the core and artidir-run link it",
            fs_apart(&root, &metadata),
        ),
        ("core exports", core_exports(&root)),
        ("unsafe code", unsafe_code(&root)),
        ("fsroot writes", fs_writes(&root)),
        ("workspace lints inherited", lints_inherited(&metadata)),
        ("generated files", generated_files(&root)),
        ("skills", crate::skills::check(&root)),
        ("limits table", limits_table(&root)),
        ("Rust toolchain pins", toolchain_pins(&root)),
        ("kit installs without scripts", kit_install(&root)),
    ];
    let mut failed = false;
    for (name, outcome) in results {
        match outcome {
            Ok(()) => println!("ok    {name}"),
            Err(problems) => {
                failed = true;
                println!("FAIL  {name}");
                for p in problems {
                    println!("      - {p}");
                }
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

pub fn workspace_root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
}

/// Crates `artidir-core` may use, and development tools, from the Rust table
/// of `docs/dependencies.md`.
pub struct Allowlists {
    pub core: BTreeSet<String>,
    pub dev_tools: BTreeSet<String>,
}

/// Backticked names in `text` before any parenthesis.
fn backticked(text: &str) -> Vec<String> {
    let head = text.split('(').next().unwrap_or("");
    head.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn allowlists(dependencies_md: &str) -> Allowlists {
    let mut core = BTreeSet::new();
    let mut dev_tools = BTreeSet::new();
    let mut in_rust = false;
    for line in dependencies_md.lines() {
        if line.starts_with("## ") {
            in_rust = line.starts_with("## Rust");
            continue;
        }
        if !in_rust {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Development tools:") {
            for part in rest.split(',') {
                dev_tools.extend(backticked(part));
            }
        } else if line.starts_with("| `") {
            let cells: Vec<&str> = line.split('|').collect();
            if cells.len() > 2 && (cells[2].contains(CORE) || cells[2].contains("core/")) {
                core.extend(backticked(cells[1]));
            }
        }
    }
    Allowlists { core, dev_tools }
}

pub fn check_core_dependencies(metadata: &Value, lists: &Allowlists) -> Outcome {
    let Some(core) = package(metadata, CORE) else {
        return Err(vec![format!("{CORE} is not a workspace member")]);
    };
    let mut problems = Vec::new();
    for dep in core["dependencies"].as_array().into_iter().flatten() {
        let name = dep["name"].as_str().unwrap_or("?");
        let allowed = match dep["kind"].as_str() {
            Some("dev") => {
                lists.core.contains(name) || lists.dev_tools.contains(name) || name == FS
            }
            _ => lists.core.contains(name) || name == BASE || name == FS,
        };
        if !allowed {
            problems.push(format!(
                "{CORE} depends on `{name}`, which docs/dependencies.md does not allow (enter it in docs/decisions.md first)"
            ));
        }
    }
    outcome(problems)
}

fn core_dependencies(root: &Path, metadata: &Value) -> Outcome {
    let md =
        fs::read_to_string(root.join("docs/dependencies.md")).map_err(|e| vec![e.to_string()])?;
    check_core_dependencies(metadata, &allowlists(&md))
}

pub fn async_stack_in_mcp_only(metadata: &Value) -> Outcome {
    let members = workspace_members(metadata);
    let mut problems = Vec::new();
    for pkg in packages(metadata) {
        let (Some(id), Some(name)) = (pkg["id"].as_str(), pkg["name"].as_str()) else {
            continue;
        };
        if !members.contains(id) || name == MCP {
            continue;
        }
        for dep in pkg["dependencies"].as_array().into_iter().flatten() {
            let dep_name = dep["name"].as_str().unwrap_or("");
            if ASYNC_ONLY_IN_MCP.contains(&dep_name) {
                problems.push(format!("{name} depends on `{dep_name}`; only {MCP} may"));
            }
        }
    }
    // The core must not reach the async stack even transitively.
    if let Some(core_id) = package(metadata, CORE).and_then(|p| p["id"].as_str()) {
        let names: BTreeMap<&str, &str> = packages(metadata)
            .into_iter()
            .filter_map(|p| Some((p["id"].as_str()?, p["name"].as_str()?)))
            .collect();
        let reached: BTreeSet<&str> = linked(metadata, core_id)
            .iter()
            .filter_map(|id| names.get(id.as_str()).copied())
            .collect();
        for name in reached {
            if ASYNC_ONLY_IN_MCP.contains(&name) {
                problems.push(format!("{CORE} reaches `{name}` through its dependencies"));
            }
        }
    }
    outcome(problems)
}

/// The crates `program` may use: the rows of the Rust table of
/// `docs/dependencies.md` whose "Used by" column names it.
pub fn program_allowlist(dependencies_md: &str, program: &str) -> BTreeSet<String> {
    let mut allowed = BTreeSet::new();
    let mut in_rust = false;
    for line in dependencies_md.lines() {
        if line.starts_with("## ") {
            in_rust = line.starts_with("## Rust");
        } else if in_rust && line.starts_with("| `") {
            let cells: Vec<&str> = line.split('|').collect();
            if cells.len() > 2 && cells[2].contains(&format!("`{program}`")) {
                allowed.extend(backticked(cells[1]));
            }
        }
    }
    allowed
}

/// The names of the workspace's members.
fn member_names(metadata: &Value) -> BTreeSet<&str> {
    let members = workspace_members(metadata);
    packages(metadata)
        .into_iter()
        .filter(|p| p["id"].as_str().is_some_and(|id| members.contains(id)))
        .filter_map(|p| p["name"].as_str())
        .collect()
}

/// `program` links none of the workspace's crates but `links`, and none of
/// them depends on it, in any kind; it uses only the crates
/// `docs/dependencies.md` names for it (`decision` sets it apart).
pub fn check_apart(
    metadata: &Value,
    (program, decision, links): (&str, &str, &[&str]),
    allowed: &BTreeSet<String>,
) -> Outcome {
    let Some(pkg) = package(metadata, program) else {
        return Err(vec![format!("{program} is not a workspace member")]);
    };
    let members = workspace_members(metadata);
    let member_names = member_names(metadata);
    let mut problems = Vec::new();
    for dep in pkg["dependencies"].as_array().into_iter().flatten() {
        let name = dep["name"].as_str().unwrap_or("?");
        if links.contains(&name) {
            continue;
        }
        if member_names.contains(name) {
            problems.push(format!(
                "{program} depends on the workspace's `{name}`; it is a program of its own ({decision}), \
                 and links only {} of the workspace (decision 56)",
                links.join(" and ")
            ));
        } else if !allowed.contains(name) {
            problems.push(format!(
                "{program} depends on `{name}`, which docs/dependencies.md does not name for it"
            ));
        }
    }
    for other in packages(metadata) {
        let (Some(id), Some(name)) = (other["id"].as_str(), other["name"].as_str()) else {
            continue;
        };
        if !members.contains(id) || name == program {
            continue;
        }
        if other["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|d| d["name"] == program)
        {
            problems.push(format!(
                "{name} depends on {program}; nothing in the workspace may"
            ));
        }
    }
    outcome(problems)
}

/// Lines of `files` that name `program` in a string, as a program that
/// started it would: `(path, line)`.
pub fn started_in(files: &[(String, String)], program: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (rel, text) in files {
        for (n, line) in text.lines().enumerate() {
            if line.contains(&format!("\"{program}")) {
                problems.push(format!(
                    "{rel}:{}: names {program}; no other program of the workspace starts it",
                    n + 1
                ));
            }
        }
    }
    problems
}

/// The Rust sources under `dirs`, as paths from `root` with their text. A
/// host's tests are left out: they may name a program; its sources may not.
fn program_files(root: &Path, dirs: &[&str], problems: &mut Vec<String>) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    for dir in dirs {
        rust_files(&root.join(dir), &mut paths);
    }
    let mut files = Vec::new();
    for path in paths {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if rel.starts_with("hosts/") && !rel.split('/').nth(2).is_some_and(|d| d == "src") {
            continue;
        }
        match fs::read_to_string(&path) {
            Ok(text) => files.push((rel, text)),
            Err(e) => problems.push(format!("{rel}: {e}")),
        }
    }
    files
}

fn apart(
    root: &Path,
    metadata: &Value,
    (program, own, decision, links): &(&str, &str, &str, &[&str]),
) -> Outcome {
    let md =
        fs::read_to_string(root.join("docs/dependencies.md")).map_err(|e| vec![e.to_string()])?;
    let mut problems = check_apart(
        metadata,
        (program, decision, links),
        &program_allowlist(&md, program),
    )
    .err()
    .unwrap_or_default();
    let others: Vec<&str> = PROGRAM_SOURCES
        .iter()
        .copied()
        .filter(|d| d != own)
        .collect();
    let mut files = program_files(root, &others, &mut problems);
    files.retain(|(rel, _)| *program != QUERY || rel != QUERY_STARTED_IN);
    problems.extend(started_in(&files, program));
    outcome(problems)
}

/// The crates of the workspace that link [`BASE`]: [`CORE`], [`FS`], and
/// the programs of [`APART`].
fn base_linkers() -> Vec<&'static str> {
    [CORE, FS]
        .into_iter()
        .chain(APART.iter().map(|(program, _, _, _)| *program))
        .collect()
}

/// [`BASE`] links none of the workspace's crates, in any kind, and uses
/// only the crates `docs/dependencies.md` names for it, and in its tests
/// the development tools; of the workspace, only [`CORE`], [`FS`], and the
/// programs of [`APART`] depend on it (decision 56).
pub fn check_base(
    metadata: &Value,
    allowed: &BTreeSet<String>,
    dev_tools: &BTreeSet<String>,
) -> Outcome {
    check_shared(metadata, (BASE, &[], &base_linkers()), allowed, dev_tools)
}

/// [`FS`] links [`BASE`] alone of the workspace, and uses only the crates
/// `docs/dependencies.md` names for it, and in its tests the development
/// tools; of the workspace, only [`FS_LINKERS`] depend on it (decision 56).
pub fn check_fs(
    metadata: &Value,
    allowed: &BTreeSet<String>,
    dev_tools: &BTreeSet<String>,
) -> Outcome {
    check_shared(metadata, (FS, &[BASE], &FS_LINKERS), allowed, dev_tools)
}

/// `krate` links none of the workspace's crates but `links`, in any kind,
/// and uses only the crates `docs/dependencies.md` names for it, and in
/// its tests the development tools; of the workspace, only `linkers`
/// depend on it.
fn check_shared(
    metadata: &Value,
    (krate, links, linkers): (&str, &[&str], &[&str]),
    allowed: &BTreeSet<String>,
    dev_tools: &BTreeSet<String>,
) -> Outcome {
    let Some(pkg) = package(metadata, krate) else {
        return Err(vec![format!("{krate} is not a workspace member")]);
    };
    let members = workspace_members(metadata);
    let member_names = member_names(metadata);
    let mut problems = Vec::new();
    for dep in pkg["dependencies"].as_array().into_iter().flatten() {
        let name = dep["name"].as_str().unwrap_or("?");
        let dev = dep["kind"].as_str() == Some("dev");
        if links.contains(&name) {
            continue;
        }
        if member_names.contains(name) {
            let linked = if links.is_empty() {
                "nothing".to_owned()
            } else {
                links.join(" and ")
            };
            problems.push(format!(
                "{krate} depends on the workspace's `{name}`; it links {linked} of the workspace (decision 56)"
            ));
        } else if !allowed.contains(name) && !(dev && dev_tools.contains(name)) {
            problems.push(format!(
                "{krate} depends on `{name}`, which docs/dependencies.md does not name for it"
            ));
        }
    }
    for other in packages(metadata) {
        let (Some(id), Some(name)) = (other["id"].as_str(), other["name"].as_str()) else {
            continue;
        };
        if !members.contains(id) || name == krate || linkers.contains(&name) {
            continue;
        }
        if other["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|d| d["name"] == krate)
        {
            problems.push(format!(
                "{name} depends on {krate}; only {} may (decision 56)",
                linkers.join(", ")
            ));
        }
    }
    outcome(problems)
}

/// Each line of `files`, [`BASE`]'s sources, that names one of
/// [`BASE_REACHES`] outside the module [`BASE_REACHES_ALLOWED`] lets name
/// it, as `path:line`. Comment lines are skipped. A tripwire, not a proof.
pub fn base_reaches(files: &[(String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    for (rel, text) in files {
        let allowed = |reach: &str| {
            BASE_REACHES_ALLOWED.iter().any(|(module, r)| {
                *r == reach
                    && (rel == &format!("{module}.rs") || rel.starts_with(&format!("{module}/")))
            })
        };
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            let mut named: Vec<&str> = BASE_REACHES
                .iter()
                .copied()
                .filter(|reach| code.contains(reach))
                .collect();
            if let Some((_, group)) = code.split_once("std::{") {
                let group = group.split('}').next().unwrap_or("");
                for module in group
                    .split(',')
                    .map(|m| m.trim().split("::").next().unwrap_or(""))
                {
                    if let Some(reach) = BASE_REACHES
                        .iter()
                        .find(|r| r.strip_prefix("std::") == Some(module))
                    {
                        named.push(reach);
                    }
                }
            }
            for reach in named {
                if !allowed(reach) {
                    problems.push(format!(
                        "{rel}:{}: names `{reach}`; {BASE} reaches no file, program, network, or environment (decision 56)",
                        n + 1
                    ));
                }
            }
        }
    }
    problems
}

fn fs_apart(root: &Path, metadata: &Value) -> Outcome {
    let md =
        fs::read_to_string(root.join("docs/dependencies.md")).map_err(|e| vec![e.to_string()])?;
    let lists = allowlists(&md);
    check_fs(metadata, &program_allowlist(&md, FS), &lists.dev_tools)
}

fn base_apart(root: &Path, metadata: &Value) -> Outcome {
    let md =
        fs::read_to_string(root.join("docs/dependencies.md")).map_err(|e| vec![e.to_string()])?;
    let lists = allowlists(&md);
    let mut problems = check_base(metadata, &program_allowlist(&md, BASE), &lists.dev_tools)
        .err()
        .unwrap_or_default();
    let files = program_files(root, &[BASE_SOURCES], &mut problems);
    problems.extend(base_reaches(&files));
    outcome(problems)
}

/// What `artidir-keys`'s sources do of the system, read as tokens, its
/// tests left out (`keys/src/tests/`, which `mod tests` brings in only
/// under `cfg(test)`, as this check requires). A tripwire, not a proof: it
/// catches the plain ways, renamed or spaced out, to do what the program
/// must not, and a reviewer reads the rest.
///
/// - The environment only in `main.rs`, and only as
///   `std::env::var_os("<a variable of KEYS_ENV>")` or
///   `std::env::args_os()`; elsewhere, `env!("CARGO_PKG_VERSION")` alone.
/// - A program started only by `Command::new(ctx.path(…))`, which names
///   the system's path in every build but a test's, once in each file of
///   [`KEYS_COMMAND_SITES`]; `Command` otherwise only imported or as a
///   type, and `CommandExt` only in [`KEYS_COMMAND_EXT`].
/// - No `cfg` but those of [`KEYS_CFG`]; `mod tests` under `cfg(test)`; no
///   `#[path]` module and no `include!`, which could bring a test's file
///   into a release; nothing imported under another name.
/// - Its library's public modules only those of [`KEYS_PUBLIC`], each
///   making public only the names [`KEYS_PUBLIC_ITEMS`] gives it; no
///   `pub use` and no `pub type`, and no macro of its own. A public
///   function's body is not read.
/// - No `unsafe` and no `extern`, and no name of the lint that refuses
///   unsafe code, so no attribute allows it, however it is laid out.
/// - Nothing that reaches the network.
pub fn check_keys_sources(files: &[(String, String)]) -> Vec<String> {
    let mut problems = Vec::new();
    for (rel, text) in files {
        if rel.starts_with("keys/src/tests/") {
            continue;
        }
        problems.extend(keys_token_problems(rel, text));
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            let at = format!("{rel}:{}", n + 1);
            for word in NETWORK_TEXT {
                if code.contains(word) {
                    problems.push(format!(
                        "{at}: names {word}; artidir-keys reaches no network itself"
                    ));
                }
            }
        }
    }
    problems
}

/// A token of Rust source as [`check_keys_sources`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    /// A string's text between its quotes, as written; a character
    /// literal's too.
    Literal(String),
    Punct(String),
}

impl Token {
    fn is(&self, text: &str) -> bool {
        matches!(self, Token::Ident(t) | Token::Punct(t) if t == text)
    }

    fn shown(&self) -> String {
        match self {
            Token::Ident(t) | Token::Punct(t) => t.clone(),
            Token::Literal(t) => format!("\"{t}\""),
        }
    }
}

/// The tokens of `text`, each with its line: comments left out, a string or
/// character literal one token, `::` and `->` one each. Read roughly,
/// enough for a tripwire.
fn rust_tokens(text: &str) -> Vec<(usize, Token)> {
    let c: Vec<char> = text.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let mut out = Vec::new();
    let (mut i, mut line) = (0, 1);
    // The end of a quoted literal opened at `open`, past its closing quote.
    let quoted = |open: usize, quote: char, line: &mut usize| {
        let mut j = open + 1;
        while j < c.len() && c[j] != quote {
            if c[j] == '\\' {
                j += 1;
            }
            if c.get(j) == Some(&'\n') {
                *line += 1;
            }
            j += 1;
        }
        j + 1
    };
    while i < c.len() {
        let ch = c[i];
        if ch == '\n' {
            line += 1;
            i += 1;
        } else if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && at(i + 1) == '/' {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && at(i + 1) == '*' {
            let mut depth = 0;
            while i < c.len() {
                if c[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if c[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
        } else if ch == 'r' && at(i + 1) == '#' && (at(i + 2).is_alphabetic() || at(i + 2) == '_') {
            // A raw identifier, `r#name`, is `name`.
            let start = i + 2;
            i = start;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push((line, Token::Ident(c[start..i].iter().collect())));
        } else if (ch == 'r' || ((ch == 'b' || ch == 'c') && at(i + 1) == 'r')) && {
            let mut j = i + if ch == 'r' { 1 } else { 2 };
            while at(j) == '#' {
                j += 1;
            }
            at(j) == '"'
        } {
            let mut j = i + if ch == 'r' { 1 } else { 2 };
            let mut hashes = 0;
            while at(j) == '#' {
                hashes += 1;
                j += 1;
            }
            let start = j + 1;
            let mut k = start;
            let end = loop {
                if k >= c.len() {
                    break c.len();
                }
                if c[k] == '"' && (1..=hashes).all(|h| at(k + h) == '#') {
                    break k;
                }
                if c[k] == '\n' {
                    line += 1;
                }
                k += 1;
            };
            out.push((
                line,
                Token::Literal(c[start..end.min(c.len())].iter().collect()),
            ));
            i = end + 1 + hashes;
        } else if ch == '"' || ((ch == 'b' || ch == 'c') && at(i + 1) == '"') {
            let open = if ch == '"' { i } else { i + 1 };
            let first = line;
            let end = quoted(open, '"', &mut line);
            let text: String = c[open + 1..(end - 1).min(c.len())].iter().collect();
            out.push((first, Token::Literal(text)));
            i = end;
        } else if ch == '\'' || (ch == 'b' && at(i + 1) == '\'') {
            let open = if ch == 'b' { i + 1 } else { i };
            if at(open + 1) == '\\' || at(open + 2) == '\'' {
                let end = quoted(open, '\'', &mut line);
                let text: String = c[open + 1..(end - 1).min(c.len())].iter().collect();
                out.push((line, Token::Literal(text)));
                i = end;
            } else {
                // A lifetime: its name follows as an identifier.
                out.push((line, Token::Punct("'".into())));
                i = open + 1;
            }
        } else if ch.is_alphanumeric() || ch == '_' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push((line, Token::Ident(c[start..i].iter().collect())));
        } else if (ch == ':' && at(i + 1) == ':') || (ch == '-' && at(i + 1) == '>') {
            out.push((line, Token::Punct(c[i..i + 2].iter().collect())));
            i += 2;
        } else {
            out.push((line, Token::Punct(ch.to_string())));
            i += 1;
        }
    }
    out
}

/// What [`check_keys_sources`] finds in one file's tokens.
fn keys_token_problems(rel: &str, text: &str) -> Vec<String> {
    let toks = rust_tokens(text);
    let tok = |i: usize| toks.get(i).map(|(_, t)| t);
    let is = |i: Option<usize>, text: &str| i.and_then(tok).is_some_and(|t| t.is(text));
    let literal = |i: usize| match tok(i) {
        Some(Token::Literal(t)) => Some(t.as_str()),
        _ => None,
    };
    let mut problems = Vec::new();
    let mut in_use = false;
    let mut sites = 0;
    for (i, (line, token)) in toks.iter().enumerate() {
        let at = format!("{rel}:{line}");
        let before = i.checked_sub(1);
        let before2 = i.checked_sub(2);
        let Token::Ident(word) = token else {
            if token.is(";") {
                in_use = false;
            }
            continue;
        };
        let public = is(before, "pub");
        let public_items = KEYS_PUBLIC_ITEMS
            .iter()
            .find(|(m, _)| rel == format!("keys/src/{m}.rs"))
            .map(|(_, items)| *items);
        match word.as_str() {
            "unsafe" | "extern" => problems.push(format!(
                "{at}: {word}; artidir-keys has no unsafe code and calls no foreign function"
            )),
            w if w.contains("unsafe") => problems.push(format!(
                "{at}: names {w}; the lint that refuses unsafe code is never allowed in artidir-keys"
            )),
            "pub" if !is(Some(i + 1), "(") => {
                if let Some(items) = public_items {
                    let name = toks[i + 1..]
                        .iter()
                        .map_while(|(_, t)| match t {
                            Token::Ident(w) => Some(w.as_str()),
                            _ => None,
                        })
                        .find(|w| !ITEM_WORDS.contains(w));
                    if !name.is_some_and(|n| items.contains(&n)) {
                        problems.push(format!(
                            "{at}: makes {} public; {rel} makes public only {}",
                            name.unwrap_or("something unnamed"),
                            items.join(", ")
                        ));
                    }
                }
            }
            "use" if public => problems.push(format!(
                "{at}: pub use; artidir-keys's library makes public only its modules {}",
                KEYS_PUBLIC.join(", ")
            )),
            "mod"
                if public
                    && rel == "keys/src/lib.rs"
                    && !toks.get(i + 1).is_some_and(|(_, t)| {
                        KEYS_PUBLIC.iter().any(|m| t.is(m))
                    }) =>
            {
                problems.push(format!(
                    "{at}: a public module the binary does not use; artidir-keys's library makes public only {}",
                    KEYS_PUBLIC.join(", ")
                ));
            }
            "use" => in_use = true,
            "as" if in_use => problems.push(format!(
                "{at}: imports a name under another; artidir-keys reads and starts things by their own names"
            )),
            // A binding, a field, or `Command::env` is no read: only
            // `env` as a path's segment, imported, or a macro.
            "env"
                if !(in_use
                    || is(before, "::")
                    || is(Some(i + 1), "::")
                    || is(Some(i + 1), "!")) => {}
            "env" => {
                let version = is(Some(i + 1), "!")
                    && is(Some(i + 2), "(")
                    && literal(i + 3) == Some("CARGO_PKG_VERSION")
                    && is(Some(i + 4), ")");
                let read = rel == "keys/src/main.rs"
                    && is(before2, "std")
                    && is(before, "::")
                    && is(Some(i + 1), "::")
                    && ((is(Some(i + 2), "var_os")
                        && is(Some(i + 3), "(")
                        && literal(i + 4).is_some_and(|n| KEYS_ENV.contains(&n))
                        && is(Some(i + 5), ")"))
                        || (is(Some(i + 2), "args_os")
                            && is(Some(i + 3), "(")
                            && is(Some(i + 4), ")")));
                if !version && !read {
                    problems.push(format!(
                        "{at}: reaches the environment; artidir-keys reads only std::env::var_os of {} and std::env::args_os(), in main.rs",
                        KEYS_ENV.join(", ")
                    ));
                }
            }
            "option_env" => problems.push(format!(
                "{at}: reads the build's environment; artidir-keys reads only env!(\"CARGO_PKG_VERSION\")"
            )),
            "Command" if is(Some(i + 1), "::") => {
                let start = ["new", "(", "ctx", ".", "path", "("]
                    .iter()
                    .enumerate()
                    .all(|(k, t)| is(Some(i + 2 + k), t));
                if start && KEYS_COMMAND_SITES.contains(&rel) {
                    sites += 1;
                    if sites > 1 {
                        problems.push(format!(
                            "{at}: starts a program a second time in {rel}; artidir-keys starts one at each of {}",
                            KEYS_COMMAND_SITES.join(" and ")
                        ));
                    }
                } else {
                    problems.push(format!(
                        "{at}: starts a program other than by Command::new(ctx.path(…)) in {}",
                        KEYS_COMMAND_SITES.join(" or ")
                    ));
                }
            }
            "Command" => {
                let (from, to): (&[&str], &[&str]) = if in_use {
                    (&["::", "{", ","], &[",", "}", ";"])
                } else {
                    (&[":", ","], &[",", ")"])
                };
                if !from.iter().any(|t| is(before, t)) || !to.iter().any(|t| is(Some(i + 1), t)) {
                    problems.push(format!(
                        "{at}: names Command other than to import it, as a type, or as Command::new(ctx.path(…))"
                    ));
                }
            }
            "CommandExt" if !(rel == KEYS_COMMAND_EXT && in_use) => problems.push(format!(
                "{at}: names CommandExt; artidir-keys uses it only in {KEYS_COMMAND_EXT}"
            )),
            "macro_rules" => problems.push(format!(
                "{at}: defines a macro; what it expands to is not read by this check"
            )),
            "type" if public => problems.push(format!(
                "{at}: pub type; artidir-keys's library makes public only its modules {}, and re-exports nothing",
                KEYS_PUBLIC.join(", ")
            )),
            "include" if is(Some(i + 1), "!") => problems.push(format!(
                "{at}: includes a file's text as code; a test's file could come into a release"
            )),
            "path" if is(before, "[") && (is(before2, "#") || is(before2, "!")) => {
                problems.push(format!(
                    "{at}: places a module by #[path]; a test's file could come into a release"
                ));
            }
            "cfg" => {
                let mut shown = String::new();
                let mut depth = 0;
                for (_, t) in &toks[i..] {
                    shown.push_str(&t.shown());
                    if t.is("(") {
                        depth += 1;
                    } else if t.is(")") {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    } else if depth == 0 && !t.is("cfg") && !t.is("!") {
                        break;
                    }
                }
                if !KEYS_CFG.contains(&shown.as_str()) {
                    problems.push(format!(
                        "{at}: {shown}; artidir-keys uses only {}",
                        KEYS_CFG.join(", ")
                    ));
                }
            }
            w if w.starts_with("cfg") => problems.push(format!(
                "{at}: {w}; artidir-keys uses only {}",
                KEYS_CFG.join(", ")
            )),
            "mod" if is(Some(i + 1), "tests") => {
                // Back over the module's visibility, then over each
                // attribute right before it.
                let mut j = i;
                while j > 0
                    && ["pub", "crate", "super", "in", "self", "(", ")"]
                        .iter()
                        .any(|t| is(Some(j - 1), t))
                {
                    j -= 1;
                }
                let mut test_only = false;
                while j > 0 && is(Some(j - 1), "]") {
                    let close = j - 1;
                    let mut open = close;
                    let mut depth = 0;
                    loop {
                        if is(Some(open), "]") {
                            depth += 1;
                        } else if is(Some(open), "[") {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        if open == 0 {
                            break;
                        }
                        open -= 1;
                    }
                    let inner: String = toks[open + 1..close].iter().map(|(_, t)| t.shown()).collect();
                    test_only |= inner == "cfg(test)";
                    if open == 0 || !is(Some(open - 1), "#") {
                        break;
                    }
                    j = open - 1;
                }
                if !test_only {
                    problems.push(format!(
                        "{at}: mod tests without #[cfg(test)]; its files are left out of these checks only because a release has none of them"
                    ));
                }
            }
            _ => {}
        }
    }
    problems
}

/// `artidir-keys` links no crate of [`NETWORK_CRATES`], and `rustix` only
/// without its `net` feature, as the whole workspace resolves it.
pub fn check_keys_links(metadata: &Value) -> Outcome {
    let Some(id) = package(metadata, KEYS).and_then(|p| p["id"].as_str()) else {
        return Err(vec![format!("{KEYS} is not a workspace member")]);
    };
    let names: BTreeMap<&str, &str> = packages(metadata)
        .into_iter()
        .filter_map(|p| Some((p["id"].as_str()?, p["name"].as_str()?)))
        .collect();
    let reached = linked(metadata, id);
    let mut problems = Vec::new();
    if package(metadata, KEYS)
        .and_then(|p| p["features"].as_object())
        .is_some_and(|features| !features.is_empty())
    {
        problems.push(format!(
            "{KEYS} declares features: one could keep a seam in a release build"
        ));
    }
    if package(metadata, KEYS)
        .and_then(|p| p["targets"].as_array())
        .into_iter()
        .flatten()
        .any(|t| {
            t["kind"]
                .as_array()
                .is_some_and(|k| k.iter().any(|k| k == "custom-build"))
        })
    {
        problems.push(format!(
            "{KEYS} has a build script: it runs as the build does and sets what cfg it likes"
        ));
    }
    for linked_id in &reached {
        let name = names.get(linked_id.as_str()).copied().unwrap_or("?");
        if NETWORK_CRATES.contains(&name) {
            problems.push(format!("{KEYS} links `{name}`, which carries network code"));
        }
        if name == FS {
            problems.push(format!(
                "{KEYS} links `{FS}`; it links {BASE} alone of the workspace (decision 56)"
            ));
        }
    }
    for node in metadata["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let Some(node_id) = node["id"].as_str() else {
            continue;
        };
        if names.get(node_id) == Some(&"rustix")
            && reached.contains(node_id)
            && node["features"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|f| f == "net")
        {
            problems.push(format!(
                "{KEYS} links rustix with its `net` feature; no crate of the workspace may enable it"
            ));
        }
    }
    outcome(problems)
}

/// `keys/Cargo.toml`, read as text: no `[features]` table and no `build`
/// key. A feature could keep a seam in a release build, and a build script
/// runs as the build does and sets what `cfg` it likes; `cargo metadata`
/// is held to the same by [`check_keys_links`].
pub fn check_keys_manifest(text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut table = String::new();
    for (n, line) in text.lines().enumerate() {
        let code = line.split('#').next().unwrap_or("").trim();
        if let Some(name) = code.strip_prefix('[').and_then(|c| c.strip_suffix(']')) {
            table = name.trim().to_owned();
            if table == "features" || table.starts_with("features.") {
                problems.push(format!(
                    "keys/Cargo.toml:{}: a [features] table; a feature could keep a seam in a release build",
                    n + 1
                ));
            }
        } else if table == "package" && code.split('=').next().is_some_and(|k| k.trim() == "build")
        {
            problems.push(format!(
                "keys/Cargo.toml:{}: a build script; artidir-keys has none",
                n + 1
            ));
        }
    }
    problems
}

fn keys_sources(root: &Path, metadata: &Value) -> Outcome {
    let mut problems = check_keys_links(metadata).err().unwrap_or_default();
    match fs::read_to_string(root.join("keys/Cargo.toml")) {
        Ok(text) => problems.extend(check_keys_manifest(&text)),
        Err(e) => problems.push(format!("keys/Cargo.toml: {e}")),
    }
    if root.join("keys/build.rs").exists() {
        problems.push("keys/build.rs: artidir-keys has no build script".into());
    }
    let files = program_files(root, &["keys/src"], &mut problems);
    if files.is_empty() {
        problems.push("keys/src holds no source".into());
    }
    problems.extend(check_keys_sources(&files));
    outcome(problems)
}

/// Splits the outer attributes that open a trimmed line from the item that
/// follows them. An attribute that continues on the next line stays in the
/// item, which then does not start with `pub`.
fn split_attributes(mut line: &str) -> (Vec<&str>, &str) {
    let mut attributes = Vec::new();
    while line.starts_with("#[") {
        let mut depth = 0usize;
        let end = line.char_indices().find_map(|(i, c)| {
            match c {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
            None
        });
        let Some(end) = end else {
            break;
        };
        attributes.push(&line[..=end]);
        line = line[end + 1..].trim_start();
    }
    (attributes, line)
}

pub fn check_core_exports(lib_rs: &str) -> Outcome {
    let mut problems = Vec::new();
    let mut pending: Vec<&str> = Vec::new();
    for line in lib_rs.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        let (attributes, item) = split_attributes(line);
        pending.extend(attributes);
        if item.is_empty() {
            continue;
        }
        let attributes = std::mem::take(&mut pending);
        if !item.starts_with("pub ") {
            continue;
        }
        let allowed = CORE_EXPORTS.iter().any(|m| item == format!("pub mod {m};"))
            || item == CORE_REEXPORT
            || (item == FUZZ_EXPORT && attributes.contains(&FUZZ_CFG));
        if !allowed {
            problems.push(format!(
                "core/src/lib.rs exports `{item}`; only {CORE_EXPORTS:?}, `{CORE_REEXPORT}`, \
                 and `{FUZZ_EXPORT}` under `{FUZZ_CFG}`, may be public"
            ));
        }
    }
    outcome(problems)
}

/// Holds `core/src/rpc.rs` to re-exporting what `RPC_EXPORTS` lists: its
/// only public items are `pub use` statements, each read whole, however
/// many lines it takes.
pub fn check_rpc_exports(rpc_rs: &str) -> Outcome {
    let mut problems = Vec::new();
    let mut statement = String::new();
    for line in rpc_rs.lines().map(str::trim) {
        if line.starts_with("//") {
            continue;
        }
        let (_, item) = split_attributes(line);
        if statement.is_empty() {
            if !item.starts_with("pub ") {
                continue;
            }
            if !item.starts_with("pub use ") {
                problems.push(format!(
                    "core/src/rpc.rs makes `{item}` public; it may only re-export, \
                     with `pub use`, what ARCHITECTURE.md §4 names"
                ));
                continue;
            }
        }
        statement.push_str(item);
        statement.push(' ');
        if !item.ends_with(';') {
            continue;
        }
        let used = std::mem::take(&mut statement);
        match exported_names(&used) {
            Some(names) => {
                for name in names {
                    if !RPC_EXPORTS.contains(&name.as_str()) {
                        problems.push(format!(
                            "core/src/rpc.rs exports `{name}`, which ARCHITECTURE.md §4 \
                             does not name: name it there and in RPC_EXPORTS, or keep it \
                             private"
                        ));
                    }
                }
            }
            None => problems.push(format!(
                "core/src/rpc.rs: `{}` is a re-export this check cannot read",
                used.trim()
            )),
        }
    }
    outcome(problems)
}

/// The names a `pub use` statement makes public: `a::b::C` gives `C`,
/// `a::{B, c}` gives `B` and `c`, and a glob keeps its path, `api::*`.
/// None for a shape it does not read: a rename, or braces within braces.
fn exported_names(statement: &str) -> Option<Vec<String>> {
    let path = statement
        .trim()
        .strip_prefix("pub use ")?
        .strip_suffix(';')?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if path.contains(" as ") {
        return None;
    }
    if let Some((_, list)) = path.split_once("::{") {
        let list = list.strip_suffix('}')?;
        if list.contains(['{', '}']) {
            return None;
        }
        return Some(
            list.split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect(),
        );
    }
    if path.ends_with("::*") {
        return Some(vec![path]);
    }
    Some(vec![path.rsplit("::").next()?.to_owned()])
}

fn core_exports(root: &Path) -> Outcome {
    let read = |rel: &str| fs::read_to_string(root.join(rel)).map_err(|e| vec![e.to_string()]);
    let mut problems = Vec::new();
    for outcome in [
        check_core_exports(&read("core/src/lib.rs")?),
        check_rpc_exports(&read("core/src/rpc.rs")?),
    ] {
        if let Err(found) = outcome {
            problems.extend(found);
        }
    }
    outcome(problems)
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    tree_files(dir, &|name| name.ends_with(".rs"), out);
}

/// The files under `dir` whose name `keep` takes, in a fixed order. Build
/// output (cargo's, and Python's beside a script it imported), installed
/// packages, and hidden folders are not walked.
fn tree_files(dir: &Path, keep: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.is_dir() {
            if !["target", "node_modules", "__pycache__"].contains(&name) && !name.starts_with('.')
            {
                tree_files(&path, keep, out);
            }
        } else if keep(name) {
            out.push(path);
        }
    }
}

/// Lines that allow or expect the `unsafe_code` lint.
pub fn unsafe_allowances(source: &str) -> Vec<usize> {
    let lint = ["unsafe", "_code"].concat();
    source
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains(&lint) && (l.contains("allow(") || l.contains("expect(")))
        .map(|(i, _)| i + 1)
        .collect()
}

/// Every Rust file in the repository, a workspace member's or not; a file
/// that cannot be read is a problem, not a pass.
fn unsafe_code(root: &Path) -> Outcome {
    let mut files = Vec::new();
    rust_files(root, &mut files);
    let mut problems = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        if rel.starts_with(UNSAFE_ALLOWED_UNDER) {
            continue;
        }
        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(e) => {
                problems.push(format!("{rel}: {e}"));
                continue;
            }
        };
        for line in unsafe_allowances(&source) {
            problems.push(format!(
                "{rel}:{line} allows unsafe code; only {UNSAFE_ALLOWED_UNDER} may"
            ));
        }
    }
    outcome(problems)
}

/// Only the modules of [`FS_WRITERS`] call `core/fsroot`'s byte reads and
/// writes; every other module opens roots, stats, lists, and watches
/// (`ARCHITECTURE.md` §4). Test-only modules ship nothing and are skipped.
fn fs_writes(root: &Path) -> Outcome {
    let mut paths = Vec::new();
    rust_files(&root.join("core/src"), &mut paths);
    let mut files: Vec<(String, String)> = Vec::new();
    let mut unread = Vec::new();
    for path in &paths {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        match fs::read_to_string(path) {
            Ok(text) => files.push((rel, text)),
            Err(e) => unread.push(format!("{rel}: {e}")),
        }
    }
    let mut problems = fs_writes_outside(&files);
    problems.extend(unread);
    outcome(problems)
}

/// Each call of a [`FS_OPERATIONS`] in `files` — paths from the
/// repository's root, with their text — outside the modules of
/// [`FS_WRITERS`] and the test-only modules, as `path:line`. Comment lines
/// are skipped.
pub fn fs_writes_outside(files: &[(String, String)]) -> Vec<String> {
    let tests = test_only(files);
    let within = |rel: &str, module: &str| {
        rel == format!("{module}.rs") || rel.starts_with(&format!("{module}/"))
    };
    let mut problems = Vec::new();
    for (rel, text) in files {
        if FS_WRITERS.iter().any(|m| within(rel, m)) || tests.iter().any(|m| within(rel, m)) {
            continue;
        }
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            for op in FS_OPERATIONS {
                if code.contains(op) && !FS_WRITE_EXCEPTIONS.contains(&(rel.as_str(), op)) {
                    let name = op.trim_start_matches('.').trim_end_matches('(');
                    problems.push(format!(
                        "{rel}:{}: calls `{name}`; only {} may (ARCHITECTURE.md §4)",
                        n + 1,
                        FS_WRITERS.join(", ")
                    ));
                }
            }
        }
    }
    problems
}

/// The modules `files` declare under `#[cfg(test)]`, as paths without
/// `.rs`: `mod tests;` in `core/src/store.rs` is `core/src/store/tests`.
fn test_only(files: &[(String, String)]) -> Vec<String> {
    let mut modules = Vec::new();
    for (rel, text) in files {
        let Some(stem) = rel.strip_suffix(".rs") else {
            continue;
        };
        let base = match stem.rsplit_once('/') {
            Some((dir, "lib" | "main" | "mod")) => dir,
            _ => stem,
        };
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        while let Some(line) = lines.next() {
            let Some(after) = line.strip_prefix("#[cfg(test)]").map(str::trim) else {
                continue;
            };
            let item = if after.is_empty() {
                lines.next()
            } else {
                Some(after)
            };
            let declared = item.and_then(|item| {
                item.trim_start_matches("pub(crate) ")
                    .strip_prefix("mod ")
                    .and_then(|rest| rest.strip_suffix(';'))
            });
            if let Some(name) = declared {
                modules.push(format!("{base}/{name}"));
            }
        }
    }
    modules
}

/// Whether a manifest inherits the workspace lints and does not loosen them.
pub fn inherits_lints(manifest: &str) -> Result<(), String> {
    let mut in_lints = false;
    let mut inherits = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_lints = line == "[lints]";
            if line.starts_with("[lints.") {
                return Err("sets its own lints instead of inheriting the workspace's".into());
            }
            continue;
        }
        if in_lints && line.replace(' ', "") == "workspace=true" {
            inherits = true;
        }
    }
    if inherits {
        Ok(())
    } else {
        Err("does not set `[lints] workspace = true`".into())
    }
}

fn lints_inherited(metadata: &Value) -> Outcome {
    let members = workspace_members(metadata);
    let mut problems = Vec::new();
    for pkg in packages(metadata) {
        if !pkg["id"].as_str().is_some_and(|id| members.contains(id)) {
            continue;
        }
        let name = pkg["name"].as_str().unwrap_or("?");
        let manifest = pkg["manifest_path"].as_str().map(fs::read_to_string);
        match manifest {
            Some(Ok(text)) => {
                if let Err(e) = inherits_lints(&text) {
                    problems.push(format!("{name} {e}"));
                }
            }
            _ => problems.push(format!("{name}: cannot read its manifest")),
        }
    }
    outcome(problems)
}

/// Every file `cargo xtask gen` writes must hold what it would write now.
fn generated_files(root: &Path) -> Outcome {
    let files = crate::generate::outputs(root).map_err(|e| vec![e])?;
    let stale: Vec<String> = files
        .into_iter()
        .filter(|(path, text)| {
            fs::read_to_string(root.join(path)).ok().as_deref() != Some(text.as_str())
        })
        .map(|(path, _)| format!("{path} is stale; run `cargo xtask gen`"))
        .collect();
    outcome(stale)
}

/// The leading run of digits and commas in `text`, as a number, and the
/// rest of `text`.
fn leading_number(text: &str) -> (Option<u64>, &str) {
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == ','))
        .unwrap_or(text.len());
    (text[..end].replace(',', "").parse().ok(), &text[end..])
}

/// Parses a value cell of `spec/limits.md`: the leading number, times a
/// `KiB`/`MiB`/`GiB` unit when one follows it. An exact value in
/// parentheses after it ("50 MiB (52,428,800)") must agree with it.
pub fn parse_limit(cell: &str) -> Result<u64, String> {
    let cell = cell.trim();
    let (number, rest) = leading_number(cell);
    let number = number.ok_or_else(|| format!("no leading number in {cell:?}"))?;
    let rest = rest.trim_start();
    let factor = [("KiB", 1u64 << 10), ("MiB", 1 << 20), ("GiB", 1 << 30)]
        .iter()
        .find(|(unit, _)| rest.starts_with(unit))
        .map_or(1, |(_, f)| *f);
    let value = number
        .checked_mul(factor)
        .ok_or_else(|| format!("{cell:?} is out of range"))?;
    if let Some(open) = rest.find('(')
        && let (Some(exact), _) = leading_number(&rest[open + 1..])
        && exact != value
    {
        return Err(format!("{cell:?}: {value} differs from ({exact})"));
    }
    Ok(value)
}

/// The table's rows in `limits_md` and the constants of `source` name the
/// same limits, each once, with the same values.
pub fn check_limits(limits_md: &str, constants: &[(&str, u64)], source: &str) -> Outcome {
    let mut problems = Vec::new();
    let mut table = BTreeMap::new();
    for line in limits_md.lines().filter(|l| l.starts_with("| `")) {
        let cells: Vec<&str> = line.split('|').collect();
        let name = cells
            .get(1)
            .map(|c| c.trim().trim_matches('`'))
            .unwrap_or("");
        match cells.get(2).map(|c| parse_limit(c)) {
            Some(Ok(value)) => {
                if table.insert(name.to_string(), value).is_some() {
                    problems.push(format!("{name} appears twice in spec/limits.md"));
                }
            }
            Some(Err(why)) => problems.push(format!("spec/limits.md: {name}: {why}")),
            None => problems.push(format!("spec/limits.md: {name} has no value")),
        }
    }
    let mut listed = BTreeMap::new();
    for (name, value) in constants.iter().copied() {
        if listed.insert(name, value).is_some() {
            problems.push(format!("{name} is listed twice in {source}"));
        }
    }
    let constants = listed;
    for (name, value) in &table {
        match constants.get(name.as_str()) {
            Some(v) if v == value => {}
            Some(v) => problems.push(format!(
                "{name}: spec/limits.md says {value}, {source} says {v}"
            )),
            None => problems.push(format!("{name} is in spec/limits.md but not in {source}")),
        }
    }
    for name in constants.keys() {
        if !table.contains_key(*name) {
            problems.push(format!("{name} is in {source} but not in spec/limits.md"));
        }
    }
    outcome(problems)
}

/// The heading of `spec/limits.md`'s table for `artidir-keys`, which
/// holds its limits in `keys/src/limits.rs`, since it links no crate of
/// the workspace.
const KEYS_LIMITS_HEADING: &str = "## artidir-keys";

/// The lines of `limits_md` in the section under `heading`, or, with none,
/// before its first `## ` heading: the core's table.
pub fn limits_section(limits_md: &str, heading: Option<&str>) -> String {
    let mut inside = heading.is_none();
    let mut out = String::new();
    for line in limits_md.lines() {
        if line.starts_with("## ") {
            inside = heading.is_some_and(|h| line.trim() == h);
            continue;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The limits `keys/src/limits.rs` lists in its `LIMITS`, read as text,
/// one `("Name", 1_048_576),` a line.
pub fn keys_limits(source: &str) -> Result<Vec<(String, u64)>, String> {
    let start = source
        .find("pub const LIMITS")
        .ok_or("keys/src/limits.rs has no `pub const LIMITS`")?;
    let body = &source[start..];
    let end = body
        .find("];")
        .ok_or("keys/src/limits.rs: LIMITS does not end")?;
    let mut out = Vec::new();
    for line in body[..end].lines().skip(1).map(str::trim) {
        let Some(inner) = line.strip_prefix("(\"") else {
            continue;
        };
        let (name, rest) = inner
            .split_once("\",")
            .ok_or_else(|| format!("keys/src/limits.rs: {line} is not (\"Name\", value)"))?;
        let value = rest
            .trim()
            .trim_end_matches(',')
            .trim_end_matches(')')
            .replace('_', "");
        let value = value
            .trim()
            .parse()
            .map_err(|_| format!("keys/src/limits.rs: {line} gives no plain number"))?;
        out.push((name.to_owned(), value));
    }
    if out.is_empty() {
        return Err("keys/src/limits.rs: LIMITS lists no limit".into());
    }
    Ok(out)
}

fn limits_table(root: &Path) -> Outcome {
    let md = fs::read_to_string(root.join("spec/limits.md")).map_err(|e| vec![e.to_string()])?;
    let constants: Vec<(&str, u64)> = artidir_core::limits::ALL
        .iter()
        .map(|l| (l.name, l.value))
        .collect();
    let mut problems = check_limits(&limits_section(&md, None), &constants, "base/limits")
        .err()
        .unwrap_or_default();
    let keys = fs::read_to_string(root.join("keys/src/limits.rs"))
        .map_err(|e| e.to_string())
        .and_then(|source| keys_limits(&source));
    match keys {
        Ok(keys) => {
            let keys: Vec<(&str, u64)> = keys.iter().map(|(n, v)| (n.as_str(), *v)).collect();
            let section = limits_section(&md, Some(KEYS_LIMITS_HEADING));
            problems.extend(
                check_limits(&section, &keys, "keys/src/limits.rs")
                    .err()
                    .unwrap_or_default(),
            );
        }
        Err(e) => problems.push(e),
    }
    outcome(problems)
}

/// The Rust toolchain's three pins: `rust-toolchain.toml`, the image the
/// Linux run builds on (`script/linux.sh`), and the workspace's `rust-version`.
const TOOLCHAIN: &str = "rust-toolchain.toml";
const LINUX: &str = "script/linux.sh";

fn toolchain_pins(root: &Path) -> Outcome {
    let read =
        |rel: &str| fs::read_to_string(root.join(rel)).map_err(|e| vec![format!("{rel}: {e}")]);
    check_toolchain_pins(&read(TOOLCHAIN)?, &read("Cargo.toml")?, &read(LINUX)?)
}

/// The value after `key = "` on the line that starts with `key`.
fn quoted<'t>(text: &'t str, key: &str) -> Option<&'t str> {
    text.lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix(key)?
                .trim()
                .strip_prefix('=')?
                .trim()
                .strip_prefix('"')
        })
        .and_then(|rest| rest.split('"').next())
}

/// The toolchain `rust-toolchain.toml` pins is the one the Linux run's
/// image is built on, and within the `rust-version` the workspace declares.
pub fn check_toolchain_pins(toolchain: &str, cargo_toml: &str, linux: &str) -> Outcome {
    let mut problems = Vec::new();
    let channel = quoted(toolchain, "channel");
    let declared = quoted(cargo_toml, "rust-version");
    let image = linux
        .lines()
        .find_map(|line| line.trim().strip_prefix("FROM rust:"))
        .and_then(|tag| tag.split('-').next());
    match (channel, image) {
        (Some(channel), Some(image)) if channel == image => {}
        (Some(channel), Some(image)) => problems.push(format!(
            "{TOOLCHAIN} pins {channel}, but {LINUX} builds on rust:{image}"
        )),
        (None, _) => problems.push(format!("{TOOLCHAIN}: no channel")),
        (_, None) => problems.push(format!("{LINUX}: no FROM rust: image")),
    }
    match (channel, declared) {
        (Some(channel), Some(declared))
            if channel == declared || channel.starts_with(&format!("{declared}.")) => {}
        (Some(channel), Some(declared)) => problems.push(format!(
            "{TOOLCHAIN} pins {channel}, outside Cargo.toml's rust-version {declared}"
        )),
        (_, None) => problems.push("Cargo.toml: no rust-version".to_owned()),
        (None, _) => {}
    }
    outcome(problems)
}

const KIT_NPMRC: &str = "kit/.npmrc";
const KIT_PACKAGE: &str = "kit/package.json";

fn kit_install(root: &Path) -> Outcome {
    let read =
        |rel: &str| fs::read_to_string(root.join(rel)).map_err(|e| vec![format!("{rel}: {e}")]);
    check_kit_install(&read(KIT_NPMRC)?, &read(KIT_PACKAGE)?)
}

/// The value an `.npmrc` gives `key`: its last line for it, as npm reads
/// it, comments aside.
fn npmrc_value<'t>(npmrc: &'t str, key: &str) -> Option<&'t str> {
    npmrc
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#') && !line.starts_with(';'))
        .filter_map(|line| line.split_once('='))
        .filter(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim())
        .next_back()
}

/// A version that names one release: `1.2.3`, with an optional pre-release
/// or build suffix, and no range, tag, or URL.
fn exact_version(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let suffix = &version[core.len()..];
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && suffix
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-+.".contains(&b))
}

/// The kit installs as `docs/dependencies.md` says: no dependency runs a
/// lifecycle script, a version is saved exactly, and every version
/// `kit/package.json` names is exact.
pub fn check_kit_install(npmrc: &str, package_json: &str) -> Outcome {
    let mut problems = Vec::new();
    for key in ["ignore-scripts", "save-exact"] {
        if npmrc_value(npmrc, key) != Some("true") {
            problems.push(format!("{KIT_NPMRC}: {key} is not true"));
        }
    }
    match serde_json::from_str::<Value>(package_json) {
        Ok(package) => {
            for field in [
                "dependencies",
                "devDependencies",
                "optionalDependencies",
                "peerDependencies",
            ] {
                for (name, version) in package[field].as_object().into_iter().flatten() {
                    if !version.as_str().is_some_and(exact_version) {
                        problems.push(format!(
                            "{KIT_PACKAGE}: {field} names {name} at {version}, not one exact version"
                        ));
                    }
                }
            }
        }
        Err(e) => problems.push(format!("{KIT_PACKAGE}: {e}")),
    }
    outcome(problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DEPS_MD: &str = "## Rust (x)\n\n| Crate | Used by | Why |\n|---|---|---|\n\
        | Rust toolchain, pinned in `rust-toolchain.toml` | all Rust code | x |\n\
        | `serde`, `serde_json` (feature `raw_value`) | `artidir-core` | x |\n\
        | `cap-std` | `core/fsroot` | x |\n\
        | `tokio` | `artidir-mcp` only | x |\n\n\
        Development tools: `proptest` (property tests), `insta` (golden reports),\n\n\
        ## Desktop\n\n| `SwiftUI` | `core/nothing` | x |\n";

    fn metadata(core_deps: Value, mcp_deps: Value, cli_deps: Value) -> Value {
        json!({
            "workspace_members": ["core-id", "mcp-id", "cli-id"],
            "packages": [
                { "name": "artidir-core", "id": "core-id", "dependencies": core_deps },
                { "name": "artidir-mcp", "id": "mcp-id", "dependencies": mcp_deps },
                { "name": "artidir", "id": "cli-id", "dependencies": cli_deps },
                { "name": "tokio", "id": "tokio-id", "dependencies": [] }
            ],
            "resolve": { "nodes": [
                { "id": "core-id", "deps": [] },
                { "id": "mcp-id", "deps": [ { "pkg": "tokio-id", "dep_kinds": [ { "kind": null } ] } ] }
            ] }
        })
    }

    #[test]
    fn the_allowlist_reads_core_rows_and_dev_tools_but_not_other_sections() {
        let lists = allowlists(DEPS_MD);
        let core: Vec<&str> = lists.core.iter().map(String::as_str).collect();
        assert_eq!(core, ["cap-std", "serde", "serde_json"]);
        let dev: Vec<&str> = lists.dev_tools.iter().map(String::as_str).collect();
        assert_eq!(dev, ["insta", "proptest"]);
    }

    #[test]
    fn a_core_dependency_outside_the_allowlist_fails() {
        let lists = allowlists(DEPS_MD);
        let ok = metadata(
            json!([{ "name": "serde", "kind": null }, { "name": "proptest", "kind": "dev" }]),
            json!([]),
            json!([]),
        );
        assert_eq!(check_core_dependencies(&ok, &lists), Ok(()));
        let bad = metadata(
            json!([{ "name": "anyhow", "kind": null }]),
            json!([]),
            json!([]),
        );
        assert!(check_core_dependencies(&bad, &lists).is_err());
        let dev_only = metadata(
            json!([{ "name": "proptest", "kind": null }]),
            json!([]),
            json!([]),
        );
        assert!(
            check_core_dependencies(&dev_only, &lists).is_err(),
            "a dev tool is not a production dependency"
        );
    }

    #[test]
    fn the_companion_links_no_workspace_crate_but_the_base_and_none_links_it() {
        let md = "## Rust\n\n| `serde_json` | `artidir-core`; `artidir-run` for x | x |\n\
            | `sha2` | `core/store`; `artidir-run` for y | x |\n| `clap` | `artidir` only | x |\n\
            \n## Kit\n\n| `zod` | `artidir-run` | x |\n";
        let allowed = program_allowlist(md, RUN);
        assert_eq!(
            allowed.iter().map(String::as_str).collect::<Vec<_>>(),
            ["serde_json", "sha2"]
        );
        let with = |run_deps: Value, cli_deps: Value| {
            json!({
                "workspace_members": ["core-id", "cli-id", "run-id", "base-id"],
                "packages": [
                    { "name": "artidir-core", "id": "core-id", "dependencies": [] },
                    { "name": "artidir", "id": "cli-id", "dependencies": cli_deps },
                    { "name": "artidir-run", "id": "run-id", "dependencies": run_deps },
                    { "name": "artidir-base", "id": "base-id", "dependencies": [] }
                ]
            })
        };
        let ok = with(
            json!([
                { "name": "serde_json", "kind": null },
                { "name": "sha2", "kind": null },
                { "name": "artidir-base", "kind": null }
            ]),
            json!([]),
        );
        assert_eq!(
            check_apart(&ok, (RUN, "decision", &[BASE, FS]), &allowed),
            Ok(())
        );
        let mut with_fs = ok.clone();
        with_fs["packages"][2]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "artidir-fs", "kind": null }));
        with_fs["packages"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "artidir-fs", "id": "fs-id", "dependencies": [] }));
        with_fs["workspace_members"]
            .as_array_mut()
            .unwrap()
            .push(json!("fs-id"));
        assert_eq!(
            check_apart(&with_fs, (RUN, "decision", &[BASE, FS]), &allowed),
            Ok(()),
            "the companion links artidir-fs"
        );
        for (run, cli) in [
            (json!([{ "name": "artidir-core", "kind": null }]), json!([])),
            (json!([{ "name": "artidir", "kind": "dev" }]), json!([])),
            (json!([{ "name": "clap", "kind": null }]), json!([])),
            (json!([]), json!([{ "name": "artidir-run", "kind": "dev" }])),
        ] {
            assert!(
                check_apart(
                    &with(run.clone(), cli.clone()),
                    (RUN, "decision", &[BASE, FS]),
                    &allowed
                )
                .is_err(),
                "{run} {cli}"
            );
        }
    }

    #[test]
    fn no_other_program_names_the_companion_to_start_it() {
        let files = [
            (
                "hosts/cli/src/a.rs".to_owned(),
                "// artidir-run starts agents\n".to_owned(),
            ),
            (
                "hosts/cli/src/b.rs".to_owned(),
                "fn f() {}\nCommand::new(\"artidir-run\");\n".to_owned(),
            ),
        ];
        assert_eq!(
            started_in(&files, RUN),
            [
                "hosts/cli/src/b.rs:2: names artidir-run; no other program of the workspace starts it"
            ]
        );
    }

    #[test]
    fn the_base_links_nothing_of_the_workspace_and_only_the_core_the_fs_crate_and_the_companions_link_it()
     {
        let md = "## Rust\n\n| `serde`, `serde_json` | `artidir-core`, `artidir-base` | x |\n\
            | `sha2` | `core/store` | x |\n\nDevelopment tools: `proptest` (property tests)\n";
        let allowed = program_allowlist(md, BASE);
        assert_eq!(
            allowed.iter().map(String::as_str).collect::<Vec<_>>(),
            ["serde", "serde_json"]
        );
        let dev_tools = allowlists(md).dev_tools;
        let with = |base_deps: Value, linked_by: &[&str]| {
            let names = [
                "artidir-core",
                "artidir-fs",
                "artidir-run",
                "artidir-keys",
                "artidir",
                "artidir-mcp",
            ];
            let mut packages: Vec<Value> = names
                .iter()
                .map(|name| {
                    let deps = if linked_by.contains(name) {
                        json!([{ "name": BASE, "kind": null }])
                    } else {
                        json!([])
                    };
                    json!({ "name": name, "id": format!("{name}-id"), "dependencies": deps })
                })
                .collect();
            packages.push(json!({ "name": BASE, "id": "base-id", "dependencies": base_deps }));
            let mut members: Vec<String> = names.iter().map(|n| format!("{n}-id")).collect();
            members.push("base-id".to_owned());
            json!({ "workspace_members": members, "packages": packages })
        };
        let ok = with(
            json!([{ "name": "serde_json", "kind": null }, { "name": "proptest", "kind": "dev" }]),
            &["artidir-core", "artidir-fs", "artidir-run", "artidir-keys"],
        );
        assert_eq!(check_base(&ok, &allowed, &dev_tools), Ok(()));
        for (deps, linked_by) in [
            (json!([{ "name": "artidir-core", "kind": null }]), vec![]),
            (json!([{ "name": "artidir", "kind": "dev" }]), vec![]),
            (json!([{ "name": "sha2", "kind": null }]), vec![]),
            (json!([{ "name": "proptest", "kind": null }]), vec![]),
            (json!([]), vec!["artidir"]),
            (json!([]), vec!["artidir-mcp"]),
        ] {
            assert!(
                check_base(&with(deps.clone(), &linked_by), &allowed, &dev_tools).is_err(),
                "{deps} {linked_by:?}"
            );
        }
    }

    #[test]
    fn the_fs_crate_links_the_base_alone_and_only_the_core_and_the_companion_link_it() {
        let md = "## Rust\n\n| `cap-std` | `artidir-fs` | x |\n\
            | `rustix` | `artidir-fs`; `artidir-keys` | x |\n| `sha2` | `core/store` | x |\n\n\
            Development tools: `proptest` (property tests)\n";
        let allowed = program_allowlist(md, FS);
        assert_eq!(
            allowed.iter().map(String::as_str).collect::<Vec<_>>(),
            ["cap-std", "rustix"]
        );
        let dev_tools = allowlists(md).dev_tools;
        let with = |fs_deps: Value, linked_by: &[&str]| {
            let names = [
                "artidir-core",
                "artidir-base",
                "artidir-run",
                "artidir-keys",
                "artidir",
            ];
            let mut packages: Vec<Value> = names
                .iter()
                .map(|name| {
                    let deps = if linked_by.contains(name) {
                        json!([{ "name": FS, "kind": null }])
                    } else {
                        json!([])
                    };
                    json!({ "name": name, "id": format!("{name}-id"), "dependencies": deps })
                })
                .collect();
            packages.push(json!({ "name": FS, "id": "fs-id", "dependencies": fs_deps }));
            let mut members: Vec<String> = names.iter().map(|n| format!("{n}-id")).collect();
            members.push("fs-id".to_owned());
            json!({ "workspace_members": members, "packages": packages })
        };
        let ok = with(
            json!([
                { "name": "artidir-base", "kind": null },
                { "name": "cap-std", "kind": null },
                { "name": "proptest", "kind": "dev" }
            ]),
            &["artidir-core", "artidir-run"],
        );
        assert_eq!(check_fs(&ok, &allowed, &dev_tools), Ok(()));
        for (deps, linked_by) in [
            (json!([{ "name": "artidir-core", "kind": null }]), vec![]),
            (json!([{ "name": "artidir-run", "kind": "dev" }]), vec![]),
            (json!([{ "name": "sha2", "kind": null }]), vec![]),
            (json!([]), vec!["artidir-keys"]),
            (json!([]), vec!["artidir"]),
            (json!([]), vec!["artidir-base"]),
        ] {
            assert!(
                check_fs(&with(deps.clone(), &linked_by), &allowed, &dev_tools).is_err(),
                "{deps} {linked_by:?}"
            );
        }
    }

    #[test]
    fn the_base_names_no_file_program_network_or_environment() {
        let file = |text: &str| vec![("base/src/time.rs".to_owned(), text.to_owned())];
        assert!(
            base_reaches(&file(
                "use std::time::SystemTime;\n// std::fs is not here\n"
            ))
            .is_empty()
        );
        for reach in [
            "let _ = std::fs::read(\"x\");",
            "use std::{fmt, fs};",
            "use std::{env::var, io};",
            "use std::process::Command;",
            "Command::new(\"sh\");",
            "use std::os::unix::net::UnixStream;",
            "use std::net::TcpStream;",
        ] {
            assert_eq!(base_reaches(&file(reach)).len(), 1, "{reach}");
        }
    }

    #[test]
    fn artidir_keys_stands_apart_as_the_companion_does() {
        let md = "## Rust\n\n| `rustix` | `core/fsroot`; `artidir-keys` for x | x |\n\
            | `serde_json` | `artidir-core`; `artidir-run`, `artidir-keys` | x |\n";
        let allowed = program_allowlist(md, KEYS);
        assert_eq!(
            allowed.iter().map(String::as_str).collect::<Vec<_>>(),
            ["rustix", "serde_json"]
        );
        let with = |keys_deps: Value, run_deps: Value| {
            json!({
                "workspace_members": ["run-id", "keys-id", "fs-id"],
                "packages": [
                    { "name": "artidir-run", "id": "run-id", "dependencies": run_deps },
                    { "name": "artidir-keys", "id": "keys-id", "dependencies": keys_deps },
                    { "name": "artidir-fs", "id": "fs-id", "dependencies": [] }
                ]
            })
        };
        let ok = with(json!([{ "name": "rustix", "kind": null }]), json!([]));
        assert_eq!(
            check_apart(&ok, (KEYS, "decision", &[BASE]), &allowed),
            Ok(())
        );
        for (keys, run) in [
            (json!([{ "name": "artidir-run", "kind": null }]), json!([])),
            (json!([{ "name": "artidir-fs", "kind": null }]), json!([])),
            (json!([{ "name": "sha2", "kind": null }]), json!([])),
            (
                json!([]),
                json!([{ "name": "artidir-keys", "kind": "dev" }]),
            ),
        ] {
            assert!(
                check_apart(
                    &with(keys.clone(), run.clone()),
                    (KEYS, "decision", &[BASE]),
                    &allowed
                )
                .is_err(),
                "{keys} {run}"
            );
        }
        let files = [(
            "run/src/main.rs".to_owned(),
            "Command::new(\"artidir-keys\")".to_owned(),
        )];
        assert_eq!(started_in(&files, KEYS).len(), 1);
        assert!(PROGRAM_SOURCES.contains(&"run/src") && PROGRAM_SOURCES.contains(&"keys/src"));
    }

    #[test]
    fn artidir_keys_reads_starts_and_reaches_only_what_it_names() {
        let ok = [
            (
                "keys/src/main.rs".to_owned(),
                "let h = std::env::var_os(\"HOME\");\nlet b = std::env::var_os(\"ARTIDIR_BY\");\n"
                    .to_owned(),
            ),
            (
                "keys/src/store.rs".to_owned(),
                "let mut command = Command::new(ctx.path(program));\n// std::net in a comment\n"
                    .to_owned(),
            ),
            (
                "keys/src/tests/lab.rs".to_owned(),
                "std::env::var_os(\"ANY\"); Command::new(\"/bin/ps\"); std::net::TcpListener::bind(x);\n"
                    .to_owned(),
            ),
            (
                "keys/src/lib.rs".to_owned(),
                "//! cfg(feature) and std::env::vars() in words\nmod curl;\npub mod commands;\npub(crate) mod log;\n#[cfg(test)]\nmod tests;\n"
                    .to_owned(),
            ),
            (
                "keys/src/process.rs".to_owned(),
                "use std::os::unix::process::CommandExt;\nuse std::process::{Child, Command, Stdio};\npub fn run(mut command: Command, x: u8) {}\n"
                    .to_owned(),
            ),
            (
                "keys/src/folder.rs".to_owned(),
                "#[cfg(target_os = \"linux\")]\nfn a() {}\n#[cfg(not(target_os = \"linux\"))]\nfn a() {}\nlet mac = cfg!(target_os = \"macos\"); let v = env!(\"CARGO_PKG_VERSION\"); let s = \"Command::new(x) cfg(any)\"; let c = '\\''; fn f<'a>(x: &'a str) {}\n"
                    .to_owned(),
            ),
            (
                "keys/src/commands.rs".to_owned(),
                "fn tool() -> (Program, Command) { let c = Command::new(ctx.path(Program::Curl)); c.env_clear().env(\"PATH\", P); let env = &ctx.env; for x in env {} }\n"
                    .to_owned(),
            ),
        ];
        let mut passed = Vec::new();
        for (rel, text) in [
            (
                "keys/src/main.rs",
                "std::env::var_os(\"ARTIDIR_KEYS_CURL\")",
            ),
            ("keys/src/main.rs", "std::env::var(\"PATH\")"),
            ("keys/src/main.rs", "for (k, v) in std::env::vars() {}"),
            ("keys/src/context.rs", "std::env::var_os(\"HOME\")"),
            ("keys/src/curl.rs", "Command::new(\"/usr/bin/curl\")"),
            ("keys/src/curl.rs", "std::process::Command::new(path)"),
            (
                "keys/src/curl.rs",
                "Command::new(ctx.path(Program::Curl)); Command::new(\"sh\")",
            ),
            ("keys/src/curl.rs", "use std::net::TcpStream;"),
            ("keys/src/curl.rs", "let s = rustix::net::socket(x);"),
            ("keys/src/curl.rs", "use std::os::unix::net::UnixStream;"),
            // A seam outside `cfg(test)`, and a name that hides a read or a start.
            (
                "keys/src/context.rs",
                "#[cfg(debug_assertions)] fn seam() {}",
            ),
            ("keys/src/context.rs", "if cfg!(debug_assertions) {}"),
            (
                "keys/src/context.rs",
                "#[cfg(feature = \"lab\")] fn seam() {}",
            ),
            ("keys/src/context.rs", "use std::env as e;"),
            ("keys/src/context.rs", "use std::process::Command as Start;"),
            (
                "keys/src/context.rs",
                "use std::process::{Command as Start, Stdio};",
            ),
            // The environment however it is spelled, and only in main.rs.
            ("keys/src/context.rs", "use std::env::{self as e};"),
            (
                "keys/src/context.rs",
                "use std::{env}; env :: var_os(\"HOME\")",
            ),
            (
                "keys/src/context.rs",
                "let a: Vec<_> = std::env::args().collect();",
            ),
            ("keys/src/main.rs", "use std::env; env::var_os(\"HOME\")"),
            ("keys/src/main.rs", "let v = option_env!(\"PATH\");"),
            ("keys/src/context.rs", "let p = ::std::env::temp_dir();"),
            // A program started at any place but the two, however named.
            ("keys/src/curl.rs", "Command :: new ( \"sh\" )"),
            (
                "keys/src/curl.rs",
                "type Start = std::process::Command; Start::new(\"sh\")",
            ),
            ("keys/src/curl.rs", "use std::process::{self as p};"),
            ("keys/src/curl.rs", "Command::new(ctx.path(Program::Curl))"),
            (
                "keys/src/commands.rs",
                "Command::new(ctx.path(a)); Command::new(ctx.path(b))",
            ),
            (
                "keys/src/curl.rs",
                "use std::os::unix::process::CommandExt;",
            ),
            // A cfg the crate does not use, and a test module a release keeps.
            ("keys/src/context.rs", "#[cfg(not(test))] fn seam() {}"),
            (
                "keys/src/context.rs",
                "#[cfg(any(test, unix))] fn seam() {}",
            ),
            (
                "keys/src/context.rs",
                "#[cfg_attr(test, derive(Debug))] struct A;",
            ),
            ("keys/src/lib.rs", "mod tests;"),
            ("keys/src/lib.rs", "pub mod tests;"),
            ("keys/src/lib.rs", "#[path = \"tests/lab.rs\"] mod lab;"),
            (
                "keys/src/lib.rs",
                "#[cfg_attr(test, path = \"tests/lab.rs\")] mod lab;",
            ),
            ("keys/src/lib.rs", "include!(\"tests/lab.rs\");"),
            // A public item the binary does not need: a seam for the library.
            ("keys/src/lib.rs", "pub mod curl;"),
            ("keys/src/lib.rs", "pub(crate) mod a; pub mod process;"),
            ("keys/src/commands.rs", "pub use crate::curl::config;"),
            // Spelled as a raw name, built by a macro, hidden in a C string,
            // or re-exported as a type.
            ("keys/src/lib.rs", "mod r#tests;"),
            ("keys/src/lib.rs", "#[cfg(test)] mod r#tests; mod r#tests;"),
            (
                "keys/src/curl.rs",
                "macro_rules! m { ($t:ident) => { $t::new(\"/bin/sh\") } } fn f() { m!(Command); }",
            ),
            (
                "keys/src/curl.rs",
                "let s = cr\"\\\"; let c = Command::new(\"/bin/sh\"); \";",
            ),
            (
                "keys/src/curl.rs",
                "let s = c\"x\"; Command::new(\"/bin/sh\");",
            ),
            (
                "keys/src/commands.rs",
                "pub type Cfg = crate::curl::Config;",
            ),
            (
                "keys/src/curl.rs",
                "let r#env = 1; std::r#env::var_os(\"PATH\");",
            ),
            // Unsafe code, a foreign function, and the lint that refuses
            // unsafe code allowed, however the attribute is laid out.
            (
                "keys/src/curl.rs",
                concat!("#[allow(\nunsafe", "_code)]\nfn f() {}"),
            ),
            (
                "keys/src/curl.rs",
                concat!("#[expect(unsafe", "_code)] fn f() {}"),
            ),
            ("keys/src/curl.rs", concat!("#![allow(r#unsafe", "_code)]")),
            ("keys/src/curl.rs", "fn f() { let p = 0; unsafe { g(p) } }"),
            ("keys/src/curl.rs", "#[unsafe(no_mangle)] fn f() {}"),
            (
                "keys/src/curl.rs",
                "extern \"C\" { fn getenv(n: *const u8) -> *const u8; }",
            ),
            // A public item of a public module the check does not name: a
            // way from outside to what the binary alone may reach.
            (
                "keys/src/commands.rs",
                "pub fn config_of(b: &Binding) -> Secret { crate::curl::config(b) }",
            ),
            (
                "keys/src/commands.rs",
                "pub mod inner { pub fn start() {} }",
            ),
            (
                "keys/src/context.rs",
                "pub struct Context { pub start: fn() }",
            ),
            (
                "keys/src/program.rs",
                "pub const fn shell() -> &'static str { \"/bin/sh\" }",
            ),
            ("keys/src/problem.rs", "pub static mut CLOCK: i64 = 0;"),
        ] {
            if check_keys_sources(&[(rel.to_owned(), text.to_owned())]).is_empty() {
                passed.push(format!("{rel}: {text}"));
            }
        }
        assert_eq!(passed, Vec::<String>::new(), "each was let through");
        assert_eq!(check_keys_sources(&ok), Vec::<String>::new());
    }

    #[test]
    fn artidir_keys_links_no_network_code() {
        let with = |deps: Value, rustix_features: Value| {
            json!({
                "workspace_members": ["keys-id"],
                "packages": [
                    { "name": "artidir-keys", "id": "keys-id", "dependencies": [] },
                    { "name": "rustix", "id": "rustix-id", "dependencies": [] },
                    { "name": "socket2", "id": "socket2-id", "dependencies": [] },
                    { "name": "artidir-base", "id": "base-id", "dependencies": [] },
                    { "name": "artidir-fs", "id": "fs-id", "dependencies": [] }
                ],
                "resolve": { "nodes": [
                    { "id": "keys-id", "deps": deps, "features": [] },
                    { "id": "rustix-id", "deps": [], "features": rustix_features },
                    { "id": "socket2-id", "deps": [], "features": [] },
                    { "id": "base-id", "deps": [], "features": [] },
                    { "id": "fs-id", "deps": [], "features": [] }
                ]}
            })
        };
        let rustix = json!([{ "pkg": "rustix-id", "dep_kinds": [{ "kind": null }] }]);
        assert_eq!(
            check_keys_links(&with(rustix.clone(), json!(["fs", "process"]))),
            Ok(())
        );
        assert!(check_keys_links(&with(rustix, json!(["fs", "net"]))).is_err());
        let socket = json!([{ "pkg": "socket2-id", "dep_kinds": [{ "kind": null }] }]);
        assert!(check_keys_links(&with(socket, json!([]))).is_err());
        // The fs crate, which holds the unsafe module, never reaches it,
        // directly or through the base.
        let base = json!([{ "pkg": "base-id", "dep_kinds": [{ "kind": null }] }]);
        assert_eq!(check_keys_links(&with(base.clone(), json!([]))), Ok(()));
        let fs = json!([{ "pkg": "fs-id", "dep_kinds": [{ "kind": null }] }]);
        assert!(check_keys_links(&with(fs.clone(), json!([]))).is_err());
        let mut through = with(base, json!([]));
        through["resolve"]["nodes"][3]["deps"] = fs;
        assert!(check_keys_links(&through).is_err());
        let dev = json!([{ "pkg": "socket2-id", "dep_kinds": [{ "kind": "dev" }] }]);
        assert_eq!(check_keys_links(&with(dev.clone(), json!([]))), Ok(()));
        // A feature of its own could hold a seam a release build keeps.
        let mut featured = with(dev.clone(), json!([]));
        featured["packages"][0]["features"] = json!({ "lab": [] });
        assert!(check_keys_links(&featured).is_err());
        // So could a build script, which runs and sets cfgs as it likes.
        let mut built = with(dev, json!([]));
        built["packages"][0]["targets"] = json!([
            { "name": "artidir-keys", "kind": ["lib"] },
            { "name": "build-script-build", "kind": ["custom-build"] }
        ]);
        assert!(check_keys_links(&built).is_err());
    }

    #[test]
    fn artidir_keys_manifest_has_no_features_and_no_build_script() {
        let plain = "[package]\nname = \"artidir-keys\"\n\n[dependencies]\nrustix = 1\n";
        assert_eq!(check_keys_manifest(plain), Vec::<String>::new());
        for text in [
            "[package]\nname = \"artidir-keys\"\n[features]\n",
            "[package]\nname = \"artidir-keys\"\nbuild = \"build.rs\"\n",
            "[package]\nname = \"artidir-keys\"\n[ features ]\nlab = []\n",
        ] {
            assert!(!check_keys_manifest(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn artidir_keys_limits_are_a_table_of_their_own() {
        let md = "# Limits\n\n| `A` | 2 | x |\n\n## artidir-keys\n\n\
            | `KeysX` | 1 MiB (1,048,576) | x |\n\n## Next\n\n| `Z` | 9 | x |\n";
        assert_eq!(
            check_limits(&limits_section(md, None), &[("A", 2)], "base/limits"),
            Ok(())
        );
        let keys = limits_section(md, Some(KEYS_LIMITS_HEADING));
        assert_eq!(check_limits(&keys, &[("KeysX", 1_048_576)], "keys"), Ok(()));
        assert!(check_limits(&keys, &[("KeysX", 1)], "keys").is_err());
        let source = "pub const LIMITS: [(&str, u64); 2] = [\n    (\"KeysX\", 1_048_576),\n    (\"KeysY\", 30),\n];\n";
        assert_eq!(
            keys_limits(source),
            Ok(vec![
                ("KeysX".to_owned(), 1_048_576),
                ("KeysY".to_owned(), 30)
            ])
        );
        assert!(
            keys_limits("pub const LIMITS: [(&str, u64); 1] = [\n    (\"KeysX\", ONE),\n];")
                .is_err()
        );
        assert!(keys_limits("const OTHER: u64 = 1;").is_err());
    }

    #[test]
    fn tokio_is_allowed_in_the_mcp_crate_only() {
        let ok = metadata(
            json!([]),
            json!([{ "name": "tokio", "kind": null }]),
            json!([]),
        );
        assert_eq!(async_stack_in_mcp_only(&ok), Ok(()));
        let in_cli = metadata(
            json!([]),
            json!([]),
            json!([{ "name": "tokio", "kind": null }]),
        );
        assert!(async_stack_in_mcp_only(&in_cli).is_err());
        let mut transitive = metadata(json!([]), json!([]), json!([]));
        transitive["resolve"]["nodes"][0]["deps"] =
            json!([{ "pkg": "tokio-id", "dep_kinds": [{ "kind": null }] }]);
        assert!(
            async_stack_in_mcp_only(&transitive).is_err(),
            "the core must not reach tokio transitively"
        );
    }

    #[test]
    fn the_core_exports_only_its_public_modules() {
        assert_eq!(
            check_core_exports(
                "//! docs\n\npub use artidir_base::limits;\npub mod rpc;\nmod store;\npub(crate) mod x;\nuse artidir_base::refs;\n"
            ),
            Ok(())
        );
        assert!(check_core_exports("pub mod store;\n").is_err());
        assert!(check_core_exports("pub use artidir_base::refs;\n").is_err());
        assert!(check_core_exports("pub use artidir_base::*;\n").is_err());
        assert!(check_core_exports("pub use store::write;\n").is_err());
        assert!(check_core_exports("pub fn helper() {}\n").is_err());
    }

    #[test]
    fn rpc_re_exports_only_what_the_architecture_names() {
        assert_eq!(
            check_rpc_exports(
                "//! docs\nmod api;\npub(crate) use codec::rfc3339;\npub use crate::ctx::Ctx;\npub use api::*;\n\
                 pub use dispatch::{Config, Dispatcher};\n"
            ),
            Ok(())
        );
        assert!(check_rpc_exports("pub use dispatch::RawRequest;\n").is_err());
        assert!(check_rpc_exports("pub use crate::store::{write, Ctx};\n").is_err());
        assert!(check_rpc_exports("pub use crate::store::*;\n").is_err());
        assert!(check_rpc_exports("pub use crate::store::write as Ctx;\n").is_err());
        assert!(check_rpc_exports("pub fn helper() {}\n").is_err());
        assert!(check_rpc_exports("pub mod host;\n").is_err());
        assert!(check_rpc_exports("#[cfg(test)]\npub use crate::store::write;\n").is_err());
    }

    #[test]
    fn a_re_export_over_several_lines_is_read_whole() {
        assert_eq!(
            check_rpc_exports(
                "pub use dispatch::{\n    Config, ConfigError,\n    Dispatcher,\n};\n"
            ),
            Ok(())
        );
        assert!(
            check_rpc_exports(
                "pub use dispatch::{\n    Config,\n    // the request\n    RawRequest,\n};\n"
            )
            .is_err()
        );
    }

    #[test]
    fn attributes_neither_hide_an_export_nor_allow_one() {
        assert!(check_core_exports("#[cfg(test)] pub mod store;\n").is_err());
        assert!(check_core_exports("#[doc(hidden)]\npub fn helper() {}\n").is_err());
        assert_eq!(
            check_core_exports(
                "#[cfg_attr(\n    not(test),\n    expect(dead_code, reason = \"[x]\")\n)]\nmod refs;\n"
            ),
            Ok(())
        );
    }

    #[test]
    fn the_fuzz_module_is_exported_only_under_cfg_fuzzing() {
        for ok in [
            "#[cfg(fuzzing)]\npub mod fuzz;\n",
            "#[cfg(fuzzing)] pub mod fuzz;\n",
            "#[cfg(fuzzing)]\n// only cargo fuzz\n\npub mod fuzz;\n",
        ] {
            assert_eq!(check_core_exports(ok), Ok(()), "{ok:?}");
        }
        for bad in [
            "pub mod fuzz;\n",
            "#[cfg(test)]\npub mod fuzz;\n",
            "#[cfg(not(fuzzing))]\npub mod fuzz;\n",
            "#[cfg(fuzzing)]\npub mod store;\n",
            "#[cfg(fuzzing)]\nmod a;\npub mod fuzz;\n",
        ] {
            assert!(check_core_exports(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn allowing_unsafe_code_is_found_on_its_line() {
        let lint = ["unsafe", "_code"].concat();
        let source = format!(
            "fn a() {{}}\n#[allow({lint})]\nmod m;\n// {lint} is denied\n#![expect(dead_code, {lint})]\n"
        );
        assert_eq!(unsafe_allowances(&source), [2, 5]);
    }

    #[test]
    fn only_the_store_history_diagnostics_and_catalog_write_through_fsroot() {
        let file = |rel: &str, text: &str| (rel.to_owned(), text.to_owned());
        let files = [
            file(
                "core/src/store.rs",
                "dir.create_dir(ctx, n);\n#[cfg(test)]\nmod stress;\n",
            ),
            file("core/src/store/stress.rs", "dir.remove_file(ctx, n);\n"),
            file(
                "core/src/history/keep.rs",
                "dir.create_new(ctx, n, 0o600);\n",
            ),
            file(
                "core/src/seed.rs",
                "let d = root.open_dir(ctx, &rel)?;\nroot.stat(ctx, &rel);\n",
            ),
            file(
                "core/src/rpc/handlers/apps.rs",
                "// up.create_dir(ctx, name) is the store's\nup.create_dir(ctx, name);\n",
            ),
            file(
                "core/src/rpc/dispatch/sources.rs",
                "crate::fsroot::create_dir_all(ctx, &w);\n",
            ),
            file(
                "core/src/report.rs",
                "#[cfg(test)] mod tests;\nlet f = d.open_file(ctx, n)?;\n",
            ),
            file("core/src/report/tests.rs", "d.create_dir(ctx, n);\n"),
            file(
                "core/src/rpc/handlers/tools.rs",
                "let f = root.open_file_in(ctx, &d, &r)?;\n",
            ),
        ];
        assert_eq!(
            fs_writes_outside(&files),
            [
                format!(
                    "core/src/rpc/handlers/apps.rs:2: calls `create_dir`; only {} may (ARCHITECTURE.md §4)",
                    FS_WRITERS.join(", ")
                ),
                format!(
                    "core/src/report.rs:2: calls `open_file`; only {} may (ARCHITECTURE.md §4)",
                    FS_WRITERS.join(", ")
                ),
                format!(
                    "core/src/rpc/handlers/tools.rs:1: calls `open_file_in`; only {} may (ARCHITECTURE.md §4)",
                    FS_WRITERS.join(", ")
                ),
            ],
            "the store, history, a test-only module, a comment, and the workspace folder pass"
        );
    }

    #[test]
    fn crates_must_inherit_the_workspace_lints() {
        assert_eq!(
            inherits_lints("[package]\nname = \"x\"\n\n[lints]\nworkspace = true\n"),
            Ok(())
        );
        assert!(inherits_lints("[package]\nname = \"x\"\n").is_err());
        assert!(inherits_lints("[lints.rust]\nunsafe_code = \"allow\"\n").is_err());
    }

    #[test]
    fn the_limits_table_must_match_the_constants() {
        let md =
            "| Name | Value |\n|---|---|\n| `A` | 50 MiB (52,428,800) | x |\n| `B` | 2,048 | x |\n";
        assert_eq!(
            check_limits(md, &[("A", 52_428_800), ("B", 2048)], "base/limits"),
            Ok(())
        );
        assert!(check_limits(md, &[("A", 1), ("B", 2048)], "base/limits").is_err());
        assert!(check_limits(md, &[("A", 52_428_800)], "base/limits").is_err());
        assert!(
            check_limits(
                md,
                &[("A", 52_428_800), ("B", 2048), ("C", 1)],
                "base/limits"
            )
            .is_err()
        );
        assert!(
            check_limits(
                md,
                &[("A", 52_428_800), ("B", 2048), ("A", 52_428_800)],
                "base/limits"
            )
            .is_err(),
            "a constant listed twice"
        );
        let twice = format!("{md}| `B` | 2,048 | x |\n");
        assert!(
            check_limits(&twice, &[("A", 52_428_800), ("B", 2048)], "base/limits").is_err(),
            "a row written twice"
        );
        assert_eq!(parse_limit(" 2,048 "), Ok(2048));
        assert_eq!(parse_limit(" 50 MiB (52,428,800) "), Ok(52_428_800));
        assert_eq!(parse_limit(" 2 KiB "), Ok(2048));
        assert_eq!(parse_limit(" 8 per guest instance "), Ok(8));
        assert_eq!(parse_limit(" 30 (*initial*) "), Ok(30));
        assert!(
            parse_limit(" 50 MiB (52,428,801) ").is_err(),
            "the exact value in parentheses must agree"
        );
        assert!(parse_limit(" none ").is_err());
    }

    #[test]
    fn the_toolchain_is_pinned_alike_in_its_three_places() {
        let toolchain = "[toolchain]\nchannel = \"1.97.1\"\n";
        let cargo = "[workspace.package]\nrust-version = \"1.97\"\n";
        let linux = "read -r -d '' image <<'EOF' || true\nFROM node:24-bookworm-slim AS node\n  FROM rust:1.97.1-bookworm\nEOF\n";
        assert_eq!(super::check_toolchain_pins(toolchain, cargo, linux), Ok(()));
        let older = linux.replace("1.97.1", "1.96.0");
        assert!(super::check_toolchain_pins(toolchain, cargo, &older).is_err());
        let none = linux.replace("FROM rust:", "FROM debian:");
        assert!(super::check_toolchain_pins(toolchain, cargo, &none).is_err());
        let newer = cargo.replace("1.97", "1.98");
        assert!(super::check_toolchain_pins(toolchain, &newer, linux).is_err());
        let sibling = cargo.replace("1.97", "1.9");
        assert!(
            super::check_toolchain_pins(toolchain, &sibling, linux).is_err(),
            "1.97.1 is not within 1.9"
        );
    }

    /// A folder of its own under the system's temporary folder, gone when
    /// dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("xtask-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }

        fn file(&self, rel: &str, bytes: &[u8]) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn unsafe_code_is_looked_for_in_every_rust_file_and_one_unread_fails() {
        let s = Scratch::new("unsafe");
        let allows = ["#![allow(", "unsafe", "_code)]\n"].concat();
        s.file("core/src/lib.rs", b"//! fine\n");
        assert_eq!(unsafe_code(&s.0), Ok(()));
        s.file("conformance/runner/src/lib.rs", allows.as_bytes());
        let problems = unsafe_code(&s.0).unwrap_err();
        assert!(
            problems[0].starts_with("conformance/runner/src/lib.rs:1"),
            "{problems:?}"
        );
        s.file("conformance/runner/src/lib.rs", b"//! fine\n");
        s.file("hosts/x/src/odd.rs", b"\xff\xfe not text\n");
        let problems = unsafe_code(&s.0).unwrap_err();
        assert!(
            problems[0].starts_with("hosts/x/src/odd.rs"),
            "{problems:?}"
        );
        s.file("hosts/x/src/odd.rs", b"//! fine\n");
        s.file("core/src/odd.rs", b"\xff\xfe not text\n");
        assert!(fs_writes(&s.0).is_err(), "unread is not checked");
    }

    #[test]
    fn the_kit_installs_without_scripts_and_names_exact_versions() {
        let npmrc = "# why\nignore-scripts=true\nsave-exact = true\nmin-release-age=2\n";
        let package = r#"{"devDependencies":{"esbuild":"0.28.2"}}"#;
        assert_eq!(check_kit_install(npmrc, package), Ok(()));
        let turned_back = format!("{npmrc}ignore-scripts=false\n");
        assert!(
            check_kit_install(&turned_back, package).is_err(),
            "npm takes the last"
        );
        assert!(check_kit_install("# ignore-scripts=true\nsave-exact=true\n", package).is_err());
        assert!(check_kit_install("ignore-scripts=true\n", package).is_err());
        for range in [
            "^0.28.2",
            "~0.28.2",
            "0.28",
            "*",
            "latest",
            ">=1.0.0",
            "1.0.0 - 2.0.0",
            "1.0.0 || 2.0.0",
            "github:evanw/esbuild",
        ] {
            let package = format!(r#"{{"dependencies":{{"x":"{range}"}}}}"#);
            assert!(check_kit_install(npmrc, &package).is_err(), "{range}");
        }
        for exact in ["1.2.3", "1.2.3-beta.1", "1.2.3+build.5"] {
            let package = format!(r#"{{"optionalDependencies":{{"x":"{exact}"}}}}"#);
            assert_eq!(check_kit_install(npmrc, &package), Ok(()), "{exact}");
        }
    }
}
