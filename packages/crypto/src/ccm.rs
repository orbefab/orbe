//! CCM, counter mode with CBC-MAC (RFC 3610), from the `ccm` crate, over AES-128 with a 13-byte
//! nonce. CCMP is that with an 8-byte MIC (IEEE 802.11-2020 §12.5.3).

use aes::Aes128;
use ccm::aead::generic_array::{ArrayLength, GenericArray};
use ccm::aead::{Aead, Payload};
use ccm::consts::{U4, U6, U8, U10, U12, U13, U14, U16};
use ccm::{Ccm, TagSize};

use crate::aes::AesKey;

/// The nonce length, which leaves a 2-byte length field (L = 2 in RFC 3610 §2).
const NONCE: usize = 13;

/// Runs `$f::<M>($args)` with `M` the tag size `$tag_len`.
macro_rules! by_tag_len {
    ($tag_len:expr, $f:ident($($arg:expr),*)) => {
        match $tag_len {
            4 => $f::<U4>($($arg),*),
            6 => $f::<U6>($($arg),*),
            8 => $f::<U8>($($arg),*),
            10 => $f::<U10>($($arg),*),
            12 => $f::<U12>($($arg),*),
            14 => $f::<U14>($($arg),*),
            16 => $f::<U16>($($arg),*),
            n => panic!("CCM tag of {n} bytes"),
        }
    };
}

/// Encrypts `plaintext` under `key` and authenticates it with `aad`: the ciphertext, then a
/// `tag_len`-byte tag.
///
/// # Panics
///
/// When `key` is not a 128-bit key, `nonce` is not 13 bytes, `tag_len` is not an even number
/// from 4 to 16, or `plaintext` is 64 KiB or longer.
pub fn seal(key: &AesKey, nonce: &[u8], aad: &[u8], plaintext: &[u8], tag_len: usize) -> Vec<u8> {
    let payload = Payload {
        msg: plaintext,
        aad,
    };
    by_tag_len!(tag_len, seal_with(key, nonce, payload))
        .expect("CCM message too long for its nonce")
}

/// Decrypts and checks what [`seal`] made. `None` when `sealed` is shorter than its tag, too long
/// for the nonce, or fails its check.
///
/// # Panics
///
/// When `key`, `nonce` or `tag_len` is out of range, as for [`seal`].
pub fn open(
    key: &AesKey,
    nonce: &[u8],
    aad: &[u8],
    sealed: &[u8],
    tag_len: usize,
) -> Option<Vec<u8>> {
    let payload = Payload { msg: sealed, aad };
    by_tag_len!(tag_len, open_with(key, nonce, payload)).ok()
}

fn seal_with<M: ArrayLength<u8> + TagSize>(
    key: &AesKey,
    nonce: &[u8],
    payload: Payload<'_, '_>,
) -> Result<Vec<u8>, ccm::Error> {
    cipher::<M>(key).encrypt(nonce_of(nonce), payload)
}

fn open_with<M: ArrayLength<u8> + TagSize>(
    key: &AesKey,
    nonce: &[u8],
    payload: Payload<'_, '_>,
) -> Result<Vec<u8>, ccm::Error> {
    cipher::<M>(key).decrypt(nonce_of(nonce), payload)
}

fn cipher<M: ArrayLength<u8> + TagSize>(key: &AesKey) -> Ccm<Aes128, M, U13> {
    Ccm::from(key.aes128().expect("CCM over AES-128").clone())
}

fn nonce_of(nonce: &[u8]) -> &GenericArray<u8, U13> {
    assert_eq!(nonce.len(), NONCE, "CCM nonce of {} bytes", nonce.len());
    GenericArray::from_slice(nonce)
}
