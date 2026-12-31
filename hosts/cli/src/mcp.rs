//! `artidir mcp` (`spec/mcp.md`): the MCP host over standard input and
//! output, or over Streamable HTTP on a loopback address with a bearer
//! token, with the desktop app's Agents settings (`agents.json`) as its
//! grants: the shared set, or, with `--as <name>`, the set named for that
//! agent alone; or, when any grant flag is given, with the grants its flags
//! give alone. Nothing is readable until one of them shows it.

use crate::{EXIT_INTERNAL, EXIT_USAGE, Sources, machine};
use artidir_core::rpc::{McpGrants, SecretError, read_secret, write_secret};
use artidir_mcp::{Options, Server};
use clap::{ArgGroup, Args};
use std::fs::File;
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

/// The bytes of a token `artidir mcp` makes.
const TOKEN_RANDOM_BYTES: usize = 32;
/// The shortest and longest token a token file may hold.
const TOKEN_MIN: usize = 32;
const TOKEN_MAX: usize = 1024;

#[derive(Args)]
#[command(group(ArgGroup::new("transport").required(true).args(["stdio", "http"])))]
pub struct McpArgs {
    /// Serve over standard input and output.
    #[arg(long)]
    stdio: bool,
    /// Serve Streamable HTTP at a loopback address, such as 127.0.0.1:7788.
    #[arg(long, value_name = "ADDR", requires = "token_file")]
    http: Option<String>,
    /// The file that holds the bearer token for --http; made, readable by
    /// you alone, when it does not exist.
    #[arg(long = "token-file", value_name = "FILE", requires = "http")]
    token_file: Option<PathBuf>,
    /// Read and list every source.
    #[arg(long)]
    read_all: bool,
    /// Read and list at and below a Ref (repeatable).
    #[arg(long = "read", value_name = "REF")]
    read: Vec<String>,
    /// Expose each app at or under a Ref as an MCP App (repeatable).
    #[arg(long = "app", value_name = "REF")]
    apps: Vec<String>,
    /// Save in the data/ folder of each app at or under a Ref; alone, of
    /// every app (repeatable).
    #[arg(
        long = "allow-write",
        value_name = "REF",
        num_args = 0..=1,
        default_missing_value = ""
    )]
    allow_write: Vec<String>,
    /// Change the files outside data/ of each app at or under a Ref
    /// (repeatable).
    #[arg(long = "allow-code", value_name = "REF")]
    allow_code: Vec<String>,
    /// Create new text files directly inside a folder (repeatable).
    #[arg(long = "allow-create", value_name = "REF")]
    allow_create: Vec<String>,
    /// Let agents create new apps in main:apps.
    #[arg(long)]
    allow_create_apps: bool,
    /// Let the model save, not only app views.
    #[arg(long)]
    model_writes: bool,
    /// Serve as the agent with this name: its grants are its own set in the
    /// Agents settings alone, and its writes carry the name.
    #[arg(
        long = "as",
        value_name = "NAME",
        conflicts_with_all = [
            "read_all", "read", "apps", "allow_write", "allow_code",
            "allow_create", "allow_create_apps", "model_writes",
        ]
    )]
    agent: Option<String>,
    #[command(flatten)]
    sources: Sources,
}

impl McpArgs {
    fn grants(&self) -> McpGrants {
        let (everywhere, edit): (Vec<&String>, Vec<&String>) =
            self.allow_write.iter().partition(|r| r.is_empty());
        McpGrants {
            read_all: self.read_all,
            read: self.read.clone(),
            apps: self.apps.clone(),
            edit: edit.into_iter().cloned().collect(),
            edit_everywhere: !everywhere.is_empty(),
            code: self.allow_code.clone(),
            create: self.allow_create.clone(),
            create_apps: self.allow_create_apps,
            ..McpGrants::default()
        }
    }
}

/// How the host is reached: its standard input and output, or a loopback
/// address with the token a client must carry.
enum Transport {
    Stdio,
    Http { address: SocketAddr, token: String },
}

fn usage(error: &str) -> ExitCode {
    eprintln!("artidir mcp: {error}");
    ExitCode::from(EXIT_USAGE)
}

