//! The program as released: an integration test links the library built
//! without `cfg(test)`, and runs the binary cargo built, so neither has the
//! seams the unit tests use. It shows that nothing from the environment or
//! a caller names a program to start or moves the program's folder but
//! `HOME`. Its commands stop before a keychain's tool, and the one `send`
//! that starts `curl` takes a key from a keys file of its own to a name
//! under `localhost`, so it reaches no keychain and no network.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use artidir_keys::context::{Context, SystemEnv};
use artidir_keys::program::{CURL, Program, SECRET_TOOL, SECURITY};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A scratch folder, removed however the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "artidir-keys-released-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_released_library_starts_only_the_system_s_programs() {
    let env = SystemEnv {
        home: Some("/h".into()),
        xdg_config_home: Some("/elsewhere".into()),
        by: Some("agent:x".into()),
        run: Some("r1".into()),
        bus: Some("unix:path=/run/user/1/bus".into()),
        runtime: Some("/run/user/1".into()),
        stdin_terminal: false,
    };
    let ctx = Context::system(env, 501).unwrap();
    assert_eq!(ctx.path(Program::Curl), Path::new(CURL));
    assert_eq!(ctx.path(Program::Security), Path::new(SECURITY));
    assert_eq!(ctx.path(Program::SecretTool), Path::new(SECRET_TOOL));
    assert_eq!(
        (CURL, SECURITY, SECRET_TOOL),
        ("/usr/bin/curl", "/usr/bin/security", "/usr/bin/secret-tool")
    );
    let folder = if cfg!(target_os = "macos") {
        PathBuf::from("/h/Library/Application Support/artidir-keys")
    } else {
        PathBuf::from("/elsewhere/artidir-keys")
    };
    assert_eq!(ctx.folder(), folder);
    assert_eq!(ctx.send_within().as_secs(), 30);
}

