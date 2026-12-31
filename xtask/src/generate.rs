//! `cargo xtask gen`: the API types, the method table, and the Swift client,
//! from `spec/schemas/api.v1.json` (`spec/api.md`); the skills' references;
//! the tables of the rule that shows text a person reads, from the Unicode
//! data in `xtask/unicode/`, and the copy of its outcomes beside them
//! (`xtask/src/unicode.rs`); and the program's
//! third-party notices (`xtask/src/notices.rs`). `cargo
//! xtask check` fails when a generated file differs from what this would
//! write now.
//!
//! The schema uses a small part of JSON Schema, and this generator knows
//! exactly that part: `$ref` to `$defs`, `type` (string, integer, number,
//! boolean, array, object), `enum`, `const`, `oneOf` (a type or null; or
//! alternative property sets of one object), `allOf` (merged objects), and
//! `additionalProperties` (a map). Anything else is an error, so a schema
//! change the generator cannot express fails loudly; so is a schema that
//! gives two top-level types one name in either client, as a def and a
//! method's own Swift type would, and the error names both. Value constraints
//! (`minimum`, `maxLength`, `pattern`, …) are the params validator's, which
//! reads the schema text embedded in the Rust output.
//!
//! `model` reads the schema into types and methods; `rust` and `swift`
//! write each language's file from the model.

mod model;
mod rust;
mod swift;

use model::Model;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

pub const SCHEMA: &str = "spec/schemas/api.v1.json";
pub const RUST: &str = "core/src/rpc/api.rs";
/// The Swift client, in a folder no window owns: each window compiles a
/// copy it checks against this one.
pub const SWIFT: &str = "clients/swift/API.swift";

pub fn run(root: &Path) -> ExitCode {
    let files = match outputs(root) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("FAIL  cargo xtask gen: {error}");
            return ExitCode::FAILURE;
        }
    };
    for (path, text) in files {
        let full = root.join(&path);
        if fs::read_to_string(&full).ok().as_deref() == Some(text.as_str()) {
            println!("same  {path}");
            continue;
        }
        let made = full.parent().map_or(Ok(()), fs::create_dir_all);
        if let Err(error) = made.and_then(|()| fs::write(&full, text)) {
            eprintln!("FAIL  {path}: {error}");
            return ExitCode::FAILURE;
        }
        println!("wrote {path}");
    }
    ExitCode::SUCCESS
}

/// Every generated file and the text it should hold: the API from its
/// schema, the text rule's tables from the Unicode data
/// (`xtask/src/unicode.rs`), each skill reference from its source
/// (`xtask/src/skills.rs`), and the third-party notices from `Cargo.lock`
/// (`xtask/src/notices.rs`).
pub fn outputs(root: &Path) -> Result<Vec<(String, String)>, String> {
    let text = fs::read_to_string(root.join(SCHEMA)).map_err(|e| format!("{SCHEMA}: {e}"))?;
    let model = Model::from_schema(&text)?;
    let mut files = vec![
        (RUST.to_owned(), rust::rust(&model, &text)),
        (SWIFT.to_owned(), swift::swift(&model)),
    ];
    files.extend(crate::unicode::outputs(root)?);
    let references = crate::skills::references(root)?;
    for (source, out) in &references {
        let text = fs::read_to_string(root.join(source)).map_err(|e| format!("{source}: {e}"))?;
        let generated = crate::skills::reference(source, &text, out, &references);
        files.push((out.clone(), generated));
    }
    files.push((crate::notices::OUT.to_owned(), crate::notices::text(root)?));
    let marker = crate::skills::marker(root, &files)?;
    files.push((crate::skills::MARKER_OUT.to_owned(), marker));
    Ok(files)
}

/// Doc lines; a Markdown link target in a description keeps working.
fn doc_lines(out: &mut String, indent: &str, text: &str) {
    for line in text.lines() {
        let _ = writeln!(out, "{indent}/// {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::model::Model;

    /// A schema with every construct the generator knows.
    pub(super) const SMALL: &str = r##"{
      "apiVersion": 1,
      "$defs": {
        "Ref": {"type": "string", "pattern": "^x$"},
        "Mode": {"enum": ["utf8", "not_needed"]},
        "Principal": {"enum": ["shell", "guest", "cli", "mcp"]},
        "Item": {"type": "object", "required": ["ref"], "description": "An item.",
                 "properties": {"ref": {"$ref": "#/$defs/Ref"}, "fileKind": {"type": "string"},
                                "by": {"$ref": "#/$defs/Principal"}}}
      },
      "methods": {
        "a.get": {"op": "read", "principals": ["shell", "mcp"],
          "params": {"type": "object", "required": ["ref"], "properties": {
            "ref": {"$ref": "#/$defs/Ref"},
            "baseRevision": {"oneOf": [{"type": "string"}, {"type": "null"}]},
            "limits": {"type": "object", "additionalProperties": {"type": "integer"}},
            "extra": {"type": "object"},
            "grant": {"oneOf": [{"type": "boolean"}, {"const": "propose"}]}}},
          "result": {"type": "object", "required": ["entries"], "properties": {
            "entries": {"type": "array", "items": {"allOf": [{"$ref": "#/$defs/Item"},
              {"type": "object", "properties": {"score": {"type": "number"}, "match": {"enum": ["name"]}}}]}}}}},
        "b.call": {"op": "per-tool", "principals": ["guest"],
          "params": {"type": "object", "oneOf": [
            {"required": ["refs"], "properties": {"refs": {"type": "array", "items": {"$ref": "#/$defs/Ref"}}}},
            {"required": ["dir"], "properties": {"dir": {"$ref": "#/$defs/Ref"}}}]},
          "result": {"type": "object"}},
        "c.hello": {"op": null, "principals": ["shell"],
          "params": {"type": "object", "properties": {}}, "result": {"type": "object", "properties": {}}}
      },
      "notifications": {"c.changed": {"params": {"type": "object", "properties": {}}}},
      "errors": {"conflict": -32010}
    }"##;

    pub(super) fn model() -> Model {
        Model::from_schema(SMALL).unwrap()
    }
}
