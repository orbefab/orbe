//! Multi-precision Montgomery integer arithmetic (up to 4096 bits) and RSASSA-PKCS1-v1_5 with
//! SHA-256 (RFC 8017).
//!
//! Low-level functions (`mul`, `mont_mul`, `mod_mult`, `mod_exp`, `popcount_up_to`) operate on
//! little-endian slices of 32-bit limbs up to [`MAX_WORDS`] words (4096 bits), matching the
//! `M' = -M^-1 mod 2^32` and `rb = R^2 mod M` convention used by Espressif's RSA/MPI hardware
//! accelerators. High-level [`RsaPublicKey`] and [`RsaPrivateKey`] build RSASSA-PKCS1-v1_5
//! SHA-256 signing and verification on top of the same modular exponentiation.

use std::cmp::Ordering;

use crate::sha256::sha256;

/// Maximum operand width in 32-bit words (4096 bits).
pub const MAX_WORDS: usize = 128;

/// DER `DigestInfo` prefix for SHA-256 (RFC 8017 §9.2 Notes 1).
const SHA256_DIGEST_INFO_PREFIX: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

/// Computes `Z = X * Y` where `x` and `y` have length `n` and `z` has length `2 * n`.
pub fn mul(x: &[u32], y: &[u32], z: &mut [u32]) {
    let n = x.len();
    debug_assert_eq!(y.len(), n);
    debug_assert_eq!(z.len(), 2 * n);
    z.fill(0);
    for (i, &xi) in x.iter().enumerate() {
        let xi = u64::from(xi);
        let mut carry = 0u64;
        for (j, &yj) in y.iter().enumerate() {
            let prod = xi * u64::from(yj) + u64::from(z[i + j]) + carry;
            z[i + j] = prod as u32;
            carry = prod >> 32;
        }
        z[i + n] = carry as u32;
    }
}

/// Montgomery multiplication `a * b * R^-1 mod m`, where `R = 2^(32 * n)` and
/// `m_dash = -m[0]^-1 mod 2^32`.
///
/// Uses the CIOS (Coarsely Integrated Operand Scanning) algorithm on fixed-size stack storage.
/// If `b < m` and `a < R`, the intermediate sum is strictly less than `2 * m` and a single
/// conditional subtraction produces the canonical residue in `[0, m)`. When `b >= m` (possible
/// if firmware supplies unreduced inputs), repeated reduction is avoided by full division only
/// when `t >= 2 * m`.
pub fn mont_mul(a: &[u32], b: &[u32], m: &[u32], m_dash: u32, out: &mut [u32]) {
    let n = m.len();
    debug_assert!(n > 0 && n <= MAX_WORDS);
    debug_assert_eq!(a.len(), n);
    debug_assert_eq!(b.len(), n);
    debug_assert_eq!(out.len(), n);

    let mut t = [0u32; MAX_WORDS + 2];
    for &ai in a {
        let ai = u64::from(ai);
        // t += ai * b
        let mut carry = 0u64;
        for j in 0..n {
            let sum = u64::from(t[j]) + ai * u64::from(b[j]) + carry;
            t[j] = sum as u32;
            carry = sum >> 32;
        }
        let sum = u64::from(t[n]) + carry;
        t[n] = sum as u32;
        t[n + 1] = (sum >> 32) as u32;

        // u = t[0] * m_dash mod 2^32; t = (t + u * m) >> 32
        let u = u64::from(t[0].wrapping_mul(m_dash));
        let sum0 = u64::from(t[0]) + u * u64::from(m[0]);
        let mut carry = sum0 >> 32;
        for j in 1..n {
            let sum = u64::from(t[j]) + u * u64::from(m[j]) + carry;
            t[j - 1] = sum as u32;
            carry = sum >> 32;
        }
        let sum_n = u64::from(t[n]) + carry;
        t[n - 1] = sum_n as u32;
        t[n] = t[n + 1] + (sum_n >> 32) as u32;
        t[n + 1] = 0;
    }

    // Reduce t[0..=n] modulo m when m != 0.
    if m.iter().any(|&w| w != 0) && (t[n] != 0 || cmp_limbs(&t[..n], m) != Ordering::Less) {
        sub_limbs(&mut t[..=n], m);
        // Only reachable if b >= m on entry; finish reducing cleanly.
        while t[n] != 0 || cmp_limbs(&t[..n], m) != Ordering::Less {
            rem_limbs(&mut t[..=n], m);
        }
    }
    out.copy_from_slice(&t[..n]);
}

