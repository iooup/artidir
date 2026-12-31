//! `artidir mcp` end to end (`spec/cli.md` §1, `spec/mcp.md`): over stdio
//! with the grants its flags give or the Agents settings show, and over
//! loopback HTTP behind its token file.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{Scratch, text};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Stdio};

#[test]
fn mcp_serves_a_visible_app_over_stdio_with_the_grants_its_flags_give() {
    let s = Scratch::workspace();
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args([
            "mcp",
            "--stdio",
            "--app",
            "main:apps/w",
            "--allow-write",
            "main:apps/w",
        ])
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let last = std::cell::RefCell::new(String::new());
    let mut send = |message: &str, reply: bool| -> Value {
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
        if !reply {
            return Value::Null;
        }
        let line = lines.next().unwrap().unwrap();
        let value = serde_json::from_str(&line).unwrap();
        *last.borrow_mut() = line;
        value
    };
    let initialized = send(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}})
        .to_string(),
        true,
    );
    assert_eq!(initialized["result"]["serverInfo"]["name"], "artidir");
    send(
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        false,
    );
    let tools = send(
        &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}).to_string(),
        true,
    );
    let tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "app_main_w")
        .unwrap()
        .clone();
    assert_eq!(tool["description"], "Open the artidir app \"w\".");
    let uri = tool["_meta"]["ui"]["resourceUri"].clone();
    assert_eq!(uri, "ui://artidir/main/apps/w/app.html");
    let view = send(
        &json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": uri}})
            .to_string(),
        true,
    );
    let html = view["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(html.starts_with("<!doctype html><script>(function("));
    let secret = send(
        &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "arti_read", "arguments": {"ref": "main:notes.md"}}})
        .to_string(),
        true,
    );
    assert_eq!(
        secret["result"]["structuredContent"]["reason"], "forbidden",
        "only what the flags grant"
    );
    let read = send(
        &json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "arti_read", "arguments": {"app": "main:apps/w", "file": "data/board.json"}}})
        .to_string(),
        true,
    );
    let base = read["result"]["structuredContent"]["revision"].clone();
    // Written as text so that key order and number literals reach the
    // server as a client sent them.
    let save = format!(
        r#"{{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{{"name":"arti_save","arguments":{{"app":"main:apps/w","file":"data/board.json","baseRevision":{base},"data":{{"z":1.50,"n":12345678901234567890,"s":"\u00e9"}}}}}}}}"#
    );
    let saved = send(&save, true);
    assert_eq!(saved["result"]["isError"], false, "{saved}");
    assert_eq!(
        std::fs::read_to_string(s.0.join("ws/apps/w/data/board.json")).unwrap(),
        "{\n  \"z\": 1.50,\n  \"n\": 12345678901234567890,\n  \"s\": \"\\u00e9\"\n}\n",
        "the exact text, re-indented"
    );
    send(
        &json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {
            "name": "arti_read", "arguments": {"app": "main:apps/w", "file": "data/board.json"}}})
        .to_string(),
        true,
    );
    let line = last.borrow().clone();
    let content = line.find(r#""z": 1.50"#).expect(&line);
    assert!(
        content < line.find(r#""n": 12345678901234567890"#).unwrap(),
        "key order and literals survive the way out: {line}"
    );
    // A refusal crosses the host as the core wrote it too: a stale save's
    // conflict carries the current value as the file's exact text (C-013).
    let stale = format!(
        r#"{{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{{"name":"arti_save","arguments":{{"app":"main:apps/w","file":"data/board.json","baseRevision":{base},"data":{{"n":1}}}}}}}}"#
    );
    let refused = send(&stale, true);
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert_eq!(refused["result"]["structuredContent"]["reason"], "conflict");
    assert_eq!(
        refused["result"]["content"][0]["text"],
        "main:apps/w data/board.json: conflict. The file changed after that revision. Apply the change to the file as it is now (current, or arti_read), then try again with baseRevision set to current.revision."
    );
    let line = last.borrow().clone();
    let current = &line[line.find(r#""current":{"#).expect(&line)..];
    let z = current.find(r#""z": 1.50"#).expect(&line);
    let n = current.find(r#""n": 12345678901234567890"#).expect(&line);
    assert!(
        z < n && current.contains(r#""s": "\u00e9""#),
        "the conflict's value keeps its key order, literals, and escapes: {line}"
    );
    drop(stdin);
    let status = child.wait().unwrap();
    assert!(status.success(), "{status}");
    let mut stderr = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take().unwrap(), &mut stderr).unwrap();
    assert!(
        !stderr.contains(&s.0.display().to_string()),
        "no native path"
    );
}

#[test]
fn mcp_needs_stdio_and_refs_of_known_sources() {
    let s = Scratch::workspace();
    assert_eq!(s.artidir(&["mcp"], "").status.code(), Some(2));
    let bad = s.artidir(&["mcp", "--stdio", "--app", "nowhere:apps/w"], "");
    assert_eq!(bad.status.code(), Some(2), "{}", text(&bad.stderr));
    let none = s.artidir(&["mcp", "--stdio"], "");
    assert_eq!(
        none.status.code(),
        Some(0),
        "without flags, the Agents settings: {}",
        text(&none.stderr)
    );
}

/// `--as <name>` serves as one agent from its set in the Agents settings:
/// the name is one an agent can be started as, and no grant flag goes with
/// it (`spec/cli.md` §1, `spec/mcp.md` §2).
#[test]
fn mcp_as_takes_a_name_and_no_grant_flag() {
    let s = Scratch::workspace();
    for name in ["Scout", "../scout", "", "scout.json"] {
        let bad = s.artidir(&["mcp", "--stdio", "--as", name], "");
        assert_eq!(
            bad.status.code(),
            Some(2),
            "{name:?}: {}",
            text(&bad.stderr)
        );
    }
    for flag in [
        &["--read-all"][..],
        &["--app", "main:apps/w"],
        &["--allow-write"],
        &["--model-writes"],
        &["--allow-create-apps"],
    ] {
        let args = [&["mcp", "--stdio", "--as", "scout"][..], flag].concat();
        let both = s.artidir(&args, "");
        assert_eq!(
            both.status.code(),
            Some(2),
            "{flag:?}: {}",
            text(&both.stderr)
        );
    }
    let unknown = s.artidir(&["mcp", "--stdio", "--as", "scout"], "");
    assert_eq!(
        unknown.status.code(),
        Some(0),
        "a name the settings do not hold serves with nothing: {}",
        text(&unknown.stderr)
    );
}

/// `artidir mcp --http` at a free loopback port, started by this test: the
/// child, its port, and every line it wrote on standard error, which a
/// thread keeps reading.
struct HttpHost {
    child: std::process::Child,
    port: u16,
    stderr: std::sync::mpsc::Receiver<String>,
    /// The lines read before it served.
    seen: Vec<String>,
}

impl HttpHost {
    fn start(s: &Scratch, token_file: &Path) -> HttpHost {
        let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(["mcp", "--http", "127.0.0.1:0", "--token-file"])
            .arg(token_file)
            .args(["--app", "main:apps/w"])
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (send, stderr) = std::sync::mpsc::channel();
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                if send.send(line).is_err() {
                    return;
                }
            }
        });
        let mut seen = Vec::new();
        let port = loop {
            let line = stderr
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap_or_else(|_| panic!("never served: {seen:?}"));
            let url = line
                .strip_prefix("artidir mcp: serving http://127.0.0.1:")
                .map(str::to_owned);
            seen.push(line);
            if let Some(url) = url {
                break url.strip_suffix("/mcp").unwrap().parse().unwrap();
            }
        };
        HttpHost {
            child,
            port,
            stderr,
            seen,
        }
    }

    /// One `tools/list`, with or without the token: the status and the
    /// whole response.
    fn list(&self, token: Option<&str>) -> (u16, String) {
        use std::io::Read;
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let authorization = token
            .map(|t| format!("Authorization: Bearer {t}\r\n"))
            .unwrap_or_default();
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{authorization}Content-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: 2025-11-25\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            self.port,
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let status = response.split(' ').nth(1).unwrap().parse().unwrap();
        (status, response)
    }

    /// Ends the child this test started, and returns what it wrote on
    /// standard error.
    fn stop(mut self) -> String {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.seen.extend(self.stderr.try_iter());
        self.seen.join("\n")
    }
}

/// `artidir mcp --http` with `token_file`, which must refuse at once: its
/// exit code and standard error, or a panic when it served instead (the
/// child, which this test started, is then ended).
fn refuses(s: &Scratch, token_file: &Path) -> (Option<i32>, String) {
    use std::io::Read;
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["mcp", "--http", "127.0.0.1:0", "--token-file"])
        .arg(token_file)
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            let mut stderr = String::new();
            child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut stderr)
                .unwrap();
            panic!("served with {}: {stderr}", token_file.display());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let status = child.wait().unwrap();
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    (status.code(), stderr)
}

