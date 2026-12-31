//! This artidir's identity (`spec/cli.md` §1): its version, and the build
//! number and commit that the Mac app's packaging stamps into a bundle's
//! compile through `ARTIDIR_VERSION`, `ARTIDIR_BUILD`, and `ARTIDIR_COMMIT`.
//! A build without them — `cargo build`, the tests — is unpackaged.

/// A build's identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    /// The stamped version, else the workspace's.
    pub version: &'static str,
    /// The bundle's build number, its `CFBundleVersion`.
    pub build: Option<&'static str>,
    /// The commit the bundle was built from, with `-dirty` when the tree
    /// held changes besides.
    pub commit: Option<&'static str>,
}

/// This build's identity.
pub const BUILD: Build = Build {
    version: match stamped(option_env!("ARTIDIR_VERSION")) {
        Some(version) => version,
        None => env!("CARGO_PKG_VERSION"),
    },
    build: stamped(option_env!("ARTIDIR_BUILD")),
    commit: stamped(option_env!("ARTIDIR_COMMIT")),
};

/// A stamp that is set and not empty.
const fn stamped(value: Option<&'static str>) -> Option<&'static str> {
    match value {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    }
}

impl Build {
    /// `0.1.0 (build 1, commit 8b6b85b1c2d3)`, or `0.1.0 (unpackaged
    /// build)` where nothing was stamped.
    pub fn line(&self) -> String {
        let stamp: Vec<String> = [
            self.build.map(|build| format!("build {build}")),
            self.commit.map(|commit| format!("commit {commit}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        if stamp.is_empty() {
            format!("{} (unpackaged build)", self.version)
        } else {
            format!("{} ({})", self.version, stamp.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_says_what_was_stamped_and_an_unstamped_one_says_so() {
        let full = Build {
            version: "1.2.0",
            build: Some("7"),
            commit: Some("8b6b85b1c2d3-dirty"),
        };
        assert_eq!(full.line(), "1.2.0 (build 7, commit 8b6b85b1c2d3-dirty)");
        let commit_only = Build {
            build: None,
            ..full
        };
        assert_eq!(commit_only.line(), "1.2.0 (commit 8b6b85b1c2d3-dirty)");
        let bare = Build {
            version: "1.2.0",
            build: None,
            commit: None,
        };
        assert_eq!(bare.line(), "1.2.0 (unpackaged build)");
        assert_eq!(stamped(Some("")), None, "an empty stamp is none");
        assert_eq!(stamped(Some("3")), Some("3"));
    }
}
