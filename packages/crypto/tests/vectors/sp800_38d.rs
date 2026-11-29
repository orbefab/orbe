//! NIST SP 800-38D / McGrew & Viega AES-128-GCM 96-bit IV known-answer test vectors
//! (Test Cases 1 through 4).

use orbe_crypto::gcm::{open, seal};

use super::{decode, decode12, decode16};

#[test]
fn aes128_gcm_matches_nist_sp800_38d() {
    let cases = [
        // Test Case 1: empty plaintext, empty AAD
        (
            "00000000000000000000000000000000",
            "000000000000000000000000",
            "",
            "",
            "",
            "58e2fccefa7e3061367f1d57a4e7455a",
        ),
        // Test Case 2: 16-byte zero plaintext, empty AAD
        (
            "00000000000000000000000000000000",
            "000000000000000000000000",
            "",
            "00000000000000000000000000000000",
            "0388dace60b6a392f328c2b971b2fe78",
            "ab6e47d42cec13bdf53a67b21257bddf",
        ),
        // Test Case 3: 64-byte plaintext, empty AAD
        (
            "feffe9928665731c6d6a8f9467308308",
            "cafebabefacedbaddecaf888",
            "",
            "d9313225f88406e5a55909c5aff5269a\
             86a7a9531534f7da2e4c303d8a318a72\
             1c3c0c95956809532fcf0e2449a6b525\
             b16aedf5aa0de657ba637b391aafd255",
            "42831ec2217774244b7221b784d0d49c\
             e3aa212f2c02a4e035c17e2329aca12e\
             21d514b25466931c7d8f6a5aac84aa05\
             1ba30b396a0aac973d58e091473f5985",
            "4d5c2af327cd64a62cf35abd2ba6fab4",
        ),
        // Test Case 4: 60-byte plaintext, 20-byte AAD
        (
            "feffe9928665731c6d6a8f9467308308",
            "cafebabefacedbaddecaf888",
            "feedfacedeadbeeffeedfacedeadbeefabaddad2",
            "d9313225f88406e5a55909c5aff5269a\
             86a7a9531534f7da2e4c303d8a318a72\
             1c3c0c95956809532fcf0e2449a6b525\
             b16aedf5aa0de657ba637b39",
            "42831ec2217774244b7221b784d0d49c\
             e3aa212f2c02a4e035c17e2329aca12e\
             21d514b25466931c7d8f6a5aac84aa05\
             1ba30b396a0aac973d58e091",
            "5bc94fbc3221a5db94fae95ae7121a47",
        ),
    ];

    for (i, (key, iv, aad, pt, ct, tag)) in cases.into_iter().enumerate() {
        let key = decode16(key);
        let iv = decode12(iv);
        let aad = decode(aad);
        let pt = decode(pt);
        let mut expected = decode(ct);
        expected.extend_from_slice(&decode(tag));

        let sealed = seal(&key, &iv, &aad, &pt);
        assert_eq!(sealed, expected, "seal test case {}", i + 1);

        let opened = open(&key, &iv, &aad, &sealed);
        assert_eq!(
            opened.as_deref(),
            Some(pt.as_slice()),
            "open test case {}",
            i + 1
        );

        // Tampering any byte of ciphertext+tag must fail authentication.
        let mut tampered = sealed.clone();
        tampered[0] ^= 0x01;
        assert_eq!(
            open(&key, &iv, &aad, &tampered),
            None,
            "tamper byte 0 case {}",
            i + 1
        );
        let mut tampered_tag = sealed.clone();
        *tampered_tag.last_mut().unwrap() ^= 0x80;
        assert_eq!(
            open(&key, &iv, &aad, &tampered_tag),
            None,
            "tamper tag case {}",
            i + 1
        );

        // Wrong AAD must fail authentication.
        let mut bad_aad = aad.clone();
        bad_aad.push(0x00);
        assert_eq!(
            open(&key, &iv, &bad_aad, &sealed),
            None,
            "bad aad case {}",
            i + 1
        );
    }

    // Inputs shorter than the 16-byte tag must return None.
    let key = [0u8; 16];
    let iv = [0u8; 12];
    assert_eq!(open(&key, &iv, &[], &[]), None);
    assert_eq!(open(&key, &iv, &[], &[0u8; 15]), None);
}
