//! `artidir-run`: the companion that starts the agents the user enabled
//! on this machine, and runs only what they enabled
//! ([decision 51](../../docs/decisions.md#51-the-companion)).
//!
//! It is a program of its own: of the workspace's other crates it links
//! only `artidir-base`, the code the core shares that grants nothing, and
//! `artidir-fs`, the secure roots it opens an agent's folder through
//! ([decision 56](../../docs/decisions.md#56-shared-crates)),
//! and it reads the workspace only through the `artidir` command's
//! reports. Every place it touches and the time are given to it as
//! values; only `main.rs` reads them from the environment.

pub mod artidir;
pub mod card;
pub mod commands;
pub mod digest;
pub mod install;
pub mod kept;
pub mod list;
pub mod place;
pub mod record;
pub mod service;
pub mod state;
pub mod taking;
