//! The lab every test runs in: a scratch folder that is removed however
//! the test ends, a home inside it, and stand-ins for `curl`, `security`,
//! and `secret-tool` written into it. A stand-in records what it was
//! started with (its arguments, its environment, what it read) and does
//! what the test's mode file says; each ends by itself, and the lab ends
//! any group a stand-in leads that is still there when it is dropped.

use crate::bindings::{self, Binding};
use crate::commands::{self, Io};
use crate::context::{Context, SystemEnv};
use crate::folder::{Folder, random_hex};
use crate::grammar::HeaderForm;
use crate::store::Store;
use serde_json::Value;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The key every test binds: text found nowhere else, so a search for it
/// finds only where it went.
pub const KEY: &str = "sk-artidir-LEAK-7d1c0f9a2b5e";
/// The host every test binds it to.
pub const HOST: &str = "api.example.com";
/// The time every command is told it is: 2027-01-01T00:00:00Z.
pub const NOW: i64 = 1_798_761_600;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// The stand-ins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Curl,
    Security,
    /// `secret-tool`.
    Secret,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Tool::Curl => "curl",
            Tool::Security => "security",
            Tool::Secret => "secret-tool",
        }
    }
}

pub struct Lab {
    pub root: PathBuf,
    pub home: PathBuf,
    /// Where the stand-ins record what they were given.
    pub rec: PathBuf,
    pub bin: PathBuf,
}

/// What a command gave back.
pub struct Ran {
    pub code: u8,
    pub out: Vec<u8>,
    pub err: String,
}

impl Ran {
    pub fn out(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.out)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {} / {}", self.out(), self.err))
    }
}

const RECORD: &str = r#"#!/bin/sh
rec='@REC@'
tool='@TOOL@'
echo "$$" >> "$rec/pids"
mode=$(cat "$rec/$tool.mode" 2>/dev/null)
n=$(cat "$rec/$tool.calls" 2>/dev/null || echo 0)
n=$((n + 1))
echo "$n" > "$rec/$tool.calls"
for a in "$@"; do printf '%s\n' "$a"; done > "$rec/$tool.argv.$n"
env > "$rec/$tool.env.$n"
ulimit -c > "$rec/$tool.core.$n"
"#;

const CURL: &str = r#"[ -f "$rec/log.path" ] && cp "$(cat "$rec/log.path")" "$rec/curl.log.$n" 2>/dev/null
# What its standard input is, and what the folder holds, before it reads.
# The type is read from the descriptor: on macOS a test of /dev/stdin
# looks the path up through devfs, which now and then finds nothing under
# load, a pipe's or a file's alike; stat with no file reads fd 0 itself.
if [ "$(uname)" = Darwin ]; then type=$(stat -f %HT); else type=$(stat -L -c %F /dev/stdin); fi
case $type in
  'Fifo File'|fifo) echo pipe ;;
  'Regular File'|'regular file'|'regular empty file') echo file ;;
  *) echo other ;;
esac > "$rec/curl.stdin.$n"
[ -f "$rec/folder.path" ] && ls -a "$(cat "$rec/folder.path")" > "$rec/curl.folder.$n"
cat "$3" > "$rec/curl.config.$n" &
cat > "$rec/curl.body.$n"
wait
b=$(sed -n 's/^write-out = "\(<<artidir-keys:[0-9a-f]*>>\).*/\1/p' "$rec/curl.config.$n")
key=$(sed -n 's/^header = "Authorization: Bearer \(.*\)"$/\1/p' "$rec/curl.config.$n")
case "$mode" in
  echo) cat "$rec/curl.config.$n"; printf '%s200 text/plain' "$b" ;;
  echo-type) printf 'fine'; printf '%s200 text/%s' "$b" "$key" ;;
  hang) sleep 20 ;;
  hang-child) sleep 20 & wait ;;
  trickle) i=0; while [ $i -lt 100 ]; do printf x; sleep 0.1; i=$((i + 1)); done ;;
  flood) head -c 60000000 /dev/zero ;;
  nothing) ;;
  fail) printf 'curl: (60) SSL certificate problem near %s\n' "$key" >&2; exit 60 ;;
  status) cat "$rec/curl.stderr" >&2; exit "$(cat "$rec/curl.exit")" ;;
  *)
    cat "$rec/answer.body" 2>/dev/null
    printf '%s%s %s' "$b" "$(cat "$rec/answer.status" 2>/dev/null || echo 200)" "$(cat "$rec/answer.type" 2>/dev/null)"
    ;;
