//! The embedded templates (`spec/cli.md` §1, `spec/api.md` §3): working
//! single-file apps that `artidir scaffold` and `app.create` (through
//! `arti_create_app`) start from. The core carries each folder of
//! `templates/` as it is; a test fails when the two differ. `scaffold` writes one the way the
//! core writes a new app: a staged folder published with a no-replace
//! rename, so nothing is ever written over. `artidir adopt` writes a lone
//! page the same way, as the entry of a new app (decision 55).

use crate::catalog::FileKind;
use crate::ctx::Ctx;
use crate::fsroot::{FsError, OpenDir, Root};
use crate::jsontext;
use crate::limits;
use crate::manifest::FILE as MANIFEST;
use crate::refs::{OwnRoot, Rel, SourceId};
use crate::store::{self, Stage, StoreError};
use std::fmt;
use std::path::Path;

/// One template: its name and its files, by rel inside the new folder.
pub(crate) struct Template {
    pub(crate) name: &'static str,
    pub(crate) files: &'static [(&'static str, &'static [u8])],
}

impl Template {
    /// The file at `rel`.
    pub(crate) fn file(&self, rel: &str) -> Option<&'static [u8]> {
        self.files.iter().find(|(r, _)| *r == rel).map(|(_, b)| *b)
    }
}

macro_rules! template {
    ($name:literal: $($rel:literal),+ $(,)?) => {
        Template {
            name: $name,
            files: &[$(($rel, include_bytes!(concat!("../../templates/", $name, "/", $rel)))),+],
        }
    };
}

/// Every template, in the order `core.contract` lists them.
pub(crate) const TEMPLATES: [Template; 8] = [
    template!("blank": "README.md", "app.html", "arti.json", "data/state.json", "schemas/state.v1.json"),
    template!("list": "README.md", "app.html", "arti.json", "data/items.json", "schemas/items.v1.json"),
    template!("board": "README.md", "app.html", "arti.json", "data/board.json", "schemas/board.v1.json"),
    template!("journal": "README.md", "app.html", "arti.json"),
    template!(
        "tracker": "README.md", "app.html", "arti.json", "data/habits.json",
        "schemas/day.v1.json", "schemas/habits.v1.json",
    ),
    template!(
        "dashboard": "README.md", "app.html", "arti.json", "data/metrics/example.json",
        "schemas/metric.v1.json",
    ),
    template!("notebook": "README.md", "app.html", "arti.json"),
    template!("room": "README.md", "app.html", "arti.json"),
];

/// The template called `name`.
pub(crate) fn named(name: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.name == name)
}

/// A new app's manifest, written like a JSON value from a tool: the
/// template's with `name` in it, its members in their order, or
/// `{ "arti": 2, "name": … }` without one.
pub(crate) fn manifest(template: Option<&Template>, name: &str) -> Option<String> {
    let name = serde_json::to_string(name).ok()?;
    let text = match template.and_then(|t| t.file(MANIFEST)) {
        Some(bytes) => jsontext::set_member(std::str::from_utf8(bytes).ok()?, "name", &name)?,
        None => format!("{{ \"arti\": 2, \"name\": {name} }}"),
    };
    Some(jsontext::reindent(&text))
}

/// How a scaffolded app looks (`spec/cli.md` §1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// The template's own look.
    Bare,
    /// The kit's house style, on the host's tokens.
    Kit,
}

/// Why `scaffold` made nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaffoldError {
    /// No template has that name.
    UnknownTemplate(String),
    /// Something is at the destination already; nothing was written.
    Exists,
    /// The destination cannot hold a new folder: why, without its path.
    Unusable(&'static str),
}

impl fmt::Display for ScaffoldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScaffoldError::UnknownTemplate(name) => write!(
                f,
                "no template is called {name:?}; there are {}",
                scaffold_templates().join(", ")
            ),
            ScaffoldError::Exists => write!(f, "it exists already; nothing was written"),
            ScaffoldError::Unusable(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ScaffoldError {}

/// What `scaffold` takes: every template.
fn scaffold_templates() -> Vec<&'static str> {
    TEMPLATES.iter().map(|t| t.name).collect()
}

