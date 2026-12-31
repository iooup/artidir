//! The real `curl`, sending to a server of the test's own on 127.0.0.1
//! over HTTP: the one place a test build changes where a request goes.
//! It shows that `curl` reads the configuration as the program writes it:
//! the request line, the headers, a key with a quote and a backslash, the
//! body byte for byte, and a redirect it does not follow. It runs in a
//! child process of the test binary whose environment names proxies,
//! certificates, a key log, and homes that hold a `.curlrc`. What `curl`
//! is started with is shown by the stand-in's record of its environment:
//! `PATH` alone. Over plain HTTP the real `curl` can show only the proxy
//! and the `.curlrc` of a home the caller named. The `.curlrc` of the
//! owner's own home, which `curl` finds with no variable, is kept out by
//! `-q`, which the stand-in's record of its arguments holds (`send.rs`).
//! One more runs the real `curl` from the test process: a body of every
//! byte at `KeysRequestMaxBytes` reaches the server whole. A program
//! stopped while it prepares a request is `stop.rs`'s.
//! Each is skipped, and says so, where there is no `/usr/bin/curl`.

use super::lab::{HOST, KEY, Lab, Tool, run, run_with, uses};
use std::io::{Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

const CHILD: &str = "ARTIDIR_KEYS_TEST_CHILD";
/// What the child writes, in its parent's lab, once it has run to its end.
const CHILD_RAN: &str = "child-ran";

/// One request a server of the test's received, as bytes.
fn serve(listener: TcpListener, answer: Vec<u8>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let request = read_request(&mut stream);
        let _ = stream.write_all(&answer);
        let _ = stream.flush();
        let _ = tx.send(request);
    });
    rx
}

pub(super) fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 65536];
    loop {
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
            let length: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .map_or(0, |v| v.trim().parse().unwrap_or(0));
            if head.contains("expect: 100-continue") && bytes.len() == end + 4 {
                let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
            }
            if bytes.len() >= end + 4 + length {
                return bytes;
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return bytes,
            Ok(n) => bytes.extend_from_slice(&chunk[..n]),
        }
    }
}

fn header_lines(request: &[u8]) -> Vec<String> {
    let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    String::from_utf8(request[..end].to_vec())
        .unwrap()
        .split("\r\n")
        .map(str::to_owned)
        .collect()
}

fn write_curlrc(dir: &Path, proxy: u16) {
    let text = format!(
        "header = \"X-From-Curlrc: yes\"\nproxy = \"http://127.0.0.1:{proxy}\"\nlocation\nmax-redirs = 5\n"
    );
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(".curlrc"), &text).unwrap();
    std::fs::write(dir.join("curlrc"), &text).unwrap();
    std::fs::write(dir.join("_curlrc"), &text).unwrap();
}

/// Starts this test binary again, running only the child test below, with
/// an environment that would steer `curl` if any of it reached it.
#[test]
fn the_callers_environment_never_reaches_curl() {
    let lab = Lab::new();
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_port = proxy.local_addr().unwrap().port();
    let decoy = lab.root.join("decoy");
    write_curlrc(&decoy, proxy_port);
    write_curlrc(&decoy.join("curl"), proxy_port);
    let proxy_url = format!("http://127.0.0.1:{proxy_port}");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::loopback::child_sends_with_the_environment_it_was_given",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(CHILD, &lab.root)
        .env("HOME", &decoy)
        .env("CURL_HOME", &decoy)
        .env("XDG_CONFIG_HOME", &decoy)
        .env("http_proxy", &proxy_url)
        .env("HTTP_PROXY", &proxy_url)
        .env("https_proxy", &proxy_url)
        .env("HTTPS_PROXY", &proxy_url)
        .env("ALL_PROXY", &proxy_url)
        .env("all_proxy", &proxy_url)
        .env("NO_PROXY", "")
        .env("SSLKEYLOGFILE", lab.root.join("keylog"))
        .env("SSL_CERT_FILE", decoy.join("ca.pem"))
        .env("SSL_CERT_DIR", &decoy)
        .env("CURL_CA_BUNDLE", decoy.join("ca.pem"))
        .env("CURL_SSL_BACKEND", "none")
        .env("CURLOPT_PROXY", &proxy_url)
        .status()
        .unwrap();
    assert!(status.success(), "the child test failed");
    // A filter that matched no test would succeed too: the child marks its
    // end in this lab.
    let ran = std::fs::read_to_string(lab.root.join(CHILD_RAN)).unwrap_or_default();
    assert!(
        ran == "sent" || ran == "no curl",
        "the child test never ran to its end"
    );
    proxy.set_nonblocking(true).unwrap();
    assert!(
        proxy.accept().is_err(),
        "curl went through the caller's proxy"
    );
}

