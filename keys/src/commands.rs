//! The commands: `add`, `list`, `remove`, `send`, and `log`. Each takes the
//! context, its arguments, and where it reads and writes, and gives the
//! exit code. `README.md` owns what each does.

use crate::bindings::{self, Binding};
use crate::context::Context;
use crate::curl::{self, Origin, Request};
use crate::folder::{Folder, random_hex};
use crate::grammar::{self, DEFAULT_FORM, HeaderForm};
use crate::limits::{
    ERRORS_MAX_BYTES, HEADERS_MAX, KEYS_MAX, KEYS_REQUEST_MAX_BYTES, KEYS_RESPONSE_MAX_BYTES,
};
use crate::log::{self, Use};
use crate::problem::{ANSWERED, OK, Problem, REFUSED, USAGE};
use crate::process::{self, Bounds, Ended, Feed, Filled};
use crate::program::Program;
use crate::secret::Secret;
use crate::store::{self, Store};
use crate::text::{last_line, shown};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

pub const USAGE_TEXT: &str = "usage:
  artidir-keys add <name> --host <host> [--header '<Name>: <prefix>{}<suffix>'] [--allow-header <name>]...
  artidir-keys list [--json]
  artidir-keys remove <name>
  artidir-keys send <name> <method> <path> [--host <host>] [--for <ref>] [--header '<Name>: <value>']... [--json] < body
  artidir-keys log [--json]
  artidir-keys version";

/// Where a command reads and writes.
pub struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    /// What `send` reads its body from.
    pub input: Box<dyn Read + Send>,
}

fn say(io: &mut Io<'_>, text: &str) {
    let _ = writeln!(io.err, "artidir-keys: {text}");
}

/// Says why a command stopped, and, with `--json`, writes it as a report.
fn stop(io: &mut Io<'_>, json: bool, problem: &Problem) -> u8 {
    say(io, &problem.words);
    if problem.exit == USAGE {
        let _ = writeln!(io.err, "{USAGE_TEXT}");
    }
    if json {
        let _ = writeln!(
            io.out,
            "{}",
            json!({ "error": { "code": problem.code, "message": problem.words } })
        );
    }
    problem.exit
}

/// Runs the command `args` names, with core files off. Every command but
/// `version` refuses to run as root, before it reads anything.
pub fn run(ctx: &Context, args: &[String], now: i64, mut io: Io<'_>) -> u8 {
    process::no_cores();
    let Some((verb, rest)) = args.split_first() else {
        let _ = writeln!(io.err, "{USAGE_TEXT}");
        return USAGE;
    };
    if verb == "version" && rest.is_empty() {
        let _ = writeln!(io.out, "artidir-keys {}", env!("CARGO_PKG_VERSION"));
        return OK;
    }
    let json = rest.iter().any(|a| a == "--json");
    if ctx.is_root() {
        return stop(
            &mut io,
            json,
            &Problem::refused(
                "root",
                "artidir-keys does not run as root: run it as the user whose keys these are",
            ),
        );
    }
    let done = match verb.as_str() {
        "add" => add(ctx, rest, &mut io),
        "list" => list(ctx, rest, &mut io),
        "remove" => remove(ctx, rest, &mut io),
        "send" => return send(ctx, rest, now, &mut io),
        "log" => show_log(ctx, rest, &mut io),
        _ => Err(Problem::usage(format!(
            "`{}` is not a command",
            shown(verb, 40)
        ))),
    };
    match done {
        Ok(code) => code,
        Err(problem) => stop(&mut io, json, &problem),
    }
}

/// The options and operands of one command.
struct Parsed {
    operands: Vec<String>,
    options: Vec<(String, String)>,
    json: bool,
}

/// Splits `args` into operands and options: `takes` names the options that
/// take a value, `--json` is a flag where `json` allows it.
fn parse(args: &[String], takes: &[&str], json: bool) -> Result<Parsed, Problem> {
    let mut parsed = Parsed {
        operands: Vec::new(),
        options: Vec::new(),
        json: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if json && arg == "--json" {
            parsed.json = true;
        } else if takes.contains(&arg.as_str()) {
            let value = it
                .next()
                .ok_or_else(|| Problem::usage(format!("{arg} takes a value")))?;
            parsed.options.push((arg.clone(), value.clone()));
        } else if arg.starts_with("--") {
            return Err(Problem::usage(format!(
                "`{}` is not an option here",
                shown(arg, 40)
            )));
        } else {
            parsed.operands.push(arg.clone());
        }
    }
    Ok(parsed)
}