/// A valid token file, readable by its owner alone.
fn token_file(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, "0123456789abcdef0123456789abcdef-test\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn mcp_http_makes_the_token_file_s_missing_folders_for_its_owner_alone() {
    // The documented first run names ~/.config/artidir/mcp.token, whose
    // folders are often absent on a Mac.
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::workspace();
    let made = s.0.join("home/.config/artidir/mcp.token");
    let host = HttpHost::start(&s, &made);
    host.stop();
    let mode = |rel: &str| {
        std::fs::metadata(s.0.join(rel))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777
    };
    for folder in ["home", "home/.config", "home/.config/artidir"] {
        assert_eq!(mode(folder), 0o700, "{folder}");
    }
    assert_eq!(mode("home/.config/artidir/mcp.token"), 0o600);
    let host = HttpHost::start(&s, &made);
    host.stop();
}

#[test]
fn mcp_http_refuses_a_token_file_reached_through_a_link_or_owned_by_another() {
    // `spec/mcp.md` §1: one open that follows no link, then a regular
    // file of this user's.
    let s = Scratch::workspace();
    let real = s.0.join("real.token");
    token_file(&real);
    let link = s.0.join("link.token");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (code, stderr) = refuses(&s, &link);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("symbolic link"), "{stderr}");
    // A file of another user's, which this one may read, is still not this
    // user's: root's, or, when the test runs as root (as a container's
    // first user does), one made here and given to nobody.
    let others = if std::fs::metadata(&real).unwrap().uid() == 0 {
        let given = s.0.join("given.token");
        token_file(&given);
        std::os::unix::fs::chown(&given, Some(65_534), None).unwrap();
        given
    } else {
        Path::new("/etc/hosts").to_path_buf()
    };
    let (code, stderr) = refuses(&s, &others);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("belongs to another user"), "{stderr}");
    // A pipe is refused at once rather than waited on.
    let pipe = s.0.join("pipe.token");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let (code, stderr) = refuses(&s, &pipe);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("not a regular file"), "{stderr}");
}

