//! The proposal store: one record for each file an agent proposes to
//! change, its bytes checked, bounded, aged, and never read through a link.

// Test code: a failed expectation is the failure.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::testing::Scratch;
use std::path::PathBuf;

fn store(s: &Scratch) -> Proposals {
    Proposals::open(&Ctx::background(), &s.path.join("state/proposals")).unwrap()
}

fn at(days: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000) + DAY * u32::try_from(days).unwrap()
}

fn root() -> PathBuf {
    PathBuf::from("/work/space")
}

fn board() -> Ref {
    Ref::parse("main:apps/tasks/data/board.json").unwrap()
}

fn tasks() -> Rel {
    Rel::parse("apps/tasks").unwrap()
}

/// A replace of `target`, as the Tasks app's data.
fn replace(target: Ref, base: &[u8]) -> Proposal {
    Proposal::new(
        target,
        &root(),
        Kind::Replace,
        at(0),
        Some(Revision::of(base)),
        Some("night-1".into()),
        PrincipalKind::Mcp,
        Made::Data(tasks()),
    )
}

#[test]
fn a_proposal_is_kept_found_and_read_back_and_a_later_one_replaces_it() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(0)).unwrap(),
        None
    );
    let lock = p.lock(&ctx, "scout").unwrap();
    let first = lock
        .put(&ctx, replace(board(), b"old"), b"one", None, at(0))
        .unwrap();
    assert!(is_id(&first.id), "{}", first.id);
    assert_eq!(first.agent, "scout");
    assert_eq!(first.revision, Some(Revision::of(b"one")));
    assert_eq!(first.size, 3);
    let found = p
        .find(&ctx, "scout", &root(), &board(), at(0))
        .unwrap()
        .unwrap();
    assert_eq!(found, first);
    assert_eq!(p.bytes(&ctx, &found).unwrap(), b"one");
    assert_eq!(
        p.find(&ctx, "scout", Path::new("/elsewhere"), &board(), at(0))
            .unwrap(),
        None,
        "another workspace's Ref is another file"
    );
    assert_eq!(
        p.find(&ctx, "other", &root(), &board(), at(0)).unwrap(),
        None
    );
    let second = lock
        .put(&ctx, replace(board(), b"old"), b"two", Some(&found), at(0))
        .unwrap();
    assert_ne!(second.id, first.id, "each version has its own id");
    let held = p.list(&ctx, "scout", at(0)).unwrap();
    assert_eq!(held.proposals, vec![second.clone()]);
    assert_eq!(held.unreadable, 0);
    let names: Vec<String> = std::fs::read_dir(s.path.join("state/proposals/scout"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.starts_with('.'))
        .collect();
    assert_eq!(names.len(), 2, "one record and its bytes: {names:?}");
    let every = p.every(&ctx, None, at(0)).unwrap();
    assert_eq!(every.proposals, vec![second.clone()]);
    assert!(every.proposals.iter().all(|p| p.id != first.id));
    assert!(p.every(&ctx, Some("../scout"), at(0)).is_err());
    lock.remove(&ctx, &second).unwrap();
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(0)).unwrap(),
        None
    );
    assert!(p.list(&ctx, "scout", at(0)).unwrap().proposals.is_empty());
}

