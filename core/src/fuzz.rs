//! Entry points for the fuzz targets in `core/fuzz/`. Compiled only under
//! `cargo fuzz` (`--cfg fuzzing`), so in every other build the crate still
//! exports only `rpc`, the API types, `limits`, and `report`.

/// Parses arbitrary bytes as a Ref and checks what a valid Ref guarantees
/// (`crate::refs::check`).
pub fn ref_parse(data: &[u8]) {
    if let Ok(text) = std::str::from_utf8(data) {
        crate::refs::check::any_text(text);
    }
}

/// Parses a pattern and matches it against a rel, both from arbitrary
/// bytes (`crate::scope::check`).
pub fn pattern_match(data: &[u8]) {
    if let Ok(text) = std::str::from_utf8(data) {
        crate::scope::check::pattern_and_rel(text);
    }
}

/// Parses arbitrary bytes as a manifest (`crate::manifest::check`).
pub fn manifest_parse(data: &[u8]) {
    crate::manifest::check::any_bytes(data);
}
