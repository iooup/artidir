//! `catalog.agents`: each agent's state, its fills, and its runs.

use super::*;
use crate::limits::as_usize;

#[test]
fn an_agent_s_state_follows_the_core_s_clock() {
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:notes/a.md"], "expect": "PT1H" } }"#,
        );
        s.file("root/notes/a.md", "a\n");
    });
    let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(DAY * 86_400);
    let written = |seconds_before_now: i64| {
        let offset = std::time::Duration::from_secs(seconds_before_now.unsigned_abs());
        let time = if seconds_before_now >= 0 {
            now - offset
        } else {
            now + offset
        };
        std::fs::File::options()
            .write(true)
            .open(h.s.path.join("root/notes/a.md"))
            .and_then(|file| file.set_modified(time))
            .unwrap();
    };
    let state = || h.ok("catalog.agents", json!({}))["agents"][0]["state"].clone();
    written(3_600);
    assert_eq!(state(), "on_time", "exactly expect old is on time");
    written(3_601);
    assert_eq!(state(), "late");
    written(-60);
    assert_eq!(state(), "on_time", "a time in the future counts as now");
    assert_eq!(
        h.ok("catalog.agents", json!({}))["agents"][0]["lastWrite"],
        "2026-09-28T00:01:00Z"
    );
}

/// Each fill is held to its own expectation, or the card's: one that
/// stopped makes the agent late though another was just written, and one
/// with a slower rhythm of its own is late only past it.
#[test]
fn each_fill_is_held_to_its_own_expect() {
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "expect": "PT1H", "fills": [
                 "main:notes/a.md", { "ref": "main:notes/b.md", "expect": "P1D" } ] } }"#,
        );
        s.file("root/notes/a.md", "a\n");
        s.file("root/notes/b.md", "b\n");
    });
    let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(DAY * 86_400);
    let written = |rel: &str, seconds_before_now: u64| {
        std::fs::File::options()
            .write(true)
            .open(h.s.path.join("root").join(rel))
            .and_then(|file| {
                file.set_modified(now - std::time::Duration::from_secs(seconds_before_now))
            })
            .unwrap();
    };
    let agent = || h.ok("catalog.agents", json!({}))["agents"][0].clone();
    written("notes/a.md", 60);
    written("notes/b.md", 7_200);
    let a = agent();
    assert_eq!(
        a["state"], "on_time",
        "b's own day holds it, not the card's hour: {a}"
    );
    assert_eq!(a["fills"][0]["expect"], "PT1H");
    assert_eq!(a["fills"][0]["late"], false);
    assert_eq!(a["fills"][1]["expect"], "P1D");
    assert_eq!(a["fills"][1]["late"], false);
    written("notes/b.md", 86_401);
    let a = agent();
    assert_eq!(
        a["state"], "late",
        "b stopped though a was just written: {a}"
    );
    assert_eq!(a["fills"][1]["late"], true);
    assert_eq!(
        a["lastWrite"], "2026-09-27T23:59:00Z",
        "the newest write, as before"
    );
    written("notes/b.md", 60);
    written("notes/a.md", 3_601);
    assert_eq!(agent()["state"], "late", "a is past the card's hour");
}

/// A card without `expect` works on request unless a fill keeps a rhythm
/// of its own; a fill without a file is not late, since nothing says when
/// it began.
#[test]
fn a_fill_s_own_expect_holds_on_a_card_without_one() {
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": [
                 "main:notes/a.md", { "ref": "main:notes/b.md", "expect": "PT1H" },
                 { "ref": "main:notes/none.md", "expect": "PT1H" } ] } }"#,
        );
        s.file("root/notes/a.md", "a\n");
        s.file("root/notes/b.md", "b\n");
    });
    let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(DAY * 86_400);
    let written = |seconds_before_now: u64| {
        std::fs::File::options()
            .write(true)
            .open(h.s.path.join("root/notes/b.md"))
            .and_then(|file| {
                file.set_modified(now - std::time::Duration::from_secs(seconds_before_now))
            })
            .unwrap();
    };
    let agent = || h.ok("catalog.agents", json!({}))["agents"][0].clone();
    written(60);
    let a = agent();
    assert_eq!(a["state"], "on_time", "{a}");
    assert!(a.get("expect").is_none());
    assert!(a["fills"][0].get("expect").is_none() && a["fills"][0].get("late").is_none());
    assert!(
        a["fills"][2].get("late").is_none(),
        "no file, nothing to measure"
    );
    written(3_601);
    assert_eq!(agent()["state"], "late");
}

