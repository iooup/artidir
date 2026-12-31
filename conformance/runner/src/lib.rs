//! The conformance runner (`spec/conformance.md`), shared by every host's
//! tests: the level A runner for the core in-process
//! (`core/tests/conformance.rs`) and over the core helper channel
//! (`hosts/cli/tests/conformance.rs`), and the case files, scratch sources,
//! setup actions, substitution, matching, and pending lists the MCP host's
//! level C runner uses (`hosts/mcp/tests/conformance.rs`). Cases are data
//! and the runner special-cases no id. A host that does not serve a case's
//! principal (the helper serves the shell and guests alone, the device
//! listener a device and the guests it opens) skips it; a
//! case a host cannot pass yet is listed, with its reason, in that host's
//! pending list, and the run fails when a pending case passes.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A host under test.
pub trait Host: Sized {
    /// Who calls: a principal as this host names it.
    type Who;

    /// Starts the host over `sources` (id and root) with machine state in
    /// `state`.
    fn start(sources: &[(String, PathBuf)], state: &Path) -> Result<Self, String>;

    /// Starts the host with its sources from machine state in `state`, as
    /// the desktop's helper is, and `workspace` the default workspace
    /// folder.
    fn start_machine(workspace: &Path, state: &Path) -> Result<Self, String>;

    /// The principal a case names, minted as this host mints it; none when
    /// this host does not serve that kind of principal.
    fn principal(
        &mut self,
        principal: &Value,
        roots: &[String],
    ) -> Result<Option<Self::Who>, String>;

    /// Whether this host serves the principal a case names: asked before
    /// the first step when the principal opens later, at a moment a step
    /// binds.
    fn serves(&self, principal: &Value) -> bool {
        let _ = principal;
        true
    }

    /// Sends one JSON-RPC request as `who` and returns the response text.
    fn call(&mut self, who: &Self::Who, request: &str) -> Result<String, String>;

    /// The shell, as this host names it.
    fn shell(&mut self) -> Self::Who;

    /// The next notification sent to `who` within `wait`: its text, or
    /// none. A host keeps every principal's notifications from the moment
    /// it names that principal.
    fn notification(&mut self, who: &Self::Who, wait: Duration) -> Result<Option<String>, String>;
}

#[derive(Deserialize)]
pub struct Case {
    pub id: String,
    fixture: String,
    #[serde(default)]
    sources: BTreeMap<String, String>,
    /// The sources come from machine state (`spec/conformance.md` §3).
    #[serde(default)]
    machine: bool,
    /// The host starts without `main`, over the other sources alone, or
    /// none (`spec/conformance.md` §3).
    #[serde(default, rename = "withoutMain")]
    without_main: bool,
    #[serde(default)]
    setup: Vec<Value>,
    principal: Value,
    steps: Vec<Step>,
}

/// A call, an act, or an await (`spec/conformance.md` §3).
#[derive(Deserialize)]
struct Step {
    #[serde(default)]
    call: Option<String>,
    #[serde(default)]
    params: Option<Box<RawValue>>,
    #[serde(default, rename = "as")]
    who: Option<String>,
    #[serde(default)]
    bind: BTreeMap<String, String>,
    #[serde(default)]
    expect: Map,
    #[serde(default)]
    act: Option<Value>,
    #[serde(default, rename = "await")]
    wait: Option<Box<RawValue>>,
}

/// What an await step expects.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Await {
    notifications: Vec<Value>,
    #[serde(default, rename = "as")]
    who: Option<String>,
    #[serde(default)]
    exactly: Option<bool>,
    #[serde(default)]
    within_ms: Option<u64>,
    #[serde(default)]
    quiet_ms: Option<u64>,
}

pub type Map = serde_json::Map<String, Value>;

pub fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| p.join("conformance/cases").is_dir())
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// Runs every level A case against host `H`, with the pending list at
/// `pending` (a path from the repository root), and fails the test on any
/// failure or stale pending entry.
pub fn level_a<H: Host>(label: &str, pending: &str) {
    let repo = repo();
    let mut tally = Pending::load(&repo, pending);
    // Other levels have their own shape and runner (level B: the desktop
    // host's; level C: the MCP host's).
    for (file, text) in case_files(&repo, "A") {
        let case: Case =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        match run::<H>(&repo, &case) {
            Ok(true) => tally.outcome(&case.id, Ok(())),
            Ok(false) => tally.unserved(&case.id),
            Err(error) => tally.outcome(&case.id, Err(error)),
        }
    }
    tally.finish(label, "A");
}

