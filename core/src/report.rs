//! `core/report`: what `check` finds in an artifact (`spec/format.md` §7,
//! `spec/cli.md` §2). The issues of an app are its manifest's issues, the
//! schemas that are unavailable, a textual scan of its entry for what fails
//! in the sandbox, its data files that break their schema or their shape
//! or are too large for a chat, and a tile that shows nothing. The scan never parses or runs the entry, so a match
//! inside a comment is still reported; its findings advise and never block
//! anything (decision 25). `doctor` reports on the machine rather than on an
//! artifact (`spec/cli.md` §2.1), and `usage` on how artidir was used on it
//! (`spec/cli.md` §2.3). `hint` is the next step after a refusal,
//! which `artidir` and the MCP host both say (`spec/cli.md` §2.2),
//! `judged` the rule that shows text a person reads, which writes out what
//! moves or hides text and keeps what means something (`spec/cli.md` §2),
//! and `shape_failure` and `outbox_stem` how
//! `artidir take` judges the files an outbox names by their shape and
//! reads an outbox file's name (`spec/format.md` §3.5).

use crate::catalog::Folder;
use crate::ctx::Ctx;
use crate::fsroot::{Bounds, EntryKind, FsError, Root, Unlisted};
use crate::guest::{AppContract, Holds};
use crate::limits::as_usize;
use crate::limits::{CONTENT_SEARCH_MAX_FILE_BYTES, MCP_READ_MAX_BYTES};
use crate::manifest::{Issue, Severity, TileShape};
use crate::refs::{OwnRoot, Ref, Rel, SourceId};
use crate::schema;
use crate::store::{self, StoreError};
use regex::Regex;
use serde::Serialize;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

mod build;
mod doctor;
mod hint;
mod shape;
mod usage;

pub use artidir_base::text::{Fate, escaped, judged, kept};
pub use build::{BUILD, Build};
pub use doctor::{Doctor, DoctorSource, DoctorState, Temporary, WatchSystem, Watching, doctor};
pub use hint::{Reader, Refusal, hint};
pub use shape::{FileShape, ShapeFailure, outbox_stem, shape_failure};
pub use usage::{
    DAILY_USE_DAYS, Usage, UsageDoors, UsageError, UsagePlace, UsageUsed, UsageWeek, UsageWriter,
    usage,
};

/// Issue codes of `spec/format.md` §7 that `check` adds to a manifest's.
pub(crate) mod code {
    pub(crate) const SCHEMA_UNAVAILABLE: &str = "schema_unavailable";
    pub(crate) const DATA_SCHEMA_MISMATCH: &str = "data_schema_mismatch";
    pub(crate) const NOT_SELF_CONTAINED: &str = "entry_not_self_contained";
    pub(crate) const TALKS_TO_MODEL: &str = "talks_to_model";
    pub(crate) const WEB_STORAGE: &str = "uses_web_storage";
    pub(crate) const MODAL_DIALOG: &str = "uses_modal_dialog";
    pub(crate) const NAVIGATION: &str = "uses_navigation";
    pub(crate) const NETWORK_NOT_DECLARED: &str = "network_not_declared";
    pub(crate) const FOLDER_NOT_DECLARED: &str = "folder_not_declared";
    pub(crate) const TOO_LARGE_FOR_CHAT: &str = "data_too_large_for_chat";
    pub(crate) const TILE_EMPTY: &str = "tile_empty";
    pub(crate) const TILE_SHAPE: &str = "tile_shape";
    pub(crate) const DRAWING_VALUE: &str = "drawing_value";
    pub(crate) const CREDENTIAL_LIKE: &str = "credential_like_text";
    pub(crate) const EXTERNAL_CODE: &str = "external_code";
}