#[test]
fn bytes_that_are_not_what_the_record_says_and_a_broken_record_are_damaged_never_absent() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    let lock = p.lock(&ctx, "scout").unwrap();
    let kept = lock
        .put(&ctx, replace(board(), b"old"), b"one", None, at(0))
        .unwrap();
    let bytes = s
        .path
        .join(format!("state/proposals/scout/{}.bytes", kept.id));
    std::fs::write(&bytes, b"two").unwrap();
    assert_eq!(p.bytes(&ctx, &kept), Err(Unkept::Damaged));
    std::fs::remove_file(&bytes).unwrap();
    assert_eq!(
        p.bytes(&ctx, &kept),
        Err(Unkept::Damaged),
        "gone is damaged"
    );
    let record = s.path.join(format!(
        "state/proposals/scout/{}.json",
        key(&root(), &board())
    ));
    std::fs::write(&record, b"{ broken").unwrap();
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(0)),
        Err(Unkept::Damaged)
    );
    let held = p.list(&ctx, "scout", at(0)).unwrap();
    assert!(held.proposals.is_empty());
    assert_eq!(held.unreadable, 1);
    assert_eq!(p.every(&ctx, None, at(0)).unwrap().unreadable, 1);
    // A record that names another file than its key is damaged too.
    let other = Ref::parse("main:apps/tasks/data/other.json").unwrap();
    let elsewhere = lock
        .put(&ctx, replace(other.clone(), b"o"), b"x", None, at(0))
        .unwrap();
    let moved = s.path.join(format!(
        "state/proposals/scout/{}.json",
        key(&root(), &other)
    ));
    std::fs::rename(&moved, &record).unwrap();
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(0)),
        Err(Unkept::Damaged)
    );
    let _ = elsewhere;
}

#[test]
fn a_record_or_bytes_reached_through_a_link_are_not_read() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    let lock = p.lock(&ctx, "scout").unwrap();
    let kept = lock
        .put(&ctx, replace(board(), b"old"), b"one", None, at(0))
        .unwrap();
    let folder = s.path.join("state/proposals/scout");
    let record = folder.join(format!("{}.json", key(&root(), &board())));
    let real = folder.join("real.json");
    std::fs::rename(&record, &real).unwrap();
    std::os::unix::fs::symlink(&real, &record).unwrap();
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(0)),
        Err(Unkept::Damaged)
    );
    std::fs::remove_file(&record).unwrap();
    std::fs::rename(&real, &record).unwrap();
    let bytes = folder.join(format!("{}.bytes", kept.id));
    let real = folder.join("real.bytes");
    std::fs::rename(&bytes, &real).unwrap();
    std::os::unix::fs::symlink(&real, &bytes).unwrap();
    assert!(p.bytes(&ctx, &kept).is_err());
}

/// Writes `n` records for `agent` straight into the store, each of
/// `size` bytes, as a store that has kept that many would hold them.
fn seed(s: &Scratch, agent: &str, n: usize, size: u64) {
    let folder = s.path.join("state/proposals").join(agent);
    std::fs::create_dir_all(&folder).unwrap();
    for i in 0..n {
        let target = Ref::parse(&format!("main:apps/tasks/data/seed-{i}.json")).unwrap();
        let record = Record {
            version: 1,
            id: format!("p-{i:016x}"),
            agent: agent.to_owned(),
            target: target.to_string(),
            root: root().to_string_lossy().into_owned(),
            op: Kind::Create,
            at: unix_ms(at(0)),
            base: None,
            revision: Some(Revision::of(b"x").to_string()),
            run: None,
            size,
            principal: PrincipalKind::Mcp,
            level: Level::Data,
            app: Some("main:apps/tasks".to_owned()),
        };
        std::fs::write(
            folder.join(format!("{}.json", key(&root(), &target))),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
    }
}

#[test]
fn an_agent_s_proposals_are_bounded_counting_without_the_one_replaced() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    seed(&s, "scout", as_usize::PROPOSALS_MAX_FILES - 1, 1);
    let lock = p.lock(&ctx, "scout").unwrap();
    let last = lock
        .put(&ctx, replace(board(), b"o"), b"x", None, at(0))
        .expect("the last one the bound holds");
    let over = Ref::parse("main:apps/tasks/data/over.json").unwrap();
    assert_eq!(
        lock.put(&ctx, replace(over, b"o"), b"x", None, at(0)),
        Err(Unkept::Store(StoreError::TooLarge {
            limit: limits::PROPOSALS_FILES,
            actual: limits::PROPOSALS_MAX_FILES + 1,
        }))
    );
    lock.put(&ctx, replace(board(), b"o"), b"y", Some(&last), at(0))
        .expect("a replace counts without what it replaces");
    drop(lock);
    seed(&s, "other", 1, limits::PROPOSALS_MAX_BYTES);
    let other = p.lock(&ctx, "other").unwrap();
    let refused = other
        .put(&ctx, replace(board(), b"o"), b"x", None, at(0))
        .unwrap_err();
    assert_eq!(
        refused,
        Unkept::Store(StoreError::TooLarge {
            limit: limits::PROPOSALS_BYTES,
            actual: limits::PROPOSALS_MAX_BYTES + 1,
        })
    );
}

