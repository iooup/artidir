//! Settings files: read, change with a guard, never clobber.

use super::{
    Binding, Born, CONSENTS, Consent, Consents, Given, GivenAt, Identity, KeyBinding,
    SettingsError, UPDATING_HERE, load, update,
};
use crate::testing::{Scratch, ctx};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// A device's question is never asked under the lock every update of the
/// process waits on, since it may read the disk: it is asked right before.
#[test]
fn an_update_asks_no_device_question_under_its_lock() {
    let s = Scratch::new();
    let root = s.root();
    let (asked, under) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (counting, seeing) = (Arc::clone(&asked), Arc::clone(&under));
    let device = ctx().standing(move || {
        counting.fetch_add(1, Ordering::SeqCst);
        if UPDATING_HERE.get() {
            seeing.store(true, Ordering::SeqCst);
        }
        true
    });
    update(&device, &root, CONSENTS, |c: &mut Consents| {
        c.consents.clear()
    })
    .unwrap();
    update(&device, &root, CONSENTS, |c: &mut Consents| {
        c.consents.clear()
    })
    .unwrap();
    assert!(
        !under.load(Ordering::SeqCst),
        "asked {} times, once under the lock",
        asked.load(Ordering::SeqCst)
    );
    assert!(
        asked.load(Ordering::SeqCst) >= 2,
        "asked before each update"
    );
}

/// A device that no longer holds what it was given changes no settings
/// file: its question, asked before the lock, stops the update.
#[test]
fn an_update_for_a_device_that_lost_its_grant_changes_nothing() {
    let s = Scratch::new();
    let root = s.root();
    let gone = ctx().standing(|| false);
    assert!(
        update(&gone, &root, CONSENTS, |c: &mut Consents| c
            .consents
            .clear())
        .is_err()
    );
    assert!(!s.exists("root/consents.json"), "nothing written");
}

