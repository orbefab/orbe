//! Deterministic generator for `orbe-net`'s fixed, public, test-only RSA-2048 root CA and leaf
//! keypairs and the self-signed X.509 v3 root CA certificate.
//!
//! Run once with:
//!
//! ```sh
//! cargo run -p orbe-net --example gen_test_ca
//! ```
//!
//! Uses only `orbe-crypto` (SHA-256 and Montgomery modular exponentiation) and `orbe-net`'s DER
//! builder — no external tools, no OS randomness, and no wall-clock time. The generated keys are
//! intentionally public and test-only for closed-world simulation; never trust the CA on a real
//! OS or device.

use orbe_crypto::rsa::{
    RsaPrivateKey, RsaPublicKey, m_dash, mod_exp, mod_mult, mul, r_squared_mod,
};
use orbe_crypto::sha256::sha256;
use orbe_net::tls::ca::{TEST_CA_PEM, build_ca_cert_der, encode_cert_pem, leaf_cert_pem};

const PRIME_WORDS: usize = 32; // 1024 bits
const MOD_WORDS: usize = 64; // 2048 bits
const E: u64 = 65_537;

/// Small odd primes for trial division before Miller-Rabin.
const SMALL_PRIMES: &[u64] = &[
    3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97,
    101, 103, 107, 109, 113, 127, 131, 137, 139, 149, 151, 157, 163, 167, 173, 179, 181, 191, 193,
    197, 199, 211, 223, 227, 229, 233, 239, 241, 251, 257, 263, 269, 271, 277, 281, 283, 293, 307,
    311, 313, 317, 331, 337, 347, 349, 353, 359, 367, 373, 379, 383, 389, 397, 401, 409, 419, 421,
    431, 433, 439, 443, 449, 457, 461, 463, 467, 479, 487, 491, 499, 503, 509, 521, 523, 541, 547,
    557, 563, 569, 571, 577, 587, 593, 599, 601, 607, 613, 617, 619, 631, 641, 643, 647, 653, 659,
    661, 673, 677, 683, 691, 701, 709, 719, 727, 733, 739, 743, 751, 757, 761, 769, 773, 787, 797,
    809, 811, 821, 823, 827, 829, 839, 853, 857, 859, 863, 877, 881, 883, 887, 907, 911, 919, 929,
    937, 941, 947, 953, 967, 971, 977, 983, 991, 997,
];

/// First 40 primes used as deterministic Miller-Rabin bases (composite survival < 4^-40).
const MR_BASES: &[u32] = &[
    2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97,
    101, 103, 107, 109, 113, 127, 131, 137, 139, 149, 151, 157, 163, 167, 173,
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--ca-pem" => {
            print!("{TEST_CA_PEM}");
            return;
        }
        [flag, host] if flag == "--leaf-pem" => {
            print!("{}", leaf_cert_pem(host));
            return;
        }
        [] => {}
        _ => {
            eprintln!("usage: gen_test_ca [--ca-pem | --leaf-pem <host>]");
            std::process::exit(2);
        }
    }

    let (ca_n, ca_d) = generate_rsa2048(b"orbe-test-ca-rsa2048-v1");
    let (leaf_n, leaf_d) = generate_rsa2048(b"orbe-test-leaf-rsa2048-v1");

    let ca_der = build_ca_cert_der(&ca_n, &ca_d);
    let ca_pem = encode_cert_pem(&ca_der);

    print_byte_array("pub const TEST_CA_MODULUS: [u8; 256]", &ca_n);
    print_byte_array("const TEST_CA_PRIVATE_EXPONENT: [u8; 256]", &ca_d);
    print_byte_array("pub const TEST_LEAF_MODULUS: [u8; 256]", &leaf_n);
    print_byte_array("const TEST_LEAF_PRIVATE_EXPONENT: [u8; 256]", &leaf_d);
    print_byte_slice("pub const TEST_CA_DER: &[u8]", &ca_der);
    println!("pub const TEST_CA_PEM: &str = concat!(");
    for line in ca_pem.lines() {
        println!("    \"{line}\\n\",");
    }
    println!(");");
}

