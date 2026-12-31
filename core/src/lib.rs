//! `artidir-core`: the library that owns every rule of artidir — Refs, secure file
//! access, revisions, manifests, catalog, search, watch, policy, and RPC
//! dispatch (`ARCHITECTURE.md` §4).
//!
//! Hosts reach it only through `rpc`; the crate exports `rpc`, the API types,
//! `limits`, and `report`, and every other module stays private, so the
//! compiler enforces the boundary. `cargo xtask check` verifies the exports.

pub use artidir_base::limits;
pub mod report;
pub mod rpc;

mod catalog;
mod clock;
mod ctx;
mod diag;
mod drawing;
mod fsroot;
mod guest;
mod held;
mod history;
mod manifest;
mod policy;
mod prefs;
mod proposals;
mod schema;
mod scope;
mod search;
mod seed;
mod shape;
mod store;
mod templates;
mod tile;
mod waiting;
mod watch;

// The code the core shares with its companion programs, in `artidir-base`
// (decision 56), named as the core's own modules are.
use artidir_base::{jsontext, refs};

#[cfg(test)]
mod testing;

// Only `cargo fuzz` builds this (`core/fuzz/`); `cargo xtask check` allows
// no other export.
#[cfg(fuzzing)]
pub mod fuzz;