/// The case files of `level`, in name order, with their text.
pub fn case_files(repo: &Path, level: &str) -> Vec<(PathBuf, String)> {
    let mut files: Vec<PathBuf> = fs::read_dir(repo.join("conformance/cases"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|file| {
            let text = fs::read_to_string(&file).unwrap();
            let case: Value =
                serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            (case["level"] == level).then_some((file, text))
        })
        .collect()
}

/// A host's pending list and what its run came to: a pending case fails
/// the run when it passes, and so does an entry no case of the level has.
pub struct Pending {
    path: String,
    reasons: BTreeMap<String, String>,
    ids: Vec<String>,
    failures: Vec<String>,
    passed: usize,
    waiting: usize,
    unserved: usize,
}

impl Pending {
    /// The pending list at `path`, a path from the repository root.
    pub fn load(repo: &Path, path: &str) -> Pending {
        let text = fs::read_to_string(repo.join(path)).unwrap();
        Pending {
            path: path.to_owned(),
            reasons: serde_json::from_str(&text).unwrap(),
            ids: Vec::new(),
            failures: Vec::new(),
            passed: 0,
            waiting: 0,
            unserved: 0,
        }
    }

    /// Case `id` passed, or failed with `error`.
    pub fn outcome(&mut self, id: &str, outcome: Result<(), String>) {
        self.ids.push(id.to_owned());
        match (outcome, self.reasons.get(id)) {
            (Ok(()), None) => self.passed += 1,
            (Err(error), None) => self.failures.push(format!("{id}: {error}")),
            (Err(error), Some(reason)) => {
                self.waiting += 1;
                println!("pending {id}: {reason} ({error})");
            }
            (Ok(()), Some(_)) => self
                .failures
                .push(format!("{id} passes; remove it from {}", self.path)),
        }
    }

    /// Case `id` names a principal this host does not serve.
    pub fn unserved(&mut self, id: &str) {
        self.ids.push(id.to_owned());
        self.unserved += 1;
    }

    /// Prints the run's counts and fails the test on any failure.
    pub fn finish(mut self, label: &str, level: &str) {
        for id in self.reasons.keys().filter(|id| !self.ids.contains(id)) {
            self.failures.push(format!(
                "{id} is pending but no level {level} case has that id"
            ));
        }
        assert!(!self.ids.is_empty(), "no level {level} case");
        let served = if self.unserved > 0 {
            format!(", {} not served", self.unserved)
        } else {
            String::new()
        };
        println!(
            "{label}: {} passed, {} pending, {} failed{served}",
            self.passed,
            self.waiting,
            self.failures.len()
        );
        assert!(self.failures.is_empty(), "\n{}", self.failures.join("\n"));
    }
}

/// A scratch directory for one run of one case, removed afterwards.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// An empty scratch directory named `name` in the system's temporary
    /// directory.
    pub fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        Scratch(path)
    }

    /// The case's sources in the scratch directory: `main` from `fixture`,
    /// then the others from theirs, with the setup actions applied to
    /// `main` (`spec/conformance.md` §3). They are made in a folder beside
    /// the scratch directory, which one rename then puts in its place, so
    /// nothing happens at or under a source's path before the case begins:
    /// FSEvents reports what did to a stream started there later, late and
    /// merged with what happens there next.
    pub fn sources(
        &self,
        repo: &Path,
        fixture: &str,
        others: &BTreeMap<String, String>,
        setup: &[Value],
    ) -> Result<Vec<(String, PathBuf)>, String> {
        let mut name = self.0.file_name().unwrap_or_default().to_owned();
        name.push(".staged");
        let staged = self.0.with_file_name(name);
        let _ = fs::remove_dir_all(&staged);
        let fixtures = repo.join("conformance/fixtures");
        let made = stage(&staged, &fixtures, fixture, others, setup)
            .and_then(|()| fs::rename(&staged, &self.0).map_err(|e| e.to_string()));
        if made.is_err() {
            let _ = fs::remove_dir_all(&staged);
        }
        made?;
        Ok(std::iter::once("main")
            .chain(others.keys().map(String::as_str))
            .map(|id| (id.to_owned(), self.0.join(id)))
            .collect())
    }
}