fn generate_rsa2048(seed: &[u8]) -> ([u8; 256], [u8; 256]) {
    let p = next_prime_1024(seed, b"p");
    let q = next_prime_1024(seed, b"q");
    assert_ne!(p, q);

    let mut n = [0u32; MOD_WORDS];
    mul(&p, &q, &mut n);

    let mut pm1 = p;
    pm1[0] -= 1;
    let mut qm1 = q;
    qm1[0] -= 1;
    let mut phi = [0u32; MOD_WORDS];
    mul(&pm1, &qm1, &mut phi);

    // Since e = 65537 is prime and gcd(e, phi) = 1:
    // find k in 1..e with (k * phi + 1) % e == 0, then d = (k * phi + 1) / e.
    let phi_mod_e = rem_u64(&phi, E);
    assert_ne!(phi_mod_e, 0);
    let inv_phi = pow_mod_u64(phi_mod_e, E - 2, E);
    let k = (E - inv_phi) % E;
    assert_eq!((k * phi_mod_e + 1) % E, 0);

    // num = k * phi + 1 (65 limbs)
    let mut num = [0u32; MOD_WORDS + 1];
    let mut carry = 1u64;
    for i in 0..MOD_WORDS {
        let sum = u64::from(phi[i]) * k + carry;
        num[i] = sum as u32;
        carry = sum >> 32;
    }
    num[MOD_WORDS] = carry as u32;

    // d = num / e (exact)
    let mut d = [0u32; MOD_WORDS];
    let mut rem = 0u64;
    for i in (0..=MOD_WORDS).rev() {
        let cur = (rem << 32) | u64::from(num[i]);
        let q_word = cur / E;
        rem = cur % E;
        if i == MOD_WORDS {
            assert_eq!(q_word, 0, "d must fit in 2048 bits");
        } else {
            d[i] = q_word as u32;
        }
    }
    assert_eq!(rem, 0);

    let n_be = limbs_to_be_256(&n);
    let d_be = limbs_to_be_256(&d);
    assert!(n_be[0] & 0x80 != 0, "modulus must be exactly 2048 bits");

    // Self-check RSA sign/verify round-trip before emitting constants.
    let priv_key = RsaPrivateKey::from_be_bytes(&n_be, &d_be).expect("valid private key");
    let pub_key = RsaPublicKey::from_be_bytes(&n_be, &[0x01, 0x00, 0x01]).expect("valid pub key");
    let sig = priv_key.sign_pkcs1v15_sha256(seed);
    assert!(pub_key.verify_pkcs1v15_sha256(seed, &sig));

    (n_be, d_be)
}

fn next_prime_1024(seed: &[u8], tag: &[u8]) -> [u32; PRIME_WORDS] {
    // Expand 128 deterministic bytes via SHA-256 counter mode.
    let mut bytes = [0u8; 128];
    for block in 0u32..4 {
        let mut msg = Vec::with_capacity(seed.len() + tag.len() + 4);
        msg.extend_from_slice(seed);
        msg.extend_from_slice(tag);
        msg.extend_from_slice(&block.to_be_bytes());
        let digest = sha256(&msg);
        bytes[block as usize * 32..(block as usize + 1) * 32].copy_from_slice(&digest);
    }
    // Set top two bits so p * q is guaranteed to be a 2048-bit modulus, and LSB so p is odd.
    bytes[0] |= 0xc0;
    bytes[127] |= 0x01;

    let mut candidate = [0u32; PRIME_WORDS];
    for (i, &b) in bytes.iter().rev().enumerate() {
        candidate[i / 4] |= u32::from(b) << (8 * (i % 4));
    }

    loop {
        if is_candidate_prime(&candidate) {
            return candidate;
        }
        add_u32_in_place(&mut candidate, 2);
    }
}