/// Two-stage Montgomery modular multiplication `X * Y * rb * R^-2 mod M` (which equals
/// `X * Y mod M` when `rb = R^2 mod M`).
pub fn mod_mult(x: &[u32], y: &[u32], m: &[u32], rb: &[u32], m_dash: u32, out: &mut [u32]) {
    let n = m.len();
    let mut tmp = [0u32; MAX_WORDS];
    // Stage 1: tmp = MontMul(x, rb) = x * R mod m (rb < m in standard use).
    mont_mul(x, rb, m, m_dash, &mut tmp[..n]);
    // Stage 2: out = MontMul(y, tmp) = x * y mod m (put tmp as second operand since tmp < m).
    mont_mul(y, &tmp[..n], m, m_dash, out);
}

/// Montgomery modular exponentiation `X^Y mod M` using `rb = R^2 mod M` and `m_dash`.
///
/// `top_bit` is the highest bit index of `Y` to inspect (for example `search_pos` when the
/// hardware's search option is enabled, or `32 * n - 1` otherwise). Bits above `top_bit` are
/// ignored, matching the hardware's search start position.
pub fn mod_exp(
    x: &[u32],
    y: &[u32],
    m: &[u32],
    rb: &[u32],
    m_dash: u32,
    top_bit: usize,
    out: &mut [u32],
) {
    let n = m.len();
    debug_assert!(n > 0 && n <= MAX_WORDS);
    let mut one = [0u32; MAX_WORDS];
    one[0] = 1;

    let mut x_bar = [0u32; MAX_WORDS];
    let mut acc = [0u32; MAX_WORDS];
    let mut next = [0u32; MAX_WORDS];

    // x_bar = X * R mod M; acc = 1 * R mod M
    mont_mul(x, rb, m, m_dash, &mut x_bar[..n]);
    mont_mul(&one[..n], rb, m, m_dash, &mut acc[..n]);

    let limit = top_bit.min(32 * n - 1);
    if let Some(msb) = highest_set_bit(y, limit) {
        for bit in (0..=msb).rev() {
            mont_mul(&acc[..n], &acc[..n], m, m_dash, &mut next[..n]);
            acc[..n].copy_from_slice(&next[..n]);
            if get_bit(y, bit) {
                mont_mul(&acc[..n], &x_bar[..n], m, m_dash, &mut next[..n]);
                acc[..n].copy_from_slice(&next[..n]);
            }
        }
    }

    // Leave Montgomery domain: out = acc * 1 * R^-1 mod M
    mont_mul(&acc[..n], &one[..n], m, m_dash, out);
}

/// Counts the number of 1-bits in `y` at or below `limit` (inclusive).
pub fn popcount_up_to(y: &[u32], limit: usize) -> usize {
    if y.is_empty() {
        return 0;
    }
    let max_bit = limit.min(32 * y.len() - 1);
    let full_words = max_bit / 32;
    let rem_bits = max_bit % 32;
    let mut count = 0usize;
    for &word in &y[..full_words] {
        count += word.count_ones() as usize;
    }
    let mask = if rem_bits == 31 {
        u32::MAX
    } else {
        (1u32 << (rem_bits + 1)) - 1
    };
    count += (y[full_words] & mask).count_ones() as usize;
    count
}

/// Computes `M' = -M^-1 mod 2^32` for an odd modulus whose least-significant limb is `m0`.
///
/// # Panics
///
/// When `m0` is even.
pub fn m_dash(m0: u32) -> u32 {
    assert_eq!(m0 & 1, 1, "Montgomery modulus must be odd");
    let mut inv = 1u32;
    for _ in 0..5 {
        inv = inv.wrapping_mul(2u32.wrapping_sub(m0.wrapping_mul(inv)));
    }
    inv.wrapping_neg()
}

