//! `artidir device` (decision 54, `spec/cli.md` §1): the devices' record
//! managed at the terminal, through a core helper the command starts, with
//! scratch machine state and a scratch workspace; and, with `artidir serve`
//! on a loopback port the test picks, what a device it adds may do.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod common;

use common::{Heard, Scratch, Served, finished, socket, text};

/// How long a test waits for what must come.
const PATIENCE: Duration = Duration::from_secs(20);

/// A workspace with one app and a note, machine state with no record yet,
/// and a home of its own.
fn scratch() -> Scratch {
    let s = Scratch::empty("device");
    s.file("ws/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file("ws/apps/w/data/state.json", "{ \"n\": 0 }\n");
    s.file("ws/notes/hello.md", "hello\n");
    std::fs::create_dir_all(s.0.join("state")).unwrap();
    std::fs::create_dir_all(s.0.join("home")).unwrap();
    s
}

/// `artidir` with `args` over the scratch's machine state and workspace.
fn artidir(s: &Scratch, args: &[&str]) -> Output {
    finished(
        Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(args)
            .current_dir(&s.0)
            .env("HOME", s.0.join("home"))
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws")),
    )
}

/// `artidir device` with `args` and `--json`: its exit code and report.
fn device(s: &Scratch, args: &[&str]) -> (Option<i32>, Value, String) {
    let mut all = vec!["device"];
    all.extend_from_slice(args);
    all.push("--json");
    let out = artidir(s, &all);
    let report = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code(), report, text(&out.stderr))
}

/// The record on disk.
fn record(s: &Scratch) -> String {
    std::fs::read_to_string(s.0.join("state/devices.json")).unwrap_or_default()
}

fn digest(secret: &str) -> String {
    artidir_core::rpc::secret_digest(secret)
}

/// The key the link `given` was printed with names: its last value.
fn key_of(given: &Value) -> String {
    let link = given["link"].as_str().unwrap();
    let key = link.rsplit_once("&key=").expect("a key, last").1;
    assert_eq!(key.len(), 64, "{link}");
    key.to_owned()
}

