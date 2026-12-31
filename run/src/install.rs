//! The companion as the user's own service (`run/README.md`): one `launchd`
//! agent on a Mac, one `systemd` user unit on Linux, each shown whole
//! before it changes the system. What it writes and what it runs are a
//! plan, built from the places it is given; nothing here picks a place.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The `launchd` agent's label, and its file's name with `.plist`.
pub const LABEL: &str = "com.artidir.run";
/// The `systemd` user unit's name.
pub const UNIT: &str = "artidir-run.service";

/// The system's service manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Launchd,
    Systemd,
}

impl Manager {
    /// The program that carries the plan out, unless another is given.
    pub fn command(self) -> &'static str {
        match self {
            Manager::Launchd => "launchctl",
            Manager::Systemd => "systemctl",
        }
    }
}

/// The program the service names, for this one at `exe`, its real path:
/// the first link in `folders` that leads to it, else itself. A link stays
/// where the user made it when the app whose bundle holds the program is
/// moved or replaced (`docs/releases.md`).
pub fn named_program(exe: PathBuf, folders: &[PathBuf]) -> PathBuf {
    folders
        .iter()
        .map(|folder| folder.join("artidir-run"))
        .find(|link| std::fs::canonicalize(link).is_ok_and(|real| real == exe))
        .unwrap_or(exe)
}

/// Whether `program` is a path in an app's bundle, which goes with it.
fn in_a_bundle(program: &Path) -> bool {
    program
        .parent()
        .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
}

/// Where the service goes and what installs it.
#[derive(Debug, Clone)]
pub struct Install {
    pub manager: Manager,
    /// The folder the service's file goes in.
    pub dir: PathBuf,
    /// The program run for the manager's commands.
    pub program: PathBuf,
    /// This program, which the service runs as `serve` ([`named_program`]).
    pub exe: PathBuf,
    /// The companion's own folder: the service's log is there.
    pub home: PathBuf,
    /// The places the service is given, as `install` was.
    pub env: Vec<(String, OsString)>,
    pub uid: u32,
}

/// One change to the system: a file written or removed, and the manager's
/// commands around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub file: PathBuf,
    /// The file's content when it is written; none when it is removed.
    pub content: Option<String>,
    /// Run before the file changes; a failure of these stops nothing.
    pub before: Vec<Vec<String>>,
    /// Run after; a failure of these is the plan's.
    pub after: Vec<Vec<String>>,
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// An `Environment=` assignment of a `systemd` unit, quoted: `\` and `"`
/// escaped, and `%` doubled, since it names a specifier there. `$` means
/// nothing in `Environment=` (systemd.exec(5)).
fn unit_assignment(text: &str) -> String {
    let inner = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{inner}\"")
}

/// A word of a `systemd` unit's `ExecStart=`, quoted as an assignment is,
/// and `$` doubled, since it names a variable there.
fn unit_word(text: &str) -> String {
    unit_assignment(text).replace('$', "$$")
}

/// `text` as it is, when a service's file can carry it so: UTF-8, with
/// no control character, which neither a plist nor a unit holds as it is.
fn carried<'a>(what: &str, text: &'a std::ffi::OsStr) -> Result<&'a str, String> {
    match text.to_str() {
        Some(t) if !t.chars().any(char::is_control) => Ok(t),
        Some(_) => Err(format!(
            "{what} holds a control character, which the service's file cannot carry as it is"
        )),
        None => Err(format!(
            "{what} is not UTF-8, which the service's file cannot carry as it is"
        )),
    }
}

impl Install {
    /// The service's file.
    pub fn file(&self) -> PathBuf {
        match self.manager {
            Manager::Launchd => self.dir.join(format!("{LABEL}.plist")),
            Manager::Systemd => self.dir.join(UNIT),
        }
    }

    /// Whether the service's file is there.
    pub fn installed(&self) -> bool {
        std::fs::symlink_metadata(self.file()).is_ok()
    }

