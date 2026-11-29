//! Pseudorandom functions:
//! - The IEEE 802.11 PRF (IEEE 802.11-2020 §12.7.1.2), which derives the PTK from the PMK, the
//!   two addresses and the two nonces.
//! - The TLS 1.2 SHA-256 PRF (RFC 5246 §5), `P_SHA256(secret, label || seed)`.

use crate::hmac::{HmacSha1, HmacSha256};

/// Fills `out` with `PRF(key, label, data, 8 * out.len())`: the HMAC-SHA1 of
/// `label || 0 || data || i` for `i` from 0, concatenated and cut to length.
///
/// # Panics
///
/// When `out` is longer than 255 HMAC-SHA1 blocks, 5100 bytes.
pub fn prf(key: &[u8], label: &[u8], data: &[u8], out: &mut [u8]) {
    assert!(out.len() <= 255 * 20, "the PRF counter is one byte");
    let keyed = HmacSha1::new(key);
    for (i, chunk) in out.chunks_mut(20).enumerate() {
        let i = u8::try_from(i).expect("the PRF counter is one byte");
        let mut mac = keyed.clone();
        mac.update(label);
        mac.update(&[0]);
        mac.update(data);
        mac.update(&[i]);
        chunk.copy_from_slice(&mac.finish()[..chunk.len()]);
    }
}

/// Fills `out` with the TLS 1.2 PRF using SHA-256 (RFC 5246 §5):
/// `P_SHA256(secret, label || seed)`.
pub fn tls12_prf_sha256(secret: &[u8], label: &[u8], seed: &[u8], out: &mut [u8]) {
    if out.is_empty() {
        return;
    }
    let keyed = HmacSha256::new(secret);

    // A(1) = HMAC-SHA256(secret, label || seed)
    let mut a_mac = keyed.clone();
    a_mac.update(label);
    a_mac.update(seed);
    let mut a = a_mac.finish();

    let mut chunks = out.chunks_mut(32).peekable();
    while let Some(chunk) = chunks.next() {
        let mut mac = keyed.clone();
        mac.update(&a);
        mac.update(label);
        mac.update(seed);
        let block = mac.finish();
        chunk.copy_from_slice(&block[..chunk.len()]);

        if chunks.peek().is_some() {
            let mut next_a = keyed.clone();
            next_a.update(&a);
            a = next_a.finish();
        }
    }
}