esac
"#;

const SECURITY: &str = r#"svc=''; acct=''; given=''
if [ "$1" = -i ]; then
  cat > "$rec/security.stdin.$n"
  line=$(head -n 1 "$rec/security.stdin.$n")
  cmd=${line%% *}
  svc=$(printf '%s\n' "$line" | sed -n 's/^[^ ]* -s "\([^"]*\)".*/\1/p')
  acct=$(printf '%s\n' "$line" | sed -n 's/.* -a "\([^"]*\)".*/\1/p')
  given=$(printf '%s\n' "$line" | sed -n 's/.* -w "\(.*\)"$/\1/p' | sed 's/\\\(.\)/\1/g')
else
  cmd=$1; shift
  while [ $# -gt 0 ]; do
    case "$1" in -s) svc=$2; shift ;; -a) acct=$2; shift ;; esac
    shift
  done
fi
case "$mode" in cut128*) given=$(printf '%s' "$given" | cut -c1-128) ;; esac
store="$rec/keychain"
case "$mode" in
  locked) echo 'security: SecKeychainSearchCopyNext: User interaction is not allowed.' >&2; exit 36 ;;
  refuse) echo 'security: SecKeychainItemCopyContent: The user name or passphrase you entered is not correct.' >&2; exit 51 ;;
  empty) exit 0 ;;
  spaced) printf 'two words\n'; exit 0 ;;
  flood) head -c 100000 /dev/zero | tr '\0' k; exit 0 ;;
  hang) sleep 20; exit 0 ;;
  swap) cp "$rec/swap.json" "$(cat "$rec/swap.path")" ;;
esac
[ "$svc" = artidir-keys ] || { echo "security: not artidir-keys's service" >&2; exit 2; }
case "$cmd" in
  add-generic-password)
    # As security -i ends a failed command: its words, then its own line.
    if [ "$mode" = addcut ]; then
      cat "$rec/security.stderr" >&2; printf '%s%s\n' "$given" "$given" >&2; exit 1
    fi
    if [ "$mode" = addrefused ]; then
      echo 'security: SecKeychainItemCreateFromContent (<default>): User interaction is not allowed.' >&2
      echo 'add-generic-password: returned 25308' >&2; exit 1
    fi
    grep -v "^$acct " "$store" > "$store.new" 2>/dev/null
    printf '%s %s\n' "$acct" "$given" >> "$store.new"
    mv "$store.new" "$store"
    [ "$mode" = keptfailed ] && { echo 'add-generic-password: returned 1' >&2; exit 1; }
    exit 0 ;;
  find-generic-password)
    [ "$mode" = readlocked ] && { echo 'security: SecKeychainSearchCopyNext: User interaction is not allowed.' >&2; exit 36; }
    line=$(grep "^$acct " "$store" 2>/dev/null) || exit 44
    printf '%s\n' "${line#* }"; exit 0 ;;
  delete-generic-password)
    [ "$mode" = cut128-stuck ] && { echo 'security: SecKeychainItemDelete: The user name or passphrase you entered is not correct.' >&2; exit 51; }
    grep -q "^$acct " "$store" 2>/dev/null || exit 44
    grep -v "^$acct " "$store" > "$store.new"; mv "$store.new" "$store"; exit 0 ;;
esac
exit 2
"#;

