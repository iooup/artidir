//! `artidir-keys`: sends one request with a key the user named, to the one
//! host the key is bound to, and gives back the answer
//! ([decision 53](../../docs/decisions.md#53-keys)).
//!
//! It is a program of its own: it links no crate of the workspace but
//! `artidir-base`, the code the core shares that grants nothing
//! ([decision 56](../../docs/decisions.md#56-shared-crates)),
//! and no network code. It starts the system's `curl` for a request and the
//! system's own tool for a keychain, each by the absolute path in
//! [`program`], never by a search of `PATH` and never by a path it was
//! given. Every place it touches is given to it as a value; only `main.rs`
//! reads the environment, and it reads no program's path there.

mod bindings;
pub mod commands;
pub mod context;
mod curl;
mod folder;
mod grammar;
mod limits;
mod log;
pub mod problem;
mod process;
pub mod program;
mod secret;
mod store;
mod terminal;
mod text;

#[cfg(test)]
mod tests;
