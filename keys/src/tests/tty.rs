//! `add` at a real terminal: a pseudo-terminal `script` gives a child of
//! this test binary, which runs `add` with stand-in stores but the
//! program's own terminal. The parent types at the terminal's other end
//! and reads all it shows.
//!
//! The key is pasted twice in one go, once the first question is shown,
//! with each line ended as a terminal ends it and as a copy from a page
//! does: both copies must answer, and neither may be shown. It is skipped, and
//! says so, where there is no `script`.

use super::lab::{HOST, Lab};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const CHILD: &str = "ARTIDIR_KEYS_TEST_TTY";
const SCRIPT: &str = "/usr/bin/script";
/// A key no other text holds, so the terminal's output can be searched.
const PASTED: &str = "sk-pasted-9c2e71d04b";

/// `script` running this test binary's child at a terminal of its own.
fn at_a_terminal(parent: &Path) -> Command {
    let exe = std::env::current_exe().unwrap();
    let args = [
        "--exact",
        "tests::tty::child_adds_at_a_terminal",
        "--ignored",
        "--test-threads=1",
        "--nocapture",
    ];
    let mut command = Command::new(SCRIPT);
    #[cfg(target_os = "linux")]
    command.args([
        "-q",
        "-e",
        "-c",
        &format!("{} {}", exe.display(), args.join(" ")),
        "/dev/null",
    ]);
    #[cfg(not(target_os = "linux"))]
    command.args(["-q", "/dev/null"]).arg(&exe).args(args);
    command.env(CHILD, parent);
    command
}

#[test]
fn a_key_pasted_twice_at_a_terminal_answers_both_questions_and_is_never_shown() {
    if !Path::new(SCRIPT).exists() {
        println!("skip: no {SCRIPT}");
        return;
    }
    // Lines as a terminal sends them, and as a copy from a page holds
    // them: the line feed after a carriage return answers nothing.
    for ending in ["\n", "\r\n"] {
        paste_twice(&format!("{PASTED}{ending}{PASTED}{ending}"));
    }
}

/// `paste` typed in one go once `add`'s first question shows.
fn paste_twice(paste: &str) {
    let parent = Lab::new();
    let mut script = at_a_terminal(&parent.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut shown = script.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match shown.read(&mut chunk) {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    if tx.send(chunk[..n].to_vec()).is_err() {
                        return;
                    }
                }
            }
        }
    });
    let mut screen = Vec::new();
    let read_until = |screen: &mut Vec<u8>, what: Option<&str>| -> bool {
        loop {
            match rx.recv_timeout(Duration::from_secs(20)) {
                Ok(bytes) => {
                    screen.extend_from_slice(&bytes);
                    if what.is_some_and(|w| String::from_utf8_lossy(screen).contains(w)) {
                        return true;
                    }
                }
                // The terminal's end: the child is done.
                Err(mpsc::RecvTimeoutError::Disconnected) => return what.is_none(),
                Err(mpsc::RecvTimeoutError::Timeout) => return false,
            }
        }
    };
    assert!(
        read_until(&mut screen, Some("The key for mail")),
        "the first question was never shown: {}",
        String::from_utf8_lossy(&screen)
    );
    let mut stdin = script.stdin.take().unwrap();
    stdin.write_all(paste.as_bytes()).unwrap();
    let ended = read_until(&mut screen, None);
    let _ = script.kill();
    let _ = script.wait();
    drop(stdin);
    let text = String::from_utf8_lossy(&screen).into_owned();
    assert!(
        ended,
        "add never ended once the key was pasted twice: {text}"
    );
    // Not the key, nor any piece of it that echo coming back for a moment
    // between the questions would show.
    for piece in PASTED.as_bytes().windows(6) {
        let piece = std::str::from_utf8(piece).unwrap();
        assert!(
            !text.contains(piece),
            "the terminal showed {piece:?}: {text}"
        );
    }
    let mark = |name: &str| std::fs::read_to_string(parent.root.join(name)).unwrap_or_default();
    assert_eq!(mark("code"), "0", "{text}");
    assert_eq!(mark("kept"), format!("mail@{HOST} {PASTED}\n"), "{text}");
}

#[test]
#[ignore = "run by the test above, at a terminal script gives it"]
fn child_adds_at_a_terminal() {
    let Some(parent) = std::env::var_os(CHILD).map(PathBuf::from) else {
        return;
    };
    let lab = Lab::new();
    let mut ctx = lab.ctx();
    ctx.stdin_terminal = true;
    ctx.lab.typed = None;
    let ran = super::lab::run(&ctx, &["add", "mail", "--host", HOST]);
    std::fs::write(parent.join("kept"), lab.kept("keychain")).unwrap();
    std::fs::write(parent.join("code"), ran.code.to_string()).unwrap();
}
