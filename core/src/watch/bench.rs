//! Watch benchmarks: what the watch's record of the core's own writes costs
//! a write (`spec/events.md` §3), summed up in `docs/performance.md`.
//! Ignored by default; run them in release mode:
//!
//! ```text
//! cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 watch::bench
//! ```
//!
//! Each prints a Markdown table row: runs, median, 95th percentile,
//! minimum, and maximum, in microseconds. The watch keeps `WRITES_MAX`
//! paths, its most, written a moment before, and a subscription watches
//! the root, so that each write is recorded and kept.

use super::{Target, WRITES_MAX, Watch};
use crate::fsroot::Root;
use crate::policy::Principal;
use crate::refs::Ref;
use crate::store::{self, Guards, NoEcho, NoHistory, Revision};
use crate::testing::{Scratch, all, ctx, rel, time};
use std::sync::Arc;
use std::time::Duration;

/// A watch on `root` whose shell watches `data/doc.json`, keeping the
/// records of `WRITES_MAX - 1` other paths: with that file's, its most.
fn full(root: &Arc<Root>) -> Watch {
    let watch = Watch::by_hand(Duration::from_millis(50), 16);
    let doc = Ref::new(root.source().clone(), rel("data/doc.json"));
    watch
        .subscribe(
            &ctx(),
            &Principal::shell(),
            root,
            &Target::Files(vec![doc]),
            &|_| true,
        )
        .unwrap();
    let revision = Revision::of(b"x");
    for i in 0..WRITES_MAX - 1 {
        watch
            .expect(
                root,
                &rel(&format!("data/{i}.json")),
                Some(revision.clone()),
                &Principal::shell(),
            )
            .settle();
    }
    watch
}

/// Prints a row as `testing::row` does, in microseconds, with the maximum.
fn row(label: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let n = samples.len();
    let us = |d: Duration| format!("{:.1}", d.as_secs_f64() * 1e6);
    println!(
        "| {label} | {n} | {} | {} | {} | {} |",
        us(samples[n / 2]),
        us(samples[(n * 95).div_ceil(100).saturating_sub(1)]),
        us(samples[0]),
        us(samples[n - 1])
    );
}

#[test]
#[ignore = "benchmark: run in release mode with --ignored"]
fn bench_own_writes() {
    let s = Scratch::new();
    s.bytes("root/data/doc.json", b"0");
    let root = Arc::new(s.root());
    let watch = full(&root);
    let shell = Principal::shell();
    let doc = rel("data/doc.json");
    let revision = Revision::of(b"1");
    let samples = time(20_000, |_| {
        watch
            .expect(&root, &doc, Some(revision.clone()), &shell)
            .settle();
    });
    row(
        "the watch's record of one write, 4,096 paths kept (µs)",
        samples,
    );
    assert_eq!(watch.writes(), WRITES_MAX, "the records stayed at the cap");

    // Each write a path not kept yet. The first passes the cap and drops
    // down to three quarters of it at once, and so does every one after
    // the quarter it freed has filled again.
    let fresh: Vec<_> = (0..20_000)
        .map(|i| rel(&format!("data/new/{i}.json")))
        .collect();
    let samples = time(fresh.len(), |i| {
        watch
            .expect(&root, &fresh[i], Some(revision.clone()), &shell)
            .settle();
    });
    let period = WRITES_MAX - WRITES_MAX * 3 / 4 + 1;
    let sweeps: Vec<Duration> = samples.iter().step_by(period).copied().collect();
    row(
        "the watch's record of a write to a new path, at the cap (µs)",
        samples,
    );
    row(
        &format!("those of them that drop a quarter, one in {period} (µs)"),
        sweeps,
    );
    assert_eq!(
        watch.writes(),
        WRITES_MAX * 3 / 4 + (fresh.len() - 1) % period
    );

    let runs = 300;
    let contents: Vec<Vec<u8>> = (0..runs + 1)
        .map(|i| format!("{i:01024}").into_bytes())
        .collect();
    for watched in [false, true] {
        s.bytes("root/data/doc.json", &contents[runs]);
        let mut base = Revision::of(&contents[runs]);
        let samples = time(runs, |i| {
            let echo = watch.echo(&root, &shell);
            let guards = Guards {
                allow: &all,
                check: &store::unchecked,
                keeper: &NoHistory,
                echo: if watched { &echo } else { &NoEcho },
            };
            let written =
                store::replace_checked(&ctx(), &root, &doc, &contents[i], &base, guards).unwrap();
            base = written.revision;
        });
        let label = if watched {
            "replace 1 KiB, recorded by the watch (µs)"
        } else {
            "replace 1 KiB, no watch (µs)"
        };
        row(label, samples);
    }
}
