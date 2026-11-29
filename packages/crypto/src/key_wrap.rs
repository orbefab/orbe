//! AES key wrap (RFC 3394 §2.2), from the `aes-kw` crate, which carries the GTK in the third
//! message of the WPA2 4-way handshake.

use aes_kw::{KekAes128, KekAes192, KekAes256};

/// Runs `$body` with `$k` bound to the KEK `$kek`, a 16-, 24- or 32-byte key.
macro_rules! with_kek {
    ($kek:expr, |$k:ident| $body:expr) => {
        match $kek.len() {
            16 => {
                let $k = KekAes128::try_from($kek).expect("a 128-bit KEK");
                $body
            }
            24 => {
                let $k = KekAes192::try_from($kek).expect("a 192-bit KEK");
                $body
            }
            32 => {
                let $k = KekAes256::try_from($kek).expect("a 256-bit KEK");
                $body
            }
            n => panic!("AES key wrap under a KEK of {n} bytes"),
        }
    };
}

/// Wraps `plaintext` under `kek`: 8 bytes longer. `None` unless `plaintext` is two or more
/// 64-bit blocks.
///
/// # Panics
///
/// When `kek` is not 16, 24 or 32 bytes.
pub fn wrap(kek: &[u8], plaintext: &[u8]) -> Option<Vec<u8>> {
    blocks(plaintext)?;
    let mut out = vec![0; plaintext.len() + 8];
    with_kek!(kek, |k| k.wrap(plaintext, &mut out)).ok()?;
    Some(out)
}

/// Unwraps `ciphertext` under `kek`. `None` unless it is three or more 64-bit blocks and its
/// integrity check holds.
///
/// # Panics
///
/// When `kek` is not 16, 24 or 32 bytes.
pub fn unwrap(kek: &[u8], ciphertext: &[u8]) -> Option<Vec<u8>> {
    let n = blocks(ciphertext.get(8..)?)?;
    let mut out = vec![0; 8 * n];
    with_kek!(kek, |k| k.unwrap(ciphertext, &mut out)).ok()?;
    Some(out)
}

/// The number of 64-bit blocks in `data`, when it is a whole number of them and at least two.
/// RFC 3394 wraps no fewer than two; the crate would take one.
fn blocks(data: &[u8]) -> Option<usize> {
    (data.len().is_multiple_of(8) && data.len() >= 16).then_some(data.len() / 8)
}
