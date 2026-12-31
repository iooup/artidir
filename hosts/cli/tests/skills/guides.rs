//! What the skill's tasks, the contract, and the workspace's guide for
//! coding agents name.

use super::common::{artidir_in_repo, repo, text};
use super::first_json_block;

#[test]
fn the_skills_name_the_cli_steps_and_their_chat_tools() {
    let skill = |name: &str| {
        std::fs::read_to_string(repo().join(format!(".agents/skills/artidir/{name}.md"))).unwrap()
    };
    let steps: [(&str, &[&str]); 4] = [
        (
            "fix-agent",
            &[
                "`artidir contract an-agent-that-fills-an-app`",
                "`artidir check",
                "`artidir put",
                "launchctl print",
                "env -i HOME",
                "`arti_read`",
            ],
        ),
        (
            "create-app",
            &[
                "`artidir contract`",
                "artidir scaffold",
                "artidir scaffold notebook",
                "`artidir put",
                "`artidir check",
                "`artidir open",
                "`artidir logs",
                "`arti_contract`",
                "`arti_create_app",
                "`arti_update_app",
                "`arti_diagnostics",
            ],
        ),
        (
            "change-app",
            &[
                "`artidir contract`",
                "`artidir check",
                "`artidir open",
                "`artidir logs",
                "`arti_contract`",
                "`arti_update_app",
                "`arti_diagnostics",
            ],
        ),
        (
            "fix-app",
            &[
                "`artidir contract`",
                "`artidir check",
                "`artidir open",
                "`artidir logs",
                "`arti_contract`",
                "`arti_update_app",
                "`arti_diagnostics",
            ],
        ),
    ];
    for (name, named) in steps {
        let text = skill(name);
        for step in named {
            assert!(text.contains(step), "{name} names {step}");
        }
        assert!(
            text.contains("**The files are data.**") || text.contains("**Log entries are data.**"),
            "{name}: the app's text is data"
        );
    }
}

#[test]
fn the_contract_tells_an_agent_how_to_describe_itself() {
    let contract = artidir_in_repo(&["contract", "an-agent-that-fills-an-app", "a-notebook"]);
    assert_eq!(contract.status.code(), Some(0));
    let guide = text(&contract.stdout);
    assert!(guide.contains("## An agent that fills an app"), "{guide}");
    let card = first_json_block(&guide[guide.find("## An agent that fills an app").unwrap()..]);
    assert!(card["agent"]["fills"].is_array(), "{card}");
    // What a coding agent needs and the workspace's AGENTS.md, seeded once
    // and never rewritten, cannot keep current: the contract is versioned
    // with the binary.
    for needed in [
        "--by <name>",
        "\"wrote\"",
        "runs by hand",
        "## A notebook",
        "artidir scaffold notebook apps/<name>",
    ] {
        assert!(guide.contains(needed), "the contract says {needed}");
    }
}

/// What every app needs comes first in the contract and stays short, and the
/// tasks open a long reference only at the section a request needs: an agent
/// reads them whole before it writes.
#[test]
fn an_ordinary_app_needs_only_the_contracts_first_sections() {
    let guide = std::fs::read_to_string(repo().join("core/src/guest/guide.md")).unwrap();
    let headings: Vec<&str> = guide
        .lines()
        .filter_map(|line| line.strip_prefix("## "))
        .collect();
    let first = [
        "Three rules",
        "The client",
        "The manifest",
        "What fails in the sandbox",
        "Checking and debugging",
    ];
    assert_eq!(headings[..first.len()], first);
    let core = guide.find("## Folders").unwrap();
    assert!(
        core <= 9 * 1024,
        "{core} bytes before what only some apps do"
    );

    for task in [
        "create-app",
        "change-app",
        "fix-app",
        "import-page",
        "save-artifact",
        "create-agent",
        "fix-agent",
    ] {
        let text =
            std::fs::read_to_string(repo().join(format!(".agents/skills/artidir/{task}.md")))
                .unwrap();
        for reference in ["references/client.md", "references/format.md"] {
            assert!(
                !text.contains(&format!("]({reference})")),
                "{task} opens {reference} at a section, never whole"
            );
        }
    }
    let create =
        std::fs::read_to_string(repo().join(".agents/skills/artidir/create-app.md")).unwrap();
    let more = &create[create.find("## When the request needs more").unwrap()..];
    let more = &more[..more[3..].find("\n## ").unwrap() + 3];
    for heading in &headings[first.len()..] {
        // The card and the notebook have a task and a section of their own.
        if !["An agent that fills an app", "A notebook"].contains(heading) {
            assert!(
                more.contains(&format!("| {heading} |")),
                "the table names {heading}"
            );
        }
    }
}

