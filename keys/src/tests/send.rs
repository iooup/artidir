//! `send`: what reaches `curl`, what a caller can steer, the bounds at
//! their edges, a store that fails, and where the key's text can go.

use super::lab::{HOST, KEY, Lab, Ran, Tool, ends, mode_of, run, run_with, uses};
use crate::limits::{KEYS_REQUEST_MAX_BYTES, KEYS_RESPONSE_MAX_BYTES};
use crate::store::Store;
use std::io::Cursor;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

fn send(lab: &Lab, args: &[&str]) -> Ran {
    let mut all = vec!["send"];
    all.extend_from_slice(args);
    run(&lab.ctx(), &all)
}

fn send_body(lab: &Lab, args: &[&str], body: &[u8]) -> Ran {
    let mut all = vec!["send"];
    all.extend_from_slice(args);
    run_with(&lab.ctx(), &all, Cursor::new(body.to_vec()))
}

/// Nothing was asked of a store and nothing reached `curl`.
fn assert_nothing_started(lab: &Lab) {
    assert_eq!(lab.calls(Tool::Curl), 0, "curl was started");
    assert_eq!(lab.calls(Tool::Security), 0, "the keychain was asked");
    assert_eq!(lab.calls(Tool::Secret), 0, "the Secret Service was asked");
}

#[test]
fn sends_the_bound_request_with_the_key_in_its_header_alone() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.answer(200, "application/json", b"{\"ok\":true}");
    let ran = send_body(
        &lab,
        &[
            "mail",
            "POST",
            "/v1/send?to=a%40b.example",
            "--header",
            "Content-Type: application/json",
        ],
        b"{\"a\":\"b\\\\c\"}\n",
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(ran.out, b"{\"ok\":true}");
    assert_eq!(ran.err, "");

    // curl: by the stand-in's path, these arguments, and PATH alone.
    assert_eq!(lab.calls(Tool::Curl), 1);
    let argv = lab.argv(Tool::Curl, 1);
    assert_eq!(argv[..2], ["-q", "--config"]);
    assert!(
        argv.len() == 3
            && argv[2]
                .strip_prefix("/dev/fd/")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n > 2),
        "{argv:?}"
    );
    let env = lab.env(Tool::Curl, 1);
    assert!(
        env.contains(&("PATH".into(), "/usr/bin:/bin".into())),
        "{env:?}"
    );
    for (name, _) in &env {
        assert!(
            ["PATH", "PWD", "SHLVL", "_", "OLDPWD"].contains(&name.as_str()),
            "curl was given {name}"
        );
    }
    // The request, pinned.
    assert_eq!(
        lab.option(1, "url"),
        ["https://api.example.com/v1/send?to=a%40b.example"]
    );
    assert_eq!(lab.option(1, "request"), ["POST"]);
    assert_eq!(lab.option(1, "proto"), ["=https"]);
    assert_eq!(lab.option(1, "proto-redir"), ["=https"]);
    assert_eq!(lab.option(1, "max-redirs"), ["0"]);
    // Through no proxy, whatever curl would find of one.
    assert_eq!(lab.option(1, "proxy"), [""]);
    assert_eq!(lab.option(1, "max-time"), ["30"]);
    assert_eq!(lab.option(1, "max-filesize"), ["4194304"]);
    let config = lab.config(1);
    assert!(
        config.starts_with(
            "url = \"https://api.example.com/v1/send?to=a%40b.example\"\nproxy = \"\"\n"
        ),
        "{config}"
    );
    for flag in ["globoff", "path-as-is", "silent", "show-error"] {
        assert!(
            config.lines().any(|l| l == flag),
            "{flag} is missing: {config}"
        );
    }
    assert_eq!(
        lab.option(1, "header"),
        [
            format!("Authorization: Bearer {KEY}"),
            "Content-Type: application/json".to_owned()
        ]
    );
    // The body, on standard input as it was given, read where the
    // configuration says.
    assert_eq!(lab.option(1, "data-binary"), ["@-"]);
    assert_eq!(lab.body(1), b"{\"a\":\"b\\\\c\"}\n");
    lab.assert_key_in_header_only(1, &format!("Authorization: Bearer {KEY}"));

    // The keychain: asked for the key bound to this host, with HOME alone.
    assert_eq!(
        lab.argv(Tool::Security, 1),
        [
            "find-generic-password",
            "-s",
            "artidir-keys",
            "-a",
            "mail@api.example.com",
            "-w"
        ]
    );
    for (name, value) in lab.env(Tool::Security, 1) {
        match name.as_str() {
            "PATH" => assert_eq!(value, "/usr/bin:/bin:/usr/sbin:/sbin"),
            "HOME" => assert_eq!(value, lab.home.to_string_lossy()),
            "PWD" | "SHLVL" | "_" | "OLDPWD" => {}
            other => panic!("the keychain's tool was given {other}"),
        }
    }

    // The log: the path without its query, and no header, no body.
    let uses = uses(&lab.ctx());
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0]["outcome"], "begun");
    assert_eq!(uses[0]["use"], uses[1]["use"]);
    let u = &uses[1];
    assert_eq!(u["at"], "2027-01-01T00:00:00Z");
    assert_eq!(u["name"], "mail");
    assert_eq!(u["method"], "POST");
    assert_eq!(u["host"], HOST);
    assert_eq!(u["path"], "/v1/send");
    assert_eq!(u["status"], 200);
    assert_eq!(u["sent"], 13);
    assert_eq!(u["received"], 11);
    assert_eq!(u["outcome"], "done");
    assert!(u["why"].is_null() && u["for"].is_null() && u["by"].is_null() && u["run"].is_null());
    let log = std::fs::read_to_string(lab.folder().join("log")).unwrap();
    assert!(
        !log.contains("to=a") && !log.contains("application/json") && !log.contains("\\\"a\\\"")
    );
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_body_is_sent_with_no_type_the_caller_did_not_name() {
    let lab = Lab::new();
    lab.bound("mail");
    let ran = send_body(&lab, &["mail", "PUT", "/v1/x"], b"plain");
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.option(1, "header")[1], "Content-Type:");
    assert_eq!(lab.option(1, "data-binary"), ["@-"]);
    assert_eq!(lab.body(1), b"plain");

    // A GET with nothing on standard input sends no body; a POST from a
    // terminal sends an empty one.
    assert_eq!(send(&lab, &["mail", "GET", "/v1/x"]).code, 0);
    assert!(lab.option(2, "data-binary").is_empty());
    assert!(lab.body(2).is_empty());
    let mut ctx = lab.ctx();
    ctx.stdin_terminal = true;
    let ran = run_with(
        &ctx,
        &["send", "mail", "POST", "/v1/x"],
        Cursor::new(b"never read".to_vec()),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.option(3, "data-binary"), ["@-"]);
    assert!(lab.body(3).is_empty());
}