/// Each source's fixture copied into `at`, with `setup` applied to `main`.
fn stage(
    at: &Path,
    fixtures: &Path,
    fixture: &str,
    others: &BTreeMap<String, String>,
    setup: &[Value],
) -> Result<(), String> {
    let main = at.join("main");
    copy_tree(&fixtures.join(fixture), &main)?;
    for (id, fixture) in others {
        copy_tree(&fixtures.join(fixture), &at.join(id))?;
    }
    setup.iter().try_for_each(|action| apply(&main, action))
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs one case; false when the host does not serve its principal.
fn run<H: Host>(repo: &Path, case: &Case) -> Result<bool, String> {
    // Hosts run at once in one test process: each run has its own folder.
    static RUN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let temp = Scratch::new(&format!(
        "artidir-conformance-{}-{}-{}",
        std::process::id(),
        RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        case.id
    ));
    let sources = temp.sources(repo, &case.fixture, &case.sources, &case.setup)?;
    let main = temp.0.join("main");
    let state = temp.0.join("state");
    let mut bindings: HashMap<String, String> = HashMap::new();
    let mut host = if case.without_main {
        if case.machine {
            return Err("a case without main takes no sources from machine state".into());
        }
        let others: Vec<(String, PathBuf)> = sources
            .iter()
            .filter(|(id, _)| id != "main")
            .cloned()
            .collect();
        H::start(&others, &state)?
    } else if case.machine {
        // `main` is the workspace folder; each other source is a folder
        // `source.mount` may name, by `$folder_<id>`.
        for (id, root) in sources.iter().filter(|(id, _)| id != "main") {
            let path = root
                .to_str()
                .ok_or("a scratch folder's path is not UTF-8")?;
            let name = format!("folder_{}", id.replace('-', "_"));
            bindings.insert(name, Value::from(path).to_string());
        }
        H::start_machine(&main, &state)?
    } else {
        H::start(&sources, &state)?
    };
    let roots = forbidden_texts(&temp.0);
    if let Some(device) = device_of(&case.principal) {
        write_device(&state, device)?;
    }
    // A guest of a moment a step binds (`moment`) opens at the first step
    // made as it, once the moment is bound.
    let later = case.principal["at"]
        .as_str()
        .is_some_and(|at| at.starts_with('$'));
    let mut principal = None;
    if later && !host.serves(&case.principal) {
        return Ok(false);
    }
    if !later {
        let Some(minted) = host.principal(&case.principal, &roots)? else {
            return Ok(false);
        };
        principal = Some(minted);
    }
    let shell = host.shell();
    for (index, step) in case.steps.iter().enumerate() {
        let kind = step
            .call
            .clone()
            .unwrap_or_else(|| if step.act.is_some() { "act" } else { "await" }.to_owned());
        let at = |what: String| format!("step {} ({kind}): {what}", index + 1);
        if let Some(action) = &step.act {
            if !moment(action, &mut bindings).map_err(at)? {
                apply(&main, action).map_err(at)?;
            }
            continue;
        }
        let wait = match &step.wait {
            Some(wait) => {
                let text = substitute(wait.get(), &bindings).map_err(at)?;
                Some(serde_json::from_str::<Await>(&text).map_err(|e| at(e.to_string()))?)
            }
            None => None,
        };
        let as_principal = match &wait {
            Some(wait) => wait.who.is_none(),
            None => step.who.is_none(),
        };
        if as_principal && principal.is_none() {
            let text = substitute(&case.principal.to_string(), &bindings).map_err(at)?;
            let named: Value = serde_json::from_str(&text).map_err(|e| at(e.to_string()))?;
            let Some(minted) = host.principal(&named, &roots).map_err(at)? else {
                return Ok(false);
            };
            principal = Some(minted);
        }
        // A step as the shell before the guest opens names no principal.
        let principal = principal.as_ref().unwrap_or(&shell);
        if let Some(wait) = &wait {
            let who = if wait.who.is_some() {
                &shell
            } else {
                principal
            };
            awaited(&mut host, who, wait, &roots).map_err(at)?;
            continue;
        }
        let (Some(method), Some(params)) = (&step.call, &step.params) else {
            return Err(at("a step is a call, an act, or an await".into()));
        };
        let who = match step.who.as_deref() {
            None => principal,
            Some("shell") => &shell,
            // A device beside the case's principal is level C's.
            Some(other) => return Err(at(format!("a level A step is not made as {other}"))),
        };
        let params = substitute(params.get(), &bindings).map_err(at)?;
        let expect = bound(&step.expect, &bindings).map_err(at)?;
        let unchanged = unchanged_before(&expect, &main);
        let response = call(&mut host, who, method, &params, index, &roots).map_err(at)?;
        check(&expect, &response, &main, &unchanged).map_err(at)?;
        for (name, path) in &step.bind {
            let value =
                lookup(&response, path).ok_or_else(|| at(format!("nothing at {path} to bind")))?;
            bindings.insert(name.clone(), value.to_string());
        }
    }
    Ok(true)
}

/// One request with the params' exact text; the response, refused if it
/// carries a temporary root's native path.
pub fn call<H: Host>(
    host: &mut H,
    who: &H::Who,
    method: &str,
    params: &str,
    index: usize,
    roots: &[String],
) -> Result<Value, String> {
    let method = serde_json::to_string(method).map_err(|e| e.to_string())?;
    let request =
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{index},\"method\":{method},\"params\":{params}}}");
    let text = host.call(who, &request)?;
    if let Some(root) = roots.iter().find(|root| text.contains(root.as_str())) {
        return Err(format!("the response carries a native path ({root})"));
    }
    serde_json::from_str(&text).map_err(|e| format!("response is not JSON: {e}"))
}