/// The files `scaffold` writes for an app named `name` from `template`:
/// each rel inside the new folder, with its bytes.
pub fn scaffold_files(
    template: &str,
    name: &str,
    style: Style,
) -> Result<Vec<(String, Vec<u8>)>, ScaffoldError> {
    let unnamed = || ScaffoldError::Unusable("the name cannot be written in a manifest");
    let found =
        named(template).ok_or_else(|| ScaffoldError::UnknownTemplate(template.to_owned()))?;
    let mut files = Vec::new();
    for (rel, bytes) in found.files {
        let bytes = if *rel == MANIFEST {
            manifest(Some(found), name)
                .ok_or_else(unnamed)?
                .into_bytes()
        } else if *rel == "app.html" && style == Style::Kit {
            in_kit_style(bytes).ok_or(ScaffoldError::Unusable(
                "the template has no look to replace",
            ))?
        } else {
            bytes.to_vec()
        };
        files.push(((*rel).to_owned(), named_file(rel, &bytes, name)));
    }
    Ok(files)
}

/// A template's file as the app named `name` has it: its README's first
/// heading, and its page's `<title>` and `<h1 id="title">`, which a reader
/// that runs no script shows, say the name its manifest says, on one line
/// and as text. Any other file, or a name with nothing to show, is the
/// template's as it is.
pub(crate) fn named_file(rel: &str, bytes: &[u8], name: &str) -> Vec<u8> {
    let line: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let text = match std::str::from_utf8(bytes) {
        Ok(text) if !line.trim().is_empty() => text,
        _ => return bytes.to_vec(),
    };
    let named = match rel {
        "README.md" => text.strip_prefix("# ").map(|rest| {
            let end = rest.find('\n').unwrap_or(rest.len());
            format!("# {line}{}", &rest[end..])
        }),
        "app.html" => {
            let shown = line
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let titled = between(text, "<title>", "</title>", &shown);
            Some(between(&titled, "<h1 id=\"title\">", "</h1>", &shown))
        }
        _ => None,
    };
    named.map_or_else(|| bytes.to_vec(), String::into_bytes)
}

/// `text` with what is between its first `open` and the `close` after it
/// replaced by `with`; `text` as it is without them.
fn between(text: &str, open: &str, close: &str, with: &str) -> String {
    let Some(start) = text.find(open).map(|at| at + open.len()) else {
        return text.to_owned();
    };
    match text[start..].find(close) {
        Some(len) => format!("{}{with}{}", &text[..start], &text[start + len..]),
        None => text.to_owned(),
    }
}

/// The files `adopt` writes for an app named `name` from the page at
/// `page`, a native path: the page's bytes as `app.html`, and a manifest
/// that names the app. The page is read in its own folder, never through a
/// link that leaves it: an `.html` file of at most `CreateAppMaxBytes`,
/// which stays as it was.
pub fn adopt_files(
    ctx: &Ctx,
    page: &Path,
    name: &str,
) -> Result<Vec<(String, Vec<u8>)>, ScaffoldError> {
    let unread = ScaffoldError::Unusable("the page cannot be read");
    let file = page
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| unread.clone())?;
    let html = |name: Option<&str>| name.is_some_and(|n| FileKind::of(n) == FileKind::Html);
    let not_a_page = ScaffoldError::Unusable("the page is not an .html file");
    if !html(Some(file)) {
        return Err(not_a_page.clone());
    }
    let rel = Rel::parse(file)
        .ok()
        .filter(|r| r.segments().count() == 1)
        .ok_or_else(|| unread.clone())?;
    let folder = match page.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let root =
        Root::open(ctx, SourceId::own(OwnRoot::Scaffold), folder).map_err(|_| unread.clone())?;
    let read =
        store::read(ctx, &root, &rel, limits::CREATE_APP_BYTES, &|_| true).map_err(|error| {
            match error {
                StoreError::TooLarge { .. } => {
                    ScaffoldError::Unusable("the page is larger than CreateAppMaxBytes")
                }
                _ => unread.clone(),
            }
        })?;
    // A link in the page's folder may name a file that is no page, which
    // `app.create` refuses too.
    if !html(read.resolved.rel().name()) {
        return Err(not_a_page);
    }
    let manifest = manifest(None, name).ok_or(ScaffoldError::Unusable(
        "the name cannot be written in a manifest",
    ))?;
    Ok(vec![
        ("app.html".to_owned(), read.bytes),
        (MANIFEST.to_owned(), manifest.into_bytes()),
    ])
}

