//! What judging a path by what it holds costs the macOS watcher
//! (`spec/events.md` §1), summed up in `docs/performance.md`. Ignored by
//! default; run them in release mode:
//!
//! ```text
//! cargo test -p artidir-core --release -- --ignored --nocapture --test-threads=1 seen::bench
//! ```
//!
//! Each prints a Markdown table row: runs, median, 95th percentile,
//! minimum, and maximum, in microseconds, or milliseconds for a burst.

use super::*;
use crate::testing::{Scratch, ctx, rel, time};
use notify::EventKind;
use notify::event::CreateKind;
use std::ffi::OsStr;
use std::path::PathBuf;

/// Prints a row as `testing::row` does, in microseconds, with the maximum.
fn row(label: &str, samples: Vec<Duration>) {
    row_in(label, samples, 1e6, 1);
}

/// Prints a row with each sample times `scale`, to `places` decimals.
fn row_in(label: &str, mut samples: Vec<Duration>, scale: f64, places: usize) {
    samples.sort_unstable();
    let n = samples.len();
    let at = |d: Duration| format!("{:.places$}", d.as_secs_f64() * scale);
    println!(
        "| {label} | {n} | {} | {} | {} | {} |",
        at(samples[n / 2]),
        at(samples[(n * 95).div_ceil(100).saturating_sub(1)]),
        at(samples[0]),
        at(samples[n - 1])
    );
}

/// A root whose `data/` holds `entries` files, the last two
/// `data/z.json` and `data/été.json`, with every name as the folder lists
/// it, in the Unicode form the volume lists it in.
fn folder(entries: usize) -> (Scratch, Root, Vec<u8>, Vec<Vec<u8>>) {
    let s = Scratch::new();
    for i in 0..entries - 2 {
        s.file(&format!("root/data/{i:05}.json"), "{}");
    }
    s.file("root/data/z.json", "{}");
    s.file("root/data/\u{e9}t\u{e9}.json", "{}");
    let names = std::fs::read_dir(s.root_path().join("data"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().as_bytes().to_vec())
        .filter(|name| !name.starts_with(b"._"))
        .collect();
    let root = s.root();
    let base = root.real_path().unwrap();
    (s, root, base, names)
}

#[test]
#[ignore = "benchmark: run in release mode with --ignored"]
fn bench_judging_by_what_a_path_holds() {
    for entries in [100, 4096] {
        let (_s, root, base, names) = folder(entries);
        let samples = time(200, |_| {
            Listed::folders(&ctx(), &root, &[rel("data")], SystemTime::now());
        });
        row(
            &format!("a folder's listing, before the state, {entries} entries (µs)"),
            samples,
        );
        let samples: Vec<Duration> = (0..200)
            .map(|_| {
                let seen = Seen::new(root.try_clone().unwrap());
                let listed =
                    Listed::folders(&ctx(), &root, &[rel("data")], SystemTime::now()).pop();
                let started = Instant::now();
                let open = root.open_dir(&ctx(), &rel("data")).unwrap();
                seen.watch(&rel("data"), &open, listed, SystemTime::now());
                started.elapsed()
            })
            .collect();
        row(
            &format!("its first watch, under the state, {entries} entries (µs)"),
            samples,
        );
        let seen = Seen::new(root.try_clone().unwrap());
        let listed = Listed::folders(&ctx(), &root, &[rel("data")], SystemTime::now()).pop();
        let open = root.open_dir(&ctx(), &rel("data")).unwrap();
        seen.watch(&rel("data"), &open, listed, SystemTime::now());
        let event = |name: &[u8]| {
            let mut path = base.clone();
            path.extend_from_slice(b"/data/");
            path.extend_from_slice(name);
            let path = PathBuf::from(OsStr::from_bytes(&path));
            notify::Event::new(EventKind::Create(CreateKind::File)).add_path(path)
        };
        let samples = time(5_000, |_| {
            let told = seen.report(&base, Ok(event(b"z.json")), SystemTime::now());
            assert!(matches!(told, Some(Event::Same(_))));
        });
        row(
            &format!("an event for an unchanged file, {entries} entries (µs)"),
            samples,
        );
        let other = names.iter().find(|name| !name.is_ascii()).unwrap();
        let samples = time(5_000, |_| {
            let told = seen.report(&base, Ok(event(other)), SystemTime::now());
            assert!(matches!(told, Some(Event::Same(_))));
        });
        row(
            &format!(
                "an event for an unchanged file named with other letters, {entries} entries (µs)"
            ),
            samples,
        );
        let samples = time(5, |_| {
            for name in &names {
                let told = seen.report(&base, Ok(event(name)), SystemTime::now());
                assert!(matches!(told, Some(Event::Same(_))));
            }
        });
        row_in(
            &format!("a burst of one event for each of its {entries} files (ms)"),
            samples,
            1e3,
            2,
        );
        let samples = time(5_000, |_| {
            let told = seen.report(&base, Ok(event(b"gone.json")), SystemTime::now());
            assert_eq!(told, Some(Event::Changed(vec![rel("data/gone.json")])));
        });
        row(
            &format!("an event for a file not there, {entries} entries (µs)"),
            samples,
        );
    }
}
