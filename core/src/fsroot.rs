//! `core/fsroot`: the secure roots of `artidir-fs`, under the name the core
//! has always reached them by, and the watcher of a root, which stays the
//! core's (`ARCHITECTURE.md` §3). Every filesystem access of the core goes through
//! here (`spec/refs-and-storage.md` §3).

pub(crate) use artidir_fs::*;

pub(crate) mod watcher;
