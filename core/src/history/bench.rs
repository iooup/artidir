//! History benchmarks (`ARCHITECTURE.md` §10), recorded in
//! `docs/performance.md`: the activity log at `HistoryMaxRecords`. Ignored
//! by default; run them in release mode:
//!
//! ```text
//! cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 history::bench
//! ```
//!
//! Each prints Markdown table rows: runs, median, 95th percentile, and
//! minimum, in milliseconds. Nothing is asserted.

use super::{ACTIVITY, Act, BYTES, Filter, History, Kept, PrincipalKind, Record};
use crate::clock::fake::FakeClock;
use crate::clock::{Clock, unix_ms};
use crate::limits::as_usize;
use crate::policy::Principal;
use crate::refs::SourceId;
use crate::store::Revision;
use crate::testing::{DAY, Scratch, ctx, main_ref, row, rpc, time};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Fills of the agent card written through the core and left as they are;
/// the card names one more, which no record holds.
const RECORDED: usize = 10;
/// Files a busy agent rewrites, each at `HistoryMaxVersions` versions.
const BUSY: usize = 5;
/// The busy agent's writes to each of its files between two prunes.
const BETWEEN_PRUNES: usize = 10;
/// Other files the rest of the records name, each well within
/// `HistoryMaxVersions`.
const OTHERS: usize = 2_000;

fn revision(n: usize) -> Revision {
    Revision::of(format!("{n}\n").as_bytes())
}

/// Leaves the `n`th record, and the bytes it kept, as a write through the
/// core would.
fn put(history: &Path, root: &str, n: usize, at: u64, target: String, after: Revision) {
    let kept = format!("{}\n", n + 10_000_000);
    let before = Revision::of(kept.as_bytes());
    std::fs::write(history.join("bytes").join(before.hex()), kept).unwrap();
    let record = Record {
        version: 1,
        at,
        root: root.to_owned(),
        target,
        op: Act::Write,
        principal: PrincipalKind::Mcp,
        before: Some(before.as_str().to_owned()),
        after: Some(after.as_str().to_owned()),
        history: Some(Kept::Kept),
        by: Some("lab agent".to_owned()),
        run: None,
        proposed: None,
        app: None,
    };
    let name = super::record_name(&record, n as u64);
    let record = serde_json::to_vec(&record).unwrap();
    std::fs::write(history.join("activity").join(name), record).unwrap();
}

/// A workspace whose agent card fills `RECORDED` files written through the
/// core and one monthly file no record holds, and a history of
/// `HistoryMaxRecords` records within the age cap, each with the bytes it
/// kept: the fills' writes are
/// the newest; `BUSY` files hold `HistoryMaxVersions` versions each; the
/// rest name `OTHERS` other files.
fn lab() -> Scratch {
    let s = Scratch::new();
    let fills: Vec<String> = (0..RECORDED)
        .map(|i| format!("\"main:apps/lab/data/{i}.json\""))
        .chain(["\"main:apps/monthly/data/report.json\"".to_owned()])
        .collect();
    s.file(
        "root/agents/lab/arti.json",
        &format!(
            r#"{{ "arti": 2, "agent": {{ "fills": [{}], "expect": "PT1H" }} }}"#,
            fills.join(", ")
        ),
    );
    for i in 0..RECORDED {
        s.file(&format!("root/apps/lab/data/{i}.json"), &format!("{i}\n"));
    }
    s.file("root/apps/monthly/data/report.json", "{}\n");
    let root = s.root_path().to_string_lossy().into_owned();
    let total = as_usize::HISTORY_MAX_RECORDS;
    let versions = as_usize::HISTORY_MAX_VERSIONS;
    // The records span the 29 days before the fake clock's day.
    let now = FakeClock::at_day(DAY).now();
    let first = unix_ms(now - Duration::from_secs(29 * 86_400));
    let step = (unix_ms(now) - first) / total as u64;
    let history = s.path.join("state/history");
    std::fs::create_dir_all(history.join("activity")).unwrap();
    std::fs::create_dir_all(history.join("bytes")).unwrap();
    let busy_every = total / (BUSY * versions);
    for n in 0..total {
        let at = first + n as u64 * step;
        let (target, after) = match n.checked_sub(total - RECORDED) {
            Some(i) => (format!("main:apps/lab/data/{i}.json"), revision(i)),
            None if n % busy_every == 0 => (
                format!("main:apps/busy/data/{}.json", (n / busy_every) % BUSY),
                revision(n + 20_000_000),
            ),
            None => (
                format!("main:apps/other-{}/data/{n}.json", n % OTHERS),
                revision(n + 20_000_000),
            ),
        };
        put(&history, &root, n, at, target, after);
    }
    s
}

