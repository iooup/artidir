//! Agent skills under `.agents/skills/` (decision 33). Each generated
//! reference carries the SHA-256 of its source, so a copy cannot drift from
//! its source unnoticed: `cargo xtask gen` writes it, and `cargo xtask
//! check` fails when it differs from what the source would give now, or
//! when a skill's
//! `references/` holds a file nothing generates. The check also holds each
//! skill to its folder's name, each task file beside a `SKILL.md` to a link
//! from it, and both to the CLI's verbs and to the MCP host's tools.

use crate::check::{Outcome, outcome};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Where the skills are.
pub const SKILLS: &str = ".agents/skills";

/// Where the artidir skill keeps each template's README, as `<name>.md`:
/// what the template's data files hold, which a chat agent must know
/// before it creates an app, since after that only the app writes its
/// `data/`.
pub const TEMPLATE_REFERENCES: &str = ".agents/skills/artidir/references/templates";

/// Each generated reference besides the templates': its source, and where
/// it is written. The skill's tasks share one copy of each, so that the
/// skill's folder works on its own.
pub const REFERENCES: [(&str, &str); 3] = [
    (
        "templates/README.md",
        ".agents/skills/artidir/references/templates.md",
    ),
    (
        "kit/client.md",
        ".agents/skills/artidir/references/client.md",
    ),
    (
        "spec/format.md",
        ".agents/skills/artidir/references/format.md",
    ),
];

/// The skill the desktop app's bundle carries, and links to where agents
/// read skills on the user's click (`spec/cli.md` §4).
pub const BUNDLED: &str = ".agents/skills/artidir";

/// The marker of the bundled skill, which `cargo xtask gen` writes, the
/// core embeds to tell a current skill from a stale one (`spec/cli.md`
/// §2.1), and the Mac app's packaging puts in the bundle's skill as
/// `artidir-skill.json`.
pub const MARKER_OUT: &str = "core/src/report/doctor/skill.json";

/// The marker for the bundled skill: it names the skill as artidir's and
/// records [`bundled_digest`]. `generated` holds what `cargo xtask gen`
/// writes, so the digest is of the skill as it will be.
pub fn marker(root: &Path, generated: &[(String, String)]) -> Result<String, String> {
    let digest = bundled_digest(root, generated)?;
    Ok(format!(
        "{{\n  \"skill\": \"artidir\",\n  \"digest\": \"sha256:{digest}\",\n  \"note\": \"The skill artidir carries. Settings › Agents › Install Agent Skill… links to it where agents read skills, so it follows the app.\"\n}}\n"
    ))
}

/// The digest of the bundled skill: the SHA-256 of one line per file — the
/// hex SHA-256 of its bytes, two spaces, and its path in the skill folder
/// — in path order. Hidden names are left out, as the bundle leaves them
/// out; a symbolic link is refused. A file in `generated` counts with the
/// bytes it will have.
pub fn bundled_digest(root: &Path, generated: &[(String, String)]) -> Result<String, String> {
    fn walk(dir: &Path, rel: &str, files: &mut Vec<String>) -> Result<(), String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            let kind = entry.file_type().map_err(|e| format!("{path}: {e}"))?;
            if kind.is_symlink() {
                return Err(format!(
                    "{BUNDLED}/{path}: the bundled skill holds no symbolic link"
                ));
            }
            if kind.is_dir() {
                walk(&entry.path(), &path, files)?;
            } else {
                files.push(path);
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(&root.join(BUNDLED), "", &mut files)?;
    files.sort();
    let mut manifest = String::new();
    for file in &files {
        let full = format!("{BUNDLED}/{file}");
        let bytes = match generated.iter().find(|(out, _)| *out == full) {
            Some((_, text)) => text.as_bytes().to_vec(),
            None => fs::read(root.join(&full)).map_err(|e| format!("{full}: {e}"))?,
        };
        manifest.push_str(&format!("{}  {file}\n", hex(&Sha256::digest(&bytes))));
    }
    Ok(hex(&Sha256::digest(manifest.as_bytes())))
}

/// Every generated reference, as its source and where it is written:
/// [`REFERENCES`], then the README of each folder in `templates/`, in name
/// order, so that a new template brings its own.
pub fn references(root: &Path) -> Result<Vec<(String, String)>, String> {
    let mut all: Vec<(String, String)> = REFERENCES
        .iter()
        .map(|(source, out)| ((*source).to_owned(), (*out).to_owned()))
        .collect();
    let templates = root.join("templates");
    let entries = fs::read_dir(&templates).map_err(|e| format!("templates: {e}"))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| templates.join(name).join("README.md").is_file())
        .collect();
    names.sort();
    all.extend(names.into_iter().map(|name| {
        (
            format!("templates/{name}/README.md"),
            format!("{TEMPLATE_REFERENCES}/{name}.md"),
        )
    }));
    Ok(all)
}

