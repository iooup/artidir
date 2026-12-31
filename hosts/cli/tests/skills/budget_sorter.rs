//! The suggester: `examples/create-agent/budget-sorter`.

use super::common::{repo, text};
use super::{
    TEMPLATES, agent_state, copy_dir, copy_of, installed, json_file, kept_copy, outside_state,
    run_sh, scratch,
};
use serde_json::{Value, json};

const SORTER: &str = ".agents/skills/artidir/examples/create-agent/budget-sorter";

/// A stand-in for the coding agent's CLI as the suggester runs it: it
/// checks it was given no tools at all, logs the payees it was shown, and
/// suggests by their number — School and kids for the bookstore, Transport
/// with words the payee does not hold for the taxi, a category the plan
/// does not name for the card payment, nothing for the rest — or, with
/// `FAKE_AGENT=fail`, ends without a result.
const FAKE_SORTER: &str = include_str!("stand-ins/budget-sorter.py");

/// The suggester example is its template filled: the template's own part
/// as it is, and only `pending` and `valid` written for the Budget.
#[test]
fn the_sorter_example_is_its_template_filled() {
    let read = |path: &str| std::fs::read_to_string(repo().join(path)).unwrap();
    let fill = |text: String| {
        text.replace("{{NAME}}", "Budget sorter")
            .replace("{{APP_REF}}", "main:apps/budget")
            .replace("{{WHEN}}", "every morning")
            .replace(
                "{{WHAT_IT_SUGGESTS}}",
                "a category for each payment To sort, and the words a rule could file it by,",
            )
    };
    assert_eq!(
        read(&format!("{SORTER}/record.py")),
        read(&format!("{TEMPLATES}/record.py"))
    );
    assert_eq!(
        read(&format!("{SORTER}/run/run.sh")),
        read(&format!("{TEMPLATES}/run/run.sh")).replace("{{COMMAND}}", "python3 worker.py")
    );
    assert_eq!(
        read(&format!("{SORTER}/TASK.md")),
        fill(read(&format!("{TEMPLATES}/suggester/TASK.md")))
    );
    assert_eq!(
        read(&format!("{SORTER}/arti.json")),
        fill(installed(&read(&format!(
            "{TEMPLATES}/suggester/arti.json"
        )))),
        "its schedule installed"
    );
    let prompt = read(&format!("{SORTER}/PROMPT.md"));
    let template = read(&format!("{TEMPLATES}/suggester/PROMPT.md"));
    let (before, after) = template.split_once("{{WHAT_TO_SUGGEST}}").unwrap();
    assert!(
        prompt.starts_with(before) && prompt.ends_with(after),
        "only what to suggest is the agent's own"
    );
    let template = fill(read(&format!("{TEMPLATES}/suggester/worker.py")));
    let example = read(&format!("{SORTER}/worker.py"));
    let head = |text: &str| text[..text.find("def pending(").unwrap_or(0)].to_owned();
    let tail = |text: &str| text[text.find("def now():").unwrap()..].to_owned();
    assert_eq!(
        tail(&example),
        tail(&template),
        "the template's own part is kept"
    );
    assert_eq!(
        head(&example)
            .replace("import re\n", "")
            .replace("import unicodedata\n", "")
            .replace(
                &example[example.find("# How many months").unwrap()
                    ..example.find("def pending(").unwrap()],
                ""
            ),
        head(&template)
    );
    assert!(!example.contains("NotImplementedError"));
}