/// The secret of the device a case names: a test value, never a real one.
pub const DEVICE_SECRET: &str = "c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00c0ffee00";

/// The id the device a case names has in `devices.json`.
pub const DEVICE_ID: &str = "d-00000000000000c0";

/// The device a case's principal names: the principal itself when it is
/// a device, or the device that opens a guest; none otherwise.
pub fn device_of(principal: &Value) -> Option<&Value> {
    match principal["kind"].as_str() {
        Some("device") => Some(principal),
        Some("guest") => principal.get("device").filter(|d| d.is_object()),
        _ => None,
    }
}

/// Writes `devices.json` in machine state with the device a case names,
/// the listener on, as the shell would after the user added it
/// (`spec/conformance.md` §3): its name, whether it holds everything, the
/// apps it may write (`writes`), whether it may write documents, the mounted sources it may
/// read (`sources`) and, of them, write documents in (`documentSources`),
/// and the digest of [`DEVICE_SECRET`], never the secret.
pub fn write_device(state: &Path, device: &Value) -> Result<(), String> {
    let name = device["name"].as_str().unwrap_or("Test device");
    let digest = Sha256::digest(DEVICE_SECRET.as_bytes());
    let digest: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let mut record = serde_json::json!({
        "id": DEVICE_ID,
        "name": name,
        "secret": format!("sha256:{digest}"),
        "apps": device.get("writes").cloned().unwrap_or_else(|| serde_json::json!([])),
        "documents": device["documents"].as_bool().unwrap_or(false),
    });
    // Named only when the case gives some, as the core writes the file.
    if device["everything"].as_bool() == Some(true) {
        record["everything"] = true.into();
    }
    for field in ["sources", "documentSources"] {
        if let Some(sources) = device.get(field).filter(|s| s.is_array()) {
            record[field] = sources.clone();
        }
    }
    let file = serde_json::json!({
        "version": 1,
        "on": true,
        "devices": [record],
    });
    fs::create_dir_all(state).map_err(|e| e.to_string())?;
    fs::write(state.join("devices.json"), file.to_string()).map_err(|e| e.to_string())
}

/// A step's `moment` act, which the runner's clock takes: the second now,
/// bound as RFC 3339 under its `bind`, once that second has ended, so every
/// record made before the act is at or before the moment and every one
/// made after it is after. False for any other act.
pub fn moment(action: &Value, bindings: &mut HashMap<String, String>) -> Result<bool, String> {
    let Some(moment) = action.get("moment") else {
        return Ok(false);
    };
    let name = moment["bind"]
        .as_str()
        .ok_or("moment: bind, the name it binds")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let second = now.as_secs();
    // Past the second's end, with room for a clock read a little later.
    let next = Duration::from_secs(second + 1) + Duration::from_millis(20);
    std::thread::sleep(next.saturating_sub(now));
    bindings.insert(name.to_owned(), Value::from(rfc3339(second)).to_string());
    Ok(true)
}

/// `secs` seconds after the epoch, as RFC 3339 in UTC.
pub fn rfc3339(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let rest = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}

/// Opens the app a guest principal names, as the desktop host does: the
/// shell binds each of `folders` and `databases` — a request's name and the
/// Ref the user chose for it, with their answer to writing there where the
/// case gives one — and then opens the app, so the instance is minted with
/// those bindings (`spec/conformance.md` §3). Returns the instance id.
pub fn open_guest<H: Host>(
    host: &mut H,
    principal: &Value,
    roots: &[String],
) -> Result<String, String> {
    let shell = host.shell();
    open_guest_as(host, &shell, principal, roots)
}