/// Stand-ins that leave a mark when anything starts them, on a `PATH` of
/// the caller's.
fn decoys(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["curl", "security", "secret-tool", "sh"] {
        let path = bin.join(name);
        std::fs::write(
            &path,
            format!("#!/bin/sh\ntouch '{}/ran-{name}'\n", dir.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

fn keys(home: &Path, bin: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_artidir-keys"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("PATH", bin)
        .env("CURL_HOME", home)
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("ARTIDIR_KEYS_CURL", bin.join("curl"))
        .env("ARTIDIR_KEYS_HOME", home.join("redirected"))
        .env("ARTIDIR_KEYS_FOLDER", home.join("redirected"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn the_released_binary_takes_no_program_and_no_folder_from_its_caller() {
    let scratch = Scratch::new("decoys");
    let home = scratch.0.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let bin = decoys(&scratch.0);

    let out = keys(&home, &bin, &["version"]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("artidir-keys {}\n", env!("CARGO_PKG_VERSION"))
    );

    let out = keys(&home, &bin, &["list", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        r#"{"keys":[],"unusable":[]}"#
    );

    // `add` with no terminal stops before any store.
    let out = keys(&home, &bin, &["add", "mail", "--host", "api.example.com"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("asks for the key at the terminal"));

    // `send` of a name not bound stops before any store or curl.
    let out = keys(&home, &bin, &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"no_key\""));

    for name in ["curl", "security", "secret-tool", "sh"] {
        assert!(
            !scratch.0.join(format!("ran-{name}")).exists(),
            "the caller's {name} was started"
        );
    }
    assert!(
        !home.join("redirected").exists(),
        "the folder was moved by a variable"
    );
}

#[test]
fn the_released_binary_needs_a_home_that_names_a_folder() {
    let out = Command::new(env!("CARGO_BIN_EXE_artidir-keys"))
        .args(["list"])
        .env_clear()
        .env("HOME", "relative/home")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("HOME names no folder"));
    let out = Command::new(env!("CARGO_BIN_EXE_artidir-keys"))
        .args(["version"])
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "version needs no HOME");
}

/// Whether this `curl` resolves a name under `localhost` to the loopback
/// itself, with no lookup, as it does from 7.85.0 on.
fn curl_resolves_localhost_itself() -> bool {
    let Ok(out) = Command::new(CURL).arg("--version").output() else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let Some(version) = text.split_whitespace().nth(1) else {
        return false;
    };
    let parts: Vec<u32> = version
        .split('.')
        .take(2)
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    matches!(parts.as_slice(), [major, minor] if (*major, *minor) >= (7, 85))
}

#[test]
fn the_released_binary_sends_through_the_system_s_curl_and_no_other() {
    if !Path::new(CURL).exists() || !curl_resolves_localhost_itself() {
        println!(
            "skip: no {CURL} that resolves a name under localhost itself; the released send was not run"
        );
        return;
    }
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let scratch = Scratch::new("curl");
    let home = scratch.0.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let bin = decoys(&scratch.0);
    let folder = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/artidir-keys")
    } else {
        home.join(".config/artidir-keys")
    };
    std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .unwrap();
    // Bound, in the keys' file, to a name curl takes to the loopback. What
    // answers on 443 there, if anything does, is not the test's: its
    // verdict holds for nothing, a server that is not TLS, or one that is.
    let host = "artidir-keys-test.localhost";
    let bindings = format!(
        "{{\"version\": 1, \"keys\": [{{\"name\": \"probe\", \"host\": \"{host}\", \"header\": \"Authorization: Bearer {{}}\", \"allow\": [], \"store\": \"file\"}}]}}\n"
    );
    for (name, text) in [
        ("bindings.json", bindings),
        ("keys", format!("probe@{host} sk-released-probe\n")),
    ] {
        let path = folder.join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }

    let out = keys(&home, &bin, &["send", "probe", "GET", "/x", "--json"]);
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    verdict(&said, &err, out.status.code(), &folder);
    for name in ["curl", "security", "secret-tool", "sh"] {
        assert!(
            !scratch.0.join(format!("ran-{name}")).exists(),
            "the caller's {name} was started"
        );
    }
}

/// The system's `curl` was started for the use and ended it with one of
/// its own outcomes, whatever answered: an answer (0 or 4), or a failure
/// of `curl`'s (3) that is not one to start it. The use is logged as
/// begun, and its end shares its `use`. The key is nowhere.
fn verdict(said: &str, err: &str, code: Option<i32>, folder: &Path) {
    let shown = format!("exit {code:?}: {said} / {err}");
    let answer: serde_json::Value = serde_json::from_str(said.trim()).expect(&shown);
    match code {
        Some(0 | 4) => assert!(answer["status"].is_u64(), "{shown}"),
        Some(3) => {
            let why = answer["error"]["code"].as_str().unwrap_or("");
            assert!(
                ["unreachable", "tls_failed", "timed_out", "curl_failed"].contains(&why),
                "{shown}"
            );
        }
        _ => panic!("{shown}"),
    }
    let log = std::fs::read_to_string(folder.join("log")).unwrap();
    let uses: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(uses.len(), 2, "{log}");
    assert_eq!(uses[0]["outcome"], "begun", "{log}");
    assert_eq!(uses[1]["use"], uses[0]["use"], "{log}");
    assert_ne!(uses[1]["outcome"], "refused", "{log}");
    for text in [said, err, log.as_str()] {
        assert!(!text.contains("sk-released-probe"), "{text}");
    }
}

#[test]
fn the_send_s_verdict_holds_whatever_answers_on_the_loopback() {
    let scratch = Scratch::new("verdict");
    let log = |end: &str| {
        let text = format!("{{\"use\":\"a\",\"outcome\":\"begun\"}}\n{end}\n");
        std::fs::write(scratch.0.join("log"), text).unwrap();
    };
    // Nothing listening, a server that is not TLS, and one that answers.
    for (said, code, end) in [
        (
            r#"{"error":{"code":"unreachable","message":"the bound host could not be reached"}}"#,
            3,
            r#"{"use":"a","outcome":"failed","why":"unreachable"}"#,
        ),
        (
            r#"{"error":{"code":"tls_failed","message":"the bound host's TLS connection or certificate was refused"}}"#,
            3,
            r#"{"use":"a","outcome":"failed","why":"tls_failed"}"#,
        ),
        (
            r#"{"status":400,"type":null,"body":""}"#,
            4,
            r#"{"use":"a","outcome":"answered","status":400}"#,
        ),
    ] {
        log(end);
        verdict(said, "", Some(code), &scratch.0);
    }
    // A refusal before curl, and a curl that never started, are not it.
    for (said, code, end) in [
        (
            r#"{"error":{"code":"no_key","message":"no key is named probe"}}"#,
            1,
            r#"{"use":"a","outcome":"refused","why":"no_key"}"#,
        ),
        (
            r#"{"error":{"code":"curl_not_started","message":"curl could not be started from /usr/bin/curl: x; nothing was sent"}}"#,
            3,
            r#"{"use":"a","outcome":"failed","why":"curl_not_started"}"#,
        ),
    ] {
        log(end);
        let held = std::panic::catch_unwind(|| verdict(said, "", Some(code), &scratch.0));
        assert!(held.is_err(), "{said}");
    }
}
