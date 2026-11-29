//! X25519 elliptic curve Diffie-Hellman key exchange (RFC 7748), served by `x25519-dalek`.

/// The Curve25519 base point u-coordinate (`u = 9`).
pub const BASEPOINT: [u8; 32] = x25519_dalek::X25519_BASEPOINT_BYTES;

/// Raw RFC 7748 §5 X25519 scalar multiplication `X25519(k, u)`.
///
/// Clamps `scalar` and masks bit 255 of `u_coord` per RFC 7748 §5. May return the all-zero
/// output for low-order input points; callers performing Diffie-Hellman key agreement should
/// use [`diffie_hellman`], which rejects the all-zero shared secret.
pub fn x25519(scalar: [u8; 32], u_coord: [u8; 32]) -> [u8; 32] {
    x25519_dalek::x25519(scalar, u_coord)
}

/// Derives the X25519 public key for `secret` (`X25519(secret, 9)`).
pub fn public_key(secret: [u8; 32]) -> [u8; 32] {
    x25519(secret, BASEPOINT)
}

/// Computes the X25519 shared secret from `secret` and `peer_public`.
///
/// Returns `None` if the result is the all-zero value (RFC 7748 §6.1 contributory check).
pub fn diffie_hellman(secret: [u8; 32], peer_public: [u8; 32]) -> Option<[u8; 32]> {
    let shared = x25519(secret, peer_public);
    let mut nonzero = 0u8;
    for b in shared {
        nonzero |= b;
    }
    (nonzero != 0).then_some(shared)
}