/// The budget sorter suggests and never files. It asks the agent about
/// each payment To sort that nothing covers yet, keeps a suggestion only
/// for a category the plan names and words the payee holds, and writes
/// the month's suggestions file through artidir — never a month, never the
/// plan. A suggestion the user dismissed stays dismissed and one whose
/// entry was filed goes, without asking again; a payment the agent passed
/// on is not asked about again; a failed agent writes nothing; and a run
/// with nothing new records nothing.
#[test]
fn the_sorter_example_suggests_and_never_files() {
    let s = scratch();
    let budget = s.0.join("ws/apps/budget");
    let from = repo().join("examples/apps/budget");
    for rel in [
        "app.html",
        "arti.json",
        "README.md",
        "data/budget.json",
        "data/months/2026-08.json",
        "data/months/2026-09.json",
    ] {
        std::fs::create_dir_all(budget.join(rel).parent().unwrap()).unwrap();
        std::fs::copy(from.join(rel), budget.join(rel)).unwrap();
    }
    copy_dir(&from.join("schemas"), &budget.join("schemas"));
    let agent = s.0.join("ws/agents/budget-sorter");
    copy_dir(&repo().join(SORTER), &agent);
    s.file("fake-claude", FAKE_SORTER);
    // `CLAUDE` names python3, and the stand-in is its first argument.
    let worker = agent.join("worker.py");
    let source = std::fs::read_to_string(&worker).unwrap().replace(
        r#"os.environ.get("CLAUDE", "claude"), "-p""#,
        &format!(
            r#"os.environ.get("CLAUDE", "claude"), "{}", "-p""#,
            s.0.join("fake-claude").display()
        ),
    );
    std::fs::write(&worker, source).unwrap();
    let run = |mode: &str| {
        let out = run_sh(&copy_of(&s, &agent), &agent)
            .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
            .env("ARTIDIR_STATE_DIR", s.0.join("state"))
            .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
            .env("CLAUDE", "/usr/bin/python3")
            .env("FAKE_AGENT", mode)
            .env("FAKE_LOG", s.0.join("shown.log"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    };
    let shown = || -> Vec<Value> {
        std::fs::read_to_string(s.0.join("shown.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let suggestions = || json_file(&budget.join("data/suggestions/2026-09.json"));
    let state = |file: &Value| -> Vec<(String, Value)> {
        file["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["for"].as_str().unwrap().to_owned(), s["status"].clone()))
            .collect()
    };
    let runs = || {
        let mut names: Vec<String> = std::fs::read_dir(agent.join("runs"))
            .map(|d| {
                d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };
    let month = budget.join("data/months/2026-09.json");
    let september = std::fs::read(&month).unwrap();
    let plan = std::fs::read(budget.join("data/budget.json")).unwrap();

    let kept = outside_state(&agent);
    let copy = kept_copy(&s, &agent);
    run("ok");
    assert_eq!(
        shown(),
        [json!([
            "Bookstore — school supplies",
            "مشوار تاكسي",
            "POS 4471 JED",
            "TRF 88213"
        ])],
        "the spending To sort, oldest first; August has none"
    );
    let first = suggestions();
    assert_eq!(first["month"], "2026-09");
    assert_eq!(first["by"], "Budget sorter");
    assert_eq!(
        first["suggestions"],
        json!([
            { "for": "2609-34", "category": "kids", "match": "Bookstore", "why": "School supplies." },
            { "for": "2609-35", "category": "transport", "why": "مشوار" }
        ]),
        "words the payee does not hold are dropped, and so is a category the plan does not name"
    );
    assert_eq!(first["passed"], json!(["2609-30", "2609-32"]));
    assert_eq!(std::fs::read(&month).unwrap(), september, "it never files");
    assert_eq!(
        std::fs::read(budget.join("data/budget.json")).unwrap(),
        plan
    );
    assert!(!budget.join("data/suggestions/2026-08.json").exists());
    assert_eq!(runs().len(), 1);
    let record = json_file(&agent.join("runs").join(&runs()[0]));
    assert_eq!(record["outcome"], "ok");
    assert_eq!(record["note"], "2 new suggestions");

    run("ok");
    assert_eq!(runs().len(), 1, "nothing new records nothing");
    assert_eq!(shown().len(), 1, "what it passed on is not asked again");

    // The user dismisses the taxi and files the bookstore, as the page does.
    let mut dismissed = suggestions();
    dismissed["suggestions"][1]["status"] = json!("dismissed");
    s.file(
        "ws/apps/budget/data/suggestions/2026-09.json",
        &dismissed.to_string(),
    );
    let mut filed: Value = serde_json::from_slice(&september).unwrap();
    for entry in filed["entries"].as_array_mut().unwrap() {
        if entry["id"] == "2609-34" {
            entry["category"] = json!("kids");
        }
    }
    s.file(
        "ws/apps/budget/data/months/2026-09.json",
        &filed.to_string(),
    );
    run("ok");
    assert_eq!(shown().len(), 1, "nothing new to ask about");
    assert_eq!(
        state(&suggestions()),
        [("2609-35".to_owned(), json!("dismissed"))],
        "the filed entry's suggestion goes; the dismissed one stays"
    );
    assert_eq!(runs().len(), 2);

    // A new payment To sort is the only thing asked about.
    filed["entries"].as_array_mut().unwrap().push(json!({ "id": "2609-36", "date": "2026-09-30", "payee": "Bookstore — notebooks", "amount": 30, "source": "import" }));
    s.file(
        "ws/apps/budget/data/months/2026-09.json",
        &filed.to_string(),
    );
    run("fail");
    let failed = json_file(&agent.join("runs").join(&runs()[2]));
    assert_eq!(failed["outcome"], "failed", "{failed}");
    assert_eq!(
        state(&suggestions()),
        [("2609-35".to_owned(), json!("dismissed"))],
        "a failed agent writes nothing"
    );
    run("ok");
    assert_eq!(shown()[1], shown()[2], "the failed run showed the same");
    assert_eq!(shown()[2], json!(["Bookstore — notebooks"]));
    assert_eq!(
        state(&suggestions()),
        [
            ("2609-35".to_owned(), json!("dismissed")),
            ("2609-36".to_owned(), Value::Null)
        ]
    );
    assert_eq!(
        std::fs::read_to_string(&month).unwrap(),
        filed.to_string(),
        "it never files"
    );
    assert!(!agent.join("state/lock").exists());
    let shown_in_artidir = agent_state(&s, "budget-sorter");
    assert_eq!(shown_in_artidir["state"], "on_request");
    assert_eq!(shown_in_artidir["runs"][0]["outcome"], "ok");
    assert_eq!(shown_in_artidir["runs"][0]["note"], "1 new suggestion");
    assert_eq!(
        shown_in_artidir["fills"][0]["file"],
        "main:apps/budget/data/suggestions/2026-09.json"
    );

    let check = s.artidir(
        &[
            "check",
            "agents/budget-sorter",
            "apps/budget",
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