/// Opens the app a guest principal names as `opener`, the shell or a
/// device, after the shell binds each of its `folders` and `databases`, at
/// its `at` when it names one. Returns the instance id.
pub fn open_guest_as<H: Host>(
    host: &mut H,
    opener: &H::Who,
    principal: &Value,
    roots: &[String],
) -> Result<String, String> {
    let app = principal["app"].as_str().ok_or("a guest names its app")?;
    let app = format!("main:{app}");
    let shell = host.shell();
    for (requests, method, chosen) in [
        ("folders", "consent.bind", "folder"),
        ("databases", "consent.bindDatabase", "file"),
    ] {
        for (name, target) in principal[requests].as_object().into_iter().flatten() {
            let mut params = serde_json::json!({ "ref": app, "name": name, chosen: target });
            // A folder bound for writing too, or with a no to it.
            if let Some(answers) = target.as_object() {
                params[chosen] = answers["folder"].clone();
                params["write"] = answers["write"].clone();
            }
            let response = call(host, &shell, method, &params.to_string(), 0, roots)?;
            if response["result"]["contract"].is_null() {
                return Err(format!(
                    "{method} {name}: {}",
                    response["error"]["data"]["reason"]
                ));
            }
        }
    }
    let mut params = serde_json::json!({ "ref": app });
    // A guest of the past: the moment it opens at (decision 49).
    if let Some(at) = principal.get("at").filter(|at| at.is_string()) {
        params["at"] = at.clone();
    }
    let params = params.to_string();
    let response = call(host, opener, "guest.open", &params, 0, roots)?;
    response["result"]["instance"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("guest.open: {}", response["error"]["data"]["reason"]))
}

/// Takes the notifications `wait` expects for `who`, in order, each within
/// its time, and with `exactly` (the default) nothing else.
fn awaited<H: Host>(
    host: &mut H,
    who: &H::Who,
    wait: &Await,
    roots: &[String],
) -> Result<(), String> {
    let within = Duration::from_millis(wait.within_ms.unwrap_or(10_000));
    let quiet = Duration::from_millis(wait.quiet_ms.unwrap_or(500));
    let exactly = wait.exactly.unwrap_or(true);
    let next = |host: &mut H, wait: Duration| -> Result<Option<Value>, String> {
        let Some(text) = host.notification(who, wait)? else {
            return Ok(None);
        };
        if let Some(root) = roots.iter().find(|root| text.contains(root.as_str())) {
            return Err(format!("a notification carries a native path ({root})"));
        }
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("notification is not JSON: {e}"))
    };
    for expected in &wait.notifications {
        let deadline = Instant::now() + within;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let got = next(host, left)?
                .ok_or_else(|| format!("no notification {expected} within {within:?}"))?;
            if contains(&got, expected) {
                break;
            }
            if exactly {
                return Err(format!("notification {got} before {expected}"));
            }
        }
    }
    if exactly && let Some(extra) = next(host, quiet)? {
        return Err(format!("an unexpected notification {extra}"));
    }
    Ok(())
}

/// The texts a response must never contain: every temporary root, as
/// given and as the system resolves it.
pub fn forbidden_texts(temp: &Path) -> Vec<String> {
    let mut texts = vec![temp.to_string_lossy().into_owned()];
    if let Ok(real) = fs::canonicalize(temp) {
        texts.push(real.to_string_lossy().into_owned());
    }
    texts
}