const SECRET_TOOL: &str = r#"cmd=$1; shift
svc=''; acct=''
while [ $# -gt 0 ]; do
  case "$1" in service) svc=$2; shift ;; account) acct=$2; shift ;; esac
  shift
done
store="$rec/secrets"
case "$mode" in
  nobus) echo 'secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY' >&2; exit 1 ;;
  locked) echo 'secret-tool: Cannot get secret of a locked object' >&2; exit 1 ;;
  empty) exit 0 ;;
  hang) sleep 20; exit 0 ;;
esac
[ "$svc" = artidir-keys ] || { echo "secret-tool: not artidir-keys's service" >&2; exit 2; }
case "$cmd" in
  store)
    cat > "$rec/secret-tool.stdin.$n"
    given=$(cat "$rec/secret-tool.stdin.$n")
    case "$mode" in cut128) given=$(printf '%s' "$given" | cut -c1-128) ;; esac
    grep -v "^$acct " "$store" > "$store.new" 2>/dev/null
    printf '%s %s\n' "$acct" "$given" >> "$store.new"
    mv "$store.new" "$store"; exit 0 ;;
  lookup)
    line=$(grep "^$acct " "$store" 2>/dev/null) || exit 1
    printf '%s' "${line#* }"; exit 0 ;;
  clear)
    grep -v "^$acct " "$store" > "$store.new" 2>/dev/null
    mv "$store.new" "$store"; exit 0 ;;
esac
exit 2
"#;