#[test]
fn json_gives_status_type_and_body_or_base64() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.answer(201, "text/plain; charset=utf-8", "done ✓".as_bytes());
    let ran = send(&lab, &["mail", "GET", "/v1/x", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        ran.json(),
        serde_json::json!({ "status": 201, "type": "text/plain; charset=utf-8", "body": "done ✓" })
    );
    lab.answer(200, "application/octet-stream", &[0xff, 0x00, 0x10]);
    let ran = send(&lab, &["mail", "GET", "/v1/x", "--json"]);
    assert_eq!(ran.json()["base64"], "/wAQ");
    assert_eq!(ran.json()["body"], serde_json::Value::Null);
    assert_eq!(
        crate::commands::base64_for_tests(b"any carnal pleas"),
        "YW55IGNhcm5hbCBwbGVhcw=="
    );
}

#[test]
fn an_answer_that_is_not_2xx_exits_4_and_is_passed_on() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.answer(302, "text/html", b"moved");
    let ran = send(&lab, &["mail", "GET", "/v1/x"]);
    assert_eq!(ran.code, 4);
    assert_eq!(ran.out, b"moved");
    assert!(
        ran.err.contains("api.example.com answered 302 (text/html)"),
        "{}",
        ran.err
    );
    assert_eq!(ends(&lab.ctx())[0]["outcome"], "answered");
}

#[test]
fn an_answer_that_holds_the_key_is_withheld() {
    for mode in ["echo", "echo-type"] {
        let lab = Lab::new();
        lab.bound("mail");
        lab.mode(Tool::Curl, mode);
        let ran = send(&lab, &["mail", "GET", "/v1/x"]);
        assert_eq!(ran.code, 1, "{mode}: {}", ran.err);
        assert!(ran.out.is_empty(), "{mode}: {}", ran.out());
        assert!(
            ran.err.contains("with the key's own text in it"),
            "{}",
            ran.err
        );
        let ran_json = send(&lab, &["mail", "GET", "/v1/x", "--json"]);
        assert_eq!(ran_json.json()["error"]["code"], "answer_held_key");
        let u = &ends(&lab.ctx())[0];
        assert_eq!(u["outcome"], "withheld");
        assert_eq!(u["why"], "answer_held_key");
        lab.assert_no_key(&ran, &[]);
        lab.assert_no_key(&ran_json, &[]);
    }
}

#[test]
fn what_curl_says_of_a_failure_never_holds_the_key() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.mode(Tool::Curl, "fail");
    let ran = send(&lab, &["mail", "GET", "/v1/x", "--json"]);
    assert_eq!(ran.code, 3);
    assert_eq!(ran.json()["error"]["code"], "tls_failed");
    assert!(
        ran.err.contains("SSL certificate problem near …"),
        "{}",
        ran.err
    );
    assert!(ran.err.contains("curl exited 60"), "{}", ran.err);
    assert_eq!(ends(&lab.ctx())[0]["outcome"], "failed");
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_long_or_cut_error_line_never_shows_part_of_the_key() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.mode(Tool::Curl, "status");
    std::fs::write(lab.rec.join("curl.exit"), "60").unwrap();
    // The key past where a line is cut to be shown.
    std::fs::write(
        lab.rec.join("curl.stderr"),
        format!("curl: (60) {} {KEY} tail\n", "x".repeat(190)),
    )
    .unwrap();
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 3);
    assert!(!ran.err.contains("sk-artidir"), "{}", ran.err);
    // The key where the error output's bound cuts it.
    let pad = crate::limits::ERRORS_MAX_BYTES - 20;
    std::fs::write(
        lab.rec.join("curl.stderr"),
        format!("first line\n{}{KEY}{KEY}\n", "y".repeat(pad - 11)),
    )
    .unwrap();
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 3);
    assert!(!ran.err.contains("sk-arti"), "{}", ran.err);
    assert!(ran.err.contains("(first line)"), "{}", ran.err);
}

#[test]
fn curl_s_exit_codes_say_what_happened() {
    for (exit, code) in [
        (6, "unreachable"),
        (7, "unreachable"),
        (28, "timed_out"),
        (63, "too_large"),
        (35, "tls_failed"),
        (60, "tls_failed"),
        // A TLS connection that failed to shut down did so after its request.
        (80, "curl_failed"),
        (2, "curl_failed"),
    ] {
        let lab = Lab::new();
        lab.bound("mail");
        lab.mode(Tool::Curl, "status");
        std::fs::write(lab.rec.join("curl.exit"), exit.to_string()).unwrap();
        std::fs::write(lab.rec.join("curl.stderr"), "curl: (n) said this\n").unwrap();
        let ran = send(&lab, &["mail", "GET", "/v1/x", "--json"]);
        assert_eq!(ran.code, 3, "{exit}");
        assert_eq!(ran.json()["error"]["code"], code, "{exit}");
    }
}

#[test]
fn a_host_the_caller_expects_that_is_not_the_bound_one_sends_nothing() {
    let lab = Lab::new();
    lab.bound("mail");
    let ran = send(&lab, &["mail", "GET", "/v1/x", "--host", "evil.example"]);
    assert_eq!(ran.code, 1);
    assert!(
        ran.err
            .contains("mail is bound to api.example.com, not to evil.example"),
        "{}",
        ran.err
    );
    assert_nothing_started(&lab);
    let u = &uses(&lab.ctx())[0];
    assert_eq!(
        (u["outcome"].as_str(), u["why"].as_str()),
        (Some("refused"), Some("host_differs"))
    );
    // The bound host itself is sent to.
    assert_eq!(
        send(&lab, &["mail", "GET", "/v1/x", "--host", HOST]).code,
        0
    );
}

#[test]
fn a_path_that_could_steer_the_request_is_refused_before_anything_starts() {
    let lab = Lab::new();
    lab.bound("mail");
    for path in [
        "",
        "v1/x",
        "//evil.example/x",
        "///x",
        "/a/../b",
        "/..",
        "/a/.",
        "/%2e%2e/b",
        "/%2E%2e/b",
        "/.%2E/b",
        "/%2e/b",
        "/a/./b",
        "/a#frag",
        "/a?b#c",
        "/a\\b",
        "/a\nb",
        "/a\rb",
        "/a\tb",
        "/a\u{0}b",
        "/a b",
        "/\u{ff20}evil.example",
        "/caf\u{e9}",
        "/a%zz",
        "/a%2",
        "/a%",
        "/a{1,2}",
        "/a[1-2]",
        "/a\"b",
        "/a<b",
        "/a|b",
        "/a^b",
        "/a`b",
        "/\u{202e}x",
    ] {
        let ran = send(&lab, &["mail", "GET", path]);
        assert_eq!(ran.code, 2, "{path:?} was taken: {}", ran.err);
    }
    assert_nothing_started(&lab);
    assert!(uses(&lab.ctx()).is_empty());

    // What stays a path of the bound host is sent as it is.
    for (n, path) in [
        "/@evil.example",
        "/a%2Fb/%2e%2ex",
        "/a?next=//evil.example/../x",
        "/:x@y/;p=1",
    ]
    .iter()
    .enumerate()
    {
        let ran = send(&lab, &["mail", "GET", path]);
        assert_eq!(ran.code, 0, "{path}: {}", ran.err);
        assert_eq!(
            lab.option(n + 1, "url"),
            [format!("https://api.example.com{path}")]
        );
    }
}

