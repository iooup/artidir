//! The commands (`run/README.md`): each takes what it needs as values —
//! the companion's folder, the `artidir` command, how a run starts, where
//! the service goes, the user, and the time — and writes what it says to
//! the given output. Only `main.rs` reads the environment.

use crate::artidir::Artidir;
use crate::card::{self, BY_COMPANION, BY_HAND};
use crate::digest;
use crate::install::{self, Install};
use crate::kept;
use crate::list::{self, Entry, List};
use crate::place::{self, Away, MOVED};
use crate::service::{self, Runs, Service};
use crate::state::{self, Kept};
use crate::taking::{self, Judged};
use artidir_base::duration;
use artidir_base::refs::Ref;
use artidir_base::text::escaped;
use artidir_base::time::rfc3339;
use artidir_fs::folder::Folder;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Exit codes, as the `artidir` command's (`spec/cli.md` §3).
pub const OK: u8 = 0;
pub const REFUSED: u8 = 1;
pub const USAGE: u8 = 2;
pub const CANNOT: u8 = 3;

/// The default gap after a start before a change starts another.
pub const GAP_SECONDS: u64 = 10;
/// The shortest rhythm, in minutes.
const EVERY_MIN: u32 = 1;
/// The serve lock, held by the one service that runs.
pub const SERVE_LOCK: &str = "serve.lock";

pub const USAGE_TEXT: &str =
    "usage: artidir-run enable <agent folder> [--every <duration>] [--gap <duration>] [--follow [--yes]]
       artidir-run disable <agent>
       artidir-run start <agent>
       artidir-run status [--json]
       artidir-run install [--yes]
       artidir-run uninstall [--yes]
       artidir-run serve
       artidir-run version
A duration is written as a card's expect is: PT10M, PT1H, P1D, P1W.";

/// What every command is given.
pub struct Context {
    /// The companion's own folder: its list, its state, its logs.
    pub home: PathBuf,
    pub artidir: Artidir,
    pub runs: Runs,
    pub install: Install,
    /// The effective user's id.
    pub uid: u32,
    /// The folder a relative path is read from.
    pub cwd: PathBuf,
}

/// Where a command writes.
pub struct Out<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl Out<'_> {
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
    }

    fn refuse(&mut self, verb: &str, text: &str, code: u8) -> u8 {
        let _ = writeln!(self.err, "artidir-run {verb}: {text}");
        code
    }
}

fn never_root(ctx: &Context, verb: &str, out: &mut Out) -> Option<u8> {
    (ctx.uid == 0).then(|| {
        out.refuse(
            verb,
            "it runs as the user, never as root; run it as yourself",
            REFUSED,
        )
    })
}

/// Whether a service holds the serve lock now.
pub fn serving(home: &Path) -> bool {
    let Ok(file) = std::fs::File::open(home.join(SERVE_LOCK)) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(_) => false,
    }
}

fn make_home(ctx: &Context) -> Result<(), String> {
    std::fs::create_dir_all(&ctx.home).map_err(|e| format!("its folder could not be made: {e}"))
}

/// The list's lock, held exclusively, and the list as read under it.
fn locked_list(ctx: &Context) -> Result<(std::fs::File, List), String> {
    make_home(ctx)?;
    let lock = list::lock_file(&ctx.home).map_err(|e| format!("the list's lock: {e}"))?;
    lock.lock().map_err(|e| format!("the list's lock: {e}"))?;
    let list = list::read(&ctx.home).map_err(|e| {
        format!(
            "{}; it is left as it is, and nothing is started until it is mended or removed",
            e.0
        )
    })?;
    Ok((lock, list))
}

/// Removes every copy no entry of `entries` runs and no run holds.
fn sweep_copies(ctx: &Context, entries: &[Entry]) {
    kept::sweep(&ctx.home, &kept_state(ctx).copies(entries.iter()));
}

/// The service's own file, or nothing kept when it cannot be read.
fn kept_state(ctx: &Context) -> state::State {
    match state::read(&ctx.home) {
        state::Read::State(state) => state,
        state::Read::Absent | state::Read::Unreadable => state::State::default(),
    }
}

