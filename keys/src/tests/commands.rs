//! `add`, `list`, `remove`, and `log`: which store a key goes to and how
//! it is asked for, what a binding holds, and what each says.

use super::lab::{HOST, KEY, Lab, Tool, mode_of, run, uses};
use crate::log::{self, Use};
use std::os::unix::fs::PermissionsExt;

fn terminal(lab: &Lab) -> crate::context::Context {
    let mut ctx = lab.ctx();
    ctx.stdin_terminal = true;
    ctx.lab.typed = Some(vec![format!("{KEY}\n").into_bytes(); 2]);
    ctx
}

fn linux_terminal(lab: &Lab) -> crate::context::Context {
    let mut ctx = terminal(lab);
    ctx.mac = false;
    ctx
}

/// `key`, typed twice.
fn typing(ctx: &mut crate::context::Context, key: &[u8]) {
    let mut line = key.to_vec();
    line.push(b'\n');
    ctx.lab.typed = Some(vec![line.clone(), line]);
}

/// The line `security -i` is given to keep `key` for `mail`.
fn keychain_line(key: &str) -> String {
    let quoted = key.replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "add-generic-password -s \"artidir-keys\" -a \"mail@api.example.com\" -l \"artidir-keys: mail for api.example.com\" -U -w \"{quoted}\"\n"
    )
}