pub fn run(args: &McpArgs) -> ExitCode {
    let transport = match (&args.http, &args.token_file, args.stdio) {
        (Some(address), Some(file), false) => {
            let address = match loopback(address) {
                Ok(address) => address,
                Err(error) => return usage(&error),
            };
            match token(file) {
                Ok(token) => Transport::Http { address, token },
                Err(error) => return usage(&error),
            }
        }
        (None, None, true) => Transport::Stdio,
        _ => return usage("serve with --stdio alone, or with --http and --token-file"),
    };
    let grants = args.grants();
    // Any grant flag replaces the settings file (`spec/mcp.md` §2).
    let from_settings = grants == McpGrants::default() && !args.model_writes;
    let d = match machine::dispatcher(&args.sources) {
        Ok(d) => Arc::new(d),
        Err(failure) => return failure.report("mcp", false),
    };
    let options = Options {
        grants,
        model_writes: args.model_writes,
        from_settings,
        agent: args.agent.clone(),
    };
    let server = match &transport {
        Transport::Stdio => Server::new(d, options),
        Transport::Http { .. } => Server::for_http(d, options),
    };
    let server = match server {
        Ok(server) => server,
        Err(error) => return usage(&error.to_string()),
    };
    let served = match transport {
        Transport::Stdio => artidir_mcp::run_stdio(server),
        Transport::Http { address, token } => {
            artidir_mcp::run_http(server, address, &token, |bound| {
                eprintln!("artidir mcp: serving http://{bound}{}", artidir_mcp::PATH);
            })
        }
    };
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("artidir mcp: {error}");
            ExitCode::from(EXIT_INTERNAL)
        }
    }
}

/// `--http`'s address: an IP address and port on the loopback interface
/// (`spec/mcp.md` §1). A name, even `localhost`, is refused, since it could
/// resolve elsewhere.
fn loopback(text: &str) -> Result<SocketAddr, String> {
    let address: SocketAddr = text.parse().map_err(|_| {
        format!("--http takes an address and port, such as 127.0.0.1:7788, not {text:?}")
    })?;
    if !address.ip().is_loopback() {
        return Err(format!(
            "{address} is not a loopback address; the MCP host listens on loopback only"
        ));
    }
    Ok(address)
}

/// The bearer token in `path` (`spec/mcp.md` §1), read through the core,
/// which opens the file once, follows no link, and takes it only as a
/// regular file of this user's with no group or other permission bits and
/// no access control list. An absent file is made the same way, holding
/// 32 random bytes as hex, and never replaces one that appeared meanwhile.
/// An existing one holds one token of 32 to 1,024 visible ASCII
/// characters. Neither the token nor the file's text is ever printed.
fn token(path: &Path) -> Result<String, String> {
    let bytes = match read_secret(path, TOKEN_MAX as u64 + 64) {
        Ok(bytes) => bytes,
        Err(SecretError::Absent) => return made(path),
        Err(SecretError::TooLarge) => return Err(too_long_or_short(path)),
        Err(error) => return Err(refusal(path, &error)),
    };
    let text = String::from_utf8(bytes).map_err(|_| too_long_or_short(path))?;
    let token = text.trim_matches(|c: char| c.is_ascii_whitespace());
    let visible = token.bytes().all(|b| b.is_ascii_graphic());
    if !(TOKEN_MIN..=TOKEN_MAX).contains(&token.len()) || !visible {
        return Err(too_long_or_short(path));
    }
    Ok(token.to_owned())
}

fn too_long_or_short(path: &Path) -> String {
    format!(
        "{} must hold one token of {TOKEN_MIN} to {TOKEN_MAX} visible ASCII characters",
        path.display()
    )
}

/// Why a token file is refused, naming the file but never its text.
fn refusal(path: &Path, error: &SecretError) -> String {
    let shown = path.display();
    match error {
        SecretError::Link => {
            format!("{shown} is a symbolic link; name the file itself")
        }
        SecretError::NotRegular => format!("{shown} is not a regular file"),
        SecretError::NotYours => {
            format!("{shown} belongs to another user; a token file must be yours")
        }
        SecretError::Shared => {
            format!("{shown} may be read or changed by others; make it yours alone with chmod 600")
        }
        SecretError::Acl => format!(
            "{shown} has an access control list, which may let others read it; remove it with chmod -N"
        ),
        SecretError::Exists => format!("{shown} appeared while it was being made; run again"),
        SecretError::Absent | SecretError::TooLarge => too_long_or_short(path),
        SecretError::Io(kind) => format!("{shown}: {}", std::io::Error::from(*kind)),
    }
}

/// A new token in a new file at `path`, made by the core.
fn made(path: &Path) -> Result<String, String> {
    let mut bytes = [0u8; TOKEN_RANDOM_BYTES];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(|error| format!("no randomness for a token: {error}"))?;
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    write_secret(path, format!("{token}\n").as_bytes()).map_err(|e| refusal(path, &e))?;
    eprintln!("artidir mcp: made a new token in {}", path.display());
    Ok(token)
}