/// The whole entries of `list`, refusing a list that holds one that is
/// not whole: a command never writes over what it cannot read.
fn whole(list: &List) -> Result<Vec<Entry>, String> {
    list.entries
        .iter()
        .map(|e| {
            e.clone().map_err(|_| {
                "the list holds an entry that is not whole; it is left as it is".to_owned()
            })
        })
        .collect()
}

/// The entry `named` names: its folder's path, its Ref, or its folder's
/// name when one entry alone has it.
fn find<'a>(entries: &'a [Entry], named: &str, cwd: &Path) -> Result<&'a Entry, String> {
    // The path as it was typed first: a link on its way leads to the
    // agent it names only when no agent was enabled at that path.
    let path = cwd.join(named);
    let real = Folder::open(&path)
        .and_then(|f| f.real_path())
        .unwrap_or_else(|_| path.clone());
    for wanted in [&path, &real] {
        if let Some(e) = entries
            .iter()
            .find(|e| &e.folder == wanted || e.reference == named)
        {
            return Ok(e);
        }
    }
    let by_name: Vec<&Entry> = entries.iter().filter(|e| e.name() == named).collect();
    match by_name.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("{} is not enabled", escaped(named))),
        _ => Err(format!(
            "{} names more than one enabled agent; name it by its Ref",
            escaped(named)
        )),
    }
}

/// What `enable` was asked, after the agent.
struct Options {
    every: Option<(String, u32)>,
    gap: u64,
    follow: bool,
    yes: bool,
}

/// Reads `--every`, `--gap`, `--follow`, and `--yes` after the agent.
fn options(args: &[String]) -> Result<Options, String> {
    let (mut follow, mut yes) = (false, false);
    let mut every = None;
    let mut gap = GAP_SECONDS;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        match flag.as_str() {
            "--follow" => {
                follow = true;
                continue;
            }
            "--yes" => {
                yes = true;
                continue;
            }
            _ => {}
        }
        let value = rest
            .next()
            .ok_or_else(|| format!("{flag} needs a duration"))?;
        let minutes = duration::minutes(value).ok_or_else(|| {
            format!("{value} is not a duration as a card's expect is written, such as PT1H")
        })?;
        match flag.as_str() {
            "--every" if minutes >= EVERY_MIN => every = Some((value.clone(), minutes)),
            "--gap" => gap = gap.max(u64::from(minutes) * 60),
            _ => return Err(format!("{flag} is not an option of enable")),
        }
    }
    if yes && !follow {
        return Err("--yes goes with --follow alone".to_owned());
    }
    Ok(Options {
        every,
        gap,
        follow,
        yes,
    })
}