/// Computes `R^2 mod M` where `R = 2^(32 * m.len())`.
///
/// # Panics
///
/// When `m` is empty, longer than [`MAX_WORDS`], or zero.
pub fn r_squared_mod(m: &[u32]) -> Vec<u32> {
    let n = m.len();
    assert!(n > 0 && n <= MAX_WORDS, "invalid modulus limb length");
    assert!(m.iter().any(|&w| w != 0), "modulus must be non-zero");
    let mut rem = vec![0u32; n + 1];
    rem[0] = 1;
    for _ in 0..(64 * n) {
        let mut carry = 0u32;
        for limb in &mut rem[..=n] {
            let next_carry = *limb >> 31;
            *limb = (*limb << 1) | carry;
            carry = next_carry;
        }
        if rem[n] != 0 || cmp_limbs(&rem[..n], m) != Ordering::Less {
            sub_limbs(&mut rem[..=n], m);
        }
    }
    rem.truncate(n);
    rem
}

/// RSA public key `(n, e)` with precomputed Montgomery parameters for verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPublicKey {
    n_bytes: Vec<u8>,
    e_bytes: Vec<u8>,
    n: Vec<u32>,
    e: Vec<u32>,
    rb: Vec<u32>,
    md: u32,
}

/// RSA private key `(n, d)` with precomputed Montgomery parameters for signing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPrivateKey {
    modulus_len: usize,
    n: Vec<u32>,
    d: Vec<u32>,
    rb: Vec<u32>,
    md: u32,
}

impl RsaPublicKey {
    /// Constructs a public key from big-endian unsigned modulus `n` and public exponent `e`.
    ///
    /// Leading zero bytes are stripped. Returns `None` if `n` is empty, even, exceeds 4096 bits,
    /// is too short for PKCS#1 v1.5 SHA-256 (`< 62` bytes), or `e` is zero or exceeds `n`'s width.
    pub fn from_be_bytes(n: &[u8], e: &[u8]) -> Option<RsaPublicKey> {
        let n_bytes = strip_leading_zeros(n);
        let e_bytes = strip_leading_zeros(e);
        if n_bytes.len() < SHA256_DIGEST_INFO_PREFIX.len() + 32 + 11 || e_bytes.is_empty() {
            return None;
        }
        if n_bytes.last().copied().unwrap_or(0) & 1 == 0 {
            return None;
        }
        let words = n_bytes.len().div_ceil(4);
        if words > MAX_WORDS || e_bytes.len() > words * 4 {
            return None;
        }
        let n_limbs = limbs_from_be_bytes(n_bytes, words);
        let e_limbs = limbs_from_be_bytes(e_bytes, words);
        let rb = r_squared_mod(&n_limbs);
        let md = m_dash(n_limbs[0]);
        Some(RsaPublicKey {
            n_bytes: n_bytes.to_vec(),
            e_bytes: e_bytes.to_vec(),
            n: n_limbs,
            e: e_limbs,
            rb,
            md,
        })
    }

    /// Big-endian modulus without leading zeros.
    pub fn modulus_be(&self) -> &[u8] {
        &self.n_bytes
    }

    /// Big-endian public exponent without leading zeros.
    pub fn exponent_be(&self) -> &[u8] {
        &self.e_bytes
    }

    /// Modulus length `k` in bytes (signature length).
    pub fn modulus_len(&self) -> usize {
        self.n_bytes.len()
    }

    /// Verifies an RSASSA-PKCS1-v1_5 SHA-256 signature over `message` (RFC 8017 §8.2.2).
    pub fn verify_pkcs1v15_sha256(&self, message: &[u8], signature: &[u8]) -> bool {
        let digest = sha256(message);
        self.verify_pkcs1v15_sha256_digest(&digest, signature)
    }

