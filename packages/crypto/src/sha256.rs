//! SHA-256 (FIPS 180-4 §6.2), backed by the workspace `sha2` crate.

use sha2::Digest;

/// SHA-256 digest of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    sha2::Sha256::digest(data).into()
}