/// A free loopback port: one the system picks, given back at once.
fn free_port() -> u16 {
    socket(|| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn each_subcommand_does_what_its_devices_call_does() {
    let s = scratch();
    let (code, listed, _) = device(&s, &["list"]);
    assert_eq!(code, Some(0));
    assert_eq!(
        listed["devices"],
        json!({"version": 1, "on": false, "devices": []})
    );
    assert_eq!(listed["revision"], Value::Null);

    // No port anywhere: a usage error, and nothing written.
    let (code, _, said) = device(&s, &["on"]);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("--port"), "{said}");
    assert_eq!(record(&s), "");

    let port = free_port();
    let (code, on, _) = device(
        &s,
        &["on", "--port", &port.to_string(), "--reach", "box.example"],
    );
    assert_eq!(code, Some(0));
    assert_eq!(on["devices"]["on"], true);
    assert_eq!(on["devices"]["port"], port);
    assert_eq!(on["devices"]["reach"], json!({"host": "box.example"}));

    let (code, added, said) = device(&s, &["add", "Kitchen phone", "--app", "main:apps/w"]);
    assert_eq!(code, Some(0), "{said}");
    let id = added["id"].as_str().unwrap().to_owned();
    let secret = added["secret"].as_str().unwrap().to_owned();
    let key = key_of(&added);
    assert_eq!(added["name"], "Kitchen phone");
    assert_eq!(
        added["link"],
        format!(
            "artidir://pair?name=Kitchen%20phone&host=box.example&port={port}&secret={secret}&key={key}"
        )
    );
    let file = record(&s);
    assert!(!file.contains(&secret), "the record keeps no secret");
    assert!(file.contains(&digest(&secret)), "only its digest");

    let (_, listed, _) = device(&s, &["list"]);
    let shown = &listed["devices"]["devices"][0];
    assert_eq!(shown["id"], id.as_str());
    assert_eq!(shown["apps"], json!(["main:apps/w"]));
    assert!(shown.get("secret").is_none(), "{listed}");

    // By name, renamed, given documents, its apps taken away.
    let (code, set, _) = device(
        &s,
        &["set", "Kitchen phone", "--name", "Phone", "--documents"],
    );
    assert_eq!(code, Some(0));
    assert_eq!(set["devices"]["devices"][0]["name"], "Phone");
    assert_eq!(set["devices"]["devices"][0]["documents"], true);
    assert_eq!(set["devices"]["devices"][0]["apps"], json!(["main:apps/w"]));
    // Everything, kept beside what it was given by name, then not.
    let (code, set, _) = device(&s, &["set", &id, "--everything"]);
    assert_eq!(code, Some(0));
    assert_eq!(set["devices"]["devices"][0]["everything"], true, "{set}");
    assert_eq!(set["devices"]["devices"][0]["documents"], true, "{set}");
    let listed = text(&artidir(&s, &["device", "list"]).stdout);
    assert!(listed.contains("everything a device may hold"), "{listed}");
    let (_, set, _) = device(&s, &["set", &id, "--no-everything"]);
    assert!(
        set["devices"]["devices"][0].get("everything").is_none(),
        "{set}"
    );
    let (_, set, _) = device(&s, &["set", &id, "--no-apps", "--no-documents"]);
    assert!(set["devices"]["devices"][0].get("apps").is_none(), "{set}");
    assert!(
        set["devices"]["devices"][0].get("documents").is_none(),
        "{set}"
    );

    // A new secret, the old one's digest gone; the link carries the
    // carrier's port when the record names one.
    device(
        &s,
        &["on", "--reach", "fd7a:115c:a1e0::1", "--reach-port", "443"],
    );
    let (code, renewed, _) = device(&s, &["renew", "Phone"]);
    assert_eq!(code, Some(0));
    let again = renewed["secret"].as_str().unwrap();
    assert_ne!(again, secret);
    assert_eq!(renewed["id"], id.as_str());
    assert_eq!(
        renewed["link"],
        format!(
            "artidir://pair?name=Phone&host=fd7a%3A115c%3Aa1e0%3A%3A1&port=443&secret={again}&key={key}"
        ),
        "the key stays, so the devices paired before still know this machine"
    );
    let file = record(&s);
    assert!(!file.contains(&digest(&secret)) && file.contains(&digest(again)));

    // Off keeps the device; no reach, and the link is gone.
    let (_, off, _) = device(&s, &["off"]);
    assert_eq!(off["devices"]["on"], false);
    assert_eq!(off["devices"]["port"], port);
    assert_eq!(off["devices"]["devices"].as_array().unwrap().len(), 1);
    device(&s, &["on", "--no-reach"]);
    let (_, renewed, _) = device(&s, &["renew", &id]);
    assert!(renewed.get("link").is_none(), "{renewed}");
    let plain = artidir(&s, &["device", "renew", &id]);
    assert!(
        text(&plain.stdout).contains("No link"),
        "{}",
        text(&plain.stdout)
    );

    let (code, removed, _) = device(&s, &["remove", "Phone"]);
    assert_eq!(code, Some(0));
    assert_eq!(removed["devices"]["devices"], json!([]));
}

/// The secret is printed by `add` and `renew` alone, on standard output;
/// nothing else the command prints, nor any line on standard error, names
/// it.
#[test]
fn the_secret_is_printed_once_and_nowhere_else() {
    let s = scratch();
    let port = free_port().to_string();
    artidir(&s, &["device", "on", "--port", &port, "--reach", "box"]);
    let added = artidir(&s, &["device", "add", "Tablet", "--app", "main:apps/w"]);
    assert_eq!(added.status.code(), Some(0));
    let out = text(&added.stdout);
    let secret = out
        .lines()
        .find_map(|line| line.strip_prefix("secret: "))
        .unwrap()
        .to_owned();
    assert_eq!(secret.len(), 64);
    assert!(out.contains(&format!(
        "link: artidir://pair?name=Tablet&host=box&port={port}&secret={secret}&key="
    )));
    assert!(!text(&added.stderr).contains(&secret));
    for args in [
        &["device", "list"][..],
        &["device", "list", "--json"],
        &["device", "set", "Tablet", "--documents"],
        &["device", "set", "Tablet", "--documents", "--json"],
        &["device", "on"],
        &["device", "off", "--json"],
        &["device", "remove", "nobody"],
        &["device", "remove", "nobody", "--json"],
    ] {
        let out = artidir(&s, args);
        let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
        assert!(!all.contains(&secret), "{args:?}: {all}");
        assert!(
            !all.contains(&digest(&secret)),
            "{args:?} names no digest: {all}"
        );
    }
}

/// Apps the core refuses take the device away again, and its secret is
/// never printed.
#[test]
fn a_device_whose_apps_are_refused_is_not_added() {
    let s = scratch();
    let out = artidir(&s, &["device", "add", "Phone", "--app", "not a ref"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "");
    let (_, listed, _) = device(&s, &["list"]);
    assert_eq!(listed["devices"]["devices"], json!([]), "{listed}");
    let (code, refused, _) = device(&s, &["add", "Phone", "--app", "other:apps/w"]);
    assert_eq!(code, Some(1));
    assert!(refused["error"]["reason"].is_string(), "{refused}");
    assert!(refused.get("secret").is_none(), "{refused}");
    let (_, listed, _) = device(&s, &["list"]);
    assert_eq!(listed["devices"]["devices"], json!([]), "{listed}");
}

/// What `set` is not told stays: the mounted folders a window gave the
/// device, to read and to write documents in, among it.
#[test]
fn set_keeps_the_folders_a_window_gave() {
    let s = scratch();
    s.file("box/notes/a.md", "a\n");
    s.file(
        "state/sources.json",
        &json!({"version": 1, "sources": [{"id": "box", "root": s.0.join("box")}]}).to_string(),
    );
    s.file(
        "state/devices.json",
        &json!({"version": 1, "on": false, "devices": [{
            "id": "d-00000000000000b0", "name": "Phone",
            "secret": digest(&"b0".repeat(32)),
            "sources": ["box"], "documentSources": ["box"]
        }]})
        .to_string(),
    );
    let (code, set, said) = device(&s, &["set", "Phone", "--documents", "--app", "main:apps/w"]);
    assert_eq!(code, Some(0), "{said}");
    let shown = &set["devices"]["devices"][0];
    assert_eq!(shown["sources"], json!(["box"]), "{set}");
    assert_eq!(shown["documentSources"], json!(["box"]), "{set}");
    let file: Value = serde_json::from_str(&record(&s)).unwrap();
    assert_eq!(file["devices"][0]["sources"], json!(["box"]));
    assert_eq!(file["devices"][0]["documentSources"], json!(["box"]));
    assert_eq!(file["devices"][0]["secret"], digest(&"b0".repeat(32)));
}

/// A device is named by its id or by a name only one has: a shared name,
/// which only a record from before a name was kept apart holds, is a
/// usage error, an unknown one `not_found`; neither writes. A name another
/// device has is not given to a new one.
#[test]
fn a_device_is_named_by_its_id_or_a_name_only_it_has() {
    let s = scratch();
    assert_eq!(device(&s, &["add", "Phone"]).0, Some(0));
    let (code, refused, _) = device(&s, &["add", "Phone"]);
    assert_eq!(code, Some(1), "{refused}");
    assert_eq!(refused["error"]["reason"], "invalid_params");
    s.file(
        "state/devices.json",
        &json!({"version": 1, "on": false, "devices": [
            {"id": "d-00000000000000c1", "name": "Phone", "secret": digest(&"c1".repeat(32))},
            {"id": "d-00000000000000c2", "name": "Phone", "secret": digest(&"c2".repeat(32))}
        ]})
        .to_string(),
    );
    let (first, second) = (
        json!({"id": "d-00000000000000c1"}),
        json!({"id": "d-00000000000000c2"}),
    );
    let before = record(&s);
    let (code, _, said) = device(&s, &["remove", "Phone"]);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("2 devices are named"), "{said}");
    let (code, refused, _) = device(&s, &["renew", "Tablet"]);
    assert_eq!(code, Some(1));
    assert_eq!(refused["error"]["reason"], "not_found");
    assert_eq!(record(&s), before, "nothing written");
    let (code, removed, _) = device(&s, &["remove", first["id"].as_str().unwrap()]);
    assert_eq!(code, Some(0));
    assert_eq!(removed["devices"]["devices"][0]["id"], second["id"]);
}

/// A name the user gave with selectors is read as it is: a device's name
/// is refused by its own narrow list and shown by the rule of
/// `spec/cli.md` §2. The record stays every device's, `--json` keeps the
/// name exactly, and text output keeps the emoji's selector and writes
/// the one that follows a letter as an escape.
#[test]
fn a_stored_name_with_a_selector_is_read_and_shown_escaped() {
    let s = scratch();
    let name = "Kitchen \u{2764}\u{fe0f} phone\u{fe0f}";
    s.file(
        "state/devices.json",
        &json!({"version": 1, "on": false, "devices": [{
            "id": "d-00000000000000b1", "name": name,
            "secret": digest(&"b1".repeat(32)), "apps": ["main:apps/w"]
        }]})
        .to_string(),
    );
    let (code, listed, said) = device(&s, &["list"]);
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(listed["devices"]["devices"][0]["name"], name, "{listed}");
    let printed = text(&artidir(&s, &["device", "list"]).stdout);
    assert!(
        printed.contains(
            "d-00000000000000b1  Kitchen \u{2764}\u{fe0f} phone\\u{fe0f}  writes main:apps/w\n"
        ),
        "{printed}"
    );
    let renewed = text(&artidir(&s, &["device", "renew", name]).stdout);
    assert!(
        renewed
            .starts_with("d-00000000000000b1  Kitchen \u{2764}\u{fe0f} phone\\u{fe0f}\nsecret: "),
        "{renewed}"
    );
}

/// A record that breaks a rule is left as it is, and `add` says so.
#[test]
fn a_record_that_breaks_a_rule_is_left_as_it_is() {
    let s = scratch();
    s.file("state/devices.json", "{ \"version\": 2 }");
    let (code, refused, _) = device(&s, &["add", "Phone"]);
    assert_eq!(code, Some(1));
    assert_eq!(refused["error"]["reason"], "unsupported", "{refused}");
    assert_eq!(record(&s), "{ \"version\": 2 }");
}

/// Machine state that cannot be opened is refused as every command
/// refuses it, and no helper writes anything.
#[test]
fn machine_state_that_cannot_be_opened_is_exit_3() {
    let s = scratch();
    s.file("not-a-folder", "x");
    let out = finished(
        Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(["device", "list"])
            .env("HOME", s.0.join("home"))
            .env("ARTIDIR_STATE_DIR", s.0.join("not-a-folder"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws")),
    );
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    assert!(text(&out.stderr).starts_with("artidir device: "));
}

/// `list` writes no record and nothing in the workspace, which no one
/// chose.
#[test]
fn list_writes_no_record_and_nothing_in_the_workspace() {
    let s = scratch();
    let before: Vec<String> = s
        .tree()
        .into_iter()
        .filter(|(path, _)| path.starts_with("ws"))
        .map(|(path, meta)| format!("{path} {meta:?}"))
        .collect();
    assert_eq!(artidir(&s, &["device", "list"]).status.code(), Some(0));
    let after: Vec<String> = s
        .tree()
        .into_iter()
        .filter(|(path, _)| path.starts_with("ws"))
        .map(|(path, meta)| format!("{path} {meta:?}"))
        .collect();
    assert_eq!(before, after);
    assert!(!s.0.join("state/devices.json").exists());
}

/// `artidir serve`, ended however the test ends, and what it says.
struct Serve(#[allow(dead_code)] Served, #[allow(dead_code)] Heard);

impl Serve {
    /// `serve`, once it says it listens at `port`; not within `PATIENCE`
    /// fails the test.
    fn start(s: &Scratch, port: u16) -> Serve {
        let mut served = Served::start(
            &s.0,
            &[
                ("HOME", s.0.join("home")),
                ("ARTIDIR_STATE_DIR", s.0.join("state")),
                ("ARTIDIR_WORKSPACE", s.0.join("ws")),
            ],
        );
        let heard = Heard::of(served.stderr.take().unwrap());
        let serve = Serve(served, heard);
        serve
            .1
            .waits_for(&format!("listening on 127.0.0.1:{port}"), PATIENCE);
        serve
    }
}

/// One connection, as a device holds it.
struct Phone {
    stream: TcpStream,
    lines: BufReader<TcpStream>,
    next: u64,
}

impl Phone {
    fn hello(port: u16, secret: &str) -> Phone {
        Phone::try_hello(port, secret).expect("the listener accepts")
    }

    /// A connection, or None while nothing listens, as while serve starts
    /// the listener again.
    fn try_hello(port: u16, secret: &str) -> Option<Phone> {
        let stream = socket(|| TcpStream::connect((Ipv4Addr::LOCALHOST, port))).ok()?;
        stream.set_read_timeout(Some(PATIENCE)).unwrap();
        let lines = BufReader::new(stream.try_clone().unwrap());
        let mut phone = Phone {
            stream,
            lines,
            next: 1,
        };
        writeln!(phone.stream, "{}", json!({"secret": secret})).ok()?;
        Some(phone)
    }

    /// The reply to `method`, or None when the connection ends first.
    fn call(&mut self, method: &str, params: Value) -> Option<Value> {
        let id = self.next;
        self.next += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stream, "{}", json!({"as": "device", "msg": msg})).ok()?;
        loop {
            let mut line = String::new();
            if self.lines.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line: Value = serde_json::from_str(&line).unwrap();
            if line["msg"]["id"] == id {
                return Some(line["msg"].clone());
            }
        }
    }

    /// Whether the connection ends, the phone sending nothing.
    fn ends(&mut self) -> bool {
        let deadline = Instant::now() + PATIENCE;
        let mut line = String::new();
        while Instant::now() < deadline {
            line.clear();
            match self.lines.read_line(&mut line) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(error) => {
                    return !matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    );
                }
            }
        }
        false
    }
}

/// A device `artidir device` adds reaches the core `artidir serve` serves,
/// with what it was given and nothing else; a new secret, and then its
/// removal, end its idle connection.
#[test]
fn a_device_added_at_the_terminal_reaches_what_serve_serves() {
    let s = scratch();
    let port = free_port();
    device(&s, &["on", "--port", &port.to_string()]);
    let (_, added, _) = device(&s, &["add", "Phone", "--app", "main:apps/w"]);
    let secret = added["secret"].as_str().unwrap().to_owned();
    let _serve = Serve::start(&s, port);

    let mut phone = Phone::hello(port, &secret);
    let read = phone
        .call("file.read", json!({"ref": "main:apps/w/data/state.json"}))
        .unwrap();
    let base = read["result"]["revision"].as_str().unwrap().to_owned();
    let wrote = phone
        .call(
            "file.write",
            json!({"ref": "main:apps/w/data/state.json", "content": "{ \"n\": 1 }\n", "baseRevision": base}),
        )
        .unwrap();
    assert!(wrote["result"]["revision"].is_string(), "{wrote}");
    let note = phone
        .call("file.read", json!({"ref": "main:notes/hello.md"}))
        .unwrap();
    let refused = phone
        .call(
            "file.write",
            json!({"ref": "main:notes/hello.md", "content": "x", "baseRevision": note["result"]["revision"]}),
        )
        .unwrap();
    assert_eq!(refused["error"]["data"]["reason"], "forbidden", "{refused}");

    // A new secret: the idle connection ends, the old secret reaches
    // nothing, the new one does.
    let (_, renewed, _) = device(&s, &["renew", "Phone"]);
    assert!(phone.ends(), "a new secret ends the idle connection");
    let fresh = renewed["secret"].as_str().unwrap().to_owned();
    let deadline = Instant::now() + PATIENCE;
    let mut phone = loop {
        if let Some(mut phone) = Phone::try_hello(port, &fresh)
            && phone.call("core.hello", json!({})).is_some()
        {
            break phone;
        }
        assert!(Instant::now() < deadline, "the new secret reaches the core");
        std::thread::sleep(Duration::from_millis(200));
    };
    let mut stale = Phone::hello(port, &secret);
    assert_eq!(
        stale.call("core.hello", json!({})),
        None,
        "the old secret reaches nothing"
    );

    // Removed: the idle connection ends.
    let (code, _, _) = device(&s, &["remove", "Phone"]);
    assert_eq!(code, Some(0));
    assert!(phone.ends(), "removal ends the idle connection");
}

/// The link names the key the listener proves itself with, so a device
/// that takes no other key reaches this machine; the listener that starts
/// again has the same one. Whoever answers there with another key is
/// refused before the device sends its secret.
#[test]
fn the_link_names_the_key_the_listener_proves_itself_with() {
    let s = scratch();
    let port = free_port();
    device(
        &s,
        &["on", "--port", &port.to_string(), "--reach", "box.example"],
    );
    let (_, added, _) = device(&s, &["add", "Phone"]);
    let (key, secret) = (key_of(&added), added["secret"].as_str().unwrap());
    for _ in 0..2 {
        let _serve = Serve::start(&s, port);
        let mut lines = verified(port, &key).expect("the key the link names");
        writeln!(lines.get_mut(), "{}", json!({"secret": secret})).unwrap();
        let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "core.hello", "params": {}});
        writeln!(lines.get_mut(), "{}", json!({"as": "device", "msg": hello})).unwrap();
        let mut line = String::new();
        lines.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["msg"]["result"]["device"]["name"], "Phone", "{reply}");
        assert!(verified(port, &"0".repeat(64)).is_none(), "another key");
    }
}

