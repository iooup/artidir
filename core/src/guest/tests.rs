//! `core/guest`: the CSP, where injections go, and app contracts.

use super::{
    Across, Consent, Host, app_capability, client_script, contract, csp, csp_meta, database_script,
    download_script, holds, in_data_around, in_source_within, page_capability, place,
};
use crate::catalog;
use crate::fsroot::Root;
use crate::policy::{Bound, Makes, Op, OpSet, Principal, check, check_create};
use crate::prefs::{Binding, Consent as Record, Consents, Given, GivenAt, Identity};
use crate::refs::SourceId;
use crate::testing::{Scratch, ctx, main_ref, rel};
use std::path::Path;
use std::sync::Arc;

#[test]
fn the_csp_denies_all_network_but_consented_hosts() {
    let none = csp(&[]);
    assert!(none.contains("connect-src 'none';"));
    assert!(none.starts_with(
        "default-src 'none'; script-src 'unsafe-inline' 'wasm-unsafe-eval'; worker-src blob:;"
    ));
    assert!(none.contains("img-src data: blob:;"));
    assert!(none.ends_with("base-uri 'none'; form-action 'none'"));
    let one = csp(&["api.example.com".to_owned()]);
    assert!(one.contains("connect-src https://api.example.com wss://api.example.com;"));
    assert!(one.contains("img-src data: blob: https://api.example.com;"));
    assert_eq!(
        one.replace("https://api.example.com wss://api.example.com", "'none'")
            .replace("blob: https://api.example.com;", "blob:;"),
        none,
        "nothing else changes"
    );
    let two = csp(&["a.example".to_owned(), "b.example".to_owned()]);
    assert!(two.contains("img-src data: blob: https://a.example https://b.example;"));
    assert!(
        csp_meta(&[])
            .starts_with("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src")
    );
}

#[test]
fn injections_go_before_any_byte_that_can_execute() {
    let x = "<X>";
    assert_eq!(place("<!doctype html>\n<p>", x), "<!doctype html><X>\n<p>");
    assert_eq!(place("<!DOCTYPE html>", x), "<!DOCTYPE html><X>");
    assert_eq!(
        place("\u{feff}  \n<!doctype html><p>", x),
        "\u{feff}  \n<!doctype html><X><p>"
    );
    assert_eq!(
        place("<script>evil()</script><!doctype html>", x),
        "<X><script>evil()</script><!doctype html>"
    );
    assert_eq!(place("<p>no doctype", x), "<X><p>no doctype");
    assert_eq!(place("", x), "<X>");
    assert_eq!(
        place("<!doctype html", x),
        "<X><!doctype html",
        "an unfinished doctype"
    );
    assert_eq!(
        place("<!DOCTYPE html PUBLIC \"-//W3C//DTD>\"><script>", x),
        "<!DOCTYPE html PUBLIC \"-//W3C//DTD><X>\"><script>",
        "a doctype ends at its first >"
    );
    assert_eq!(
        place("<!-- c --><!doctype html>", x),
        "<X><!-- c --><!doctype html>"
    );
}

#[test]
fn the_client_script_carries_the_host_and_cannot_be_closed_early() {
    let desktop = client_script(Host::Desktop);
    assert!(desktop.starts_with("<script>(function("));
    assert!(desktop.ends_with(");</script>"));
    assert!(desktop.contains("\"host\":\"desktop\""));
    assert!(desktop.contains("\"ReporterConnectMs\":1500"));
    assert!(client_script(Host::Mcp).contains("\"host\":\"mcp\""));
    assert_eq!(desktop.matches("</script>").count(), 1);
}

#[test]
fn an_entry_that_names_download_gets_the_layer_and_another_none() {
    let layer = download_script("<a download=\"r.csv\">").expect("the layer");
    assert!(layer.starts_with("<script>(function(") && layer.ends_with("();</script>"));
    assert_eq!(layer.matches("</script>").count(), 1);
    assert_eq!(download_script("<!doctype html><p>nothing to save"), None);
}

#[test]
fn an_entry_that_names_database_gets_the_layer_and_another_none() {
    let layer = database_script("artidir.database('readings')").expect("the layer");
    assert!(layer.starts_with("<script>(function(") && layer.ends_with("();</script>"));
    assert_eq!(layer.matches("</script>").count(), 1);
    assert_eq!(database_script("<!doctype html><p>nothing to ask"), None);
}

