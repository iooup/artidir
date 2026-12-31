//! The dispatcher's steps, in order (`spec/api.md` §1, §5): parsing, the
//! method, the principal, the params, the Refs, the capability, then the
//! handler, with panics caught and typed errors throughout.

use super::super::error::RpcError;
use super::{Call, Config, ConfigError, Dispatcher, SourceConfig, reply};
use crate::ctx::Ctx;
use crate::policy::Principal;
use crate::testing::Scratch;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn call(d: &Dispatcher, principal: &Principal, request: &str) -> Value {
    let response = d.call(&Ctx::background(), principal, request);
    serde_json::from_str(response.text().unwrap()).unwrap()
}

fn shell(d: &Dispatcher, request: &str) -> Value {
    call(d, &Principal::shell(), request)
}

fn request(method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string()
}

/// The error's code and reason, which must agree.
fn reason(response: &Value) -> &str {
    let error = &response["error"];
    let reason = error["data"]["reason"].as_str().unwrap();
    let code = error["code"].as_i64().unwrap();
    let expected = super::super::api::ErrorReason::ALL
        .into_iter()
        .find(|r| r.as_str() == reason)
        .unwrap()
        .code();
    assert_eq!(code, expected, "{response}");
    reason
}

#[test]
fn core_hello_answers_with_versions_and_limits() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let response = shell(&d, &request("core.hello", json!({})));
    assert_eq!(response["jsonrpc"], "2.0");
    assert_eq!(response["id"], 1);
    let result = &response["result"];
    assert_eq!(result["apiVersion"], 1);
    assert_eq!(result["formatVersions"], json!([2]));
    assert_eq!(result["limits"]["ReadMaxBytes"], 52_428_800);
    assert_eq!(result["limits"]["RelMaxBytes"], 1024);
    for principal in [Principal::guest("g"), Principal::cli(), Principal::mcp("c")] {
        assert!(call(&d, &principal, &request("core.hello", json!({})))["result"].is_object());
    }
}

#[test]
fn the_id_comes_back_exactly_and_params_may_be_absent() {
    let s = Scratch::new();
    let d = s.dispatcher();
    for id in ["7", "\"abc\"", "-3", "1.5e3", "null", "\"\\u00e9\""] {
        let text = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"core.hello\"}}");
        let response = d.call(&Ctx::background(), &Principal::shell(), &text);
        let echoed = format!("\"id\":{id},");
        assert!(response.text().unwrap().contains(&echoed), "{id}");
    }
}

#[test]
fn a_notification_runs_and_gets_no_reply() {
    static RAN: AtomicUsize = AtomicUsize::new(0);
    fn counts(_: &Call<'_>) -> Result<Box<RawValue>, RpcError> {
        RAN.fetch_add(1, Ordering::SeqCst);
        reply(&json!({}))
    }
    let s = Scratch::new();
    let d = s.dispatcher().with_handler("watch.unsubscribe", counts);
    let text =
        json!({"jsonrpc": "2.0", "method": "watch.unsubscribe", "params": {"subscription": "s"}});
    let response = d.call(&Ctx::background(), &Principal::shell(), &text.to_string());
    assert_eq!(response.text(), None);
    assert_eq!(RAN.load(Ordering::SeqCst), 1);
}

#[test]
fn what_is_not_one_json_rpc_object_is_an_invalid_request() {
    let s = Scratch::new();
    let d = s.dispatcher();
    for (text, id) in [
        ("not json", Value::Null),
        (
            "[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"core.hello\"}]",
            Value::Null,
        ),
        ("\"core.hello\"", Value::Null),
        (
            "{\"jsonrpc\":\"1.0\",\"id\":4,\"method\":\"core.hello\"}",
            json!(4),
        ),
        ("{\"id\":5,\"method\":\"core.hello\"}", json!(5)),
        ("{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":7}", json!(6)),
        (
            "{\"jsonrpc\":\"2.0\",\"id\":{\"a\":1},\"method\":\"core.hello\"}",
            Value::Null,
        ),
        (
            "{\"jsonrpc\":\"2.0\",\"id\":true,\"method\":\"core.hello\"}",
            Value::Null,
        ),
    ] {
        let response = shell(&d, text);
        assert_eq!(reason(&response), "invalid_request", "{text}");
        assert_eq!(response["id"], id, "{text}");
    }
}

