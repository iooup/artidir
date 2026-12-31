//! Refs, source ids, and rels from arbitrary bytes
//! (`spec/refs-and-storage.md` §1–2, `spec/format.md` §5).

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| artidir_core::fuzz::ref_parse(data));
