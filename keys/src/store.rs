//! Where a key is kept, chosen once at `add` and named in its binding: the
//! Keychain on a Mac, the Secret Service on Linux where one answers, and,
//! with neither, a file of the user's alone in the program's folder.
//!
//! A key is kept under the name it was given and the host it was bound to,
//! together: `<name>@<host>` is the Keychain item's account and the Secret
//! Service item's `account`, under the service `artidir-keys`, and the line
//! a keys' file holds. A bindings file that was changed or moved, or found
//! in another folder through another `HOME`, can only name a key for the
//! host that key was bound to; it never leads one to another host.

use crate::context::Context;
use crate::folder::Folder;
use crate::limits::{ERRORS_MAX_BYTES, FILE_MAX_BYTES, KEY_MAX_BYTES};
use crate::problem::Problem;
use crate::process::{self, Bounds, Ended, Feed};
use crate::program::Program;
use crate::secret::Secret;
use crate::terminal::Terminal;
use crate::text::last_line;
use std::ffi::OsString;
use std::process::Command;

/// The service a key is kept under in a keychain.
pub const SERVICE: &str = "artidir-keys";
/// The keys' file, where there is no keychain.
pub const KEYS_FILE: &str = "keys";
/// The lock add and remove hold over the bindings and the keys' file.
pub const LOCK: &str = ".lock";
/// The fixed `PATH` a keychain's tool is started with.
const TOOL_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
/// The exit code `security` gives when no item matches.
const NOT_FOUND: i32 = 44;
/// The longest line `security -i` reads whole, before its newline. It
/// reads its standard input 4,095 bytes at a time and runs what is past
/// them as a command of its own, so a longer line is never written.
pub const SECURITY_LINE_MAX: usize = 4094;
/// The longest key `secret-tool store` takes on its standard input: it
/// reads at most 8,192 bytes there and says a key of that many is too
/// long, so a key is one byte shorter.
pub const SECRET_TOOL_KEY_MAX: usize = 8191;

/// Where a key is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Store {
    Keychain,
    SecretService,
    File,
}

impl Store {
    pub fn code(self) -> &'static str {
        match self {
            Store::Keychain => "keychain",
            Store::SecretService => "secret-service",
            Store::File => "file",
        }
    }

    pub fn of(code: &str) -> Option<Store> {
        Some(match code {
            "keychain" => Store::Keychain,
            "secret-service" => Store::SecretService,
            "file" => Store::File,
            _ => return None,
        })
    }

    /// As a sentence names it.
    pub fn words(self) -> &'static str {
        match self {
            Store::Keychain => "the Keychain",
            Store::SecretService => "the Secret Service",
            Store::File => "the keys' file",
        }
    }
}

/// What a key is kept under: its name and its host.
pub fn account(name: &str, host: &str) -> String {
    format!("{name}@{host}")
}

/// The label a keychain shows.
pub fn label(name: &str, host: &str) -> String {
    format!("artidir-keys: {name} for {host}")
}

fn tool(ctx: &Context, store: Store) -> (Program, Command) {
    let program = match store {
        Store::Keychain => Program::Security,
        _ => Program::SecretTool,
    };
    let mut command = Command::new(ctx.path(program));
    command.env_clear().env("PATH", TOOL_PATH);
    let env: &[(OsString, OsString)] = match store {
        Store::Keychain => &ctx.security_env,
        _ => &ctx.secret_tool_env,
    };
    for (name, value) in env {
        command.env(name, value);
    }
    (program, command)
}

fn tool_bounds(ctx: &Context) -> Bounds {
    Bounds {
        out_max: KEY_MAX_BYTES + 2,
        err_max: ERRORS_MAX_BYTES,
        within: ctx.tool_within,
    }
}

fn missing(ctx: &Context, program: Program, store: Store) -> Problem {
    Problem::cannot(
        "store_failed",
        format!(
            "{} cannot be asked: its tool is not at {}",
            store.words(),
            ctx.path(program).display()
        ),
    )
}