/// `artidir-run enable <agent> [--every <duration>] [--gap <duration>]
/// [--follow [--yes]]`.
pub fn enable(ctx: &Context, args: &[String], now: i64, out: &mut Out) -> u8 {
    if let Some(code) = never_root(ctx, "enable", out) {
        return code;
    }
    let Some((named, rest)) = args.split_first() else {
        return out.refuse("enable", "name the agent's folder", USAGE);
    };
    let Options {
        every,
        gap,
        follow,
        yes,
    } = match options(rest) {
        Ok(o) => o,
        Err(e) => return out.refuse("enable", &e, USAGE),
    };
    let path = ctx.cwd.join(named);
    if std::fs::symlink_metadata(&path).is_err() {
        let why = if Ref::parse(named).is_ok() {
            "name the agent's folder by its path: a Ref names no place on disk this program can see"
        } else {
            "there is no folder there"
        };
        return out.refuse("enable", &format!("{}: {why}", escaped(named)), REFUSED);
    }
    // Opened once: what is read and written below goes through what this
    // holds, and its real path is the place it is enabled at.
    let opened = Folder::open(&path).and_then(|held| held.real_path().map(|real| (held, real)));
    let Ok((held, folder)) = opened else {
        return out.refuse(
            "enable",
            &format!("{} is not a folder", escaped(named)),
            REFUSED,
        );
    };
    let refuse = |out: &mut Out, why: &str| {
        out.refuse(
            "enable",
            &format!("{}: {why}; nothing was enabled", escaped(named)),
            REFUSED,
        )
    };
    let Judged {
        card,
        agent,
        source,
    } = match taking::judge(&ctx.artidir, &held, &folder, follow) {
        Ok(judged) => judged,
        Err(why) => return refuse(out, &why),
    };
    if follow && !yes {
        out.say(&format!(
            "{} would follow its folder: each start would run what the folder holds then, not what it holds now. So whoever can write this folder decides what runs, as you, with everything you can reach: a program on this machine, a tool that syncs the folder, or an agent you let write there.",
            escaped(&source.agent.to_string())
        ));
        out.say(&format!(
            "Nothing was enabled. To enable it so, run: artidir-run enable {} --yes",
            args.iter()
                .map(|a| install::quoted(&escaped(a)))
                .collect::<Vec<_>>()
                .join(" ")
        ));
        return OK;
    }
    let targets: Vec<Ref> = agent.fills.iter().map(|f| f.target.clone()).collect();
    let (watches, unwatched) = place::outboxes(&ctx.artidir, &source, &targets);
    let (_lock, list) = match locked_list(ctx) {
        Ok(l) => l,
        Err(e) => return out.refuse("enable", &e, CANNOT),
    };
    let mut entries = match whole(&list) {
        Ok(e) => e,
        Err(e) => return out.refuse("enable", &e, CANNOT),
    };
    // The copy it runs, and the digest, from the same bytes, under the
    // list's lock: no service removes it half made.
    let id = service::random_hex(16);
    let tree = match kept::make(&ctx.home, &id, &held, &folder) {
        Ok(tree) => tree,
        Err(e @ digest::Refusal::Unwritable(_)) => {
            return out.refuse(
                "enable",
                &format!("{}; nothing was enabled", escaped(&e.words())),
                CANNOT,
            );
        }
        Err(e @ (digest::Refusal::Taken(_) | digest::Refusal::Control(_))) => {
            return refuse(out, &format!("{}: rename it", escaped(&e.words())));
        }
        Err(e) => {
            return refuse(
                out,
                &format!(
                    "{}: what runs could change with no change in the folder",
                    escaped(&e.words())
                ),
            );
        }
    };
    let before = entries.iter().position(|e| e.folder == folder);
    let tail = match agent.runner.as_deref() {
        Some(r) if r.starts_with(BY_COMPANION) => {
            before.map(|i| entries[i].tail.clone()).unwrap_or_default()
        }
        r => card::tail_of(r),
    };
    let every_words = every.as_ref().map(|(_, m)| duration::words(*m));
    let runner = card::runner_text(every_words.as_deref(), !watches.is_empty(), &tail);
    if let Err(e) = card::replace(&held, |c| card::edited(&c.text, &runner, every.is_none())) {
        kept::remove(&ctx.home, &id);
        return refuse(out, &e.0);
    }
    let fills = card::read(&held)
        .map(|c| c.fills_text())
        .unwrap_or_else(|_| card.fills_text());
    let entry = Entry {
        id: id.clone(),
        folder: folder.clone(),
        reference: source.agent.to_string(),
        every,
        gap,
        enabled: now,
        digest: tree.digest,
        files: tree.files,
        fills,
        watches,
        unwatched,
        tail,
        ask: None,
        follow,
    };
    match before {
        Some(i) => entries[i] = entry.clone(),
        None => entries.push(entry.clone()),
    }
    if let Err(e) = list::write(&ctx.home, &entries) {
        kept::remove(&ctx.home, &id);
        return out.refuse(
            "enable",
            &format!("the list could not be written: {e}; its card already names artidir-run"),
            CANNOT,
        );
    }
    sweep_copies(ctx, &entries);
    out.say(&format!(
        "enabled {} ({})",
        escaped(&entry.name()),
        entry.reference
    ));
    out.say(&format!("  runner: {}", escaped(&runner)));
    if entry.follow {
        out.say("  follows its folder: a change to it runs, once it has stayed as it is for thirty seconds");
    }
    for w in &entry.watches {
        out.say(&format!("  watches {}", w.reference));
    }
    for u in &entry.unwatched {
        out.say(&format!(
            "  does not watch {}: {}",
            u.reference,
            escaped(&u.why.words())
        ));
    }
    if !serving(&ctx.home) {
        out.say("  no service runs now: artidir-run install starts one");
    }
    OK
}

