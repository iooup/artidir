//! The `artidir` command, as an agent's script runs it: what the companion
//! needs of the workspace it asks there, a `cli` principal one verb at a
//! time (`run/README.md`). It reads none of the core's machine state.

use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// How to run the `artidir` command: its program.
#[derive(Debug, Clone)]
pub struct Artidir {
    pub program: PathBuf,
}

/// What `artidir get --json` answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Got {
    /// The file: its Ref and its content as text (`None` when it is not
    /// UTF-8 text).
    File {
        reference: String,
        content: Option<String>,
    },
    /// A refusal: its reason, and the Ref it names when it names one.
    Refused {
        reason: String,
        reference: Option<String>,
    },
}

/// What `artidir check --json` said of an agent's folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    /// Whether the folder's own manifest is valid.
    pub valid: bool,
    /// The apps at the folder, `.`, and below it, each by its path there.
    pub apps: Vec<String>,
}

impl Artidir {
    /// Runs `artidir <args> --json`, every argument after `--`, and reads
    /// its one JSON object; an answer that is not one is an error.
    fn json(&self, verb: &str, args: &[&OsStr]) -> Result<Value, String> {
        let out = Command::new(&self.program)
            .arg(verb)
            .arg("--json")
            .arg("--")
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("artidir could not start: {e}"))?;
        match out.status.code() {
            Some(0 | 1) => {}
            code => {
                let said = String::from_utf8_lossy(&out.stderr);
                return Err(format!(
                    "artidir {verb} ended with {}: {}",
                    code.map_or("a signal".to_owned(), |c| format!("exit {c}")),
                    said.trim()
                ));
            }
        }
        serde_json::from_slice(&out.stdout)
            .map_err(|_| format!("artidir {verb} gave no report this program reads"))
    }

    /// `artidir get <target> --json`: a file, or the refusal.
    pub fn get(&self, target: &OsStr) -> Result<Got, String> {
        let report = self.json("get", &[target])?;
        if let Some(error) = report.get("error") {
            let reason = error["reason"]
                .as_str()
                .ok_or("artidir get refused with no reason")?;
            return Ok(Got::Refused {
                reason: reason.to_owned(),
                reference: error["ref"].as_str().map(str::to_owned),
            });
        }
        let reference = report["ref"]
            .as_str()
            .ok_or("artidir get named no Ref")?
            .to_owned();
        let content = match (report["encoding"].as_str(), report["content"].as_str()) {
            (Some("utf8"), Some(text)) => Some(text.to_owned()),
            _ => None,
        };
        Ok(Got::File { reference, content })
    }

    /// `artidir check <folder> --json`: whether the folder's own manifest is
    /// valid, and each app at it (`.`) or below it.
    pub fn check(&self, folder: &Path) -> Result<Checked, String> {
        let report = self.json("check", &[folder.as_os_str()])?;
        if report.get("error").is_some() {
            return Ok(Checked::default());
        }
        let artifacts = report["results"][0]["artifacts"]
            .as_array()
            .ok_or("artidir check listed nothing")?;
        Ok(Checked {
            valid: artifacts
                .iter()
                .find(|a| a["rel"] == ".")
                .is_some_and(|a| a["manifest"]["state"] == "valid"),
            apps: artifacts
                .iter()
                .filter(|a| a["kind"] == "app")
                .filter_map(|a| a["rel"].as_str().map(str::to_owned))
                .collect(),
        })
    }
}
