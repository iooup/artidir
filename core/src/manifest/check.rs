//! What every parsed manifest guarantees, checked by the fuzz target in
//! `core/fuzz/` and by the tests. Compiled for tests and fuzzing only.

use super::{Manifest, Severity, State};
use crate::limits::as_usize;
use artidir_base::duration::minutes;

/// Parses any bytes as a manifest and checks that parsing never panics,
/// that a valid manifest has no error and an ignored one says why, that
/// only a valid manifest carries fields or a normalized form, and that
/// parsing is deterministic.
pub(crate) fn any_bytes(bytes: &[u8]) {
    let manifest = Manifest::parse(bytes);
    let errors = manifest
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .count();
    assert!(
        manifest.state != State::Absent,
        "parsed bytes are never an absent manifest"
    );
    match manifest.state {
        State::Valid => {
            assert_eq!(errors, 0, "a valid manifest has no error");
            assert!(manifest.normalized(false).is_some());
            assert_eq!(manifest.version, Some(2));
        }
        State::Ignored | State::Absent => {
            assert!(errors > 0, "an ignored manifest says why");
            assert!(manifest.normalized(false).is_none());
            assert!(manifest.name.is_none() && manifest.entry.is_none());
            assert!(manifest.schemas.is_empty() && manifest.network.is_empty());
            assert!(manifest.folders.is_empty() && manifest.inbox.is_none());
            assert!(manifest.keys.is_empty());
            assert!(manifest.agent.is_none());
        }
    }
    if let Some(accent) = &manifest.accent {
        assert!(accent.starts_with('#') && matches!(accent.len(), 4 | 7));
    }
    for host in &manifest.network {
        assert!(super::is_host(host));
    }
    assert!(
        manifest.folders.len() <= as_usize::FOLDERS_MAX,
        "at most FoldersMax requests"
    );
    for (index, request) in manifest.folders.iter().enumerate() {
        assert!(super::is_folder_name(&request.name));
        assert!(
            request
                .desc
                .as_ref()
                .is_none_or(|d| d.chars().count() <= super::FOLDER_DESC_MAX_CHARS)
        );
        assert!(request.suggest.as_ref().is_none_or(|s| !s.rel().is_root()));
        let later = manifest.folders.get(index + 1);
        assert!(
            later.is_none_or(|next| request.name < next.name),
            "in name order, each once"
        );
    }
    assert!(
        manifest.databases.len() <= as_usize::DATABASES_MAX,
        "at most DatabasesMax requests"
    );
    for (index, request) in manifest.databases.iter().enumerate() {
        assert!(super::is_folder_name(&request.name));
        assert!(
            request
                .desc
                .as_ref()
                .is_none_or(|d| d.chars().count() <= super::DATABASE_DESC_MAX_CHARS)
        );
        assert!(match &request.at {
            super::DatabaseAt::Own(file) => !file.is_root(),
            super::DatabaseAt::Chosen { suggest } =>
                suggest.as_ref().is_none_or(|s| !s.rel().is_root()),
        });
        let later = manifest.databases.get(index + 1);
        assert!(
            later.is_none_or(|next| request.name < next.name),
            "in name order, each once"
        );
    }
    if let Some(inbox) = &manifest.inbox {
        assert_eq!(inbox.folder.segments().count(), 1, "an inbox is one folder");
        assert!(
            inbox
                .desc
                .as_ref()
                .is_none_or(|d| d.chars().count() <= super::INBOX_DESC_MAX_CHARS)
        );
    }
    assert!(
        manifest.keys.len() <= as_usize::KEYS_MAX_PER_APP,
        "at most KeysMaxPerApp requests"
    );
    for (index, request) in manifest.keys.iter().enumerate() {
        assert!(super::is_folder_name(&request.name));
        assert!(
            manifest.network.contains(&request.host),
            "a key for one of the app's own hosts"
        );
        assert!(
            request
                .desc
                .as_ref()
                .is_none_or(|d| d.chars().count() <= super::KEY_DESC_MAX_CHARS)
        );
        let later = manifest.keys.get(index + 1);
        assert!(
            later.is_none_or(|next| request.name < next.name),
            "in name order, each once"
        );
    }
    if let Some(agent) = &manifest.agent {
        assert!(!agent.fills.is_empty(), "a card fills something");
        assert!(agent.fills.iter().all(|fill| !fill.target.rel().is_root()));
        let own = agent.fills.iter().filter_map(|fill| fill.expect.as_ref());
        for expect in agent.expect.iter().chain(own) {
            assert_eq!(minutes(&expect.text), Some(expect.minutes));
        }
    }
    let again = Manifest::parse(bytes);
    assert_eq!(again.state, manifest.state);
    assert_eq!(again.issues, manifest.issues);
    assert!(!manifest.entry().is_root());
}