#[cfg(target_os = "macos")]
#[test]
fn mcp_http_refuses_and_never_makes_a_token_file_with_an_access_control_list() {
    // Mode 0600 says nothing of an ACL.
    let s = Scratch::workspace();
    let opened = s.0.join("acl.token");
    token_file(&opened);
    let acl = |args: &[&str], path: &Path| {
        let done = Command::new("chmod").args(args).arg(path).status().unwrap();
        assert!(done.success(), "chmod {args:?}");
    };
    acl(&["+a", "everyone allow read,write"], &opened);
    let (code, stderr) = refuses(&s, &opened);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(stderr.contains("access control list"), "{stderr}");

    // A folder whose ACL new files inherit: the token artidir makes there
    // carries none, and the next run takes it.
    let shared = s.0.join("shared");
    std::fs::create_dir(&shared).unwrap();
    acl(&["+a", "everyone allow read,write,file_inherit"], &shared);
    let made = shared.join("mcp.token");
    let host = HttpHost::start(&s, &made);
    let listing = Command::new("ls").arg("-le").arg(&made).output().unwrap();
    let listing = text(&listing.stdout);
    assert_eq!(listing.lines().count(), 1, "no ACL entry: {listing}");
    // `ls` marks an ACL with `+` after the mode (`@` marks attributes).
    assert!(
        listing.starts_with("-rw-------") && !listing.starts_with("-rw-------+"),
        "{listing}"
    );
    host.stop();
    let host = HttpHost::start(&s, &made);
    host.stop();
}