#[test]
fn a_header_that_could_carry_or_steer_is_refused() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.bind(
        "api",
        HOST,
        "X-Api-Key: {}",
        &["X-Request-Id"],
        Store::Keychain,
    );
    lab.keep(&format!("api@{HOST}"), KEY);
    let refused = [
        ("mail", "Authorization: Bearer forged"),
        ("mail", "authorization: Bearer forged"),
        ("mail", "AUTHORIZATION: Bearer forged"),
        ("api", "x-api-key: forged"),
        ("api", "X-API-KEY: forged"),
        ("mail", "Host: evil.example"),
        ("mail", "Content-Length: 1"),
        ("mail", "Transfer-Encoding: chunked"),
        ("mail", "Proxy-Authorization: x"),
        ("mail", "X-Forwarded-Host: evil.example"),
        ("mail", "Cookie: a=b"),
        ("mail", "X-Request-Id: 1"),
    ];
    for (name, header) in refused {
        let ran = send(&lab, &[name, "GET", "/x", "--header", header, "--json"]);
        assert_eq!(ran.code, 1, "{header} was taken: {}", ran.err);
        assert_eq!(ran.json()["error"]["code"], "header_refused", "{header}");
    }
    let malformed = [
        "X-Trace: a\r\nAuthorization: Bearer forged",
        "X-Trace: a\nHost: evil.example",
        "X-T\nrace: a",
        "X-Trace\r: a",
        " Accept: a",
        "Accept : a",
        "Accept",
        ": a",
        "X-Trace: caf\u{e9}",
        "X-Trace: a\u{0}b",
    ];
    for header in malformed {
        let ran = send(&lab, &["mail", "GET", "/x", "--header", header]);
        assert_eq!(ran.code, 2, "{header:?} was taken: {}", ran.err);
    }
    let twice = send(
        &lab,
        &[
            "mail",
            "GET",
            "/x",
            "--header",
            "Accept: a",
            "--header",
            "accept: b",
        ],
    );
    assert_eq!(twice.code, 2);
    assert_nothing_started(&lab);

    // Content-Type, Accept, and what the binding allows, in any case.
    let ran = send(
        &lab,
        &[
            "api",
            "GET",
            "/x",
            "--header",
            "accept: text/plain",
            "--header",
            "x-request-id: 7",
            "--header",
            "CONTENT-TYPE: a/b",
        ],
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        lab.option(1, "header"),
        [
            format!("X-Api-Key: {KEY}"),
            "accept: text/plain".into(),
            "x-request-id: 7".into(),
            "CONTENT-TYPE: a/b".into()
        ]
    );
}

#[test]
fn a_method_outside_the_list_is_refused() {
    let lab = Lab::new();
    lab.bound("mail");
    for method in [
        "TRACE", "CONNECT", "HEAD", "OPTIONS", "get", "Post", "GET ", "GET\r\n", "",
    ] {
        let ran = send(&lab, &["mail", method, "/x"]);
        assert_eq!(ran.code, 2, "{method:?} was taken");
    }
    assert_nothing_started(&lab);
}

#[test]
fn a_body_at_its_bound_is_sent_and_one_byte_past_it_is_not() {
    let lab = Lab::new();
    lab.bound("mail");
    let max = usize::try_from(KEYS_REQUEST_MAX_BYTES).unwrap();
    let ran = send_body(&lab, &["mail", "POST", "/x"], &vec![b'a'; max]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.body(1).len(), max);

    let ran = send_body(
        &lab,
        &["mail", "POST", "/x", "--json"],
        &vec![b'a'; max + 1],
    );
    assert_eq!(ran.code, 1);
    assert_eq!(ran.json()["error"]["code"], "body_too_large");
    assert_eq!(lab.calls(Tool::Curl), 1);
    assert_eq!(
        lab.calls(Tool::Security),
        1,
        "the key was read for a body never sent"
    );

    // A body is bytes: a zero byte is one of them.
    let ran = send_body(&lab, &["mail", "POST", "/x", "--json"], b"a\0b");
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.body(2), b"a\0b");
}

#[test]
fn a_body_that_never_ends_sends_nothing() {
    let lab = Lab::new();
    lab.bound("mail");
    let mut ctx = lab.ctx();
    ctx.send_within = Duration::from_secs(1);
    let (reader, writer) = std::io::pipe().unwrap();
    let started = Instant::now();
    let ran = run_with(&ctx, &["send", "mail", "POST", "/x", "--json"], reader);
    drop(writer);
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(ran.code, 1);
    assert_eq!(ran.json()["error"]["code"], "body_timed_out");
    assert_nothing_started(&lab);
}

#[test]
fn an_answer_at_its_bound_is_passed_on_and_one_byte_past_it_is_not() {
    let lab = Lab::new();
    lab.bound("mail");
    let max = usize::try_from(KEYS_RESPONSE_MAX_BYTES).unwrap();
    lab.answer(200, "text/plain", &vec![b'z'; max]);
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(ran.out.len(), max);

    lab.answer(200, "text/plain", &vec![b'z'; max + 1]);
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3);
    assert_eq!(ran.json()["error"]["code"], "too_large");
    assert!(!ran.out().contains("zzz"));
    let u = &ends(&lab.ctx())[1];
    assert_eq!(
        (u["outcome"].as_str(), u["received"].as_u64()),
        (Some("too_large"), Some(0))
    );
}

#[test]
fn an_answer_that_never_ends_is_cut_and_leaves_no_process() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.mode(Tool::Curl, "flood");
    let started = Instant::now();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3);
    assert_eq!(ran.json()["error"]["code"], "too_large");
    assert!(started.elapsed() < Duration::from_secs(8));
    assert_eq!(lab.groups_left(), Vec::<i32>::new());
}

#[test]
fn a_request_past_its_time_is_ended_with_its_whole_group() {
    for mode in ["trickle", "hang", "hang-child"] {
        let lab = Lab::new();
        lab.bound("mail");
        lab.mode(Tool::Curl, mode);
        let mut ctx = lab.ctx();
        ctx.send_within = Duration::from_secs(1);
        let started = Instant::now();
        let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
        assert_eq!(ran.code, 3, "{mode}");
        assert_eq!(ran.json()["error"]["code"], "timed_out", "{mode}");
        assert!(started.elapsed() < Duration::from_secs(8), "{mode}");
        assert_eq!(
            lab.groups_left(),
            Vec::<i32>::new(),
            "{mode} left a process"
        );
        assert_eq!(ends(&ctx)[0]["outcome"], "timed_out");
    }
}

#[test]
fn a_curl_that_could_not_start_has_a_code_that_says_nothing_was_sent() {
    let lab = Lab::new();
    lab.bound("mail");
    let mut ctx = lab.ctx();
    ctx.lab.curl = Some(lab.bin.join("no-curl"));
    let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3, "{}", ran.out());
    assert_eq!(ran.json()["error"]["code"], "curl_not_started");
    let end = &ends(&ctx)[0];
    assert_eq!(end["outcome"], "failed");
    assert_eq!(end["why"], "curl_not_started");
}