#[test]
fn a_keychain_s_tool_is_given_the_key_on_its_standard_input_never_as_an_argument() {
    let lab = Lab::new();
    let mut ctx = terminal(&lab);
    // A key with each byte security -i reads as a quote or an escape.
    let key = format!("{KEY}\"q\\b");
    typing(&mut ctx, key.as_bytes());
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(lab.argv(Tool::Security, 1), ["-i"]);
    assert_eq!(
        String::from_utf8(lab.stdin(Tool::Security, 1)).unwrap(),
        keychain_line(&key)
    );
    // It is read back as send reads it.
    assert_eq!(
        lab.argv(Tool::Security, 2),
        [
            "find-generic-password",
            "-s",
            "artidir-keys",
            "-a",
            "mail@api.example.com",
            "-w"
        ]
    );
    assert!(
        lab.kept("keychain")
            .contains(&format!("mail@{HOST} {key}\n"))
    );
    lab.assert_no_key(&ran, &[]);

    let lab = Lab::new();
    let ctx = linux_terminal(&lab);
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    // The Secret Service's tool reads the key to the end of its standard
    // input and keeps every byte, so no newline follows it.
    assert_eq!(lab.stdin(Tool::Secret, 2), KEY.as_bytes());
    assert_eq!(lab.argv(Tool::Secret, 3)[0], "lookup");
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_key_a_store_does_not_keep_whole_is_taken_out_and_not_bound() {
    // A key of 164 characters, which a tool that reads it with getpass(3)
    // keeps 128 of.
    let long = format!("{KEY}{}", "k".repeat(164 - KEY.len()));
    for linux in [false, true] {
        let lab = Lab::new();
        let mut ctx = if linux {
            linux_terminal(&lab)
        } else {
            terminal(&lab)
        };
        typing(&mut ctx, long.as_bytes());
        lab.mode(if linux { Tool::Secret } else { Tool::Security }, "cut128");
        let ran = run(&ctx, &["add", "mail", "--host", HOST]);
        assert_eq!(ran.code, 3, "{}", ran.out());
        assert!(
            ran.err
                .contains("kept a key of 128 characters, not the 164 typed")
                && ran
                    .err
                    .contains("whatever it kept was taken out, and nothing was bound"),
            "{}",
            ran.err
        );
        assert!(
            !lab.kept(if linux { "secrets" } else { "keychain" })
                .contains("mail@"),
            "a cut key was left in its store"
        );
        let mut ctx = lab.ctx();
        ctx.mac = !linux;
        assert!(
            run(&ctx, &["list", "--json"]).json()["keys"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        lab.assert_no_key(&ran, &[]);
    }
}

#[test]
fn a_key_that_cannot_be_read_back_or_taken_out_says_so() {
    let lab = Lab::new();
    lab.mode(Tool::Security, "readlocked");
    let ran = run(&terminal(&lab), &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3);
    assert!(
        ran.err
            .contains("the Keychain was given the key and could not give it back to be checked")
            && ran.err.contains("User interaction is not allowed")
            && ran.err.contains("whatever it kept was taken out"),
        "{}",
        ran.err
    );
    assert!(!lab.kept("keychain").contains("mail@"));

    let lab = Lab::new();
    let mut ctx = terminal(&lab);
    typing(&mut ctx, "k".repeat(200).as_bytes());
    lab.mode(Tool::Security, "cut128-stuck");
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3);
    assert!(
        ran.err.contains("it could not be taken out (")
            && !ran.err.contains("the binding stays")
            && ran.err.contains(
                "take it out by hand, security delete-generic-password -s artidir-keys -a mail@api.example.com"
            ),
        "{}",
        ran.err
    );
    assert!(
        run(&lab.ctx(), &["list", "--json"]).json()["keys"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_key_longer_than_a_store_s_tool_takes_is_refused_before_it_is_asked() {
    // The Keychain: a line of at most 4,094 bytes before its newline.
    let room = 4094 - (keychain_line("").len() - 1);
    for (key, kept) in [
        ("k".repeat(room), true),
        ("k".repeat(room + 1), false),
        // Each quote counts twice.
        (format!("{}\"", "k".repeat(room - 2)), true),
        (format!("{}\"", "k".repeat(room - 1)), false),
    ] {
        let lab = Lab::new();
        let mut ctx = terminal(&lab);
        typing(&mut ctx, key.as_bytes());
        let ran = run(&ctx, &["add", "mail", "--host", HOST]);
        if kept {
            assert_eq!(ran.code, 0, "{}", ran.err);
            assert_eq!(
                String::from_utf8(lab.stdin(Tool::Security, 1)).unwrap(),
                keychain_line(&key)
            );
        } else {
            assert_eq!(ran.code, 1, "{}", ran.err);
            assert!(
                ran.err.contains(&format!(
                    "with this name and host it takes a key of up to {room} characters"
                )),
                "{}",
                ran.err
            );
            assert_eq!(lab.calls(Tool::Security), 0);
        }
    }
    // The Secret Service: at most 8,191 bytes.
    for (len, kept) in [(8191, true), (8192, false)] {
        let lab = Lab::new();
        let mut ctx = linux_terminal(&lab);
        typing(&mut ctx, "k".repeat(len).as_bytes());
        let ran = run(&ctx, &["add", "mail", "--host", HOST]);
        if kept {
            assert_eq!(ran.code, 0, "{}", ran.err);
        } else {
            assert_eq!(ran.code, 1, "{}", ran.err);
            assert!(ran.err.contains("at most 8191 characters"), "{}", ran.err);
            assert_eq!(lab.calls(Tool::Secret), 1, "only the probe");
        }
    }
}

/// The one test that starts the real `security`: it gives it, in its
/// interactive mode, the quoting `add` writes, as the file of a
/// certificate that is not there, so it reads the line and says what file
/// it could not read, and touches no keychain.
#[cfg(target_os = "macos")]
#[test]
fn the_real_security_reads_a_quoted_key_byte_for_byte() {
    use crate::secret::Secret;
    let visible: Vec<u8> = (0x21u8..0x7f).collect();
    let prefix = b"/nonexistent/artidir-keys-test/";
    // A line of exactly the longest add writes, of every visible byte.
    let quoted = |key: &[u8]| {
        "verify-cert -c \"\"".len()
            + prefix.len()
            + key.len()
            + key.iter().filter(|b| **b == b'"' || **b == b'\\').count()
    };
    let mut long = visible.clone();
    while quoted(&long) < crate::store::SECURITY_LINE_MAX {
        long.push(visible[long.len() % visible.len()]);
    }
    if quoted(&long) > crate::store::SECURITY_LINE_MAX {
        long.pop();
        long.push(b'k');
    }
    assert_eq!(quoted(&long), crate::store::SECURITY_LINE_MAX);
    for key in [visible, long] {
        let mut name = prefix.to_vec();
        name.extend(&key);
        let mut line = Secret::new(b"verify-cert -c ".to_vec());
        crate::store::security_quote(&mut line, &name);
        line.extend(b"\n");
        assert!(line.len() - 1 <= crate::store::SECURITY_LINE_MAX);
        let mut child = std::process::Command::new("/usr/bin/security")
            .arg("-i")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(line.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let said = [out.stdout, out.stderr].concat();
        let mut want = b"Error reading file ".to_vec();
        want.extend(&name);
        want.push(b'\n');
        assert!(
            said.windows(want.len()).any(|w| w == want.as_slice()),
            "{}",
            String::from_utf8_lossy(&said)
        );
        assert!(!String::from_utf8_lossy(&said).contains("unknown command"));
    }
}

#[test]
fn add_keeps_the_key_in_the_keychain_and_binds_it_with_no_part_of_it() {
    let lab = Lab::new();
    let ctx = terminal(&lab);
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        ran.out(),
        "mail is bound to api.example.com, sent as Authorization: Bearer {}.\n\
         Its key is in the Keychain. Any program running as you can read it there with no prompt, \
         by /usr/bin/security as artidir-keys does; a script that calls artidir-keys is never handed it.\n"
    );
    assert_eq!(lab.argv(Tool::Security, 1), ["-i"]);
    assert_eq!(
        String::from_utf8(lab.stdin(Tool::Security, 1)).unwrap(),
        keychain_line(KEY)
    );
    // The folder and its files are their owner's alone.
    let folder = lab.folder();
    assert_eq!(mode_of(&folder), 0o700);
    assert_eq!(mode_of(&folder.join("bindings.json")), 0o600);
    assert_eq!(mode_of(&folder.join(".lock")), 0o600);
    let bindings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(folder.join("bindings.json")).unwrap()).unwrap();
    assert_eq!(
        bindings,
        serde_json::json!({ "version": 1, "keys": [{
            "name": "mail", "host": HOST, "header": "Authorization: Bearer {}", "allow": [], "store": "keychain"
        }]})
    );
    lab.assert_no_key(&ran, &[]);

    // It is sent from then on.
    let ran = run(&lab.ctx(), &["send", "mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    lab.assert_key_in_header_only(1, &format!("Authorization: Bearer {KEY}"));

    // A name is bound once.
    let ran = run(&ctx, &["add", "mail", "--host", "other.example"]);
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("mail is bound already"), "{}", ran.err);
    assert_eq!(
        lab.calls(Tool::Security),
        3,
        "a store was asked for a name bound already"
    );
}

#[test]
fn add_takes_a_header_s_form_and_the_headers_a_caller_may_set() {
    let lab = Lab::new();
    let ctx = terminal(&lab);
    let ran = run(
        &ctx,
        &[
            "add",
            "gh",
            "--host",
            "api.github.com",
            "--header",
            "X-Api-Key: token {}",
            "--allow-header",
            "X-GitHub-Api-Version",
        ],
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let listed = run(&lab.ctx(), &["list", "--json"]).json();
    assert_eq!(
        listed,
        serde_json::json!({ "keys": [{
            "name": "gh", "host": "api.github.com", "header": "X-Api-Key: token {}",
            "allow": ["X-GitHub-Api-Version"], "store": "keychain"
        }], "unusable": [] })
    );
    let text = run(&lab.ctx(), &["list"]).out();
    assert_eq!(
        text,
        "gh  api.github.com  X-Api-Key: token {}  in the Keychain  lets a caller set X-GitHub-Api-Version\n"
    );
}

#[test]
fn add_refuses_what_is_not_a_name_a_host_or_a_form() {
    let lab = Lab::new();
    let ctx = terminal(&lab);
    for args in [
        &["add", "Mail", "--host", HOST][..],
        &["add", "-mail", "--host", HOST],
        &["add", "mail@x", "--host", HOST],
        &["add", &"m".repeat(65), "--host", HOST],
        &["add", "mail"],
        &["add", "mail", "--host", "https://api.example.com"],
        &["add", "mail", "--host", "api.example.com:443"],
        &["add", "mail", "--host", "*.example.com"],
        &["add", "mail", "--host", "API.example.com"],
        &["add", "mail", "--host", "localhost"],
        &["add", "mail", "--host", "127.0.0.1"],
        &["add", "mail", "--host", HOST, "--host", HOST],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--header",
            "Authorization: Bearer",
        ],
        &["add", "mail", "--host", HOST, "--header", "Host: {}"],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--header",
            "Content-Type: {}",
        ],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--header",
            "Cookie: a={}; b={}",
        ],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--header",
            "X-Key: {}\r\nHost: evil.example",
        ],
        &["add", "mail", "--host", HOST, "--allow-header", "Host"],
        &["add", "mail", "--host", HOST, "--allow-header", "Accept"],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--allow-header",
            "authorization",
        ],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--allow-header",
            "X-A",
            "--allow-header",
            "x-a",
        ],
        &[
            "add",
            "mail",
            "--host",
            HOST,
            "--allow-header",
            "Proxy-Anything",
        ],
        &["add", "mail", "--host", HOST, "--key", KEY],
        &["add", "mail", KEY, "--host", HOST],
    ] {
        let ran = run(&ctx, args);
        assert_eq!(ran.code, 2, "{args:?} was taken: {}", ran.out());
    }
    assert_eq!(lab.calls(Tool::Security), 0);
    assert!(!lab.folder().exists());
}

