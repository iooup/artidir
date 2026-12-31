//! Coverage rules of `spec/capabilities.md` §2: root, files, include, and
//! exclude; folded denies and exact allows; grants only add. The check of
//! the Ref a symlink resolves to is the store's (`core/src/store/tests.rs`,
//! case A-017).

use super::{
    Bound, Capability, Denied, Grant, Makes, Op, OpSet, Principal, PrincipalKind, check,
    check_create,
};
use crate::refs::{Ref, Rel, SourceId};
use crate::scope::{Pattern, protected};

fn r(text: &str) -> Ref {
    Ref::parse(text).unwrap()
}

fn rel(text: &str) -> Rel {
    Rel::parse(text).unwrap()
}

fn main() -> SourceId {
    SourceId::main()
}

fn patterns(texts: &[&str]) -> Vec<Pattern> {
    texts.iter().map(|t| Pattern::parse(t).unwrap()).collect()
}

fn cap(grants: Vec<Grant>) -> Capability {
    Capability {
        principal: Principal::mcp("client"),
        grants,
        hosts: Vec::new(),
        agent: None,
    }
}

fn allowed(cap: &Capability, op: Op, text: &str) -> bool {
    check(cap, op, &r(text)).is_ok()
}

#[test]
fn ops_and_principal_kinds_have_their_api_names() {
    let names = [
        (Op::List, "list"),
        (Op::Read, "read"),
        (Op::Write, "write"),
        (Op::Create, "create"),
        (Op::Delete, "delete"),
        (Op::Watch, "watch"),
        (Op::Open, "open"),
        (Op::Mount, "mount"),
        (Op::Prefs, "prefs"),
        (Op::Propose, "propose"),
        (Op::Query, "query"),
    ];
    for (op, name) in names {
        assert_eq!(op.as_str(), name);
        assert_eq!(Op::parse(name), Some(op));
    }
    assert_eq!(Op::ALL.len(), names.len());
    assert_eq!(Op::parse("per-tool"), None);
    for (kind, name) in [
        (PrincipalKind::Shell, "shell"),
        (PrincipalKind::Guest, "guest"),
        (PrincipalKind::Cli, "cli"),
        (PrincipalKind::Mcp, "mcp"),
    ] {
        assert_eq!(kind.as_str(), name);
        assert_eq!(PrincipalKind::parse(name), Some(kind));
    }
    assert_eq!(Principal::shell().id, "shell");
    assert_eq!(Principal::cli().kind, PrincipalKind::Cli);
    assert_eq!(Principal::guest("g1").kind, PrincipalKind::Guest);
}

#[test]
fn an_op_set_holds_exactly_its_ops() {
    let set = OpSet::of(&[Op::Read, Op::List]);
    assert!(set.contains(Op::Read) && set.contains(Op::List));
    assert!(!set.contains(Op::Write));
    assert!(Op::ALL.iter().all(|op| OpSet::ALL.contains(*op)));
}

#[test]
fn nothing_is_allowed_without_a_grant() {
    let empty = cap(Vec::new());
    for op in Op::ALL {
        assert_eq!(check(&empty, op, &r("main:.")), Err(Denied));
        assert!(!empty.allows(op));
    }
}

#[test]
fn a_grant_covers_its_source_its_root_and_below() {
    let c = cap(vec![Grant::new(
        main(),
        rel("apps/x"),
        OpSet::of(&[Op::Read]),
    )]);
    for (text, expected) in [
        ("main:apps/x", true),
        ("main:apps/x/app.html", true),
        ("main:apps/x/data/a/b.json", true),
        ("main:apps/xy", false),
        ("main:apps", false),
        ("main:.", false),
        ("docs:apps/x/app.html", false),
        // Allows match exact bytes.
        ("main:Apps/x/app.html", false),
        ("main:apps/X/app.html", false),
    ] {
        assert_eq!(allowed(&c, Op::Read, text), expected, "{text}");
    }
    assert!(
        !allowed(&c, Op::Write, "main:apps/x/app.html"),
        "only its ops"
    );
    let whole = cap(vec![Grant::new(main(), Rel::root(), OpSet::ALL)]);
    assert!(allowed(&whole, Op::Delete, "main:."));
    assert!(allowed(&whole, Op::Delete, "main:any/where.md"));
    assert!(!allowed(&whole, Op::Read, "docs:any/where.md"));
}

