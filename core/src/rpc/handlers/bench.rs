//! `app.state` and `arti_read_many` benchmarks (`ARCHITECTURE.md` §10),
//! recorded in `docs/performance.md`. Ignored by default; run them in
//! release mode:
//!
//! ```text
//! cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 handlers::bench
//! ```
//!
//! Each prints Markdown table rows: runs, median, 95th percentile, and
//! minimum, in milliseconds. Nothing is asserted but how many files each
//! answer lists. An `app.state` row times an answer that judges each file,
//! with nothing kept of an earlier answer, unless it says its files are
//! unchanged since the last answer.

use crate::policy::Principal;
use crate::testing::{Scratch, row, rpc, time};
use serde_json::json;
use std::fmt::Write;

const SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "type": "object",
  "required": ["id", "title", "rows"],
  "properties": {
    "id": { "type": "integer" },
    "title": { "type": "string" },
    "rows": {
      "type": "array",
      "items": {
        "type": "object",
        "required": ["n", "note"],
        "properties": { "n": { "type": "integer" }, "note": { "type": "string" } }
      }
    }
  }
}"#;

/// A record of about `len` bytes that satisfies [`SCHEMA`].
fn record(id: usize, len: usize) -> String {
    let mut text = format!(r#"{{"id":{id},"title":"record {id}","rows":["#);
    let mut n = 0usize;
    while text.len() < len {
        if n > 0 {
            text.push(',');
        }
        let _ = write!(text, r#"{{"n":{n},"note":"a line of text for row {n}"}}"#);
        n += 1;
    }
    text.push_str("]}");
    text
}

/// An app `apps/<name>` whose `data/items/` holds `files` records of about
/// `len` bytes each, under one schema when `mapped`.
fn app(s: &Scratch, name: &str, files: usize, len: usize, mapped: bool) {
    s.file(&format!("root/apps/{name}/app.html"), "<p>");
    let manifest = if mapped {
        r#"{ "arti": 2, "schemas": { "items/*.json": "schemas/item.v1.json" } }"#
    } else {
        r#"{ "arti": 2 }"#
    };
    s.file(&format!("root/apps/{name}/arti.json"), manifest);
    s.file(&format!("root/apps/{name}/schemas/item.v1.json"), SCHEMA);
    for file in 0..files {
        s.file(
            &format!("root/apps/{name}/data/items/{file:04}.json"),
            &record(file, len),
        );
    }
}

#[test]
#[ignore = "benchmark: run in release with --ignored"]
fn app_state_of_many_files_and_of_large_ones() {
    let s = Scratch::new();
    app(&s, "mapped", 1000, 1024, true);
    app(&s, "plain", 1000, 1024, false);
    app(&s, "large", 100, 300 * 1024, true);
    let d = s.dispatcher();
    let state = |name: &str, files: usize, runs: usize, judged: bool| {
        time(runs, |_| {
            if judged {
                d.states.forget();
                d.digests.forget();
            }
            let answer = rpc(
                &d,
                &Principal::shell(),
                "app.state",
                json!({"ref": format!("main:apps/{name}")}),
            );
            let listed = answer["result"]["files"].as_array().map(Vec::len);
            assert_eq!(listed, Some(files), "{name}");
        })
    };
    for (name, files) in [("mapped", 1000), ("plain", 1000), ("large", 100)] {
        state(name, files, 2, true);
    }
    let rows = [
        ("mapped", 1000, "1,000 × 1 KiB JSON files under one schema"),
        ("plain", 1000, "1,000 × 1 KiB JSON files, no schema"),
        ("large", 100, "100 × 300 KiB JSON files under one schema"),
    ];
    for (name, files, what) in rows {
        row(
            &format!("`app.state`, {what}"),
            state(name, files, 15, true),
        );
    }
    for (name, files, what) in rows {
        state(name, files, 1, false);
        row(
            &format!("`app.state`, {what}, unchanged since the last answer"),
            state(name, files, 15, false),
        );
    }
}

#[test]
#[ignore = "benchmark: run in release with --ignored"]
fn read_many_of_many_files() {
    let s = Scratch::new();
    app(&s, "mapped", 1000, 1024, true);
    app(&s, "plain", 1000, 1024, false);
    let d = s.dispatcher();
    let read = |name: &str, runs: usize| {
        let app = format!("main:apps/{name}");
        let opened = rpc(&d, &Principal::shell(), "guest.open", json!({"ref": app}));
        let instance = opened["result"]["instance"].as_str().map(str::to_owned);
        let guest = Principal::guest(&instance.unwrap_or_default());
        time(runs, |_| {
            let answer = rpc(
                &d,
                &guest,
                "tool.call",
                json!({"name": "arti_read_many", "arguments": {"app": app, "glob": "data/items/*.json"}}),
            );
            let read = answer["result"]["files"].as_array().map(Vec::len);
            assert_eq!(read, Some(1000), "{name}");
            assert_eq!(answer["result"]["files"][999]["state"], "valid", "{name}");
        })
    };
    for name in ["mapped", "plain"] {
        read(name, 2);
    }
    row(
        "`arti_read_many`, 1,000 × 1 KiB JSON files under one schema",
        read("mapped", 15),
    );
    row(
        "`arti_read_many`, 1,000 × 1 KiB JSON files, no schema",
        read("plain", 15),
    );
}
