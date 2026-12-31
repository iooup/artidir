//! What every agent template shares: a card true before its schedule is
//! installed, and the record writer, `record.py`.

use super::common::{repo, text};
use super::{TEMPLATES, json_file, kept_copy, run_sh, scratch};
use serde_json::{Value, json};

/// A card made from a template is true before anything is installed: its
/// agent runs by hand, and it holds no expectation, so the Agents section
/// shows it on request rather than late for a schedule that does not run.
/// Installing the schedule changes both (the templates' README, step 5).
#[test]
fn each_template_card_runs_by_hand_until_its_schedule_is_installed() {
    for template in [
        "script-importer",
        "scheduled-producer",
        "inbox-worker",
        "outbox-worker",
        "suggester",
        "cloud-producer",
    ] {
        let card = json_file(&repo().join(TEMPLATES).join(template).join("arti.json"));
        let runner = card["agent"]["runner"].as_str().unwrap();
        assert!(
            runner.contains("by hand: sh run/run.sh"),
            "{template}: {runner}"
        );
        assert!(!runner.contains("launchd"), "{template}: {runner}");
        assert!(card["agent"].get("expect").is_none(), "{template}");
    }
    let readme = std::fs::read_to_string(repo().join(TEMPLATES).join("README.md")).unwrap();
    assert!(
        readme.contains("make the card say so"),
        "the install step keeps the card true"
    );
}

/// The record writer as a wrapper: with `--result`, a command that ends
/// without a `RESULT:` line failed, its last words the note — an agent that
/// stops short of its task did not do it — while a `RESULT:` line decides
/// as before; without `--result`, the exit code decides.
#[test]
fn a_run_that_must_end_with_a_result_failed_without_one() {
    let s = scratch();
    let agent = s.0.join("agent");
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::copy(
        repo().join(TEMPLATES).join("record.py"),
        agent.join("record.py"),
    )
    .unwrap();
    let wrap = |args: &[&str]| {
        let out = std::process::Command::new("python3")
            .arg("record.py")
            .args(args)
            .current_dir(&agent)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    };
    wrap(&[
        "--job",
        "stopped",
        "--result",
        "--",
        "/bin/echo",
        "I have no Bash here",
    ]);
    wrap(&[
        "--job",
        "done",
        "--result",
        "--",
        "/bin/sh",
        "-c",
        "echo working; echo 'RESULT: ok'",
    ]);
    wrap(&["--job", "script", "--", "/bin/echo", "done"]);
    let mut records: Vec<Value> = std::fs::read_dir(agent.join("runs"))
        .unwrap()
        .map(|e| json_file(&e.unwrap().path()))
        .collect();
    records.sort_by_key(|r| r["job"].as_str().unwrap().to_owned());
    let seen: Vec<(Value, Value, Value)> = records
        .iter()
        .map(|r| (r["job"].clone(), r["outcome"].clone(), r["note"].clone()))
        .collect();
    assert_eq!(
        seen,
        [
            (json!("done"), json!("ok"), Value::Null),
            (json!("script"), json!("ok"), Value::Null),
            (
                json!("stopped"),
                json!("failed"),
                json!("Ended without a result: I have no Bash here")
            ),
        ]
    );
}

/// A wrapped command that runs past `--timeout` is stopped and its run
/// recorded as failed, so a hung agent neither holds its lock for hours nor
/// goes unrecorded; and a run says what it wrote, each Ref with the
/// revision it left, its job kept to 64 characters (`spec/format.md` §3.2).
#[test]
fn a_run_past_its_timeout_failed_and_a_run_says_what_it_wrote() {
    let s = scratch();
    let agent = s.0.join("agent");
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::copy(
        repo().join(TEMPLATES).join("record.py"),
        agent.join("record.py"),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let hung = std::process::Command::new("python3")
        .args([
            "record.py",
            "--job",
            "hung",
            "--timeout",
            "1",
            "--",
            "/bin/sh",
            "-c",
            "echo started; exec sleep 30",
        ])
        .current_dir(&agent)
        .output()
        .unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "stopped, not waited for"
    );
    assert_ne!(hung.status.code(), Some(0), "{}", text(&hung.stderr));
    let wrote = std::process::Command::new("python3")
        .arg("-c")
        .arg(
            "from record import Run\n\
             with Run(job='بايت' * 40) as run:\n    \
                 run.wrote('main:apps/a/data/x.json', 'sha256:' + '0' * 64)\n",
        )
        .current_dir(&agent)
        .output()
        .unwrap();
    assert_eq!(wrote.status.code(), Some(0), "{}", text(&wrote.stderr));
    let records: Vec<Value> = std::fs::read_dir(agent.join("runs"))
        .unwrap()
        .map(|e| json_file(&e.unwrap().path()))
        .collect();
    let hung = records.iter().find(|r| r["job"] == "hung").unwrap();
    assert_eq!(hung["outcome"], "failed");
    assert_eq!(hung["note"], "Stopped after 1 second without finishing");
    let wrote = records.iter().find(|r| r["job"] != "hung").unwrap();
    assert_eq!(wrote["job"].as_str().unwrap().chars().count(), 64);
    assert_eq!(
        wrote["wrote"],
        json!([{ "ref": "main:apps/a/data/x.json", "revision": format!("sha256:{}", "0".repeat(64)) }])
    );
}