    fn text(&self) -> Result<String, String> {
        let exe = carried("the path of artidir-run", self.exe.as_os_str())?;
        let log = self.home.join("serve.log");
        let log = carried("its folder's path", log.as_os_str())?;
        let mut env = Vec::new();
        for (k, v) in &self.env {
            env.push((k.as_str(), carried(k, v)?));
        }
        match self.manager {
            Manager::Launchd => {
                let env = if env.is_empty() {
                    String::new()
                } else {
                    let mut out = String::from("  <key>EnvironmentVariables</key>\n  <dict>\n");
                    for (k, v) in &env {
                        out.push_str(&format!(
                            "    <key>{}</key>\n    <string>{}</string>\n",
                            xml(k),
                            xml(v)
                        ));
                    }
                    out + "  </dict>\n"
                };
                Ok(format!(
                    r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- artidir-run's service, which starts the agents the user enabled with
     artidir-run enable. Written by artidir-run install; artidir-run
     uninstall removes it. -->
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>serve</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Background</string>
  <key>AbandonProcessGroup</key>
  <true/>
  <key>StandardOutPath</key>
  <string>{}</string>
  <key>StandardErrorPath</key>
  <string>{}</string>
{env}</dict>
</plist>
"#,
                    xml(exe),
                    xml(log),
                    xml(log)
                ))
            }
            Manager::Systemd => {
                let env: String = env
                    .iter()
                    .map(|(k, v)| format!("Environment={}\n", unit_assignment(&format!("{k}={v}"))))
                    .collect();
                Ok(format!(
                    "# artidir-run's service, which starts the agents the user enabled with\n\
                     # artidir-run enable. Written by artidir-run install; artidir-run\n\
                     # uninstall removes it.\n\
                     [Unit]\n\
                     Description=artidir-run: starts the agents the user enabled\n\
                     \n\
                     [Service]\n\
                     ExecStart={} serve\n\
                     Restart=always\n\
                     RestartSec=10\n\
                     KillMode=process\n\
                     {env}\
                     \n\
                     [Install]\n\
                     WantedBy=default.target\n",
                    unit_word(exe)
                ))
            }
        }
    }

    /// What `install` does, or why the service's file cannot say what it
    /// is given.
    pub fn install_plan(&self) -> Result<Plan, String> {
        if in_a_bundle(&self.exe) {
            return Err(
                "it is in the app's bundle, which a service would lose when the app is moved: in artidir, link the command in Settings › General › Command-line tool, which links artidir-run too"
                    .to_owned(),
            );
        }
        let file = self.file();
        let path = file.to_string_lossy().into_owned();
        let tool = self.program.to_string_lossy().into_owned();
        let words = |ws: &[&str]| ws.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let (before, after) = match self.manager {
            Manager::Launchd => {
                let domain = format!("gui/{}", self.uid);
                let before = if self.installed() {
                    vec![words(&[&tool, "bootout", &format!("{domain}/{LABEL}")])]
                } else {
                    Vec::new()
                };
                (before, vec![words(&[&tool, "bootstrap", &domain, &path])])
            }
            Manager::Systemd => (
                Vec::new(),
                vec![
                    words(&[&tool, "--user", "daemon-reload"]),
                    words(&[&tool, "--user", "enable", UNIT]),
                    words(&[&tool, "--user", "restart", UNIT]),
                ],
            ),
        };
        Ok(Plan {
            file,
            content: Some(self.text()?),
            before,
            after,
        })
    }

    /// What `uninstall` does.
    pub fn uninstall_plan(&self) -> Plan {
        let tool = self.program.to_string_lossy().into_owned();
        let words = |ws: &[&str]| ws.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let (before, after) = match self.manager {
            Manager::Launchd => (
                vec![words(&[
                    &tool,
                    "bootout",
                    &format!("gui/{}/{LABEL}", self.uid),
                ])],
                Vec::new(),
            ),
            Manager::Systemd => (
                vec![words(&[&tool, "--user", "disable", "--now", UNIT])],
                vec![words(&[&tool, "--user", "daemon-reload"])],
            ),
        };
        Plan {
            file: self.file(),
            content: None,
            before,
            after,
        }
    }

    /// Carries `plan` out: the commands before, the file, the commands
    /// after, each run as the plan shows it, by the program it names.
    pub fn carry_out(&self, plan: &Plan) -> Result<(), String> {
        for command in &plan.before {
            let _ = self.run(command);
        }
        match &plan.content {
            Some(content) => {
                std::fs::create_dir_all(&self.dir)
                    .map_err(|e| format!("{} could not be made: {e}", self.dir.display()))?;
                crate::list::replace_file(&plan.file, content.as_bytes())
                    .map_err(|e| format!("{} could not be written: {e}", plan.file.display()))?;
            }
            None => match std::fs::remove_file(&plan.file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{} could not be removed: {e}", plan.file.display())),
            },
        }
        for command in &plan.after {
            self.run(command)?;
        }
        Ok(())
    }

    fn run(&self, command: &[String]) -> Result<(), String> {
        let shown = command.join(" ");
        let status = Command::new(&self.program)
            .args(command.iter().skip(1).map(OsString::from))
            .status()
            .map_err(|e| format!("{shown}: {e}"))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("{shown} failed ({status})"))
        }
    }
}

