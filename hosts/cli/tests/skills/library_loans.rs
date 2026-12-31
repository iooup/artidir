//! The agent card create-agent shows: `examples/create-agent/library-loans`.

use super::common::{artidir_in_repo, repo, text};
use super::{CREATED, first_json_block, json_file};
use serde_json::{Value, json};

const AGENT: &str = ".agents/skills/artidir/examples/create-agent/library-loans";

#[test]
fn the_agent_card_example_checks_clean_and_fills_the_reading_list() {
    let check = artidir_in_repo(&["check", AGENT, "--strict", "--json"]);
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stdout));
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    let artifacts = report["results"][0]["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 1);
    assert_eq!(
        artifacts[0]["kind"], "folder",
        "a card's folder stays a folder"
    );
    assert_eq!(
        artifacts[0]["manifest"],
        json!({ "arti": 2, "state": "valid" })
    );
    assert_eq!(
        report["summary"],
        json!({ "errors": 0, "warnings": 0, "advisories": 0 })
    );

    let card = json_file(&repo().join(AGENT).join("arti.json"));
    assert_eq!(
        card["agent"]["fills"],
        json!(["main:apps/reading/data/board.json"])
    );
    assert!(
        repo().join(CREATED).join("data/board.json").is_file(),
        "it fills the reading list the create-app task made"
    );
    let skill =
        std::fs::read_to_string(repo().join(".agents/skills/artidir/create-agent.md")).unwrap();
    assert_eq!(
        first_json_block(&skill),
        card,
        "the skill shows the example's card"
    );
}
