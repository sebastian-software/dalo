//! SHA-256 encoding and framing shared by persisted Dalo digests.

use sha2::{Digest, Sha256};

/// SHA-256 over the domain tag, a newline and the body, as 64 lowercase hex
/// characters.
pub(crate) fn tagged_sha256(tag: &str, body: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(tag.as_bytes());
    hasher.update(b"\n");
    hasher.update(body.as_bytes());
    hex(&hasher.finalize())
}

/// Lowercase hex of a byte slice.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}

/// Frame a binary field with its little-endian length.
pub(crate) fn hash_framed(hasher: &mut Sha256, bytes: &[u8]) {
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}