#[test]
fn curl_that_writes_nothing_is_a_failure() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.mode(Tool::Curl, "nothing");
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3);
    assert_eq!(ran.json()["error"]["code"], "curl_failed");
}

#[test]
fn a_keychain_that_does_not_give_the_key_says_so_and_sends_nothing() {
    let cases: [(&str, &str, &str); 6] = [
        (
            "locked",
            "store_failed",
            "exited 36: security: SecKeychainSearchCopyNext: User interaction is not allowed.",
        ),
        ("refuse", "store_failed", "exited 51"),
        ("empty", "key_invalid", "gave no key artidir-keys can send"),
        ("spaced", "key_invalid", "gave no key artidir-keys can send"),
        ("flood", "store_failed", "wrote more than a key"),
        ("hang", "store_failed", "did not answer in time"),
    ];
    for (mode, code, words) in cases {
        let lab = Lab::new();
        lab.bound("mail");
        lab.mode(Tool::Security, mode);
        let mut ctx = lab.ctx();
        // Only the tool that never answers waits out a short limit: one
        // that answers at once can take longer than it to start on a
        // loaded machine, and would be ended as one that hangs.
        if mode == "hang" {
            ctx.tool_within = Duration::from_secs(1);
        }
        let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
        assert_eq!(ran.code, 3, "{mode}");
        assert_eq!(ran.json()["error"]["code"], code, "{mode}");
        assert!(ran.err.contains(words), "{mode}: {}", ran.err);
        assert_eq!(lab.calls(Tool::Curl), 0, "{mode}: curl was started");
        assert_eq!(
            lab.groups_left(),
            Vec::<i32>::new(),
            "{mode} left a process"
        );
        let u = &uses(&ctx)[0];
        assert_eq!(
            (u["outcome"].as_str(), u["why"].as_str()),
            (Some("failed"), Some(code))
        );
        lab.assert_no_key(&ran, &[]);
    }
}

#[test]
fn a_missing_tool_or_a_missing_item_is_not_an_absence_of_the_key() {
    let lab = Lab::new();
    lab.bind(
        "mail",
        HOST,
        "Authorization: Bearer {}",
        &[],
        Store::Keychain,
    );
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3);
    assert_eq!(ran.json()["error"]["code"], "no_key_in_store");
    assert!(
        ran.err.contains("the Keychain holds no key for mail"),
        "{}",
        ran.err
    );

    let mut ctx = lab.ctx();
    ctx.lab.security = Some(lab.bin.join("missing"));
    let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3);
    assert_eq!(ran.json()["error"]["code"], "store_failed");
    assert!(ran.err.contains("its tool is not at"), "{}", ran.err);
    assert_eq!(lab.calls(Tool::Curl), 0);
}

#[test]
fn the_secret_service_is_asked_as_libsecret_s_tool_takes_it() {
    let lab = Lab::new();
    lab.bind(
        "mail",
        HOST,
        "Authorization: Bearer {}",
        &[],
        Store::SecretService,
    );
    let env = crate::context::SystemEnv {
        home: Some(lab.home.clone().into_os_string()),
        bus: Some("unix:path=/run/user/1/bus".into()),
        runtime: Some("/run/user/1".into()),
        ..Default::default()
    };
    let mut ctx = crate::context::Context::system(env, lab.ctx().uid).unwrap();
    ctx.lab.curl = Some(lab.bin.join("curl"));
    ctx.lab.secret_tool = Some(lab.bin.join("secret-tool"));
    ctx.lab.security = Some(lab.bin.join("security"));

    // Not found, or not unlocked: exits 1 and says nothing.
    let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(
        ran.json()["error"]["code"],
        "store_gave_nothing",
        "{}",
        ran.err
    );
    // Found: printed with no line break.
    lab.keep(&format!("mail@{HOST}"), KEY);
    let ran = run(&ctx, &["send", "mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        lab.argv(Tool::Secret, 2),
        [
            "lookup",
            "service",
            "artidir-keys",
            "account",
            "mail@api.example.com"
        ]
    );
    let env = lab.env(Tool::Secret, 2);
    for (name, value) in &env {
        match name.as_str() {
            "PATH" => assert_eq!(value, "/usr/bin:/bin:/usr/sbin:/sbin"),
            "DBUS_SESSION_BUS_ADDRESS" => assert_eq!(value, "unix:path=/run/user/1/bus"),
            "XDG_RUNTIME_DIR" => assert_eq!(value, "/run/user/1"),
            "PWD" | "SHLVL" | "_" | "OLDPWD" => {}
            other => panic!("the Secret Service's tool was given {other}"),
        }
    }
    lab.assert_key_in_header_only(1, &format!("Authorization: Bearer {KEY}"));
    // An error: exits 1 and names it.
    for (mode, words) in [
        ("nobus", "Cannot autolaunch D-Bus"),
        ("locked", "locked object"),
    ] {
        lab.mode(Tool::Secret, mode);
        let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
        assert_eq!(ran.json()["error"]["code"], "store_failed", "{mode}");
        assert!(ran.err.contains(words), "{mode}: {}", ran.err);
    }
    lab.mode(Tool::Secret, "empty");
    let ran = run(&ctx, &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "key_invalid");
    assert_eq!(lab.calls(Tool::Curl), 1);
    assert_eq!(lab.calls(Tool::Security), 0);
}

#[test]
fn the_keys_file_is_read_only_when_it_is_its_owner_s_alone_and_plain() {
    let lab = Lab::new();
    lab.bind("mail", HOST, "Authorization: Bearer {}", &[], Store::File);
    let keys = lab.folder().join("keys");
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "no_key_in_store");

    std::fs::write(
        &keys,
        format!("# head\nother@{HOST} sk-other\nmail@{HOST} {KEY}\n"),
    )
    .unwrap();
    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o600)).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    lab.assert_key_in_header_only(1, &format!("Authorization: Bearer {KEY}"));
    lab.assert_no_key(&ran, &[&keys]);

    std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o640)).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");
    assert!(
        ran.err
            .contains("may be read or written by others than its owner"),
        "{}",
        ran.err
    );

    std::fs::remove_file(&keys).unwrap();
    let elsewhere = lab.root.join("elsewhere");
    std::fs::write(&elsewhere, format!("mail@{HOST} {KEY}\n")).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &keys).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");
    assert!(ran.err.contains("is a link"), "{}", ran.err);

    std::fs::remove_file(&keys).unwrap();
    std::fs::create_dir(&keys).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");
    assert!(ran.err.contains("is not a plain file"), "{}", ran.err);

    std::fs::remove_dir(&keys).unwrap();
    make_fifo(&keys);
    let started = Instant::now();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a pipe was waited on"
    );
    assert_eq!(lab.calls(Tool::Curl), 1);
}