fn is_candidate_prime(p: &[u32; PRIME_WORDS]) -> bool {
    if rem_u64(p, E) == 1 {
        return false;
    }
    for &sp in SMALL_PRIMES {
        if rem_u64(p, sp) == 0 {
            return false;
        }
    }

    // Write p - 1 = 2^s * d_odd.
    let mut pm1 = *p;
    pm1[0] -= 1;
    let s = trailing_zeros(&pm1);
    let d_odd = shift_right(&pm1, s);

    let rb = r_squared_mod(p);
    let md = m_dash(p[0]);
    let mut one = [0u32; PRIME_WORDS];
    one[0] = 1;

    for &base in MR_BASES {
        let mut a = [0u32; PRIME_WORDS];
        a[0] = base;
        let mut x = [0u32; PRIME_WORDS];
        mod_exp(&a, &d_odd, p, &rb, md, 32 * PRIME_WORDS - 1, &mut x);
        if x == one || x == pm1 {
            continue;
        }
        let mut passed = false;
        for _ in 1..s {
            let mut next = [0u32; PRIME_WORDS];
            mod_mult(&x, &x, p, &rb, md, &mut next);
            x = next;
            if x == pm1 {
                passed = true;
                break;
            }
        }
        if !passed {
            return false;
        }
    }
    true
}

fn rem_u64(limbs: &[u32], m: u64) -> u64 {
    let mut r = 0u64;
    for &w in limbs.iter().rev() {
        r = ((r << 32) | u64::from(w)) % m;
    }
    r
}

fn pow_mod_u64(mut base: u64, mut exp: u64, m: u64) -> u64 {
    let mut acc = 1u64;
    while exp > 0 {
        if exp & 1 != 0 {
            acc = (acc * base) % m;
        }
        base = (base * base) % m;
        exp >>= 1;
    }
    acc
}

fn add_u32_in_place(limbs: &mut [u32], mut carry: u32) {
    for w in limbs.iter_mut() {
        let sum = u64::from(*w) + u64::from(carry);
        *w = sum as u32;
        carry = (sum >> 32) as u32;
        if carry == 0 {
            break;
        }
    }
}

fn trailing_zeros(limbs: &[u32]) -> usize {
    for (i, &w) in limbs.iter().enumerate() {
        if w != 0 {
            return i * 32 + w.trailing_zeros() as usize;
        }
    }
    0
}

fn shift_right(limbs: &[u32; PRIME_WORDS], shift: usize) -> [u32; PRIME_WORDS] {
    let mut out = [0u32; PRIME_WORDS];
    let word_shift = shift / 32;
    let bit_shift = shift % 32;
    for (i, slot) in out.iter_mut().enumerate() {
        let src = i + word_shift;
        if src >= PRIME_WORDS {
            break;
        }
        let low = limbs[src] >> bit_shift;
        let high = if bit_shift != 0 && src + 1 < PRIME_WORDS {
            limbs[src + 1] << (32 - bit_shift)
        } else {
            0
        };
        *slot = low | high;
    }
    out
}

fn limbs_to_be_256(limbs: &[u32; MOD_WORDS]) -> [u8; 256] {
    let mut out = [0u8; 256];
    for (i, &w) in limbs.iter().rev().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
    }
    out
}

fn print_byte_array(decl: &str, bytes: &[u8]) {
    println!("{decl} = [");
    for chunk in bytes.chunks(16) {
        print!("   ");
        for b in chunk {
            print!(" 0x{b:02x},");
        }
        println!();
    }
    println!("];\n");
}

fn print_byte_slice(decl: &str, bytes: &[u8]) {
    println!("{decl} = &[");
    for chunk in bytes.chunks(16) {
        print!("   ");
        for b in chunk {
            print!(" 0x{b:02x},");
        }
        println!();
    }
    println!("];\n");
}