/// A TLS connection to `port`, once what answers proves it holds the key
/// `key` names; none for any other.
fn verified(port: u16, key: &str) -> Option<BufReader<StreamOwned<ClientConnection, TcpStream>>> {
    #[expect(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let only = OnlyKey(key.to_owned(), provider.signature_verification_algorithms);
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(only))
        .with_no_client_auth();
    let mut session = ClientConnection::new(Arc::new(config), "box".try_into().unwrap()).unwrap();
    let mut tcp = socket(|| TcpStream::connect((Ipv4Addr::LOCALHOST, port))).unwrap();
    tcp.set_read_timeout(Some(PATIENCE)).unwrap();
    session.complete_io(&mut tcp).ok()?;
    Some(BufReader::new(StreamOwned::new(session, tcp)))
}

/// Takes a certificate that carries the key it names, and no other.
#[derive(Debug)]
struct OnlyKey(String, WebPkiSupportedAlgorithms);

impl ServerCertVerifier for OnlyKey {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // The public key: a bit string of 66 bytes, the first one zero.
        let at = certificate.windows(3).position(|w| w == [0x03, 0x42, 0]);
        let point = at.and_then(|at| certificate.get(at + 3..at + 68)).unwrap();
        let digest = ring::digest::digest(&ring::digest::SHA256, point);
        let named: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if named == self.0 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("another key".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.2 is not spoken".into()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, certificate, signed, &self.1)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.1.supported_schemes()
    }
}