/// Writes `files` into a new folder at `dest`, a native path whose parent
/// folder exists: staged beside it and published with a no-replace rename,
/// so a folder or file already at `dest` is never written over.
pub fn scaffold(ctx: &Ctx, dest: &Path, files: &[(String, Vec<u8>)]) -> Result<(), ScaffoldError> {
    let (folder, name) = place(ctx, dest)?;
    let unwritten = |_| ScaffoldError::Unusable("the new folder could not be written");
    let mut stage = Stage::new(ctx, &folder).map_err(unwritten)?;
    for (rel, bytes) in files {
        let rel = Rel::parse(rel).map_err(|_| ScaffoldError::Unusable("a file's name"))?;
        stage.add(ctx, &rel, bytes).map_err(unwritten)?;
    }
    match stage.publish(ctx, [name.to_owned()], &|_| true) {
        Ok(_) => Ok(()),
        Err(StoreError::Fs(FsError::Exists)) => Err(ScaffoldError::Exists),
        Err(error) => Err(unwritten(error)),
    }
}

/// Whether `scaffold` could make a new folder at `dest`, writing nothing:
/// what a preview reports, refused as the run would be.
pub fn scaffold_check(ctx: &Ctx, dest: &Path) -> Result<(), ScaffoldError> {
    place(ctx, dest).map(|_| ())
}

/// The folder that would hold a new folder at `dest`, opened, and the new
/// folder's name: everything `scaffold` refuses before it writes.
fn place<'d>(ctx: &Ctx, dest: &'d Path) -> Result<(OpenDir, &'d str), ScaffoldError> {
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(ScaffoldError::Unusable(
            "the destination has no folder name",
        ))?;
    let named = Rel::parse(name)
        .ok()
        .filter(|r| r.segments().count() == 1)
        .ok_or(ScaffoldError::Unusable(
            "the destination's name cannot name a folder",
        ))?;
    let parent = match dest.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let unopened = ScaffoldError::Unusable("the folder that would hold it cannot be opened");
    let root = Root::open(ctx, SourceId::own(OwnRoot::Scaffold), parent).map_err(|_| {
        // A folder not there yet, as the workspace's `apps/` on a machine
        // that has never made it, is named so, with the step that mends
        // it; anything else keeps the words that say it cannot be opened.
        match crate::fsroot::folder::Folder::open(parent) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ScaffoldError::Unusable("the folder that would hold it is not there; make it first")
            }
            _ => unopened.clone(),
        }
    })?;
    match root.stat(ctx, &named) {
        Err(FsError::NotFound) => {}
        _ => return Err(ScaffoldError::Exists),
    }
    let folder = root.open_dir(ctx, &Rel::root()).map_err(|_| unopened)?;
    Ok((folder, name))
}

/// The kit's house style in place of the template's `<style id="look">`:
/// the host's tokens with fallbacks, the house style on them, and the
/// template's properties drawn from the tokens.
fn in_kit_style(html: &[u8]) -> Option<Vec<u8>> {
    const OPEN: &str = "<style id=\"look\">";
    let html = std::str::from_utf8(html).ok()?;
    let start = html.find(OPEN)?;
    let end = start + html[start..].find("</style>")? + "</style>".len();
    let look = format!(
        "{OPEN}\n{}\n{}\n{KIT_PROPERTIES}</style>",
        KIT_TOKENS.trim_end(),
        KIT_STYLE.trim_end()
    );
    Some(format!("{}{look}{}", &html[..start], &html[end..]).into_bytes())
}

const KIT_TOKENS: &str = include_str!("../../kit/tokens.css");
const KIT_STYLE: &str = include_str!("../../kit/style.css");
/// What a template's layout uses, from the house style's tokens.
const KIT_PROPERTIES: &str = "/* The template's properties, from the house style's tokens. */
:root {
  --bg: var(--color-background-primary);
  --surface: var(--color-background-secondary);
  --text: var(--color-text-primary);
  --muted: var(--color-text-secondary);
  --line: var(--color-border-primary);
  --accent: var(--color-background-inverse);
  --on-accent: var(--color-text-inverse);
  --danger: var(--color-text-danger);
}
button.quiet { background: transparent; border-color: transparent; color: var(--color-text-secondary); }
";

#[cfg(test)]
mod tests;