impl Parsed {
    fn one(&self, option: &str) -> Result<Option<&str>, Problem> {
        let mut values = self.options.iter().filter(|(o, _)| o == option);
        let first = values.next().map(|(_, v)| v.as_str());
        if values.next().is_some() {
            return Err(Problem::usage(format!("{option} is given once")));
        }
        Ok(first)
    }

    fn all(&self, option: &str) -> Vec<String> {
        self.options
            .iter()
            .filter(|(o, _)| o == option)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

fn name_operand(name: &str) -> Result<(), Problem> {
    if grammar::is_name(name) {
        Ok(())
    } else {
        Err(Problem::usage(format!(
            "`{}` is not a key's name: 1 to 64 lowercase letters, digits, and hyphens, beginning with a letter or a digit",
            shown(name, 80)
        )))
    }
}

fn add(ctx: &Context, args: &[String], io: &mut Io<'_>) -> Result<u8, Problem> {
    let parsed = parse(args, &["--host", "--header", "--allow-header"], false)?;
    let [name] = parsed.operands.as_slice() else {
        return Err(Problem::usage("add takes one name"));
    };
    name_operand(name)?;
    let host = parsed
        .one("--host")?
        .ok_or_else(|| Problem::usage("add takes --host, the one host the key is sent to"))?;
    if !grammar::is_host(host) {
        return Err(Problem::usage(format!(
            "`{}` is not a host as a manifest's network writes one: lowercase, no scheme, port, path, or wildcard",
            shown(host, 80)
        )));
    }
    let form = HeaderForm::parse(parsed.one("--header")?.unwrap_or(DEFAULT_FORM))
        .map_err(Problem::usage)?;
    let allow = parsed.all("--allow-header");
    bindings::check_allow(&allow, &form).map_err(Problem::usage)?;
    if !ctx.stdin_terminal {
        return Err(Problem::refused(
            "no_terminal",
            "add asks for the key at the terminal, never from an argument, the environment, or a pipe: run it in a terminal",
        ));
    }
    let folder = Folder::make(&ctx.folder, ctx.uid)?;
    let _lock = folder.lock(store::LOCK)?;
    let bindings = bindings::read(Some(&folder))?;
    if bindings.find(name).is_some() {
        return Err(Problem::refused(
            "already_bound",
            format!("{name} is bound already: artidir-keys remove {name} first"),
        ));
    }
    if bindings.raw.len() >= KEYS_MAX {
        return Err(Problem::refused(
            "too_many",
            format!("artidir-keys keeps at most {KEYS_MAX} keys"),
        ));
    }
    let (store, why) = store::choose(ctx);
    let mut terminal = ctx.terminal();
    store::add(ctx, &folder, store, name, host, terminal.as_mut())?;
    let binding = Binding {
        name: name.clone(),
        host: host.to_owned(),
        form,
        allow,
        store,
    };
    let mut raw = bindings.raw;
    raw.push(binding.json());
    if let Err(problem) = bindings::write(&folder, raw) {
        let undone = store::remove(ctx, &folder, store, name, host).is_ok();
        return Err(Problem::cannot(
            problem.code,
            format!(
                "{}; {}",
                problem.words,
                if undone {
                    "the key was taken out of its store again"
                } else {
                    "the key is still in its store"
                }
            ),
        ));
    }
    let _ = writeln!(
        io.out,
        "{name} is bound to {host}, sent as {}.",
        binding.form.text()
    );
    match store {
        Store::File => {
            let _ = writeln!(
                io.out,
                "Its key is in {}, a file only you may read or write; any program running as you can read it. No keychain answered: {}.",
                shown(&folder.path.join(store::KEYS_FILE).to_string_lossy(), 400),
                why.unwrap_or_default()
            );
        }
        Store::Keychain => {
            let _ = writeln!(
                io.out,
                "Its key is in the Keychain. Any program running as you can read it there with no prompt, by {} as artidir-keys does; a script that calls artidir-keys is never handed it.",
                crate::program::SECURITY
            );
        }
        Store::SecretService => {
            let _ = writeln!(
                io.out,
                "Its key is in the Secret Service. Any program running as you can read it there while the keyring is unlocked; a script that calls artidir-keys is never handed it."
            );
        }
    }
    Ok(OK)
}

fn list(ctx: &Context, args: &[String], io: &mut Io<'_>) -> Result<u8, Problem> {
    let parsed = parse(args, &[], true)?;
    if !parsed.operands.is_empty() {
        return Err(Problem::usage("list takes no operand"));
    }
    let folder = Folder::open(&ctx.folder, ctx.uid)?;
    let bindings = bindings::read(folder.as_ref())?;
    if parsed.json {
        let keys: Vec<Value> = bindings.valid().map(Binding::json).collect();
        let unusable: Vec<Value> = bindings
            .entries
            .iter()
            .filter_map(|e| e.as_ref().err())
            .map(|(name, why)| json!({ "name": name, "why": why }))
            .collect();
        let _ = writeln!(io.out, "{}", json!({ "keys": keys, "unusable": unusable }));
        return Ok(OK);
    }
    if bindings.entries.is_empty() {
        let _ = writeln!(
            io.out,
            "No key is named. artidir-keys add <name> --host <host> names one."
        );
    }
    for entry in &bindings.entries {
        match entry {
            Ok(b) => {
                let allow = if b.allow.is_empty() {
                    String::new()
                } else {
                    format!("  lets a caller set {}", b.allow.join(", "))
                };
                let _ = writeln!(
                    io.out,
                    "{}  {}  {}  in {}{allow}",
                    b.name,
                    b.host,
                    b.form.text(),
                    b.store.words()
                );
            }
            Err((name, why)) => {
                let _ = writeln!(
                    io.out,
                    "{}  not usable: {}",
                    shown(name, 64),
                    shown(why, 200)
                );
            }
        }
    }
    Ok(OK)
}

fn remove(ctx: &Context, args: &[String], io: &mut Io<'_>) -> Result<u8, Problem> {
    let parsed = parse(args, &[], false)?;
    let [name] = parsed.operands.as_slice() else {
        return Err(Problem::usage("remove takes one name"));
    };
    name_operand(name)?;
    let no_key = || {
        Problem::refused(
            "no_key",
            format!("no key is named {name}: artidir-keys list shows them"),
        )
    };
    let folder = Folder::open(&ctx.folder, ctx.uid)?.ok_or_else(no_key)?;
    let _lock = folder.lock(store::LOCK)?;
    let bindings = bindings::read(Some(&folder))?;
    let found = bindings.find(name).ok_or_else(no_key)?;
    let touched = match found {
        Ok(binding) => {
            store::remove(ctx, &folder, binding.store, name, &binding.host).map_err(|p| {
                Problem {
                    words: format!("{}; the binding stays", p.words),
                    ..p
                }
            })?;
            true
        }
        Err(_) => false,
    };
    let raw: Vec<Value> = bindings
        .raw
        .into_iter()
        .filter(|v| v["name"].as_str() != Some(name.as_str()))
        .collect();
    bindings::write(&folder, raw)?;
    let _ = writeln!(
        io.out,
        "{name} is no longer bound{}.",
        if touched {
            ", and its key is out of its store"
        } else {
            "; its binding was not one artidir-keys could read, so no store was touched"
        }
    );
    Ok(OK)
}

fn show_log(ctx: &Context, args: &[String], io: &mut Io<'_>) -> Result<u8, Problem> {
    let parsed = parse(args, &[], true)?;
    if !parsed.operands.is_empty() {
        return Err(Problem::usage("log takes no operand"));
    }
    let folder = Folder::open(&ctx.folder, ctx.uid)?;
    let uses = log::read(folder.as_ref())?;
    if parsed.json {
        let _ = writeln!(io.out, "{}", json!({ "uses": uses }));
        return Ok(OK);
    }
    for u in &uses {
        let text = |k: &str| shown(u[k].as_str().unwrap_or("-"), 300);
        let status = u["status"]
            .as_u64()
            .map_or("-".to_owned(), |s| s.to_string());
        let mut who = String::new();
        for (key, word) in [("for", "for"), ("by", "by"), ("run", "run")] {
            if let Some(v) = u[key].as_str() {
                who.push_str(&format!("  {word} {}", shown(v, 256)));
            }
        }
        let _ = writeln!(
            io.out,
            "{}  {}  {} {}{}  {status}  {}  {} B sent, {} B back{who}",
            text("at"),
            text("name"),
            text("method"),
            text("host"),
            text("path"),
            text("outcome"),
            u["sent"].as_u64().unwrap_or(0),
            u["received"].as_u64().unwrap_or(0),
        );
    }
    Ok(OK)
}

/// The body on standard input, at most `KeysRequestMaxBytes`, within the
/// time `send` has. None is read from a terminal.
fn body(ctx: &Context, io: &mut Io<'_>) -> Result<Vec<u8>, Problem> {
    if ctx.stdin_terminal {
        return Ok(Vec::new());
    }
    let mut input = std::mem::replace(&mut io.input, Box::new(std::io::empty()));
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = (&mut input)
            .take(KEYS_REQUEST_MAX_BYTES + 1)
            .read_to_end(&mut bytes);
        let _ = tx.send(read.map(|_| bytes));
    });
    let bytes = match rx.recv_timeout(ctx.send_within) {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) => {
            return Err(Problem::cannot(
                "body_unreadable",
                format!("the body could not be read: {e}"),
            ));
        }
        Err(_) => {
            return Err(Problem::refused(
                "body_timed_out",
                "the body on standard input did not end within KeysSendMaxSeconds; nothing was sent",
            ));
        }
    };
    if bytes.len() as u64 > KEYS_REQUEST_MAX_BYTES {
        return Err(Problem::refused(
            "body_too_large",
            format!(
                "the body is larger than KeysRequestMaxBytes ({KEYS_REQUEST_MAX_BYTES} bytes); nothing was sent"
            ),
        ));
    }
    Ok(bytes)
}

fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(A[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// What one `send` was asked, as parsed and checked.
struct Asked {
    name: String,
    method: String,
    path: String,
    bare_path: String,
    host: Option<String>,
    for_ref: Option<String>,
    headers: Vec<(String, String)>,
    json: bool,
}

fn asked(args: &[String]) -> Result<Asked, Problem> {
    let parsed = parse(args, &["--host", "--for", "--header"], true)?;
    let [name, method, path] = parsed.operands.as_slice() else {
        return Err(Problem::usage("send takes a name, a method, and a path"));
    };
    name_operand(name)?;
    if !grammar::is_method(method) {
        return Err(Problem::usage(format!(
            "`{}` is not a method send takes: {}",
            shown(method, 20),
            grammar::METHODS.join(", ")
        )));
    }
    let bare_path = grammar::path(path).map_err(Problem::usage)?.to_owned();
    let host = parsed.one("--host")?.map(str::to_owned);
    if let Some(host) = &host
        && !grammar::is_host(host)
    {
        return Err(Problem::usage(format!(
            "`{}` is not a host",
            shown(host, 80)
        )));
    }
    let for_ref = parsed.one("--for")?.map(str::to_owned);
    if let Some(who) = &for_ref
        && !grammar::is_who(who)
    {
        return Err(Problem::usage(
            "--for is text of at most 256 bytes with no control character",
        ));
    }
    let given = parsed.all("--header");
    if given.len() > HEADERS_MAX {
        return Err(Problem::usage(format!(
            "send sets at most {HEADERS_MAX} headers"
        )));
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    for header in &given {
        let (name, value) = grammar::caller_header(header).map_err(Problem::usage)?;
        if headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            return Err(Problem::usage(format!("{name} is set twice")));
        }
        headers.push((name, value));
    }
    Ok(Asked {
        name: name.clone(),
        method: method.clone(),
        path: path.clone(),
        bare_path,
        host,
        for_ref,
        headers,
        json: parsed.json,
    })
}

/// Room after the body for what `curl` writes out: the status, a space,
/// and the content type, which `curl` holds to a header's own bound of
/// 100 KiB.
const TRAILER_MAX_BYTES: usize = 4 + 102_400;

/// What a send came to, as the log records it.
struct Came {
    status: Option<u16>,
    sent: u64,
    received: u64,
    outcome: &'static str,
    why: Option<&'static str>,
    /// Its line `begun` could not be written, so it sent nothing and
    /// writes no other.
    unlogged: bool,
}

fn send(ctx: &Context, args: &[String], now: i64, io: &mut Io<'_>) -> u8 {
    let json = args.iter().any(|a| a == "--json");
    let asked = match asked(args) {
        Ok(asked) => asked,
        Err(problem) => return stop(io, json, &problem),
    };
    let folder = match Folder::open(&ctx.folder, ctx.uid) {
        Ok(folder) => folder,
        Err(problem) => return stop(io, json, &problem),
    };
    let bindings = match bindings::read(folder.as_ref()) {
        Ok(bindings) => bindings,
        Err(problem) => return stop(io, json, &problem),
    };
    let binding = match bindings.find(&asked.name) {
        None => {
            return stop(
                io,
                json,
                &Problem::refused(
                    "no_key",
                    format!(
                        "no key is named {}: artidir-keys list shows them",
                        asked.name
                    ),
                ),
            );
        }
        Some(Err(problem)) => return stop(io, json, &problem),
        Some(Ok(binding)) => binding.clone(),
    };
    // From here on, each send that named a bound key is logged: a line
    // `begun` before curl is started, and one of what came of it.
    let mut came = Came {
        status: None,
        sent: 0,
        received: 0,
        outcome: "refused",
        why: None,
        unlogged: false,
    };
    let id = random_hex(8);
    let entry = |came: &Came| Use {
        id: id.clone(),
        at: artidir_base::time::rfc3339(now),
        name: binding.name.clone(),
        method: asked.method.clone(),
        host: binding.host.clone(),
        path: asked.bare_path.clone(),
        status: came.status,
        sent: came.sent,
        received: came.received,
        outcome: came.outcome,
        why: came.why,
        for_ref: asked.for_ref.clone(),
        by: ctx.who.by.clone(),
        run: ctx.who.run.clone(),
    };
    let begun = |came: &Came| -> Result<Option<Problem>, Problem> {
        let Some(folder) = &folder else {
            return Err(Problem::cannot("log_failed", "its folder is not there"));
        };
        let mut line = entry(came);
        line.outcome = "begun";
        line.status = None;
        line.received = 0;
        line.why = None;
        log::add(folder, &line)
    };
    let result = send_bound(
        ctx,
        &asked,
        &binding,
        folder.as_ref(),
        io,
        &mut came,
        &begun,
    );
    if let Some(folder) = &folder
        && !came.unlogged
    {
        match log::add(folder, &entry(&came)) {
            Ok(None) => {}
            Ok(Some(problem)) => say(io, &uncut(&problem)),
            Err(problem) => say(
                io,
                &format!(
                    "what came of this use could not be logged: {}",
                    problem.words
                ),
            ),
        }
    }
    match result {
        Ok(code) => code,
        Err(problem) => stop(io, asked.json, &problem),
    }
}

fn send_bound(
    ctx: &Context,
    asked: &Asked,
    binding: &Binding,
    folder: Option<&Folder>,
    io: &mut Io<'_>,
    came: &mut Came,
    begun: &dyn Fn(&Came) -> Result<Option<Problem>, Problem>,
) -> Result<u8, Problem> {
    let refuse = |came: &mut Came, problem: Problem| {
        came.outcome = if problem.exit == REFUSED {
            "refused"
        } else {
            "failed"
        };
        came.why = Some(problem.code);
        problem
    };
    if let Some(host) = &asked.host
        && host != &binding.host
    {
        return Err(refuse(
            came,
            Problem::refused(
                "host_differs",
                format!(
                    "{} is bound to {}, not to {host}; nothing was sent",
                    binding.name, binding.host
                ),
            ),
        ));
    }
    for (name, _) in &asked.headers {
        let lower = name.to_ascii_lowercase();
        if lower == binding.form.name.to_ascii_lowercase() {
            return Err(refuse(
                came,
                Problem::refused(
                    "header_refused",
                    format!("{name} carries the key: no caller sets it; nothing was sent"),
                ),
            ));
        }
        let allowed = grammar::CALLER_ALWAYS.contains(&lower.as_str())
            || binding.allow.iter().any(|a| a.eq_ignore_ascii_case(name));
        if !allowed {
            return Err(refuse(
                came,
                Problem::refused(
                    "header_refused",
                    format!(
                        "{}'s binding does not let a caller set {name}: it allows Content-Type, Accept{}; nothing was sent",
                        binding.name,
                        binding
                            .allow
                            .iter()
                            .map(|a| format!(", {a}"))
                            .collect::<String>()
                    ),
                ),
            ));
        }
    }
    let body = body(ctx, io).map_err(|p| refuse(came, p))?;
    #[cfg(test)]
    crate::tests::stop(crate::tests::Step::BodyRead);
    came.sent = body.len() as u64;
    let key = store::read(ctx, folder, binding.store, &binding.name, &binding.host)
        .map_err(|p| refuse(came, p))?;
    #[cfg(test)]
    crate::tests::stop(crate::tests::Step::KeyRead);
    let boundary = format!("<<artidir-keys:{}>>", random_hex(16));
    let request = Request {
        method: &asked.method,
        path: &asked.path,
        form: &binding.form,
        key: &key,
        headers: &asked.headers,
        has_body: !body.is_empty(),
    };
    let stdin = given_body(folder, &body).map_err(|p| refuse(came, p))?;
    drop(body);
    #[cfg(test)]
    crate::tests::stop(crate::tests::Step::BodyWritten);
    let config = curl::config(&request, &origin(ctx, &binding.host), &boundary);
    let size = config.len();
    let filled = Filled::new(config.as_bytes());
    drop(config);
    let config = match filled {
        Ok(Some(filled)) => filled,
        Ok(None) => {
            return Err(refuse(
                came,
                Problem::refused(
                    "request_too_large",
                    format!(
                        "the request's line, headers, and key take {size} bytes as curl reads them, more than a pipe here holds, and they are never written to a file: send fewer or shorter headers; nothing was sent"
                    ),
                ),
            ));
        }
        Err(e) => {
            return Err(refuse(
                came,
                Problem::cannot(
                    "curl_not_started",
                    format!("no pipe could be filled for curl: {e}; nothing was sent"),
                ),
            ));
        }
    };
    #[cfg(test)]
    crate::tests::stop(crate::tests::Step::ConfigWritten);
    let mut command = Command::new(ctx.path(Program::Curl));
    command
        .env_clear()
        .envs(curl::ENV)
        .args(curl::ARGS)
        .arg(config.path());
    let feed = Feed::Finished { config, stdin };
    let bounds = Bounds {
        out_max: usize::try_from(KEYS_RESPONSE_MAX_BYTES).unwrap_or(usize::MAX)
            + boundary.len()
            + TRAILER_MAX_BYTES,
        err_max: ERRORS_MAX_BYTES,
        within: ctx.send_within + Duration::from_secs(2),
    };
    let logged = begun(came);
    #[cfg(test)]
    crate::tests::stop(crate::tests::Step::Begun);
    match logged {
        Ok(None) => {}
        Ok(Some(problem)) => say(io, &uncut(&problem)),
        Err(problem) => {
            came.unlogged = true;
            return Err(Problem::cannot(
                "log_failed",
                format!(
                    "this use could not be logged, so nothing was sent: {}",
                    problem.words
                ),
            ));
        }
    }
    let done = match process::run(command, feed, bounds) {
        Ok(done) => done,
        Err(e) => {
            return Err(refuse(
                came,
                Problem::cannot(
                    "curl_not_started",
                    format!(
                        "curl could not be started from {}: {e}; nothing was sent",
                        ctx.path(Program::Curl).display()
                    ),
                ),
            ));
        }
    };
    let said = said(&key, &done.err, ERRORS_MAX_BYTES);
    let said = if said.is_empty() {
        String::new()
    } else {
        format!(" ({said})")
    };
    let too_large = |came: &mut Came| {
        came.outcome = "too_large";
        came.why = Some("too_large");
        Problem::cannot(
            "too_large",
            format!(
                "the answer is larger than KeysResponseMaxBytes ({KEYS_RESPONSE_MAX_BYTES} bytes), and is not passed on"
            ),
        )
    };
    match done.ended {
        Ended::TooMuch => return Err(too_large(came)),
        Ended::TimedOut => {
            came.outcome = "timed_out";
            came.why = Some("timed_out");
            return Err(Problem::cannot(
                "timed_out",
                "the request took longer than KeysSendMaxSeconds; curl was ended",
            ));
        }
        Ended::Exited(status) if status.code() != Some(0) => {
            let (code, words) = match status.code() {
                Some(code) => curl::failure(code),
                None => ("curl_failed", "curl was ended by a signal"),
            };
            if code == "too_large" {
                return Err(too_large(came));
            }
            came.outcome = if code == "timed_out" {
                "timed_out"
            } else {
                "failed"
            };
            came.why = Some(code);
            return Err(Problem::cannot(
                code,
                format!(
                    "{words}{}{said}",
                    status
                        .code()
                        .map(|c| format!(", curl exited {c}"))
                        .unwrap_or_default()
                ),
            ));
        }
        Ended::Exited(_) => {}
    }
    let Some(answer) = curl::answer(done.out.as_bytes(), &boundary) else {
        came.outcome = "failed";
        came.why = Some("curl_failed");
        return Err(Problem::cannot(
            "curl_failed",
            format!("curl gave no answer{said}"),
        ));
    };
    if answer.body_len as u64 > KEYS_RESPONSE_MAX_BYTES {
        return Err(too_large(came));
    }
    let answer_body = &done.out.as_bytes()[..answer.body_len];
    let content_type = done.out.as_bytes()[answer.content_type.clone()].as_ref();
    came.status = Some(answer.status);
    came.received = answer.body_len as u64;
    if key.is_in(answer_body) || key.is_in(content_type) {
        came.outcome = "withheld";
        came.why = Some("answer_held_key");
        return Err(Problem::refused(
            "answer_held_key",
            format!(
                "{} answered {} with the key's own text in it, so nothing of the answer is passed on",
                binding.host, answer.status
            ),
        ));
    }
    // Checked: neither holds the key's text, and the type is ASCII.
    let content_type = std::str::from_utf8(content_type).unwrap_or_default();
    let success = (200..300).contains(&answer.status);
    came.outcome = if success { "done" } else { "answered" };
    if asked.json {
        let mut report = json!({ "status": answer.status, "type": content_type });
        match std::str::from_utf8(answer_body) {
            Ok(text) => report["body"] = Value::from(text),
            Err(_) => report["base64"] = Value::from(base64(answer_body)),
        }
        let _ = writeln!(io.out, "{report}");
    } else {
        let _ = io.out.write_all(answer_body);
        let _ = io.out.flush();
        if !success {
            say(
                io,
                &format!(
                    "{} answered {}{}",
                    binding.host,
                    answer.status,
                    if content_type.is_empty() {
                        String::new()
                    } else {
                        format!(" ({content_type})")
                    }
                ),
            );
        }
    }
    drop(key);
    Ok(if success { OK } else { ANSWERED })
}

/// The words for a use logged in a log that could not be cut.
fn uncut(problem: &Problem) -> String {
    format!(
        "this use was logged, but the log could not be cut to its newest lines: {}",
        problem.words
    )
}

/// The last line `curl` wrote on its error output, with the key's text
/// taken out before the line is cut to be shown. A line the bound cut is
/// left out whole, since it may end in part of the key.
fn said(key: &Secret, err: &Secret, max: usize) -> String {
    let text = Secret::text_of(err.as_bytes());
    let mut text = text.as_text();
    if err.len() >= max {
        text = &text[..text.rfind('\n').unwrap_or(0)];
    }
    last_line(key.scrub(text).as_bytes())
}

/// The body where `curl` reads it on its standard input, all written
/// before `curl` starts: a pipe when one here holds it, else a file of the
/// folder's with no name. `None`, for `/dev/null`, when there is no body.
fn given_body(folder: Option<&Folder>, body: &[u8]) -> Result<Option<OwnedFd>, Problem> {
    if let Some(folder) = folder {
        folder.sweep_unnamed();
    }
    if body.is_empty() {
        return Ok(None);
    }
    let cannot = |e: std::io::Error| {
        Problem::cannot(
            "file_unwritable",
            format!("the body could not be written where curl reads it: {e}; nothing was sent"),
        )
    };
    if let Some(filled) = Filled::new(body).map_err(cannot)? {
        return Ok(Some(filled.into()));
    }
    let folder = folder.ok_or_else(|| {
        Problem::cannot(
            "folder_unwritable",
            "the body is more than a pipe here holds, and the folder for its file is not there; nothing was sent",
        )
    })?;
    let (mut writer, reader) = folder.unnamed()?;
    process::write_halves(&mut writer, body).map_err(cannot)?;
    drop(writer);
    Ok(Some(reader))
}

/// Where the request goes: always `https://<host>`, outside a test build.
fn origin(ctx: &Context, host: &str) -> Origin {
    #[cfg(test)]
    if let Some(origin) = ctx.lab.origin() {
        return origin;
    }
    let _ = ctx;
    Origin::https(host)
}

#[cfg(test)]
pub(crate) fn base64_for_tests(bytes: &[u8]) -> String {
    base64(bytes)
}
