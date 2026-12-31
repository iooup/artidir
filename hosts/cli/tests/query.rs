//! `arti_query` as a window asks it: the helper over a database another
//! program is writing, through the real `artidir-query` beside it. Who may
//! ask is the core's own to test, and what a statement may do `query/`'s.

// Test code: a failed expectation is the failure.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use rusqlite::Connection;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};

mod common;

use common::{Guarded, Scratch, repo};

/// Builds `artidir-query` beside the `artidir` these tests run, as a build
/// of the workspace does: a run of this package's tests alone does not.
fn query_beside_artidir() {
    let artidir = Path::new(env!("CARGO_BIN_EXE_artidir"));
    let target = artidir.ancestors().nth(2).unwrap();
    let built = Command::new(env!("CARGO"))
        .args(["build", "--quiet", "--locked", "-p", "artidir-query"])
        .arg("--target-dir")
        .arg(target)
        .current_dir(repo())
        .status()
        .expect("run cargo");
    assert!(built.success());
    assert!(artidir.with_file_name("artidir-query").is_file());
}

/// One line to the helper, and the one it answers.
fn ask(
    to: &mut ChildStdin,
    from: &mut BufReader<ChildStdout>,
    who: &str,
    method: &str,
    params: &Value,
) -> Value {
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    writeln!(to, "{}", json!({"as": who, "msg": message})).expect("write");
    let mut line = String::new();
    from.read_line(&mut line).expect("read");
    serde_json::from_str::<Value>(&line).expect("JSON")["msg"].take()
}

#[test]
fn a_page_queries_a_database_a_program_is_writing() {
    query_beside_artidir();
    let s = Scratch::empty("query");
    s.file("main/apps/w/app.html", "<!doctype html><p>w</p>");
    s.file(
        "main/apps/w/arti.json",
        r#"{"arti": 2, "databases": {"readings": {"file": "readings.db"}}}"#,
    );
    s.file("main/apps/w/data/a.json", "{}");
    let file = s.0.join("main/apps/w/data/readings.db");
    let db = Connection::open(&file).unwrap();
    db.execute_batch(
        "pragma journal_mode = wal;
         create table reading (city text, value real);
         insert into reading values ('Rome', 21.5);",
    )
    .unwrap();

    let mut helper = Guarded(
        Command::new(env!("CARGO_BIN_EXE_artidir"))
            .args(["core", "--stdio", "--source"])
            .arg(format!("main={}", s.0.join("main").display()))
            .arg("--state")
            .arg(s.0.join("state"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the helper"),
    );
    let mut to = helper.0.stdin.take().unwrap();
    let mut from = BufReader::new(helper.0.stdout.take().unwrap());
    let app = json!({"ref": "main:apps/w"});
    let opened = ask(&mut to, &mut from, "shell", "guest.open", &app);
    let page = opened["result"]["instance"].as_str().expect("it opens");
    let mut query = |sql: &str, params: Value| {
        ask(
            &mut to,
            &mut from,
            page,
            "tool.call",
            &json!({"name": "arti_query", "arguments": {
                "app": "main:apps/w", "database": "readings", "sql": sql, "params": params,
            }}),
        )
    };

    let hot = "select city, value from reading where value > ? order by city";
    let first = query(hot, json!([20]));
    assert_eq!(
        first["result"],
        json!({"database": "readings", "columns": ["city", "value"], "rows": [["Rome", 21.5]], "truncated": false}),
        "{first}"
    );
    db.execute("insert into reading values ('Aden', 34)", [])
        .unwrap();
    let next = query(hot, json!([20]));
    assert_eq!(
        next["result"]["rows"],
        json!([["Aden", 34.0], ["Rome", 21.5]])
    );
    let written = query("delete from reading", json!([]));
    assert_eq!(
        (
            &written["error"]["data"]["reason"],
            &written["error"]["data"]["detail"]
        ),
        (&json!("invalid_params"), &json!("not_a_read")),
        "{written}"
    );
    let count = query("select count(*) from reading", json!([]));
    assert_eq!(count["result"]["rows"], json!([[2]]));
}
