//! `diagnostics.report` and `diagnostics.list`.

use super::*;
use crate::limits::as_usize;

#[test]
fn a_guest_reports_and_the_log_keeps_it_within_the_rate() {
    let h = Harness::with(|s| s.file("root/apps/w/app.html", "<p>"));
    let (guest, _) = open_guest(&h, "main:apps/w");
    for i in 0..crate::limits::DIAGNOSTICS_RATE_MAX + 5 {
        let report = h.as_(
            &guest,
            "diagnostics.report",
            json!({"level": "error", "message": format!("boom {i}"), "line": 3}),
        );
        assert_eq!(report.unwrap(), json!({}), "answered even when dropped");
    }
    let listed = h.ok("diagnostics.list", json!({"ref": "main:apps/w"}));
    let entries = listed["entries"].as_array().unwrap();
    assert_eq!(entries.len(), as_usize::DIAGNOSTICS_RATE_MAX);
    assert_eq!(entries[0]["level"], "error");
    assert_eq!(entries[0]["line"], 3);
    let logged = tool(
        &h,
        &guest,
        "arti_log",
        json!({"app": "main:apps/w", "level": "warning", "message": "via the tool"}),
    );
    assert_eq!(logged.unwrap(), json!({}));
    let (why, _) = h
        .as_(
            &Principal::shell(),
            "diagnostics.report",
            json!({"level": "info", "message": "x"}),
        )
        .unwrap_err();
    assert_eq!(why, "forbidden", "guests alone report");
    let (why, _) = h.fails("diagnostics.list", json!({"ref": "main:notes"}));
    assert!(why == "unsupported" || why == "not_found", "{why}");
}

#[test]
fn a_standalone_page_reports_as_a_guest_and_its_log_is_listed_as_an_app_s() {
    let h = Harness::with(|s| {
        s.file("root/pages/plan.html", "<!doctype html><p>plan</p>");
        s.file("root/pages/notes.md", "x");
    });
    let (page, _) = open_guest(&h, "main:pages/plan.html");
    let report = h.as_(
        &page,
        "diagnostics.report",
        json!({"level": "warning", "message": "from a page", "line": 7}),
    );
    assert_eq!(report.unwrap(), json!({}));
    let listed = h.ok("diagnostics.list", json!({"ref": "main:pages/plan.html"}));
    assert_eq!(listed["entries"][0]["message"], "from a page");
    assert_eq!(listed["entries"][0]["line"], 7);
    let (why, _) = h.fails("diagnostics.list", json!({"ref": "main:pages/notes.md"}));
    assert_eq!(
        why, "unsupported",
        "a file that is not a page reports nothing"
    );
    let (why, _) = h.fails("diagnostics.list", json!({"ref": "main:pages"}));
    assert_eq!(why, "unsupported", "nor does a folder that is not an app");
}

/// A message or a source longer than its cap is kept cut at it, never
/// refused: the host forwards a guest's log as it came, and a long stack
/// is what a failing app sends (`spec/limits.md`).
#[test]
fn a_long_message_is_kept_cut_and_never_refused() {
    let h = Harness::with(|s| s.file("root/apps/w/app.html", "<p>"));
    let (guest, _) = open_guest(&h, "main:apps/w");
    let long = "é".repeat(as_usize::DIAGNOSTIC_MESSAGE_MAX_BYTES);
    let source = "s".repeat(as_usize::DIAGNOSTIC_SOURCE_MAX_BYTES + 1);
    let report = h.as_(
        &guest,
        "diagnostics.report",
        json!({"level": "error", "message": long, "source": source}),
    );
    assert_eq!(report.unwrap(), json!({}));
    let listed = h.ok("diagnostics.list", json!({"ref": "main:apps/w"}));
    let kept = &listed["entries"][0];
    let message = kept["message"].as_str().unwrap();
    assert!(message.len() <= as_usize::DIAGNOSTIC_MESSAGE_MAX_BYTES);
    assert!(long.starts_with(message) && !message.is_empty());
    let source = kept["source"].as_str().unwrap();
    assert_eq!(source.len(), as_usize::DIAGNOSTIC_SOURCE_MAX_BYTES);
}
