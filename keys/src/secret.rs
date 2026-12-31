//! Bytes that hold a key, or may: the key itself, the configuration that
//! carries it to `curl`, `curl`'s answer until it is checked for the key's
//! text, and each program's error output. The words shown of that output
//! have the key taken out where the key is at hand, at `add` and `send`;
//! where it is not, as when a store has not yet given it, they are the
//! tool's last line as it wrote it.
//! The type has no `Debug` and no `Display`, so no message, report, or
//! panic can print one, and its bytes are cleared when it is dropped and
//! when it moves to more room.
//!
//! What it holds is in this process's memory alone. A copy the system
//! makes, such as a pipe's buffer or a page written to swap, is not one of
//! its bytes; a core of the process is refused apart, in `process`.

/// Bytes that hold a key, or may.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }

    /// Room for `capacity` bytes, so the bytes are not moved until they
    /// grow past it.
    pub fn with_capacity(capacity: usize) -> Secret {
        Secret(Vec::with_capacity(capacity))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The text of `bytes`, each run of bytes that is not UTF-8 shown as
    /// U+FFFD, in room made for it first, so it is never moved.
    pub fn text_of(bytes: &[u8]) -> Secret {
        let mut text = Secret::with_capacity(bytes.len().saturating_mul(3));
        for chunk in bytes.utf8_chunks() {
            text.extend(chunk.valid().as_bytes());
            if !chunk.invalid().is_empty() {
                text.extend("\u{fffd}".as_bytes());
            }
        }
        text
    }

    /// The room it has: more only once it moved.
    #[cfg(test)]
    pub fn room(&self) -> usize {
        self.0.capacity()
    }

    /// The bytes as text: empty when they are not UTF-8.
    pub fn as_text(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Adds `bytes`. Past its room it moves to more, and clears where it
    /// was, so no copy is left for the allocator to hand out.
    pub fn extend(&mut self, bytes: &[u8]) {
        let needed = self.0.len().saturating_add(bytes.len());
        if needed > self.0.capacity() {
            let mut grown = Vec::with_capacity(needed.max(self.0.capacity().saturating_mul(2)));
            grown.extend_from_slice(&self.0);
            drop(Secret(std::mem::replace(&mut self.0, grown)));
        }
        self.0.extend_from_slice(bytes);
    }

    /// Drops the last byte when it is `byte`.
    pub fn strip_last(&mut self, byte: u8) {
        if self.0.last() == Some(&byte) {
            if let Some(last) = self.0.last_mut() {
                *last = 0;
            }
            self.0.pop();
        }
    }

    /// Whether `haystack` holds these bytes anywhere. An empty secret is
    /// held nowhere.
    pub fn is_in(&self, haystack: &[u8]) -> bool {
        !self.0.is_empty()
            && haystack
                .windows(self.0.len())
                .any(|w| w == self.0.as_slice())
    }

    /// `text` with each occurrence of these bytes replaced by `…`.
    pub fn scrub(&self, text: &str) -> String {
        match std::str::from_utf8(&self.0) {
            Ok(key) if !key.is_empty() => text.replace(key, "…"),
            _ => text.to_owned(),
        }
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for byte in self.0.iter_mut() {
            *byte = 0;
        }
        std::hint::black_box(&self.0);
    }
}