/// `spec/format.md` §3.2: a sort by name is a sort by start, so a run of a
/// job that starts in the same second as the one before sorts after it.
#[test]
fn records_of_one_job_in_one_second_sort_in_the_order_they_ran() {
    let s = scratch();
    let agent = s.0.join("agent");
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::copy(
        repo().join(TEMPLATES).join("record.py"),
        agent.join("record.py"),
    )
    .unwrap();
    let out = std::process::Command::new("python3")
        .arg("-c")
        .arg(
            "import datetime\n\
             from record import Run\n\
             start = datetime.datetime(2026, 10, 7, 6, 0, tzinfo=datetime.timezone.utc)\n\
             for note in ['first', 'second', 'third']:\n    \
                 run = Run(job='import')\n    \
                 run.start = start\n    \
                 run.note = note\n    \
                 run.write()\n",
        )
        .current_dir(&agent)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let mut names: Vec<String> = std::fs::read_dir(agent.join("runs"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let notes: Vec<Value> = names
        .iter()
        .map(|n| json_file(&agent.join("runs").join(n))["note"].clone())
        .collect();
    assert_eq!(
        notes,
        [json!("first"), json!("second"), json!("third")],
        "{names:?}"
    );
}

/// `run/run.sh` runs one run at a time: its lock holds the run's process
/// id. While that run lives, a start is turned away; once it was killed,
/// with no chance to remove its lock, the next start takes the lock over
/// at once rather than six hours later.
#[test]
fn a_killed_runs_lock_is_taken_over_at_the_next_start() {
    use std::os::unix::process::CommandExt;
    let s = scratch();
    let agent = s.0.join("agent");
    let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
        .unwrap()
        .replace(
            "{{COMMAND}}",
            r#"if [ -n "$HOLD" ]; then sleep 30; fi; echo ran >> state/ran"#,
        );
    std::fs::create_dir_all(agent.join("run")).unwrap();
    std::fs::write(agent.join("run/run.sh"), script).unwrap();
    let start = || {
        std::process::Command::new("/bin/sh")
            .arg(agent.join("run/run.sh"))
            .env_remove("HOLD")
            .output()
            .unwrap()
    };
    let mut holder = std::process::Command::new("/bin/sh")
        .arg(agent.join("run/run.sh"))
        .env("HOLD", "1")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid_file = agent.join("state/lock/pid");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::read_to_string(&pid_file).map_or(true, |pid| pid.trim().is_empty()) {
        assert!(
            std::time::Instant::now() < deadline,
            "the holder took no lock"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        std::fs::read_to_string(&pid_file).unwrap().trim(),
        holder.id().to_string(),
        "the lock holds the run's process id"
    );
    let turned = start();
    assert_eq!(turned.status.code(), Some(0));
    assert!(
        text(&turned.stderr).contains("still going"),
        "{}",
        text(&turned.stderr)
    );
    assert!(!agent.join("state/ran").exists());
    // Killed, with the whole of its process group: no trap runs. Without
    // `--`, Debian's `kill` reads `-1234` as `-1`: every process of the user.
    let killed = std::process::Command::new("kill")
        .args(["-KILL", "--", &format!("-{}", holder.id())])
        .status()
        .unwrap();
    assert!(killed.success());
    holder.wait().unwrap();
    assert!(pid_file.exists(), "a killed run leaves its lock");
    let next = start();
    assert_eq!(next.status.code(), Some(0), "{}", text(&next.stderr));
    assert_eq!(
        std::fs::read_to_string(agent.join("state/ran")).unwrap(),
        "ran\n",
        "{}",
        text(&next.stderr)
    );
    assert!(!agent.join("state/lock").exists(), "and removes it after");
    assert!(!agent.join("state/lock.take").exists());
    // A lock that names no process is turned away until it is six hours
    // old: whose it is cannot be told.
    std::fs::create_dir(agent.join("state/lock")).unwrap();
    let turned = start();
    assert!(
        text(&turned.stderr).contains("still going"),
        "{}",
        text(&turned.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(agent.join("state/ran")).unwrap(),
        "ran\n"
    );
}

/// A lock that names no process is taken over once it is six hours old:
/// in the agent's folder, and in the copy artidir-run keeps and runs,
/// whose `state` is a link to the agent's own.
#[test]
fn a_lock_six_hours_old_is_taken_over_through_the_copys_link_too() {
    let s = scratch();
    let agent = s.0.join("ws/agents/a");
    let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
        .unwrap()
        .replace("{{COMMAND}}", "echo ran >> state/ran");
    std::fs::create_dir_all(agent.join("run")).unwrap();
    std::fs::write(agent.join("run/run.sh"), script).unwrap();
    std::fs::write(agent.join("arti.json"), "{}").unwrap();
    let copy = kept_copy(&s, &agent);
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 3600);
    for (n, from) in [&agent, &copy].into_iter().enumerate() {
        let lock = agent.join("state/lock");
        std::fs::create_dir(&lock).unwrap();
        std::fs::File::open(&lock)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let out = run_sh(from, &agent).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            std::fs::read_to_string(agent.join("state/ran"))
                .unwrap_or_default()
                .lines()
                .count(),
            n + 1,
            "from {}: {}",
            from.display(),
            text(&out.stderr)
        );
        assert!(!lock.exists());
    }
}

/// Run by hand, an agent's folder holds its own `state/`, `runs/`, and
/// card: `run/run.sh` refuses, in words and before it writes anything,
/// one that is a link, which a writer of the workspace could plant to lead
/// a run elsewhere. Run from the copy artidir-run keeps, it is told the
/// folder, and a copy run without being told is refused as well.
#[test]
fn a_link_for_state_runs_or_the_card_is_refused_by_hand() {
    let s = scratch();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 3600);
    for name in ["state", "runs", "arti.json"] {
        let agent = s.0.join(format!("ws/agents/{name}-linked"));
        let elsewhere = s.0.join(format!("elsewhere-{name}"));
        let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
            .unwrap()
            .replace("{{COMMAND}}", "echo ran >> ran");
        std::fs::create_dir_all(agent.join("run")).unwrap();
        std::fs::write(agent.join("run/run.sh"), script).unwrap();
        // An old lock there, which a run must not take over through it.
        std::fs::create_dir_all(elsewhere.join("lock")).unwrap();
        std::fs::File::open(elsewhere.join("lock"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        std::fs::write(elsewhere.join("arti.json"), "{}").unwrap();
        for top in ["state", "runs", "arti.json"] {
            if top != name && top != "arti.json" {
                std::fs::create_dir_all(agent.join(top)).unwrap();
            }
        }
        if name != "arti.json" {
            std::fs::write(agent.join("arti.json"), "{}").unwrap();
        }
        let target = if name == "arti.json" {
            elsewhere.join("arti.json")
        } else {
            elsewhere.clone()
        };
        std::os::unix::fs::symlink(&target, agent.join(name)).unwrap();
        let out = run_sh(&agent, &agent).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{name}: {}", text(&out.stderr));
        assert!(
            text(&out.stderr).contains(&format!("run.sh: {name} is a link")),
            "{}",
            text(&out.stderr)
        );
        assert!(!agent.join("ran").exists(), "{name}: it ran");
        let mut left: Vec<String> = std::fs::read_dir(&elsewhere)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["arti.json", "lock"], "{name}: it wrote elsewhere");
    }
    // A copy whose run is not told the folder is refused, its links seen
    // as links.
    let agent = s.0.join("ws/agents/copied");
    let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
        .unwrap()
        .replace("{{COMMAND}}", "echo ran >> state/ran");
    std::fs::create_dir_all(agent.join("run")).unwrap();
    std::fs::write(agent.join("run/run.sh"), script).unwrap();
    std::fs::write(agent.join("arti.json"), "{}").unwrap();
    let copy = kept_copy(&s, &agent);
    let out = run_sh(&copy, &copy).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(!agent.join("state/ran").exists());
    let out = run_sh(&copy, &agent).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        std::fs::read_to_string(agent.join("state/ran")).unwrap(),
        "ran\n"
    );
}

/// The lock is a folder `run/run.sh` makes: one that is a link, which no
/// run makes and a writer of the workspace could plant, is refused in
/// words before its `pid` is read, by hand and from the copy, so a run
/// removes nothing it leads to.
#[test]
fn a_lock_that_is_a_link_is_refused_before_it_is_read() {
    let s = scratch();
    let agent = s.0.join("ws/agents/a");
    let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
        .unwrap()
        .replace("{{COMMAND}}", "echo ran >> state/ran");
    std::fs::create_dir_all(agent.join("run")).unwrap();
    std::fs::write(agent.join("run/run.sh"), script).unwrap();
    std::fs::write(agent.join("arti.json"), "{}").unwrap();
    let copy = kept_copy(&s, &agent);
    let elsewhere = s.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    // A process id no process holds, which a run takes as one left by a
    // run that was killed.
    std::fs::write(elsewhere.join("pid"), "999999\n").unwrap();
    for name in ["lock", "lock.take"] {
        for from in [&agent, &copy] {
            let link = agent.join("state").join(name);
            std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
            let out = run_sh(from, &agent).output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{name}: {}", text(&out.stderr));
            assert!(
                text(&out.stderr).contains(&format!("run.sh: state/{name} is a link")),
                "{}",
                text(&out.stderr)
            );
            assert!(elsewhere.join("pid").exists(), "{name}: removed through it");
            assert!(!agent.join("state/ran").exists(), "{name}: it ran");
            std::fs::remove_file(&link).unwrap();
        }
    }
    let out = run_sh(&copy, &agent).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        std::fs::read_to_string(agent.join("state/ran")).unwrap(),
        "ran\n"
    );
}