/// The reference to `source`, whose text is `text`, as written at `out`:
/// a header naming the source and the SHA-256 of its bytes, then the text
/// relinked for a skill that is installed on its own (`relinked`); `all`
/// is every generated reference, as [`references`] gives them.
pub fn reference(source: &str, text: &str, out: &str, all: &[(String, String)]) -> String {
    let digest = hex(&Sha256::digest(text.as_bytes()));
    let mut result = format!(
        "<!-- Generated by `cargo xtask gen` from {source}, sha256:{digest}.\n     \
         Edit the source and run `cargo xtask gen`: `cargo xtask check` fails\n     \
         when this file differs from what the source gives. -->\n\n"
    );
    result.push_str(&relinked(text, source, out, all));
    result
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        text.push(char::from(HEX[usize::from(byte >> 4)]));
        text.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    text
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// `text`, from `source`, as read at `out` inside a skill that is copied
/// out of the repository on its own (`spec/cli.md` §4): a relative link to
/// the source of a generated reference points at that reference, and any
/// other relative link, into a repository the copy does not carry, becomes
/// its text. Anchors within the file, and URLs, stay as they are.
fn relinked(text: &str, source: &str, out: &str, all: &[(String, String)]) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let (head, tail) = (&rest[..at], &rest[at + 2..]);
        let end = tail.find(')').unwrap_or(tail.len());
        let target = &tail[..end];
        match (head.rfind('['), retarget(target, source, out, all)) {
            (Some(open), None) => {
                // The link's text alone, without its brackets or an image's `!`.
                let before = &head[..open];
                result.push_str(before.strip_suffix('!').unwrap_or(before));
                result.push_str(&head[open + 1..]);
                rest = tail.get(end + 1..).unwrap_or("");
            }
            (_, kept) => {
                result.push_str(head);
                result.push_str("](");
                result.push_str(kept.as_deref().unwrap_or(target));
                rest = &tail[end..];
            }
        }
    }
    result.push_str(rest);
    result
}

/// Where `target`, a link in `source`, points from `out`: as it is for an
/// anchor within the file or a URL, at the reference generated from the
/// file it names, or nowhere when no reference is generated from that file.
fn retarget(target: &str, source: &str, out: &str, all: &[(String, String)]) -> Option<String> {
    if target.is_empty() || target.starts_with('#') || target.contains(':') {
        return Some(target.to_owned());
    }
    let (path, anchor) = match target.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (target, None),
    };
    let mut parts: Vec<&str> = parent(source)
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    let named = parts.join("/");
    let (_, to) = all.iter().find(|(from, _)| *from == named)?;
    let mut link = relative(parent(out), to);
    if let Some(anchor) = anchor {
        link.push('#');
        link.push_str(anchor);
    }
    Some(link)
}

/// `to`, a path from the repository's root, relative to the folder `from`.
fn relative(from: &str, to: &str) -> String {
    let from: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - common];
    parts.extend(&to[common..]);
    parts.join("/")
}