#[test]
fn age_drops_a_proposal_and_prune_sweeps_it_and_bytes_no_record_names() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    let lock = p.lock(&ctx, "scout").unwrap();
    let kept = lock
        .put(&ctx, replace(board(), b"old"), b"one", None, at(0))
        .unwrap();
    let days = limits::PROPOSALS_MAX_AGE_DAYS;
    assert!(
        p.find(&ctx, "scout", &root(), &board(), at(days))
            .unwrap()
            .is_some()
    );
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(days + 1))
            .unwrap(),
        None
    );
    assert!(
        p.list(&ctx, "scout", at(days + 1))
            .unwrap()
            .proposals
            .is_empty()
    );
    let folder = s.path.join("state/proposals/scout");
    std::fs::write(folder.join("p-00000000000000ff.bytes"), b"orphan").unwrap();
    lock.prune(&ctx, at(0)).unwrap();
    assert!(
        !folder.join("p-00000000000000ff.bytes").exists(),
        "orphan swept"
    );
    assert!(
        folder.join(format!("{}.bytes", kept.id)).exists(),
        "named bytes stay"
    );
    lock.prune(&ctx, at(days + 1)).unwrap();
    let left: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .filter(|n| !n.to_string_lossy().starts_with('.'))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn an_agent_s_name_that_is_not_one_reaches_no_path() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    for name in ["..", "../x", "Scout", "", "a/b", ".hidden"] {
        assert!(p.lock(&ctx, name).is_err(), "{name:?}");
        assert!(
            p.find(&ctx, name, &root(), &board(), at(0)).is_err(),
            "{name:?}"
        );
        assert!(p.list(&ctx, name, at(0)).is_err(), "{name:?}");
    }
    assert!(!s.path.join("state/x").exists());
}