#[test]
fn files_limit_a_grant_to_exact_rels() {
    let c = cap(vec![
        Grant::new(main(), rel("notes"), OpSet::of(&[Op::Read])).files(vec![
            rel("notes/a.md"),
            rel("notes/b/c.md"),
            rel("elsewhere.md"),
        ]),
    ]);
    assert!(allowed(&c, Op::Read, "main:notes/a.md"));
    assert!(allowed(&c, Op::Read, "main:notes/b/c.md"));
    assert!(!allowed(&c, Op::Read, "main:notes/b"));
    assert!(!allowed(&c, Op::Read, "main:notes/A.md"), "exact bytes");
    assert!(!allowed(&c, Op::Read, "main:notes"));
    assert!(
        !allowed(&c, Op::Read, "main:elsewhere.md"),
        "outside the root"
    );
}

#[test]
fn include_patterns_match_exactly_below_the_root() {
    let c = cap(vec![
        Grant::new(main(), rel("apps/x/data"), OpSet::of(&[Op::Create]))
            .include(patterns(&["*.json", "cards/**"])),
    ]);
    for (text, expected) in [
        ("main:apps/x/data/a.json", true),
        ("main:apps/x/data/cards/1/2.md", true),
        ("main:apps/x/data/cards", true),
        ("main:apps/x/data/sub/a.json", false),
        ("main:apps/x/data/a.md", false),
        ("main:apps/x/data/A.JSON", false),
        ("main:apps/x/data/Cards/1.md", false),
        // The root itself is below nothing an include names.
        ("main:apps/x/data", false),
    ] {
        assert_eq!(allowed(&c, Op::Create, text), expected, "{text}");
    }
}

#[test]
fn exclude_patterns_deny_every_spelling() {
    let c = cap(vec![
        Grant::new(main(), Rel::root(), OpSet::of(&[Op::Read, Op::Write]))
            .exclude(patterns(&["private/**", "apps/*/data/**"])),
    ]);
    for (text, expected) in [
        ("main:notes/a.md", true),
        ("main:privatex/a.md", true),
        ("main:private", false),
        ("main:private/a.md", false),
        ("main:Private/a.md", false),
        ("main:PRIVATE/a.md", false),
        ("main:apps/x/data/a.json", false),
        ("main:apps/x/Data/a.json", false),
        ("main:apps/x/DATA", false),
        ("main:apps/x/app.html", true),
    ] {
        assert_eq!(allowed(&c, Op::Write, text), expected, "{text}");
    }
    let accents = cap(vec![
        Grant::new(main(), Rel::root(), OpSet::of(&[Op::Read]))
            .exclude(patterns(&["caf\u{e9}/**", "\u{623}سرار/**"])),
    ]);
    assert!(!allowed(&accents, Op::Read, "main:cafe\u{301}/x.md"));
    assert!(!allowed(&accents, Op::Read, "main:CAF\u{c9}/x.md"));
    assert!(!allowed(&accents, Op::Read, "main:\u{627}\u{654}سرار/x.md"));
}

#[test]
fn a_create_only_folder_takes_new_files_directly_inside_and_no_protected_name() {
    // `spec/capabilities.md` §3: create-only folders shown to agents.
    let c = cap(vec![
        Grant::new(main(), rel("inbox"), OpSet::of(&[Op::Create]))
            .include(patterns(&["*"]))
            .exclude(protected(None)),
    ]);
    for (text, expected) in [
        ("main:inbox/note.md", true),
        ("main:inbox/sub/note.md", false),
        ("main:inbox/arti.json", false),
        ("main:inbox/ARTI.json", false),
        ("main:inbox/App.HTML", false),
        ("main:inbox", false),
    ] {
        assert_eq!(allowed(&c, Op::Create, text), expected, "{text}");
    }
}