pub(super) fn make_fifo(path: &std::path::Path) {
    let made = std::process::Command::new("/usr/bin/mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success());
}

#[test]
fn the_bindings_are_read_only_when_they_are_their_owner_s_alone_and_plain() {
    let lab = Lab::new();
    lab.bound("mail");
    let file = lab.folder().join("bindings.json");
    let good = std::fs::read(&file).unwrap();

    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 1);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");

    std::fs::remove_file(&file).unwrap();
    let elsewhere = lab.root.join("bindings.json");
    std::fs::write(&elsewhere, &good).unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");
    assert!(ran.err.contains("is a link"), "{}", ran.err);

    std::fs::remove_file(&file).unwrap();
    make_fifo(&file);
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "file_invalid");
    assert!(ran.err.contains("is not a plain file"), "{}", ran.err);
    assert_nothing_started(&lab);
}

#[test]
fn the_folder_is_used_only_when_it_is_its_owner_s_alone() {
    let lab = Lab::new();
    lab.bound("mail");
    let folder = lab.folder();
    assert_eq!(mode_of(&folder), 0o700);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o750)).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "folder_invalid");
    assert!(ran.err.contains("chmod 700"), "{}", ran.err);

    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    let moved = lab.root.join("moved");
    std::fs::rename(&folder, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &folder).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "folder_invalid");
    assert!(
        ran.err.contains("a link or a file has its name"),
        "{}",
        ran.err
    );
    assert_nothing_started(&lab);
}

#[test]
fn a_binding_not_as_artidir_keys_writes_one_sends_nothing() {
    for (edit, words) in [
        (r#""header": "Host: {}""#, "the key cannot be sent in Host"),
        (r#""header": "Authorization: {} {}""#, "once"),
        (r#""host": "*.example.com""#, "its host is not a host"),
        (
            r#""host": "api.example.com:8443""#,
            "its host is not a host",
        ),
        (
            r#""store": "elsewhere""#,
            "its store is not one artidir-keys knows",
        ),
        (r#""allow": ["Host"]"#, "a caller may not be let set Host"),
        (
            r#""allow": ["Authorization"]"#,
            "the header the key is sent in",
        ),
    ] {
        let lab = Lab::new();
        lab.bound("mail");
        let file = lab.folder().join("bindings.json");
        let text = std::fs::read_to_string(&file).unwrap();
        let key = edit.split(':').next().unwrap();
        let line = text
            .lines()
            .find(|l| l.trim_start().starts_with(key))
            .unwrap();
        let indent = &line[..line.len() - line.trim_start().len()];
        let comma = if line.ends_with(',') { "," } else { "" };
        std::fs::write(&file, text.replace(line, &format!("{indent}{edit}{comma}"))).unwrap();
        let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
        assert_eq!(ran.code, 1, "{edit}");
        assert_eq!(ran.json()["error"]["code"], "binding_invalid", "{edit}");
        assert!(ran.err.contains(words), "{edit}: {}", ran.err);
        assert_nothing_started(&lab);
        let listed = run(&lab.ctx(), &["list", "--json"]).json();
        assert_eq!(listed["unusable"][0]["name"], "mail", "{edit}");
    }
    // A name bound twice is used for neither.
    let lab = Lab::new();
    lab.bound("mail");
    lab.bind(
        "mail",
        "other.example",
        "Authorization: Bearer {}",
        &[],
        Store::Keychain,
    );
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "binding_invalid");
    assert!(ran.err.contains("bound twice"), "{}", ran.err);
    assert_nothing_started(&lab);
}

#[test]
fn the_binding_read_at_send_is_the_one_used() {
    let lab = Lab::new();
    lab.bound("mail");
    let file = lab.folder().join("bindings.json");
    let swapped = std::fs::read_to_string(&file)
        .unwrap()
        .replace(HOST, "evil.example");
    std::fs::write(lab.rec.join("swap.json"), swapped).unwrap();
    std::fs::write(lab.rec.join("swap.path"), file.to_string_lossy().as_bytes()).unwrap();
    lab.mode(Tool::Security, "swap");

    // The bindings change while the keychain is asked: the request still
    // goes where the binding read first says.
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.option(1, "url"), ["https://api.example.com/x"]);
    assert_eq!(uses(&lab.ctx())[0]["host"], HOST);
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("evil.example")
    );

    // And the changed binding can name no key for its new host: the key is
    // kept under the host it was bound to.
    lab.mode(Tool::Security, "");
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "no_key_in_store");
    assert_eq!(lab.calls(Tool::Curl), 1);
}

#[test]
fn root_runs_no_command_but_version() {
    let lab = Lab::new();
    let mut ctx = lab.ctx();
    ctx.uid = 0;
    ctx.stdin_terminal = true;
    for args in [
        &["add", "mail", "--host", HOST][..],
        &["list"],
        &["list", "--json"],
        &["remove", "mail"],
        &["send", "mail", "GET", "/x"],
        &["send", "mail", "GET", "/x", "--json"],
        &["log"],
        &["nonsense"],
    ] {
        let ran = run(&ctx, args);
        assert_eq!(ran.code, 1, "{args:?}");
        assert!(
            ran.err.contains("artidir-keys does not run as root"),
            "{args:?}: {}",
            ran.err
        );
        if args.contains(&"--json") {
            assert_eq!(ran.json()["error"]["code"], "root");
        }
    }
    assert_nothing_started(&lab);
    assert!(!ctx.folder.exists(), "root made the folder");
    let ran = run(&ctx, &["version"]);
    assert_eq!(ran.code, 0);
    assert!(ran.out().starts_with("artidir-keys "));
}

#[test]
fn who_a_call_is_for_is_logged_and_grants_nothing() {
    let lab = Lab::new();
    lab.bound("mail");
    let env = crate::context::SystemEnv {
        home: Some(lab.home.clone().into_os_string()),
        by: Some("agent:digest".into()),
        run: Some("2027-01-01T00-00-00Z-1a2b".into()),
        ..Default::default()
    };
    let mut ctx = crate::context::Context::system(env, lab.ctx().uid).unwrap();
    ctx.lab.curl = Some(lab.bin.join("curl"));
    ctx.lab.security = Some(lab.bin.join("security"));
    let ran = run(
        &ctx,
        &["send", "mail", "GET", "/x", "--for", "apps/mail/app.html"],
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let u = &uses(&ctx)[0];
    assert_eq!(u["for"], "apps/mail/app.html");
    assert_eq!(u["by"], "agent:digest");
    assert_eq!(u["run"], "2027-01-01T00-00-00Z-1a2b");

    // A declaration that is not text of its bound is not recorded.
    let env = crate::context::SystemEnv {
        home: Some(lab.home.clone().into_os_string()),
        by: Some("a\nforged line".into()),
        run: Some("x".repeat(300).into()),
        ..Default::default()
    };
    let other = crate::context::Context::system(env, 1).unwrap();
    assert_eq!(other.who, crate::context::Who::default());
    let ran = run(&ctx, &["send", "mail", "GET", "/x", "--for", "a\u{1b}[2J"]);
    assert_eq!(ran.code, 2);
    // It changes nothing of where the request goes or which key it holds.
    assert_eq!(lab.option(1, "url"), ["https://api.example.com/x"]);
}

#[test]
fn every_failure_s_words_and_files_leave_the_key_out() {
    let lab = Lab::new();
    lab.bound("mail");
    let mut ran_all = Vec::new();
    for mode in ["fail", "echo", "echo-type", "nothing", "flood"] {
        lab.mode(Tool::Curl, mode);
        ran_all.push(send(&lab, &["mail", "GET", "/x"]));
        ran_all.push(send(&lab, &["mail", "GET", "/x", "--json"]));
    }
    for ran in &ran_all {
        lab.assert_no_key(ran, &[]);
    }
    for n in 1..=lab.calls(Tool::Curl) {
        assert!(!lab.argv(Tool::Curl, n).concat().contains(KEY));
        assert!(
            !lab.env(Tool::Curl, n)
                .iter()
                .any(|(k, v)| k.contains(KEY) || v.contains(KEY))
        );
    }
    // No file of the program's but the bindings and the log, and no
    // scratch file left beside them.
    let mut names: Vec<String> = std::fs::read_dir(lab.folder())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, [".log.lock", "bindings.json", "log"]);
}

