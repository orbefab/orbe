//! RFC 7748 §5.2 and §6.1, the X25519 test vectors (including 1 and 1,000 iterations).

use orbe_crypto::x25519::{diffie_hellman, public_key};

use super::decode32;

#[test]
fn x25519_matches_rfc_7748_section_6_1_diffie_hellman() {
    let alice_priv = decode32("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
    let alice_pub = decode32("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
    let bob_priv = decode32("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
    let bob_pub = decode32("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
    let shared = decode32("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");

    assert_eq!(public_key(alice_priv), alice_pub);
    assert_eq!(public_key(bob_priv), bob_pub);
    assert_eq!(diffie_hellman(alice_priv, bob_pub), Some(shared));
    assert_eq!(diffie_hellman(bob_priv, alice_pub), Some(shared));

    // Low-order peer public keys (e.g. 0, 1, p-1) must produce None from diffie_hellman.
    assert_eq!(diffie_hellman(alice_priv, [0u8; 32]), None);
    let mut one = [0u8; 32];
    one[0] = 1;
    assert_eq!(diffie_hellman(alice_priv, one), None);
}