#[test]
fn grants_only_add() {
    let c = cap(vec![
        Grant::new(main(), rel("notes"), OpSet::of(&[Op::Read])).exclude(patterns(&["secret.md"])),
        Grant::new(main(), rel("notes/secret.md"), OpSet::of(&[Op::Read])),
    ]);
    assert!(
        allowed(&c, Op::Read, "main:notes/secret.md"),
        "another grant covers it"
    );
    let narrow = cap(vec![
        Grant::new(main(), rel("notes"), OpSet::of(&[Op::Read])).exclude(patterns(&["secret.md"])),
    ]);
    assert!(!allowed(&narrow, Op::Read, "main:notes/secret.md"));
}

#[test]
fn the_shell_may_do_everything_in_every_available_source() {
    let docs = SourceId::parse("docs").unwrap();
    let shell = Capability::shell([main(), docs]);
    assert_eq!(shell.principal, Principal::shell());
    assert!(
        shell.hosts.is_empty(),
        "the shell reaches no network for guests"
    );
    for op in Op::ALL {
        assert!(shell.allows(op), "{op:?}");
        assert!(allowed(&shell, op, "main:a/b.md"));
        assert!(allowed(&shell, op, "docs:."));
    }
    assert!(
        !allowed(&shell, Op::Read, "other:a.md"),
        "not an available source"
    );
}

#[test]
fn a_create_grant_makes_files_folders_or_both() {
    let create = OpSet::of(&[Op::Create]);
    let inbox = Grant::new(main(), rel("inbox"), create)
        .include(patterns(&["*"]))
        .exclude(protected(None))
        .makes(Makes::Files);
    let apps = Grant::new(main(), rel("apps"), create)
        .include(patterns(&["*"]))
        .makes(Makes::Folders);
    let data = Grant::new(main(), rel("apps/a/data"), create);
    let c = cap(vec![inbox, apps, data]);
    let made = |text: &str, what: Makes| check_create(&c, &r(text), what).is_ok();
    assert!(made("main:inbox/note.md", Makes::Files));
    assert!(
        !made("main:inbox/sub", Makes::Folders),
        "a create-only folder takes no folder"
    );
    assert!(
        !made("main:inbox/App.HTML", Makes::Files),
        "nor a protected name"
    );
    assert!(made("main:apps/habits", Makes::Folders));
    assert!(
        !made("main:apps/loose.html", Makes::Files),
        "create apps makes no loose file"
    );
    assert!(made("main:apps/a/data/x/y.json", Makes::Files));
    assert!(made("main:apps/a/data/x", Makes::Folders));
    assert!(
        allowed(&c, Op::Create, "main:apps/loose.html"),
        "check alone cannot tell"
    );
    assert_eq!(
        check_create(&c, &r("main:notes/x.md"), Makes::Files),
        Err(Denied)
    );
}

#[test]
fn dropping_a_source_ends_its_grants_and_the_folders_bound_in_it() {
    let disk = SourceId::parse("disk").unwrap();
    let read = OpSet::of(&[Op::Read]);
    let mut held = Capability {
        principal: Principal::guest("g"),
        grants: vec![
            Grant::new(main(), rel("apps/w"), read),
            Grant::new(disk.clone(), rel("labs"), read).bound(Bound::Folder("labs".to_owned())),
            Grant::new(main(), rel("notes"), read).bound(Bound::Folder("notes".to_owned())),
        ],
        hosts: Vec::new(),
        agent: None,
    };
    assert_eq!(held.folder("labs"), Some(r("disk:labs")));
    assert_eq!(held.folder("apps"), None, "a grant that answers no request");
    held.drop_source(&disk);
    assert!(!allowed(&held, Op::Read, "disk:labs/a.md"));
    assert!(allowed(&held, Op::Read, "main:notes/a.md"));
    assert!(allowed(&held, Op::Read, "main:apps/w/app.html"));
    assert_eq!(held.folder("labs"), None);
    assert_eq!(held.folder("notes"), Some(r("main:notes")));
    held.unbind(&Bound::Folder("notes".to_owned()), OpSet::ALL);
    assert!(!allowed(&held, Op::Read, "main:notes/a.md"));
    assert!(allowed(&held, Op::Read, "main:apps/w/app.html"));
    held.drop_source(&main());
    assert!(held.grants.is_empty());
}