#[test]
fn a_change_creates_then_replaces_and_a_bad_file_is_left_alone() {
    let s = Scratch::new();
    let root = s.root();
    assert_eq!(load::<Consents>(&ctx(), &root, CONSENTS).unwrap(), None);
    let written = update(&ctx(), &root, CONSENTS, |c: &mut Consents| {
        c.consents.push(Consent {
            app: "main:apps/w".into(),
            folder: Some(FOLDER),
            hosts: vec!["api.example.com".into()],
            folders: Vec::new(),
            databases: Vec::new(),
            catalog: Vec::new(),
            keys: Vec::new(),
        });
    })
    .unwrap();
    assert_eq!(written.version, 1);
    let (read, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    let f = Some(FOLDER);
    assert!(read.granted("main:apps/w", &["api.example.com".to_owned()], f));
    assert!(!read.granted("main:apps/w", &[], f), "an exact list");
    update(&ctx(), &root, CONSENTS, |c: &mut Consents| {
        c.consents.clear()
    })
    .unwrap();
    assert!(s.text("root/consents.json").unwrap().ends_with("}\n"));
    s.file("root/consents.json", "{ oops");
    assert_eq!(
        update(&ctx(), &root, CONSENTS, |_: &mut Consents| {}),
        Err(SettingsError::Invalid)
    );
    assert_eq!(
        s.text("root/consents.json").unwrap(),
        "{ oops",
        "never overwritten"
    );
}

#[test]
fn concurrent_changes_are_never_lost() {
    let s = Scratch::new();
    let root = s.root();
    // Scoped, so a failing thread cannot outlive the scratch folder.
    std::thread::scope(|scope| {
        for i in 0..8 {
            let root = &root;
            scope.spawn(move || {
                for j in 0..5 {
                    update(&ctx(), root, CONSENTS, |c: &mut Consents| {
                        c.consents.push(Consent {
                            app: format!("main:apps/a{i}-{j}"),
                            folder: None,
                            hosts: Vec::new(),
                            folders: Vec::new(),
                            databases: Vec::new(),
                            catalog: Vec::new(),
                            keys: Vec::new(),
                        });
                    })
                    .unwrap();
                }
            });
        }
    });
    let (read, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    assert_eq!(read.consents.len(), 40);
}

#[test]
fn a_record_from_before_folders_reads_and_a_new_one_still_carries_hosts() {
    let s = Scratch::new();
    let root = s.root();
    s.file(
        "root/consents.json",
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/w", "hosts": ["api.example.com"] }] }"#,
    );
    let (read, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    let f = Some(FOLDER);
    let hosts = ["api.example.com".to_owned()];
    assert!(
        !read.granted("main:apps/w", &hosts, f) && !read.granted("main:apps/w", &hosts, None),
        "a record with no identity gives nothing"
    );
    assert_eq!(read.bound("main:apps/w", "labs", f), None);

    update(&ctx(), &root, CONSENTS, |c: &mut Consents| {
        c.change("main:apps/desk", |record| {
            record.hold_for(FOLDER);
            record.folders.push(Binding {
                name: "labs".into(),
                folder: "main:apps".into(),
                write: None,
            });
        });
    })
    .unwrap();
    let text = s.text("root/consents.json").unwrap();
    let written: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        written["consents"][1],
        serde_json::json!({ "ref": "main:apps/desk",
            "folder": { "inode": 41, "born": { "secs": 1_700_000_000, "nanos": 5 } },
            "hosts": [],
            "folders": [{ "name": "labs", "folder": "main:apps" }] }),
        "hosts is written even when empty: a reader from before folders needs it"
    );
    assert!(written["consents"][0].get("folders").is_none());
    assert!(
        written["consents"][0].get("folder").is_none(),
        "a change to one record gives no other an identity"
    );
    let (read, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    let folder = |app, name| read.bound(app, name, f).map(|b| b.folder.as_str());
    assert_eq!(folder("main:apps/desk", "labs"), Some("main:apps"));
    assert_eq!(folder("main:apps/desk", "notes"), None);
    assert_eq!(folder("main:apps/w", "labs"), None, "another app's");
}

/// The hosts and folders a record holds give only to the folder they were
/// given to: another identity, or none, is given nothing, and a yes to
/// another folder starts the record over for it, its lists kept.
#[test]
fn a_record_gives_only_to_its_folder_and_a_yes_to_another_starts_it_over() {
    let other = Identity {
        born: Born {
            secs: 1_700_000_001,
            nanos: 5,
        },
        ..FOLDER
    };
    let hosts = ["h.example".to_owned()];
    let mut consents = Consents::default();
    consents.change("main:apps/a", |record| {
        record.hold_for(FOLDER);
        record.hosts = hosts.to_vec();
        record.folders.push(Binding {
            name: "labs".into(),
            folder: "main:apps".into(),
            write: None,
        });
        record.catalog.push(Given {
            name: "waiting".into(),
            main: "/ws".into(),
            source: "/ws".into(),
            folder: Some(FOLDER),
        });
    });
    assert!(consents.granted("main:apps/a", &hosts, Some(FOLDER)));
    assert!(!consents.granted("main:apps/a", &hosts, Some(other)));
    assert!(
        !consents.granted("main:apps/a", &hosts, None),
        "no birth time"
    );
    assert_eq!(consents.bound("main:apps/a", "labs", Some(other)), None);
    assert_eq!(consents.bound("main:apps/a", "labs", None), None);
    consents.change("main:apps/a", |record| {
        record.hold_for(other);
        record.hosts = hosts.to_vec();
    });
    assert!(consents.granted("main:apps/a", &hosts, Some(other)));
    assert_eq!(
        consents.bound("main:apps/a", "labs", Some(other)),
        None,
        "the folder bound for the folder that was there is not carried over"
    );
    assert_eq!(consents.bound("main:apps/a", "labs", Some(FOLDER)), None);
    assert!(!consents.granted("main:apps/a", &hosts, Some(FOLDER)));
    let at = Some(GivenAt {
        main: Path::new("/ws"),
        source: Path::new("/ws"),
    });
    assert!(
        consents.listed("main:apps/a", "waiting", at, Some(FOLDER)),
        "a list keeps its own folder"
    );
}

#[test]
fn a_record_left_holding_nothing_goes_and_one_is_made_when_needed() {
    let mut consents = Consents::default();
    consents.change("main:apps/a", |_| {});
    assert!(consents.consents.is_empty(), "nothing to keep");
    consents.change("main:apps/a", |record| {
        record.hold_for(FOLDER);
        record.hosts = vec!["h.example".into()]
    });
    consents.change("main:apps/a", |record| {
        record.hold_for(FOLDER);
        record.folders.push(Binding {
            name: "labs".into(),
            folder: "main:apps".into(),
            write: None,
        });
    });
    assert_eq!(consents.consents.len(), 1, "one record per app");
    consents.change("main:apps/a", |record| record.hosts.clear());
    assert_eq!(
        consents
            .bound("main:apps/a", "labs", Some(FOLDER))
            .map(|b| b.folder.as_str()),
        Some("main:apps")
    );
    consents.change("main:apps/a", |record| record.folders.clear());
    assert!(consents.consents.is_empty());

    // Two records for one app, as only a hand could write them: taking
    // the hosts back leaves no record that still grants them.
    let twice = Consent {
        app: "main:apps/a".into(),
        folder: Some(FOLDER),
        hosts: vec!["h.example".into()],
        folders: Vec::new(),
        databases: Vec::new(),
        catalog: Vec::new(),
        keys: Vec::new(),
    };
    let mut consents = Consents {
        version: 1,
        consents: vec![twice.clone(), twice],
    };
    consents.change("main:apps/a", |record| record.hosts.clear());
    assert!(!consents.granted("main:apps/a", &["h.example".to_owned()], Some(FOLDER)));
    assert!(consents.consents.is_empty());
}

/// The identity of the folder a list is given to in these tests.
const FOLDER: Identity = Identity {
    inode: 41,
    born: Born {
        secs: 1_700_000_000,
        nanos: 5,
    },
};

#[test]
fn a_record_that_gives_only_a_list_is_kept_and_read_back() {
    let s = Scratch::new();
    let root = s.root();
    update(&ctx(), &root, CONSENTS, |c: &mut Consents| {
        c.change("main:apps/room", |record| {
            record.catalog.push(Given {
                name: "waiting".into(),
                main: "/ws/a".into(),
                source: "/ws/a".into(),
                folder: Some(FOLDER),
            })
        });
    })
    .unwrap();
    let (read, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    let at = |main: &'static str, source: &'static str| {
        Some(GivenAt {
            main: Path::new(main),
            source: Path::new(source),
        })
    };
    let a = at("/ws/a", "/ws/a");
    let f = Some(FOLDER);
    assert!(
        read.listed("main:apps/room", "waiting", a, f),
        "a list alone is kept"
    );
    assert!(
        !read.listed("main:apps/other", "waiting", a, f),
        "one app's alone"
    );
    assert!(!read.listed("main:apps/room", "agents", a, f));
    assert!(
        !read.listed("main:apps/room", "waiting", at("/ws/b", "/ws/a"), f),
        "given for one workspace, it gives nothing while main is another"
    );
    assert!(
        !read.listed("main:apps/room", "waiting", at("/ws/a", "/ws/b"), f),
        "nor while the app's source is another folder"
    );
    assert!(!read.listed("main:apps/room", "waiting", None, f));
    let born = |secs, nanos| Born { secs, nanos };
    assert!(
        !read.listed(
            "main:apps/room",
            "waiting",
            a,
            Some(Identity {
                born: born(1_700_000_000, 6),
                ..FOLDER
            })
        ),
        "the same inode, born at another time, is another folder"
    );
    assert!(
        !read.listed(
            "main:apps/room",
            "waiting",
            a,
            Some(Identity {
                inode: FOLDER.inode + 1,
                ..FOLDER
            })
        ),
        "born at the same time, another inode is another folder"
    );
    assert!(
        !read.listed("main:apps/room", "waiting", a, None),
        "a folder with no birth time is given none"
    );
    assert!(
        !s.text("root/consents.json")
            .unwrap()
            .contains("\"folders\""),
        "what holds nothing is not written"
    );
    // A record from before lists reads, and gives none.
    s.file(
        "root/consents.json",
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/room", "hosts": [] , "folders": [{ "name": "labs", "folder": "main:apps" }] }] }"#,
    );
    let (read, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    assert!(!read.listed("main:apps/room", "waiting", a, f));
    // A list recorded with `main` alone reads, and gives nothing.
    s.file(
        "root/consents.json",
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/room", "hosts": [], "folders": [], "catalog": [{ "name": "waiting", "main": "/ws/a" }] }] }"#,
    );
    let (unstamped, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    assert!(!unstamped.listed("main:apps/room", "waiting", a, f));
    // One recorded with both folders and no identity reads, and gives
    // nothing; with it, it gives.
    s.file(
        "root/consents.json",
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/room", "hosts": [], "folders": [], "catalog": [{ "name": "waiting", "main": "/ws/a", "source": "/ws/a" }] }] }"#,
    );
    let (anonymous, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    assert!(!anonymous.listed("main:apps/room", "waiting", a, f));
    s.file(
        "root/consents.json",
        r#"{ "version": 1, "consents": [{ "ref": "main:apps/room", "hosts": [], "folders": [], "catalog": [{ "name": "waiting", "main": "/ws/a", "source": "/ws/a", "folder": { "inode": 41, "born": { "secs": 1700000000, "nanos": 5 } } }] }] }"#,
    );
    let (whole, _) = load::<Consents>(&ctx(), &root, CONSENTS).unwrap().unwrap();
    assert!(whole.listed("main:apps/room", "waiting", a, f));
    let mut consents = read;
    consents.change("main:apps/room", |record| record.folders.clear());
    assert!(consents.consents.is_empty());
}

/// A key the user bound is held for the folder it was bound to, keeps a
/// record that holds nothing else, goes when another folder at the Ref is
/// given a yes, and a record written before keys reads with none.
#[test]
fn a_key_is_held_for_its_folder_and_keeps_its_record() {
    let mut consents = Consents {
        version: 1,
        consents: Vec::new(),
    };
    consents.change("main:apps/k", |record| {
        record.hold_for(FOLDER);
        record.keys.push(KeyBinding {
            name: "summaries".into(),
            key: "work-key".into(),
            host: "a.example".into(),
        });
    });
    assert_eq!(
        consents.consents.len(),
        1,
        "a record of a key alone is kept"
    );
    let held = consents.key("main:apps/k", "summaries", Some(FOLDER));
    assert_eq!(held.map(|k| k.key.as_str()), Some("work-key"));
    let other = Identity {
        inode: 42,
        ..FOLDER
    };
    assert!(
        consents
            .key("main:apps/k", "summaries", Some(other))
            .is_none()
    );
    assert!(consents.key("main:apps/k", "summaries", None).is_none());
    let text = serde_json::to_string(&consents).unwrap();
    assert!(
        text.contains(r#""keys":[{"name":"summaries","key":"work-key","host":"a.example"}]"#),
        "{text}"
    );
    let read: Consents = serde_json::from_str(&text).unwrap();
    assert_eq!(read.consents, consents.consents);
    consents.change("main:apps/k", |record| record.hold_for(other));
    assert!(
        consents.consents.is_empty(),
        "a yes to another folder takes the key"
    );
    let before: Consents = serde_json::from_str(
        r#"{"version": 1, "consents": [{"ref": "main:apps/k", "hosts": ["a.example"]}]}"#,
    )
    .unwrap();
    assert!(before.consents[0].keys.is_empty());
}