fn write_mode(path: &Path, text: &str, mode: u32) {
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

impl Lab {
    pub fn new() -> Lab {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "artidir-keys-test-{}-{n}-{}",
            std::process::id(),
            random_hex(4)
        ));
        let make = |p: &Path| std::fs::DirBuilder::new().mode(0o700).create(p).unwrap();
        make(&root);
        let lab = Lab {
            home: root.join("home"),
            rec: root.join("rec"),
            bin: root.join("bin"),
            root,
        };
        make(&lab.home);
        make(&lab.rec);
        make(&lab.bin);
        for (tool, body) in [
            (Tool::Curl, CURL),
            (Tool::Security, SECURITY),
            (Tool::Secret, SECRET_TOOL),
        ] {
            let script = RECORD
                .replace("@REC@", &lab.rec.to_string_lossy())
                .replace("@TOOL@", tool.name())
                + body;
            write_mode(&lab.bin.join(tool.name()), &script, 0o700);
        }
        lab
    }

    /// A context whose programs are the stand-ins, whose folder is in the
    /// lab's home, and whose keychain is the Mac's.
    pub fn ctx(&self) -> Context {
        let env = SystemEnv {
            home: Some(self.home.clone().into_os_string()),
            ..SystemEnv::default()
        };
        let uid = rustix::process::geteuid().as_raw();
        let mut ctx = Context::system(env, uid).unwrap();
        ctx.mac = true;
        ctx.send_within = Duration::from_secs(10);
        ctx.tool_within = Duration::from_secs(10);
        ctx.lab.curl = Some(self.bin.join("curl"));
        ctx.lab.security = Some(self.bin.join("security"));
        ctx.lab.secret_tool = Some(self.bin.join("secret-tool"));
        ctx
    }

    /// A context as on Linux: the Secret Service's tool, where it answers.
    pub fn linux_ctx(&self) -> Context {
        let mut ctx = self.ctx();
        ctx.mac = false;
        ctx
    }

    pub fn mode(&self, tool: Tool, mode: &str) {
        std::fs::write(self.rec.join(format!("{}.mode", tool.name())), mode).unwrap();
    }

    pub fn answer(&self, status: u16, content_type: &str, body: &[u8]) {
        std::fs::write(self.rec.join("answer.status"), status.to_string()).unwrap();
        std::fs::write(self.rec.join("answer.type"), content_type).unwrap();
        std::fs::write(self.rec.join("answer.body"), body).unwrap();
    }

    /// How many times `tool` was started.
    pub fn calls(&self, tool: Tool) -> usize {
        std::fs::read_to_string(self.rec.join(format!("{}.calls", tool.name())))
            .map(|t| t.trim().parse().unwrap())
            .unwrap_or(0)
    }

    /// The arguments of `tool`'s `n`th start, from 1.
    pub fn argv(&self, tool: Tool, n: usize) -> Vec<String> {
        std::fs::read_to_string(self.rec.join(format!("{}.argv.{n}", tool.name())))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The core file limit `tool`'s `n`th start was given, as `ulimit -c`
    /// says it.
    pub fn core(&self, tool: Tool, n: usize) -> String {
        std::fs::read_to_string(self.rec.join(format!("{}.core.{n}", tool.name())))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// The environment of `tool`'s `n`th start, as names and values.
    pub fn env(&self, tool: Tool, n: usize) -> Vec<(String, String)> {
        std::fs::read_to_string(self.rec.join(format!("{}.env.{n}", tool.name())))
            .unwrap()
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
    }

    /// What `tool`'s `n`th start read on its standard input.
    pub fn stdin(&self, tool: Tool, n: usize) -> Vec<u8> {
        std::fs::read(self.rec.join(format!("{}.stdin.{n}", tool.name()))).unwrap()
    }

    /// The account lines a stand-in store keeps.
    pub fn kept(&self, store: &str) -> String {
        std::fs::read_to_string(self.rec.join(store)).unwrap_or_default()
    }

    /// The configuration `curl`'s `n`th start read from its pipe.
    pub fn config(&self, n: usize) -> String {
        std::fs::read_to_string(self.rec.join(format!("curl.config.{n}"))).unwrap()
    }

    /// The body `curl`'s `n`th start read on its standard input.
    pub fn body(&self, n: usize) -> Vec<u8> {
        std::fs::read(self.rec.join(format!("curl.body.{n}"))).unwrap()
    }

    /// The configuration's lines for `option`, their values unquoted.
    pub fn option(&self, n: usize, option: &str) -> Vec<String> {
        let prefix = format!("{option} = \"");
        self.config(n)
            .lines()
            .filter_map(|l| l.strip_prefix(&prefix).and_then(|r| r.strip_suffix('"')))
            .map(str::to_owned)
            .collect()
    }

    pub fn folder(&self) -> PathBuf {
        self.ctx().folder
    }

    /// Binds `name` as `add` would, without asking a store: the binding
    /// alone.
    pub fn bind(&self, name: &str, host: &str, form: &str, allow: &[&str], store: Store) {
        let ctx = self.ctx();
        let folder = Folder::make(&ctx.folder, ctx.uid).unwrap();
        let mut raw = bindings::read(Some(&folder)).unwrap().raw;
        raw.push(
            Binding {
                name: name.into(),
                host: host.into(),
                form: HeaderForm::parse(form).unwrap(),
                allow: allow.iter().map(|a| (*a).to_owned()).collect(),
                store,
            }
            .json(),
        );
        bindings::write(&folder, raw).unwrap();
    }

    /// Puts `key` in the stand-in keychain and the stand-in Secret Service,
    /// under `account`.
    pub fn keep(&self, account: &str, key: &str) {
        for store in ["keychain", "secrets"] {
            let path = self.rec.join(store);
            let mut text = std::fs::read_to_string(&path).unwrap_or_default();
            text.push_str(&format!("{account} {key}\n"));
            std::fs::write(&path, text).unwrap();
        }
    }

    /// `name` bound to `HOST` in the Keychain, with `KEY` kept for it.
    pub fn bound(&self, name: &str) {
        self.bind(name, HOST, "Authorization: Bearer {}", &[], Store::Keychain);
        self.keep(&format!("{name}@{HOST}"), KEY);
    }

    /// Every file under the lab, with its bytes, sorted by path.
    pub fn files(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let meta = std::fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    walk(&path, out);
                } else if meta.is_file() {
                    out.push((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out.sort();
        out
    }

    /// That `KEY` is nowhere it must not be: not in what the command wrote,
    /// not in any stand-in's arguments or environment, and in no file of
    /// the lab but the stores that keep it, the configurations `curl` read,
    /// and the files in `also`.
    pub fn assert_no_key(&self, ran: &Ran, also: &[&Path]) {
        let key = KEY.as_bytes();
        let holds = |bytes: &[u8]| bytes.windows(key.len()).any(|w| w == key);
        assert!(
            !holds(&ran.out),
            "the key is in standard output: {}",
            ran.out()
        );
        assert!(
            !holds(ran.err.as_bytes()),
            "the key is in the error output: {}",
            ran.err
        );
        for (path, bytes) in self.files() {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let kept = path == self.rec.join("keychain")
                || path == self.rec.join("secrets")
                || name.starts_with("curl.config.")
                || name.starts_with("security.stdin.")
                || name.starts_with("secret-tool.stdin.")
                || also.contains(&path.as_path());
            if !kept {
                assert!(!holds(&bytes), "the key is in {}", path.display());
            }
        }
    }

    /// That `curl`'s `n`th configuration holds the key once, in the bound
    /// header alone.
    pub fn assert_key_in_header_only(&self, n: usize, header: &str) {
        let config = self.config(n);
        assert_eq!(config.matches(KEY).count(), 1, "{config}");
        let line = config.lines().find(|l| l.contains(KEY)).unwrap();
        assert_eq!(line, format!("header = \"{header}\""));
    }

    /// The process groups the stand-ins lead that still exist.
    pub fn groups_left(&self) -> Vec<i32> {
        let pids = std::fs::read_to_string(self.rec.join("pids")).unwrap_or_default();
        pids.lines()
            .filter_map(|p| p.trim().parse::<i32>().ok())
            .filter(|pid| {
                rustix::process::Pid::from_raw(*pid)
                    .is_some_and(|pid| rustix::process::test_kill_process_group(pid).is_ok())
            })
            .collect()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        // A group a stand-in leads is ended only when `ps` shows it is one
        // of this lab's: its leader runs a script in this lab's `bin`.
        let mine = self.bin.to_string_lossy().into_owned();
        for pid in self.groups_left() {
            let Ok(shown) = std::process::Command::new("/bin/ps")
                .args([
                    "-ww",
                    "-o",
                    "pgid=",
                    "-o",
                    "command=",
                    "-p",
                    &pid.to_string(),
                ])
                .output()
            else {
                continue;
            };
            let text = String::from_utf8_lossy(&shown.stdout);
            let mut words = text.split_whitespace();
            let group = words.next().unwrap_or_default();
            let command: Vec<&str> = words.collect();
            if group == pid.to_string()
                && command.iter().any(|w| w.starts_with(&mine))
                && let Some(pid) = rustix::process::Pid::from_raw(pid)
            {
                let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Runs `args` in `ctx`, with nothing on standard input.
pub fn run(ctx: &Context, args: &[&str]) -> Ran {
    run_with(ctx, args, std::io::empty())
}

/// Runs `args` in `ctx`, with `input` on standard input.
pub fn run_with(ctx: &Context, args: &[&str], input: impl Read + Send + 'static) -> Ran {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = commands::run(
        ctx,
        &args,
        NOW,
        Io {
            out: &mut out,
            err: &mut err,
            input: Box::new(input),
        },
    );
    Ran {
        code,
        out,
        err: String::from_utf8(err).unwrap(),
    }
}

/// The log's lines, as `log --json` gives them.
pub fn uses(ctx: &Context) -> Vec<Value> {
    let ran = run(ctx, &["log", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    ran.json()["uses"].as_array().unwrap().clone()
}

/// What came of each send, as the log records it: its lines but `begun`.
pub fn ends(ctx: &Context) -> Vec<Value> {
    uses(ctx)
        .into_iter()
        .filter(|u| u["outcome"] != "begun")
        .collect()
}

/// The mode bits of `path`.
pub fn mode_of(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}