/// The key's type prints nowhere: it has no `Debug` and no `Display`, so
/// neither a message nor a panic can hold it. This does not compile if
/// either is ever given to it.
#[test]
fn a_secret_cannot_be_printed() {
    trait PrintsIfDebug<A> {
        fn which() -> &'static str {
            "none"
        }
    }
    impl<T: ?Sized> PrintsIfDebug<()> for T {}
    #[allow(dead_code)]
    struct IsDebug;
    impl<T: ?Sized + std::fmt::Debug> PrintsIfDebug<IsDebug> for T {}
    trait PrintsIfDisplay<A> {
        fn which() -> &'static str {
            "none"
        }
    }
    impl<T: ?Sized> PrintsIfDisplay<()> for T {}
    #[allow(dead_code)]
    struct IsDisplay;
    impl<T: ?Sized + std::fmt::Display> PrintsIfDisplay<IsDisplay> for T {}
    assert_eq!(<crate::secret::Secret as PrintsIfDebug<_>>::which(), "none");
    assert_eq!(
        <crate::secret::Secret as PrintsIfDisplay<_>>::which(),
        "none"
    );
}

#[test]
fn a_use_is_logged_before_curl_starts() {
    let lab = Lab::new();
    lab.bound("mail");
    std::fs::write(
        lab.rec.join("log.path"),
        lab.folder().join("log").as_os_str().as_encoded_bytes(),
    )
    .unwrap();
    let ran = send(&lab, &["mail", "POST", "/v1/x?q=1"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let at_start = std::fs::read_to_string(lab.rec.join("curl.log.1"))
        .expect("the log held no line when curl started");
    let begun: serde_json::Value = serde_json::from_str(at_start.lines().last().unwrap()).unwrap();
    assert_eq!(begun["outcome"], "begun", "{begun}");
    assert_eq!(begun["name"], "mail");
    assert_eq!(begun["path"], "/v1/x");
    assert_eq!(begun["status"], serde_json::Value::Null);
    assert!(
        begun["use"].as_str().is_some_and(|u| u.len() == 16),
        "{begun}"
    );
    let uses = uses(&lab.ctx());
    assert_eq!(uses.len(), 2, "{uses:?}");
    assert_eq!(uses[0], begun);
    assert_eq!(uses[1]["use"], begun["use"]);
    assert_eq!(uses[1]["outcome"], "done");
    assert_eq!(uses[1]["status"], 200);
}

#[test]
fn nothing_is_sent_when_its_use_cannot_be_logged() {
    let lab = Lab::new();
    lab.bound("mail");
    let elsewhere = lab.root.join("elsewhere");
    std::fs::write(&elsewhere, "").unwrap();
    std::os::unix::fs::symlink(&elsewhere, lab.folder().join("log")).unwrap();
    let ran = send(&lab, &["mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert_eq!(ran.json()["error"]["code"], "log_failed");
    assert!(ran.err.contains("nothing was sent"), "{}", ran.err);
    assert_eq!(
        lab.calls(Tool::Curl),
        0,
        "a use that was not logged was sent"
    );
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"");
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_log_another_use_holds_is_waited_for_within_a_bound_and_nothing_is_sent() {
    let lab = Lab::new();
    lab.bound("mail");
    let lock = std::os::unix::fs::OpenOptionsExt::mode(
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true),
        0o600,
    )
    .open(lab.folder().join(".log.lock"))
    .unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    let ctx = lab.ctx();
    let (tx, rx) = std::sync::mpsc::channel();
    let started = Instant::now();
    std::thread::spawn(move || {
        let _ = tx.send(run(&ctx, &["send", "mail", "GET", "/x", "--json"]));
    });
    let ran = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("send waited for the log's lock without end");
    let waited = started.elapsed();
    assert!(
        waited >= crate::log::WAIT - Duration::from_millis(100) && waited < Duration::from_secs(15),
        "{waited:?}"
    );
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert_eq!(ran.json()["error"]["code"], "log_failed");
    assert!(ran.err.contains("nothing was sent"), "{}", ran.err);
    assert!(ran.err.contains("held by another use"), "{}", ran.err);
    assert_eq!(
        lab.calls(Tool::Curl),
        0,
        "a use that was not logged was sent"
    );
    drop(lock);
}

#[test]
fn no_binding_lets_a_caller_say_how_an_answer_is_encoded_or_cut() {
    let lab = Lab::new();
    for name in ["Accept-Encoding", "range", "If-Range", "accept-charset"] {
        let mut ctx = lab.ctx();
        ctx.stdin_terminal = true;
        let ran = run(
            &ctx,
            &["add", "mail", "--host", HOST, "--allow-header", name],
        );
        assert_eq!(ran.code, 2, "{name}: {}", ran.err);
        assert_eq!(lab.calls(Tool::Security), 0);
    }
    // A binding another hand wrote that allows one is not used.
    lab.bind(
        "mail",
        HOST,
        "Authorization: Bearer {}",
        &["Accept-Encoding"],
        Store::Keychain,
    );
    lab.keep(&format!("mail@{HOST}"), KEY);
    let ran = send(
        &lab,
        &["mail", "GET", "/x", "--header", "Accept-Encoding: gzip"],
    );
    assert_eq!(ran.code, 1, "{}", ran.err);
    assert_nothing_started(&lab);
}

#[test]
fn a_secret_service_that_answers_nothing_is_not_taken_for_a_missing_key() {
    // libsecret's tool exits 1 and says nothing when no item matches, and
    // also when the user dismissed the keyring's unlock: which, it does
    // not tell.
    let lab = Lab::new();
    lab.bind(
        "mail",
        HOST,
        "Authorization: Bearer {}",
        &[],
        Store::SecretService,
    );
    let ran = run(&lab.linux_ctx(), &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(ran.code, 3, "{}", ran.err);
    let words = ran.json()["error"]["message"].as_str().unwrap().to_owned();
    assert!(words.contains("locked"), "{words}");
    assert!(!words.contains("remove it and add it again"), "{words}");
    assert_eq!(lab.calls(Tool::Curl), 0);
}

#[test]
fn a_long_type_beside_a_body_at_its_bound_is_passed_on() {
    let lab = Lab::new();
    lab.bound("mail");
    let max = usize::try_from(KEYS_RESPONSE_MAX_BYTES).unwrap();
    let kind = format!("application/x-{}", "a".repeat(2000));
    lab.answer(200, &kind, &vec![b'z'; max]);
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(ran.out.len(), max);
}

#[test]
fn a_body_is_all_where_curl_reads_it_before_curl_starts_and_has_no_name() {
    let lab = Lab::new();
    lab.bound("mail");
    std::fs::write(
        lab.rec.join("folder.path"),
        lab.folder().to_string_lossy().as_bytes(),
    )
    .unwrap();
    let max = usize::try_from(KEYS_REQUEST_MAX_BYTES).unwrap();
    let large: Vec<u8> = (0..max).map(|i| (i % 253) as u8).collect();
    // A body a pipe holds is in one; one it does not is in a file of the
    // folder's whose name is gone before curl starts; none is /dev/null.
    // Pipes of 64 KiB, as a Mac's, whatever this system's page size.
    super::PIPE_ROOM.with(|room| room.set(Some(65_536)));
    for (n, body, given) in [
        (1, &b"{\"a\":1}"[..], "pipe"),
        (2, &large[..], "file"),
        (3, &b""[..], "other"),
    ] {
        let ran = send_body(&lab, &["mail", "POST", "/x"], body);
        assert_eq!(ran.code, 0, "{}", ran.err);
        let stdin = std::fs::read_to_string(lab.rec.join(format!("curl.stdin.{n}"))).unwrap();
        assert_eq!(stdin.trim(), given, "a body of {} bytes", body.len());
        assert!(lab.body(n) == body, "the body curl read, of {}", body.len());
        let listed = std::fs::read_to_string(lab.rec.join(format!("curl.folder.{n}"))).unwrap();
        assert!(!listed.contains(".body."), "{listed}");
    }
    for entry in std::fs::read_dir(lab.folder()).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(!name.to_string_lossy().starts_with(".body."), "{name:?}");
    }
}

#[test]
fn a_name_a_stopped_program_left_for_a_body_is_taken_away_once_old() {
    let lab = Lab::new();
    lab.bound("mail");
    let old = std::time::SystemTime::now() - Duration::from_secs(120);
    let make = |name: &str, bytes: &[u8], when: Option<std::time::SystemTime>| {
        let path = lab.folder().join(name);
        std::fs::write(&path, bytes).unwrap();
        if let Some(when) = when {
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
    };
    make(".body.0123456789abcdef", b"", Some(old));
    // One a send may be making now, and one that is not the program's.
    make(".body.fedcba9876543210", b"", None);
    make(".body.00000000000000ff", b"not empty", Some(old));
    // Any send takes them away, one with no body as well.
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let left = |name: &str| lab.folder().join(name).exists();
    assert!(!left(".body.0123456789abcdef"));
    assert!(left(".body.fedcba9876543210"));
    assert!(left(".body.00000000000000ff"));
}

/// Sends a body no pipe holds, with `between` done to its file between
/// making it and opening it again; within ten seconds, or `None`. A send
/// that waits longer is left waiting on its thread until the test binary
/// ends, and the lab is removed as the test fails.
fn send_through(lab: &Lab, between: fn(&std::path::Path)) -> Option<Ran> {
    let ctx = lab.ctx();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        super::BETWEEN.with(|b| b.set(Some(between)));
        super::PIPE_ROOM.with(|room| room.set(Some(65_536)));
        let ran = run_with(
            &ctx,
            &["send", "mail", "POST", "/x", "--json"],
            Cursor::new(vec![b'b'; 100_000]),
        );
        let _ = tx.send(ran);
    });
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

#[test]
fn a_body_s_file_that_keeps_a_name_is_refused_and_holds_nothing() {
    // As a file system that keeps a removed file under a name of its own
    // while it is open does, or another program linking it.
    let lab = Lab::new();
    lab.bound("mail");
    let ran = send_through(&lab, |path| {
        std::fs::hard_link(path, path.with_file_name(".kept")).unwrap();
    })
    .expect("the send never ended");
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert_eq!(
        ran.json()["error"]["code"],
        "file_unwritable",
        "{}",
        ran.err
    );
    assert!(!lab.rec.join("curl.calls").exists(), "curl was started");
    let kept = std::fs::read(lab.folder().join(".kept")).unwrap();
    assert!(
        kept.is_empty(),
        "{} bytes of the body under a name",
        kept.len()
    );
}

#[test]
fn a_pipe_put_at_the_body_s_name_is_refused_without_waiting_on_it() {
    let lab = Lab::new();
    lab.bound("mail");
    let ran = send_through(&lab, |path| {
        std::fs::remove_file(path).unwrap();
        let made = std::process::Command::new("/usr/bin/mkfifo")
            .arg(path)
            .status()
            .unwrap();
        assert!(made.success());
    })
    .expect("the send waited on the pipe");
    assert_eq!(ran.code, 3, "{}", ran.err);
    assert_eq!(
        ran.json()["error"]["code"],
        "file_unwritable",
        "{}",
        ran.err
    );
    assert!(!lab.rec.join("curl.calls").exists(), "curl was started");
}

/// A key bound with everything at its bound, and each byte that may be
/// one curl's configuration escapes; and the arguments of the largest
/// request a caller may send with it, by `method`.
fn largest(lab: &Lab, method: &str) -> Vec<String> {
    use crate::limits::{ALLOW_MAX, HEADER_VALUE_MAX_BYTES, KEY_MAX_BYTES, PATH_MAX_BYTES};
    let host = format!(
        "{}.{}.{}.{}",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(61)
    );
    let quotes = |n: usize| "\"".repeat(n);
    let named: Vec<String> = (0..ALLOW_MAX).map(|i| format!("X-{i:0>62}")).collect();
    let allow: Vec<&str> = named.iter().map(String::as_str).collect();
    let form = format!(
        "{}: {}{{}}",
        "K".repeat(64),
        quotes(HEADER_VALUE_MAX_BYTES - 2)
    );
    lab.bind("mail", &host, &form, &allow, Store::Keychain);
    lab.keep(&format!("mail@{host}"), &quotes(KEY_MAX_BYTES));
    let mut args: Vec<String> = vec![
        "mail".into(),
        method.into(),
        format!("/{}", "a".repeat(PATH_MAX_BYTES - 1)),
        "--json".into(),
    ];
    for name in ["Content-Type", "Accept"].into_iter().chain(allow) {
        args.push("--header".into());
        args.push(format!("{name}: {}", quotes(HEADER_VALUE_MAX_BYTES)));
    }
    args
}

#[test]
fn the_largest_request_the_bounds_allow_fits_a_pipe_of_64_kib() {
    // What a Mac's pipe holds, and a Linux pipe's by default: a request at
    // every bound fits it, so none is refused for its size.
    for method in crate::grammar::METHODS {
        let lab = Lab::new();
        let args = largest(&lab, method);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let ran = send_body(&lab, &args, b"x");
        assert_eq!(ran.code, 0, "{method}: {}", ran.err);
        let config = lab.config(1);
        assert!(
            (60_000..=65_536).contains(&config.len()),
            "{method}: {} bytes",
            config.len()
        );
        assert!(config.ends_with("data-binary = \"@-\"\n"), "{method}");
    }
}

#[test]
fn a_request_a_smaller_pipe_does_not_hold_is_refused_and_never_written_to_a_file() {
    // A Mac short of room for pipes gives one of 16 KiB.
    let lab = Lab::new();
    let args = largest(&lab, "POST");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    super::PIPE_ROOM.with(|room| room.set(Some(16_384)));
    let ran = send(&lab, &args);
    super::PIPE_ROOM.with(|room| room.set(None));
    assert_eq!(ran.code, 1, "{}", ran.err);
    assert_eq!(
        ran.json()["error"]["code"],
        "request_too_large",
        "{}",
        ran.err
    );
    assert!(!lab.rec.join("curl.calls").exists(), "curl was started");
    for entry in std::fs::read_dir(lab.folder()).unwrap() {
        let name = entry.unwrap().file_name();
        assert!(!name.to_string_lossy().starts_with(".body."), "{name:?}");
    }
    // What the log says of it: refused, and never begun.
    let log = std::fs::read_to_string(lab.folder().join("log")).unwrap_or_default();
    assert!(!log.contains("\"begun\""), "{log}");
}

/// Gives a folder back its mode however a test ends, so the lab can
/// remove it.
struct Mode<'a>(&'a std::path::Path);

impl Drop for Mode<'_> {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o700));
    }
}

