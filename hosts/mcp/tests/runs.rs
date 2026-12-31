//! The run of an MCP session (`spec/mcp.md` §3, `spec/refs-and-storage.md`
//! §8): every write over one stdio stream names one run the host minted,
//! whether or not its client initialized; another stream names another; the
//! client never chooses it.
// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{as_shell, call, connect, dispatcher, shown, workspace};
use serde_json::{Value, json};

/// Saves `n` into the board, read first, as `client`.
async fn save(client: &common::Client, n: u32) {
    let board = json!({"app": "main:apps/tasks", "file": "data/board.json"});
    let read = call(client, "arti_read", board.clone()).await;
    let mut save = board;
    save["data"] = json!({ "n": n });
    save["baseRevision"] = read["structuredContent"]["revision"].clone();
    let saved = call(client, "arti_save", save).await;
    assert_eq!(saved["isError"], false, "{saved}");
}

/// The run of each write `history.list` gives for the board, newest first.
fn runs(d: &artidir_core::rpc::Dispatcher) -> Vec<Value> {
    let listed = as_shell(
        d,
        "history.list",
        json!({"ref": "main:apps/tasks/data/board.json"}),
    );
    listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["run"].clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_stream_names_one_run_of_its_own() {
    for stateless in [true, false] {
        let s = workspace();
        let d = dispatcher(&s);
        let first = connect(d.clone(), shown(), stateless).await;
        save(&first, 1).await;
        save(&first, 2).await;
        let second = connect(d.clone(), shown(), stateless).await;
        save(&second, 3).await;
        let runs = runs(&d);
        assert_eq!(runs.len(), 3, "{runs:?}");
        let id = |run: &Value| run.as_str().unwrap().to_owned();
        let (newest, older, oldest) = (id(&runs[0]), id(&runs[1]), id(&runs[2]));
        assert_eq!(older, oldest, "one stream, one run");
        assert_ne!(newest, older, "another stream, another run");
        for run in [&newest, &older] {
            let hex = run.strip_prefix("mcp-").unwrap();
            assert_eq!(hex.len(), 16, "{run}");
            assert!(hex.bytes().all(|b| b.is_ascii_hexdigit()), "{run}");
        }
        let listed = as_shell(&d, "history.list", json!({ "run": older }));
        assert_eq!(listed["entries"].as_array().unwrap().len(), 2, "{listed}");
        first.cancel().await.unwrap();
        second.cancel().await.unwrap();
    }
}
