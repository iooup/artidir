//! Catalog and search benchmarks (`ARCHITECTURE.md` §10), recorded in
//! `docs/performance.md`. Ignored by default; run them in release mode:
//!
//! ```text
//! cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 search::bench
//! ```
//!
//! Each prints Markdown table rows: runs, median, 95th percentile, and
//! minimum, in milliseconds. Nothing is asserted.

use super::{Caller, Index, search};
use crate::catalog::Item;
use crate::refs::{Ref, Rel};
use crate::rpc::{Config, Ctx, Dispatcher, Principal, SourceConfig};
use crate::testing::{Scratch, ctx, row, time};
use std::sync::Arc;

/// Mixed English and Arabic prose, about `len` bytes, one sentence a line.
fn prose(len: usize, seed: usize) -> String {
    let words = [
        "the",
        "notes",
        "plan",
        "مكتبة",
        "المدينة",
        "reading",
        "list",
        "كتاب",
        "garden",
        "طريق",
        "morning",
        "tasks",
        "café",
        "weekly",
        "review",
        "أحمد",
    ];
    let mut text = String::new();
    let mut i = seed;
    while text.len() < len {
        for _ in 0..12 {
            text.push_str(words[i % words.len()]);
            text.push(' ');
            i = i.wrapping_mul(31).wrapping_add(7);
        }
        text.push_str(".\n");
    }
    text
}

#[test]
#[ignore = "benchmark: run in release with --ignored"]
fn search_budgets() {
    let everyone_list = |_: &Item| true;
    let everyone_read = |_: &Ref| true;
    let caller = Caller {
        may_list: &everyone_list,
        may_read: &everyone_read,
    };
    // 10,000 entries: 100 folders of 100 files.
    let s = Scratch::new();
    for folder in 0..100 {
        for file in 0..100 {
            s.file(&format!("root/f{folder:03}/note-{file:03}.md"), "x");
        }
    }
    let root = Arc::new(s.root());
    let index = Index::default();
    let cold = time(5, |_| {
        index.invalidate(root.source());
        search(
            &ctx(),
            &index,
            &[Arc::clone(&root)],
            "note-042",
            50,
            false,
            &caller,
        )
        .unwrap();
    });
    row("index 10,100 entries (cold: scan and fold)", cold);
    let changed = time(50, |_| {
        index.changed(root.source(), &[Rel::parse("f042/note-042.md").unwrap()]);
        search(
            &ctx(),
            &index,
            &[Arc::clone(&root)],
            "note-042",
            50,
            false,
            &caller,
        )
        .unwrap();
    });
    row("index 10,100 entries (one file changed)", changed);
    let warm = time(50, |_| {
        search(
            &ctx(),
            &index,
            &[Arc::clone(&root)],
            "note-042",
            50,
            false,
            &caller,
        )
        .unwrap();
    });
    row("search names in a 10,100-entry index (warm)", warm);
    let arabic = time(50, |_| {
        search(
            &ctx(),
            &index,
            &[Arc::clone(&root)],
            "مكتبه",
            50,
            false,
            &caller,
        )
        .unwrap();
    });
    row("search names, Arabic query, no match (warm)", arabic);

    // 1,000 Markdown files of 20 KB, the query found nowhere: every file
    // is read and folded.
    let s = Scratch::new();
    for file in 0..1000 {
        s.file(
            &format!("root/notes/n{file:04}.md"),
            &prose(20 * 1024, file),
        );
    }
    let root = Arc::new(s.root());
    let index = Index::default();
    search(
        &ctx(),
        &index,
        &[Arc::clone(&root)],
        "zzz",
        50,
        false,
        &caller,
    )
    .unwrap();
    let content = time(10, |_| {
        let (hits, _) = search(
            &ctx(),
            &index,
            &[Arc::clone(&root)],
            "zebra",
            50,
            true,
            &caller,
        )
        .unwrap();
        assert!(hits.is_empty());
    });
    row("content search, 1,000 × 20 KB Markdown, no match", content);
    let content_ar = time(10, |_| {
        search(
            &ctx(),
            &index,
            &[Arc::clone(&root)],
            "حديقة",
            50,
            true,
            &caller,
        )
        .unwrap();
    });
    row(
        "content search, 1,000 × 20 KB, Arabic query, no match",
        content_ar,
    );
}

#[test]
#[ignore = "benchmark: run in release with --ignored"]
fn catalog_list_budget() {
    let s = Scratch::new();
    for file in 0..990 {
        s.file(&format!("root/big/file-{file:04}.md"), "x");
    }
    for folder in 0..10 {
        s.file(&format!("root/big/app-{folder}/app.html"), "<p>");
        s.file(
            &format!("root/big/app-{folder}/arti.json"),
            r#"{ "arti": 2, "name": "App" }"#,
        );
    }
    let d = Dispatcher::new(Config {
        sources: vec![SourceConfig {
            id: "main".into(),
            root: s.root_path(),
        }],
        state: None,
        workspace: None,
    })
    .unwrap();
    let request = r#"{"jsonrpc":"2.0","id":1,"method":"catalog.list","params":{"ref":"main:big"}}"#;
    let samples = time(50, |_| {
        let response = d.call(&Ctx::background(), &Principal::shell(), request);
        assert!(response.text().unwrap().contains("\"entries\""));
    });
    row("catalog.list, 1,000 entries (990 files, 10 apps)", samples);
}