/// The verbs `spec/cli.md` §1 lists: the first word after `artidir` in each
/// row of its table.
pub fn cli_verbs(cli_md: &str) -> BTreeSet<String> {
    cli_md
        .lines()
        .filter_map(|line| line.strip_prefix("| `artidir "))
        .filter_map(verb)
        .collect()
}

fn verb(text: &str) -> Option<String> {
    let word: String = text
        .chars()
        .take_while(|c| c.is_ascii_lowercase() || *c == '-')
        .collect();
    (!word.is_empty()).then_some(word)
}

/// The tools `spec/mcp.md` §3 lists: the name in each row of its table.
pub fn mcp_tools(mcp_md: &str) -> BTreeSet<String> {
    mcp_md
        .lines()
        .filter_map(|line| line.strip_prefix("| `arti_"))
        .filter_map(|rest| tool(rest).map(|name| format!("arti_{name}")))
        .collect()
}

fn tool(text: &str) -> Option<String> {
    let word: String = text
        .chars()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
        .collect();
    (!word.is_empty()).then_some(word)
}

/// Every `arti_<name>` in `text` that begins a word.
fn tools_named(text: &str) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find("arti_") {
        let starts_word = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
        let after = &rest[at + "arti_".len()..];
        if starts_word {
            named.insert(format!("arti_{}", tool(after).unwrap_or_default()));
        }
        rest = after;
    }
    named
}

/// Whether `value` reads as the same text when a YAML parser reads it as a
/// plain scalar: agents load a skill's front matter with one, and a
/// `"arti": 1` in a description is a mapping to them, not text. Stricter
/// than YAML itself, which allows some of these in some places.
fn plain_scalar(value: &str) -> bool {
    const INDICATORS: &str = "-?:,[]{}#&*!|>'\"%@`";
    !value.contains(": ")
        && !value.contains(" #")
        && !value.ends_with(':')
        && value.chars().next().is_none_or(|c| !INDICATORS.contains(c))
}

/// The files under skills' `references/` folders, given as paths from the
/// repository's root, that none of `generated` — [`references`], as
/// source and destination — writes: a reference copied by hand would drift
/// from its source unseen.
pub fn unlisted_references(found: &[String], generated: &[(String, String)]) -> Vec<String> {
    found
        .iter()
        .filter(|path| !generated.iter().any(|(_, out)| out == *path))
        .map(|path| {
            format!(
                "{path}: no source generates it; list it in REFERENCES \
                 (xtask/src/skills.rs) and run `cargo xtask gen`"
            )
        })
        .collect()
}

/// What is wrong with the skill in the folder `name`, whose `SKILL.md` is
/// `text`: its front matter must name the folder and describe the skill in
/// at most 1,024 characters (the Agent Skills format), every
/// `` `artidir <verb>` `` it writes must be one of `verbs`, and every
/// `arti_<tool>` one of `tools`.
pub fn check_skill(
    name: &str,
    text: &str,
    verbs: &BTreeSet<String>,
    tools: &BTreeSet<String>,
) -> Vec<String> {
    let file = format!("{SKILLS}/{name}/SKILL.md");
    let Some(front) = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map(|(front, _)| front)
    else {
        return vec![format!("{file}: no front matter")];
    };
    let field = |key: &str| {
        front.lines().find_map(|line| {
            line.strip_prefix(key)
                .and_then(|rest| rest.strip_prefix(':'))
                .map(str::trim)
        })
    };
    let mut problems = Vec::new();
    if name.is_empty()
        || name.len() > 64
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        problems.push(format!(
            "{file}: a skill's name is at most 64 lowercase letters, digits, and hyphens"
        ));
    }
    if field("name") != Some(name) {
        problems.push(format!("{file}: `name` must be the folder's name, {name}"));
    }
    match field("description") {
        Some(description) if !description.is_empty() && description.chars().count() <= 1024 => {}
        _ => problems.push(format!(
            "{file}: `description` must say what the skill does in at most 1024 characters"
        )),
    }
    for key in ["name", "description"] {
        if field(key).is_some_and(|value| !plain_scalar(value)) {
            problems.push(format!(
                "{file}: `{key}` must read as one line of plain YAML: no `: ` or ` #` in it, \
                 and no quote or other YAML indicator first"
            ));
        }
    }
    problems.extend(unknown_names(&file, text, verbs, tools));
    problems
}