fn ended_words(ended: Ended) -> String {
    match ended {
        Ended::Exited(status) => match status.code() {
            Some(code) => format!("exited {code}"),
            None => "was ended by a signal".into(),
        },
        Ended::TooMuch => "wrote more than a key".into(),
        Ended::TimedOut => "did not answer in time, and was ended".into(),
    }
}

/// The key bound as `name` to `host`, as `store` keeps it. Any answer but
/// the key says what happened; nothing is sent then.
pub fn read(
    ctx: &Context,
    folder: Option<&Folder>,
    store: Store,
    name: &str,
    host: &str,
) -> Result<Secret, Problem> {
    let account = account(name, host);
    let mut key = match store {
        Store::File => {
            let Some(folder) = folder else {
                return Err(no_key(store, name));
            };
            read_file(folder, &account)?.ok_or_else(|| no_key(store, name))?
        }
        Store::Keychain | Store::SecretService => {
            let (program, mut command) = tool(ctx, store);
            match store {
                Store::Keychain => {
                    command.args(["find-generic-password", "-s", SERVICE, "-a", &account, "-w"])
                }
                _ => command.args(["lookup", "service", SERVICE, "account", &account]),
            };
            let done = match process::run(command, Feed::Nothing, tool_bounds(ctx)) {
                Ok(done) => done,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(missing(ctx, program, store));
                }
                Err(e) => {
                    return Err(Problem::cannot(
                        "store_failed",
                        format!("{} could not be asked: {e}", store.words()),
                    ));
                }
            };
            let code = match done.ended {
                Ended::Exited(status) => status.code(),
                _ => None,
            };
            let found = match (store, code) {
                (_, Some(0)) => true,
                (Store::Keychain, Some(NOT_FOUND)) => return Err(no_key(store, name)),
                // libsecret's tool says nothing and exits 1 when no item
                // matches, and also when the keyring's unlock was
                // dismissed; it names any other error.
                (Store::SecretService, Some(1))
                    if done.err.as_bytes().iter().all(u8::is_ascii_whitespace) =>
                {
                    return Err(Problem::cannot(
                        "store_gave_nothing",
                        format!(
                            "the Secret Service gave no key for {name}: it holds none at its host, or its keyring stayed locked. Unlock it and send again, or add the key again"
                        ),
                    ));
                }
                _ => false,
            };
            if !found {
                let said = last_line(done.err.as_bytes());
                return Err(Problem::cannot(
                    "store_failed",
                    format!(
                        "{} did not give the key of {name}: its tool {}{}",
                        store.words(),
                        ended_words(done.ended),
                        if said.is_empty() {
                            String::new()
                        } else {
                            format!(": {said}")
                        }
                    ),
                ));
            }
            done.out
        }
    };
    key.strip_last(b'\n');
    if !crate::grammar::is_key(key.as_bytes()) {
        return Err(Problem::cannot(
            "key_invalid",
            format!(
                "{} gave no key artidir-keys can send for {name}: a key is 1 to {KEY_MAX_BYTES} visible ASCII characters with no space",
                store.words()
            ),
        ));
    }
    Ok(key)
}

fn no_key(store: Store, name: &str) -> Problem {
    Problem::cannot(
        "no_key_in_store",
        format!(
            "{} holds no key for {name} at its host: remove it and add it again",
            store.words()
        ),
    )
}

/// The first line of the keys' file: what it is, for whoever opens it.
pub const KEYS_FILE_HEAD: &str = "# artidir-keys: the keys it sends where this machine has no keychain, one `<name>@<host> <key>` a line. Any program running as this user can read this file.\n";

/// The key under `account` in the keys' file.
fn read_file(folder: &Folder, account: &str) -> Result<Option<Secret>, Problem> {
    let Some(bytes) = folder.read(KEYS_FILE, FILE_MAX_BYTES)? else {
        return Ok(None);
    };
    for line in bytes.as_bytes().split(|b| *b == b'\n') {
        if line.starts_with(b"#") {
            continue;
        }
        if let Some(rest) = line
            .strip_prefix(account.as_bytes())
            .and_then(|r| r.strip_prefix(b" "))
        {
            return Ok(Some(Secret::new(rest.to_vec())));
        }
    }
    Ok(None)
}

