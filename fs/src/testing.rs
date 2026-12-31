//! What the tests of this crate share: a scratch folder, and checks that
//! go on or stop.

use crate::{Check, Root, Stop, Unbounded};
use artidir_base::refs::{Ref, Rel, SourceId};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// A folder of its own for one test, removed when it ends, with a `root/`
/// in it.
pub(crate) struct Scratch {
    pub(crate) path: PathBuf,
}

impl Scratch {
    pub(crate) fn new() -> Scratch {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("artidir-fs-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("root")).unwrap();
        Scratch { path }
    }

    pub(crate) fn root_path(&self) -> PathBuf {
        self.path.join("root")
    }

    pub(crate) fn file(&self, rel: &str, content: &str) {
        let path = self.path.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    pub(crate) fn dir(&self, rel: &str) {
        fs::create_dir_all(self.path.join(rel)).unwrap();
    }

    pub(crate) fn symlink(&self, at: &str, target: impl AsRef<Path>) {
        let path = self.path.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
    }

    pub(crate) fn exists(&self, rel: &str) -> bool {
        fs::symlink_metadata(self.path.join(rel)).is_ok()
    }

    /// The names in the folder `rel`, hidden ones included, sorted.
    pub(crate) fn names(&self, rel: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.path.join(rel))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub(crate) fn root(&self) -> Root {
        Root::open(&ctx(), SourceId::main(), &self.root_path()).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Work that goes on.
pub(crate) fn ctx() -> Unbounded {
    Unbounded
}

/// Work that was cancelled.
pub(crate) struct Cancelled;

impl Check for Cancelled {
    fn check(&self) -> Result<(), Stop> {
        Err(Stop::Cancelled)
    }
}

pub(crate) fn rel(text: &str) -> Rel {
    Rel::parse(text).unwrap()
}

pub(crate) fn main_ref(text: &str) -> Ref {
    Ref::new(SourceId::main(), rel(text))
}