/// `artidir-run disable <agent>`.
pub fn disable(ctx: &Context, args: &[String], out: &mut Out) -> u8 {
    if let Some(code) = never_root(ctx, "disable", out) {
        return code;
    }
    let [named] = args else {
        return out.refuse("disable", "name one agent", USAGE);
    };
    let (_lock, list) = match locked_list(ctx) {
        Ok(l) => l,
        Err(e) => return out.refuse("disable", &e, CANNOT),
    };
    let mut entries = match whole(&list) {
        Ok(e) => e,
        Err(e) => return out.refuse("disable", &e, CANNOT),
    };
    let entry = match find(&entries, named, &ctx.cwd) {
        Ok(e) => e.clone(),
        Err(e) => return out.refuse("disable", &e, REFUSED),
    };
    entries.retain(|e| e.folder != entry.folder);
    if let Err(e) = list::write(&ctx.home, &entries) {
        return out.refuse(
            "disable",
            &format!("the list could not be written: {e}; it is still enabled"),
            CANNOT,
        );
    }
    sweep_copies(ctx, &entries);
    out.say(&format!(
        "disabled {} ({}): nothing starts it now",
        escaped(&entry.name()),
        entry.reference
    ));
    let held = match place::open(&entry.folder) {
        Ok(held) => held,
        Err(Away::Gone) => return OK,
        Err(Away::Moved) => {
            return out.refuse(
                "disable",
                &format!(
                    "its card was not written back: {MOVED}; set its runner yourself if it still says artidir-run"
                ),
                REFUSED,
            );
        }
        Err(Away::NotAFolder) => {
            return out.refuse(
                "disable",
                "its card still says artidir-run runs it: its folder is no longer a folder",
                REFUSED,
            );
        }
        Err(Away::Unreadable(why)) => {
            return out.refuse(
                "disable",
                &format!(
                    "its card still says artidir-run runs it: its folder could not be opened: {}",
                    escaped(&why)
                ),
                REFUSED,
            );
        }
    };
    let by_hand = format!("{BY_HAND}{}", entry.tail);
    let written = card::replace(&held, |c| {
        match c.agent()["runner"].as_str() {
            // Only a card that still says the companion runs it.
            Some(r) if r.starts_with(BY_COMPANION) => card::edited(&c.text, &by_hand, true),
            _ => Ok(c.text.clone()),
        }
    });
    match written {
        Ok(()) => OK,
        Err(e) => out.refuse(
            "disable",
            &format!("its card still says artidir-run runs it: {}", e.0),
            REFUSED,
        ),
    }
}

/// `artidir-run start <agent>`: asks the service, through the list, to
/// start it at its next look.
pub fn start(ctx: &Context, args: &[String], out: &mut Out) -> u8 {
    if let Some(code) = never_root(ctx, "start", out) {
        return code;
    }
    let [named] = args else {
        return out.refuse("start", "name one agent", USAGE);
    };
    if !serving(&ctx.home) {
        return out.refuse(
            "start",
            "no service runs to start it: artidir-run install starts one, or artidir-run serve in a terminal",
            REFUSED,
        );
    }
    let (_lock, list) = match locked_list(ctx) {
        Ok(l) => l,
        Err(e) => return out.refuse("start", &e, CANNOT),
    };
    let mut entries = match whole(&list) {
        Ok(e) => e,
        Err(e) => return out.refuse("start", &e, CANNOT),
    };
    let folder = match find(&entries, named, &ctx.cwd) {
        Ok(e) => e.folder.clone(),
        Err(e) => return out.refuse("start", &e, REFUSED),
    };
    let Some(entry) = entries.iter_mut().find(|e| e.folder == folder) else {
        return out.refuse("start", "it is not enabled", REFUSED);
    };
    entry.ask = Some(service::random_hex(16));
    let (name, follows) = (entry.name(), entry.follow);
    if let Err(e) = list::write(&ctx.home, &entries) {
        return out.refuse(
            "start",
            &format!("the list could not be written: {e}"),
            CANNOT,
        );
    }
    out.say(&format!(
        "asked: the service starts {} at its next look, as {}; artidir-run status says when",
        escaped(&name),
        if follows {
            "its folder is then"
        } else {
            "it was enabled"
        }
    ));
    OK
}