/// Run records (`spec/format.md` §3.2): the newest `AgentRunsRead` by
/// name, newest first; an interrupted run asks for attention as a failed
/// one does; a record past its bound or with a member out of shape is not
/// valid, and the newest valid one decides.
#[test]
fn an_agent_s_newest_run_records_are_read_newest_first() {
    let record = |outcome: &str, extra: &str| {
        format!(
            r#"{{ "version": 1, "start": "2026-10-06T09:00:00+03:00", "end": "2026-10-06T09:01:00+03:00", "outcome": "{outcome}"{extra} }}"#
        )
    };
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:notes/a.md"] } }"#,
        );
        s.file("root/notes/a.md", "a\n");
        for day in 1..=12 {
            s.file(
                &format!("root/agents/a/runs/202610{day:02}T060000Z.json"),
                &record("ok", ""),
            );
        }
    });
    let agent = || h.ok("catalog.agents", json!({}))["agents"][0].clone();
    let a = agent();
    let names: Vec<String> = a["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|run| {
            run["ref"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(names.len(), as_usize::AGENT_RUNS_READ);
    assert_eq!(names[0], "20261012T060000Z.json", "newest first");
    assert_eq!(names[9], "20261003T060000Z.json");
    assert_eq!(a["state"], "on_request", "an ok run changes nothing: {a}");

    let write = |name: &str, text: &str| {
        std::fs::write(h.s.path.join("root/agents/a/runs").join(name), text).unwrap();
    };
    write("20261013T060000Z-x.json", &record("interrupted", ""));
    assert_eq!(agent()["state"], "failed", "interrupted waits for the user");
    let big = format!(
        r#", "pad": "{}""#,
        "x".repeat(as_usize::AGENT_RUN_MAX_BYTES)
    );
    for (name, text) in [
        ("20261014T060000Z.json", record("ok", &big)),
        ("20261015T060000Z.json", record("ok", r#", "steps": [{ "step": "a", "ok": "yes" }]"#)),
        ("20261016T060000Z.json", record("ok", r#", "wrote": [{ "ref": "main:a", "revision": "abc" }]"#)),
        ("20261017T060000Z.json", record("ok", r#", "note": 7"#)),
        ("20261018T060000Z.json", record("done", "")),
        ("20261019T060000Z.json", r#"{ "version": 2, "start": "2026-10-06T09:00:00Z", "end": "2026-10-06T09:00:00Z", "outcome": "ok" }"#.to_owned()),
    ] {
        write(name, &text);
    }
    let a = agent();
    let valid: Vec<bool> = a["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["valid"] == true)
        .collect();
    assert_eq!(
        valid[..7],
        [false, false, false, false, false, false, true],
        "{a}"
    );
    assert!(a["runs"][0].get("outcome").is_none());
    assert_eq!(a["state"], "failed", "the newest valid record decides");
}

#[test]
fn a_run_record_s_job_is_bounded_in_characters_as_its_other_text_is() {
    let record = |job: &str| {
        format!(
            r#"{{ "version": 1, "start": "2026-10-06T09:00:00Z", "end": "2026-10-06T09:01:00Z", "outcome": "ok", "job": "{job}" }}"#
        )
    };
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:notes/a.md"] } }"#,
        );
        s.file("root/notes/a.md", "a\n");
        s.file(
            "root/agents/a/runs/20261001T060000Z.json",
            &record(&"ب".repeat(64)),
        );
        s.file(
            "root/agents/a/runs/20261002T060000Z.json",
            &record(&"ب".repeat(65)),
        );
    });
    let a = h.ok("catalog.agents", json!({}))["agents"][0].clone();
    let valid: Vec<bool> = a["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["valid"] == true)
        .collect();
    assert_eq!(valid, [false, true], "64 letters of a two-byte script: {a}");
}

#[test]
fn a_fill_that_reaches_outside_what_its_reader_may_read_shows_nothing() {
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:notes/link.md"] } }"#,
        );
        s.file("root/private/secret.md", "secret\n");
        s.dir("root/notes");
    });
    std::os::unix::fs::symlink("../private/secret.md", h.s.path.join("root/notes/link.md"))
        .unwrap();
    let reader = Principal::mcp("client");
    let grant = |rel: &str| {
        Grant::new(
            SourceId::main(),
            Rel::parse(rel).unwrap(),
            OpSet::of(&[Op::Read, Op::List]),
        )
    };
    h.d.mint(Capability {
        principal: reader.clone(),
        grants: vec![grant("agents"), grant("notes")],
        hosts: Vec::new(),
        agent: None,
    });
    let agents = h.as_(&reader, "catalog.agents", json!({})).unwrap();
    let fill = &agents["agents"][0]["fills"][0];
    assert_eq!(fill["readable"], false, "{agents}");
    assert!(fill.get("file").is_none() && fill.get("modified").is_none());
    assert!(!agents.to_string().contains("secret"));
    let shell = h.ok("catalog.agents", json!({}));
    assert_eq!(
        shell["agents"][0]["fills"][0]["file"],
        "main:private/secret.md"
    );
}

/// Who wrote a fill is information from history, at best: when history
/// cannot be read, every agent still shows its state, and no fill names
/// its writer.
#[test]
fn the_agents_show_when_history_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:notes/a.md"] } }"#,
        );
        s.file("root/notes/a.md", "a\n");
    });
    h.ok(
        "file.write",
        json!({"ref": "main:notes/a.md", "content": "b\n", "baseRevision": revision_of("a\n")}),
    );
    let fill = || h.ok("catalog.agents", json!({}))["agents"][0]["fills"][0].clone();
    assert_eq!(fill()["writer"], "shell", "history names the writer");
    let activity = h.s.path.join("state/history/activity");
    std::fs::set_permissions(&activity, std::fs::Permissions::from_mode(0o000)).unwrap();
    let got = h.as_(&Principal::shell(), "catalog.agents", json!({}));
    std::fs::set_permissions(&activity, std::fs::Permissions::from_mode(0o700)).unwrap();
    let agents = got.expect("the agents still show");
    let fill = &agents["agents"][0]["fills"][0];
    assert_eq!(fill["readable"], true);
    assert!(fill.get("writer").is_none(), "{fill}");
}

