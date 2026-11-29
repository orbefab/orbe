//! RFC 7748 §5.2 and §6.1, the X25519 test vectors (including 1 and 1,000 iterations).

use orbe_crypto::x25519::{BASEPOINT, diffie_hellman, public_key, x25519};

use super::decode32;

#[test]
fn x25519_matches_rfc_7748_section_5_2() {
    // Test vector 1
    let scalar1 = decode32("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4");
    let u1 = decode32("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c");
    let expected1 = decode32("c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552");
    assert_eq!(x25519(scalar1, u1), expected1);

    // Bit 255 of u must be ignored per RFC 7748 §5.
    let mut u1_high_bit = u1;
    u1_high_bit[31] |= 0x80;
    assert_eq!(x25519(scalar1, u1_high_bit), expected1);

    // Test vector 2
    let scalar2 = decode32("4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d");
    let u2 = decode32("e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493");
    let expected2 = decode32("95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957");
    assert_eq!(x25519(scalar2, u2), expected2);
}

#[test]
fn x25519_matches_rfc_7748_iterated_vectors() {
    let mut k = BASEPOINT;
    let mut u = BASEPOINT;

    for iter in 1..=1000 {
        let next_k = x25519(k, u);
        u = k;
        k = next_k;

        if iter == 1 {
            assert_eq!(
                k,
                decode32("422c8e7a6227d7bca1350b3e2bb7279f7897b87bb6854b783c60e80311ae3079"),
                "after 1 iteration"
            );
        } else if iter == 1000 {
            assert_eq!(
                k,
                decode32("684cf59ba83309552800ef566f2f4d3c1c3887c49360e3875f2eb94d99532c51"),
                "after 1000 iterations"
            );
        }
    }
}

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
