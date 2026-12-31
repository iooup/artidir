//! Patterns and rels from arbitrary bytes (`spec/format.md` §5–6).

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| artidir_core::fuzz::pattern_match(data));