/// One setup action of `spec/conformance.md` §3, in the source at `root`.
pub fn apply(root: &Path, action: &Value) -> Result<(), String> {
    let (kind, args) = action
        .as_object()
        .and_then(|a| a.iter().next())
        .ok_or("an empty setup action")?;
    let rel = |key: &str| -> Result<PathBuf, String> {
        Ok(root.join(args[key].as_str().ok_or(format!("{kind}: {key}"))?))
    };
    let parent =
        |path: &Path| fs::create_dir_all(path.parent().unwrap_or(root)).map_err(|e| e.to_string());
    match kind.as_str() {
        "write" => {
            let path = rel("rel")?;
            let bytes = match (args.get("text"), args.get("bytes")) {
                (Some(Value::String(text)), _) => text.clone().into_bytes(),
                (_, Some(Value::String(encoded))) => {
                    from_base64(encoded).ok_or("write: bytes are not base64")?
                }
                _ => return Err("write: text or bytes".into()),
            };
            parent(&path)?;
            fs::write(path, bytes).map_err(|e| e.to_string())
        }
        "generate" => {
            let path = rel("rel")?;
            let size = args["size"].as_u64().ok_or("generate: size")?;
            parent(&path)?;
            let file = fs::File::create(path).map_err(|e| e.to_string())?;
            file.set_len(size).map_err(|e| e.to_string())
        }
        "populate" => {
            let folder = rel("folder")?;
            let count = args["count"].as_u64().ok_or("populate: count")?;
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            (0..count).try_for_each(|i| {
                fs::File::create(folder.join(format!("{i}.txt")))
                    .map(drop)
                    .map_err(|e| e.to_string())
            })
        }
        "symlink" => {
            let at = rel("at")?;
            let target = args["target"].as_str().ok_or("symlink: target")?;
            parent(&at)?;
            std::os::unix::fs::symlink(target, at).map_err(|e| e.to_string())
        }
        "remove" => {
            let path = rel("rel")?;
            if path.is_dir() {
                fs::remove_dir_all(path).map_err(|e| e.to_string())
            } else {
                fs::remove_file(path).map_err(|e| e.to_string())
            }
        }
        "mkdir" => fs::create_dir_all(rel("rel")?).map_err(|e| e.to_string()),
        "rename" => {
            let to = rel("to")?;
            parent(&to)?;
            fs::rename(rel("from")?, to).map_err(|e| e.to_string())
        }
        "touch" => {
            let modified = instant(args["modified"].as_str().ok_or("touch: modified")?)?;
            fs::File::options()
                .write(true)
                .open(rel("rel")?)
                .and_then(|file| file.set_modified(modified))
                .map_err(|e| e.to_string())
        }
        other => Err(format!("unknown setup action {other}")),
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` as a time (Howard Hinnant's `days_from_civil`).
fn instant(text: &str) -> Result<std::time::SystemTime, String> {
    let bad = || format!("touch: {text} is not YYYY-MM-DDTHH:MM:SSZ");
    let number = |range: std::ops::Range<usize>| -> Result<i64, String> {
        text.get(range).and_then(|n| n.parse().ok()).ok_or_else(bad)
    };
    if text.len() != 20 || !text.ends_with('Z') {
        return Err(bad());
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    let seconds = u64::try_from(seconds).map_err(|_| bad())?;
    Ok(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
}

/// `{"$repeat": [s, n]}` becomes `s` repeated `n` times, and `"$name"` the
/// value bound to `name`, in the params' text; the rest stays byte for byte.
pub fn substitute(params: &str, bindings: &HashMap<String, String>) -> Result<String, String> {
    let repeat =
        Regex::new(r#"\{\s*"\$repeat"\s*:\s*\[\s*("(?:[^"\\]|\\.)*")\s*,\s*([0-9]+)\s*\]\s*\}"#)
            .map_err(|e| e.to_string())?;
    let mut failure = None;
    let expanded = repeat.replace_all(params, |c: &regex::Captures<'_>| {
        let piece: String = serde_json::from_str(&c[1]).unwrap_or_default();
        let count: usize = c[2].parse().unwrap_or(0);
        serde_json::to_string(&piece.repeat(count)).unwrap_or_default()
    });
    let binding = Regex::new(r#""\$([A-Za-z_][A-Za-z0-9_]*)""#).map_err(|e| e.to_string())?;
    let bound = binding.replace_all(&expanded, |c: &regex::Captures<'_>| {
        match bindings.get(&c[1]) {
            Some(value) => value.clone(),
            None => {
                failure = Some(format!("${} is not bound", &c[1]));
                String::new()
            }
        }
    });
    match failure {
        Some(error) => Err(error),
        None => Ok(bound.into_owned()),
    }
}

/// A step's `expect` with each `"$name"` in it the value bound to `name`,
/// as its params take them (`substitute`), so it can pin what an earlier
/// step bound.
pub fn bound(expect: &Map, bindings: &HashMap<String, String>) -> Result<Map, String> {
    let text = serde_json::to_string(expect).map_err(|e| e.to_string())?;
    serde_json::from_str(&substitute(&text, bindings)?).map_err(|e| format!("expect: {e}"))
}

/// The file a step's `fileUnchanged` names, with its bytes before the
/// step (none when it is absent).
pub type Unchanged = Option<(String, Option<Vec<u8>>)>;

/// Reads, before a step runs, the file its `fileUnchanged` names.
pub fn unchanged_before(expect: &Map, main: &Path) -> Unchanged {
    expect
        .get("fileUnchanged")
        .and_then(Value::as_str)
        .map(|rel| (rel.to_owned(), fs::read(main.join(rel)).ok()))
}

/// What a step expects of the files in `main` after it
/// (`spec/conformance.md` §3): `fileUnchanged`, `fileEquals`, and
/// `fileAbsent`, which a link left dangling does not satisfy. Every
/// level's runner checks files here, so each holds them alike.
pub fn check_files(expect: &Map, main: &Path, unchanged: &Unchanged) -> Result<(), String> {
    if let Some((rel, before)) = unchanged
        && &fs::read(main.join(rel)).ok() != before
    {
        return Err(format!("{rel} changed"));
    }
    if let Some(wanted) = expect.get("fileEquals") {
        let rel = wanted["rel"].as_str().unwrap_or_default();
        let text =
            fs::read_to_string(main.join(rel)).map_err(|e| format!("fileEquals {rel}: {e}"))?;
        if wanted["text"].as_str() != Some(text.as_str()) {
            return Err(format!("{rel} holds {text:?}, not {}", wanted["text"]));
        }
    }
    if let Some(rel) = expect.get("fileAbsent").and_then(Value::as_str)
        && fs::symlink_metadata(main.join(rel)).is_ok()
    {
        return Err(format!("{rel} exists"));
    }
    Ok(())
}

/// A call's response against its step's `expect` (`spec/conformance.md`
/// §3): its error or result, and the files.
pub fn check(
    expect: &Map,
    response: &Value,
    main: &Path,
    unchanged: &Unchanged,
) -> Result<(), String> {
    let error = response.get("error");
    match (expect.get("error"), error) {
        (Some(wanted), Some(actual)) => {
            let reason = &actual["data"]["reason"];
            if reason != &wanted["reason"] {
                return Err(format!("expected error {}, got {reason}", wanted["reason"]));
            }
            if let Some(data) = wanted.get("data")
                && !contains(&actual["data"], data)
            {
                return Err(format!("error data {} lacks {data}", actual["data"]));
            }
        }
        (Some(wanted), None) => {
            return Err(format!("expected error {}, got a result", wanted["reason"]));
        }
        (None, Some(actual)) => return Err(format!("unexpected error {}", actual["data"])),
        (None, None) => {}
    }
    let result = &response["result"];
    if let Some(wanted) = expect.get("result")
        && !contains(result, wanted)
    {
        return Err(format!("result {result} lacks {wanted}"));
    }
    if let Some(rel) = expect.get("revisionOf").and_then(Value::as_str) {
        let bytes = fs::read(main.join(rel)).map_err(|e| format!("revisionOf {rel}: {e}"))?;
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let revision = format!("sha256:{digest}");
        if result["revision"].as_str() != Some(revision.as_str()) {
            return Err(format!(
                "revision {} is not {revision} of {rel}",
                result["revision"]
            ));
        }
    }
    check_files(expect, main, unchanged)?;
    let listed: Vec<&str> = result["entries"]
        .as_array()
        .map(|entries| entries.iter().filter_map(|e| e["ref"].as_str()).collect())
        .unwrap_or_default();
    for rel in expect
        .get("entriesInclude")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let wanted = format!("main:{}", rel.as_str().unwrap_or_default());
        if !listed.contains(&wanted.as_str()) {
            return Err(format!("{wanted} is not listed"));
        }
    }
    for rel in expect
        .get("entriesExclude")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let unwanted = format!("main:{}", rel.as_str().unwrap_or_default());
        if listed.contains(&unwanted.as_str()) {
            return Err(format!("{unwanted} is listed"));
        }
    }
    let text = response.to_string();
    for unwanted in expect
        .get("never")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if text.contains(unwanted) {
            return Err(format!("the response contains {unwanted:?}"));
        }
    }
    for wanted in expect
        .get("contains")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !holds(result, wanted) {
            return Err(format!("no string in the result contains {wanted:?}"));
        }
    }
    Ok(())
}

/// Whether some string in `value`, at any depth, contains `word`: what a
/// step's `contains` asks of a text the result carries, such as a page
/// (`spec/conformance.md` §3).
pub fn holds(value: &Value, word: &str) -> bool {
    match value {
        Value::String(text) => text.contains(word),
        Value::Array(items) => items.iter().any(|item| holds(item, word)),
        Value::Object(members) => members.values().any(|member| holds(member, word)),
        _ => false,
    }
}

/// Subset matching (`spec/conformance.md` §3): an expected object's every
/// key matches; each element of an expected array matches some actual
/// element; scalars compare exactly.
pub fn contains(actual: &Value, expected: &Value) -> bool {
    match (actual, expected) {
        (Value::Object(actual), Value::Object(expected)) => expected
            .iter()
            .all(|(key, value)| actual.get(key).is_some_and(|a| contains(a, value))),
        (Value::Array(actual), Value::Array(expected)) => expected
            .iter()
            .all(|value| actual.iter().any(|a| contains(a, value))),
        _ => actual == expected,
    }
}

/// The value at a dotted `path`, as a step's `bind` names it: a key of an
/// object, or the index of an array's element, counted from 0.
pub fn lookup<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    path.split('.').try_fold(value, |node, key| match node {
        Value::Array(items) => key.parse::<usize>().ok().and_then(|at| items.get(at)),
        _ => node.get(key),
    })
}

/// `from` copied to `to`, in name order, its symbolic links as links.
fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let mut entries: Vec<_> = fs::read_dir(from)
        .map_err(|e| format!("{}: {e}", from.display()))?
        .map(|e| e.map(|e| e.path()))
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort();
    for path in entries {
        let target = to.join(path.file_name().unwrap_or_default());
        let kind = fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type();
        if kind.is_symlink() {
            let link = fs::read_link(&path).map_err(|e| e.to_string())?;
            std::os::unix::fs::symlink(link, target).map_err(|e| e.to_string())?;
        } else if kind.is_dir() {
            copy_tree(&path, &target)?;
        } else {
            fs::copy(&path, &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn from_base64(text: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits = 0u32;
    let mut count = 0;
    let mut out = Vec::new();
    for c in text.trim_end_matches('=').bytes() {
        bits = (bits << 6) | u32::try_from(ALPHABET.iter().position(|&a| a == c)?).ok()?;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push(u8::try_from((bits >> count) & 0xff).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{Map, Scratch, bound, contains, from_base64, lookup, repo, rfc3339, substitute};
    use serde_json::Value;
    use std::collections::{BTreeMap, HashMap};
    use std::fs;

    /// FSEvents reports what happened at or under a path shortly before a
    /// stream on it started, late and merged with what happens there next,
    /// so a case's sources are made beside the scratch folder, which appears
    /// whole by one rename: a setup that fails leaves nothing behind, and
    /// one that succeeds leaves the sources alone in the scratch folder.
    #[test]
    fn a_case_s_sources_appear_whole_by_one_rename() {
        let repo = repo();
        let others = BTreeMap::from([("other".to_owned(), "basic".to_owned())]);
        let pid = std::process::id();
        // What the temporary directory holds under a scratch folder's name.
        let named = |scratch: &Scratch| -> Vec<String> {
            let name = scratch.0.file_name().unwrap().to_str().unwrap();
            let mut found: Vec<String> = fs::read_dir(scratch.0.parent().unwrap())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n.starts_with(name))
                .collect();
            found.sort();
            found
        };
        let failed = Scratch::new(&format!("artidir-conformance-runner-{pid}-failed"));
        let absent = [serde_json::json!({ "rename": { "from": "absent.md", "to": "x.md" } })];
        assert!(failed.sources(&repo, "basic", &others, &absent).is_err());
        assert!(named(&failed).is_empty(), "a failed setup left a folder");
        let made = Scratch::new(&format!("artidir-conformance-runner-{pid}-made"));
        let setup = [serde_json::json!({ "write": { "rel": "notes/new.md", "text": "new\n" } })];
        let sources = made.sources(&repo, "basic", &others, &setup).unwrap();
        assert_eq!(
            sources,
            [
                ("main".to_owned(), made.0.join("main")),
                ("other".to_owned(), made.0.join("other"))
            ]
        );
        let name = made.0.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(named(&made), [name], "the staging folder was left");
        let mut left: Vec<String> = fs::read_dir(&made.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["main", "other"]);
        assert_eq!(
            fs::read_to_string(made.0.join("main/notes/new.md")).unwrap(),
            "new\n"
        );
        assert!(made.0.join("main/notes/hello.md").is_file());
        assert!(made.0.join("other/notes/hello.md").is_file());
        assert!(!made.0.join("other/notes/new.md").exists());
    }

    #[test]
    fn the_runner_substitutes_matches_and_decodes() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_790_553_725), "2026-09-28T00:02:05Z");
        let bindings = HashMap::from([("rev".to_owned(), "\"sha256:ab\"".to_owned())]);
        assert_eq!(
            substitute(r#"{"b":1, "baseRevision": "$rev","n":1.50}"#, &bindings).unwrap(),
            r#"{"b":1, "baseRevision": "sha256:ab","n":1.50}"#,
            "everything else stays byte for byte"
        );
        assert_eq!(
            substitute(r#"{"content": {"$repeat": ["ab", 3]}}"#, &bindings).unwrap(),
            r#"{"content": "ababab"}"#
        );
        assert!(substitute(r#"{"x": "$unbound"}"#, &bindings).is_err());
        let expect: Map = serde_json::from_str(r#"{"result": {"at": "$rev", "n": "$5"}}"#).unwrap();
        assert_eq!(
            Value::Object(bound(&expect, &bindings).unwrap()),
            serde_json::json!({"result": {"at": "sha256:ab", "n": "$5"}}),
            "an expect pins what was bound"
        );
        let actual =
            serde_json::json!({"a": 1, "list": [{"k": 1, "v": 2}, {"k": 3}], "extra": true});
        assert!(contains(
            &actual,
            &serde_json::json!({"a": 1, "list": [{"k": 3}]})
        ));
        assert!(!contains(&actual, &serde_json::json!({"a": 2})));
        assert!(!contains(&actual, &serde_json::json!({"list": [{"k": 4}]})));
        assert_eq!(
            lookup(
                &serde_json::json!({"result": {"revision": "r"}}),
                "result.revision"
            ),
            Some(&Value::from("r"))
        );
        assert_eq!(from_base64("aGVsbG8K"), Some(b"hello\n".to_vec()));
    }
}