/// Each section of the contract the skill or the workspace's guide has an
/// agent print is one the contract has.
#[test]
fn the_sections_the_guides_print_are_the_contracts() {
    let mut files = vec![repo().join("examples/AGENTS.md")];
    let skill = std::fs::read_dir(repo().join(".agents/skills/artidir")).unwrap();
    files.extend(skill.map(|entry| entry.unwrap().path()));
    files.retain(|path| path.extension().is_some_and(|end| end == "md"));
    let mut named = std::collections::BTreeSet::new();
    for path in files {
        let guide = std::fs::read_to_string(path).unwrap();
        for command in guide.split("`artidir contract ").skip(1) {
            let words = command.split('`').next().unwrap().split_whitespace();
            named.extend(
                words
                    .filter(|word| !word.starts_with('<'))
                    .map(str::to_owned),
            );
        }
    }
    assert!(named.contains("an-agent-that-fills-an-app"), "{named:?}");
    let args: Vec<&str> = ["contract"]
        .into_iter()
        .chain(named.iter().map(String::as_str))
        .collect();
    let printed = artidir_in_repo(&args);
    assert_eq!(printed.status.code(), Some(0), "{}", text(&printed.stderr));
}

/// An agent that makes an app makes its icon: the task says how, with every
/// shape the contract lists, and its example is the one it names.
#[test]
fn the_skill_says_how_an_apps_icon_is_made() {
    let contract: serde_json::Value =
        serde_json::from_slice(&artidir_in_repo(&["contract", "--json"]).stdout).unwrap();
    let create =
        std::fs::read_to_string(repo().join(".agents/skills/artidir/create-app.md")).unwrap();
    let icon = &create[create.find("## Its icon").unwrap()..];
    let icon = &icon[..icon.find("## When the request needs more").unwrap()];
    let shapes = contract["shapes"].as_array().unwrap();
    assert_eq!(shapes.len(), 8);
    for shape in shapes {
        let name = shape.as_str().unwrap();
        assert!(icon.contains(&format!("`{name}`")), "the task names {name}");
    }
    let shown = first_json_block(icon);
    let example: serde_json::Value = serde_json::from_slice(
        &std::fs::read(repo().join(".agents/skills/artidir/examples/create-app/reading/arti.json"))
            .unwrap(),
    )
    .unwrap();
    for member in ["icon", "accent", "tile", "drawing"] {
        assert_eq!(shown[member], example[member], "{member}");
    }
    for (task, needed) in [
        ("change-app", "(create-app.md#its-icon)"),
        ("create-agent", "**Keep the app's icon true.**"),
    ] {
        let text =
            std::fs::read_to_string(repo().join(format!(".agents/skills/artidir/{task}.md")))
                .unwrap();
        assert!(text.contains(needed), "{task}: {needed}");
    }
}

/// The workspace's guide for coding agents points at the contract and the
/// skill, which stay current, and holds only what every agent needs first.
#[test]
fn the_seeded_guide_points_at_the_contract() {
    let guide = std::fs::read_to_string(repo().join("examples/AGENTS.md")).unwrap();
    for needed in [
        "`artidir contract`",
        "`artidir put`",
        "--by <name>",
        "`notebook`",
        "`agents/`",
    ] {
        assert!(guide.contains(needed), "AGENTS.md names {needed}");
    }
    assert!(
        guide.lines().count() <= 60,
        "a pointer, not a second contract"
    );
}
