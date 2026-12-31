//! `artidir-base`: the code the core and its companion programs share
//! ([decision 56](../../docs/decisions.md#56-shared-crates)).
//!
//! It decides no authority. It parses, formats, and bounds what the
//! format names; who may read or write what is the core's policy, and
//! the companions' own decisions. It holds no write in a source, no
//! principal, no RPC, no machine state, and no history, and reads no
//! file, starts no program, and reads no environment. `cargo xtask check`
//! holds what it links and what may link it.

pub mod base64;
pub mod card;
pub mod duration;
pub mod grammar;
pub mod jsontext;
pub mod limits;
pub mod refs;
pub mod text;
pub mod time;