#[test]
#[ignore = "benchmark: run in release mode with --ignored"]
fn bench_history_at_its_records_cap() {
    let s = lab();
    let d = s.dispatcher();
    let shell = Principal::shell();
    let agents = rpc(&d, &shell, "catalog.agents", json!({}));
    let fills = &agents["result"]["agents"][0]["fills"];
    let writers = (0..=RECORDED)
        .filter(|&i| fills[i]["writer"].is_string())
        .count();
    assert_eq!(writers, RECORDED, "{agents}");
    row(
        "catalog.agents, 11 fills, one without a record",
        time(20, |_| {
            rpc(&d, &shell, "catalog.agents", json!({}));
        }),
    );
    let clock = Arc::new(FakeClock::at_day(DAY));
    let history = History::open(&ctx(), &s.path.join("state/history"), clock.clone()).unwrap();
    let roots = |id: &SourceId| id.is_main().then(|| s.root_path());
    let recorded: Vec<_> = (0..RECORDED)
        .map(|i| main_ref(&format!("apps/lab/data/{i}.json")))
        .collect();
    let mut with_missing = recorded.clone();
    with_missing.push(main_ref("apps/monthly/data/report.json"));
    row(
        "latest_changes, 10 targets, every one recorded",
        time(20, |_| {
            history.latest_changes(&ctx(), &recorded, &roots).unwrap();
        }),
    );
    row(
        "latest_changes, 11 targets, one without a record",
        time(20, |_| {
            history
                .latest_changes(&ctx(), &with_missing, &roots)
                .unwrap();
        }),
    );
    row(
        "history.list of a Ref without a record",
        time(20, |_| {
            history
                .list(
                    &ctx(),
                    &Filter {
                        target: Some(&main_ref("apps/monthly/data/report.json")),
                        ..Filter::default()
                    },
                    100,
                    &roots,
                    &|_, _| true,
                )
                .unwrap();
        }),
    );
    row(
        "listing the activity folder alone",
        time(20, |_| {
            history.files(&ctx(), ACTIVITY, false).unwrap();
        }),
    );
    row(
        "listing the kept bytes, with sizes and dates",
        time(20, |_| {
            history.files(&ctx(), BYTES, true).unwrap();
        }),
    );
    // Each prune follows ten minutes of the busy agent's writes, whose
    // oldest versions it drops.
    let folder = s.path.join("state/history");
    let root = s.root_path().to_string_lossy().into_owned();
    let mut n = 30_000_000;
    let samples = (0..10)
        .map(|_| {
            clock.advance(Duration::from_secs(600));
            let at = unix_ms(clock.now());
            for _ in 0..BETWEEN_PRUNES {
                for file in 0..BUSY {
                    n += 1;
                    let target = format!("main:apps/busy/data/{file}.json");
                    put(&folder, &root, n, at, target, revision(n));
                }
            }
            let start = Instant::now();
            history.prune(&ctx()).unwrap();
            start.elapsed()
        })
        .collect();
    row("prune after ten minutes of a busy agent's writes", samples);
}
