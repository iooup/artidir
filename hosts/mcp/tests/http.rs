//! `artidir mcp --http` over a real loopback socket (`spec/mcp.md` §1, §6):
//! what a web page or another program could send is refused before the SDK
//! reads it — no token, another token, a rebound `Host`, another `Origin` —
//! and a client with the token is served statelessly, with a tool's JSON
//! values as their exact text, each request with its own.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use artidir_core::rpc::Dispatcher;
use artidir_mcp::{BODY_MAX_BYTES, Bounds, Server, run_http, serve_http, serve_http_within};
use bytes::Bytes;
use common::{Scratch, dispatcher, shown, workspace};
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const TOKEN: &str = "0123456789abcdef0123456789abcdef-test";

/// A server on 127.0.0.1 at a free port, over a scratch workspace.
struct Running {
    address: SocketAddr,
    task: JoinHandle<std::io::Result<()>>,
    s: Scratch,
    _d: Arc<Dispatcher>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start() -> Running {
    start_within(None).await
}

/// [`start`], within `bounds` instead of the limits'.
async fn start_within(bounds: Option<Bounds>) -> Running {
    let s = workspace();
    s.file("ws/apps/tasks/data/other.json", "{ \"m\": 1 }\n");
    let d = dispatcher(&s);
    let server = Server::for_http(d.clone(), shown()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        match bounds {
            Some(bounds) => serve_http_within(server, listener, TOKEN, bounds).await,
            None => serve_http(server, listener, TOKEN).await,
        }
    });
    Running {
        address,
        task,
        s,
        _d: d,
    }
}

/// What came back: the status, the headers, and the body as text.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
    }
}

/// One request on a connection of its own, with exactly the headers given
/// (the low-level client adds none, not even `Host`).
async fn send(
    address: SocketAddr,
    method: Method,
    path: &str,
    headers: &[(&str, String)],
    body: String,
) -> Answer {
    try_send(address, method, path, headers, body)
        .await
        .unwrap_or_else(|error| panic!("{error}"))
}

/// The same, with a lost answer — the connection reset under a client
/// still sending — as an error rather than a panic.
async fn try_send(
    address: SocketAddr,
    method: Method,
    path: &str,
    headers: &[(&str, String)],
    body: impl Into<Bytes>,
) -> Result<Answer, String> {
    let stream = TcpStream::connect(address).await.unwrap();
    let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(connection);
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    let response = sender
        .send_request(request.body(Full::new(body.into())).unwrap())
        .await
        .map_err(|error| format!("no answer: {error}"))?;
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .map_err(|error| format!("an answer cut short: {error}"))?
        .to_bytes();
    Ok(Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// The headers of a POST from a client with the token, speaking `version`.
fn posting(address: SocketAddr, version: &str) -> Vec<(&'static str, String)> {
    vec![
        ("host", address.to_string()),
        ("authorization", format!("Bearer {TOKEN}")),
        ("content-type", "application/json".to_owned()),
        ("accept", "application/json, text/event-stream".to_owned()),
        ("mcp-protocol-version", version.to_owned()),
    ]
}

/// A stateless 2026-07-28 `tools/call`, with the arguments as raw text and
/// the headers that protocol asks for.
async fn call(address: SocketAddr, id: u32, name: &str, arguments: &str) -> Answer {
    let mut headers = posting(address, "2026-07-28");
    headers.push(("mcp-method", "tools/call".to_owned()));
    headers.push(("mcp-name", name.to_owned()));
    let meta = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"}
    });
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{name}","arguments":{arguments},"_meta":{meta}}}}}"#
    );
    send(address, Method::POST, "/mcp", &headers, body).await
}

