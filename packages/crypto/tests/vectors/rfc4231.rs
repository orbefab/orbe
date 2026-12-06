//! RFC 4231 §4.2–4.8, the HMAC-SHA256 test cases.

use orbe_crypto::hmac::HmacSha256;

use super::decode;

#[test]
fn hmac_sha256_matches_rfc_4231() {
    let long_key = [0xaa; 131];
    let cases: [(&[u8], &[u8], &str); 7] = [
        // Test Case 1
        (
            &[0x0b; 20],
            b"Hi There",
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
        ),
        // Test Case 2
        (
            b"Jefe",
            b"what do ya want for nothing?",
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
        ),
        // Test Case 3
        (
            &[0xaa; 20],
            &[0xdd; 50],
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
        ),
        // Test Case 4
        (
            &decode("0102030405060708090a0b0c0d0e0f10111213141516171819"),
            &[0xcd; 50],
            "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
        ),
        // Test Case 5 (RFC 4231 truncates to 128 bits = 16 bytes)
        (
            &[0x0c; 20],
            b"Test With Truncation",
            "a3b6167473100ee06e0c796c2955552b",
        ),
        // Test Case 6 (key larger than block size)
        (
            &long_key,
            b"Test Using Larger Than Block-Size Key - Hash Key First",
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
        ),
        // Test Case 7 (key and data larger than block size)
        (
            &long_key,
            b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.",
            "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
        ),
    ];

    for (i, (key, data, expected)) in cases.into_iter().enumerate() {
        let expected = decode(expected);
        let mut whole = HmacSha256::new(key);
        whole.update(data);
        let got = whole.finish();
        assert_eq!(
            &got[..expected.len()],
            expected.as_slice(),
            "test case {}",
            i + 1
        );

        // Streaming update must match one-shot.
        let mut mac = HmacSha256::new(key);
        let mid = data.len() / 2;
        mac.update(&data[..mid]);
        mac.update(&data[mid..]);
        assert_eq!(mac.finish(), got, "streaming test case {}", i + 1);
    }
}