/// What is wrong with the task `task`, a Markdown file beside the
/// `SKILL.md` of the skill `skill`, whose text is `text`: the skill's
/// `skill_md` must link to it, or no agent reads it, and every
/// `` `artidir <verb>` `` and `arti_<tool>` it writes must be one of `verbs`
/// and `tools`.
pub fn check_task(
    skill: &str,
    task: &str,
    text: &str,
    skill_md: &str,
    verbs: &BTreeSet<String>,
    tools: &BTreeSet<String>,
) -> Vec<String> {
    let file = format!("{SKILLS}/{skill}/{task}");
    let mut problems = Vec::new();
    if !skill_md.contains(&format!("]({task})")) {
        problems.push(format!(
            "{file}: {SKILLS}/{skill}/SKILL.md does not link to it, so no agent reads it"
        ));
    }
    problems.extend(unknown_names(&file, text, verbs, tools));
    problems
}

/// Each `` `artidir <verb>` `` in `text`, the file `file`, that is not one
/// of `verbs`, and each `arti_<tool>` that is not one of `tools`.
fn unknown_names(
    file: &str,
    text: &str,
    verbs: &BTreeSet<String>,
    tools: &BTreeSet<String>,
) -> Vec<String> {
    let mut problems = Vec::new();
    let named: BTreeSet<String> = text.split("`artidir ").skip(1).filter_map(verb).collect();
    for unknown in named.difference(verbs) {
        problems.push(format!(
            "{file}: `artidir {unknown}` is not a verb of spec/cli.md §1"
        ));
    }
    for unknown in tools_named(text).difference(tools) {
        problems.push(format!(
            "{file}: `{unknown}` is not a tool of spec/mcp.md §3"
        ));
    }
    problems
}

/// Each skill under `.agents/skills/` is named for its folder, says what it
/// does, links to each task file beside its `SKILL.md`, names only verbs
/// the CLI has and tools the MCP host has, and keeps in `references/` only
/// what `cargo xtask gen` writes: `cargo xtask check`'s skills check.
pub fn check(root: &Path) -> Outcome {
    let dir = root.join(SKILLS);
    let entries = fs::read_dir(&dir).map_err(|e| vec![format!("{}: {e}", SKILLS)])?;
    let spec =
        |name: &str| fs::read_to_string(root.join(name)).map_err(|e| vec![format!("{name}: {e}")]);
    let verbs = cli_verbs(&spec("spec/cli.md")?);
    let tools = mcp_tools(&spec("spec/mcp.md")?);
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut problems = Vec::new();
    let mut on_disk = Vec::new();
    for name in names {
        let skill_md = match fs::read_to_string(dir.join(&name).join("SKILL.md")) {
            Ok(text) => {
                problems.extend(check_skill(&name, &text, &verbs, &tools));
                text
            }
            Err(e) => {
                problems.push(format!("{}/{name}/SKILL.md: {e}", SKILLS));
                String::new()
            }
        };
        let mut tasks: Vec<String> = fs::read_dir(dir.join(&name))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|file| file.ends_with(".md") && file != "SKILL.md")
            .collect();
        tasks.sort();
        for task in tasks {
            match fs::read_to_string(dir.join(&name).join(&task)) {
                Ok(text) => {
                    problems.extend(check_task(&name, &task, &text, &skill_md, &verbs, &tools))
                }
                Err(e) => problems.push(format!("{}/{name}/{task}: {e}", SKILLS)),
            }
        }
        let mut found = Vec::new();
        files_under(&dir.join(&name).join("references"), &mut found);
        on_disk.extend(found.iter().filter_map(|path| {
            path.strip_prefix(root)
                .ok()
                .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        }));
    }
    on_disk.sort();
    match references(root) {
        Ok(generated) => problems.extend(unlisted_references(&on_disk, &generated)),
        Err(e) => problems.push(e),
    }
    outcome(problems)
}

