//! RFC 8017 §8.2 (RSASSA-PKCS1-v1_5 with SHA-256) known-answer test vector from
//! RFC 7515 Appendix A.2 (RSA-2048 RS256).

use orbe_crypto::rsa::{RsaPrivateKey, RsaPublicKey};

use super::decode;

#[test]
fn rsassa_pkcs1v15_sha256_matches_rfc_7515_appendix_a2() {
    let n = decode(
        "a1f8160ae2e3c9b465ce8d2d656263362b927dbe29e1f02477fc1625cc90a136\
         e38bd93497c5b6ea63dd7711e67c7429f956b0fb8a8f089adc4b69893cc1333f\
         53edd019b87784252fec914fe4857769594bea4280d32c0f55bf62944f130396\
         bc6e9bdf6ebdd2bda3678eeca0c668f701b38dbffb38c8342ce2fe6d27fade4a\
         5a4874979dd4b9cf9adec4c75b05852c2c0f5ef8a5c1750392f944e8ed64c110\
         c6b647609aa4783aeb9c6c9ad755313050638b83665c6f6f7a82a396702a1f64\
         1b82d3ebf2392219491fb686872c5716f50af8358d9a8b9d17c340728f7f87d8\
         9a18d8fcab67ad84590c2ecf759339363c07034d6f606f9e21e05456cae5e9a1",
    );
    let e = decode("010001");
    let d = decode(
        "12ae71a469cd0a2bc37e526c4500571f1d61751d64e949707b62590f9d0ba57c\
         963c401e3fcf2f2cd3bdec88e503bfc6439b0b28c82f7d3797671f5213eed8c1\
         5a25d8d5cea0025ee3ab2e8b7f79216fc63bea562753b40644c6a15127d9b295\
         4540a0bbe1a30556982d4e9fde5f6425f14d4b713441b55dc73b9b4aedcc92ac\
         e3927e37f57d0cfd5e7581fa512c8f4961a9eb0b80f8a80746728a55ff46471f\
         3425063b9d53642f5ede1e84d613081afa5c22d051285bd63b943b565d898a05\
         685413e53c3c6c6525ff1fe34e3ddc70f0d56450fda48ba12e104e9deb9fb818\
         81e1c4bdf25d9247f450c865927968e77334f4414f75a750e139546e3a8a739d",
    );
    let message = b"eyJhbGciOiJSUzI1NiJ9.\
eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ";
    let expected_sig = decode(
        "702e218943e88fd11eb5d82dbf7845f34106ae1b81fff7731116add1717d8365\
         6d420afd3c96eedd73a2663e5166687b000b87226e0187ed1073f945e582adfc\
         ef16d85a798ee8c66ddb3db8975b17d09402beedd5d9d97007108db28160d5f8\
         040ca7445762b81fbe7ff9d92e0ae76f24f25b33bbe6f44ae61eb1040acb2004\
         4d3ef9128ed40130795bd4bd3b41eecad066ab651981fde48df77f372dc38b9f\
         afdd3befb18b5da3cc3c2eb02f9e3a41d612caad15911273a05f23b9e838faaf\
         849d698429ef5a1e88798236c3d40e604522a544c8f27a7a2db80663d16cf7ca\
         ea56de405cb2215a45b2c25566b55ac1a748a070dfc8a32a469543d019eefb47",
    );

    let priv_key = RsaPrivateKey::from_be_bytes(&n, &d).expect("valid RSA-2048 private key");
    let pub_key = RsaPublicKey::from_be_bytes(&n, &e).expect("valid RSA-2048 public key");

    let sig = priv_key.sign_pkcs1v15_sha256(message);
    assert_eq!(sig, expected_sig);
    assert!(pub_key.verify_pkcs1v15_sha256(message, &sig));

    // Modified signature or message must be rejected.
    let mut bad_sig = sig.clone();
    bad_sig[0] ^= 0x01;
    assert!(!pub_key.verify_pkcs1v15_sha256(message, &bad_sig));
    assert!(!pub_key.verify_pkcs1v15_sha256(b"wrong message", &sig));
    // Signature >= n must be rejected per RFC 8017 §8.2.2.
    assert!(!pub_key.verify_pkcs1v15_sha256(message, &n));
    // Wrong-length signature must be rejected.
    assert!(!pub_key.verify_pkcs1v15_sha256(message, &sig[..255]));
}