/// What `status` says of one agent.
fn agent_status(home: &Path, entry: &Entry, kept: Option<&Kept>) -> Value {
    let kept = kept.filter(|k| k.id == entry.id);
    let taken = kept.and_then(|k| k.taken_of(entry));
    let enabled = &entry.id;
    let entry = &kept.map_or_else(|| entry.clone(), |k| k.current(entry));
    let held = place::open(&entry.folder);
    let (state, changes) = match &held {
        Err(Away::Gone) => ("gone", None),
        Err(Away::Moved) => ("changed", Some(MOVED.to_owned())),
        Err(Away::NotAFolder) => (
            "changed",
            Some("its folder is no longer a folder".to_owned()),
        ),
        Err(Away::Unreadable(why)) => (
            "unreadable",
            Some(digest::Refusal::Unreadable(".".to_owned(), why.clone()).words()),
        ),
        Ok(folder) => match digest::take(folder) {
            Ok(tree) if tree.digest == entry.digest => match kept::check(home, entry) {
                Ok(_) => ("ready", None),
                Err(not) => ("copy_changed", Some(not.words)),
            },
            // What changed in a folder that is followed is what its next
            // start takes.
            Ok(tree) => (
                if entry.follow { "ready" } else { "changed" },
                Some(digest::changes(&entry.files, &tree.files).join(", ")),
            ),
            Err(e @ digest::Refusal::Unreadable(..)) => ("unreadable", Some(e.words())),
            Err(e) => ("changed", Some(e.words())),
        },
    };
    let card_differs = held
        .as_ref()
        .is_ok_and(|folder| card::read(folder).is_ok_and(|c| c.fills_text() != entry.fills));
    let moved = kept.map(|k| k.moved.clone()).unwrap_or_default();
    let base = kept.and_then(|k| k.last_try).unwrap_or(entry.enabled);
    json!({
        "name": entry.name(),
        "ref": entry.reference,
        "every": entry.every.as_ref().map(|(text, _)| text.clone()),
        "gapSeconds": entry.gap,
        "enabled": rfc3339(entry.enabled),
        "follows": entry.follow,
        "taken": taken.map(|t| json!({ "at": rfc3339(t.at), "changes": t.changes })),
        "state": state,
        "changes": changes,
        "cardDiffers": card_differs,
        "watches": entry.watches.iter().map(|w| json!({
            "ref": w.reference, "moved": moved.contains(&w.reference) })).collect::<Vec<_>>(),
        "notWatched": entry.unwatched.iter().map(|u| json!({
            "ref": u.reference, "why": u.why.code(), "note": u.why.words() })).collect::<Vec<_>>(),
        "lastStart": kept.and_then(|k| k.last_start).map(|(at, by)| json!({
            "at": rfc3339(at), "by": by.code() })),
        "next": entry.every.as_ref().map(|(_, m)| rfc3339(base + i64::from(*m) * 60)),
        "running": kept::running(home, &entry.id) || kept::running(home, enabled),
        "held": kept.and_then(|k| k.held.clone()),
        "lastRefusal": kept.and_then(|k| k.last_refusal.as_ref()).map(|r| json!({
            "at": rfc3339(r.at), "why": r.why, "note": r.note })),
    })
}

