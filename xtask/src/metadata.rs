//! What `cargo metadata` says of the workspace: its packages, its
//! members, and what one of them links. `cargo xtask check` reads it, and
//! so do the notices `cargo xtask gen` writes.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::process::Command;

/// `cargo metadata` of the workspace, with `extra` arguments (such as
/// `--filter-platform`). Locked: the checks and the notices read the
/// committed `Cargo.lock`, never one cargo rewrote.
pub(crate) fn cargo_metadata(root: &Path, extra: &[&str]) -> Result<Value, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args(["metadata", "--locked", "--format-version", "1"])
        .args(extra)
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

/// Every package `cargo metadata` names.
pub(crate) fn packages(metadata: &Value) -> Vec<&Value> {
    metadata["packages"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

/// The ids of the workspace's members.
pub(crate) fn workspace_members(metadata: &Value) -> BTreeSet<&str> {
    metadata["workspace_members"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// The workspace member named `name`.
pub(crate) fn package<'a>(metadata: &'a Value, name: &str) -> Option<&'a Value> {
    let members = workspace_members(metadata);
    packages(metadata)
        .into_iter()
        .find(|p| p["name"] == name && p["id"].as_str().is_some_and(|id| members.contains(id)))
}

/// The ids of the packages `start` reaches through normal dependencies:
/// what it links, and the procedural macros that expand into it.
pub(crate) fn linked(metadata: &Value, start: &str) -> BTreeSet<String> {
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n["id"].as_str().map(|id| (id, n)))
        .collect();
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([start.to_owned()]);
    while let Some(id) = queue.pop_front() {
        let Some(node) = nodes.get(id.as_str()) else {
            continue;
        };
        for dep in node["deps"].as_array().into_iter().flatten() {
            let normal = dep["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["kind"].is_null());
            if let Some(pkg) = dep["pkg"].as_str().filter(|_| normal)
                && seen.insert(pkg.to_owned())
            {
                queue.push_back(pkg.to_owned());
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_normal_dependencies_are_linked() {
        let metadata = json!({"resolve": {"nodes": [
            {"id": "bin", "deps": [
                {"pkg": "lib", "dep_kinds": [{"kind": null}]},
                {"pkg": "test-only", "dep_kinds": [{"kind": "dev"}]},
                {"pkg": "build-only", "dep_kinds": [{"kind": "build"}]}
            ]},
            {"id": "lib", "deps": [
                {"pkg": "macro", "dep_kinds": [{"kind": null}]}
            ]},
            {"id": "macro", "deps": []},
            {"id": "test-only", "deps": [{"pkg": "never", "dep_kinds": [{"kind": null}]}]}
        ]}});
        assert_eq!(
            linked(&metadata, "bin"),
            BTreeSet::from(["lib".to_owned(), "macro".to_owned()])
        );
    }
}