/// The keys' file with `account`'s line put in (`Some`) or taken out.
fn rewrite_file(folder: &Folder, account: &str, key: Option<&Secret>) -> Result<(), Problem> {
    let old = folder.read(KEYS_FILE, FILE_MAX_BYTES)?;
    let mut new = Secret::with_capacity(old.as_ref().map_or(0, Secret::len) + KEY_MAX_BYTES + 512);
    new.extend(KEYS_FILE_HEAD.as_bytes());
    if let Some(old) = &old {
        for line in old.as_bytes().split(|b| *b == b'\n') {
            let mine = line
                .strip_prefix(account.as_bytes())
                .is_some_and(|r| r.first() == Some(&b' '));
            if line.is_empty() || line.starts_with(b"#") || mine {
                continue;
            }
            new.extend(line);
            new.extend(b"\n");
        }
    }
    if let Some(key) = key {
        new.extend(account.as_bytes());
        new.extend(b" ");
        new.extend(key.as_bytes());
        new.extend(b"\n");
    }
    folder.replace(KEYS_FILE, new.as_bytes())
}

/// The store `add` keeps a new key in, and, for the keys' file, why no
/// keychain answered.
pub fn choose(ctx: &Context) -> (Store, Option<String>) {
    if ctx.mac {
        return (Store::Keychain, None);
    }
    let (program, mut command) = tool(ctx, Store::SecretService);
    command.args([
        "lookup",
        "service",
        SERVICE,
        "account",
        "artidir-keys-probe",
    ]);
    match process::run(command, Feed::Nothing, tool_bounds(ctx)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            Store::File,
            Some(format!(
                "no Secret Service tool at {}",
                ctx.path(program).display()
            )),
        ),
        Err(e) => (
            Store::File,
            Some(format!("the Secret Service's tool could not start: {e}")),
        ),
        Ok(done) => {
            let quiet = done.err.as_bytes().iter().all(u8::is_ascii_whitespace);
            match done.ended {
                Ended::Exited(status)
                    if status.code() == Some(0) || (status.code() == Some(1) && quiet) =>
                {
                    (Store::SecretService, None)
                }
                ended => {
                    let said = last_line(done.err.as_bytes());
                    (
                        Store::File,
                        Some(format!(
                            "no Secret Service answered: its tool {}{}",
                            ended_words(ended),
                            if said.is_empty() {
                                String::new()
                            } else {
                                format!(": {said}")
                            }
                        )),
                    )
                }
            }
        }
    }
}

/// `bytes` within double quotes, as `security -i` reads an argument: a
/// backslash takes the byte after it as it is, and every other byte
/// stands for itself.
pub fn security_quote(out: &mut Secret, bytes: &[u8]) {
    out.extend(b"\"");
    let mut run = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' || b == b'\\' {
            out.extend(&bytes[run..i]);
            out.extend(b"\\");
            run = i;
        }
    }
    out.extend(&bytes[run..]);
    out.extend(b"\"");
}

/// The one command `security -i` is given on its standard input to keep
/// `key`, with its newline: the key is never one of the tool's arguments
/// and never in its environment.
pub fn security_line(account: &str, label: &str, key: &Secret) -> Secret {
    let mut line = Secret::with_capacity(2 * key.len() + account.len() + label.len() + 128);
    line.extend(b"add-generic-password -s ");
    security_quote(&mut line, SERVICE.as_bytes());
    line.extend(b" -a ");
    security_quote(&mut line, account.as_bytes());
    line.extend(b" -l ");
    security_quote(&mut line, label.as_bytes());
    line.extend(b" -U -w ");
    security_quote(&mut line, key.as_bytes());
    line.extend(b"\n");
    line
}

/// Asks for a key at the terminal without echo, twice, and checks it:
/// both questions are asked in one span without echo, and both answers
/// are read before either is judged, so a second copy pasted after a key
/// that is refused is read here and never goes on to the shell.
fn ask(terminal: &mut dyn Terminal, name: &str, host: &str) -> Result<Secret, Problem> {
    let mut quiet = terminal.quiet()?;
    let key = quiet.hidden(&format!(
        "The key for {name}, sent to {host} (it is not shown): "
    ))?;
    let again = quiet.hidden("The same key again: ")?;
    if !crate::grammar::is_key(key.as_bytes()) {
        return Err(Problem::refused(
            "key_invalid",
            format!("a key is 1 to {KEY_MAX_BYTES} visible ASCII characters with no space"),
        ));
    }
    if again.as_bytes() != key.as_bytes() {
        return Err(Problem::refused(
            "key_invalid",
            "the two keys typed differ; nothing was kept",
        ));
    }
    Ok(key)
}

