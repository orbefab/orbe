//! PBKDF2 with HMAC-SHA1 (RFC 8018 §5.2), which WPA2-PSK runs over the passphrase and the SSID
//! with 4096 iterations to make the 256-bit PSK.

use sha1::Sha1;

/// Fills `out` with the key PBKDF2-HMAC-SHA1 derives from `password` and `salt`.
///
/// # Panics
///
/// When `iterations` is 0.
pub fn pbkdf2_sha1(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    // The crate treats 0 iterations as 1; RFC 8018 takes at least one.
    assert!(iterations > 0, "PBKDF2 takes at least one iteration");
    pbkdf2::pbkdf2_hmac::<Sha1>(password, salt, iterations, out);
}