#[test]
fn each_step_refuses_with_its_own_reason() {
    let s = Scratch::new();
    s.file("root/a.md", "a");
    let d = s.dispatcher();
    let refused = |principal: &Principal, method: &str, params: Value| {
        let response = call(&d, principal, &request(method, params));
        (
            reason(&response).to_owned(),
            response["error"]["data"].clone(),
        )
    };
    let (why, _) = refused(&Principal::shell(), "no.such", json!({}));
    assert_eq!(why, "unknown_method");
    // A guest never calls `source.mount`; the principal is checked before
    // the params (here missing `path`), so a guest learns nothing of them.
    let (why, _) = refused(&Principal::guest("g"), "source.mount", json!({}));
    assert_eq!(why, "forbidden");
    let (why, data) = refused(
        &Principal::shell(),
        "file.read",
        json!({"ref": "main:a.md", "encoding": "utf16"}),
    );
    assert_eq!(
        (why.as_str(), data["pointer"].as_str()),
        ("invalid_params", Some("/encoding"))
    );
    let (why, data) = refused(&Principal::shell(), "file.read", json!({}));
    assert_eq!(
        (why.as_str(), data["pointer"].as_str()),
        ("invalid_params", Some("/ref"))
    );
    // Case A-002, and a Ref in no configured source.
    for bad in ["main:../outside.md", "other:a.md", "main:a\\b"] {
        let (why, _) = refused(&Principal::shell(), "file.read", json!({"ref": bad}));
        assert_eq!(why, "invalid_ref", "{bad}");
    }
    // An MCP client holds nothing until its grants arrive (`spec/mcp.md` §2).
    let (why, data) = refused(
        &Principal::mcp("c"),
        "file.read",
        json!({"ref": "main:a.md"}),
    );
    assert_eq!(why, "forbidden");
    assert_eq!(data["ref"], "main:a.md");
    assert_eq!(data["op"], "read");
    let (why, data) = refused(&Principal::mcp("c"), "source.list", json!({}));
    assert_eq!(
        (why.as_str(), data["op"].as_str()),
        ("forbidden", Some("list"))
    );
    // Authorized, and then the handler refuses: these sources were given.
    let (why, _) = refused(
        &Principal::shell(),
        "source.mount",
        json!({"path": "/absolute"}),
    );
    assert_eq!(why, "unsupported");
}

#[test]
fn every_ref_a_list_names_is_checked() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let response = shell(
        &d,
        &request("watch.subscribe", json!({"refs": ["main:a", "main:../b"]})),
    );
    assert_eq!(reason(&response), "invalid_ref");
}

#[test]
fn a_handler_error_keeps_its_reason_and_data() {
    fn missing(call: &Call<'_>) -> Result<Box<RawValue>, RpcError> {
        let target = call.parse_ref("main:gone.md")?;
        Err(RpcError::not_found(&target))
    }
    let s = Scratch::new();
    let d = s.dispatcher().with_handler("file.read", missing);
    let response = shell(&d, &request("file.read", json!({"ref": "main:gone.md"})));
    assert_eq!(reason(&response), "not_found");
    assert_eq!(response["error"]["data"]["ref"], "main:gone.md");
    assert_eq!(response["id"], 1);
}

