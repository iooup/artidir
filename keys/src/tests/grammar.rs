//! What the program takes from a person or a caller, how it quotes it for
//! `curl`, and how it reads `curl`'s answer.

use crate::curl::{self, Origin, Request};
use crate::grammar::{self, HeaderForm};
use crate::secret::Secret;
use std::path::Path;

#[test]
fn a_header_s_form_holds_the_key_once_in_a_header_that_steers_nothing() {
    let form = HeaderForm::parse("Authorization: Bearer {}").unwrap();
    assert_eq!(
        (
            form.name.as_str(),
            form.prefix.as_str(),
            form.suffix.as_str()
        ),
        ("Authorization", "Bearer ", "")
    );
    assert_eq!(form.text(), "Authorization: Bearer {}");
    let form = HeaderForm::parse("X-Key:{}; v=1").unwrap();
    assert_eq!((form.prefix.as_str(), form.suffix.as_str()), ("", "; v=1"));
    for bad in [
        "Authorization Bearer {}",
        "Authorization: Bearer",
        "Authorization: {} {}",
        "Authorization: {{}}",
        "Authorization: Bearer {} ",
        "Host: {}",
        "host: {}",
        "Content-Length: {}",
        "Transfer-Encoding: {}",
        "Proxy-Authorization: {}",
        "X-Forwarded-For: {}",
        "Content-Type: {}",
        "Accept: {}",
        "Forwarded: {}",
        "X Key: {}",
        ": {}",
        "X-Key: {}\r\nHost: a.example",
        "X-Key: caf\u{e9} {}",
    ] {
        assert!(HeaderForm::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_key_is_visible_ascii_with_no_space() {
    assert!(grammar::is_key(b"sk-abc_123.~+/="));
    assert!(grammar::is_key(&vec![b'k'; crate::limits::KEY_MAX_BYTES]));
    for bad in [
        &b""[..],
        b"two words",
        b"tab\there",
        b"line\n",
        b"nul\0",
        "caf\u{e9}".as_bytes(),
    ] {
        assert!(!grammar::is_key(bad), "{bad:?}");
    }
    assert!(!grammar::is_key(&vec![
        b'k';
        crate::limits::KEY_MAX_BYTES + 1
    ]));
}

#[test]
fn who_is_short_text_with_no_control_character() {
    assert!(grammar::is_who("apps/mail/app.html"));
    assert!(grammar::is_who("رسائل"));
    for bad in ["", "a\nb", "a\u{1b}[2J", "a\u{85}b", &"x".repeat(257)] {
        assert!(!grammar::is_who(bad), "{bad:?}");
    }
}

#[test]
fn a_path_is_given_back_without_its_query() {
    assert_eq!(grammar::path("/v1/items?x=1&y=2").unwrap(), "/v1/items");
    assert_eq!(grammar::path("/").unwrap(), "/");
    assert_eq!(grammar::path("/a?").unwrap(), "/a");
    assert!(
        grammar::path(&format!(
            "/{}",
            "a".repeat(crate::limits::PATH_MAX_BYTES - 1)
        ))
        .is_ok()
    );
    assert!(grammar::path(&format!("/{}", "a".repeat(crate::limits::PATH_MAX_BYTES))).is_err());
}

/// The configuration, as text.
fn config_for(has_body: bool, method: &str, headers: &[(String, String)]) -> String {
    let key = Secret::new(b"sk-test".to_vec());
    let form = HeaderForm::parse("Authorization: Bearer {}").unwrap();
    let request = Request {
        method,
        path: "/x?a=1",
        form: &form,
        key: &key,
        headers,
        has_body,
    };
    let config = curl::config(
        &request,
        &Origin::https("api.example.com"),
        "<<artidir-keys:00>>",
    );
    String::from_utf8(config.as_bytes().to_vec()).unwrap()
}

#[test]
fn the_configuration_quotes_what_curl_would_otherwise_read_as_its_own() {
    let config = config_for(
        true,
        "POST",
        &[("X-Allowed".into(), "a\"b\\c #h = i".into())],
    );
    assert!(
        config.contains("header = \"X-Allowed: a\\\"b\\\\c #h = i\"\n"),
        "{config}"
    );
    // Each value on a line of its own, and nothing the caller gave as an
    // option of curl's.
    for line in config.lines() {
        let option = line.split(' ').next().unwrap();
        assert!(
            [
                "proxy",
                "url",
                "request",
                "proto",
                "proto-redir",
                "max-redirs",
                "max-time",
                "max-filesize",
                "globoff",
                "path-as-is",
                "silent",
                "show-error",
                "user-agent",
                "header",
                "data-binary",
                "write-out",
            ]
            .contains(&option),
            "{line}"
        );
    }
    // Where the request goes first, and no proxy; the key's line after
    // every line that names where the request goes; the body last.
    assert!(
        config.starts_with("url = \"https://api.example.com/x?a=1\"\nproxy = \"\"\n"),
        "{config}"
    );
    assert_eq!(config.matches("proxy = ").count(), 1, "{config}");
    let key = config
        .find("header = \"Authorization: Bearer sk-test\"\n")
        .unwrap();
    for pins in [
        "url = ",
        "proxy = ",
        "proto = ",
        "proto-redir = ",
        "max-redirs = ",
    ] {
        assert!(
            config.find(pins).unwrap() < key,
            "{pins} after the key: {config}"
        );
    }
    assert!(
        config.contains("write-out = \"<<artidir-keys:00>>%{http_code} %{content_type}\"\n"),
        "{config}"
    );
    assert!(config.ends_with("data-binary = \"@-\"\n"), "{config}");
    let get = config_for(false, "GET", &[("Accept".into(), "a/b".into())]);
    assert!(
        !get.contains("data-binary") && !get.contains("header = \"Content-Type:\""),
        "{get}"
    );
    assert!(get.contains("header = \"Accept: a/b\"\n"));
}

#[test]
fn the_answer_is_read_after_the_last_boundary() {
    let b = "<<artidir-keys:ab>>";
    let out = format!("body with {b}200 text/fake inside{b}404 application/json; charset=utf-8");
    let answer = curl::answer(out.as_bytes(), b).unwrap();
    assert_eq!(answer.status, 404);
    assert_eq!(
        &out[answer.content_type.clone()],
        "application/json; charset=utf-8"
    );
    assert_eq!(
        &out[..answer.body_len],
        format!("body with {b}200 text/fake inside")
    );
    assert_eq!(curl::answer(format!("x{b}000 ").as_bytes(), b), None);
    assert_eq!(curl::answer(b"no boundary", b), None);
    let odd = format!("{b}200 text/\u{1b}[2J");
    assert!(
        curl::answer(odd.as_bytes(), b)
            .unwrap()
            .content_type
            .is_empty()
    );
    assert!(
        curl::answer(format!("{b}204").as_bytes(), b)
            .unwrap()
            .content_type
            .is_empty()
    );
    let padded = format!("{b}200  text/plain ");
    let answer = curl::answer(padded.as_bytes(), b).unwrap();
    assert_eq!(&padded[answer.content_type], "text/plain");
}

#[test]
fn a_secret_is_found_and_taken_out_of_text() {
    let key = Secret::new(b"sk-123".to_vec());
    assert!(key.is_in(b"xx sk-123 yy"));
    assert!(!key.is_in(b"sk-12"));
    assert_eq!(key.scrub("a sk-123 b sk-123"), "a … b …");
    assert!(!Secret::new(Vec::new()).is_in(b"anything"));
    let mut line = Secret::new(b"sk\n".to_vec());
    line.strip_last(b'\n');
    assert_eq!(line.as_bytes(), b"sk");
    line.strip_last(b'\n');
    assert_eq!(line.as_bytes(), b"sk");
}

#[test]
fn text_from_elsewhere_cannot_drive_the_terminal() {
    // The set and the escape are base/text's, the core's own.
    assert_eq!(
        crate::text::shown("a\u{1b}[2Jb\nc\u{202e}d\u{200b}", 100),
        "a\\u{1b}[2Jb\\nc\\u{202e}d\\u{200b}"
    );
    // At most the bound, the mark of the cut among it; cut before it is
    // escaped, so no escape is cut in half.
    assert_eq!(crate::text::shown("abcdef", 3), "ab…");
    assert_eq!(crate::text::shown("ab\u{1b}cdef", 4), "ab\\u{1b}…");
    assert_eq!(crate::text::last_line(b"one\n  two  \n\n"), "two");
}

#[test]
fn the_folder_sits_beside_artidir_s_machine_state() {
    let home = Path::new("/h");
    assert_eq!(
        crate::context::folder(home, None, true),
        Path::new("/h/Library/Application Support/artidir-keys")
    );
    assert_eq!(
        crate::context::folder(home, None, false),
        Path::new("/h/.config/artidir-keys")
    );
    assert_eq!(
        crate::context::folder(home, Some("/x/config".into()), false),
        Path::new("/x/config/artidir-keys")
    );
    assert_eq!(
        crate::context::folder(home, Some("relative".into()), false),
        Path::new("/h/.config/artidir-keys")
    );
    assert!(crate::context::Context::system(Default::default(), 501).is_none());
    let relative = crate::context::SystemEnv {
        home: Some("home".into()),
        ..Default::default()
    };
    assert!(crate::context::Context::system(relative, 501).is_none());
}

#[test]
fn each_limit_is_the_row_of_its_name() {
    use crate::limits::{
        KEYS_REQUEST_MAX_BYTES, KEYS_RESPONSE_MAX_BYTES, KEYS_SEND_MAX_SECONDS, LIMITS,
    };
    let row = |name: &str| {
        LIMITS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| *v)
            .unwrap()
    };
    assert_eq!(KEYS_REQUEST_MAX_BYTES, row("KeysRequestMaxBytes"));
    assert_eq!(KEYS_RESPONSE_MAX_BYTES, row("KeysResponseMaxBytes"));
    assert_eq!(KEYS_SEND_MAX_SECONDS, row("KeysSendMaxSeconds"));
}

#[test]
fn a_secret_keeps_its_bytes_as_it_grows_past_its_room() {
    let mut s = Secret::with_capacity(4);
    let mut want = Vec::new();
    for n in 0..2000u32 {
        let bytes = n.to_le_bytes();
        s.extend(&bytes);
        want.extend_from_slice(&bytes);
    }
    assert_eq!(s.as_bytes(), want.as_slice());
}

#[test]
fn a_secret_s_text_is_what_lossy_text_is_and_never_moves() {
    for bytes in [
        b"curl: (6) no such host".to_vec(),
        b"a\xffb\xc3(c\xe2\x82".to_vec(),
        vec![0xff; 4096],
        Vec::new(),
    ] {
        let text = Secret::text_of(&bytes);
        assert_eq!(text.as_text(), String::from_utf8_lossy(&bytes));
        let room = Secret::with_capacity(bytes.len() * 3).room();
        assert_eq!(text.room(), room, "it moved to more room");
    }
}

#[test]
fn a_filled_pipe_holds_all_its_bytes_then_its_end_or_is_not_made() {
    use crate::process::Filled;
    use std::io::Read;
    let filled = Filled::new(b"abc").unwrap().unwrap();
    let mut read = Vec::new();
    // Ends only at the pipe's end: its writing end is closed already.
    std::fs::File::from(std::os::fd::OwnedFd::from(filled))
        .read_to_end(&mut read)
        .unwrap();
    assert_eq!(read, b"abc");
    assert!(Filled::new(&vec![0u8; 1 << 20]).unwrap().is_none());
}
