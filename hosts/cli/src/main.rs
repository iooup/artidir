//! The `artidir` command (`spec/cli.md`): an offline authoring tool, the
//! desktop app's core helper, the launcher of the MCP host, and, for a
//! machine with no desktop app, the host of the device listener and the
//! shell of a helper of its own that manages devices. It never connects
//! to a running desktop host and never mounts a source.

mod adopt;
mod check;
mod contract;
mod core_listen;
mod core_stdio;
mod device;
mod doctor;
mod files;
mod listener_key;
mod logs;
mod machine;
mod mcp;
mod open;
mod outbox;
mod query;
mod scaffold;
mod serve;
#[cfg(test)]
mod surface;
mod take;
mod terminal;
mod time;
mod usage;

use artidir_core::report::BUILD;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::LazyLock;

/// The version and build identity, as `artidir version` and `--version`
/// print them (`spec/cli.md` §1).
static VERSION: LazyLock<String> = LazyLock::new(|| BUILD.line());

/// Exit codes (`spec/cli.md` §3).
pub const EXIT_REFUSED: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_INTERNAL: u8 = 3;

#[derive(Parser)]
#[command(
    name = "artidir",
    about = "Author, check, and reach artidir apps from the command line",
    version = VERSION.as_str()
)]
struct Cli {
    #[command(subcommand)]
    verb: Verb,
}

/// Sources a command resolves Refs and paths against: `main` and the
/// mounted sources from machine state, or these instead.
#[derive(Args, Clone, Default)]
pub struct Sources {
    /// A source as `id=path`; when given, machine state's sources are not
    /// used (repeatable).
    #[arg(long = "source", value_name = "ID=PATH")]
    pub sources: Vec<String>,
}