#[test]
fn a_panic_becomes_internal_with_a_correlation_id_and_the_core_goes_on() {
    fn panics(_: &Call<'_>) -> Result<Box<RawValue>, RpcError> {
        panic!("a handler bug at /var/secret/path");
    }
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let s = Scratch::new();
    let d = s
        .dispatcher()
        .with_handler("file.read", panics)
        .with_log(move |line| sink.lock().unwrap().push(line.to_owned()));
    let response = shell(&d, &request("file.read", json!({"ref": "main:a.md"})));
    assert_eq!(reason(&response), "internal");
    let correlation = response["error"]["data"]["correlation"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(correlation.len(), 16);
    assert!(
        !response.to_string().contains("/var/secret"),
        "no path goes over the wire"
    );
    let logged = lines.lock().unwrap().clone();
    assert_eq!(logged.len(), 1);
    assert!(logged[0].contains(&correlation) && logged[0].contains("a handler bug"));
    assert!(shell(&d, &request("core.hello", json!({})))["result"].is_object());
}

/// `spec/api.md` §5: an internal error a handler builds without the
/// dispatcher is logged and answered with a correlation id all the same.
#[test]
fn a_handler_s_own_internal_error_is_logged_under_a_correlation_id() {
    fn fails(_: &Call<'_>) -> Result<Box<RawValue>, RpcError> {
        Err(RpcError::bug("a value that would not serialize"))
    }
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = lines.clone();
    let s = Scratch::new();
    let d = s
        .dispatcher()
        .with_handler("file.read", fails)
        .with_log(move |line| sink.lock().unwrap().push(line.to_owned()));
    let response = shell(&d, &request("file.read", json!({"ref": "main:a.md"})));
    assert_eq!(reason(&response), "internal");
    let correlation = response["error"]["data"]["correlation"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(correlation.len(), 16, "{response}");
    assert!(
        !response.to_string().contains("serialize"),
        "the detail stays in the log"
    );
    let logged = lines.lock().unwrap().clone();
    assert_eq!(logged.len(), 1);
    assert!(logged[0].contains(&correlation) && logged[0].contains("would not serialize"));
}

/// A host in the process gets the texts a request would: the result, or
/// the error's `data`, with a JSON value's exact text in either.
#[test]
fn invoke_answers_as_a_request_does() {
    fn missing(call: &Call<'_>) -> Result<Box<RawValue>, RpcError> {
        let target = call.parse_ref("main:gone.md")?;
        Err(RpcError::not_found(&target))
    }
    let s = Scratch::new();
    let d = s.dispatcher().with_handler("file.read", missing);
    let ctx = Ctx::background();
    let shell = Principal::shell();
    let hello = d.invoke(&ctx, &shell, "core.hello", "{}").unwrap();
    let answered: Value = serde_json::from_str(
        d.call(&ctx, &shell, &request("core.hello", json!({})))
            .text()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(hello.get()).unwrap(),
        answered["result"]
    );
    let pretty = s.dispatcher().with_handler("core.hello", |_| {
        Ok(RawValue::from_string("{\n  \"a\": 1.50\r\n}".to_owned()).unwrap())
    });
    let one_line = pretty.invoke(&ctx, &shell, "core.hello", "{}").unwrap();
    assert_eq!(one_line.get(), "{   \"a\": 1.50  }");
    let refused = d
        .invoke(&ctx, &shell, "file.read", r#"{"ref": "main:gone.md"}"#)
        .unwrap_err();
    assert_eq!(
        refused.get(),
        r#"{"reason":"not_found","ref":"main:gone.md"}"#
    );
    for (method, params, reason) in [
        ("no.such", "{}", "unknown_method"),
        ("file.read", "{}", "invalid_params"),
        ("file.read", "not json", "invalid_params"),
    ] {
        let data = d.invoke(&ctx, &shell, method, params).unwrap_err();
        let data: Value = serde_json::from_str(data.get()).unwrap();
        assert_eq!(data["reason"], reason, "{method} {params}");
    }
}

/// A host reads an answer as values. A text it cannot read as one — JSON
/// nested deeper than `serde_json` reads — is the refusal `internal`, so a
/// failure never reads as a result.
#[test]
fn an_answer_a_host_cannot_read_is_internal() {
    fn deep() -> String {
        format!("{}{}", "[".repeat(200), "]".repeat(200))
    }
    let raw = |text: &str| RawValue::from_string(text.to_owned()).unwrap();
    let internal = Err(json!({"reason": "internal"}));
    assert_eq!(
        Dispatcher::values(&Ok(raw(r#"{"a":1}"#))),
        Ok(json!({"a": 1}))
    );
    assert_eq!(
        Dispatcher::values(&Err(raw(r#"{"reason":"conflict"}"#))),
        Err(json!({"reason": "conflict"}))
    );
    assert_eq!(Dispatcher::values(&Ok(raw(&deep()))), internal);
    assert_eq!(Dispatcher::values(&Err(raw(&deep()))), internal);
    let s = Scratch::new();
    let d = s
        .dispatcher()
        .with_handler("core.hello", |_| Ok(RawValue::from_string(deep()).unwrap()));
    let answer = d.invoke(&Ctx::background(), &Principal::shell(), "core.hello", "{}");
    assert!(answer.is_ok(), "the core answers with what it made");
    assert_eq!(Dispatcher::values(&answer), internal);
}

#[test]
fn a_stopped_context_answers_unavailable() {
    let s = Scratch::new();
    let d = s.dispatcher();
    let cancelled = Ctx::background();
    cancelled.cancel();
    let late = Ctx::with_deadline(Instant::now());
    for (ctx, detail) in [(cancelled, "cancelled"), (late, "deadline")] {
        let text = request("core.hello", json!({}));
        let response: Value =
            serde_json::from_str(d.call(&ctx, &Principal::shell(), &text).text().unwrap()).unwrap();
        assert_eq!(reason(&response), "unavailable");
        assert_eq!(response["error"]["data"]["detail"], detail);
    }
}

#[test]
fn every_handler_belongs_to_the_method_table() {
    use super::super::api::METHODS;
    use super::super::handlers::HANDLERS;
    for (name, _) in HANDLERS {
        assert!(
            METHODS.iter().any(|m| m.name == *name),
            "{name} has no entry in the method table"
        );
    }
}

#[test]
#[should_panic(expected = "not in the method table")]
fn a_handler_outside_the_table_is_refused() {
    fn any(_: &Call<'_>) -> Result<Box<RawValue>, RpcError> {
        reply(&json!({}))
    }
    let s = Scratch::new();
    let _ = s.dispatcher().with_handler("file.rename", any);
}

#[test]
fn one_dispatcher_serves_many_threads() {
    fn assert_shareable<T: Send + Sync>() {}
    assert_shareable::<Dispatcher>();
    let s = Scratch::new();
    let d = s.dispatcher();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..50 {
                    assert!(shell(&d, &request("core.hello", json!({})))["result"].is_object());
                }
            });
        }
    });
}

#[test]
fn sources_are_configured_with_valid_distinct_ids() {
    let s = Scratch::new();
    let source = |id: &str| SourceConfig {
        id: id.into(),
        root: s.root_path(),
    };
    let bad = Dispatcher::new(Config {
        sources: vec![source("Main")],
        state: None,
        workspace: None,
    });
    assert_eq!(bad.err(), Some(ConfigError::SourceId("Main".into())));
    let twice = Dispatcher::new(Config {
        sources: vec![source("main"), source("main")],
        state: None,
        workspace: None,
    });
    assert_eq!(
        twice.err(),
        Some(ConfigError::DuplicateSource("main".into()))
    );
    // A root that cannot be opened leaves the source listed, unavailable.
    let missing = Dispatcher::new(Config {
        sources: vec![SourceConfig {
            id: "gone".into(),
            root: s.path.join("missing"),
        }],
        state: Some(s.path.join("state")),
        workspace: None,
    })
    .unwrap();
    assert!(missing.snapshot()[0].root.is_none());
    assert!(missing.history.is_some());
}

/// Sources given by the host follow the table's rule: folders that
/// overlap — one inside another, around another, or one folder by two
/// paths — are refused at start, naming the later and the earlier
/// (`spec/refs-and-storage.md` §1).
#[test]
fn given_sources_whose_folders_overlap_are_refused_at_start() {
    let s = Scratch::new();
    s.dir("root/apps");
    s.dir("beside");
    s.symlink("link", s.root_path());
    let source = |id: &str, rel: &str| SourceConfig {
        id: id.into(),
        root: s.path.join(rel),
    };
    for (sources, later, earlier) in [
        (
            vec![source("main", "root"), source("apps", "root/apps")],
            "apps",
            "main",
        ),
        (
            vec![source("apps", "root/apps"), source("main", "root")],
            "main",
            "apps",
        ),
        (
            vec![source("main", "root"), source("again", "link")],
            "again",
            "main",
        ),
        (
            vec![
                source("main", "root"),
                source("beside", "beside"),
                source("up", ""),
            ],
            "up",
            "main",
        ),
    ] {
        let refused = Dispatcher::new(Config {
            sources,
            state: None,
            workspace: None,
        });
        assert_eq!(
            refused.err(),
            Some(ConfigError::Overlap(later.into(), earlier.into()))
        );
    }
    let apart = Dispatcher::new(Config {
        sources: vec![source("main", "root"), source("beside", "beside")],
        state: None,
        workspace: None,
    });
    assert!(apart.is_ok());
    // No given source is, lies inside, or holds machine state.
    s.dir("state/inner");
    for (sources, named) in [
        (vec![source("main", "root"), source("up", "")], "up"),
        (vec![source("main", "state/inner")], "main"),
        (vec![source("main", "root"), source("own", "state")], "own"),
    ] {
        let refused = Dispatcher::new(Config {
            sources,
            state: Some(s.path.join("state")),
            workspace: None,
        });
        assert_eq!(refused.err(), Some(ConfigError::MachineState(named.into())));
    }
}

/// A given source whose place against an earlier one cannot be told
/// refuses the process at start, as a mount of it is refused: `main` holds
/// a folder named as `other`'s folder above it, shut. Root passes every
/// permission, so it is looked for only where the folder refuses this
/// process.
#[test]
fn a_given_source_whose_place_cannot_be_told_is_refused_at_start() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    s.dir("zz/other");
    s.dir("root/zz");
    let shut = s.path.join("root/zz");
    let mode = |bits| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(bits));
    mode(0o000).unwrap();
    let refuses = std::fs::read_dir(&shut).is_err();
    let source = |id: &str, rel: &str| SourceConfig {
        id: id.into(),
        root: s.path.join(rel),
    };
    let started = Dispatcher::new(Config {
        sources: vec![source("main", "root"), source("other", "zz/other")],
        state: None,
        workspace: None,
    });
    mode(0o755).unwrap();
    if refuses {
        assert_eq!(
            started.err(),
            Some(ConfigError::OverlapUnknown("other".into()))
        );
    }
}

/// A default workspace folder that is, is inside, or is around machine
/// state refuses the process at start where `sources.json` names none;
/// one that the file replaces is not used, and nothing is refused.
#[test]
fn a_default_workspace_over_machine_state_is_refused_at_start() {
    let s = Scratch::new();
    s.dir("ws/state");
    s.dir("apart");
    let start = |workspace: &str, state: &str| {
        Dispatcher::new(Config {
            sources: vec![],
            state: Some(s.path.join(state)),
            workspace: Some(s.path.join(workspace)),
        })
    };
    for (workspace, state) in [("ws", "ws/state"), ("ws/state", "ws"), ("ws", "ws")] {
        assert_eq!(
            start(workspace, state).err(),
            Some(ConfigError::Workspace),
            "{workspace} with state {state}"
        );
    }
    s.file(
        "ws/state/sources.json",
        &json!({ "version": 1, "main": s.path.join("apart"), "sources": [] }).to_string(),
    );
    assert!(
        start("ws", "ws/state").is_ok(),
        "sources.json names another"
    );
}

/// No clock stops a start: one that reads 1970, or is far behind the
/// consent file's last change, as a board's before its clock is set. A
/// start writes no `identities.json`, and leaves one it finds as it is,
/// whatever it holds.
#[test]
fn a_start_reads_no_clock_against_machine_state_and_records_no_moment() {
    let s = Scratch::new();
    s.file("root/a.md", "a");
    s.file(
        "state/consents.json",
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/w", "hosts": ["api.example.com"] }] }"#,
    );
    let start = || {
        let config = Config {
            sources: vec![SourceConfig {
                id: "main".into(),
                root: s.path.join("root"),
            }],
            state: Some(s.path.join("state")),
            workspace: None,
        };
        let clock = crate::clock::fake::FakeClock::at(std::time::UNIX_EPOCH);
        Dispatcher::with_clock(config, Arc::new(clock)).map(drop)
    };
    assert_eq!(start(), Ok(()));
    assert!(!s.exists("state/identities.json"), "nothing is recorded");
    s.file("state/identities.json", "{ not json");
    assert_eq!(start(), Ok(()));
    assert_eq!(
        s.text("state/identities.json").as_deref(),
        Some("{ not json"),
        "left as it is"
    );
}