fn app(s: &Scratch, manifest: Option<&str>) -> Arc<crate::fsroot::Root> {
    s.file("root/apps/w/app.html", "<!doctype html><p>");
    if let Some(manifest) = manifest {
        s.file("root/apps/w/arti.json", manifest);
    }
    s.file("root/apps/w/data/a.json", "{}");
    s.file("root/apps/w/data/sub/b.md", "x");
    Arc::new(s.root())
}

#[test]
fn a_contract_reads_the_folder_and_writes_data_while_the_manifest_is_trusted() {
    let s = Scratch::new();
    let root = app(&s, None);
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let c = contract(&ctx(), &root, &folder, None, None).unwrap();
    assert_eq!(c.entry, main_ref("apps/w/app.html"));
    assert_eq!(c.data, main_ref("apps/w/data"));
    assert!(c.writable);
    let held = holds(&ctx(), &root, &folder).unwrap();
    assert_eq!((held.files, held.truncated), (2, false));
    assert_eq!(c.consent, Consent::NotNeeded);
    let cap = app_capability(Principal::guest("g-1"), &c);
    let may = |op, r: &str| check(&cap, op, &main_ref(r)).is_ok();
    assert!(
        may(Op::Read, "apps/w/app.html")
            && may(Op::List, "apps/w")
            && may(Op::Watch, "apps/w/data/a.json")
    );
    assert!(may(Op::Write, "apps/w/data/a.json") && may(Op::Delete, "apps/w/data/sub/b.md"));
    assert!(check_create(&cap, &main_ref("apps/w/data/new/c.json"), Makes::Files).is_ok());
    assert!(!may(Op::Write, "apps/w/app.html") && !may(Op::Create, "apps/w/arti.json"));
    assert!(!may(Op::Read, "apps/other/app.html") && !may(Op::Write, "apps/w/Data/a.json"));
    assert!(
        may(Op::Open, "notes/x.md"),
        "opening grants nothing, so it is asked for anywhere"
    );
    assert!(cap.hosts.is_empty());

    let s = Scratch::new();
    let root = app(&s, Some("{ not json"));
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let c = contract(&ctx(), &root, &folder, None, None).unwrap();
    assert!(!c.writable, "an ignored manifest leaves the app read-only");
    let cap = app_capability(Principal::guest("g-2"), &c);
    assert!(check(&cap, Op::Read, &main_ref("apps/w/data/a.json")).is_ok());
    assert!(check(&cap, Op::Write, &main_ref("apps/w/data/a.json")).is_err());
}

#[test]
fn an_entry_inside_data_is_never_writable() {
    let s = Scratch::new();
    s.file(
        "root/apps/w/arti.json",
        r#"{ "arti": 2, "entry": "data/App.html" }"#,
    );
    s.file("root/apps/w/data/App.html", "<p>");
    let root = Arc::new(s.root());
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let c = contract(&ctx(), &root, &folder, None, None).unwrap();
    let cap = app_capability(Principal::guest("g"), &c);
    for spelling in [
        "apps/w/data/App.html",
        "apps/w/data/app.html",
        "apps/w/data/APP.HTML",
    ] {
        assert!(
            check(&cap, Op::Write, &main_ref(spelling)).is_err(),
            "{spelling}"
        );
    }
    assert!(check(&cap, Op::Write, &main_ref("apps/w/data/other.html")).is_ok());
}