/// A fill's newest file is digested once while it stays as it is — the
/// same file, size, and time — however often the agents are read; one
/// that changes is digested again.
#[test]
fn a_fill_s_file_is_digested_again_only_when_it_changed() {
    let h = Harness::with(|s| {
        s.file(
            "root/agents/a/arti.json",
            r#"{ "arti": 2, "agent": { "fills": ["main:media"] } }"#,
        );
        s.bytes("root/media/clip.bin", &vec![7u8; 1 << 20]);
    });
    let revision = || h.ok("catalog.agents", json!({}))["agents"][0]["fills"][0].clone();
    let first = revision();
    let digested = h.d.digests.computed();
    assert_eq!(revision(), first);
    assert_eq!(revision(), first);
    assert_eq!(
        h.d.digests.computed(),
        digested,
        "known by its identity, size, and time"
    );
    h.s.bytes("root/media/clip.bin", &vec![8u8; (1 << 20) + 1]);
    let changed = revision();
    assert_ne!(changed["file"], json!(null));
    assert_eq!(
        h.d.digests.computed(),
        digested + 1,
        "a changed file is read again"
    );
}

/// An answer asks what an app is once, however many of its files the cards
/// fill: one more fill adds the look at that fill alone.
#[test]
fn an_app_is_classified_once_for_all_its_fills() {
    let cost = |fills: &str| {
        let h = Harness::with(|s| {
            s.file("root/apps/n/app.html", "<p>");
            s.file("root/apps/n/data/a.json", "{}");
            s.file("root/apps/n/data/b.json", "{}");
            s.file(
                "root/agents/a/arti.json",
                &format!(r#"{{ "arti": 2, "agent": {{ "fills": [{fills}] }} }}"#),
            );
        });
        h.ok("catalog.agents", json!({}));
        let before = crate::catalog::classified();
        let agents = h.ok("catalog.agents", json!({}));
        for fill in agents["agents"][0]["fills"].as_array().unwrap() {
            assert_eq!(fill["app"], "main:apps/n");
            assert_eq!(fill["data"], "valid");
        }
        crate::catalog::classified() - before
    };
    let one = cost(r#""main:apps/n/data/a.json""#);
    let two = cost(r#""main:apps/n/data/a.json", "main:apps/n/data/b.json""#);
    assert_eq!(two, one + 1);
}
