//! The diagnostics log: bounded per app, newest first, keyed by root.

use super::{Diagnostics, Entry, Level};
use crate::clock::Clock;
use crate::clock::fake::FakeClock;
use crate::limits::as_usize;
use crate::testing::{DAY, Scratch, ctx, main_ref};
use std::path::Path;
use std::time::Duration;

fn entry(clock: &FakeClock, message: &str) -> Entry {
    Entry {
        at: clock.now(),
        level: Level::Error,
        message: message.to_owned(),
        source: Some("app.html".to_owned()),
        line: Some(3),
    }
}

#[test]
fn entries_list_newest_first_per_app_and_root() {
    let s = Scratch::new();
    let clock = FakeClock::at_day(DAY);
    let d = Diagnostics::open(&ctx(), &s.path.join("diagnostics")).unwrap();
    let (root, other_root) = (Path::new("/w"), Path::new("/elsewhere"));
    let tasks = main_ref("apps/tasks");
    d.record(&ctx(), root, &tasks, &entry(&clock, "first"));
    clock.advance(Duration::from_secs(1));
    d.record(&ctx(), root, &tasks, &entry(&clock, "second"));
    d.record(
        &ctx(),
        root,
        &main_ref("apps/other"),
        &entry(&clock, "elsewhere"),
    );
    let listed = d.list(&ctx(), root, &tasks, 10).unwrap();
    let messages: Vec<&str> = listed.iter().map(|e| e.message.as_str()).collect();
    assert_eq!(messages, ["second", "first"]);
    assert_eq!(listed[0].source.as_deref(), Some("app.html"));
    assert_eq!(listed[0].line, Some(3));
    assert_eq!(d.list(&ctx(), root, &tasks, 1).unwrap().len(), 1);
    assert!(
        d.list(&ctx(), other_root, &tasks, 10).unwrap().is_empty(),
        "keyed by the root too"
    );
    assert!(
        d.list(&ctx(), root, &main_ref("apps/none"), 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn the_log_keeps_its_newest_entries_and_caps_each_message() {
    let s = Scratch::new();
    let clock = FakeClock::at_day(DAY);
    let d = Diagnostics::open(&ctx(), &s.path.join("diagnostics")).unwrap();
    let root = Path::new("/w");
    let app = main_ref("apps/a");
    let max = as_usize::DIAGNOSTICS_MAX_ENTRIES;
    for i in 0..max + 5 {
        d.record(&ctx(), root, &app, &entry(&clock, &format!("m{i}")));
        clock.advance(Duration::from_millis(1));
    }
    let listed = d.list(&ctx(), root, &app, usize::MAX).unwrap();
    assert_eq!(listed.len(), max);
    assert_eq!(listed[0].message, format!("m{}", max + 4));
    assert_eq!(listed[max - 1].message, "m5", "the oldest went first");
    let long = "é".repeat(2000);
    d.record(&ctx(), root, &main_ref("apps/b"), &entry(&clock, &long));
    let kept = &d.list(&ctx(), root, &main_ref("apps/b"), 1).unwrap()[0].message;
    assert!(kept.len() <= as_usize::DIAGNOSTIC_MESSAGE_MAX_BYTES);
    assert!(
        kept.chars().all(|c| c == 'é'),
        "cut on a character boundary"
    );
}