#[test]
fn add_asks_only_at_a_terminal() {
    let lab = Lab::new();
    let ran = run(&lab.ctx(), &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 1);
    assert!(
        ran.err
            .contains("never from an argument, the environment, or a pipe"),
        "{}",
        ran.err
    );
    assert_eq!(lab.calls(Tool::Security), 0);
    assert!(!lab.folder().exists());
}

#[test]
fn add_says_when_the_keychain_did_not_keep_the_key_and_binds_nothing() {
    let lab = Lab::new();
    lab.mode(Tool::Security, "refuse");
    let ran = run(&terminal(&lab), &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3);
    assert!(
        ran.err.contains(
            "the Keychain was given the key, and its tool exited 51: security: SecKeychainItemCopyContent"
        ) && ran.err.contains("if the store holds it, take it out by hand"),
        "{}",
        ran.err
    );
    assert!(
        run(&lab.ctx(), &["list", "--json"]).json()["keys"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let mut ctx = terminal(&lab);
    ctx.lab.security = Some(lab.bin.join("missing"));
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3);
    assert!(ran.err.contains("its tool is not at"), "{}", ran.err);
}

#[test]
fn add_keeps_the_key_in_the_secret_service_where_one_answers() {
    let lab = Lab::new();
    let ctx = linux_terminal(&lab);
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out().ends_with(
            "Its key is in the Secret Service. Any program running as you can read it there while \
             the keyring is unlocked; a script that calls artidir-keys is never handed it.\n"
        ),
        "{}",
        ran.out()
    );
    // The probe first, then the store, given the key on its standard input.
    assert_eq!(
        lab.argv(Tool::Secret, 1),
        [
            "lookup",
            "service",
            "artidir-keys",
            "account",
            "artidir-keys-probe"
        ]
    );
    assert_eq!(
        lab.argv(Tool::Secret, 2),
        [
            "store",
            "--label=artidir-keys: mail for api.example.com",
            "service",
            "artidir-keys",
            "account",
            "mail@api.example.com"
        ]
    );
    let ran = run(&lab.linux_ctx(), &["send", "mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);

    let ran = run(&lab.linux_ctx(), &["remove", "mail"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        lab.argv(Tool::Secret, 5),
        [
            "clear",
            "service",
            "artidir-keys",
            "account",
            "mail@api.example.com"
        ]
    );
    assert_eq!(lab.calls(Tool::Security), 0);
}

#[test]
fn with_no_keychain_add_asks_twice_without_echo_and_keeps_a_file_of_the_owner_s_alone() {
    let lab = Lab::new();
    let mut ctx = lab.linux_ctx();
    ctx.stdin_terminal = true;
    ctx.lab.secret_tool = Some(lab.bin.join("missing"));
    ctx.lab.typed = Some(vec![
        format!("{KEY}\n").into_bytes(),
        format!("{KEY}\r").into_bytes(),
    ]);
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let keys = lab.folder().join("keys");
    let out = ran.out();
    assert!(
        out.contains(&format!(
            "Its key is in {}, a file only you may read or write",
            keys.display()
        )),
        "{out}"
    );
    assert!(
        out.contains("any program running as you can read it"),
        "{out}"
    );
    assert!(
        out.contains("No keychain answered: no Secret Service tool at"),
        "{out}"
    );
    assert_eq!(mode_of(&keys), 0o600);
    let text = std::fs::read_to_string(&keys).unwrap();
    assert!(text.starts_with("# artidir-keys:"), "{text}");
    assert!(text.ends_with(&format!("mail@{HOST} {KEY}\n")), "{text}");
    lab.assert_no_key(&ran, &[&keys]);

    // A Secret Service that answers with an error is no keychain either.
    let mut ctx = lab.linux_ctx();
    ctx.stdin_terminal = true;
    lab.mode(Tool::Secret, "nobus");
    ctx.lab.typed = Some(vec![b"sk-second\n".to_vec(), b"sk-second\n".to_vec()]);
    let ran = run(&ctx, &["add", "second", "--host", "second.example"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out().contains("Cannot autolaunch D-Bus"),
        "{}",
        ran.out()
    );
    let text = std::fs::read_to_string(&keys).unwrap();
    assert!(
        text.contains(&format!("mail@{HOST} {KEY}\n"))
            && text.contains("second@second.example sk-second\n")
    );

    // Sent from the file; removed from it.
    let ran = run(&lab.linux_ctx(), &["send", "mail", "GET", "/x"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    lab.assert_key_in_header_only(1, &format!("Authorization: Bearer {KEY}"));
    let ran = run(&lab.linux_ctx(), &["remove", "mail"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    let text = std::fs::read_to_string(&keys).unwrap();
    assert!(
        !text.contains(KEY) && text.contains("second@second.example sk-second\n"),
        "{text}"
    );
    let names: Vec<String> = std::fs::read_dir(lab.folder())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".keys") || n.starts_with(".bindings"))
        .collect();
    assert!(names.is_empty(), "scratch files were left: {names:?}");
}

#[test]
fn a_key_typed_that_is_not_one_or_typed_twice_differently_is_not_kept() {
    for (typed, words) in [
        (
            vec![b"two words\n".to_vec(), b"two words\n".to_vec()],
            "visible ASCII characters with no space",
        ),
        // Both answers are read before either is judged.
        (vec![b"two words\n".to_vec()], "no key was typed"),
        // An empty line answers nothing.
        (vec![b"\n".to_vec()], "no key was typed"),
        (
            vec![b"sk-a\n".to_vec(), b"sk-b\n".to_vec()],
            "the two keys typed differ",
        ),
        (vec![b"sk-a\x03".to_vec()], "no key was typed"),
        (vec![b"sk-a".to_vec()], "no key was typed"),
    ] {
        let lab = Lab::new();
        let mut ctx = lab.linux_ctx();
        ctx.stdin_terminal = true;
        ctx.lab.secret_tool = Some(lab.bin.join("missing"));
        ctx.lab.typed = Some(typed);
        let ran = run(&ctx, &["add", "mail", "--host", HOST]);
        assert_eq!(ran.code, 1, "{words}");
        assert!(ran.err.contains(words), "{words}: {}", ran.err);
        assert!(!lab.folder().join("keys").exists());
        let listed = run(&lab.ctx(), &["list", "--json"]).json();
        assert!(listed["keys"].as_array().unwrap().is_empty());
    }
}

#[test]
fn the_terminal_s_keys_edit_the_line() {
    use crate::terminal::edit;
    let line = |bytes: &[u8]| edit(bytes.iter().copied()).map(|s| s.as_bytes().to_vec());
    assert_eq!(line(b"abc\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"abc\r"), Some(b"abc".to_vec()));
    assert_eq!(line(b"abx\x7fc\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"abx\x08c\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"wrong\x15abc\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"\x7f\x7fabc\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"abc\x03\n"), None);
    assert_eq!(line(b"abc\x04"), None);
    assert_eq!(line(b"abc"), None);
    // A return with nothing before it is passed over: the line feed of a
    // pasted line's CR LF, or a return pressed with nothing typed.
    assert_eq!(line(b"\n"), None);
    assert_eq!(line(b"\n\nabc\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"\r\nabc\r\n"), Some(b"abc".to_vec()));
    assert_eq!(line(b"ab\x7f\x7f\nabc\n"), Some(b"abc".to_vec()));
    // What is typed past the longest key is not kept, and is refused then.
    let long = vec![b'k'; crate::limits::KEY_MAX_BYTES + 50];
    let mut typed = long.clone();
    typed.push(b'\n');
    let got = line(&typed).unwrap();
    assert_eq!(got.len(), crate::limits::KEY_MAX_BYTES + 1);
    assert!(!crate::grammar::is_key(&got));
}

#[test]
fn remove_takes_the_key_out_of_its_store_and_the_binding_away() {
    let lab = Lab::new();
    let ctx = terminal(&lab);
    assert_eq!(run(&ctx, &["add", "mail", "--host", HOST]).code, 0);
    assert_eq!(
        run(&ctx, &["add", "other", "--host", "other.example"]).code,
        0
    );
    let ran = run(&lab.ctx(), &["remove", "mail"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        ran.out(),
        "mail is no longer bound, and its key is out of its store.\n"
    );
    assert_eq!(
        lab.argv(Tool::Security, 5),
        [
            "delete-generic-password",
            "-s",
            "artidir-keys",
            "-a",
            "mail@api.example.com"
        ]
    );
    let keychain = std::fs::read_to_string(lab.rec.join("keychain")).unwrap();
    assert!(!keychain.contains("mail@") && keychain.contains("other@other.example"));
    let names: Vec<String> = run(&lab.ctx(), &["list", "--json"]).json()["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["other"]);

    // A key already gone from its store is gone: the binding is removed.
    std::fs::write(lab.rec.join("keychain"), "").unwrap();
    assert_eq!(run(&lab.ctx(), &["remove", "other"]).code, 0);
    // No such name.
    let ran = run(&lab.ctx(), &["remove", "other"]);
    assert_eq!(ran.code, 1);
    assert!(ran.err.contains("no key is named other"), "{}", ran.err);
}

#[test]
fn remove_keeps_the_binding_when_the_store_refuses() {
    let lab = Lab::new();
    lab.bound("mail");
    lab.mode(Tool::Security, "locked");
    let ran = run(&lab.ctx(), &["remove", "mail"]);
    assert_eq!(ran.code, 3);
    assert!(ran.err.contains("the binding stays"), "{}", ran.err);
    assert_eq!(
        run(&lab.ctx(), &["list", "--json"]).json()["keys"][0]["name"],
        "mail"
    );
}

#[test]
fn remove_takes_away_a_binding_it_cannot_read_without_touching_a_store() {
    let lab = Lab::new();
    lab.bound("mail");
    let file = lab.folder().join("bindings.json");
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace("\"keychain\"", "\"elsewhere\"");
    std::fs::write(&file, text).unwrap();
    let ran = run(&lab.ctx(), &["remove", "mail"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(ran.out().contains("no store was touched"), "{}", ran.out());
    assert_eq!(lab.calls(Tool::Security), 0);
}

#[test]
fn list_and_log_with_no_folder_say_so_and_make_none() {
    let lab = Lab::new();
    let ran = run(&lab.ctx(), &["list"]);
    assert_eq!(ran.code, 0);
    assert_eq!(
        ran.out(),
        "No key is named. artidir-keys add <name> --host <host> names one.\n"
    );
    assert_eq!(
        run(&lab.ctx(), &["list", "--json"]).json(),
        serde_json::json!({ "keys": [], "unusable": [] })
    );
    assert_eq!(run(&lab.ctx(), &["log"]).out(), "");
    assert_eq!(uses(&lab.ctx()), Vec::<serde_json::Value>::new());
    assert!(!lab.folder().exists());
    let ran = run(&lab.ctx(), &["send", "mail", "GET", "/x", "--json"]);
    assert_eq!(ran.json()["error"]["code"], "no_key");
    assert!(!lab.folder().exists());
}

#[test]
fn the_log_reads_as_text_and_as_json() {
    let lab = Lab::new();
    lab.bound("mail");
    let ran = run(
        &lab.ctx(),
        &[
            "send",
            "mail",
            "DELETE",
            "/v1/items/7?force=1",
            "--for",
            "apps/mail/app.html",
        ],
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    let text = run(&lab.ctx(), &["log"]).out();
    assert_eq!(
        text,
        "2027-01-01T00:00:00Z  mail  DELETE api.example.com/v1/items/7  -  begun  0 B sent, 0 B back  for apps/mail/app.html\n\
         2027-01-01T00:00:00Z  mail  DELETE api.example.com/v1/items/7  200  done  0 B sent, 0 B back  for apps/mail/app.html\n"
    );
}

fn entry(n: usize, path: &str) -> Use {
    Use {
        id: format!("{n:016x}"),
        at: format!("2027-01-01T00:00:{:02}Z", n % 60),
        name: format!("k{n}"),
        method: "GET".into(),
        host: HOST.into(),
        path: path.into(),
        status: Some(200),
        sent: 0,
        received: 0,
        outcome: "done",
        why: None,
        for_ref: None,
        by: None,
        run: None,
    }
}

/// Adds uses with `path` until the log is cut; gives how many were added.
fn fill_until_cut(
    ctx: &crate::context::Context,
    folder: &crate::folder::Folder,
    path: &str,
) -> usize {
    let mut last = 0;
    for n in 0..10_000 {
        log::add(folder, &entry(n, path)).unwrap();
        let size = std::fs::metadata(ctx.folder.join("log")).unwrap().len();
        if size < last {
            return n + 1;
        }
        last = size;
    }
    panic!("the log was never cut");
}

#[test]
fn the_log_keeps_its_newest_lines_within_both_bounds() {
    let lab = Lab::new();
    let ctx = lab.ctx();
    let folder = crate::folder::Folder::make(&ctx.folder, ctx.uid).unwrap();
    // Long lines: the bytes bound cuts first.
    let long = format!("/{}", "p".repeat(crate::limits::PATH_MAX_BYTES - 1));
    let n = fill_until_cut(&ctx, &folder, &long);
    let size = std::fs::metadata(ctx.folder.join("log")).unwrap().len();
    assert!(size <= log::KEEP_BYTES as u64, "{size}");
    let kept = uses(&ctx);
    assert_eq!(kept.last().unwrap()["name"], format!("k{}", n - 1));
    assert!(kept.len() < crate::limits::LOG_KEPT);

    // Short lines: the count bounds it.
    let lab = Lab::new();
    let ctx = lab.ctx();
    let folder = crate::folder::Folder::make(&ctx.folder, ctx.uid).unwrap();
    let n = fill_until_cut(&ctx, &folder, &format!("/{}", "q".repeat(300)));
    let kept = uses(&ctx);
    assert_eq!(kept.len(), crate::limits::LOG_KEPT);
    assert_eq!(kept.last().unwrap()["name"], format!("k{}", n - 1));
    assert_eq!(mode_of(&ctx.folder.join("log")), 0o600);

    // A log grown past every bound by another writer is still read, from
    // its end, and still written.
    let big = "x".repeat(1000) + "\n";
    let mut text = big.repeat(5000);
    text.push_str(&(entry(99_999, "/last").json().to_string() + "\n"));
    std::fs::write(ctx.folder.join("log"), text).unwrap();
    std::fs::set_permissions(
        ctx.folder.join("log"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(uses(&ctx).last().unwrap()["name"], "k99999");
    log::add(&folder, &entry(100_000, "/after")).unwrap();
    assert_eq!(uses(&ctx).last().unwrap()["name"], "k100000");
}

#[test]
fn usage_errors_name_the_usage() {
    let lab = Lab::new();
    for args in [
        &[][..],
        &["nonsense"],
        &["list", "extra"],
        &["log", "extra"],
        &["send", "mail"],
        &["remove"],
        &["list", "--bogus"],
    ] {
        let ran = run(&lab.ctx(), args);
        assert_eq!(ran.code, 2, "{args:?}");
        assert!(ran.err.contains("usage:"), "{args:?}: {}", ran.err);
    }
    let ran = run(&lab.ctx(), &["version"]);
    assert_eq!(
        ran.out(),
        format!("artidir-keys {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_copy_of_the_keys_a_stopped_write_left_is_removed() {
    let lab = Lab::new();
    lab.mode(Tool::Secret, "nobus");
    let mut ctx = lab.linux_ctx();
    ctx.stdin_terminal = true;
    ctx.lab.typed = Some(vec![b"sk-first\n".to_vec(), b"sk-first\n".to_vec()]);
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    // A write the system stopped between its copy and its rename.
    let left = lab.folder().join(".keys.0123456789abcdef");
    std::fs::write(&left, format!("mail@{HOST} {KEY}\n")).unwrap();
    std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o600)).unwrap();
    let ran = run(&lab.linux_ctx(), &["remove", "mail"]);
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(!left.exists(), "a copy of the keys was left beside them");
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_keychain_that_refuses_says_why_and_not_only_how_its_tool_ended() {
    let lab = Lab::new();
    let ctx = terminal(&lab);
    lab.mode(Tool::Security, "addrefused");
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3, "{}", ran.out());
    assert!(
        ran.err.contains("User interaction is not allowed."),
        "{}",
        ran.err
    );
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_keychain_s_words_cut_by_their_bound_are_not_shown() {
    // The key where the error output's bound cuts it: the cut line is
    // left out whole, as it may end in part of the key.
    let lab = Lab::new();
    let ctx = terminal(&lab);
    lab.mode(Tool::Security, "addcut");
    let pad = crate::limits::ERRORS_MAX_BYTES - "why it failed\n".len() - 5;
    std::fs::write(
        lab.rec.join("security.stderr"),
        format!("why it failed\n{}", "y".repeat(pad)),
    )
    .unwrap();
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3, "{}", ran.out());
    assert!(!ran.err.contains(&KEY[..5]), "{}", ran.err);
    assert!(ran.err.contains("why it failed"), "{}", ran.err);
    lab.assert_no_key(&ran, &[]);
}

#[test]
fn a_key_a_failing_tool_kept_anyway_is_taken_out() {
    let lab = Lab::new();
    let ctx = terminal(&lab);
    lab.mode(Tool::Security, "keptfailed");
    let ran = run(&ctx, &["add", "mail", "--host", HOST]);
    assert_eq!(ran.code, 3, "{}", ran.out());
    assert!(
        ran.err
            .contains("whatever it kept was taken out, and nothing was bound"),
        "{}",
        ran.err
    );
    assert!(
        !lab.kept("keychain").contains("mail@"),
        "a key the tool kept was left unbound in its store"
    );
    let ran = run(&lab.ctx(), &["list", "--json"]);
    assert_eq!(ran.json()["keys"], serde_json::json!([]));
}
