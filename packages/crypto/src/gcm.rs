//! AES-128-GCM authenticated encryption (NIST SP 800-38D).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce};

/// Authentication tag length in bytes (128 bits).
pub const TAG_LEN: usize = 16;

/// Encrypts `plaintext` under 128-bit `key` and 96-bit `nonce`, authenticating `aad`.
/// Returns `ciphertext || tag` (with the 16-byte authentication tag appended).
pub fn seal(key: &[u8; 16], nonce: &[u8; 12], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let cipher = Aes128Gcm::new(key.into());
    cipher
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("AES-128-GCM encryption succeeds for in-memory payloads")
}

/// Decrypts and authenticates `sealed` (`ciphertext || 16-byte tag`) under 128-bit `key`,
/// 96-bit `nonce`, and `aad`. Returns `None` when `sealed` is shorter than 16 bytes or tag
/// verification fails.
pub fn open(key: &[u8; 16], nonce: &[u8; 12], aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < TAG_LEN {
        return None;
    }
    let cipher = Aes128Gcm::new(key.into());
    cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad })
        .ok()
}