#[derive(Subcommand)]
enum Verb {
    /// Print the version and build identity.
    Version,
    /// Print the authoring contract, a guide to writing an app: what every
    /// app needs, and the names of its other sections; or the sections named.
    Contract {
        /// Sections to print instead, by name, such as folders or limits.
        #[arg(value_name = "SECTION", conflicts_with_all = ["all", "json"])]
        sections: Vec<String>,
        /// The whole contract.
        #[arg(long, conflicts_with = "json")]
        all: bool,
        /// The whole contract as its JSON result, instead of Markdown.
        #[arg(long)]
        json: bool,
    },
    /// Validate manifests, project each app's contract, and warn about code
    /// that fails in the sandbox.
    Check {
        /// Folders to check, each on its own: a Ref, or a path.
        #[arg(required = true, value_name = "DIR")]
        dirs: Vec<String>,
        /// Exit 1 on any error-severity issue.
        #[arg(long)]
        strict: bool,
        /// The report as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Create a new app from an embedded template — blank, list, board,
    /// journal, tracker, dashboard, notebook, room — only where nothing is.
    Scaffold {
        /// blank, list, board, journal, tracker, dashboard, notebook, or room.
        template: String,
        /// The new folder, a Ref or a path; it must not exist, and its
        /// folder must.
        dest: String,
        /// The app's name in its manifest; its folder's name by default.
        #[arg(long, value_name = "N")]
        name: Option<String>,
        /// bare keeps the template's own look; kit takes the house style.
        #[arg(long, value_enum, default_value = "bare")]
        style: scaffold::StyleArg,
        /// Print what would be made, and make nothing.
        #[arg(long)]
        dry_run: bool,
        /// The outcome as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Make a lone page an app: its bytes become the entry of a new
    /// folder, made only where nothing is; the page stays where it was.
    Adopt {
        /// The page, an .html file: a Ref or a path.
        page: String,
        /// The new folder, a Ref or a path; it must not exist, and its
        /// folder must.
        dest: String,
        /// The app's name in its manifest; its folder's name by default.
        #[arg(long, value_name = "N")]
        name: Option<String>,
        /// Print what would be made, and make nothing.
        #[arg(long)]
        dry_run: bool,
        /// The outcome as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Print a file's content.
    Get {
        /// A Ref, or a path inside a known source.
        target: String,
        /// `{ ref, revision, encoding, content }` as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Write standard input (or --from) to a file inside an app's data/,
    /// exactly as a guest save does.
    // One of `--base` and `--create`, so a usage error names both.
    #[command(group(clap::ArgGroup::new("how").required(true).args(["base", "create"])))]
    Put {
        /// A Ref, or a path inside a known source.
        target: String,
        /// The revision being replaced.
        #[arg(long, value_name = "REVISION")]
        base: Option<String>,
        /// Create the file; it must not exist.
        #[arg(long)]
        create: bool,
        /// Read the content from this file instead of standard input.
        #[arg(long, value_name = "PATH")]
        from: Option<PathBuf>,
        /// The name history keeps as who wrote, such as the agent's: shown
        /// as declared, and it grants nothing. Without it, ARTIDIR_BY names
        /// the writer.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// The run the write belongs to, so the user can undo the run's
        /// writes together: lowercase letters, digits, and hyphens, at most
        /// 64; any other is dropped. It grants nothing. Without it,
        /// ARTIDIR_RUN names the run.
        #[arg(long, value_name = "ID")]
        run: Option<String>,
        /// Keep the content as the proposal of the agent --as names, for
        /// the user to accept or reject, and change no file.
        #[arg(long, requires = "agent")]
        propose: bool,
        /// The agent the proposal is: a name the Agents settings hold a set
        /// for.
        #[arg(long = "as", value_name = "NAME", requires = "propose")]
        agent: Option<String>,
        /// The outcome as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Delete a file inside an app's data/, given the revision it removes,
    /// exactly as a guest's remove does; history keeps its bytes.
    Delete {
        /// A Ref, or a path inside a known source.
        target: String,
        /// The revision being deleted.
        #[arg(long, value_name = "REVISION")]
        base: String,
        /// The name history keeps as who deleted, such as the agent's:
        /// shown as declared, and it grants nothing. Without it, ARTIDIR_BY
        /// names the writer.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// The run the delete belongs to, so the user can undo the run's
        /// changes together, as `put --run`. Without it, ARTIDIR_RUN names
        /// the run.
        #[arg(long, value_name = "ID")]
        run: Option<String>,
        /// The outcome as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Take the oldest outbox file of an app that has no receipt, mark it
    /// pending in the receipts, and print it; exit 1 when nothing waits.
    Take {
        /// The app: a Ref, or a path inside a known source.
        app: String,
        /// Take only files of this kind (repeatable); every kind without it.
        #[arg(long = "kind", value_name = "KIND")]
        kinds: Vec<String>,
        /// Settle a file older than this expired instead of taking it: a
        /// duration written as a card's expect is, such as PT30M or P1D.
        #[arg(long, value_name = "DURATION")]
        max_age: Option<String>,
        /// The name the receipts and history keep as who took it: shown as
        /// declared, and it grants nothing. Without it, ARTIDIR_BY names
        /// the writer.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// `{ id, ref, revision, content }` as JSON.
        #[arg(long)]
        json: bool,
        /// The time of the receipts instead of the system's clock.
        #[arg(long, hide = true, value_name = "TIME")]
        now: Option<String>,
        #[command(flatten)]
        sources: Sources,
    },
    /// Set what became of an outbox file that take left pending.
    Settle {
        /// The app: a Ref, or a path inside a known source.
        app: String,
        /// The outbox file's id: its name without .json.
        id: String,
        /// What became of it.
        #[arg(value_enum)]
        status: take::Status,
        /// One line for the user, at most 500 characters; a longer result
        /// is a file in the app's data/ that the note names.
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// The name the receipts and history keep as who settled it: shown
        /// as declared, and it grants nothing. Without it, ARTIDIR_BY names
        /// the writer.
        #[arg(long, value_name = "NAME")]
        by: Option<String>,
        /// `{ id, status, ref, revision }` as JSON.
        #[arg(long)]
        json: bool,
        /// The time of the receipt instead of the system's clock.
        #[arg(long, hide = true, value_name = "TIME")]
        now: Option<String>,
        #[command(flatten)]
        sources: Sources,
    },
    /// Print what an app's view reported: errors, rejected promises, and
    /// blocked requests.
    Logs {
        /// The app folder: a Ref, or a path inside a known source.
        app: String,
        /// At most this many entries.
        #[arg(long, value_name = "N")]
        limit: Option<u64>,
        /// Only entries since an RFC 3339 time, or a duration back from now
        /// written as a card's expect is, such as PT2M.
        #[arg(long, value_name = "TIME")]
        since: Option<String>,
        /// The entries as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Ask the desktop app to open an artifact, then return.
    Open {
        /// A Ref, or a path inside a known source.
        target: String,
        /// Print the artidir:// URL instead of handing it to the system.
        #[arg(long, hide = true)]
        print: bool,
        #[command(flatten)]
        sources: Sources,
    },
    /// Report the sources and whether each can be reached, the watcher's
    /// limits, the temporary files interrupted writes left behind, and the
    /// folders whose entry is a link artidir does not follow; writes
    /// nothing.
    Doctor {
        /// The report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Report how artidir was used on this machine: the days each app was
    /// shown, and who wrote where; reads machine state alone and writes
    /// nothing.
    Usage {
        /// The report as JSON.
        #[arg(long)]
        json: bool,
        /// The time of the report instead of the system's clock.
        #[arg(long, hide = true, value_name = "TIME")]
        now: Option<String>,
    },
    /// Serve workspace files and apps to AI clients over the Model Context
    /// Protocol; agents get what the Agents settings give them or, when any
    /// grant flag is given, what the flags give alone.
    Mcp(mcp::McpArgs),
    /// Serve the devices devices.json names, on loopback at its port while
    /// it says the listener is on, until stopped: for a machine with no
    /// desktop app.
    Serve,
    /// Manage the devices that may reach this machine's core, for a
    /// machine with no desktop app: list, add, set, renew, remove, on, off.
    #[command(subcommand)]
    Device(device::Device),
    /// Internal: the desktop app's core helper, and its device listener.
    #[command(hide = true)]
    Core(core_stdio::Options),
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = if error.use_stderr() { EXIT_USAGE } else { 0 };
            let _ = error.print();
            return ExitCode::from(code);
        }
    };
    match cli.verb {
        Verb::Version => {
            println!("artidir {}", VERSION.as_str());
            ExitCode::SUCCESS
        }
        Verb::Contract {
            sections,
            all,
            json,
        } => contract::run(&sections, all, json),
        Verb::Check {
            dirs,
            strict,
            json,
            sources,
        } => check::run(&dirs, strict, json, &sources),
        Verb::Scaffold {
            template,
            dest,
            name,
            style,
            dry_run,
            json,
            sources,
        } => scaffold::run(
            &scaffold::Request {
                template: &template,
                dest: &dest,
                name: name.as_deref(),
                style,
            },
            dry_run,
            json,
            &sources,
        ),
        Verb::Adopt {
            page,
            dest,
            name,
            dry_run,
            json,
            sources,
        } => adopt::run(
            &adopt::Request {
                page: &page,
                dest: &dest,
                name: name.as_deref(),
            },
            dry_run,
            json,
            &sources,
        ),
        Verb::Get {
            target,
            json,
            sources,
        } => files::get(&target, json, &sources),
        Verb::Put {
            target,
            base,
            create,
            from,
            by,
            run,
            propose: _,
            agent,
            json,
            sources,
        } => {
            let by = by.or_else(machine::writer_from_env);
            let run = run.or_else(machine::run_from_env);
            let writer = machine::Writer {
                by: by.as_deref(),
                run: run.as_deref(),
            };
            files::put(
                &files::Put {
                    target: &target,
                    base: base.as_deref(),
                    create,
                    from: from.as_deref(),
                    agent: agent.as_deref(),
                },
                writer,
                json,
                &sources,
            )
        }
        Verb::Delete {
            target,
            base,
            by,
            run,
            json,
            sources,
        } => {
            let by = by.or_else(machine::writer_from_env);
            let run = run.or_else(machine::run_from_env);
            let writer = machine::Writer {
                by: by.as_deref(),
                run: run.as_deref(),
            };
            files::delete(&target, &base, writer, json, &sources)
        }
        Verb::Take {
            app,
            kinds,
            max_age,
            by,
            json,
            now,
            sources,
        } => take::take(
            &take::Take {
                app: &app,
                kinds: &kinds,
                max_age: max_age.as_deref(),
                by: by.or_else(machine::writer_from_env).as_deref(),
                run: machine::run_from_env().as_deref(),
                now: now.as_deref(),
            },
            json,
            &sources,
        ),
        Verb::Settle {
            app,
            id,
            status,
            note,
            by,
            json,
            now,
            sources,
        } => take::settle(
            &take::Settle {
                app: &app,
                id: &id,
                status: status.as_str(),
                note: note.as_deref(),
                by: by.or_else(machine::writer_from_env).as_deref(),
                run: machine::run_from_env().as_deref(),
                now: now.as_deref(),
            },
            json,
            &sources,
        ),
        Verb::Logs {
            app,
            limit,
            since,
            json,
            sources,
        } => logs::run(&app, limit, since.as_deref(), json, &sources),
        Verb::Open {
            target,
            print,
            sources,
        } => open::run(&target, print, &sources),
        Verb::Doctor { json } => doctor::run(json),
        Verb::Usage { json, now } => usage::run(json, now.as_deref()),
        Verb::Mcp(args) => mcp::run(&args),
        Verb::Serve => serve::run(),
        Verb::Device(device) => device::run(device),
        Verb::Core(options) => core_stdio::run(&options),
    }
}
