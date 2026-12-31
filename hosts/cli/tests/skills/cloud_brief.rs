//! The cloud producer: `examples/create-agent/cloud-brief`.

use super::common::{Scratch, repo, text};
use super::{TEMPLATES, agent_state, copy_dir, files, json_file, outside_state, scratch};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

const CLOUD: &str = ".agents/skills/artidir/examples/create-agent/cloud-brief";

/// The cloud-producer example is its template filled: the same record
/// writer, the same runner but its last line, the template's own part of
/// the puller as it is, a task and a README that keep the template's
/// words, and a card that says it runs in the cloud.
#[test]
fn the_cloud_example_is_its_template_filled() {
    let read = |path: &str| std::fs::read_to_string(repo().join(path)).unwrap();
    assert_eq!(
        read(&format!("{CLOUD}/record.py")),
        read(&format!("{TEMPLATES}/record.py")),
        "one record writer"
    );
    assert_eq!(
        read(&format!("{CLOUD}/run/run.sh")),
        read(&format!("{TEMPLATES}/run/run.sh")).replace("{{COMMAND}}", "python3 puller.py"),
        "one runner"
    );
    let tail = |text: &str| text[text.find("# The mirror").unwrap()..].to_owned();
    assert_eq!(
        tail(&read(&format!("{CLOUD}/puller.py"))),
        tail(&read(&format!("{TEMPLATES}/cloud-producer/puller.py"))),
        "the template's own part is kept"
    );
    for file in ["TASK.md", "README.md"] {
        let filled = read(&format!("{CLOUD}/{file}"));
        let template = read(&format!("{TEMPLATES}/cloud-producer/{file}"));
        let mut rest = filled.as_str();
        for literal in template
            .split("{{")
            .map(|part| part.split_once("}}").map_or(part, |(_, after)| after))
        {
            let at = rest
                .find(literal)
                .unwrap_or_else(|| panic!("{file} keeps {literal:?}"));
            rest = &rest[at + literal.len()..];
        }
    }
    for file in ["arti.json", "TASK.md", "README.md", "puller.py"] {
        assert!(
            !read(&format!("{CLOUD}/{file}")).contains("{{"),
            "{file} is filled"
        );
    }
    let card = json_file(&repo().join(CLOUD).join("arti.json"));
    let template = json_file(&repo().join(TEMPLATES).join("cloud-producer/arti.json"));
    assert_eq!(card["icon"], template["icon"]);
    assert_eq!(card["agent"]["where"], "cloud");
    assert_eq!(template["agent"]["where"], "cloud");
    assert_eq!(
        card["agent"]["fills"],
        json!(["main:apps/notebook/data/briefs/morning-brief.html"])
    );
}

/// `command` with the environment `inherited` gives it, less every
/// variable whose name begins with `GIT_`. Run from a git hook, or from
/// `git rebase --exec` in a linked worktree, the tests inherit `GIT_DIR`:
/// a `git init` meant for a scratch folder would make that repository
/// bare instead.
fn without_git_vars(
    command: &mut Command,
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
) -> &mut Command {
    command.env_clear().envs(
        inherited
            .into_iter()
            .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_")),
    )
}

/// Runs git in `dir` as the test's stand-in for the cloud agent, with
/// nothing from the machine's own configuration, nor any git variable of
/// the test's own environment.
fn git_in(s: &Scratch, dir: &Path, args: &[&str]) {
    git_from(s, dir, args, std::env::vars_os());
}