/// Every file under `dir`, at any depth; nothing when it is absent.
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = ".agents/skills/p/references/t.md";

    /// A scratch repository holding a bundled skill of `files`.
    fn bundled(files: &[(&str, &str)]) -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("xtask-skill-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (rel, text) in files {
            let path = root.join(BUNDLED).join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn a_checkout_without_its_skills_fails_the_skills_check() {
        let root = bundled(&[]);
        assert!(check(&root).is_err());
    }

    #[test]
    fn the_bundled_digest_covers_every_file_but_hidden_ones_as_gen_leaves_them() {
        let root = bundled(&[("SKILL.md", "# S\n"), ("references/r.md", "old\n")]);
        let digest = bundled_digest(&root, &[]).unwrap();
        assert_eq!(digest.len(), 64);
        fs::write(root.join(BUNDLED).join(".DS_Store"), "x").unwrap();
        assert_eq!(
            bundled_digest(&root, &[]).unwrap(),
            digest,
            "hidden names are left out"
        );
        let regenerated = [(format!("{BUNDLED}/references/r.md"), "new\n".to_owned())];
        let after_gen = bundled_digest(&root, &regenerated).unwrap();
        assert_ne!(after_gen, digest, "a reference counts as gen writes it");
        fs::write(root.join(BUNDLED).join("references/r.md"), "new\n").unwrap();
        assert_eq!(bundled_digest(&root, &[]).unwrap(), after_gen);
        fs::write(root.join(BUNDLED).join("SKILL.md"), "# S.\n").unwrap();
        assert_ne!(
            bundled_digest(&root, &[]).unwrap(),
            after_gen,
            "any byte counts"
        );
        let marker = marker(&root, &[]).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&marker).unwrap();
        assert_eq!(parsed["skill"], "artidir");
        assert_eq!(
            parsed["digest"],
            format!("sha256:{}", bundled_digest(&root, &[]).unwrap())
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("SKILL.md", root.join(BUNDLED).join("link.md")).unwrap();
            assert!(
                bundled_digest(&root, &[]).is_err(),
                "no symbolic link in the bundle"
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_reference_names_its_source_and_its_digest() {
        const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let empty = reference("spec/t.md", "", OUT, &[]);
        assert!(empty.starts_with("<!-- Generated by `cargo xtask gen` from spec/t.md, "));
        assert!(empty.contains(&format!("sha256:{EMPTY}.")));
        let one = reference("spec/t.md", "# T\n", OUT, &[]);
        let other = reference("spec/t.md", "# T.\n", OUT, &[]);
        assert_ne!(
            one.lines().next(),
            other.lines().next(),
            "a changed source changes the digest"
        );
        assert!(one.ends_with("\n\n# T\n"));
    }

    #[test]
    fn a_reference_links_only_within_the_skill() {
        let all = [
            ("spec/t.md".to_owned(), OUT.to_owned()),
            (
                "spec/format.md".to_owned(),
                ".agents/skills/p/references/format.md".to_owned(),
            ),
            (
                "templates/a/README.md".to_owned(),
                ".agents/skills/p/references/templates/a.md".to_owned(),
            ),
        ];
        let text = "See [§7](format.md#7-validation), [decision](../docs/decisions.md#18-x), \
                    [above](#1-a), [web](https://example.com/a), [a](../templates/a/README.md), \
                    ![logo](../docs/x.png) and [fixture](../conformance/fixtures/basic).";
        let body = reference("spec/t.md", text, OUT, &all);
        assert!(
            body.ends_with(
                "See [§7](format.md#7-validation), decision, [above](#1-a), \
                 [web](https://example.com/a), [a](templates/a.md), logo and fixture."
            ),
            "{body}"
        );
        let back = reference(
            "templates/a/README.md",
            "[t](../../spec/t.md#x)",
            &all[2].1,
            &all,
        );
        assert!(back.ends_with("[t](../t.md#x)"), "{back}");
    }

    #[test]
    fn the_verbs_are_the_rows_of_the_cli_table() {
        let cli = "| Verb | Writes |\n|---|---|\n| `artidir version` | no |\n\
                   | `artidir check <dir>... [--strict]` | no |\n| `artidir core --stdio` | x |\n\
                   Run `artidir nothing` here.\n";
        let verbs: Vec<String> = cli_verbs(cli).into_iter().collect();
        assert_eq!(verbs, ["check", "core", "version"]);
    }

    #[test]
    fn a_skill_is_named_for_its_folder_says_what_it_does_and_names_real_verbs() {
        let verbs: BTreeSet<String> = ["check", "open"].map(String::from).into();
        let tools = BTreeSet::new();
        let good = "---\nname: make-app\ndescription: Make an app.\n---\n\
                    Run `artidir check <dir>`, then `artidir open <dir>`.\n";
        let problems = |text: &str| check_skill("make-app", text, &verbs, &tools).len();
        assert_eq!(problems(good), 0);
        assert_eq!(problems(&good.replace("name: make-app", "name: make")), 1);
        assert_eq!(problems(&good.replace("Make an app.", "")), 1);
        assert_eq!(
            problems(&good.replace("Make an app.", &"x".repeat(1025))),
            1
        );
        let unknown = check_skill(
            "make-app",
            &good.replace("artidir open", "artidir run"),
            &verbs,
            &tools,
        );
        assert_eq!(
            unknown,
            [".agents/skills/make-app/SKILL.md: `artidir run` is not a verb of spec/cli.md §1"]
        );
        assert_eq!(
            check_skill("Make", &good.replace("make-app", "Make"), &verbs, &tools).len(),
            1
        );
        assert_eq!(
            check_skill("make-app", "name: make-app\n", &verbs, &tools),
            [".agents/skills/make-app/SKILL.md: no front matter"]
        );
    }

    #[test]
    fn front_matter_reads_as_plain_yaml() {
        let verbs: BTreeSet<String> = ["check"].map(String::from).into();
        let tools = BTreeSet::new();
        let problems = |description: &str| {
            check_skill(
                "make-app",
                &format!("---\nname: make-app\ndescription: {description}\n---\nText.\n"),
                &verbs,
                &tools,
            )
        };
        assert!(
            problems("Make an app whose arti.json has \"arti\" set to 2 — on a copy.").is_empty()
        );
        assert!(
            problems("Use when `artidir check` reports field_inert, or (say) asked.").is_empty()
        );
        for broken in [
            "Make an app (an arti.json that says \"arti\": 2) in artidir.",
            "Make an app. # not a comment to a reader",
            "\"Make an app\" in artidir.",
            "- Make an app.",
            "Make this:",
        ] {
            let found = problems(broken);
            assert_eq!(found.len(), 1, "{broken}");
            assert!(found[0].contains("plain YAML"), "{broken}");
        }
    }

    #[test]
    fn the_tools_are_the_rows_of_the_mcp_table() {
        let mcp = "| Tool | Input |\n|---|---|\n| `arti_sources` | `{}` |\n\
                   | `arti_create_app` | `{ name }` |\n\
                   - `arti_open` is not an MCP tool.\n| `app_main_x` | no |\n";
        let tools: Vec<String> = mcp_tools(mcp).into_iter().collect();
        assert_eq!(tools, ["arti_create_app", "arti_sources"]);
    }

    #[test]
    fn a_skill_names_only_tools_the_mcp_host_has() {
        let verbs = BTreeSet::new();
        let tools: BTreeSet<String> = ["arti_contract", "arti_update_app"]
            .map(String::from)
            .into();
        let skill = |body: &str| {
            check_skill(
                "change-app",
                &format!("---\nname: change-app\ndescription: Change an app.\n---\n{body}\n"),
                &verbs,
                &tools,
            )
        };
        assert!(skill("Call `arti_contract`, then arti_update_app { app }.").is_empty());
        assert!(
            skill("The tool `app_main_reading` opens it; smarti_x is no tool name.").is_empty(),
            "an app's own tool, and a word that only contains the prefix"
        );
        assert_eq!(
            skill("Call `arti_open { app, file }`."),
            [".agents/skills/change-app/SKILL.md: `arti_open` is not a tool of spec/mcp.md §3"]
        );
        assert_eq!(skill("Any `arti_*` tool.").len(), 1, "not a name");
    }

    #[test]
    fn a_task_is_linked_from_its_skill_and_names_real_verbs_and_tools() {
        let verbs: BTreeSet<String> = ["check"].map(String::from).into();
        let tools: BTreeSet<String> = ["arti_check"].map(String::from).into();
        let skill_md = "| A broken app | [fix-app.md](fix-app.md) |\n";
        let task =
            |name: &str, text: &str| check_task("artidir", name, text, skill_md, &verbs, &tools);
        assert!(task("fix-app.md", "Run `artidir check`, or `arti_check`.").is_empty());
        assert_eq!(
            task("make-app.md", "Run `artidir check`."),
            [
                ".agents/skills/artidir/make-app.md: .agents/skills/artidir/SKILL.md \
              does not link to it, so no agent reads it"
            ]
        );
        assert_eq!(
            task("fix-app.md", "Run `artidir run`, then `arti_open`."),
            [
                ".agents/skills/artidir/fix-app.md: `artidir run` is not a verb of spec/cli.md §1",
                ".agents/skills/artidir/fix-app.md: `arti_open` is not a tool of spec/mcp.md §3",
            ]
        );
    }

    #[test]
    fn a_reference_nothing_generates_is_named() {
        let generated = [(
            "spec/format.md".to_owned(),
            ".agents/skills/make-app/references/format.md".to_owned(),
        )];
        let found = [
            ".agents/skills/make-app/references/format.md".to_owned(),
            ".agents/skills/fix-app/references/errors.md".to_owned(),
        ];
        let problems = unlisted_references(&found, &generated);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with(".agents/skills/fix-app/references/errors.md: "));
    }

    /// The guard itself, over this repository: each reference is what its
    /// source gives now, under a header with the source's SHA-256, and each
    /// template's README has one.
    #[test]
    fn the_references_here_carry_the_digest_of_their_sources_as_they_are() {
        let root = crate::check::workspace_root();
        let all = references(&root).unwrap();
        for template in [
            "blank",
            "list",
            "board",
            "journal",
            "tracker",
            "dashboard",
            "notebook",
            "room",
        ] {
            assert!(
                all.iter()
                    .any(|(_, out)| *out == format!("{TEMPLATE_REFERENCES}/{template}.md")),
                "{template}"
            );
        }
        for (source, out) in &all {
            let text =
                fs::read_to_string(root.join(source)).unwrap_or_else(|e| panic!("{source}: {e}"));
            let written =
                fs::read_to_string(root.join(out)).unwrap_or_else(|e| panic!("{out}: {e}"));
            let digest = hex(&Sha256::digest(text.as_bytes()));
            assert!(
                written.contains(&format!(" from {source}, sha256:{digest}.")),
                "{out} does not carry the digest of {source} as it is: run `cargo xtask gen`"
            );
            assert_eq!(
                written,
                reference(source, &text, out, &all),
                "{out} is stale: run `cargo xtask gen`"
            );
        }
    }
}
