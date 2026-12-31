//! `artidir contract`: the authoring contract of `core.contract`
//! (`spec/api.md` §3), as Markdown — what every app needs, the sections
//! named, or all of it — or as its JSON result. It needs no source and no
//! grant.

use crate::machine::{Failure, emit, pretty};
use artidir_core::rpc::{Config, Dispatcher, Principal};
use serde_json::Value;
use std::fmt::Write as _;
use std::process::ExitCode;

/// The guide's last section on what every app needs, by its name: what
/// follows it is for some apps.
const NEEDED: &str = "checking-and-debugging";
/// The section of the templates' names, which an author picks from first.
const TEMPLATES: &str = "templates";

/// A `##` section of the contract: its name, and its text from its heading.
struct Section<'a> {
    name: String,
    text: &'a str,
}

/// The name a section has, or is asked for by: its title as a link to a
/// Markdown heading writes it, `the-apps-icon` for "The app's icon".
fn name(title: &str) -> String {
    title
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-'))
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

/// The sections of the contract `whole`, in its order.
fn sections(whole: &str) -> Vec<Section<'_>> {
    let starts: Vec<usize> = whole.match_indices("\n## ").map(|(at, _)| at + 1).collect();
    let ends = starts.iter().skip(1).copied().chain([whole.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| {
            let text = whole[start..end].trim_end();
            let title = text.lines().next().unwrap_or_default();
            Section {
                name: name(title.trim_start_matches("## ")),
                text,
            }
        })
        .collect()
}

/// What every app needs, the templates, and the name of each other section.
fn needed(whole: &str) -> String {
    let sections = sections(whole);
    let last = sections.iter().position(|s| s.name == NEEDED);
    let (first, more) = sections.split_at(last.map_or(0, |last| last + 1));
    let (templates, more): (Vec<_>, Vec<_>) = more.iter().partition(|s| s.name == TEMPLATES);
    let head = whole.find("\n## ").map_or(whole, |at| &whole[..at]);
    let mut out = format!("{}\n", head.trim_end());
    for section in first.iter().chain(templates) {
        let _ = write!(out, "\n{}\n", section.text);
    }
    out.push_str(
        "\n## More sections\n\n\
         Print the ones the request needs, several at once, with\n\
         `artidir contract <section>...`. `artidir contract --all` prints everything.\n\n",
    );
    for section in more {
        let _ = writeln!(out, "- `{}`", section.name);
    }
    out
}

/// The sections asked for, in the order asked, or why there is one it
/// cannot print.
fn named(whole: &str, asked: &[String]) -> Result<String, Failure> {
    let sections = sections(whole);
    let texts = asked
        .iter()
        .map(|asked| {
            let found = sections.iter().find(|s| s.name == name(asked));
            found.map(|s| format!("{}\n", s.text)).ok_or_else(|| {
                let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
                Failure::Usage(format!(
                    "the contract has no section `{asked}`; it has {}",
                    names.join(", ")
                ))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(texts.join("\n"))
}

/// The whole contract as Markdown: versions, the guide, templates, icon
/// names, the shapes an icon is drawn in, and the limits.
fn markdown(contract: &Value) -> String {
    let list = |key: &str| -> String {
        contract[key]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|i| {
                        i.as_str()
                            .map_or_else(|| i.to_string(), |s| format!("`{s}`"))
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<!-- artidir contract: API {}, format {}, bridge {} -->\n",
        contract["apiVersion"],
        list("formatVersions").replace('`', ""),
        list("bridgeVersions").replace('`', "")
    );
    out.push_str(contract["guide"].as_str().unwrap_or_default().trim_end());
    out.push_str("\n\n## Templates\n\n");
    let templates = list("templates");
    out.push_str(if templates.is_empty() {
        "None embedded: start from a single `app.html`."
    } else {
        &templates
    });
    let _ = writeln!(
        out,
        "\n\n## Icons\n\n{}\n\n## Shapes\n\n{}\n\n## Limits\n\n| Name | Value |\n|---|---|",
        list("icons"),
        list("shapes")
    );
    if let Some(limits) = contract["limits"].as_object() {
        let mut names: Vec<&String> = limits.keys().collect();
        names.sort();
        for name in names {
            let _ = writeln!(out, "| `{name}` | {} |", limits[name]);
        }
    }
    out
}

pub fn run(asked: &[String], all: bool, json: bool) -> ExitCode {
    let contract = Dispatcher::new(Config::default())
        .map_err(|e| e.to_string())
        .and_then(|d| {
            crate::machine::call(
                &d,
                &Principal::cli(),
                "core.contract",
                Value::Object(Default::default()),
            )
            .map_err(|e| e.to_string())
        });
    let contract = match contract {
        Ok(contract) => contract,
        Err(error) => return Failure::Internal(error, None).report("contract", json),
    };
    // A closed output is exit 3, never a panic.
    if json {
        return emit(&pretty(&contract));
    }
    let whole = markdown(&contract);
    if all {
        return emit(&whole);
    }
    if asked.is_empty() {
        return emit(&needed(&whole));
    }
    match named(&whole, asked) {
        Ok(text) => emit(&text),
        Err(failure) => failure.report("contract", json),
    }
}