#[test]
fn a_log_that_cannot_be_cut_still_takes_each_use() {
    let lab = Lab::new();
    lab.bound("mail");
    assert_eq!(send(&lab, &["mail", "GET", "/first"]).code, 0);
    // A log past the size it is cut at, in a folder where no file can be
    // made, so a cut, which writes a copy and renames it, fails; the log
    // itself can still be written.
    let folder = lab.folder();
    let mut log = std::fs::read(folder.join("log")).unwrap();
    let line = log.clone();
    while (log.len() as u64) <= crate::log::CUT_AT {
        log.extend_from_slice(&line);
    }
    std::fs::write(folder.join("log"), &log).unwrap();
    let _mode = Mode(&folder);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o500)).unwrap();
    for n in 2..4 {
        let ran = send(&lab, &["mail", "GET", "/later"]);
        assert_eq!(ran.code, 0, "{}", ran.err);
        assert_eq!(lab.calls(Tool::Curl), n);
        assert!(
            ran.err
                .contains("the log could not be cut to its newest lines"),
            "{}",
            ran.err
        );
        let text = std::fs::read_to_string(folder.join("log")).unwrap();
        let last: Vec<serde_json::Value> = text
            .lines()
            .rev()
            .take(2)
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(last[0]["outcome"], "done");
        assert_eq!(last[1]["outcome"], "begun");
        assert_eq!(last[0]["use"], last[1]["use"]);
        assert_eq!(last[0]["path"], "/later");
    }
}

