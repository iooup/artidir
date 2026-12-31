//! Helpers shared by the core's tests: scratch directories and the
//! dispatchers they serve, shorthand for Refs and revisions, the day their
//! fake clocks start, a JSON-RPC call, a folder tree as a read must leave
//! it, and the benchmarks' timing and table rows. Compiled only for tests.

use crate::clock::fake::FakeClock;
use crate::ctx::Ctx;
use crate::fsroot::Root;
use crate::policy::Principal;
use crate::refs::{Ref, Rel, SourceId};
use crate::rpc::{Config, Dispatcher, SourceConfig};
use crate::store::Revision;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Marks, while it lives, that this thread holds one of the process-wide
/// locks, so a test asks whether a question came under it by asking the
/// mark, not by timing a try of the lock that another test may hold.
pub(crate) struct Here(&'static std::thread::LocalKey<std::cell::Cell<bool>>);

impl Here {
    pub(crate) fn mark(key: &'static std::thread::LocalKey<std::cell::Cell<bool>>) -> Here {
        key.set(true);
        Here(key)
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// A fresh directory for one test, removed when dropped. The source root is
/// its `root/` folder, so a test can place files just outside it. Paths
/// given to its methods are relative to the scratch directory.
pub(crate) struct Scratch {
    pub(crate) path: PathBuf,
}

impl Scratch {
    pub(crate) fn new() -> Scratch {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("artidir-core-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("root")).unwrap();
        Scratch { path }
    }

    pub(crate) fn root_path(&self) -> PathBuf {
        self.path.join("root")
    }

    pub(crate) fn file(&self, rel: &str, content: &str) {
        self.bytes(rel, content.as_bytes());
    }

    pub(crate) fn bytes(&self, rel: &str, content: &[u8]) {
        let path = self.path.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    pub(crate) fn dir(&self, rel: &str) {
        fs::create_dir_all(self.path.join(rel)).unwrap();
    }

    pub(crate) fn symlink(&self, at: &str, target: impl AsRef<Path>) {
        let path = self.path.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
    }

    /// The text at `rel`, or `None` when nothing is there.
    pub(crate) fn text(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.path.join(rel)).ok()
    }

    pub(crate) fn exists(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.path.join(rel)).is_ok()
    }

    /// The names in the folder `rel`, hidden ones included, sorted.
    pub(crate) fn names(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path.join(rel))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub(crate) fn root(&self) -> Root {
        Root::open(&ctx(), SourceId::main(), &self.root_path()).unwrap()
    }

    /// A dispatcher serving `main` at `root/`, with machine state in
    /// `state/`, on a fake clock at [`DAY`].
    pub(crate) fn dispatcher(&self) -> Dispatcher {
        on_fake_clock(Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: self.root_path(),
            }],
            state: Some(self.path.join("state")),
            workspace: None,
        })
    }

    /// A dispatcher whose sources come from machine state in `state/`,
    /// with the default workspace folder at `workspace`, on a fake clock at
    /// [`DAY`].
    pub(crate) fn machine(&self, workspace: PathBuf) -> Dispatcher {
        on_fake_clock(Config {
            sources: Vec::new(),
            state: Some(self.path.join("state")),
            workspace: Some(workspace),
        })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Whether taking a permission away refuses this process: root passes
/// every permission, so a test that needs the refusal has nothing to
/// provoke and is skipped, saying why (`script/linux.sh` runs the gate as
/// an unprivileged user).
pub(crate) fn permissions_refuse(s: &Scratch, test: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let probe = s.path.join(".permission-probe");
    let refused = fs::write(&probe, "x").is_ok()
        && fs::set_permissions(&probe, fs::Permissions::from_mode(0o000)).is_ok()
        && fs::read(&probe).is_err();
    let _ = fs::set_permissions(&probe, fs::Permissions::from_mode(0o644));
    let _ = fs::remove_file(&probe);
    if !refused {
        eprintln!("skip {test}: this process reads a file whose permissions were taken away");
    }
    refused
}

pub(crate) fn ctx() -> Ctx {
    Ctx::background()
}

pub(crate) fn rel(text: &str) -> Rel {
    Rel::parse(text).unwrap()
}

pub(crate) fn main_ref(text: &str) -> Ref {
    Ref::new(SourceId::main(), rel(text))
}

/// The check of a caller that may reach every Ref.
pub(crate) fn all(_: &Ref) -> bool {
    true
}

/// The revision `text` spells.
pub(crate) fn rev(text: &str) -> Revision {
    Revision::parse(text).unwrap()
}

/// The revision of `hello\n`.
pub(crate) const HELLO: &str =
    "sha256:5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
/// The revision of `mine\n`.
pub(crate) const MINE: &str =
    "sha256:fcbc800db3f1867000b852f1ce0044b8f1584f76ade1ed6e65189824f95c3cda";
/// A revision no file has.
pub(crate) const STALE: &str =
    "sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// Every path below `dir`, never through a symlink, with whether it is a
/// folder, its size, and its modification time: what a read-only command
/// must leave as it was. Keyed by path, so a comparison never depends on
/// the order the system lists entries in.
pub(crate) fn tree(dir: &Path) -> BTreeMap<String, (bool, u64, Option<SystemTime>)> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, (bool, u64, Option<SystemTime>)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            out.insert(rel, (meta.is_dir(), meta.len(), meta.modified().ok()));
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// How long each of `runs` runs of `work` took, by the wall clock; `work`
/// is given the run's number. For the benchmarks.
pub(crate) fn time(runs: usize, mut work: impl FnMut(usize)) -> Vec<Duration> {
    (0..runs)
        .map(|i| {
            let start = Instant::now();
            work(i);
            start.elapsed()
        })
        .collect()
}

/// Prints a benchmark's Markdown table row: its label, the runs, and their
/// median, 95th percentile, and minimum, in milliseconds.
pub(crate) fn row(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let n = samples.len();
    let ms = |d: Duration| format!("{:.3}", d.as_secs_f64() * 1000.0);
    println!(
        "| {label} | {n} | {} | {} | {} |",
        ms(samples[n / 2]),
        ms(samples[(n * 95).div_ceil(100).saturating_sub(1)]),
        ms(samples[0])
    );
}

/// The day the tests' fake clocks start: 2026-09-28, 00:00 UTC.
pub(crate) const DAY: u64 = 20_724;

/// A dispatcher of `config`, on a fake clock at [`DAY`].
pub(crate) fn on_fake_clock(config: Config) -> Dispatcher {
    Dispatcher::with_clock(config, Arc::new(FakeClock::at_day(DAY))).unwrap()
}

/// The response to `method` with `params`, called on `d` as `who`.
pub(crate) fn rpc(d: &Dispatcher, who: &Principal, method: &str, params: Value) -> Value {
    let request =
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    serde_json::from_str(d.call(&Ctx::background(), who, &request).text().unwrap()).unwrap()
}

/// Where `value` departs from `schema`, as far as the reports' schemas
/// use JSON Schema: `$ref` into `$defs`, `type`, `const`, `enum`,
/// `required`, `properties` (and no member beside them), and `items`.
pub(crate) fn departures(defs: &Value, schema: &Value, value: &Value, at: &str) -> Vec<String> {
    if let Some(name) = schema["$ref"]
        .as_str()
        .and_then(|r| r.strip_prefix("#/$defs/"))
    {
        return departures(defs, &defs[name], value, at);
    }
    let mut found = Vec::new();
    let is = match schema["type"].as_str() {
        Some("object") => value.is_object(),
        Some("array") => value.is_array(),
        Some("string") => value.is_string(),
        Some("integer") => value.is_u64() || value.is_i64(),
        Some("boolean") => value.is_boolean(),
        _ => true,
    };
    if !is {
        found.push(format!("{at}: not {}", schema["type"]));
    }
    if !schema["const"].is_null() && schema["const"] != *value {
        found.push(format!("{at}: not {}", schema["const"]));
    }
    if let Some(values) = schema["enum"].as_array()
        && !values.contains(value)
    {
        found.push(format!("{at}: {value} is not one of {values:?}"));
    }
    if let Some(properties) = schema["properties"].as_object() {
        let object = value.as_object().cloned().unwrap_or_default();
        for required in schema["required"].as_array().into_iter().flatten() {
            if !object.contains_key(required.as_str().unwrap()) {
                found.push(format!("{at}: no {required}"));
            }
        }
        for (key, member) in &object {
            match properties.get(key) {
                Some(property) => {
                    found.extend(departures(defs, property, member, &format!("{at}/{key}")))
                }
                None => found.push(format!("{at}/{key}: not in the schema")),
            }
        }
    }
    if !schema["items"].is_null() {
        for (index, item) in value.as_array().into_iter().flatten().enumerate() {
            found.extend(departures(
                defs,
                &schema["items"],
                item,
                &format!("{at}/{index}"),
            ));
        }
    }
    found
}