/// The issues of the folder `folder` at `rel`, which is not an app: its
/// manifest's, and, for an agent folder (`spec/format.md` §3.1), whether a
/// file in it looks like it holds a secret.
pub(crate) fn folder_issues(
    ctx: &Ctx,
    root: &Root,
    rel: &Rel,
    folder: &Folder,
) -> Result<Vec<Issue>, FsError> {
    let manifest = folder.manifest();
    let mut issues = manifest.issues_for(false);
    if manifest.agent.is_some() && holds_credentials(ctx, root, rel)? {
        issues.push(Issue::new(code::CREDENTIAL_LIKE, Severity::Warning, None));
    }
    Ok(issues)
}

/// Whether a file below `rel`, never hidden (the core reads no hidden
/// name) and never through a symlink, holds text that looks like a private
/// key, an access token of a form that names its issuer, or a secret
/// assigned a quoted value: at most `ContentSearchMaxFiles` files and
/// `ContentSearchMaxFileBytes` of each, within a walk's bounds
/// (`ScanMaxEntries`, `ScanMaxDepth`). A file with a NUL byte is not text.
fn holds_credentials(ctx: &Ctx, root: &Root, rel: &Rel) -> Result<bool, FsError> {
    let Some(secret) = secret() else {
        return Ok(false);
    };
    let max_files = as_usize::CONTENT_SEARCH_MAX_FILES;
    let mut files = 0usize;
    let mut walk = root.walk(ctx, rel, Bounds::scan(), &|_| true);
    while let Some(reached) = walk.next() {
        let listing = match reached.listing {
            Ok(listing) => listing,
            Err(Unlisted::Failed(FsError::Stopped(stop))) => return Err(FsError::Stopped(stop)),
            Err(_) => continue,
        };
        for listed in listing.entries.iter().filter(|l| l.kind == EntryKind::File) {
            let Ok(child) = reached.rel.join(&listed.name) else {
                continue;
            };
            files += 1;
            if files > max_files {
                return Ok(false);
            }
            let read =
                store::read_prefix(ctx, root, &child, CONTENT_SEARCH_MAX_FILE_BYTES, &|_| true);
            let bytes = match read {
                Ok(bytes) => bytes,
                Err(StoreError::Fs(FsError::Stopped(stop))) => {
                    return Err(FsError::Stopped(stop));
                }
                Err(_) => continue,
            };
            if !bytes.contains(&0) && secret.is_match(&String::from_utf8_lossy(&bytes)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Compiled once: what a secret looks like as text — a private key's
/// armor; an access token of a form that names its issuer (AWS, GitHub,
/// Slack, Google, and keys that begin `sk-`); and a password, secret, key,
/// or token assigned a quoted value of eight characters or more that holds
/// no placeholder.
fn secret() -> Option<&'static Regex> {
    static SECRET: OnceLock<Option<Regex>> = OnceLock::new();
    SECRET
        .get_or_init(|| {
            Regex::new(concat!(
                r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
                r"|\bAKIA[0-9A-Z]{16}\b",
                r"|\bgh[pousr]_[A-Za-z0-9]{36,}",
                r"|\bgithub_pat_[A-Za-z0-9_]{22,}",
                r"|\bxox[abposr]-[A-Za-z0-9-]{10,}",
                r"|\bAIza[0-9A-Za-z_-]{35}",
                r"|\bsk-[A-Za-z0-9_-]{20,}",
                r#"|(?i)\b(?:password|passwd|secret|api[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret)\b["']?\s*[:=]\s*["'][^"'\s<>{}$]{8,}["']"#,
            ))
            .ok()
        })
        .as_ref()
}

/// The issues of the app `folder`, whose contract is `contract` and which
/// holds `holds`.
pub(crate) fn app_issues(
    ctx: &Ctx,
    root: &Arc<Root>,
    folder: &Folder,
    contract: &AppContract,
    holds: &Holds,
) -> Result<Vec<Issue>, FsError> {
    let manifest = folder.manifest();
    let mut issues = manifest.issues_for(true);
    for (mapping, state) in manifest.schemas.iter().zip(&holds.schemas) {
        if !state.available && !mapping.in_data {
            issues.push(Issue::new(
                code::SCHEMA_UNAVAILABLE,
                Severity::Warning,
                Some(schemas_pointer(mapping.pattern.as_str())),
            ));
        }
    }
    match store::read(
        ctx,
        root,
        contract.entry.rel(),
        crate::limits::READ,
        &|_| true,
    ) {
        Ok(read) => {
            let folders: Vec<&str> = contract.folders.iter().map(|f| f.name.as_str()).collect();
            issues.extend(lint_entry(
                &String::from_utf8_lossy(&read.bytes),
                &contract.hosts,
                &folders,
            ));
        }
        Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(FsError::Stopped(stop)),
        Err(_) => {}
    }
    issues.extend(data_issues(ctx, root, folder, contract)?);
    issues.extend(tile_issues(ctx, root, folder, contract)?);
    let mut seen = Vec::new();
    issues.retain(|issue| {
        let key = (issue.code, issue.at.clone(), issue.url.clone());
        let fresh = !seen.contains(&key);
        seen.push(key);
        fresh
    });
    Ok(issues)
}

fn schemas_pointer(pattern: &str) -> String {
    format!("/schemas/{}", pattern.replace('~', "~0").replace('/', "~1"))
}

/// Compiled once: the patterns of the entry scan.
struct Lints {
    attribute: Regex,
    script: Regex,
    css_url: Regex,
    import: Regex,
    script_tag: Regex,
    link_tag: Regex,
    image_tag: Regex,
    rel: Regex,
    import_url: Regex,
    web_storage: Regex,
    modal: Regex,
    navigation: Regex,
    remote: Regex,
    folder: Regex,
}

fn lints() -> Option<&'static Lints> {
    static LINTS: OnceLock<Option<Lints>> = OnceLock::new();
    LINTS
        .get_or_init(|| {
            Some(Lints {
                attribute: Regex::new(
                    r#"(?i)\b(src|href)\s*=\s*(?:"([^"]*)"|'([^']*)'|`([^`]*)`|([^\s>"'`]+))"#,
                )
                .ok()?,
                script: Regex::new(r"(?is)<script(?:\s[^>]*)?>(.*?)(?:</script|\z)").ok()?,
                css_url: Regex::new(r#"(?i)\burl\(\s*(?:"([^"]*)"|'([^']*)'|([^)"']*))\s*\)"#)
                    .ok()?,
                import: Regex::new(r"(?i)@import\b").ok()?,
                script_tag: Regex::new(r"(?i)<script\b([^>]*)>").ok()?,
                link_tag: Regex::new(r"(?i)<link\b([^>]*)>").ok()?,
                image_tag: Regex::new(r"(?i)<img\b[^>]*>").ok()?,
                rel: Regex::new(r#"(?i)\brel\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>"']+))"#).ok()?,
                import_url: Regex::new(
                    r#"(?i)@import\s+(?:url\(\s*)?(?:"([^"]*)"|'([^']*)'|([^\s;)"']+))"#,
                )
                .ok()?,
                // `localStorage` and `sessionStorage` run, through the
                // storage layer (decision 55). Cache Storage may open in a
                // worker, and ends with it.
                web_storage: Regex::new(r"\bindexedDB\b|document\.cookie|\bcaches\.open\s*\(")
                    .ok()?,
                modal: Regex::new(r"\b(?:alert|confirm|prompt)\s*\(").ok()?,
                navigation: Regex::new(
                    r#"(?i)window\.open\s*\(|target\s*=\s*["']?_blank|<form\b[^>]*\baction\s*=|\blocation(?:\.href)?\s*=[^=]"#,
                )
                .ok()?,
                remote: Regex::new(r"(?i)\b(?:https|wss)://([a-z0-9.-]+)").ok()?,
                folder: Regex::new(r#"\.folder\(\s*["'`]([^"'`]*)["'`]\s*\)"#).ok()?,
            })
        })
        .as_ref()
}

/// Whether a URL an entry references keeps it self-contained.
fn inline_url(url: &str, href: bool) -> bool {
    let url = url.trim().to_ascii_lowercase();
    url.is_empty()
        || url.starts_with("data:")
        || url.starts_with("blob:")
        || (href && url.starts_with('#'))
}

/// Whether the policy shows an image at `url` once the user consents to
/// `network`: `https:` at one of its hosts, on the default port.
fn declared_image(url: &str, network: &[String]) -> bool {
    let url = url.trim().to_ascii_lowercase();
    url.strip_prefix("https://").is_some_and(|rest| {
        let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        network.iter().any(|h| h == host)
    })
}

/// The URLs of the scripts and stylesheets an entry loads from elsewhere:
/// each `<script src>`, `<link rel="stylesheet" href>`, and `@import` whose
/// URL is not `data:` or `blob:`, once each, in the order the entry names
/// them, at most `ExternalCodeMax`, each cut at `ExternalCodeUrlMaxBytes`
/// (`spec/format.md` §7). The policy loads none of them; an agent that
/// inlines each one makes the page whole.
fn external_code(lints: &Lints, text: &str) -> Vec<String> {
    let value = |c: &regex::Captures<'_>| {
        (2..=5)
            .find_map(|i| c.get(i))
            .map_or(String::new(), |m| m.as_str().trim().to_owned())
    };
    let attribute = |attributes: &str, name: &str| {
        lints
            .attribute
            .captures_iter(attributes)
            .find(|c| {
                c.get(1)
                    .is_some_and(|m| m.as_str().eq_ignore_ascii_case(name))
            })
            .map(|c| value(&c))
    };
    let mut found: Vec<(usize, String)> = Vec::new();
    for tag in lints.script_tag.captures_iter(text) {
        if let (Some(whole), Some(attributes)) = (tag.get(0), tag.get(1))
            && let Some(url) = attribute(attributes.as_str(), "src")
        {
            found.push((whole.start(), url));
        }
    }
    for tag in lints.link_tag.captures_iter(text) {
        let (Some(whole), Some(attributes)) = (tag.get(0), tag.get(1)) else {
            continue;
        };
        let stylesheet = lints.rel.captures(attributes.as_str()).is_some_and(|c| {
            (1..=3).find_map(|i| c.get(i)).is_some_and(|m| {
                m.as_str()
                    .split_ascii_whitespace()
                    .any(|w| w.eq_ignore_ascii_case("stylesheet"))
            })
        });
        if stylesheet && let Some(url) = attribute(attributes.as_str(), "href") {
            found.push((whole.start(), url));
        }
    }
    for import in lints.import_url.captures_iter(text) {
        if let Some(whole) = import.get(0) {
            let url = (1..=3)
                .find_map(|i| import.get(i))
                .map_or(String::new(), |m| m.as_str().trim().to_owned());
            found.push((whole.start(), url));
        }
    }
    found.sort_by_key(|(at, _)| *at);
    let mut urls: Vec<String> = Vec::new();
    for (_, url) in found {
        if inline_url(&url, false) {
            continue;
        }
        let url = cut(&url, as_usize::EXTERNAL_CODE_URL_MAX_BYTES);
        if !urls.contains(&url) {
            urls.push(url);
        }
        if urls.len() == as_usize::EXTERNAL_CODE_MAX {
            break;
        }
    }
    urls
}

/// `text` cut at `max` bytes, at a character boundary.
fn cut(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// The textual scan of an entry (`spec/format.md` §7): each finding once.
/// `network` and `folders` are what its manifest asks for.
pub(crate) fn lint_entry(text: &str, network: &[String], folders: &[&str]) -> Vec<Issue> {
    let Some(lints) = lints() else {
        return Vec::new();
    };
    let mut issues = Vec::new();
    let mut add = |code: &'static str, severity: Severity| {
        issues.push(Issue::new(code, severity, None));
    };
    // A script names a URL only in a string, so an unquoted value in a
    // script's body is code (`const src = D.src`), not a reference.
    let scripts: Vec<Range<usize>> = lints
        .script
        .captures_iter(text)
        .filter_map(|c| c.get(1).map(|m| m.range()))
        .collect();
    let in_script = |at: usize| {
        let after = scripts.partition_point(|body| body.end <= at);
        scripts.get(after).is_some_and(|body| body.start <= at)
    };
    let images: Vec<Range<usize>> = lints
        .image_tag
        .find_iter(text)
        .map(|tag| tag.range())
        .collect();
    let in_image = |at: usize| {
        let after = images.partition_point(|tag| tag.end <= at);
        images.get(after).is_some_and(|tag| tag.start <= at)
    };
    let attribute_leaves = lints.attribute.captures_iter(text).any(|c| {
        if c.get(5).is_some_and(|m| in_script(m.start())) {
            return false;
        }
        let href = c
            .get(1)
            .is_some_and(|m| m.as_str().eq_ignore_ascii_case("href"));
        let value = c
            .get(2)
            .or_else(|| c.get(3))
            .or_else(|| c.get(4))
            .or_else(|| c.get(5))
            .map_or("", |m| m.as_str());
        let image = !href && c.get(1).is_some_and(|m| in_image(m.start()));
        !(inline_url(value, href) || image && declared_image(value, network))
    });
    let css_leaves = lints.css_url.captures_iter(text).any(|c| {
        let value = c
            .get(1)
            .or_else(|| c.get(2))
            .or_else(|| c.get(3))
            .map_or("", |m| m.as_str());
        !inline_url(value, false)
    });
    if attribute_leaves || css_leaves || lints.import.is_match(text) {
        add(code::NOT_SELF_CONTAINED, Severity::Warning);
    }
    if text.contains("ui/message") || text.contains("ui/update-model-context") {
        add(code::TALKS_TO_MODEL, Severity::Advisory);
    }
    if lints.web_storage.is_match(text) {
        add(code::WEB_STORAGE, Severity::Warning);
    }
    if lints.modal.is_match(text) {
        add(code::MODAL_DIALOG, Severity::Warning);
    }
    if lints.navigation.is_match(text) {
        add(code::NAVIGATION, Severity::Warning);
    }
    let undeclared = lints.remote.captures_iter(text).any(|c| {
        c.get(1).is_some_and(|host| {
            let host = host.as_str().trim_end_matches('.').to_ascii_lowercase();
            !network.contains(&host)
        })
    });
    if undeclared {
        add(code::NETWORK_NOT_DECLARED, Severity::Warning);
    }
    let unasked = lints.folder.captures_iter(text).any(|c| {
        c.get(1)
            .is_some_and(|name| !folders.contains(&name.as_str()))
    });
    if unasked {
        add(code::FOLDER_NOT_DECLARED, Severity::Warning);
    }
    for url in external_code(lints, text) {
        issues.push(Issue {
            url: Some(url),
            ..Issue::new(code::EXTERNAL_CODE, Severity::Warning, None)
        });
    }
    issues
}

/// Data files that break their mapped schema or are too large to read in
/// a chat, among at most `DataMaxFiles` of them and within a walk's bounds
/// (`ScanMaxEntries`, `ScanMaxDepth`). Only what resolves inside the app
/// folder is listed or read: a `data/` that links out of it holds nothing
/// to check, wherever the check runs.
fn data_issues(
    ctx: &Ctx,
    root: &Arc<Root>,
    folder: &Folder,
    contract: &AppContract,
) -> Result<Vec<Issue>, FsError> {
    let manifest = folder.manifest();
    let mut issues = Vec::new();
    let limit = as_usize::DATA_MAX_FILES;
    let mut seen = 0usize;
    let mut validators: HashMap<String, Option<jsonschema::Validator>> = HashMap::new();
    let app = folder.resolved();
    let inside = |r: &Ref| r.source() == app.source() && r.rel().is_within(app.rel());
    let mut walk = root.walk(ctx, contract.data.rel(), Bounds::scan(), &inside);
    while let Some(reached) = walk.next() {
        let listing = match reached.listing {
            Ok(listing) => listing,
            Err(Unlisted::Failed(FsError::NotFound | FsError::NotAFolder)) => continue,
            Err(Unlisted::Failed(error)) => return Err(error),
            Err(Unlisted::Refused | Unlisted::Bound) => continue,
        };
        for listed in listing.entries.iter().filter(|l| l.kind == EntryKind::File) {
            let Ok(rel) = reached.rel.join(&listed.name) else {
                continue;
            };
            seen += 1;
            if seen > limit {
                return Ok(issues);
            }
            if listed.size > MCP_READ_MAX_BYTES {
                issues.push(Issue::new(
                    code::TOO_LARGE_FOR_CHAT,
                    Severity::Warning,
                    None,
                ));
            }
            let Some(below) = rel.below(contract.data.rel()) else {
                continue;
            };
            if !schema::is_json(&listed.name) {
                continue;
            }
            if let Some((shape, name)) = schema::shaped(manifest, &below) {
                let broken = store::read(ctx, root, &rel, crate::limits::READ, &inside)
                    .ok()
                    .and_then(|read| schema::parse_json(&read.bytes).ok())
                    .is_some_and(|value| crate::shape::check(shape, name, &value).is_err());
                if broken {
                    issues.push(Issue::new(
                        code::DATA_SCHEMA_MISMATCH,
                        Severity::Warning,
                        Some(shape.at().to_owned()),
                    ));
                }
            }
            let Some(mapping) = manifest.schema_for(below.as_str()) else {
                continue;
            };
            let validator = match validators.entry(mapping.pattern.as_str().to_owned()) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => new.insert(schema::compile(
                    ctx,
                    root,
                    folder.resolved(),
                    &mapping.schema,
                )?),
            };
            let Some(validator) = validator.as_ref() else {
                continue;
            };
            let broken = store::read(ctx, root, &rel, crate::limits::READ, &inside)
                .ok()
                .and_then(|read| schema::parse_json(&read.bytes).ok())
                .is_some_and(|value| schema::validate(validator, &value).is_err());
            if broken {
                issues.push(Issue::new(
                    code::DATA_SCHEMA_MISMATCH,
                    Severity::Warning,
                    Some(schemas_pointer(mapping.pattern.as_str())),
                ));
            }
        }
    }
    Ok(issues)
}

/// The advisories for a tile that gives nothing, for one whose shape is
/// not drawn, or not as its file says (`spec/format.md` §3.4), and for a
/// drawing one of whose parts waits for a value (§3.10). A tile
/// fails nothing where it is shown, so this is where whoever writes its
/// file learns that nothing shows. Only what resolves inside the app
/// folder is read, as for its data.
fn tile_issues(
    ctx: &Ctx,
    root: &Arc<Root>,
    folder: &Folder,
    contract: &AppContract,
) -> Result<Vec<Issue>, FsError> {
    let advisory = |code, at: &str| Issue::new(code, Severity::Advisory, Some(at.to_owned()));
    // The first part of the app's drawing that waits for a value.
    let waits = |given: usize| {
        let parts = &folder.manifest().drawing;
        let part = parts
            .iter()
            .position(|p| p.value.is_some_and(|v| v >= given));
        part.map(|part| advisory(code::DRAWING_VALUE, &format!("/drawing/{part}/value")))
    };
    let Some(tile) = &folder.manifest().tile else {
        return Ok(waits(0).into_iter().collect());
    };
    let app = folder.resolved();
    let inside = |r: &Ref| r.source() == app.source() && r.rel().is_within(app.rel());
    let shown = match contract.data.rel().join_rel(&tile.file) {
        Ok(file) => match store::read(ctx, root, &file, crate::limits::TILE_FILE, &inside) {
            Ok(read) => crate::tile::shown(tile, &read.bytes),
            Err(StoreError::Fs(FsError::Stopped(stop))) => return Err(FsError::Stopped(stop)),
            Err(_) => crate::tile::Shown::default(),
        },
        Err(_) => crate::tile::Shown::default(),
    };
    let mut issues = Vec::new();
    let lights = folder.manifest().drawing.iter().any(|p| p.value.is_some());
    if shown.is_empty() && !(lights && shown.values.is_some()) {
        issues.push(advisory(code::TILE_EMPTY, "/tile"));
    }
    issues.extend(waits(shown.values.as_ref().map_or(0, Vec::len)));
    match &tile.shape {
        Some(TileShape::Unknown) => {
            issues.push(advisory(code::TILE_SHAPE, "/tile/shape"));
        }
        Some(_) if shown.drawn.is_none_or(|drawn| drawn.clamped) => {
            issues.push(advisory(code::TILE_SHAPE, "/tile/values"));
        }
        _ => {}
    }
    Ok(issues)
}

/// The report version `check` writes (`spec/cli.md` §2).
pub const REPORT_VERSION: u32 = 1;

/// A path-free check report (`spec/schemas/report.v1.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    #[serde(rename = "reportVersion")]
    pub report_version: u32,
    pub tool: Tool,
    pub results: Vec<Checked>,
    pub summary: Summary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tool {
    pub name: String,
    pub version: String,
}

/// The artifacts under one checked folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    /// The folder as the caller named it, never absolute.
    pub root: String,
    pub artifacts: Vec<Artifact>,
}

/// A folder that is an app or has a manifest, and the checked folder
/// itself; `rel` is relative to the checked folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Artifact {
    pub rel: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest: Option<ManifestSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<ContractSummary>,
    pub issues: Vec<ReportIssue>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ManifestSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arti: Option<u8>,
    pub state: String,
}

/// An app's contract, with rels relative to the app folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContractSummary {
    pub entry: String,
    pub data: DataSummary,
    pub schemas: Vec<SchemaSummary>,
    pub network: NetworkSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DataSummary {
    pub writable: bool,
    pub files: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SchemaSummary {
    #[serde(rename = "match")]
    pub pattern: String,
    pub schema: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetworkSummary {
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportIssue {
    pub code: String,
    pub severity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The URL the issue names, as the entry gave it: page text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The next step, where the issue says a start would stop: the hint
    /// that start's refusal gives (`spec/cli.md` §2.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub errors: u64,
    pub warnings: u64,
    pub advisories: u64,
}

/// Why a folder could not be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// It is not a folder that can be opened.
    Unavailable(String),
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckError::Unavailable(root) => write!(f, "{root}: not a folder that can be opened"),
        }
    }
}

impl std::error::Error for CheckError {}

/// Checks each folder on its own (an app folder is self-contained):
/// `folders` pairs the name to report with its native path, which stays
/// here.
pub fn check(
    ctx: &crate::ctx::Ctx,
    folders: &[(String, std::path::PathBuf)],
) -> Result<Report, CheckError> {
    let mut results = Vec::new();
    for (shown, path) in folders {
        let root = Root::open(ctx, SourceId::own(OwnRoot::Check), path)
            .map(Arc::new)
            .map_err(|_| CheckError::Unavailable(shown.clone()))?;
        let artifacts =
            check_tree(ctx, &root).map_err(|_| CheckError::Unavailable(shown.clone()))?;
        results.push(Checked {
            root: shown.clone(),
            artifacts,
        });
    }
    Ok(report(results))
}

/// Checks the folder at `rel` in a source, as `check` checks a folder it
/// is given — opened as a root of its own, so nothing outside it is read —
/// and names it `shown`: for an agent, its Ref (`spec/mcp.md` §3).
pub(crate) fn check_folder(
    ctx: &crate::ctx::Ctx,
    root: &Root,
    rel: &Rel,
    shown: String,
) -> Result<Report, FsError> {
    let folder = Arc::new(root.subroot(ctx, rel, SourceId::own(OwnRoot::Check))?);
    let artifacts = check_tree(ctx, &folder)?;
    Ok(report(vec![Checked {
        root: shown,
        artifacts,
    }]))
}

/// The `check` issues of the folder at `rel` alone — an app's, or a
/// manifest's — read as `check_folder` reads it.
pub(crate) fn issues_at(
    ctx: &crate::ctx::Ctx,
    root: &Root,
    rel: &Rel,
) -> Result<Vec<ReportIssue>, FsError> {
    let folder = Arc::new(root.subroot(ctx, rel, SourceId::own(OwnRoot::Check))?);
    let loaded = crate::catalog::folder(ctx, &folder, &Rel::root())?;
    Ok(artifact(ctx, &folder, &Rel::root(), &loaded)?.issues)
}

/// A report of `results`, with the summary of their issues.
fn report(results: Vec<Checked>) -> Report {
    let mut summary = Summary::default();
    for issue in results
        .iter()
        .flat_map(|r| &r.artifacts)
        .flat_map(|a| &a.issues)
    {
        match issue.severity.as_str() {
            "error" => summary.errors += 1,
            "warning" => summary.warnings += 1,
            _ => summary.advisories += 1,
        }
    }
    Report {
        report_version: REPORT_VERSION,
        tool: Tool {
            name: "artidir".to_owned(),
            version: BUILD.version.to_owned(),
        },
        results,
        summary,
    }
}

/// The artifacts of one tree: its root folder, and each folder below that
/// is an app or has a manifest, in rel order; never through a symlink, and
/// within a walk's bounds (`ScanMaxEntries`, `ScanMaxDepth`).
fn check_tree(ctx: &crate::ctx::Ctx, root: &Arc<Root>) -> Result<Vec<Artifact>, FsError> {
    let mut artifacts = Vec::new();
    let mut walk = root.walk(ctx, &Rel::root(), Bounds::scan(), &|_| true);
    while let Some(reached) = walk.next() {
        let rel = reached.rel;
        let folder = crate::catalog::folder(ctx, root, &rel)?;
        let state = folder.manifest().state;
        if rel.is_root() || folder.is_app() || state != crate::manifest::State::Absent {
            artifacts.push(artifact(ctx, root, &rel, &folder)?);
        }
        if let Err(Unlisted::Failed(error)) = reached.listing {
            return Err(error);
        }
    }
    artifacts.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(artifacts)
}

fn artifact(
    ctx: &crate::ctx::Ctx,
    root: &Arc<Root>,
    rel: &Rel,
    folder: &Folder,
) -> Result<Artifact, FsError> {
    let manifest = folder.manifest();
    let state = match manifest.state {
        crate::manifest::State::Valid => "valid",
        crate::manifest::State::Absent => "absent",
        crate::manifest::State::Ignored => "ignored",
    };
    let (kind, contract, issues) = if folder.is_app() {
        let contract = crate::guest::contract(ctx, root, folder, None, None)?;
        let holds = crate::guest::holds(ctx, root, folder)?;
        let issues = app_issues(ctx, root, folder, &contract, &holds)?;
        let inside = |r: &crate::refs::Ref| {
            r.rel()
                .below(folder.resolved().rel())
                .map_or_else(|| r.rel().to_string(), |b| b.to_string())
        };
        let summary = ContractSummary {
            entry: contract.entry_rel.to_string(),
            data: DataSummary {
                writable: contract.writable,
                files: holds.files,
            },
            schemas: holds
                .schemas
                .iter()
                .map(|s| SchemaSummary {
                    pattern: s.pattern.clone(),
                    schema: inside(&s.schema),
                    state: if s.available { "valid" } else { "unavailable" }.to_owned(),
                })
                .collect(),
            network: NetworkSummary {
                hosts: contract.hosts.clone(),
            },
        };
        ("app", Some(summary), issues)
    } else {
        ("folder", None, folder_issues(ctx, root, rel, folder)?)
    };
    Ok(Artifact {
        rel: rel.to_string(),
        kind: kind.to_owned(),
        manifest: Some(ManifestSummary {
            arti: manifest.version,
            state: state.to_owned(),
        }),
        contract,
        issues: issues
            .into_iter()
            .map(|i| ReportIssue {
                code: i.code.to_owned(),
                severity: match i.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::Advisory => "advisory",
                }
                .to_owned(),
                at: i.at,
                url: i.url,
                hint: None,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests;
