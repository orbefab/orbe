//! Chip-agnostic SHA-2 compression functions and initial hash values per FIPS 180-4.
//!
//! Supports SHA-224, SHA-256, SHA-384, SHA-512, SHA-512/224, SHA-512/256 and SHA-512/t, which
//! delegate block compression to `sha2`'s `compress256` and `compress512`. SHA-1 is
//! `orbe_crypto::sha1`.

use sha2::digest::generic_array::GenericArray;
use sha2::{compress256, compress512};

/// Initial hash value for SHA-224 (FIPS 180-4 §5.3.2).
pub(crate) const SHA224_IV: [u32; 8] = [
    0xc105_9ed8,
    0x367c_d507,
    0x3070_dd17,
    0xf70e_5939,
    0xffc0_0b31,
    0x6858_1511,
    0x64f9_8fa7,
    0xbefa_4fa4,
];

/// Initial hash value for SHA-256 (FIPS 180-4 §5.3.3).
pub(crate) const SHA256_IV: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

/// Initial hash value for SHA-384 (FIPS 180-4 §5.3.4).
pub(crate) const SHA384_IV: [u64; 8] = [
    0xcbbb_9d5d_c105_9ed8,
    0x629a_292a_367c_d507,
    0x9159_015a_3070_dd17,
    0x152f_ecd8_f70e_5939,
    0x6733_2667_ffc0_0b31,
    0x8eb4_4a87_6858_1511,
    0xdb0c_2e0d_64f9_8fa7,
    0x47b5_481d_befa_4fa4,
];

/// Initial hash value for SHA-512 (FIPS 180-4 §5.3.5).
pub(crate) const SHA512_IV: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];

/// Initial hash value for SHA-512/224 (FIPS 180-4 §5.3.6.1).
pub(crate) const SHA512_224_IV: [u64; 8] = [
    0x8c3d_37c8_1954_4da2,
    0x73e1_9966_89dc_d4d6,
    0x1dfa_b7ae_32ff_9c82,
    0x679d_d514_582f_9fcf,
    0x0f6d_2b69_7bd4_4da8,
    0x77e3_6f73_04c4_8942,
    0x3f9d_85a8_6a1d_36c8,
    0x1112_e6ad_91d6_92a1,
];

/// Initial hash value for SHA-512/256 (FIPS 180-4 §5.3.6.2).
pub(crate) const SHA512_256_IV: [u64; 8] = [
    0x2231_2194_fc2b_f72c,
    0x9f55_5fa3_c84c_64c2,
    0x2393_b86b_6f53_b151,
    0x9638_7719_5940_eabd,
    0x9628_3ee2_a88e_ffe3,
    0xbe5e_1e25_5386_3992,
    0x2b01_99fc_2c85_b8aa,
    0x0eb7_2ddc_81c5_2ca2,
];

/// Compresses one or more 64-byte blocks with the SHA-256 core (SHA-224 and SHA-256).
pub(crate) fn compress_256(state: &mut [u32; 8], bytes: &[u8]) {
    let (chunks, remainder) = bytes.as_chunks::<64>();
    debug_assert!(remainder.is_empty());
    let blocks: Vec<_> = chunks
        .iter()
        .map(|block| GenericArray::from(*block))
        .collect();
    compress256(state, &blocks);
}

/// Compresses one or more 128-byte blocks with the SHA-512 core (SHA-384, SHA-512 and SHA-512/t).
pub(crate) fn compress_512(state: &mut [u64; 8], bytes: &[u8]) {
    let (chunks, remainder) = bytes.as_chunks::<128>();
    debug_assert!(remainder.is_empty());
    let blocks: Vec<_> = chunks
        .iter()
        .map(|block| GenericArray::from(*block))
        .collect();
    compress512(state, &blocks);
}

/// Computes the initial hash value for SHA-512/t from the ESP32-S3's `t_string` (ASCII digits of
/// `t` followed by the `0x80` padding byte, big-endian in a 32-bit word) and `t_len` (total bit
/// length of `"SHA-512/" || digits`).
///
/// Matches FIPS 180-4 §5.3.6: start from `SHA512_IV ^ 0xa5a5...a5` and compress the single
/// 128-byte block `"SHA-512/" || t_string || 0...0 || t_len_be128`.
pub(crate) fn sha512_t_iv(t_string: u32, t_len: u32) -> [u64; 8] {
    let mut state = SHA512_IV.map(|word| word ^ 0xa5a5_a5a5_a5a5_a5a5);
    let mut block = [0u8; 128];
    block[..8].copy_from_slice(b"SHA-512/");
    block[8..12].copy_from_slice(&t_string.to_be_bytes());
    block[120..128].copy_from_slice(&u64::from(t_len).to_be_bytes());
    compress_512(&mut state, &block);
    state
}

#[cfg(test)]
mod tests {}
