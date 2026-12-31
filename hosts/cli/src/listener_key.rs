//! The key this machine proves itself with to a device (decision 40,
//! `spec/api.md` §1): a P-256 key of its own, in `listener.key` in machine
//! state, which its user alone may read. The device listener ends TLS with
//! it, and the link that pairs a device carries its fingerprint
//! (`spec/cli.md` §5.1), so a device sends its secret to no one else.
//! Whoever needs the key first makes it: the listener as it starts, or the
//! core that adds a device.

use artidir_core::rpc::{SecretError, read_secret, write_secret};
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::server::NoServerSessionStorage;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The key's file in machine state.
const FILE: &str = "listener.key";

/// The most the file holds: a P-256 key as PKCS#8 is 138 bytes.
const FILE_MAX: u64 = 1024;

/// Where the key is kept in the machine-state folder `state`.
pub fn path(state: &Path) -> PathBuf {
    state.join(FILE)
}

/// The key, as read from its file.
pub struct ListenerKey {
    pair: EcdsaKeyPair,
    /// PKCS#8, as the file holds it.
    kept: Vec<u8>,
}

impl ListenerKey {
    /// The key in the file at `path`, made there when the file is absent.
    /// A file that is not its owner's alone, or holds anything else, is
    /// refused and left as it is: why, in words that name no path.
    pub fn at(path: &Path) -> Result<ListenerKey, String> {
        let read = || read_secret(path, FILE_MAX);
        let kept = match read() {
            Err(SecretError::Absent) => {
                let made = EcdsaKeyPair::generate_pkcs8(
                    &ECDSA_P256_SHA256_ASN1_SIGNING,
                    &SystemRandom::new(),
                )
                .map_err(|_| "the system gave no random bytes for the listener's key")?;
                match write_secret(path, made.as_ref()) {
                    // Another process made one meanwhile: that one is kept.
                    Ok(()) | Err(SecretError::Exists) => read(),
                    Err(error) => Err(error),
                }
            }
            read => read,
        };
        kept.map_err(|error| refusal(&error))
            .and_then(ListenerKey::of)
    }

    fn of(kept: Vec<u8>) -> Result<ListenerKey, String> {
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &kept, &SystemRandom::new())
            .map(|pair| ListenerKey { pair, kept })
            .map_err(|_| format!("{FILE} in machine state does not hold the listener's key"))
    }

    /// What names the key in a pairing link: the SHA-256, in lowercase hex,
    /// of the public key as an uncompressed point.
    pub fn fingerprint(&self) -> String {
        digest(&SHA256, self.pair.public_key().as_ref())
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// How the listener ends TLS with the key: TLS 1.3 alone, and each
    /// connection whole, never one resumed, so each proves the key anew.
    pub fn server(&self) -> Result<Arc<ServerConfig>, String> {
        let failed =
            |what: &dyn std::fmt::Display| format!("no TLS with the listener's key: {what}");
        // Deprecated for want of a post-quantum key exchange, which its
        // successor brings with a C library of its own to build: a device
        // comes over a network that is already private (decision 40).
        #[expect(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let certificate = CertificateDer::from(self.certificate().map_err(|e| failed(&e))?);
        let mut config = ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| failed(&e))?
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate],
                PrivatePkcs8KeyDer::from(self.kept.clone()).into(),
            )
            .map_err(|e| failed(&e))?;
        config.send_tls13_tickets = 0;
        config.session_storage = Arc::new(NoServerSessionStorage {});
        Ok(Arc::new(config))
    }

    /// The certificate TLS carries the public key in, signed by the key
    /// itself (RFC 5280). A device compares the key alone, so nothing else
    /// it says is read by anyone, and it is made anew at each start.
    fn certificate(&self) -> Result<Vec<u8>, &'static str> {
        const SEQUENCE: u8 = 0x30;
        const OID: u8 = 0x06;
        const BITS: u8 = 0x03;
        const INTEGER: u8 = 0x02;
        // id-ecPublicKey on prime256v1; ecdsa-with-SHA256; commonName.
        let algorithm = der(
            SEQUENCE,
            &[
                &der(OID, &[&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01]]),
                &der(OID, &[&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07]]),
            ],
        );
        let signed_with = der(
            SEQUENCE,
            &[&der(
                OID,
                &[&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02]],
            )],
        );
        let common_name = [
            &der(OID, &[&[0x55, 0x04, 0x03]])[..],
            &der(0x0c, &[b"artidir"]),
        ];
        let name = der(SEQUENCE, &[&der(0x31, &[&der(SEQUENCE, &common_name)])]);
        // From 2026 on, with no end: 99991231235959Z is "none" (§4.1.2.5).
        let valid = der(
            SEQUENCE,
            &[
                &der(0x17, &[b"260101000000Z"]),
                &der(0x18, &[b"99991231235959Z"]),
            ],
        );
        let public = der(BITS, &[&[0], self.pair.public_key().as_ref()]);
        let body = der(
            SEQUENCE,
            &[
                &der(0xa0, &[&der(INTEGER, &[&[2]])]),
                &der(INTEGER, &[&[1]]),
                &signed_with,
                &name,
                &valid,
                &name,
                &der(SEQUENCE, &[&algorithm, &public]),
            ],
        );
        let signature = self
            .pair
            .sign(&SystemRandom::new(), &body)
            .map_err(|_| "the system gave no random bytes to sign with")?;
        let signature = der(BITS, &[&[0], signature.as_ref()]);
        Ok(der(SEQUENCE, &[&body, &signed_with, &signature]))
    }
}