/// `word` as a shell reads it, quoted when it holds what one would not
/// read as it is.
pub fn quoted(word: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "/._-:,=+@%".contains(c);
    if !word.is_empty() && word.chars().all(plain) {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// The plan as the user reads it before anything changes.
pub fn shown(plan: &Plan) -> String {
    let mut out = String::new();
    let line = |c: &Vec<String>| c.iter().map(|w| quoted(w)).collect::<Vec<_>>().join(" ");
    for command in &plan.before {
        out.push_str(&format!("$ {}\n", line(command)));
    }
    match &plan.content {
        Some(content) => {
            out.push_str(&format!("write {}:\n", plan.file.display()));
            for l in content.lines() {
                out.push_str(&format!("    {l}\n"));
            }
        }
        None => out.push_str(&format!("$ rm {}\n", quoted(&plan.file.to_string_lossy()))),
    }
    for command in &plan.after {
        out.push_str(&format!("$ {}\n", line(command)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(manager: Manager) -> Install {
        Install {
            manager,
            dir: PathBuf::from("/srv/u/LaunchAgents"),
            program: PathBuf::from("/srv/u/bin/the manager"),
            exe: PathBuf::from("/opt/a b/artidir-run"),
            home: PathBuf::from("/srv/u/run & co"),
            env: vec![("ARTIDIR_RUN_HOME".into(), OsString::from("/srv/u/run & co"))],
            uid: 501,
        }
    }

    #[test]
    fn the_launchd_agent_runs_serve_as_the_user_and_leaves_runs_going() {
        let plan = install(Manager::Launchd).install_plan().unwrap();
        let text = plan.content.unwrap();
        assert!(text.contains("<string>/opt/a b/artidir-run</string>\n    <string>serve</string>"));
        assert!(text.contains("<key>AbandonProcessGroup</key>\n  <true/>"));
        assert!(text.contains("/srv/u/run &amp; co/serve.log"));
        assert!(text.contains("<key>ARTIDIR_RUN_HOME</key>"));
        assert!(!text.contains("UserName"), "never another user");
        assert_eq!(
            plan.after,
            vec![vec![
                "/srv/u/bin/the manager".to_owned(),
                "bootstrap".into(),
                "gui/501".into(),
                "/srv/u/LaunchAgents/com.artidir.run.plist".into()
            ]]
        );
        let gone = install(Manager::Launchd).uninstall_plan();
        assert_eq!(gone.before[0][2], "gui/501/com.artidir.run");
        assert_eq!(gone.content, None);
    }

    #[test]
    fn a_units_environment_is_given_each_value_as_it_is() {
        let mut i = install(Manager::Systemd);
        i.env
            .push(("ARTIDIR_STATE_DIR".into(), "/srv/u/$x 100%".into()));
        let text = i.install_plan().unwrap().content.unwrap();
        // `$` means nothing in `Environment=`, and `%` is a specifier.
        assert!(
            text.contains("Environment=\"ARTIDIR_STATE_DIR=/srv/u/$x 100%%\"\n"),
            "{text}"
        );
    }

    #[test]
    fn a_value_a_services_file_cannot_carry_as_it_is_changes_nothing() {
        use std::os::unix::ffi::OsStringExt;
        for manager in [Manager::Launchd, Manager::Systemd] {
            let mut i = install(manager);
            i.env
                .push(("ARTIDIR".into(), "/srv/u/a\nExecStartPre=/bin/x".into()));
            let e = i.install_plan().unwrap_err();
            assert!(e.contains("ARTIDIR holds a control character"), "{e}");
            let mut i = install(manager);
            i.env.push((
                "ARTIDIR".into(),
                OsString::from_vec(b"/srv/u/\xff".to_vec()),
            ));
            assert!(i.install_plan().unwrap_err().contains("not UTF-8"));
            let mut i = install(manager);
            i.exe = PathBuf::from("/srv/u/a\rb");
            assert!(i.install_plan().is_err());
        }
    }

    #[test]
    fn the_systemd_unit_is_a_user_unit_that_leaves_runs_going() {
        let plan = install(Manager::Systemd).install_plan().unwrap();
        let text = plan.content.unwrap();
        assert!(text.contains("ExecStart=\"/opt/a b/artidir-run\" serve\n"));
        assert!(text.contains("KillMode=process\n"));
        assert!(text.contains("Environment=\"ARTIDIR_RUN_HOME=/srv/u/run & co\"\n"));
        assert!(text.contains("WantedBy=default.target"));
        assert!(plan.after.iter().all(|c| c[1] == "--user"));
        assert_eq!(unit_word("a%b$c\"d\\"), "\"a%%b$$c\\\"d\\\\\"");
        assert_eq!(unit_assignment("a%b$c"), "\"a%%b$c\"");
        let gone = install(Manager::Systemd).uninstall_plan();
        assert_eq!(
            gone.before[0],
            ["/srv/u/bin/the manager", "--user", "disable", "--now", UNIT]
        );
    }
}