/// [`git_in`], given the environment it inherits.
fn git_from(
    s: &Scratch,
    dir: &Path,
    args: &[&str],
    inherited: impl IntoIterator<Item = (OsString, OsString)>,
) {
    let out = without_git_vars(&mut Command::new("git"), inherited)
        .args([
            "-c",
            "user.name=Cloud",
            "-c",
            "user.email=cloud@example.com",
        ])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(dir)
        .env("HOME", s.0.join("home"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
}

/// The cloud-brief agent in a scratch workspace with the notebook it
/// fills, a bare repository standing in for the cloud agent's, and the
/// cloud agent's own clone, its puller filled with that repository.
struct Brief {
    app: PathBuf,
    agent: PathBuf,
    remote: PathBuf,
    cloud: PathBuf,
}

fn brief(s: &Scratch) -> Brief {
    let app = s.0.join("ws/apps/notebook");
    copy_dir(&repo().join("templates/notebook"), &app);
    let agent = s.0.join("ws/agents/cloud-brief");
    copy_dir(&repo().join(CLOUD), &agent);
    let remote = s.0.join("remote.git");
    let cloud = s.0.join("cloud");
    for dir in [&remote, &cloud, &s.0.join("home")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    git_in(s, &remote, &["init", "--bare", "-q"]);
    git_in(s, &cloud, &["init", "-q"]);
    let puller = agent.join("puller.py");
    let filled = std::fs::read_to_string(&puller).unwrap().replace(
        "https://git.example.com/me/morning-brief.git",
        remote.to_str().unwrap(),
    );
    std::fs::write(&puller, filled).unwrap();
    Brief {
        app,
        agent,
        remote,
        cloud,
    }
}

/// The cloud agent's push of a day: `files` written, `removed` taken out,
/// and its run record.
fn push(s: &Scratch, b: &Brief, files: &[(&str, &str)], removed: &[&str], day: u32) {
    for (rel, body) in files {
        s.file(&format!("cloud/{rel}"), body);
    }
    for rel in removed {
        git_in(s, &b.cloud, &["rm", "-q", rel]);
    }
    s.file(
        &format!("cloud/runs/202609{day:02}T040000Z-brief.json"),
        &format!(
            "{{\"version\":1,\"start\":\"2026-09-{day:02}T07:00:00+03:00\",\"end\":\"2026-09-{day:02}T07:02:00+03:00\",\"outcome\":\"ok\",\"job\":\"brief\",\"note\":\"6 items\"}}\n"
        ),
    );
    git_in(s, &b.cloud, &["add", "-A"]);
    git_in(s, &b.cloud, &["commit", "-q", "-m", "The brief"]);
    git_in(
        s,
        &b.cloud,
        &["push", "-q", b.remote.to_str().unwrap(), "main"],
    );
}

/// The puller as its runner starts it, with no git variable of the test's
/// own environment.
fn puller(s: &Scratch, b: &Brief) -> Command {
    let mut command = Command::new("/bin/sh");
    without_git_vars(&mut command, std::env::vars_os())
        .arg(b.agent.join("run/run.sh"))
        .env("ARTIDIR", env!("CARGO_BIN_EXE_artidir"))
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .env("HOME", s.0.join("home"))
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command
}

/// The morning brief as its puller runs it. Before the cloud agent pushes,
/// nothing happens. Then each push comes through artidir: the brief is
/// created, then replaced under the revision the puller wrote, and history
/// names the agent; the cloud agent's run records are copied, and the
/// puller records none of its own. A brief the user changed here is kept
/// and the cloud's waits; a file the app refuses waits too; the run that
/// finds them says so, once. Deleting a waiting copy keeps the user's, and
/// the next run says nothing waits. The mirror stays outside the
/// workspace, and the folders check clean.
#[test]
fn the_cloud_example_brings_each_push_through_artidir() {
    const BRIEF_1: &str = "<!doctype html>\n<title>Brief, 1 September</title>\n<p>One</p>\n";
    const BRIEF_2: &str = "<!doctype html>\n<title>Brief, 2 September</title>\n<p>Two</p>\n";
    const BRIEF_3: &str = "<!doctype html>\n<title>Brief, 3 September</title>\n<p>Three</p>\n";
    const MINE: &str = "<!doctype html>\n<title>My brief</title>\n<p>Kept</p>\n";
    let s = scratch();
    let b = brief(&s);
    let (app, agent) = (b.app.clone(), b.agent.clone());
    let push = |files: &[(&str, &str)], removed: &[&str], day: u32| {
        push(&s, &b, files, removed, day);
    };
    let run = || {
        let out = puller(&s, &b).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    };
    let records = || {
        let mut names: Vec<String> = std::fs::read_dir(agent.join("runs"))
            .map(|dir| {
                dir.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };
    let brief = app.join("data/briefs/morning-brief.html");
    let read = |path: &Path| std::fs::read_to_string(path).unwrap();

    let kept = outside_state(&agent);
    run();
    assert!(!brief.exists(), "nothing before the first push");
    assert!(records().is_empty());

    push(&[("data/morning-brief.html", BRIEF_1)], &[], 1);
    run();
    assert_eq!(read(&brief), BRIEF_1);
    assert_eq!(
        records(),
        ["20260901T040000Z-brief.json"],
        "the cloud's record, and none of the puller's"
    );
    assert_eq!(
        read(&agent.join("runs/20260901T040000Z-brief.json")),
        read(&b.cloud.join("runs/20260901T040000Z-brief.json"))
    );
    let mirror =
        s.0.join("home/Library/Application Support/artidir-agents/cloud-brief.git");
    assert!(
        mirror.join("HEAD").is_file(),
        "the mirror, outside the workspace"
    );
    assert!(
        files(&s.0.join("ws"))
            .keys()
            .all(|rel| !rel.contains(".git/")),
        "no repository in the workspace"
    );

    push(&[("data/morning-brief.html", BRIEF_2)], &[], 2);
    run();
    assert_eq!(
        read(&brief),
        BRIEF_2,
        "replaced under the revision it wrote"
    );
    let by_the_agent = std::fs::read_dir(s.0.join("state/history/activity"))
        .unwrap()
        .map(|e| read(&e.unwrap().path()))
        .filter(|r| r.contains(r#""by":"cloud-brief""#))
        .count();
    assert_eq!(by_the_agent, 2, "history names the agent for each write");

    let ref_ = "main:apps/notebook/data/briefs/morning-brief.html";
    let got: Value =
        serde_json::from_slice(&s.artidir(&["get", ref_, "--json"], "").stdout).unwrap();
    let base = got["revision"].as_str().unwrap();
    let put = s.artidir(&["put", ref_, "--base", base], MINE);
    assert_eq!(put.status.code(), Some(0), "{}", text(&put.stderr));
    push(
        &[
            ("data/morning-brief.html", BRIEF_3),
            ("data/broken.json", "{ not json"),
        ],
        &[],
        3,
    );
    run();
    assert_eq!(read(&brief), MINE, "the user's change is kept");
    assert_eq!(
        read(&agent.join("state/conflicts/morning-brief.html")),
        BRIEF_3
    );
    assert_eq!(read(&agent.join("state/refused/broken.json")), "{ not json");
    assert!(
        !app.join("data/briefs/broken.json").exists(),
        "the app refused it"
    );
    let names = records();
    assert_eq!(names.len(), 4, "{names:?}");
    let waits = json_file(&agent.join("runs").join(&names[3]));
    assert_eq!(waits["job"], "pull");
    assert_eq!(waits["outcome"], "failed");
    assert_eq!(
        waits["note"],
        "2 files wait for you: broken.json, morning-brief.html"
    );
    let shown_in_artidir = agent_state(&s, "cloud-brief");
    assert_eq!(shown_in_artidir["state"], "failed", "{shown_in_artidir}");

    run();
    assert_eq!(records().len(), 4, "said once");

    push(&[], &["data/broken.json"], 4);
    std::fs::remove_file(agent.join("state/conflicts/morning-brief.html")).unwrap();
    run();
    let names = records();
    assert_eq!(names.len(), 6, "{names:?}");
    assert_eq!(names[3], "20260904T040000Z-brief.json");
    let cleared = json_file(&agent.join("runs").join(&names[5]));
    assert_eq!(
        (&cleared["job"], &cleared["outcome"], &cleared["note"]),
        (&json!("pull"), &json!("ok"), &json!("Nothing waits now"))
    );
    assert_eq!(read(&brief), MINE, "the user kept theirs");
    let shown_in_artidir = agent_state(&s, "cloud-brief");
    assert_eq!(shown_in_artidir["state"], "on_time", "{shown_in_artidir}");
    assert!(!agent.join("state/lock").exists(), "the lock is freed");

    let check = s.artidir(
        &[
            "check",
            "agents/cloud-brief",
            "apps/notebook",
            "--strict",
            "--json",
        ],
        "",
    );
    assert_eq!(check.status.code(), Some(0), "{}", text(&check.stdout));
    let report: Value = serde_json::from_slice(&check.stdout).unwrap();
    assert_eq!(report["summary"]["warnings"], 0, "{report}");
    assert_eq!(
        outside_state(&agent),
        kept,
        "a run wrote in its folder outside state/ and runs/"
    );
}

/// What a repository holds, file by file: the test's measure of whether
/// git touched it.
fn repository(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    files(&dir.join(".git"))
}

/// A `GIT_DIR` the tests inherit, as from a git hook or `git rebase
/// --exec` in a linked worktree, reaches no repository: `git_in` leaves
/// it out, so the scratch folder is the one made bare, and the
/// repository the variable names is as it was.
#[test]
fn a_git_dir_the_tests_inherit_reaches_no_repository() {
    let s = scratch();
    let theirs = s.0.join("theirs");
    let made = s.0.join("made.git");
    for dir in [&theirs, &made, &s.0.join("home")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    git_in(&s, &theirs, &["init", "-q"]);
    let before = repository(&theirs);
    let inherited =
        std::env::vars_os().chain([("GIT_DIR".into(), theirs.join(".git").into_os_string())]);
    git_from(&s, &made, &["init", "--bare", "-q"], inherited);
    assert_eq!(repository(&theirs), before, "the repository GIT_DIR names");
    assert!(
        made.join("HEAD").is_file(),
        "the scratch folder is made bare"
    );
}

/// The puller run where a hook or a scheduler left `GIT_DIR`,
/// `GIT_WORK_TREE`, and `GIT_INDEX_FILE` naming the user's own repository:
/// it makes its mirror and fetches into it as before, and that repository
/// is as it was.
#[test]
fn the_puller_reaches_no_repository_its_environment_names() {
    const BRIEF: &str = "<!doctype html>\n<title>Brief, 1 September</title>\n<p>One</p>\n";
    let s = scratch();
    let b = brief(&s);
    let theirs = s.0.join("theirs");
    std::fs::create_dir_all(&theirs).unwrap();
    git_in(&s, &theirs, &["init", "-q"]);
    s.file("theirs/notes.md", "mine\n");
    git_in(&s, &theirs, &["add", "notes.md"]);
    git_in(&s, &theirs, &["commit", "-q", "-m", "Mine"]);
    let before = repository(&theirs);
    push(&s, &b, &[("data/morning-brief.html", BRIEF)], &[], 1);
    let out = puller(&s, &b)
        .env("GIT_DIR", theirs.join(".git"))
        .env("GIT_WORK_TREE", &theirs)
        .env("GIT_INDEX_FILE", theirs.join(".git/index"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(repository(&theirs), before, "the user's repository");
    assert_eq!(
        std::fs::read_to_string(b.app.join("data/briefs/morning-brief.html")).unwrap(),
        BRIEF,
        "the push came through the puller's own mirror"
    );
    let mirror =
        s.0.join("home/Library/Application Support/artidir-agents/cloud-brief.git");
    assert!(mirror.join("HEAD").is_file());
}

/// A variable a later git names as a repository's own, and the puller's
/// list does not, is left out too: the puller asks this git for its list.
/// A stand-in for git, in `~/.local/bin`, which the runner puts first on
/// PATH, names one more, `GIT_LATER_REPOSITORY`, and notes each git the
/// puller runs that still has it.
#[test]
fn the_puller_leaves_out_what_its_git_names_as_a_repositorys_own() {
    use std::os::unix::fs::PermissionsExt;
    const BRIEF: &str = "<!doctype html>\n<title>Brief, 1 September</title>\n<p>One</p>\n";
    let s = scratch();
    let b = brief(&s);
    push(&s, &b, &[("data/morning-brief.html", BRIEF)], &[], 1);
    let bin = s.0.join("home/.local/bin");
    let seen = s.0.join("seen.txt");
    s.file(
        "home/.local/bin/git",
        "#!/bin/sh\n\
         # The stand-in is first on PATH: the real git is the next one.\n\
         PATH=\"${PATH#*:}\"\n\
         if [ \"$1 $2\" = \"rev-parse --local-env-vars\" ]; then git \"$@\" && echo GIT_LATER_REPOSITORY; exit; fi\n\
         [ -z \"${GIT_LATER_REPOSITORY+set}\" ] || echo \"$*\" >> \"$SEEN\"\n\
         exec git \"$@\"\n",
    );
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = puller(&s, &b)
        .env("GIT_LATER_REPOSITORY", s.0.join("theirs/.git"))
        .env("SEEN", &seen)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        std::fs::read_to_string(&seen).ok(),
        None,
        "a git the puller ran had it"
    );
    assert_eq!(
        std::fs::read_to_string(b.app.join("data/briefs/morning-brief.html")).unwrap(),
        BRIEF
    );
}