    /// Verifies an RSASSA-PKCS1-v1_5 signature over a precomputed SHA-256 `digest`.
    pub fn verify_pkcs1v15_sha256_digest(&self, digest: &[u8; 32], signature: &[u8]) -> bool {
        let k = self.modulus_len();
        if signature.len() != k {
            return false;
        }
        let words = self.n.len();
        let sig_limbs = limbs_from_be_bytes(signature, words);
        if cmp_limbs(&sig_limbs, &self.n) != Ordering::Less {
            return false;
        }
        let mut em_limbs = vec![0u32; words];
        mod_exp(
            &sig_limbs,
            &self.e,
            &self.n,
            &self.rb,
            self.md,
            32 * words - 1,
            &mut em_limbs,
        );
        let got = limbs_to_be_bytes(&em_limbs, k);
        let expected = emsa_pkcs1v15_sha256(digest, k);
        // Constant-time equality over the encoded message.
        let mut diff = 0u8;
        for (a, b) in got.iter().zip(expected.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }
}

impl RsaPrivateKey {
    /// Constructs a private key from big-endian unsigned modulus `n` and private exponent `d`.
    ///
    /// Leading zero bytes are stripped. Returns `None` if `n` is empty, even, exceeds 4096 bits,
    /// is too short for PKCS#1 v1.5 SHA-256 (`< 62` bytes), or `d` is zero or exceeds `n`'s width.
    pub fn from_be_bytes(n: &[u8], d: &[u8]) -> Option<RsaPrivateKey> {
        let n_bytes = strip_leading_zeros(n);
        let d_bytes = strip_leading_zeros(d);
        if n_bytes.len() < SHA256_DIGEST_INFO_PREFIX.len() + 32 + 11 || d_bytes.is_empty() {
            return None;
        }
        if n_bytes.last().copied().unwrap_or(0) & 1 == 0 {
            return None;
        }
        let words = n_bytes.len().div_ceil(4);
        if words > MAX_WORDS || d_bytes.len() > words * 4 {
            return None;
        }
        let n_limbs = limbs_from_be_bytes(n_bytes, words);
        let d_limbs = limbs_from_be_bytes(d_bytes, words);
        let rb = r_squared_mod(&n_limbs);
        let md = m_dash(n_limbs[0]);
        Some(RsaPrivateKey {
            modulus_len: n_bytes.len(),
            n: n_limbs,
            d: d_limbs,
            rb,
            md,
        })
    }

    /// Modulus length `k` in bytes (signature length).
    pub fn modulus_len(&self) -> usize {
        self.modulus_len
    }

    /// Signs `message` with RSASSA-PKCS1-v1_5 and SHA-256 (RFC 8017 §8.2.1).
    pub fn sign_pkcs1v15_sha256(&self, message: &[u8]) -> Vec<u8> {
        let digest = sha256(message);
        self.sign_pkcs1v15_sha256_digest(&digest)
    }

    /// Signs a precomputed SHA-256 `digest` with RSASSA-PKCS1-v1_5.
    pub fn sign_pkcs1v15_sha256_digest(&self, digest: &[u8; 32]) -> Vec<u8> {
        let k = self.modulus_len;
        let words = self.n.len();
        let em = emsa_pkcs1v15_sha256(digest, k);
        let em_limbs = limbs_from_be_bytes(&em, words);
        let mut sig_limbs = vec![0u32; words];
        mod_exp(
            &em_limbs,
            &self.d,
            &self.n,
            &self.rb,
            self.md,
            32 * words - 1,
            &mut sig_limbs,
        );
        limbs_to_be_bytes(&sig_limbs, k)
    }
}

/// EMSA-PKCS1-v1_5-ENCODE for SHA-256 (RFC 8017 §9.2):
/// `0x00 || 0x01 || 0xff...0xff || 0x00 || DigestInfo(digest)`.
fn emsa_pkcs1v15_sha256(digest: &[u8; 32], em_len: usize) -> Vec<u8> {
    let t_len = SHA256_DIGEST_INFO_PREFIX.len() + digest.len();
    assert!(em_len >= t_len + 11, "RSA modulus too short for SHA-256");
    let ps_len = em_len - t_len - 3;
    let mut em = Vec::with_capacity(em_len);
    em.push(0x00);
    em.push(0x01);
    em.resize(2 + ps_len, 0xff);
    em.push(0x00);
    em.extend_from_slice(&SHA256_DIGEST_INFO_PREFIX);
    em.extend_from_slice(digest);
    em
}

fn strip_leading_zeros(bytes: &[u8]) -> &[u8] {
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    &bytes[first..]
}

fn limbs_from_be_bytes(bytes: &[u8], words: usize) -> Vec<u32> {
    let mut out = vec![0u32; words];
    for (i, &b) in bytes.iter().rev().enumerate() {
        out[i / 4] |= u32::from(b) << (8 * (i % 4));
    }
    out
}

fn limbs_to_be_bytes(limbs: &[u32], out_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; out_len];
    for (i, slot) in out.iter_mut().rev().enumerate() {
        let word = limbs.get(i / 4).copied().unwrap_or(0);
        *slot = (word >> (8 * (i % 4))) as u8;
    }
    out
}