/// `artidir-run status [--json]`.
pub fn status(ctx: &Context, args: &[String], out: &mut Out) -> u8 {
    if let Some(code) = never_root(ctx, "status", out) {
        return code;
    }
    let json_out = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return out.refuse("status", "it takes --json alone", USAGE),
    };
    let (list, list_error) = match list::read(&ctx.home) {
        Ok(list) => (list, None),
        Err(e) => (List::default(), Some(e.0)),
    };
    let kept = kept_state(ctx);
    let mut agents: Vec<Value> = Vec::new();
    for entry in &list.entries {
        agents.push(match entry {
            Ok(entry) => agent_status(&ctx.home, entry, kept.agents.get(&entry.folder)),
            Err(folder) => json!({
                "name": folder.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy()),
                "state": "not_whole",
            }),
        });
    }
    let report = json!({
        "reportVersion": 1,
        "tool": { "name": "artidir-run", "version": env!("CARGO_PKG_VERSION") },
        "service": { "installed": ctx.install.installed(), "running": serving(&ctx.home) },
        "list": list_error.clone().or(kept.list.clone()),
        "agents": agents,
    });
    if json_out {
        out.say(&serde_json::to_string_pretty(&report).unwrap_or_default());
        return OK;
    }
    let yes = |b: &Value, y: &str, n: &str| {
        if b == true {
            y.to_owned()
        } else {
            n.to_owned()
        }
    };
    out.say(&format!(
        "service: {}, {}",
        yes(
            &report["service"]["installed"],
            "installed",
            "not installed"
        ),
        yes(&report["service"]["running"], "running", "not running")
    ));
    if let Some(why) = report["list"].as_str() {
        out.say(&format!("the list: {}; nothing is started", escaped(why)));
    }
    if agents.is_empty() {
        out.say("no agent is enabled");
    }
    for a in &agents {
        let s = |k: &str| a[k].as_str().map(escaped).unwrap_or_default();
        if a["state"] == "not_whole" {
            out.say(&format!(
                "{}: its entry in the list is not whole; it starts nothing until it is enabled again",
                s("name")
            ));
            continue;
        }
        out.say(&format!("{}  {}", s("name"), s("ref")));
        let mut when = Vec::new();
        if let Some(every) = a["every"].as_str() {
            when.push(format!("every {every}"));
        }
        for w in a["watches"].as_array().into_iter().flatten() {
            let r = w["ref"].as_str().unwrap_or_default();
            when.push(if w["moved"] == true {
                format!("not watching {r}: its folder is no longer where it was")
            } else {
                format!("watches {r}")
            });
        }
        if when.is_empty() {
            when.push("starts only with artidir-run start".to_owned());
        }
        out.say(&format!("  {}", when.join("; ")));
        for u in a["notWatched"].as_array().into_iter().flatten() {
            out.say(&format!(
                "  does not watch {}: {}",
                u["ref"].as_str().unwrap_or_default(),
                escaped(u["note"].as_str().unwrap_or_default())
            ));
        }
        match a["lastStart"].as_object() {
            Some(l) => out.say(&format!(
                "  last start {} ({}){}",
                l["at"].as_str().unwrap_or_default(),
                l["by"].as_str().unwrap_or_default(),
                if a["running"] == true {
                    ", still going"
                } else {
                    ""
                }
            )),
            None => out.say("  not started yet"),
        }
        if let Some(next) = a["next"].as_str() {
            out.say(&format!("  next by its rhythm {next}"));
        }
        if let Some(held) = a["held"].as_str() {
            out.say(&format!("  waiting: {held}"));
        }
        if a["follows"] == true {
            out.say(&match a["taken"].as_object() {
                Some(t) => format!(
                    "  follows its folder: last taken {} ({})",
                    t["at"].as_str().unwrap_or_default(),
                    escaped(t["changes"].as_str().unwrap_or_default())
                ),
                None => "  follows its folder: as it was enabled so far".to_owned(),
            });
        }
        match a["state"].as_str() {
            Some("ready") if a["changes"].is_string() => out.say(&format!(
                "  changed since ({}): its next start takes it, if it still may follow it",
                s("changes")
            )),
            Some("changed") if a["follows"] == true => out.say(&format!(
                "  changed ({}): it starts nothing until that is mended",
                s("changes")
            )),
            Some("changed") => out.say(&format!(
                "  changed since it was enabled ({}): it starts nothing until you enable it again",
                s("changes")
            )),
            Some("unreadable") => out.say(&format!(
                "  its folder could not be read ({}): it starts nothing",
                s("changes")
            )),
            Some("copy_changed") => out.say(&format!(
                "  the copy artidir-run keeps to run it is not as it was enabled ({}): it starts nothing until you enable it again",
                s("changes")
            )),
            Some("gone") => out.say("  its folder is gone: disable it"),
            _ => {}
        }
        if a["cardDiffers"] == true {
            out.say("  its card's fills changed since it was enabled: enable it again to watch what they name");
        }
        if let Some(r) = a["lastRefusal"].as_object() {
            out.say(&format!(
                "  last not started {}: {}",
                r["at"].as_str().unwrap_or_default(),
                escaped(r["note"].as_str().unwrap_or_default())
            ));
        }
    }
    OK
}

