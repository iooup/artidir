//! The third-party notices of the programs a release carries
//! (`xtask/notices/README.md`): every crate one of them links on macOS or on
//! Linux, from `cargo metadata` (so `Cargo.lock`), with the license files it
//! ships, or the text kept in `xtask/notices/` for a crate that ships none.
//! `cargo xtask gen` writes the file and `cargo xtask check` fails when it is
//! stale. Whatever ships one carries the file with it, beside the
//! Rust standard library's own notices; a window lists what it links
//! itself, in a file of its own.

use crate::metadata;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

/// Beside the crate of the binary it describes.
pub const OUT: &str = "hosts/cli/ThirdPartyNotices.txt";
/// Texts kept for the crates that ship none.
const KEPT: &str = "xtask/notices";
/// The programs these crates are linked into.
const BINARIES: [&str; 4] = ["artidir", "artidir-keys", "artidir-query", "artidir-run"];
/// The targets the programs are listed for: macOS, on Apple silicon and on
/// Intel, and Linux, as `script/linux-release.sh` builds it. A release for
/// another system adds its target here.
const TARGETS: [&str; 4] = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-musl",
    "x86_64-unknown-linux-musl",
];
/// The names, folded to upper case, of the files and folders in a crate's
/// root that hold its license texts.
const TEXT_NAMES: [&str; 6] = [
    "LICENSE",
    "LICENCE",
    "COPYING",
    "COPYRIGHT",
    "NOTICE",
    "UNLICENSE",
];
const WIDTH: usize = 79;

/// Crates that ship no license file, with the version in use and the text
/// their repository holds at that version's tag, kept in `xtask/notices/`.
/// A row for a version no longer linked, or for a crate that now ships its
/// own text, is an error, so the list cannot go stale.
const CRATES_WITHOUT_TEXTS: [(&str, &str, &str); 4] = [
    (
        "jsonschema-regex",
        "0.58.2",
        "jsonschema-rust-v0.58.2/LICENSE",
    ),
    (
        "jsonschema-value",
        "0.58.2",
        "jsonschema-rust-v0.58.2/LICENSE",
    ),
    ("uuid-simd", "0.8.0", "simd-v0.8.0/LICENSE"),
    ("vsimd", "0.8.0", "simd-v0.8.0/LICENSE"),
];

/// One crate a program links, and its license texts: a label (the file
/// it came from) and the text.
#[derive(Debug, PartialEq)]
struct Part {
    name: String,
    version: String,
    license: String,
    url: Option<String>,
    texts: Vec<(String, String)>,
}

impl Part {
    fn title(&self) -> String {
        format!("{} {}", self.name, self.version)
    }
}

/// The notices file, as `cargo xtask gen` writes it.
pub fn text(root: &Path) -> Result<String, String> {
    let args: Vec<&str> = TARGETS
        .iter()
        .flat_map(|target| ["--filter-platform", target])
        .collect();
    let metadata = metadata::cargo_metadata(root, &args)?;
    Ok(render(&crates(root, &metadata)?, &[unicode_data(root)?]))
}

/// The Unicode data the program's tables of characters are made from
/// (`xtask/unicode/README.md`), with the license Unicode publishes it
/// under.
fn unicode_data(root: &Path) -> Result<Part, String> {
    let version = crate::unicode::VERSION;
    let license = root.join(crate::unicode::DATA).join("license.txt");
    Ok(Part {
        name: "Unicode Character Database and emoji data".into(),
        version: version.into(),
        license: "Unicode-3.0".into(),
        url: Some(format!("https://www.unicode.org/Public/{version}/")),
        texts: vec![("license.txt".into(), read(&license)?)],
    })
}

