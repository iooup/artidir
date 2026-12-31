//! The names the format writes in a fixed grammar, which the core and a
//! companion check alike: the id an outbox file, a run, and a key share,
//! and a host as a manifest's `network` writes one.

/// The grammar of an outbox file's id (`spec/format.md` §3.5),
/// `^[a-z0-9][a-z0-9-]{0,63}$`: a run's id (`spec/refs-and-storage.md`
/// §8) and a key's name have it too.
pub fn is_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes
            .first()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// A host as a manifest's `network` writes one (`spec/format.md` §4, and
/// `schemas/arti.v2.schema.json`): lowercase labels of letters, digits,
/// and inner hyphens, at least two of them, the last starting with a
/// letter; no scheme, port, path, or wildcard.
pub fn is_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let label_ok = |label: &str| {
        let bytes = label.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 63
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            && bytes.first() != Some(&b'-')
            && bytes.last() != Some(&b'-')
    };
    let Some((last, rest)) = labels.split_last() else {
        return false;
    };
    !rest.is_empty()
        && rest.iter().all(|label| label_ok(label))
        && label_ok(last)
        && last.len() >= 2
        && last.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_an_outbox_id() {
        for good in ["mail", "a", "0", "my-key-2", "20261219t101500-3f9a0c1e"] {
            assert!(is_name(good), "{good}");
        }
        assert!(is_name(&"k".repeat(64)));
        for bad in [
            "", "-a", "Mail", "a_b", "a.b", "a@b", "a b", "ä", "a\n", "a/b",
        ] {
            assert!(!is_name(bad), "{bad}");
        }
        assert!(!is_name(&"k".repeat(65)));
    }

    #[test]
    fn a_host_is_as_a_manifest_s_network_writes_one() {
        for good in [
            "api.example.com",
            "a.co",
            "a.bc",
            "x-1.example.org",
            "1.example.io",
            "xn--bcher-kva.example",
        ] {
            assert!(is_host(good), "{good}");
        }
        for bad in [
            "",
            "localhost",
            "example",
            "API.example.com",
            "*.example.com",
            "api.example.com:443",
            "https://api.example.com",
            "api.example.com/",
            "api.example.com/x",
            "127.0.0.1",
            "[::1]",
            "-a.example",
            "a-.example",
            "a..example",
            ".example.com",
            "example.com.",
            "a.c",
            "a.1x",
            "example.1com",
            "user@api.example.com",
            "a b.example",
        ] {
            assert!(!is_host(bad), "{bad}");
        }
        assert!(!is_host(&format!("{}.com", "a".repeat(64))));
        assert!(is_host(&format!("{}.com", "a".repeat(63))));
        let long = vec!["a".repeat(63); 4].join(".");
        assert!(!is_host(&format!("{long}.com")), "past 253 bytes");
    }
}