/// `artidir-run install [--yes]` and `artidir-run uninstall [--yes]`.
pub fn service_file(ctx: &Context, args: &[String], installing: bool, out: &mut Out) -> u8 {
    let verb = if installing { "install" } else { "uninstall" };
    if let Some(code) = never_root(ctx, verb, out) {
        return code;
    }
    let yes = match args {
        [] => false,
        [flag] if flag == "--yes" => true,
        _ => return out.refuse(verb, "it takes --yes alone", USAGE),
    };
    if !installing && !ctx.install.installed() {
        out.say("the service is not installed: nothing to remove");
        return OK;
    }
    if installing && let Err(e) = make_home(ctx) {
        return out.refuse(verb, &e, CANNOT);
    }
    let plan = if installing {
        match ctx.install.install_plan() {
            Ok(plan) => plan,
            Err(e) => return out.refuse(verb, &format!("{e}; nothing was changed"), REFUSED),
        }
    } else {
        ctx.install.uninstall_plan()
    };
    out.say(&format!(
        "artidir-run {verb} {} this, as you:",
        if yes { "does" } else { "would do" }
    ));
    out.say(install::shown(&plan).trim_end());
    if !yes {
        out.say(&format!(
            "Nothing was changed. To do it, run: artidir-run {verb} --yes"
        ));
        return OK;
    }
    match ctx.install.carry_out(&plan) {
        Ok(()) => {
            out.say(if installing {
                "installed: the service starts the agents you enable"
            } else {
                "uninstalled: nothing starts an agent now; the list stays for a later install"
            });
            OK
        }
        Err(e) => out.refuse(verb, &e, REFUSED),
    }
}

/// `artidir-run serve`: the service, in the foreground, until it is
/// stopped. `ticks` bounds the looks for a caller that ends.
pub fn serve(ctx: &Context, out: &mut Out, mut look: impl FnMut(&mut Service) -> bool) -> u8 {
    if let Some(code) = never_root(ctx, "serve", out) {
        return code;
    }
    if let Err(e) = make_home(ctx) {
        return out.refuse("serve", &e, CANNOT);
    }
    // Made before the lock is taken: `start` is refused until it is, so
    // every `start` the service finds listed when it is made was asked of
    // an earlier one (Service::new).
    let mut service = Service::new(
        ctx.home.clone(),
        ctx.artidir.clone(),
        ctx.runs.clone(),
        service::AT_ONCE,
    );
    let lock = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(ctx.home.join(SERVE_LOCK))
    {
        Ok(f) => f,
        Err(e) => return out.refuse("serve", &format!("its lock: {e}"), CANNOT),
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return out.refuse("serve", "another artidir-run serve runs already", REFUSED);
        }
        Err(e) => return out.refuse("serve", &format!("its lock: {e}"), CANNOT),
    }
    while look(&mut service) {}
    drop(lock);
    OK
}
