//! The generated API (`cargo xtask gen`) against the schema it came from:
//! the method table, notifications, and errors mirror
//! `spec/schemas/api.v1.json`, and the types read and write its JSON.

use super::{
    API_V1, API_VERSION, CatalogSearchResult, CoreHelloResult, Encoding, ErrorReason,
    FileReadParams, FileReadResult, FileWriteParams, HistoryListResult, HistoryListResultEntryOp,
    METHODS, MethodOp, NOTIFICATIONS, PrefsSetParams, WatchInvalidatedParams,
    WatchInvalidatedParamsReason, WatchSubscribeParams,
};
use crate::policy::{Op, PrincipalKind};
use serde_json::{Value, json};

fn schema() -> Value {
    serde_json::from_str(API_V1).unwrap()
}

#[test]
fn the_principal_kinds_are_the_schema_s() {
    // The generated types name `PrincipalKind` for `$defs/Principal`
    // (`xtask/src/generate/rust.rs`), so its names are the wire's.
    let schema = schema();
    let names: Vec<&str> = schema["$defs"]["Principal"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let ours: Vec<&str> = PrincipalKind::ALL.iter().map(|k| k.as_str()).collect();
    assert_eq!(names, ours);
    for kind in PrincipalKind::ALL {
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.as_str()));
        assert_eq!(PrincipalKind::parse(kind.as_str()), Some(kind));
    }
}

#[test]
fn the_method_table_mirrors_the_schema() {
    let schema = schema();
    let methods = schema["methods"].as_object().unwrap();
    let names: Vec<&str> = METHODS.iter().map(|m| m.name).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(names, sorted, "sorted and unique");
    assert_eq!(
        names,
        methods.keys().map(String::as_str).collect::<Vec<_>>()
    );
    for method in METHODS {
        let spec = &methods[method.name];
        let op = match spec["op"].as_str() {
            None => MethodOp::None,
            Some("per-tool") => MethodOp::PerTool,
            Some(op) => MethodOp::Of(Op::parse(op).unwrap()),
        };
        assert_eq!(method.op, op, "{}", method.name);
        let principals: Vec<PrincipalKind> = spec["principals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| PrincipalKind::parse(p.as_str().unwrap()).unwrap())
            .collect();
        assert_eq!(method.principals, principals, "{}", method.name);
    }
    let read = METHODS.iter().find(|m| m.name == "file.read").unwrap();
    assert_eq!(read.op, MethodOp::Of(Op::Read));
    let tool = METHODS.iter().find(|m| m.name == "tool.call").unwrap();
    assert_eq!(tool.op, MethodOp::PerTool);
    let hello = METHODS.iter().find(|m| m.name == "core.hello").unwrap();
    assert_eq!(hello.op, MethodOp::None);
}

#[test]
fn notifications_errors_and_the_version_mirror_the_schema() {
    let schema = schema();
    let notes: Vec<&str> = schema["notifications"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(NOTIFICATIONS, notes.as_slice());
    let errors = schema["errors"].as_object().unwrap();
    assert_eq!(ErrorReason::ALL.len(), errors.len());
    for reason in ErrorReason::ALL {
        assert_eq!(errors[reason.as_str()].as_i64(), Some(reason.code()));
        assert_eq!(
            serde_json::to_value(reason).unwrap(),
            json!(reason.as_str())
        );
    }
    assert_eq!(ErrorReason::Conflict.code(), -32010);
    assert_eq!(ErrorReason::InvalidRef.as_str(), "invalid_ref");
    assert_eq!(schema["apiVersion"].as_i64(), Some(API_VERSION));
}

#[test]
fn params_read_their_json_and_leave_out_what_is_absent() {
    let params: FileReadParams = serde_json::from_value(json!({"ref": "main:a.md"})).unwrap();
    assert_eq!(params.r#ref, "main:a.md");
    assert_eq!(params.encoding, None);
    assert_eq!(
        serde_json::to_value(&params).unwrap(),
        json!({"ref": "main:a.md"})
    );
    let base64: FileReadParams =
        serde_json::from_value(json!({"ref": "main:a.md", "encoding": "base64"})).unwrap();
    assert_eq!(base64.encoding, Some(Encoding::Base64));
    // Required fields and enum values are enforced.
    assert!(
        serde_json::from_value::<FileWriteParams>(json!({"ref": "main:a", "content": ""})).is_err()
    );
    assert!(
        serde_json::from_value::<FileReadParams>(json!({"ref": "main:a", "encoding": "utf16"}))
            .is_err()
    );
    let written: FileWriteParams = serde_json::from_value(
        json!({"ref": "main:a", "content": "x", "baseRevision": "sha256:00"}),
    )
    .unwrap();
    assert_eq!(written.base_revision, "sha256:00");
}

#[test]
fn a_null_base_revision_and_a_free_form_patch_read_as_given() {
    let params: PrefsSetParams =
        serde_json::from_value(json!({"patch": {"theme": "dark", "n": 1.5}, "baseRevision": null}))
            .unwrap();
    assert_eq!(params.base_revision, None);
    assert_eq!(params.patch["theme"], json!("dark"));
    assert_eq!(params.patch["n"], json!(1.5));
    let absent: PrefsSetParams = serde_json::from_value(json!({"patch": {}})).unwrap();
    assert_eq!(absent.base_revision, None);
}

#[test]
fn alternative_params_and_merged_results_read_their_json() {
    let refs: WatchSubscribeParams = serde_json::from_value(json!({"refs": ["main:a"]})).unwrap();
    assert_eq!(refs.refs, Some(vec!["main:a".to_owned()]));
    assert_eq!(refs.dir, None);
    let dir: WatchSubscribeParams = serde_json::from_value(json!({"dir": "main:apps"})).unwrap();
    assert_eq!(dir.dir.as_deref(), Some("main:apps"));
    let search: CatalogSearchResult = serde_json::from_value(json!({
        "results": [{"ref": "main:a.md", "name": "a.md", "kind": "file", "score": 0.5, "match": "name"}],
        "truncated": false
    }))
    .unwrap();
    assert_eq!(search.results[0].name, "a.md");
    assert_eq!(search.results[0].score, Some(0.5));
}

#[test]
fn results_write_the_json_the_schema_describes() {
    let result = FileReadResult {
        r#ref: "main:a.md".into(),
        revision: "sha256:ab".into(),
        size: 6,
        encoding: Encoding::Utf8,
        content: "hello\n".into(),
        proposal: None,
        stale: None,
    };
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        json!({"ref": "main:a.md", "revision": "sha256:ab", "size": 6, "encoding": "utf8", "content": "hello\n"})
    );
    let history: HistoryListResult = serde_json::from_value(json!({"entries": [
        {"at": "2026-09-28T00:00:00Z", "ref": "main:a", "op": "seen", "principal": "shell", "available": true}
    ]}))
    .unwrap();
    assert_eq!(history.entries[0].op, HistoryListResultEntryOp::Seen);
    assert_eq!(history.entries[0].principal, PrincipalKind::Shell);
    let hello: CoreHelloResult = serde_json::from_value(json!({
        "apiVersion": 1, "coreVersion": "0.1.0", "formatVersions": [2], "bridgeVersions": [1],
        "limits": {"ReadMaxBytes": 52428800}
    }))
    .unwrap();
    assert_eq!(hello.limits["ReadMaxBytes"], 52_428_800);
    let note: WatchInvalidatedParams = serde_json::from_value(json!({
        "subscription": "s1", "generation": 3, "refs": [], "reason": "self"
    }))
    .unwrap();
    assert_eq!(note.reason, WatchInvalidatedParamsReason::SelfValue);
}
