//! Manifests from arbitrary bytes (`spec/format.md` §3, §7).

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| artidir_core::fuzz::manifest_parse(data));