/// What a tool said on its error output, with the key's text taken out
/// before it is cut to be shown. A line the bound cut is left out whole,
/// since it may end in part of the key.
fn said_by(key: &Secret, err: &Secret) -> String {
    let text = Secret::text_of(err.as_bytes());
    let mut text = text.as_text();
    if err.len() >= ERRORS_MAX_BYTES {
        text = &text[..text.rfind('\n').unwrap_or(0)];
    }
    let text = key.scrub(text);
    // `security -i` ends a failed command with `<command>: returned <n>`,
    // after the words that say why: those are the ones to show.
    let why: String = text
        .lines()
        .filter(|l| !is_returned(l))
        .collect::<Vec<_>>()
        .join("\n");
    let said = match last_line(why.as_bytes()) {
        said if said.is_empty() => last_line(text.as_bytes()),
        said => said,
    };
    if said.is_empty() {
        String::new()
    } else {
        format!(": {said}")
    }
}

/// Whether `line` is how `security -i` ends a command: `<command>:
/// returned <n>`.
fn is_returned(line: &str) -> bool {
    line.trim()
        .split_once(": returned ")
        .is_some_and(|(cmd, n)| {
            !cmd.is_empty()
                && !cmd.contains(' ')
                && n.trim_start_matches('-')
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                && !n.trim_start_matches('-').is_empty()
        })
}

/// Keeps a new key bound as `name` to `host` in `store`. artidir-keys asks
/// for it at the terminal without echo, twice, for every store; a
/// keychain's tool is given it on its standard input, and the key it then
/// keeps is read back as `send` reads it and compared with the one typed:
/// a key is kept whole or not at all. The caller holds the folder's lock.
pub fn add(
    ctx: &Context,
    folder: &Folder,
    store: Store,
    name: &str,
    host: &str,
    terminal: &mut dyn Terminal,
) -> Result<(), Problem> {
    let account = account(name, host);
    let key = ask(terminal, name, host)?;
    let (program, mut command) = match store {
        Store::File => return rewrite_file(folder, &account, Some(&key)),
        Store::Keychain | Store::SecretService => tool(ctx, store),
    };
    let label = label(name, host);
    let input = match store {
        Store::Keychain => {
            let line = security_line(&account, &label, &key);
            if line.len() - 1 > SECURITY_LINE_MAX {
                let escapes = key
                    .as_bytes()
                    .iter()
                    .filter(|b| **b == b'"' || **b == b'\\')
                    .count();
                let around = line.len() - 1 - (key.len() + escapes);
                let room = SECURITY_LINE_MAX.saturating_sub(around);
                return Err(Problem::refused(
                    "key_too_long",
                    format!(
                        "the Keychain's tool reads a key in a line of at most {SECURITY_LINE_MAX} bytes, and this key, with its name and host, takes {}: with this name and host it takes a key of up to {} characters, each \" or \\ counted twice. Nothing was kept",
                        line.len() - 1,
                        room
                    ),
                ));
            }
            command.arg("-i");
            line
        }
        _ => {
            if key.len() > SECRET_TOOL_KEY_MAX {
                return Err(Problem::refused(
                    "key_too_long",
                    format!(
                        "the Secret Service's tool takes a key of at most {SECRET_TOOL_KEY_MAX} characters on its standard input, and this one has {}. Nothing was kept",
                        key.len()
                    ),
                ));
            }
            command.args([
                "store",
                &format!("--label={label}"),
                "service",
                SERVICE,
                "account",
                &account,
            ]);
            Secret::new(key.as_bytes().to_vec())
        }
    };
    let done = match process::run(command, Feed::Stdin(input), tool_bounds(ctx)) {
        Ok(done) => done,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(missing(ctx, program, store));
        }
        Err(e) => {
            return Err(Problem::cannot(
                "store_failed",
                format!(
                    "{} could not be asked: {e}; nothing was kept",
                    store.words()
                ),
            ));
        }
    };
    match done.ended {
        Ended::Exited(status) if status.success() => {}
        // A tool that failed may have kept it all the same.
        Ended::Exited(status) => {
            return Err(taken_out(
                ctx,
                folder,
                store,
                name,
                host,
                "store_failed",
                format!(
                    "{} was given the key, and its tool {}{}",
                    store.words(),
                    ended_words(Ended::Exited(status)),
                    said_by(&key, &done.err)
                ),
            ));
        }
        ended => {
            return Err(taken_out(
                ctx,
                folder,
                store,
                name,
                host,
                "store_failed",
                format!(
                    "{} was given the key, and its tool {}",
                    store.words(),
                    ended_words(ended)
                ),
            ));
        }
    }
    match read(ctx, Some(folder), store, name, host) {
        Ok(kept) if kept.as_bytes() == key.as_bytes() => Ok(()),
        Ok(kept) => Err(taken_out(
            ctx,
            folder,
            store,
            name,
            host,
            "key_not_kept_whole",
            format!(
                "{} kept a key of {} characters, not the {} typed",
                store.words(),
                kept.len(),
                key.len()
            ),
        )),
        Err(problem) => Err(taken_out(
            ctx,
            folder,
            store,
            name,
            host,
            "key_not_checked",
            format!(
                "{} was given the key and could not give it back to be checked ({})",
                store.words(),
                key.scrub(&problem.words)
            ),
        )),
    }
}

