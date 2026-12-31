//! The stand-in `artidir` that `artidir-run`'s tests ask,
//! `run/tests/standin/artidir`, held to the real command: for each answer
//! it models, it says what the real one says, in every member the
//! companion reads (`run/README.md`).

use super::*;
use std::process::{Command, Stdio};

const STANDIN: &str = "run/tests/standin/artidir";

/// What the companion reads of an answer: the exit code, then for `get`
/// the refusal's reason and Ref or the file's Ref, content, and encoding,
/// and for `check` the state of the folder's own manifest and the apps at
/// it and below it.
fn read(verb: &str, out: &Output) -> Value {
    let report: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| panic!("no report: {}", text(&out.stdout)));
    let code = out.status.code();
    if let Some(error) = report.get("error") {
        return json!({ "code": code, "reason": error["reason"], "ref": error["ref"] });
    }
    match verb {
        "get" => json!({
            "code": code,
            "ref": report["ref"],
            "content": report["content"],
            "encoding": report["encoding"],
        }),
        _ => json!({
            "code": code,
            "state": report["results"][0]["artifacts"]
                .as_array()
                .and_then(|a| a.iter().find(|a| a["rel"] == "."))
                .map(|a| a["manifest"]["state"].clone()),
            "apps": report["results"][0]["artifacts"].as_array().map(|a| a
                .iter()
                .filter(|a| a["kind"] == "app")
                .map(|a| a["rel"].clone())
                .collect::<Vec<_>>()),
        }),
    }
}

fn standin(s: &Scratch, args: &[&str]) -> Output {
    Command::new(repo().join(STANDIN))
        .args(args)
        .current_dir(s.0.join("ws"))
        .env("ARTIDIR_STATE_DIR", s.0.join("state"))
        .env("ARTIDIR_WORKSPACE", s.0.join("ws"))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn the_companions_stand_in_answers_as_the_artidir_command_does() {
    let s = Scratch::empty("run-standin");
    s.file(
        "ws/agents/a/arti.json",
        r#"{"arti":2,"agent":{"fills":["main:apps/desk/data/receipts.json"],"where":"this-mac","runner":"by hand: sh run/run.sh"}}"#,
    );
    s.file("ws/agents/a/run/run.sh", "#!/bin/sh\n");
    s.file("ws/agents/bad/arti.json", "{ not json");
    s.file(
        "ws/agents/none/arti.json",
        r#"{"arti":2,"agent":{"fills":[],"where":"this-mac","runner":"by hand: sh run/run.sh"}}"#,
    );
    s.file(
        "ws/agents/nofills/arti.json",
        r#"{"arti":2,"agent":{"where":"this-mac","runner":"by hand: sh run/run.sh"}}"#,
    );
    s.file(
        "ws/agents/mars/arti.json",
        r#"{"arti":2,"agent":{"fills":["main:apps/desk/data/receipts.json"],"where":"mars","runner":"by hand"}}"#,
    );
    for page in ["agents/page/app.html", "agents/holds/ui/app.html"] {
        s.file(&format!("ws/{page}"), "<!doctype html><p>page</p>");
    }
    for agent in ["page", "holds"] {
        s.file(
            &format!("ws/agents/{agent}/arti.json"),
            r#"{"arti":2,"agent":{"fills":["main:apps/desk/data/receipts.json"]}}"#,
        );
    }
    s.file("ws/apps/desk/app.html", "<!doctype html><p>desk</p>");
    s.file(
        "ws/apps/desk/arti.json",
        r#"{"arti":2,"outbox":{"folder":"outbox","receipts":"receipts.json"}}"#,
    );
    s.file("ws/apps/desk/data/outbox/one.json", "{}");
    s.file("ws/apps/new/data/receipts.json", "{}");
    s.file("elsewhere/data/outbox/x.json", "{}");
    s.file("ws2/agents/b/arti.json", r#"{"arti":2,"agent":{}}"#);
    s.file(
        "state/sources.json",
        &json!({ "version": 1, "sources": [{ "id": "other", "root": s.0.join("ws2") }] })
            .to_string(),
    );
    std::os::unix::fs::symlink(s.0.join("elsewhere"), s.0.join("ws/apps/linked")).unwrap();
    std::os::unix::fs::symlink(
        s.0.join("ws/apps/desk/arti.json"),
        s.0.join("ws/apps/desk/data/card-link.json"),
    )
    .unwrap();
    let ws = |rel: &str| s.0.join("ws").join(rel).to_string_lossy().into_owned();
    let cases: Vec<(&str, String)> = vec![
        // A card by its path, and an app's manifest by its Ref.
        ("get", ws("agents/a/arti.json")),
        ("get", "main:apps/desk/arti.json".to_owned()),
        ("get", "main:apps/none/arti.json".to_owned()),
        // What says whether a folder above an agent's is an app, its page and
        // its manifest, up to the source's top.
        ("get", "main:apps/desk/app.html".to_owned()),
        ("get", "main:agents/app.html".to_owned()),
        ("get", "main:arti.json".to_owned()),
        // A folder.
        ("get", ws("apps/desk")),
        // A name in an outbox that is there, and an outbox that is not.
        ("get", ws("apps/desk/data/outbox/artidir-run-probe")),
        ("get", ws("apps/new/data/outbox")),
        // A hidden name, a place outside every source, and one reached
        // through a link that leaves the source.
        ("get", ws("apps/desk/data/outbox/.artidir-run-probe")),
        (
            "get",
            s.0.join("elsewhere/data/outbox/y")
                .to_string_lossy()
                .into_owned(),
        ),
        ("get", ws("apps/linked/data/outbox/artidir-run-probe")),
        ("get", "main:apps/linked/arti.json".to_owned()),
        // A link to a file, by its path.
        ("get", ws("apps/desk/data/card-link.json")),
        // Another source.
        (
            "get",
            s.0.join("ws2/agents/b/arti.json")
                .to_string_lossy()
                .into_owned(),
        ),
        // A card's folder that is valid, and ones that are not: not JSON,
        // with no fills, and with an empty list of them.
        ("check", ws("agents/a")),
        ("check", ws("agents/bad")),
        ("check", ws("agents/none")),
        ("check", ws("agents/nofills")),
        ("check", ws("agents/mars")),
        // An agent's folder that is an app, and one that holds one.
        ("check", ws("agents/page")),
        ("check", ws("agents/holds")),
    ];
    for (verb, target) in cases {
        let args = [verb, "--json", "--", target.as_str()];
        let real = read(verb, &s.artidir(&args, ""));
        let stand = read(verb, &standin(&s, &args));
        assert_eq!(stand, real, "artidir {verb} {target}");
    }
}