/// One DER value: `tag`, its length, and `parts` one after another. None
/// here is 64 KiB long.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let length: usize = parts.iter().map(|part| part.len()).sum();
    let [.., high, low] = length.to_be_bytes();
    let mut value = vec![tag];
    match length {
        0..=0x7f => value.push(low),
        0x80..=0xff => value.extend([0x81, low]),
        _ => value.extend([0x82, high, low]),
    }
    parts.iter().for_each(|part| value.extend_from_slice(part));
    value
}

/// Why the key's file is refused, and what helps.
fn refusal(error: &SecretError) -> String {
    let why = match error {
        SecretError::Link => "is a symbolic link".to_owned(),
        SecretError::NotRegular => "is not a regular file".to_owned(),
        SecretError::NotYours => "belongs to another user".to_owned(),
        SecretError::Shared => {
            "may be read or changed by others: make it yours alone with chmod 600".to_owned()
        }
        SecretError::Acl => {
            "has an access control list, which may let others read it: remove it with chmod -N"
                .to_owned()
        }
        SecretError::TooLarge => "does not hold the listener's key".to_owned(),
        SecretError::Absent | SecretError::Exists => "did not stay while it was read".to_owned(),
        SecretError::Io(kind) => format!("cannot be used: {}", std::io::Error::from(*kind)),
    };
    format!("{FILE} in machine state {why}")
}

#[cfg(test)]
// Test code: a failed expectation is the failure.
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Losing or replacing the key would refuse every paired device, and a
    /// key others may read proves nothing.
    #[test]
    fn the_key_stays_the_same_and_its_file_is_its_owners_alone() {
        let dir = std::env::temp_dir().join(format!("artidir-listener-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = path(&dir);
        let made = ListenerKey::at(&file).unwrap().fingerprint();
        assert_eq!(made.len(), 64, "{made}");
        assert_eq!(ListenerKey::at(&file).unwrap().fingerprint(), made);
        let mode = |bits| std::fs::set_permissions(&file, PermissionsExt::from_mode(bits)).unwrap();
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        mode(0o644);
        let shared = ListenerKey::at(&file)
            .err()
            .expect("a file others may read");
        assert!(shared.contains("by others"), "{shared}");
        mode(0o600);
        std::fs::write(&file, "not a key").unwrap();
        assert!(ListenerKey::at(&file).is_err(), "not a key");
        assert_eq!(std::fs::read(&file).unwrap(), b"not a key", "left as it is");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