/// A key `add` gave a store and does not bind: it is taken out again, and
/// the words say whether it was.
fn taken_out(
    ctx: &Context,
    folder: &Folder,
    store: Store,
    name: &str,
    host: &str,
    code: &'static str,
    what: String,
) -> Problem {
    let then = match remove(ctx, folder, store, name, host) {
        Ok(()) => {
            "whatever it kept was taken out, and nothing was bound: a key is kept whole or not at all"
                .to_owned()
        }
        Err(problem) => format!(
            "it could not be taken out ({}), and nothing was bound: if the store holds it, take it out by hand, {}",
            problem.words,
            match store {
                Store::Keychain => format!(
                    "security delete-generic-password -s {SERVICE} -a {}",
                    account(name, host)
                ),
                _ => format!(
                    "secret-tool clear service {SERVICE} account {}",
                    account(name, host)
                ),
            }
        ),
    };
    Problem::cannot(code, format!("{what}; {then}"))
}

/// Takes the key bound as `name` to `host` out of `store`. A key that is
/// not there is gone already. The caller holds the folder's lock.
pub fn remove(
    ctx: &Context,
    folder: &Folder,
    store: Store,
    name: &str,
    host: &str,
) -> Result<(), Problem> {
    let account = account(name, host);
    if store == Store::File {
        return rewrite_file(folder, &account, None);
    }
    let (program, mut command) = tool(ctx, store);
    match store {
        Store::Keychain => command.args(["delete-generic-password", "-s", SERVICE, "-a", &account]),
        _ => command.args(["clear", "service", SERVICE, "account", &account]),
    };
    let done = match process::run(command, Feed::Nothing, tool_bounds(ctx)) {
        Ok(done) => done,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(missing(ctx, program, store));
        }
        Err(e) => {
            return Err(Problem::cannot(
                "store_failed",
                format!("{} could not be asked: {e}", store.words()),
            ));
        }
    };
    match (store, done.ended) {
        (_, Ended::Exited(s)) if s.code() == Some(0) => Ok(()),
        (Store::Keychain, Ended::Exited(s)) if s.code() == Some(NOT_FOUND) => Ok(()),
        (_, ended) => {
            let said = last_line(done.err.as_bytes());
            Err(Problem::cannot(
                "store_failed",
                format!(
                    "{} did not take the key of {name} out: its tool {}{}",
                    store.words(),
                    ended_words(ended),
                    if said.is_empty() {
                        String::new()
                    } else {
                        format!(": {said}")
                    }
                ),
            ))
        }
    }
}