/// The store holds the user's content: its folders are its owner's
/// alone and its files are read and written by its owner alone, whatever
/// the umask, as history's files are; a folder made before keeps no more.
#[test]
fn the_store_s_folders_and_files_are_its_owner_s_alone() {
    use std::os::unix::fs::PermissionsExt;
    let s = Scratch::new();
    let ctx = Ctx::background();
    let mode = |rel: &str| {
        std::fs::symlink_metadata(s.path.join(rel))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    s.dir("state/proposals/older");
    std::fs::set_permissions(
        s.path.join("state/proposals"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::set_permissions(
        s.path.join("state/proposals/older"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let p = store(&s);
    let lock = p.lock(&ctx, "scout").unwrap();
    let kept = lock
        .put(&ctx, replace(board(), b"old"), b"one", None, at(0))
        .unwrap();
    let kept = lock
        .put(&ctx, replace(board(), b"old"), b"two", Some(&kept), at(0))
        .unwrap();
    drop(lock);
    drop(p.lock(&ctx, "older").unwrap());
    assert_eq!(mode("state/proposals"), 0o700);
    assert_eq!(mode("state/proposals/scout"), 0o700);
    assert_eq!(mode("state/proposals/older"), 0o700);
    let record = format!("state/proposals/scout/{}.json", key(&root(), &board()));
    assert_eq!(mode(&record), 0o600, "a record, replaced");
    assert_eq!(
        mode(&format!("state/proposals/scout/{}.bytes", kept.id)),
        0o600
    );
}

/// A record this core cannot read may be a later version's, naming bytes
/// it cannot know: while one stays, a prune sweeps no bytes, and the
/// record itself goes only once it is past the age.
#[test]
fn a_record_it_cannot_read_keeps_the_folder_s_bytes() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    let lock = p.lock(&ctx, "scout").unwrap();
    let folder = s.path.join("state/proposals/scout");
    std::fs::write(folder.join("0123456789abcdef.json"), r#"{"version":2}"#).unwrap();
    std::fs::write(folder.join("p-00000000000000ff.bytes"), b"later").unwrap();
    lock.prune(&ctx, SystemTime::now()).unwrap();
    assert!(folder.join("p-00000000000000ff.bytes").exists());
    assert!(folder.join("0123456789abcdef.json").exists());
}

/// A record keeps its level, and one whose level never makes its op — a
/// create-only folder's write, an app's code removed — is damaged.
#[test]
fn a_record_keeps_its_level_and_one_its_op_never_fits_is_damaged() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    let lock = p.lock(&ctx, "scout").unwrap();
    let kept = lock
        .put(
            &ctx,
            Proposal {
                made: Made::Code(tasks()),
                ..replace(board(), b"old")
            },
            b"one",
            None,
            at(0),
        )
        .unwrap();
    assert_eq!(kept.made, Made::Code(tasks()));
    let found = p.find(&ctx, "scout", &root(), &board(), at(0)).unwrap();
    assert_eq!(found.map(|f| f.made), Some(Made::Code(tasks())));
    let record = s.path.join(format!(
        "state/proposals/scout/{}.json",
        key(&root(), &board())
    ));
    let text = std::fs::read_to_string(&record).unwrap();
    assert!(text.contains(r#""level":"code""#), "{text}");
    std::fs::write(
        &record,
        text.replace(r#""level":"code""#, r#""level":"folder""#),
    )
    .unwrap();
    assert_eq!(
        p.find(&ctx, "scout", &root(), &board(), at(0)),
        Err(Unkept::Damaged)
    );
}

/// A record keeps the app its grant was minted for, as a Ref in the
/// target's source: the folder that holds it, or one above, the source's
/// top included. An app's data or code that names none, a create-only
/// folder's that names one, and one that names an app in another source,
/// or a folder that does not hold the file, is damaged, and counts toward
/// the bounds as every such record does.
#[test]
fn a_record_keeps_the_app_its_grant_was_minted_for() {
    let s = Scratch::new();
    let p = store(&s);
    let ctx = Ctx::background();
    let lock = p.lock(&ctx, "scout").unwrap();
    lock.put(&ctx, replace(board(), b"old"), b"one", None, at(0))
        .unwrap();
    let found = |p: &Proposals| p.find(&ctx, "scout", &root(), &board(), at(0));
    assert_eq!(found(&p).unwrap().unwrap().made, Made::Data(tasks()));
    let record = s.path.join(format!(
        "state/proposals/scout/{}.json",
        key(&root(), &board())
    ));
    let text = std::fs::read_to_string(&record).unwrap();
    let named = r#","app":"main:apps/tasks""#;
    assert!(text.contains(named), "{text}");
    std::fs::write(&record, text.replace(named, r#","app":"main:.""#)).unwrap();
    assert_eq!(
        found(&p).unwrap().unwrap().made,
        Made::Data(Rel::root()),
        "the source's top"
    );
    for damaged in [
        text.replace(named, ""),
        text.replace(r#""level":"data""#, r#""level":"folder""#),
        text.replace(named, r#","app":"notes:apps/tasks""#),
        text.replace(named, r#","app":"apps/tasks""#),
        text.replace(named, r#","app":"main:apps/other""#),
        text.replace(named, r#","app":"main:apps/task""#),
        text.replace(named, r#","app":"main:apps/tasks/data/board.json""#),
    ] {
        std::fs::write(&record, &damaged).unwrap();
        assert_eq!(found(&p), Err(Unkept::Damaged), "{damaged}");
        assert_eq!(p.list(&ctx, "scout", at(0)).unwrap().unreadable, 1);
    }
}