#[test]
fn network_needs_consent_to_the_exact_list() {
    let s = Scratch::new();
    let root = app(
        &s,
        Some(r#"{ "arti": 2, "network": ["api.example.com", "b.example.org"] }"#),
    );
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let hosts = vec!["api.example.com".to_owned(), "b.example.org".to_owned()];
    let with = |list: Vec<String>| Consents {
        version: 1,
        consents: vec![Record {
            app: "main:apps/w".to_owned(),
            folder: Identity::of(&folder.dir),
            hosts: list,
            folders: Vec::new(),
            databases: Vec::new(),
            catalog: Vec::new(),
            keys: Vec::new(),
        }],
    };
    let required = contract(&ctx(), &root, &folder, None, None).unwrap();
    assert_eq!(required.consent, Consent::Required);
    assert!(required.consented_hosts().is_empty());
    let other = contract(
        &ctx(),
        &root,
        &folder,
        Some(&with(vec!["api.example.com".to_owned()])),
        None,
    )
    .unwrap();
    assert_eq!(
        other.consent,
        Consent::Required,
        "a different list needs consent again"
    );
    let granted = contract(&ctx(), &root, &folder, Some(&with(hosts.clone())), None).unwrap();
    assert_eq!(granted.consent, Consent::Granted);
    assert_eq!(app_capability(Principal::guest("g"), &granted).hosts, hosts);
}

#[test]
fn a_page_reads_itself_and_nothing_else() {
    let page = main_ref("reports/june.html");
    let cap = page_capability(Principal::guest("g"), &page);
    assert!(check(&cap, Op::Read, &page).is_ok());
    assert!(check(&cap, Op::Read, &main_ref("reports/june.html.bak")).is_err());
    assert!(check(&cap, Op::List, &main_ref("reports")).is_err());
    assert!(check(&cap, Op::Write, &page).is_err());
}

#[test]
fn a_bound_folder_is_read_listed_and_watched_and_never_written() {
    let s = Scratch::new();
    let root = app(
        &s,
        Some(
            r#"{ "arti": 2, "folders": { "labs": { "suggest": "main:labs" }, "notes": {}, "junk": {} } }"#,
        ),
    );
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let bindings = |folders: &[(&str, &str)]| Consents {
        version: 1,
        consents: vec![Record {
            app: "main:apps/w".to_owned(),
            folder: Identity::of(&folder.dir),
            hosts: Vec::new(),
            folders: folders
                .iter()
                .map(|(name, folder)| Binding {
                    name: (*name).to_owned(),
                    folder: (*folder).to_owned(),
                    write: None,
                })
                .collect(),
            databases: Vec::new(),
            catalog: Vec::new(),
            keys: Vec::new(),
        }],
    };

    // A request, and its suggestion, grant nothing.
    let asked = contract(&ctx(), &root, &folder, None, None).unwrap();
    assert!(asked.folders.iter().all(|f| f.bound.is_none()));
    let cap = app_capability(Principal::guest("g"), &asked);
    assert_eq!(cap.folder("labs"), None);
    assert!(cap.grants.iter().all(|grant| grant.bound.is_none()));
    assert!(check(&cap, Op::Read, &main_ref("labs/a/status.json")).is_err());

    let records = bindings(&[
        ("labs", "disk:labs"),
        ("junk", "not a ref"),
        ("gone", "main:secret"),
    ]);
    let bound = contract(&ctx(), &root, &folder, Some(&records), None).unwrap();
    let cap = app_capability(Principal::guest("g"), &bound);
    let disk = |text: &str| crate::refs::Ref::parse(&format!("disk:{text}")).unwrap();
    assert_eq!(cap.folder("labs"), Some(disk("labs")));
    assert_eq!(
        cap.grants.iter().filter(|g| g.bound.is_some()).count(),
        1,
        "one grant, for the one binding"
    );
    assert_eq!(cap.folder("notes"), None, "asked for and not bound");
    assert_eq!(
        cap.folder("junk"),
        None,
        "a record that is not a Ref binds nothing"
    );
    assert_eq!(
        cap.folder("gone"),
        None,
        "a name the manifest does not ask for"
    );
    assert!(check(&cap, Op::Read, &main_ref("secret/x")).is_err());
    for op in [Op::Read, Op::List, Op::Watch] {
        assert!(check(&cap, op, &disk("labs")).is_ok(), "{op:?}");
        assert!(
            check(&cap, op, &disk("labs/a/data/status.json")).is_ok(),
            "{op:?}"
        );
        assert!(
            check(&cap, op, &disk("labsx/a")).is_err(),
            "beside it: {op:?}"
        );
        assert!(check(&cap, op, &disk("other")).is_err(), "{op:?}");
    }
    for op in [
        Op::Write,
        Op::Create,
        Op::Delete,
        Op::Open,
        Op::Mount,
        Op::Prefs,
    ] {
        assert!(
            check(&cap, op, &disk("labs/a/data/status.json")).is_err(),
            "{op:?}"
        );
    }
    assert!(check_create(&cap, &disk("labs/new.json"), Makes::Files).is_err());
    // Its own folder is as before.
    assert!(check(&cap, Op::Read, &main_ref("apps/w/app.html")).is_ok());
    assert!(check(&cap, Op::Write, &main_ref("apps/w/data/a.json")).is_ok());

    // A request bound to the app's own folder: taking it back leaves the
    // app what it always had.
    let own = bindings(&[("labs", "main:apps/w"), ("notes", "main:apps/w")]);
    let bound = contract(&ctx(), &root, &folder, Some(&own), None).unwrap();
    let mut cap = app_capability(Principal::guest("g"), &bound);
    cap.unbind(&Bound::Folder("labs".to_owned()), OpSet::ALL);
    assert_eq!(cap.folder("labs"), None);
    assert_eq!(cap.folder("notes"), Some(main_ref("apps/w")));
    cap.unbind(&Bound::Folder("notes".to_owned()), OpSet::ALL);
    assert!(check(&cap, Op::Read, &main_ref("apps/w/app.html")).is_ok());
    assert!(check(&cap, Op::Write, &main_ref("apps/w/data/a.json")).is_ok());
}

#[test]
fn a_list_given_to_the_page_adds_no_grant_and_a_device_holds_none() {
    let s = Scratch::new();
    let root = app(
        &s,
        Some(r#"{ "arti": 2, "catalog": { "waiting": { "desc": "One page" } } }"#),
    );
    let folder = catalog::folder(&ctx(), &root, &rel("apps/w")).unwrap();
    let given = |app: &str| Consents {
        version: 1,
        consents: vec![Record {
            databases: Vec::new(),
            catalog: vec![Given {
                name: "waiting".to_owned(),
                main: "/ws/a".into(),
                source: "/ws/a".into(),
                folder: Identity::of(&folder.dir),
            }],
            ..Record::empty(app)
        }],
    };
    let at = |main: &'static str| {
        Some(GivenAt {
            main: Path::new(main),
            source: Path::new("/ws/a"),
        })
    };
    let a = at("/ws/a");

    let asked = contract(&ctx(), &root, &folder, None, None).unwrap();
    assert_eq!(asked.catalog.len(), 1);
    assert!(!asked.catalog[0].granted, "a request alone gives nothing");
    assert_eq!(asked.catalog[0].desc.as_deref(), Some("One page"));
    let other = contract(&ctx(), &root, &folder, Some(&given("main:apps/x")), a).unwrap();
    assert!(!other.catalog[0].granted, "another app's record");

    let elsewhere = at("/ws/b");
    let moved = contract(
        &ctx(),
        &root,
        &folder,
        Some(&given("main:apps/w")),
        elsewhere,
    )
    .unwrap();
    assert!(
        !moved.catalog[0].granted,
        "given while main was another folder"
    );
    let granted = contract(&ctx(), &root, &folder, Some(&given("main:apps/w")), a).unwrap();
    assert!(granted.catalog[0].granted);
    // The list is read through the bridge, never through a grant: the
    // guest's capability is what it was without it.
    let with = app_capability(Principal::guest("g"), &granted);
    let without = app_capability(Principal::guest("g"), &asked);
    assert_eq!(
        format!("{:?}", with.grants),
        format!("{:?}", without.grants)
    );
    assert!(check(&with, Op::Read, &main_ref("apps/x/data/waiting.json")).is_err());
    assert!(check(&with, Op::List, &main_ref("apps")).is_err());
    assert!(!granted.for_device(true, |_| true).catalog[0].granted);
}

/// A source the system names by a path of its own, as a bind mount on
/// Linux names the folder it mounts, holds that folder's device and
/// inode: on an app's page path the source rule finds it by them, though
/// no path and no `..` leads from one to the other, and the data rule,
/// which finds sources by their paths, does not. Two roots opened at one
/// folder stand for it; a root at a folder off the page's path is not
/// found.
#[test]
fn a_source_holding_a_folder_on_the_page_path_is_found_by_its_identity() {
    let s = Scratch::new();
    s.file(
        "root/apps/site/arti.json",
        r#"{ "arti": 2, "entry": "pub/index.html", "catalog": { "waiting": {} } }"#,
    );
    s.file("root/apps/site/pub/index.html", "<p>");
    s.dir("root/apps/site/lib");
    let root = Arc::new(s.root());
    let folder = catalog::folder(&ctx(), &root, &rel("apps/site")).unwrap();
    let c = contract(&ctx(), &root, &folder, None, None).unwrap();
    assert_eq!(c.page, Some(rel("apps/site/pub/index.html")));
    let other = |id: &str, at: &str| {
        Root::open(&ctx(), SourceId::parse(id).unwrap(), &s.path.join(at)).unwrap()
    };
    let bound = other("pub", "root/apps/site/pub");
    assert_eq!(
        in_source_within(&ctx(), &root, &c, &[&bound]).unwrap(),
        Across::There
    );
    assert_eq!(
        in_data_around(&ctx(), &root, &c, &[&bound]).unwrap(),
        Across::Clear
    );
    let beside = other("lib", "root/apps/site/lib");
    assert_eq!(
        in_source_within(&ctx(), &root, &c, &[&beside]).unwrap(),
        Across::Clear
    );
}
