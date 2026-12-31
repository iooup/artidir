//! Storage benchmarks (`spec/refs-and-storage.md` §4 and §5.1), recorded in
//! `docs/performance.md`. Ignored by default; run them in release mode:
//!
//! ```text
//! cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 store::bench
//! ```
//!
//! Each prints Markdown table rows: runs, median, 95th percentile, and
//! minimum. Timings use the wall clock and nothing is asserted; reads are
//! measured with the file in the page cache.

use super::{Guards, NoHistory, Revision, read, replace_flushing};
use crate::clock::SystemClock;
use crate::fsroot::Durability;
use crate::history::History;
use crate::limits::as_usize;
use crate::policy::PrincipalKind;
use crate::testing::{Scratch, all, ctx, rel, row, time};
use std::sync::Arc;

const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

/// Bytes that vary, so nothing compresses or deduplicates them.
fn bytes(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

#[test]
#[ignore = "benchmark: run in release mode with --ignored"]
fn bench_reads() {
    let s = Scratch::new();
    let root = s.root();
    let max = as_usize::READ_MAX_BYTES;
    for (label, size, runs) in [
        ("1 KiB", KIB, 2000),
        ("1 MiB", MIB, 200),
        ("50 MiB", max, 10),
    ] {
        let content = bytes(size, 1);
        s.bytes("root/file.bin", &content);
        let file = rel("file.bin");
        read(&ctx(), &root, &file, crate::limits::READ, &all).unwrap();
        let samples = time(runs, |_| {
            read(&ctx(), &root, &file, crate::limits::READ, &all).unwrap();
        });
        row(&format!("read + digest, {label}"), samples);
        if size == max {
            let samples = time(runs, |_| {
                Revision::of(&content);
            });
            row("digest alone, 50 MiB", samples);
        }
    }
    for i in 0..1000 {
        s.bytes(&format!("root/data/{i:04}.json"), &bytes(KIB, i));
    }
    let files: Vec<_> = (0..1000)
        .map(|i| rel(&format!("data/{i:04}.json")))
        .collect();
    let samples = time(10, |_| {
        for file in &files {
            read(&ctx(), &root, file, crate::limits::READ, &all).unwrap();
        }
    });
    row("1,000 files of 1 KiB, each read once (total)", samples);
}

#[test]
#[ignore = "benchmark: run in release mode with --ignored"]
fn bench_replace() {
    let s = Scratch::new();
    let root = s.root();
    let root_path = s.root_path();
    let history =
        History::open(&ctx(), &s.path.join("state/history"), Arc::new(SystemClock)).unwrap();
    let file = rel("data/doc.json");
    let runs = 60;
    for (label, size) in [("1 KiB", KIB), ("1 MiB", MIB)] {
        for (flush, name) in [
            (Durability::Ordered, "ordered (F_BARRIERFSYNC)"),
            (Durability::Full, "full (F_FULLFSYNC)"),
        ] {
            s.bytes("root/data/doc.json", &bytes(size, 0));
            let mut base = Revision::of(&bytes(size, 0));
            let contents: Vec<Vec<u8>> = (0..runs + 3)
                .map(|i| bytes(size, 1000 + i as u64))
                .collect();
            let keeper = history.recording(PrincipalKind::Shell, &root_path);
            let mut samples = time(runs + 3, |i| {
                let guards = Guards {
                    allow: &all,
                    check: &super::unchecked,
                    keeper: &keeper,
                    echo: &super::NoEcho,
                };
                let written =
                    replace_flushing(&ctx(), &root, &file, &contents[i], &base, guards, flush)
                        .unwrap();
                base = written.revision;
            });
            samples.drain(..3);
            row(
                &format!("replace {label}, history on, temporary file {name}"),
                samples,
            );
        }
    }
    s.bytes("root/data/doc.json", &bytes(MIB, 0));
    let mut base = Revision::of(&bytes(MIB, 0));
    let contents: Vec<Vec<u8>> = (0..runs).map(|i| bytes(MIB, 5000 + i as u64)).collect();
    let samples = time(runs, |i| {
        let guards = Guards {
            allow: &all,
            check: &super::unchecked,
            keeper: &NoHistory,
            echo: &super::NoEcho,
        };
        let written = replace_flushing(
            &ctx(),
            &root,
            &file,
            &contents[i],
            &base,
            guards,
            Durability::Ordered,
        )
        .unwrap();
        base = written.revision;
    });
    row(
        "replace 1 MiB, history off, temporary file ordered",
        samples,
    );
}
