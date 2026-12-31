//! The command's surface against its spec: every verb and flag `clap`
//! defines is in the table of `spec/cli.md` §1, and every one the table
//! names is defined. The spec is the snapshot, so a change to the surface
//! changes the table in the same commit.

use crate::Cli;
use clap::CommandFactory;
use std::collections::{BTreeMap, BTreeSet};

const CLI_MD: &str = include_str!("../../../spec/cli.md");

/// Hidden test seams the table leaves out, each with its reason.
const UNLISTED: &[(&str, &str)] = &[
    (
        "open --print",
        "prints the artidir:// URL instead of handing it to the system, for tests",
    ),
    (
        "usage --now",
        "the time of the report instead of the system's clock, for tests",
    ),
    (
        "take --now",
        "the time of the receipts instead of the system's clock, for tests",
    ),
    (
        "settle --now",
        "the time of the receipt instead of the system's clock, for tests",
    ),
    (
        "core --source",
        "the internal helper's sources instead of machine state's, for tests",
    ),
    (
        "core --state",
        "the internal helper's machine-state folder, for tests",
    ),
    (
        "core --workspace",
        "the internal helper's default workspace, for tests",
    ),
];

/// `verb` and `verb --flag` for every subcommand and long flag `clap`
/// defines, hidden or not, each with whether it is hidden; `clap`'s own
/// `help` and `version` are left out (the `version` row names `--version`).
/// A flag on the command itself would be `--flag`.
fn defined() -> BTreeMap<String, bool> {
    let mut lines = BTreeMap::new();
    walk(&Cli::command(), "", &mut lines);
    lines
}

fn walk(command: &clap::Command, prefix: &str, lines: &mut BTreeMap<String, bool>) {
    for arg in command.get_arguments() {
        if let Some(long) = arg
            .get_long()
            .filter(|long| !["help", "version"].contains(long))
        {
            lines.insert(format!("{prefix}--{long}"), arg.is_hide_set());
        }
    }
    for sub in command
        .get_subcommands()
        .filter(|sub| sub.get_name() != "help")
    {
        let path = format!("{prefix}{}", sub.get_name());
        lines.insert(path.clone(), sub.is_hide_set());
        walk(sub, &format!("{path} "), lines);
    }
}

/// `verb` and `verb --flag` for every row of the §1 table. A row is read as
/// the skills check in `xtask/src/skills.rs` reads it — the verb is the
/// first word after `artidir` — and its flags are the `--` words of its
/// first cell. A second bare word, as in `device add <name>`, names a
/// subcommand of the verb, whose flags they are.
fn specified() -> BTreeSet<String> {
    let mut lines = BTreeSet::new();
    for row in verbs_section()
        .lines()
        .filter_map(|line| line.strip_prefix("| `artidir "))
    {
        let usage = row.split('`').next().unwrap_or_default();
        let words: Vec<&str> = usage.split(' ').collect();
        let verb: String = word(words[0]);
        assert!(!verb.is_empty(), "a §1 row names no verb: {row}");
        lines.insert(verb.clone());
        let named = match words.get(1).map(|second| word(second)) {
            Some(sub) if !sub.is_empty() && !sub.starts_with('-') && words[1] == sub => {
                format!("{verb} {sub}")
            }
            _ => verb,
        };
        for flag in flags(usage) {
            lines.insert(format!("{named} --{flag}"));
        }
        lines.insert(named);
    }
    lines
}

/// The lowercase letters and hyphens a word of a usage begins with.
fn word(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_ascii_lowercase() || *c == '-')
        .collect()
}

/// The text of §1, up to the next section.
fn verbs_section() -> &'static str {
    let start = CLI_MD.find("\n## 1. Verbs").expect("spec/cli.md has §1") + 1;
    let rest = &CLI_MD[start..];
    let end = rest.find("\n## 2.").expect("spec/cli.md has §2");
    &rest[..end]
}

/// The names of the `--` words in a usage: `--` at the start of a word,
/// then lowercase letters, digits, and hyphens.
fn flags(usage: &str) -> Vec<String> {
    usage
        .match_indices("--")
        .filter(|(at, _)| {
            usage[..*at]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '-'))
        })
        .map(|(at, _)| {
            usage[at + 2..]
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

#[test]
fn every_verb_and_flag_is_in_the_spec_and_every_one_it_names_is_defined() {
    let defined = defined();
    let specified = specified();
    let unlisted: BTreeSet<&str> = UNLISTED.iter().map(|(line, _)| *line).collect();
    let not_in_spec: Vec<&String> = defined
        .keys()
        .filter(|line| !specified.contains(*line) && !unlisted.contains(line.as_str()))
        .collect();
    let not_defined: Vec<&String> = specified
        .iter()
        .filter(|line| !defined.contains_key(*line))
        .collect();
    assert!(
        not_in_spec.is_empty() && not_defined.is_empty(),
        "spec/cli.md §1 and the command disagree; change the table with the command.\n\
         Defined but not in the table: {not_in_spec:?}\n\
         In the table but not defined: {not_defined:?}"
    );
}

#[test]
fn what_the_table_leaves_out_is_a_hidden_flag() {
    let defined = defined();
    let specified = specified();
    for (line, reason) in UNLISTED {
        assert_eq!(
            defined.get(*line),
            Some(&true),
            "{line} ({reason}) must be a hidden flag the command defines"
        );
        assert!(
            !specified.contains(*line),
            "{line} is in the table now; take it out of UNLISTED"
        );
    }
}

#[test]
fn a_usage_yields_its_double_dash_words() {
    assert_eq!(
        flags("mcp [--stdio \\| --http 127.0.0.1:<port> --token-file <f>] [--source id=path]..."),
        ["stdio", "http", "token-file", "source"]
    );
    assert_eq!(
        flags("scaffold <template> <dest> [--name N] [--dry-run]"),
        ["name", "dry-run"]
    );
    assert!(flags("version").is_empty());
}