/// The lock's `pid` is read only as a plain file, and only its first
/// bytes: a pipe, or a link to one or to a device, put there makes no run
/// wait.
#[test]
fn a_locks_pid_that_is_no_plain_file_makes_no_run_wait() {
    use std::os::unix::process::CommandExt;
    let s = scratch();
    let agent = s.0.join("ws/agents/a");
    let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
        .unwrap()
        .replace("{{COMMAND}}", "echo ran >> state/ran");
    std::fs::create_dir_all(agent.join("run")).unwrap();
    std::fs::write(agent.join("run/run.sh"), script).unwrap();
    std::fs::create_dir_all(agent.join("state/lock")).unwrap();
    let pid = agent.join("state/lock/pid");
    let fifo = s.0.join("fifo");
    let mkfifo = |at: &std::path::Path| {
        let made = std::process::Command::new("mkfifo").arg(at).status();
        assert!(made.unwrap().success());
    };
    mkfifo(&fifo);
    for case in ["a pipe", "a link to a pipe", "a link to a device"] {
        let _ = std::fs::remove_file(&pid);
        match case {
            "a pipe" => mkfifo(&pid),
            "a link to a pipe" => std::os::unix::fs::symlink(&fifo, &pid).unwrap(),
            _ => std::os::unix::fs::symlink("/dev/zero", &pid).unwrap(),
        }
        let mut child = run_sh(&agent, &agent)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if std::time::Instant::now() > deadline {
                let _ = std::process::Command::new("kill")
                    .args(["-9", "--", &format!("-{}", child.id())])
                    .status();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let status = status.unwrap_or_else(|| panic!("{case}: the run waited"));
        // The lock is a run's as far as it can tell: this one starts nothing.
        assert_eq!(status.code(), Some(0), "{case}");
        assert!(!agent.join("state/ran").exists(), "{case}");
    }
}

/// `run/run.sh` names the run every write of it belongs to: the id
/// `artidir-run` gave it, kept as given, or a new one for each run, in
/// the grammar of an outbox file's id (`spec/refs-and-storage.md` §8,
/// `run/README.md`).
#[test]
fn each_run_has_its_id_the_one_it_was_given_or_its_own() {
    let s = scratch();
    let agent = s.0.join("agent");
    let script = std::fs::read_to_string(repo().join(TEMPLATES).join("run/run.sh"))
        .unwrap()
        .replace(
            "{{COMMAND}}",
            r#"printf '%s\n' "$ARTIDIR_RUN" >> state/ids"#,
        );
    std::fs::create_dir_all(agent.join("run")).unwrap();
    std::fs::write(agent.join("run/run.sh"), script).unwrap();
    let run = |given: Option<&str>| {
        let mut command = std::process::Command::new("/bin/sh");
        command
            .arg(agent.join("run/run.sh"))
            .env_clear()
            .env("HOME", &s.0)
            .env("PATH", "/usr/bin:/bin");
        if let Some(id) = given {
            command.env("ARTIDIR_RUN", id);
        }
        let out = command.output().unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
    };
    run(Some("20261219t101500-3f9a0c1e"));
    run(None);
    run(None);
    let ids = std::fs::read_to_string(agent.join("state/ids")).unwrap();
    let ids: Vec<&str> = ids.lines().collect();
    assert_eq!(ids[0], "20261219t101500-3f9a0c1e");
    for id in &ids[1..] {
        let first = id.bytes().next().unwrap();
        assert!(
            id.len() <= 64
                && (first.is_ascii_lowercase() || first.is_ascii_digit())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "{id}"
        );
    }
    assert_ne!(ids[1], ids[2], "each run its own");
}
