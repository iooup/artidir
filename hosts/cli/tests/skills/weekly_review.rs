//! The scheduled producer: `examples/create-agent/weekly-review`.

use super::common::{repo, text};
use super::{
    TEMPLATES, agent_state, copy_dir, json_file, kept_copy, outside_state, run_sh, scratch,
};
use serde_json::json;

const REVIEW: &str = ".agents/skills/artidir/examples/create-agent/weekly-review";

/// A stand-in for Claude Code as a producer's runner starts it: it checks
/// that its prompt is the example's task and that its tools are narrow,
/// then does what the task asks through the artidir command the test
/// names — reads the board and the month, creates the week's report and
/// the tasks it proposes, leaving each as it is when an earlier run wrote
/// it — and ends with a result.
const FAKE_REVIEW: &str = include_str!("stand-ins/weekly-review.py");

/// The producer example is its template filled: the same task with the
/// reads, the writes, and the work said; the card's fills, the weekly one
/// held to its own expectation; and a runner whose last lines name the
/// work folder by the folder's own path and give Claude Code `Bash` alone,
/// `artidir get`, Write into that folder, and `artidir put` into what it
/// writes.
#[test]
fn the_review_example_is_its_template_filled() {
    let read = |path: &str| std::fs::read_to_string(repo().join(path)).unwrap();
    assert_eq!(
        read(&format!("{REVIEW}/record.py")),
        read(&format!("{TEMPLATES}/record.py"))
    );
    let task = read(&format!("{REVIEW}/TASK.md"));
    let template = read(&format!("{TEMPLATES}/scheduled-producer/TASK.md"));
    let mut rest = task.as_str();
    for literal in template
        .split("{{")
        .map(|part| part.split_once("}}").map_or(part, |(_, after)| after))
    {
        let at = rest
            .find(literal)
            .unwrap_or_else(|| panic!("TASK.md keeps {literal:?}"));
        rest = &rest[at + literal.len()..];
    }
    assert!(!task.contains("{{"), "TASK.md is filled");
    let card = json_file(&repo().join(REVIEW).join("arti.json"));
    let template = json_file(&repo().join(TEMPLATES).join("scheduled-producer/arti.json"));
    assert_eq!(card["icon"], template["icon"]);
    assert_eq!(card["agent"]["where"], template["agent"]["where"]);
    assert_eq!(
        card["agent"]["fills"],
        json!([{ "ref": "main:apps/notebook/data/reviews", "expect": "P8D" }, "main:apps/tasks/data/inbox"])
    );
    assert!(
        card["agent"].get("expect").is_none(),
        "only the report is held to a rhythm"
    );
    let runner = read(&format!("{REVIEW}/run/run.sh"));
    let template = read(&format!("{TEMPLATES}/run/run.sh"));
    let (head, _) = template.split_once("{{COMMAND}}").unwrap();
    let command = runner
        .strip_prefix(head)
        .expect("the template's lines above its command");
    let (lines, last) = command.trim_end().rsplit_once('\n').unwrap();
    let readme = read(&format!("{TEMPLATES}/README.md"));
    for line in lines.lines() {
        let line = line.replace("--job review", "--job produce");
        assert!(readme.contains(&format!("\n   {line}\n")), "{line}");
    }
    assert!(
        last.starts_with(r#"python3 record.py --job review --result --timeout 1800 -- "${CLAUDE:-claude}" -p "$(cat TASK.md; printf '\nYour work folder, state/work/, is %s.\n' "$work")" --tools Bash,Write"#),
        "{last}"
    );
    assert!(
        last.contains(r#" --allowedTools "Bash(artidir get *)" "$rule" "#),
        "{last}"
    );
}

/// The weekly review runs as `run/run.sh` runs it: the runner hands the
/// task to the coding agent with its narrow tools, the agent's writes go
/// through artidir — the week's review into the notebook and the tasks it
/// proposes into the tasks app's inbox, each created once — and the run is
/// recorded from the agent's result. A second run the same day changes
/// nothing it wrote, and nothing it reads changes.
#[test]
fn the_review_example_writes_the_week_once() {
    use std::os::unix::fs::PermissionsExt;
    let s = scratch();
    for (app, rels) in [
        (
            "tasks",
            &["app.html", "arti.json", "README.md", "data/board.json"][..],
        ),
        (
            "budget",
            &[
                "app.html",
                "arti.json",
                "README.md",
                "data/budget.json",
                "data/months/2026-09.json",
            ][..],
        ),
    ] {
        let from = repo().join("examples/apps").join(app);
        let to = s.0.join("ws/apps").join(app);
        for rel in rels {
            std::fs::create_dir_all(to.join(rel).parent().unwrap()).unwrap();
            std::fs::copy(from.join(rel), to.join(rel)).unwrap();
        }
        if from.join("schemas").exists() {
            copy_dir(&from.join("schemas"), &to.join("schemas"));
        }
    }
    copy_dir(
        &repo().join("templates/notebook"),
        &s.0.join("ws/apps/notebook"),
    );
    let agent = s.0.join("ws/agents/weekly-review");
    copy_dir(&repo().join(REVIEW), &agent);
    s.file("fake-claude", FAKE_REVIEW);
    let fake = s.0.join("fake-claude");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = |from: &std::path::Path| {
        let out = run_sh(from, &agent)
            .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
            .env("CLAUDE", &fake)
            .env("FAKE_TODAY", "2026-10-04")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(
            text(&out.stdout).contains("RESULT: ok"),
            "{}",
            text(&out.stdout)
        );
    };
    let board = std::fs::read(s.0.join("ws/apps/tasks/data/board.json")).unwrap();
    let month = std::fs::read(s.0.join("ws/apps/budget/data/months/2026-09.json")).unwrap();
    let report =
        s.0.join("ws/apps/notebook/data/reviews/2026-10-04-weekly-review.html");
    let proposed =
        s.0.join("ws/apps/tasks/data/inbox/2026-10-04-weekly-review.txt");

    let kept = outside_state(&agent);
    let copy = kept_copy(&s, &agent);
    run(&copy);
    let written = std::fs::read_to_string(&report).unwrap();
    assert!(
        written.contains("<title>Week 40 review</title>"),
        "{written}"
    );
    assert!(written.contains("Send the quarterly tax estimate"));
    assert!(written.contains("4 entries wait To sort"));
    assert_eq!(
        std::fs::read_to_string(&proposed).unwrap(),
        "File the 4 entries To sort in Budget\n"
    );
    let records = || {
        let mut names: Vec<String> = std::fs::read_dir(agent.join("runs"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let first = json_file(&agent.join("runs").join(&records()[0]));
    assert_eq!(first["outcome"], "ok");
    assert_eq!(first["job"], "review");

    // Run by hand, from the agent's own folder, it names its work folder
    // there.
    std::fs::write(&proposed, "Taken by the tasks app\n").unwrap();
    run(&agent);
    assert_eq!(
        std::fs::read_to_string(&report).unwrap(),
        written,
        "created once"
    );
    assert_eq!(
        std::fs::read_to_string(&proposed).unwrap(),
        "Taken by the tasks app\n",
        "never written over"
    );
    assert_eq!(records().len(), 2);
    assert_eq!(
        std::fs::read(s.0.join("ws/apps/tasks/data/board.json")).unwrap(),
        board
    );
    assert_eq!(
        std::fs::read(s.0.join("ws/apps/budget/data/months/2026-09.json")).unwrap(),
        month
    );
    assert!(!agent.join("state/lock").exists());
    let shown_in_artidir = agent_state(&s, "weekly-review");
    assert_eq!(shown_in_artidir["state"], "on_time", "{shown_in_artidir}");
    assert_eq!(shown_in_artidir["runs"][0]["job"], "review");
    assert_eq!(shown_in_artidir["fills"][0]["expect"], "P8D");
    assert_eq!(
        shown_in_artidir["fills"][0]["file"],
        "main:apps/notebook/data/reviews/2026-10-04-weekly-review.html"
    );
    assert_eq!(shown_in_artidir["fills"][0]["writer"], "cli");

    let check = s.artidir(
        &[
            "check",
            "agents/weekly-review",
            "apps/notebook",
            "--strict",
            "--json",
        ],
        "",
    );
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stdout));
    assert_eq!(
        outside_state(&agent),
        kept,
        "a run wrote in its folder outside state/ and runs/"
    );
    assert_eq!(outside_state(&copy), kept, "a run wrote in its kept copy");
}

/// A path Claude Code would read in a rule as more than a path is never
/// written into one: run from the copy, a producer whose folder's path
/// holds one starts no coding agent, and its record says why.
#[test]
fn a_producer_whose_folder_a_rule_cannot_name_starts_no_coding_agent() {
    let s = scratch();
    let agent = s.0.join("w[x]/agents/weekly-review");
    copy_dir(&repo().join(REVIEW), &agent);
    use std::os::unix::fs::PermissionsExt;
    s.file("fake-claude", FAKE_REVIEW);
    std::fs::set_permissions(
        s.0.join("fake-claude"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let copy = kept_copy(&s, &agent);
    let out = run_sh(&copy, &agent)
        .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("w[x]"))
        .env("CLAUDE", s.0.join("fake-claude"))
        .env("FAKE_TODAY", "2026-10-04")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(!text(&out.stdout).contains("Wrote the review"));
    let records: Vec<_> = std::fs::read_dir(agent.join("runs"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(records.len(), 1);
    let record = json_file(&records[0]);
    assert_eq!(record["outcome"], "failed");
    assert_eq!(record["job"], "review");
    let note = record["note"].as_str().unwrap();
    assert!(note.contains("move or rename"), "{note}");
    assert!(!agent.join("state/lock").exists());
}
