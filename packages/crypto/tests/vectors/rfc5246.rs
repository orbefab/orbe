//! RFC 5246 §5 TLS 1.2 PRF (SHA-256) known-answer test vector.
//!
//! Standard published TLS 1.2 P_SHA256 vector from the IETF TLS working group
//! (used by OpenSSL, Go `crypto/tls`, and mbedTLS).

use orbe_crypto::prf::tls12_prf_sha256;

use super::decode;

#[test]
fn tls12_prf_sha256_matches_published_vector() {
    let secret = decode("9bbe436ba940f017b17652849a71db35");
    let label = b"test label";
    let seed = decode("a0ba9f936cda311827a6f796ffd5198c");
    let expected = decode(
        "e3f229ba727be17b8d122620557cd453c2aab21d07c3d495329b52d4e61edb5a\
         6b301791e90d35c9c9a46b4e14baf9af0fa022f7077def17abfd3797c0564bab\
         4fbc91666e9def9b97fce34f796789baa48082d122ee42c5a72e5a5110fff701\
         87347b66",
    );

    let mut out = [0u8; 100];
    tls12_prf_sha256(&secret, label, &seed, &mut out);
    assert_eq!(out.as_slice(), expected.as_slice());

    // Prefix outputs (including 0, 12 for verify_data, 32, 48 for master_secret) must match.
    for len in [0, 1, 12, 31, 32, 33, 48, 64, 99] {
        let mut short = vec![0u8; len];
        tls12_prf_sha256(&secret, label, &seed, &mut short);
        assert_eq!(short.as_slice(), &expected[..len], "prefix len {len}");
    }
}
