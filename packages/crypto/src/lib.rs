//! The cryptography the chip models and the virtual network share: AES and its block modes,
//! CCM, the CCMP additional authenticated data, AES-128-GCM, AES key wrap, SHA-1, SHA-256,
//! HMAC-SHA1, HMAC-SHA256, PBKDF2-HMAC-SHA1, the IEEE 802.11 PRF, the TLS 1.2 SHA-256 PRF,
//! X25519, and RSA Montgomery arithmetic with RSASSA-PKCS1-v1_5 SHA-256.
//!
//! Each primitive is checked against the known-answer vectors of the standard that defines it,
//! in `tests/vectors`.

pub mod aes;
pub mod ccm;
pub mod ccmp;
pub mod gcm;
pub mod hmac;
pub mod key_wrap;
pub mod pbkdf2;
pub mod prf;
pub mod rsa;
pub mod sha1;
pub mod sha256;
pub mod x25519;