#[test]
fn mcp_http_serves_loopback_only_to_the_token_its_file_holds() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::workspace();
    let file = s.0.join("mcp.token");
    let named = file.to_str().unwrap();
    for args in [
        &["mcp", "--http", "0.0.0.0:0", "--token-file", named][..],
        &["mcp", "--http", "192.168.1.2:7788", "--token-file", named],
        &["mcp", "--http", "localhost:7788", "--token-file", named],
        &["mcp", "--http", "127.0.0.1:0"],
        &[
            "mcp",
            "--stdio",
            "--http",
            "127.0.0.1:0",
            "--token-file",
            named,
        ],
        &["mcp", "--stdio", "--token-file", named],
    ] {
        let refused = s.artidir(args, "");
        assert_eq!(
            refused.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&refused.stderr)
        );
        assert!(!file.exists(), "{args:?} made a token file");
    }
    let loose = s.0.join("loose.token");
    std::fs::write(&loose, "0123456789abcdef0123456789abcdef\n").unwrap();
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644)).unwrap();
    let refused = s.artidir(
        &[
            "mcp",
            "--http",
            "127.0.0.1:0",
            "--token-file",
            loose.to_str().unwrap(),
        ],
        "",
    );
    assert_eq!(refused.status.code(), Some(2));
    assert!(
        text(&refused.stderr).contains("chmod 600"),
        "{}",
        text(&refused.stderr)
    );
    let short = s.0.join("short.token");
    std::fs::write(&short, "too short\n").unwrap();
    std::fs::set_permissions(&short, std::fs::Permissions::from_mode(0o600)).unwrap();
    let refused = s.artidir(
        &[
            "mcp",
            "--http",
            "127.0.0.1:0",
            "--token-file",
            short.to_str().unwrap(),
        ],
        "",
    );
    assert_eq!(refused.status.code(), Some(2));
    assert!(
        !text(&refused.stderr).contains("too short"),
        "the file's text is never printed"
    );

    // An absent file is made, yours alone, and the server takes that token.
    let host = HttpHost::start(&s, &file);
    let made = std::fs::read_to_string(&file).unwrap();
    let token = made.trim_end().to_owned();
    assert_eq!(made, format!("{token}\n"));
    assert!(
        token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "{token}"
    );
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let (status, listed) = host.list(Some(&token));
    assert_eq!(status, 200, "{listed}");
    assert!(listed.contains("app_main_w"), "{listed}");
    let (status, refused) = host.list(None);
    assert_eq!(status, 401, "{refused}");
    assert!(
        refused
            .to_ascii_lowercase()
            .contains("www-authenticate: bearer")
    );
    let stderr = host.stop();
    assert!(stderr.contains("made a new token in"), "{stderr}");
    assert!(!stderr.contains(&token), "no token in the log");

    // The file is read again, not made again.
    let host = HttpHost::start(&s, &file);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), made);
    assert_eq!(host.list(Some(&token)).0, 200);
    let stderr = host.stop();
    assert!(!stderr.contains("made a new token"), "{stderr}");
}

#[test]
fn mcp_without_flags_reads_what_the_agents_settings_show_and_follows_their_changes() {
    let s = Scratch::workspace();
    std::fs::create_dir_all(s.0.join("state")).unwrap();
    let settings = s.0.join("state/agents.json");
    std::fs::write(
        &settings,
        r#"{ "version": 1, "folders": [{ "ref": "main:notes.md" }] }"#,
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_artidir"))
        .args(["mcp", "--stdio"])
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut send = |message: Value| -> Value {
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
        if message.get("id").is_none() {
            return Value::Null;
        }
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
    };
    send(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}}}),
    );
    send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let read = |id: u32| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
            "name": "arti_read", "arguments": {"ref": "main:notes.md"}}})
    };
    let shown = send(read(2));
    assert_eq!(
        shown["result"]["structuredContent"]["content"], "a note\n",
        "{shown}"
    );
    std::fs::write(&settings, r#"{ "version": 1 }"#).unwrap();
    let hidden = send(read(3));
    assert_eq!(
        hidden["result"]["structuredContent"]["reason"], "forbidden",
        "the next call after the change"
    );
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