/// Every crate outside the workspace that a program links, by name and
/// version, with its texts.
fn crates(root: &Path, metadata: &Value) -> Result<Vec<Part>, String> {
    let members = metadata::workspace_members(metadata);
    let packages: BTreeMap<&str, &Value> = metadata::packages(metadata)
        .into_iter()
        .filter_map(|p| p["id"].as_str().map(|id| (id, p)))
        .collect();
    let mut linked = BTreeSet::new();
    for binary in BINARIES {
        let start = metadata::package(metadata, binary)
            .and_then(|p| p["id"].as_str())
            .ok_or_else(|| format!("no workspace member named {binary}"))?;
        linked.extend(metadata::linked(metadata, start));
    }
    let mut parts = Vec::new();
    let mut problems = Vec::new();
    let mut kept_used = BTreeSet::new();
    for id in linked {
        if members.contains(id.as_str()) {
            continue;
        }
        let Some(package) = packages.get(id.as_str()) else {
            continue;
        };
        let name = package["name"].as_str().unwrap_or_default().to_owned();
        let version = package["version"].as_str().unwrap_or_default().to_owned();
        let manifest = package["manifest_path"].as_str().unwrap_or_default();
        let dir = Path::new(manifest).parent().unwrap_or(Path::new(""));
        let mut texts = shipped_texts(dir)?;
        if let Some(file) = package["license_file"].as_str()
            && !texts.iter().any(|(label, _)| label == file)
        {
            texts.push((file.to_owned(), read(&dir.join(file))?));
        }
        let kept = CRATES_WITHOUT_TEXTS
            .iter()
            .find(|(n, v, _)| *n == name && *v == version);
        match (texts.is_empty(), kept) {
            (true, Some((_, _, path))) => {
                kept_used.insert((name.clone(), version.clone()));
                texts.push((
                    "its repository's LICENSE at this version".into(),
                    read(&root.join(KEPT).join(path))?,
                ));
            }
            (true, None) => problems.push(format!(
                "{name} {version} ships no license file: keep the text its repository holds at \
                 that version's tag in {KEPT}/ and name it in CRATES_WITHOUT_TEXTS"
            )),
            (false, _) => {}
        }
        let license = package["license"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| package["license_file"].as_str().map(|f| format!("see {f}")))
            .unwrap_or_else(|| "no license stated".into());
        parts.push(Part {
            name,
            version,
            license,
            url: package["repository"].as_str().map(str::to_owned),
            texts,
        });
    }
    for (name, version, _) in CRATES_WITHOUT_TEXTS {
        if !kept_used.contains(&(name.to_owned(), version.to_owned())) {
            problems.push(format!(
                "CRATES_WITHOUT_TEXTS names {name} {version}, which is not linked or now ships \
                 its own license file: remove the row"
            ));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    parts.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(parts)
}

/// The license texts in a crate's root, sorted by name: each file whose
/// name starts with one of `TEXT_NAMES`, and the files of such a folder
/// (REUSE's `LICENSES/`).
fn shipped_texts(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    for name in sorted_names(dir)? {
        let upper = name.to_uppercase();
        if !TEXT_NAMES.iter().any(|prefix| upper.starts_with(prefix)) {
            continue;
        }
        let path = dir.join(&name);
        if path.is_file() {
            found.push((name.clone(), read(&path)?));
        } else if path.is_dir() {
            for inner in sorted_names(&path)? {
                if path.join(&inner).is_file() {
                    found.push((format!("{name}/{inner}"), read(&path.join(&inner))?));
                }
            }
        }
    }
    Ok(found)
}

/// A folder's entry names, sorted: directory order differs by platform.
fn sorted_names(dir: &Path) -> Result<Vec<String>, String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    Ok(names)
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// A text as printed: line endings and trailing spaces dropped, and the
/// blank lines around it.
fn normalized(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let start = lines
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(start, |i| i + 1);
    lines[start..end].join("\n")
}

/// `items` joined by ", " after `lead`, wrapped at `WIDTH` columns.
fn wrapped(lead: &str, items: &[String]) -> String {
    let mut out = String::new();
    let mut line = lead.to_owned();
    for (i, item) in items.iter().enumerate() {
        let piece = if i + 1 < items.len() {
            format!("{item},")
        } else {
            item.clone()
        };
        if line.len() > lead.len() && line.len() + 1 + piece.len() > WIDTH {
            out.push_str(line.trim_end());
            out.push('\n');
            line = " ".repeat(lead.len());
        } else if line.len() > lead.len() {
            line.push(' ');
        }
        line.push_str(&piece);
    }
    out.push_str(line.trim_end());
    out
}

fn heading(out: &mut String, title: &str) {
    let _ = writeln!(out, "{title}\n{}\n", "=".repeat(title.len()));
}

fn render(crates: &[Part], data: &[Part]) -> String {
    let mut out = String::new();
    heading(&mut out, "The artidir program: third-party notices");
    out.push_str(
        "The artidir program, and artidir-keys, artidir-query, and artidir-run beside\n\
         it, include the Rust crates listed here, as they are built for macOS and for\n\
         Linux, and tables of characters made from the Unicode data listed after\n\
         them. Each is used under its own license; the license texts follow the\n\
         lists, as each crate ships them and as Unicode publishes its own.\n\
         artidir-query includes SQLite, whose authors put it in the public domain.\n\n\
         The Rust standard library, which each program links, is used under\n\
         Apache-2.0 OR MIT; its notices, and those of the parts it includes, are the\n\
         Rust toolchain's own (share/doc/rust/COPYRIGHT-library.html), which a\n\
         distribution of any of them carries with this file.\n\n\
         Written by `cargo xtask gen` from Cargo.lock; do not edit it by hand.\n\n",
    );
    heading(&mut out, "Rust crates");
    for part in crates {
        let _ = writeln!(out, "{} ({})", part.title(), part.license);
        if let Some(url) = &part.url {
            let _ = writeln!(out, "  {url}");
        }
    }
    out.push('\n');
    heading(&mut out, "Unicode data");
    for part in data {
        let _ = writeln!(out, "{} ({})", part.title(), part.license);
        if let Some(url) = &part.url {
            let _ = writeln!(out, "  {url}");
        }
    }
    out.push('\n');
    heading(&mut out, "License texts");
    // Each distinct text once, in the order of its first use, with every
    // crate and file that ships it.
    let mut texts: Vec<(String, Vec<String>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for part in crates.iter().chain(data) {
        for (label, text) in &part.texts {
            let text = normalized(text);
            let user = format!("{} ({label})", part.title());
            match index.get(&text) {
                Some(&i) => texts[i].1.push(user),
                None => {
                    index.insert(text.clone(), texts.len());
                    texts.push((text, vec![user]));
                }
            }
        }
    }
    let rule = "-".repeat(WIDTH);
    for (text, users) in texts {
        let _ = writeln!(
            out,
            "{rule}\n{}\n{rule}\n\n{text}\n",
            wrapped("Used by: ", &users)
        );
    }
    format!("{}\n", out.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_loses_line_endings_trailing_spaces_and_blank_lines_around_it() {
        assert_eq!(
            normalized("\r\n\nMIT License  \r\n\r\nCopyright\t\n\n"),
            "MIT License\n\nCopyright"
        );
        assert_eq!(normalized("\n \n"), "");
    }

    #[test]
    fn the_users_of_a_text_wrap_at_the_width() {
        let items: Vec<String> = (0..12)
            .map(|i| format!("crate-{i} 1.0.{i} (LICENSE)"))
            .collect();
        let text = wrapped("Used by: ", &items);
        assert!(text.lines().all(|l| l.len() <= WIDTH), "{text}");
        assert!(
            text.lines().skip(1).all(|l| l.starts_with("         c")),
            "{text}"
        );
        assert_eq!(text.matches("(LICENSE)").count(), 12);
        assert_eq!(
            wrapped("Used by: ", &["a 1 (COPYING)".into()]),
            "Used by: a 1 (COPYING)"
        );
    }

    #[test]
    fn a_crate_s_texts_are_its_license_files_and_folders_sorted() {
        let dir = std::env::temp_dir().join(format!("xtask-notices-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("LICENSES")).unwrap();
        for (name, text) in [
            ("LICENSE-MIT", "mit"),
            ("COPYRIGHT", "who"),
            ("license.txt", "lower"),
            ("README.md", "not a license"),
            ("LICENSES/MIT.txt", "reuse"),
        ] {
            fs::write(dir.join(name), text).unwrap();
        }
        let texts = shipped_texts(&dir).unwrap();
        let _ = fs::remove_dir_all(&dir);
        let labels: Vec<&str> = texts.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "COPYRIGHT",
                "LICENSE-MIT",
                "LICENSES/MIT.txt",
                "license.txt"
            ]
        );
    }

    #[test]
    fn a_text_shared_by_parts_is_printed_once_with_every_user() {
        let part = |name: &str, texts: &[(&str, &str)]| Part {
            name: name.into(),
            version: "1.0.0".into(),
            license: "MIT".into(),
            url: None,
            texts: texts
                .iter()
                .map(|(l, t)| ((*l).to_owned(), (*t).to_owned()))
                .collect(),
        };
        let out = render(
            &[
                part("a", &[("LICENSE", "same\r\n")]),
                part("b", &[("LICENSE-MIT", "same")]),
                part("c", &[("COPYING", "other")]),
            ],
            &[part("d", &[("license.txt", "same")])],
        );
        assert_eq!(out.matches("\nsame\n").count(), 1, "{out}");
        assert!(
            out.contains(
                "Used by: a 1.0.0 (LICENSE), b 1.0.0 (LICENSE-MIT), d 1.0.0 (license.txt)\n"
            ),
            "{out}"
        );
        assert!(out.contains("Used by: c 1.0.0 (COPYING)\n"), "{out}");
        assert!(out.contains("a 1.0.0 (MIT)\n"), "{out}");
        assert!(
            out.contains("\nUnicode data\n============\n\nd 1.0.0 (MIT)\n"),
            "{out}"
        );
    }

    #[test]
    fn the_notices_are_the_program_s_and_name_no_window() {
        let out = render(&[], &[]);
        assert!(out.starts_with("The artidir program: third-party notices\n"));
        assert!(out.contains("\nRust crates\n===========\n"), "{out}");
        for of_a_window in ["Swift", "Contents/", "Package.resolved", ".app"] {
            assert!(!out.contains(of_a_window), "{of_a_window}: {out}");
        }
        assert!(out.lines().all(|line| line.len() <= WIDTH), "{out}");
    }
}