fn get_bit(limbs: &[u32], bit: usize) -> bool {
    (limbs[bit / 32] >> (bit % 32)) & 1 != 0
}

fn highest_set_bit(limbs: &[u32], limit: usize) -> Option<usize> {
    let mut word_idx = limit / 32;
    let top_in_word = limit % 32;
    let mask = if top_in_word == 31 {
        u32::MAX
    } else {
        (1u32 << (top_in_word + 1)) - 1
    };
    let top = limbs[word_idx] & mask;
    if top != 0 {
        return Some(word_idx * 32 + (31 - top.leading_zeros() as usize));
    }
    while word_idx > 0 {
        word_idx -= 1;
        if limbs[word_idx] != 0 {
            return Some(word_idx * 32 + (31 - limbs[word_idx].leading_zeros() as usize));
        }
    }
    None
}

fn cmp_limbs(a: &[u32], b: &[u32]) -> Ordering {
    for (&x, &y) in a.iter().rev().zip(b.iter().rev()) {
        match x.cmp(&y) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

/// Subtracts `m` (`n` limbs) from `t` (`n + 1` limbs), assuming `t >= m`.
fn sub_limbs(t: &mut [u32], m: &[u32]) {
    let n = m.len();
    let mut borrow = 0u64;
    for i in 0..n {
        let diff = (u64::from(t[i])).wrapping_sub(u64::from(m[i]) + borrow);
        t[i] = diff as u32;
        borrow = (diff >> 63) & 1;
    }
    t[n] = t[n].wrapping_sub(borrow as u32);
}

/// Bit-by-bit remainder `t %= m` for `t` of length `n + 1` and non-zero `m` of length `n`.
fn rem_limbs(t: &mut [u32], m: &[u32]) {
    let n = m.len();
    let mut rem = [0u32; MAX_WORDS + 1];
    let bits = 32 * (n + 1);
    for bit in (0..bits).rev() {
        // rem <<= 1
        let mut carry = u32::from(get_bit(t, bit));
        for limb in &mut rem[..=n] {
            let next_carry = *limb >> 31;
            *limb = (*limb << 1) | carry;
            carry = next_carry;
        }
        if rem[n] != 0 || cmp_limbs(&rem[..n], m) != Ordering::Less {
            sub_limbs(&mut rem[..=n], m);
        }
    }
    t.copy_from_slice(&rem[..=n]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_be_hex(hex: &str, words: usize) -> Vec<u32> {
        assert_eq!(hex.len() % 2, 0);
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        limbs_from_be_bytes(&bytes, words)
    }

    fn to_be_hex(limbs: &[u32]) -> String {
        let mut bytes = Vec::with_capacity(limbs.len() * 4);
        for &w in limbs.iter().rev() {
            bytes.extend_from_slice(&w.to_be_bytes());
        }
        let first = bytes
            .iter()
            .position(|&b| b != 0)
            .unwrap_or(bytes.len() - 1);
        bytes[first..].iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn plain_multiplication_matches_exact_products() {
        let x = [0xffff_ffffu32, 0x1234_5678];
        let y = [0x8765_4321u32, 0xfedc_ba98];
        let mut z = [0u32; 4];
        mul(&x, &y, &mut z);
        let xv = u128::from(x[0]) | (u128::from(x[1]) << 32);
        let yv = u128::from(y[0]) | (u128::from(y[1]) << 32);
        let want = xv * yv;
        let got = u128::from(z[0])
            | (u128::from(z[1]) << 32)
            | (u128::from(z[2]) << 64)
            | (u128::from(z[3]) << 96);
        assert_eq!(got, want);
    }

    #[test]
    fn failover_mod_mult_computes_exact_product_when_m_is_all_ones() {
        // Matches ESP-IDF's `esp_mpi_mult_mpi_failover_mod_mult_hw_op`: M = 2^(32n) - 1, M' = 1, rb = 1.
        let n = 4;
        let m = vec![u32::MAX; n];
        let mut rb = vec![0u32; n];
        rb[0] = 1;
        let x = [0xdead_beef, 0x0123_4567, 0, 0];
        let y = [0xcafe_babe, 0x89ab_cdef, 0, 0];
        let mut expected = [0u32; 4];
        mul(&x[..2], &y[..2], &mut expected);
        let mut got = [0u32; 4];
        mod_mult(&x, &y, &m, &rb, 1, &mut got);
        assert_eq!(got, expected);
    }

    /// PKCS#1 v2.1 / RSA-1024 known test vector (encrypt and decrypt round-trip).
    #[test]
    fn rsa_1024_encrypt_and_decrypt_round_trip() {
        let n_hex = "\
            a8b3b284af8eb50b387034a860f146c4919f318763cd6c5598c8ae4811a1e0ab\
            c4c7e0b082d693a5e7fced675cf4668512772c0cbc64a742c6c630f533c8cc72\
            f62ae833c40bf25842e984bb78bdbf97c0107d55bdb662f5c4e0fab9845cb514\
            8ef7392dd3aaff93ae1e6b667bb3d4247616d4f5ba10d4cfd226de88d39f16fb";
        let e_hex = "010001";
        let d_hex = "\
            53339cfdb79fc8466a655c7316aca85c55fd8f6dd898fdaf119517ef4f52e8fd\
            8e258df93fee180fa0e4ab29693cd83b152a553d4ac4d1812b8b9fa5af0e7f55\
            fe7304df41570926f3311f15c4d65a732c483116ee3d3d2d0af3549ad9bf7cbf\
            b78ad884f84d5beb04724dc7369b31def37d0cf539e9cfcdd3de653729ead5d1";
        let msg_hex = "\
            0002f8b8e143507639a79d1527d83d259029d7a74d8e1a9d8f44482e037f1f00\
            6628194e12073db03ba94cda9ef9532397d50dba79b987004afefe34";

        let words = 32;
        let m = from_be_hex(n_hex, words);
        let e = from_be_hex(e_hex, words);
        let d = from_be_hex(d_hex, words);
        let msg = from_be_hex(msg_hex, words);
        let rb = r_squared_mod(&m);
        let md = m_dash(m[0]);

        let mut ct = vec![0u32; words];
        mod_exp(&msg, &e, &m, &rb, md, 16, &mut ct);

        let mut pt = vec![0u32; words];
        mod_exp(&ct, &d, &m, &rb, md, 32 * words - 1, &mut pt);
        assert_eq!(pt, msg);
        // Verify modular multiplication consistency: ct^2 mod M == (ct * ct) mod M
        let mut sq_exp = vec![0u32; words];
        let mut two = vec![0u32; words];
        two[0] = 2;
        mod_exp(&ct, &two, &m, &rb, md, 1, &mut sq_exp);
        let mut sq_mul = vec![0u32; words];
        mod_mult(&ct, &ct, &m, &rb, md, &mut sq_mul);
        assert_eq!(to_be_hex(&sq_exp), to_be_hex(&sq_mul));
    }

    #[test]
    fn mod_exp_handles_4096_bit_operands_and_zero_exponent() {
        let words = MAX_WORDS;
        let mut m = vec![0u32; words];
        m[0] = 0xffff_ff2f;
        m[words - 1] = 0x8000_0001;
        let mut x = vec![0u32; words];
        x[0] = 5;
        let mut e = vec![0u32; words];
        e[0] = 3;
        let rb = r_squared_mod(&m);
        let md = m_dash(m[0]);
        let mut out = vec![0u32; words];
        mod_exp(&x, &e, &m, &rb, md, 2, &mut out);
        assert_eq!(out[0], 125);
        assert!(out[1..].iter().all(|&w| w == 0));

        // Zero exponent -> 1 mod M
        let zero = vec![0u32; words];
        mod_exp(&x, &zero, &m, &rb, md, 32 * words - 1, &mut out);
        assert_eq!(out[0], 1);
        assert!(out[1..].iter().all(|&w| w == 0));
    }
}