#[test]
#[ignore = "run by the_callers_environment_never_reaches_curl, in a child process"]
fn child_sends_with_the_environment_it_was_given() {
    let Some(parent) = std::env::var_os(CHILD).map(std::path::PathBuf::from) else {
        return;
    };
    let lab = Lab::new();
    lab.bound("mail");
    lab.bind(
        "api",
        HOST,
        "Authorization: Bearer {}",
        &["X-Allowed"],
        crate::store::Store::Keychain,
    );
    lab.keep(&format!("api@{HOST}"), KEY);

    // The stand-in first: it records the environment curl is started with.
    let ran = run(&lab.ctx(), &["send", "mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    for (name, _) in lab.env(Tool::Curl, 1) {
        assert!(
            ["PATH", "PWD", "SHLVL", "_", "OLDPWD"].contains(&name.as_str()),
            "curl was given {name}"
        );
    }

    if !Path::new(crate::program::CURL).exists() {
        println!(
            "skip: no {}; the real curl was not run",
            crate::program::CURL
        );
        std::fs::write(parent.join(CHILD_RAN), "no curl").unwrap();
        return;
    }
    // The real curl: a request with every byte curl's configuration
    // escapes, and headers.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let got = serve(server, b"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}".to_vec());
    let mut ctx = lab.ctx();
    ctx.lab.curl = None;
    ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    let body: Vec<u8> =
        b"{\"q\":\"a\\\"b\\\\c\td\ne\rf\x0bg\"} #not = a comment \xe2\x9c\x93 \x7f end".to_vec();
    let ran = run_with(
        &ctx,
        &[
            "send",
            "api",
            "POST",
            "/v1/items/%2e%2ex/a%20b?x=1&y=%2F&z=//evil.example/@x",
            "--header",
            "Content-Type: application/json",
            "--header",
            "X-Allowed: a\"b\\c {x} [y] $z",
            "--json",
        ],
        Cursor::new(body.clone()),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        ran.json(),
        serde_json::json!({ "status": 201, "type": "application/json", "body": "{\"ok\":true}" })
    );
    let request = got.recv_timeout(Duration::from_secs(10)).unwrap();
    let lines = header_lines(&request);
    assert_eq!(
        lines[0],
        "POST /v1/items/%2e%2ex/a%20b?x=1&y=%2F&z=//evil.example/@x HTTP/1.1"
    );
    let headers: Vec<(String, String)> = lines[1..]
        .iter()
        .map(|l| {
            let (n, v) = l.split_once(':').unwrap();
            (n.to_ascii_lowercase(), v.trim_start().to_owned())
        })
        .collect();
    let value = |name: &str| -> Vec<&str> {
        headers
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .collect()
    };
    assert_eq!(value("host"), [format!("127.0.0.1:{port}")]);
    assert_eq!(value("authorization"), [format!("Bearer {KEY}")]);
    assert_eq!(value("content-type"), ["application/json"]);
    assert_eq!(value("x-allowed"), ["a\"b\\c {x} [y] $z"]);
    assert_eq!(
        value("user-agent"),
        [format!("artidir-keys/{}", env!("CARGO_PKG_VERSION"))]
    );
    assert!(value("x-from-curlrc").is_empty(), "curl read a .curlrc");
    assert!(value("proxy-connection").is_empty());
    let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    assert_eq!(
        &request[end + 4..],
        &body[..],
        "the body was not sent as it was given"
    );

    // A key with a quote and a backslash reaches the header whole.
    let quoted = "q\"u\\o-LEAK-7d1c";
    lab.bind(
        "quoted",
        HOST,
        "X-Api-Key: {}",
        &[],
        crate::store::Store::Keychain,
    );
    lab.keep(&format!("quoted@{HOST}"), quoted);
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let got = serve(
        server,
        b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec(),
    );
    ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    let ran = run(&ctx, &["send", "quoted", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let request = got.recv_timeout(Duration::from_secs(10)).unwrap();
    let keys: Vec<String> = header_lines(&request)
        .into_iter()
        .filter_map(|l| l.strip_prefix("X-Api-Key: ").map(str::to_owned))
        .collect();
    assert_eq!(keys, [quoted]);
    assert!(!ran.err.contains(quoted) && !ran.out().contains(quoted));

    // A body with no type the caller named is sent with none.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let got = serve(
        server,
        b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec(),
    );
    ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    let ran = run_with(
        &ctx,
        &["send", "mail", "PUT", "/x"],
        Cursor::new(b"a=b&c".to_vec()),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let request = got.recv_timeout(Duration::from_secs(10)).unwrap();
    let lines = header_lines(&request);
    assert!(
        !lines
            .iter()
            .any(|l| l.to_ascii_lowercase().starts_with("content-type")),
        "{lines:?}"
    );

    // A redirect is not followed, even to the same server.
    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere_port = elsewhere.local_addr().unwrap().port();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let answer = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{elsewhere_port}/stolen\r\nContent-Length: 5\r\nConnection: close\r\n\r\nmoved"
    );
    let got = serve(server, answer.into_bytes());
    ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    let ran = run(&ctx, &["send", "mail", "GET", "/x"]);
    assert_eq!(ran.code, 4, "{}", ran.err);
    assert_eq!(ran.out, b"moved");
    got.recv_timeout(Duration::from_secs(10)).unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(elsewhere.accept().is_err(), "curl followed the redirect");
    assert_eq!(uses(&ctx).last().unwrap()["status"], 307);

    // An answer past its bound, from a real server, is cut.
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let max = usize::try_from(crate::limits::KEYS_RESPONSE_MAX_BYTES).unwrap();
    let mut answer = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
    answer.extend(std::iter::repeat_n(b'z', max + 1));
    let _got = serve(server, answer);
    ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert_eq!(ran.json()["error"]["code"], "too_large");
    lab.assert_no_key(&ran, &[]);
    std::fs::write(parent.join(CHILD_RAN), "sent").unwrap();
}

#[test]
fn a_body_at_its_bound_of_every_byte_reaches_the_service_through_the_real_curl() {
    if !Path::new(crate::program::CURL).exists() {
        println!("skip: no {}", crate::program::CURL);
        return;
    }
    let lab = Lab::new();
    lab.bound("mail");
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let got = serve(
        server,
        b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_vec(),
    );
    let mut ctx = lab.ctx();
    ctx.lab.curl = None;
    ctx.lab.origin = Some(format!("http://127.0.0.1:{port}"));
    let max = usize::try_from(crate::limits::KEYS_REQUEST_MAX_BYTES).unwrap();
    let body: Vec<u8> = (0..max).map(|i| (i % 256) as u8).collect();
    let ran = run_with(
        &ctx,
        &["send", "mail", "POST", "/upload"],
        Cursor::new(body.clone()),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let request = got.recv_timeout(Duration::from_secs(20)).unwrap();
    let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    assert!(
        request[end + 4..] == body[..],
        "the body was not sent byte for byte: {} bytes of {}",
        request.len() - end - 4,
        body.len()
    );
    lab.assert_no_key(&ran, &[]);
}