#[test]
fn a_line_cut_short_does_not_take_the_next_with_it() {
    let lab = Lab::new();
    lab.bound("mail");
    assert_eq!(send(&lab, &["mail", "GET", "/first"]).code, 0);
    // An append that stopped part way: a line with no newline at its end.
    let path = lab.folder().join("log");
    let mut log = std::fs::read(&path).unwrap();
    log.extend_from_slice(b"{\"use\":\"0123456789abcdef\",\"at\":\"2027-01-01T00:0");
    std::fs::write(&path, &log).unwrap();
    assert_eq!(send(&lab, &["mail", "GET", "/second"]).code, 0);
    let uses = uses(&lab.ctx());
    let second: Vec<&serde_json::Value> = uses.iter().filter(|u| u["path"] == "/second").collect();
    assert_eq!(second.len(), 2, "{uses:?}");
    assert_eq!(second[0]["outcome"], "begun");
    assert_eq!(second[1]["outcome"], "done");
    assert_eq!(
        uses.len(),
        4,
        "the line cut short is the one left out: {uses:?}"
    );
}

/// Where the child below marks that it ran, in its parent's lab.
const CORE_CHILD: &str = "ARTIDIR_KEYS_TEST_CORE";

/// The core limit is the process's, and a child is started with it: the
/// test runs in a child of this test binary, whose limit no other test
/// lowered (`tests::CORES`), and which lowers it only by the command.
#[test]
fn no_program_it_starts_can_leave_a_core_with_the_key_in_it() {
    use rustix::process::{Resource, getrlimit};
    let lab = Lab::new();
    let given = getrlimit(Resource::Core).maximum;
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::send::child_starts_programs_with_no_core",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ])
        .env(CORE_CHILD, &lab.root)
        .status()
        .unwrap();
    assert!(status.success(), "the child test failed");
    match std::fs::read_to_string(lab.root.join("core-child"))
        .unwrap_or_default()
        .as_str()
    {
        "ran" => {}
        // Only a system that gave this test binary no core at all leaves
        // nothing to show; another test never does.
        "no limit to lower" if given == Some(0) => println!(
            "skip: the system gave this process a hard core limit of 0, so nothing could show it lowered"
        ),
        "no limit to lower" => panic!(
            "the child was started with a hard core limit of 0, and this process has {given:?}"
        ),
        _ => panic!("the child test never ran to its end"),
    }
}

#[test]
#[ignore = "run by no_program_it_starts_can_leave_a_core_with_the_key_in_it, in a child process"]
fn child_starts_programs_with_no_core() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let Some(parent) = std::env::var_os(CORE_CHILD).map(std::path::PathBuf::from) else {
        return;
    };
    let mark = |text: &str| std::fs::write(parent.join("core-child"), text).unwrap();
    // Cores as far as this process may have them; the program lowers the
    // limit for itself and what it starts, whatever it was given.
    let hard = getrlimit(Resource::Core).maximum;
    if hard == Some(0) {
        mark("no limit to lower");
        return;
    }
    setrlimit(
        Resource::Core,
        Rlimit {
            current: hard,
            maximum: hard,
        },
    )
    .unwrap();
    let lab = Lab::new();
    lab.bound("mail");
    super::CORES.with(|cores| cores.set(true));
    let ran = send(&lab, &["mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.core(Tool::Security, 1), "0", "the keychain's tool");
    assert_eq!(lab.core(Tool::Curl, 1), "0", "curl");
    assert_eq!(getrlimit(Resource::Core).maximum, Some(0));
    mark("ran");
}