fn no_cors(answer: &Answer) {
    assert!(
        answer
            .headers
            .keys()
            .all(|name| !name.as_str().starts_with("access-control-")),
        "no CORS allowance: {:?}",
        answer.headers
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_without_the_token_never_reaches_the_core() {
    let r = start().await;
    let board = r.s.text("ws/apps/tasks/data/board.json");
    let revision = call(
        r.address,
        1,
        "arti_read",
        r#"{"app":"main:apps/tasks","file":"data/board.json"}"#,
    )
    .await
    .json()["result"]["structuredContent"]["revision"]
        .clone();
    let save = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"arti_save","arguments":{{"app":"main:apps/tasks","file":"data/board.json","data":{{"n":9}},"baseRevision":{revision}}}}}}}"#
    );
    for authorization in [
        None,
        Some("Bearer wrong"),
        Some(TOKEN),
        Some("Basic Zm9vOmJhcg=="),
    ] {
        let mut headers = posting(r.address, "2025-11-25");
        headers.retain(|(name, _)| *name != "authorization");
        if let Some(value) = authorization {
            headers.push(("authorization", value.to_owned()));
        }
        let refused = send(r.address, Method::POST, "/mcp", &headers, save.clone()).await;
        assert_eq!(
            refused.status,
            StatusCode::UNAUTHORIZED,
            "{authorization:?}"
        );
        assert_eq!(refused.headers["www-authenticate"], "Bearer");
        assert!(
            !refused.body.contains(TOKEN),
            "a refusal never echoes a token"
        );
        no_cors(&refused);
    }
    assert_eq!(
        r.s.text("ws/apps/tasks/data/board.json"),
        board,
        "nothing written"
    );
    let accepted = send(
        r.address,
        Method::POST,
        "/mcp",
        &posting(r.address, "2025-11-25"),
        save,
    )
    .await;
    assert_eq!(accepted.status, StatusCode::OK, "{}", accepted.body);
    assert_eq!(
        accepted.json()["result"]["isError"],
        false,
        "{}",
        accepted.body
    );
    // HTTP keeps no session, so its write names no run
    // (`spec/mcp.md` §3).
    let activity = r.s.0.join("state/history/activity");
    let records: Vec<String> = std::fs::read_dir(activity)
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(records.len(), 1, "{records:?}");
    assert!(records[0].contains(r#""principal":"mcp""#), "{records:?}");
    assert!(!records[0].contains(r#""run""#), "{records:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn dns_rebinding_and_other_origins_are_refused() {
    let r = start().await;
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_owned();
    let port = r.address.port();
    for host in [
        format!("evil.example:{port}"),
        format!("127.0.0.1.nip.io:{port}"),
        "127.0.0.1".to_owned(),
        format!("127.0.0.1:{}", port.wrapping_add(1)),
    ] {
        let mut headers = posting(r.address, "2025-11-25");
        headers[0].1 = host.clone();
        let refused = send(r.address, Method::POST, "/mcp", &headers, list.clone()).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{host}");
        no_cors(&refused);
    }
    for origin in [
        "http://evil.example".to_owned(),
        format!("http://evil.example:{port}"),
        "http://localhost:8080".to_owned(),
        "null".to_owned(),
    ] {
        let mut headers = posting(r.address, "2025-11-25");
        headers.push(("origin", origin.clone()));
        let refused = send(r.address, Method::POST, "/mcp", &headers, list.clone()).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{origin}");
        no_cors(&refused);
        // A browser's preflight gets no allowance either.
        let preflight = send(
            r.address,
            Method::OPTIONS,
            "/mcp",
            &[
                ("host", r.address.to_string()),
                ("origin", origin.clone()),
                ("access-control-request-method", "POST".to_owned()),
            ],
            String::new(),
        )
        .await;
        assert!(
            preflight.status.is_client_error(),
            "{origin}: {}",
            preflight.status
        );
        no_cors(&preflight);
    }
    let mut own = posting(r.address, "2025-11-25");
    own.push(("origin", format!("http://localhost:{port}")));
    own[0].1 = format!("localhost:{port}");
    let listed = send(r.address, Method::POST, "/mcp", &own, list).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    no_cors(&listed);
    assert!(listed.body.contains("\"arti_read\""), "{}", listed.body);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stateless_client_reads_saves_and_meets_conflicts_as_exact_text() {
    let r = start().await;
    let board = r#"{"app":"main:apps/tasks","file":"data/board.json"}"#;
    let read = call(r.address, 1, "arti_read", board).await;
    assert_eq!(read.status, StatusCode::OK, "{}", read.body);
    assert_eq!(read.headers["content-type"], "application/json");
    let base = read.json()["result"]["structuredContent"]["revision"].clone();
    let saved = call(
        r.address,
        2,
        "arti_save",
        &format!(
            r#"{{"app":"main:apps/tasks","file":"data/board.json","baseRevision":{base},"data":{{"z":1.50,"n":12345678901234567890,"s":"\u00e9"}}}}"#
        ),
    )
    .await;
    assert_eq!(saved.json()["result"]["isError"], false, "{}", saved.body);
    assert_eq!(
        r.s.text("ws/apps/tasks/data/board.json"),
        "{\n  \"z\": 1.50,\n  \"n\": 12345678901234567890,\n  \"s\": \"\\u00e9\"\n}\n",
        "the exact text, re-indented"
    );
    let again = call(r.address, 3, "arti_read", board).await;
    let z = again.body.find(r#""z": 1.50"#).expect(&again.body);
    assert!(
        z < again.body.find(r#""n": 12345678901234567890"#).unwrap(),
        "key order and literals survive the way out: {}",
        again.body
    );
    let stale = call(
        r.address,
        4,
        "arti_save",
        &format!(r#"{{"app":"main:apps/tasks","file":"data/board.json","baseRevision":{base},"data":{{"n":1}}}}"#),
    )
    .await;
    let refused = stale.json();
    assert_eq!(refused["result"]["isError"], true, "{}", stale.body);
    assert_eq!(refused["result"]["structuredContent"]["reason"], "conflict");
    let current = &stale.body[stale.body.find(r#""current":{"#).expect(&stale.body)..];
    let z = current.find(r#""z": 1.50"#).expect(&stale.body);
    assert!(
        z < current.find(r#""n": 12345678901234567890"#).unwrap()
            && current.contains(r#""s": "\u00e9""#),
        "the conflict's value keeps its key order, literals, and escapes: {}",
        stale.body
    );
    assert_eq!(
        refused["result"]["content"][0]["text"],
        "main:apps/tasks data/board.json: conflict. The file changed after that revision. Apply the change to the file as it is now (current, or arti_read), then try again with baseRevision set to current.revision."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_that_reuse_an_id_at_once_each_keep_their_own_arguments() {
    let r = start().await;
    let mut calls = Vec::new();
    for i in 0..24 {
        let file = if i % 2 == 0 {
            "board.json"
        } else {
            "other.json"
        };
        let address = r.address;
        calls.push(tokio::spawn(async move {
            let arguments = format!(r#"{{"app":"main:apps/tasks","file":"data/{file}"}}"#);
            (file, call(address, 1, "arti_read", &arguments).await)
        }));
    }
    for handle in calls {
        let (file, answer) = handle.await.unwrap();
        let content = &answer.json()["result"]["structuredContent"];
        assert_eq!(content["file"], format!("data/{file}"), "{}", answer.body);
        let key = if file == "board.json" { "n" } else { "m" };
        assert!(content["content"].get(key).is_some(), "{}", answer.body);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_initializes_is_served_without_a_session() {
    let r = start().await;
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "clientInfo": {"name": "test", "version": "1"}}})
    .to_string();
    let initialized = send(
        r.address,
        Method::POST,
        "/mcp",
        &posting(r.address, "2025-11-25"),
        initialize,
    )
    .await;
    assert_eq!(initialized.status, StatusCode::OK, "{}", initialized.body);
    assert_eq!(
        initialized.json()["result"]["serverInfo"]["name"],
        "artidir"
    );
    assert!(
        !initialized.headers.contains_key("mcp-session-id"),
        "stateless"
    );
    let listed = send(
        r.address,
        Method::POST,
        "/mcp",
        &posting(r.address, "2025-11-25"),
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#.to_owned(),
    )
    .await;
    let tools = listed.json()["result"]["tools"].clone();
    assert!(
        tools
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "app_main_tasks"),
        "{}",
        listed.body
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_post_to_the_path_with_a_bounded_body_is_answered() {
    let r = start().await;
    let get = send(
        r.address,
        Method::GET,
        "/mcp",
        &posting(r.address, "2026-07-28"),
        String::new(),
    )
    .await;
    assert_eq!(get.status, StatusCode::METHOD_NOT_ALLOWED);
    let elsewhere = send(
        r.address,
        Method::POST,
        "/",
        &posting(r.address, "2025-11-25"),
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_owned(),
    )
    .await;
    assert_eq!(elsewhere.status, StatusCode::NOT_FOUND);
    let huge = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"arti_log","arguments":{{"message":"{}"}}}}}}"#,
        "x".repeat(BODY_MAX_BYTES)
    );
    // `spec/mcp.md` §1 orders 405 before 413: a method other than POST is
    // refused before a byte of its body is read, however large it is.
    for method in [Method::GET, Method::PUT, Method::DELETE] {
        let refused = send(
            r.address,
            method.clone(),
            "/mcp",
            &posting(r.address, "2025-11-25"),
            huge.clone(),
        )
        .await;
        assert_eq!(refused.status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
        assert_eq!(refused.headers["allow"], "POST", "{method}");
    }
    let refused = send(
        r.address,
        Method::POST,
        "/mcp",
        &posting(r.address, "2025-11-25"),
        huge,
    )
    .await;
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// Rounds of early refusals: enough that a lost one, which the race loses
/// a few times in a hundred, shows in every run without the drain.
const ROUNDS: usize = 40;

#[tokio::test(flavor = "multi_thread")]
async fn an_early_refusal_reaches_a_client_still_sending_its_body() {
    // A refusal decided before the body is read — no token, another path,
    // another method, a body declared above the cap — goes out while the
    // client is still sending. Closed over the unread bytes, the
    // connection would be reset under the client, and the refusal lost
    // with it; so each body is larger than the sockets' buffers.
    let r = start().await;
    let body = Bytes::from(vec![b'x'; 4 << 20]);
    let token = posting(r.address, "2025-11-25");
    let mut anonymous = token.clone();
    anonymous.retain(|(name, _)| *name != "authorization");
    let cases = [
        (Method::GET, "/mcp", &token, StatusCode::METHOD_NOT_ALLOWED),
        (Method::PUT, "/mcp", &token, StatusCode::METHOD_NOT_ALLOWED),
        (Method::POST, "/elsewhere", &token, StatusCode::NOT_FOUND),
        (Method::POST, "/mcp", &anonymous, StatusCode::UNAUTHORIZED),
    ];
    let mut answers = Vec::new();
    for round in 0..ROUNDS {
        for (method, path, headers, status) in &cases {
            let answer = try_send(r.address, method.clone(), path, headers, body.clone())
                .await
                .unwrap_or_else(|error| panic!("round {round}, {method} {path}: {error}"));
            answers.push((round, method.clone(), *path, *status, answer));
        }
    }
    let over = Bytes::from(vec![b'x'; BODY_MAX_BYTES + 1]);
    for round in 0..ROUNDS / 4 {
        let answer = try_send(r.address, Method::POST, "/mcp", &token, over.clone())
            .await
            .unwrap_or_else(|error| panic!("round {round}, a body above the cap: {error}"));
        answers.push((
            round,
            Method::POST,
            "/mcp",
            StatusCode::PAYLOAD_TOO_LARGE,
            answer,
        ));
    }
    for (round, method, path, status, answer) in answers {
        assert_eq!(answer.status, status, "round {round}, {method} {path}");
        assert_eq!(
            answer.headers["connection"], "close",
            "round {round}, {method} {path}"
        );
    }
}

/// What a raw client read before its connection ended, within 15 seconds
/// (a panic past them): the text, and whether the server closed it.
async fn read_until_closed(mut reader: tokio::net::tcp::OwnedReadHalf) -> String {
    use tokio::io::AsyncReadExt;
    let mut got = Vec::new();
    let reading = async {
        let mut chunk = [0u8; 4096];
        // A reset after the answer ends the reading too.
        while let Ok(n @ 1..) = reader.read(&mut chunk).await {
            got.extend_from_slice(&chunk[..n]);
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(15), reading)
        .await
        .expect("the connection was held open past the drain's bounds");
    String::from_utf8_lossy(&got).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sender_that_goes_on_past_the_drain_is_cut_off() {
    use tokio::io::AsyncWriteExt;
    let r = start().await;
    let address = r.address;
    let head = move |length: u64| {
        format!(
            "GET /mcp HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: {length}\r\n\r\n"
        )
    };
    // One that stops sending and stays: the drain waits two seconds.
    let (reader, mut writer) = TcpStream::connect(r.address).await.unwrap().into_split();
    writer.write_all(head(1 << 20).as_bytes()).await.unwrap();
    writer.write_all(b"just a little").await.unwrap();
    let started = std::time::Instant::now();
    let got = read_until_closed(reader).await;
    assert!(got.starts_with("HTTP/1.1 405"), "{got}");
    assert!(
        got.to_ascii_lowercase().contains("connection: close"),
        "{got}"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    drop(writer);
    // One that never stops: the drain stops at the body cap.
    let (reader, mut writer) = TcpStream::connect(r.address).await.unwrap().into_split();
    let sending = tokio::spawn(async move {
        writer.write_all(head(1 << 40).as_bytes()).await?;
        let chunk = vec![b'x'; 1 << 16];
        loop {
            writer.write_all(&chunk).await?;
        }
        #[allow(unreachable_code)]
        Ok::<(), std::io::Error>(())
    });
    let got = read_until_closed(reader).await;
    assert!(got.starts_with("HTTP/1.1 405"), "{got}");
    let cut = tokio::time::timeout(std::time::Duration::from_secs(15), sending)
        .await
        .expect("the sender was never cut off")
        .unwrap();
    assert!(cut.is_err(), "the endless body ended");
    // And the server goes on answering.
    let listed = send(
        r.address,
        Method::POST,
        "/mcp",
        &posting(r.address, "2025-11-25"),
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_owned(),
    )
    .await;
    assert_eq!(listed.status, StatusCode::OK);
}

/// Bounds short enough for a test.
fn brief(connections: usize) -> Bounds {
    Bounds {
        connections,
        head_read: std::time::Duration::from_millis(300),
        body_read: std::time::Duration::from_millis(300),
    }
}

/// `spec/limits.md` `MCPHttpHeadReadMs`: a connection that sends no head,
/// or part of one, or waits after its answer, is closed; so a local
/// program cannot hold connections open by saying nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_says_nothing_in_time_is_closed() {
    use tokio::io::AsyncWriteExt;
    let r = start_within(Some(brief(8))).await;
    let (reader, _writer) = TcpStream::connect(r.address).await.unwrap().into_split();
    let started = std::time::Instant::now();
    assert_eq!(read_until_closed(reader).await, "", "no head at all");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    let (reader, mut writer) = TcpStream::connect(r.address).await.unwrap().into_split();
    writer
        .write_all(format!("POST /mcp HTTP/1.1\r\nHost: {}\r\n", r.address).as_bytes())
        .await
        .unwrap();
    read_until_closed(reader).await;
    let (reader, mut writer) = TcpStream::connect(r.address).await.unwrap().into_split();
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let mut head = format!("POST /mcp HTTP/1.1\r\nContent-Length: {}\r\n", body.len());
    for (name, value) in posting(r.address, "2025-11-25") {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    writer
        .write_all(format!("{head}\r\n{body}").as_bytes())
        .await
        .unwrap();
    let answered = read_until_closed(reader).await;
    assert!(
        answered.starts_with("HTTP/1.1 200"),
        "then idle: {answered}"
    );
}

/// `spec/limits.md` `MCPHttpBodyReadMs`: a body that stops arriving is
/// answered `408` and the connection closed.
#[tokio::test(flavor = "multi_thread")]
async fn a_body_that_stops_arriving_is_a_timeout() {
    use tokio::io::AsyncWriteExt;
    let r = start_within(Some(brief(8))).await;
    let (reader, mut writer) = TcpStream::connect(r.address).await.unwrap().into_split();
    let mut head = "POST /mcp HTTP/1.1\r\nContent-Length: 100\r\n".to_owned();
    for (name, value) in posting(r.address, "2025-11-25") {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    writer
        .write_all(format!("{head}\r\n{{\"jsonrpc\"").as_bytes())
        .await
        .unwrap();
    let got = read_until_closed(reader).await;
    assert!(got.starts_with("HTTP/1.1 408"), "{got}");
    assert!(
        got.to_ascii_lowercase().contains("connection: close"),
        "{got}"
    );
}

/// `spec/limits.md` `MCPHttpConnectionsMax`: past the cap, a connection
/// waits to be accepted until one ends, and is then answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_past_the_cap_waits_its_turn() {
    let r = start_within(Some(Bounds {
        head_read: std::time::Duration::from_secs(60),
        ..brief(1)
    }))
    .await;
    let holding = TcpStream::connect(r.address).await.unwrap();
    let address = r.address;
    let waiting = tokio::spawn(async move {
        send(
            address,
            Method::POST,
            "/mcp",
            &posting(address, "2025-11-25"),
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.to_owned(),
        )
        .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!waiting.is_finished(), "not served while the cap is full");
    drop(holding);
    let answered = tokio::time::timeout(std::time::Duration::from_secs(10), waiting)
        .await
        .expect("served once a connection ended")
        .unwrap();
    assert_eq!(answered.status, StatusCode::OK);
}

#[test]
fn only_a_loopback_address_is_served() {
    let s = workspace();
    let server = Server::for_http(dispatcher(&s), shown()).unwrap();
    let refused = run_http(server, "0.0.0.0:0".parse().unwrap(), TOKEN, |_| {
        panic!("never bound")
    });
    assert!(refused.unwrap_err().contains("loopback"));
}
