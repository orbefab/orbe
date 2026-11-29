//! X25519 elliptic curve Diffie-Hellman key exchange (RFC 7748).
//!
//! Pure safe Rust constant-time Montgomery ladder over GF(2^255 - 19) using 5x51-bit limbs.

/// The Curve25519 base point u-coordinate (`u = 9`).
pub const BASEPOINT: [u8; 32] = {
    let mut b = [0u8; 32];
    b[0] = 9;
    b
};

/// Raw RFC 7748 §5 X25519 scalar multiplication `X25519(k, u)`.
///
/// Clamps `scalar` and masks bit 255 of `u_coord` per RFC 7748 §5. May return the all-zero
/// output for low-order input points; callers performing Diffie-Hellman key agreement should
/// use [`diffie_hellman`], which rejects the all-zero shared secret.
pub fn x25519(mut scalar: [u8; 32], u_coord: [u8; 32]) -> [u8; 32] {
    // RFC 7748 §5 scalar clamping.
    scalar[0] &= 248;
    scalar[31] &= 127;
    scalar[31] |= 64;

    let x_1 = Fe::from_bytes(u_coord);
    let mut x_2 = Fe::ONE;
    let mut z_2 = Fe::ZERO;
    let mut x_3 = x_1;
    let mut z_3 = Fe::ONE;
    let mut swap = 0u64;

    for t in (0..255).rev() {
        let k_t = u64::from((scalar[t / 8] >> (t % 8)) & 1);
        swap ^= k_t;
        Fe::cswap(swap, &mut x_2, &mut x_3);
        Fe::cswap(swap, &mut z_2, &mut z_3);
        swap = k_t;

        let a = x_2.add(&z_2);
        let aa = a.square();
        let b = x_2.sub(&z_2);
        let bb = b.square();
        let e = aa.sub(&bb);
        let c = x_3.add(&z_3);
        let d = x_3.sub(&z_3);
        let da = d.mul(&a);
        let cb = c.mul(&b);
        x_3 = da.add(&cb).square();
        z_3 = x_1.mul(&da.sub(&cb).square());
        x_2 = aa.mul(&bb);
        z_2 = e.mul(&aa.add(&e.mul_a24()));
    }

    Fe::cswap(swap, &mut x_2, &mut x_3);
    Fe::cswap(swap, &mut z_2, &mut z_3);

    x_2.mul(&z_2.invert()).to_bytes()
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

const MASK51: u64 = (1 << 51) - 1;
/// `(A - 2) / 4 = (486662 - 2) / 4 = 121665`.
const A24: u128 = 121_665;

/// Element of GF(2^255 - 19) in five 51-bit little-endian limbs.
#[derive(Clone, Copy)]
struct Fe([u64; 5]);

impl Fe {
    const ZERO: Fe = Fe([0, 0, 0, 0, 0]);
    const ONE: Fe = Fe([1, 0, 0, 0, 0]);

    /// Decodes a little-endian u-coordinate, ignoring bit 255 per RFC 7748 §5.
    fn from_bytes(bytes: [u8; 32]) -> Fe {
        let load8 = |offset: usize| -> u64 {
            u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
        };
        let l0 = load8(0) & MASK51;
        let l1 = (load8(6) >> 3) & MASK51;
        let l2 = (load8(12) >> 6) & MASK51;
        let l3 = (load8(19) >> 1) & MASK51;
        // Bit 255 is masked away by `& MASK51` since 204 + 51 = 255.
        let l4 = (load8(24) >> 12) & MASK51;
        Fe([l0, l1, l2, l3, l4])
    }

    /// Canonical little-endian encoding in `[0, 2^255 - 19)`.
    fn to_bytes(self) -> [u8; 32] {
        let mut l = self.reduce().0;
        // Full carry sweep to ensure every limb is strictly < 2^51.
        let mut c = l[0] >> 51;
        l[0] &= MASK51;
        l[1] += c;
        c = l[1] >> 51;
        l[1] &= MASK51;
        l[2] += c;
        c = l[2] >> 51;
        l[2] &= MASK51;
        l[3] += c;
        c = l[3] >> 51;
        l[3] &= MASK51;
        l[4] += c;
        c = l[4] >> 51;
        l[4] &= MASK51;
        l[0] += c * 19;
        c = l[0] >> 51;
        l[0] &= MASK51;
        l[1] += c;

        // Branchless conditional subtraction of p = 2^255 - 19:
        // q = 1 iff value + 19 >= 2^255, i.e., value >= p.
        let mut q = (l[0] + 19) >> 51;
        q = (l[1] + q) >> 51;
        q = (l[2] + q) >> 51;
        q = (l[3] + q) >> 51;
        q = (l[4] + q) >> 51;

        l[0] += 19 * q;
        for i in 0..4 {
            l[i + 1] += l[i] >> 51;
            l[i] &= MASK51;
        }
        l[4] &= MASK51;

        let w0 = l[0] | (l[1] << 51);
        let w1 = (l[1] >> 13) | (l[2] << 38);
        let w2 = (l[2] >> 26) | (l[3] << 25);
        let w3 = (l[3] >> 39) | (l[4] << 12);

        let mut out = [0u8; 32];
        out[0..8].copy_from_slice(&w0.to_le_bytes());
        out[8..16].copy_from_slice(&w1.to_le_bytes());
        out[16..24].copy_from_slice(&w2.to_le_bytes());
        out[24..32].copy_from_slice(&w3.to_le_bytes());
        out
    }

    #[inline]
    fn reduce(mut self) -> Fe {
        let mut c = self.0[0] >> 51;
        self.0[0] &= MASK51;
        self.0[1] += c;
        c = self.0[1] >> 51;
        self.0[1] &= MASK51;
        self.0[2] += c;
        c = self.0[2] >> 51;
        self.0[2] &= MASK51;
        self.0[3] += c;
        c = self.0[3] >> 51;
        self.0[3] &= MASK51;
        self.0[4] += c;
        c = self.0[4] >> 51;
        self.0[4] &= MASK51;
        self.0[0] += c * 19;
        c = self.0[0] >> 51;
        self.0[0] &= MASK51;
        self.0[1] += c;
        self
    }

    #[inline]
    fn add(&self, rhs: &Fe) -> Fe {
        Fe([
            self.0[0] + rhs.0[0],
            self.0[1] + rhs.0[1],
            self.0[2] + rhs.0[2],
            self.0[3] + rhs.0[3],
            self.0[4] + rhs.0[4],
        ])
        .reduce()
    }

    #[inline]
    fn sub(&self, rhs: &Fe) -> Fe {
        // Add 2*p so subtraction never underflows for limbs < 2^52.
        const P2_0: u64 = 2 * ((1 << 51) - 19);
        const P2_I: u64 = 2 * ((1 << 51) - 1);
        Fe([
            self.0[0] + P2_0 - rhs.0[0],
            self.0[1] + P2_I - rhs.0[1],
            self.0[2] + P2_I - rhs.0[2],
            self.0[3] + P2_I - rhs.0[3],
            self.0[4] + P2_I - rhs.0[4],
        ])
        .reduce()
    }

    #[inline]
    fn mul(&self, rhs: &Fe) -> Fe {
        let a = self.0.map(u128::from);
        let b = rhs.0.map(u128::from);
        let b1_19 = b[1] * 19;
        let b2_19 = b[2] * 19;
        let b3_19 = b[3] * 19;
        let b4_19 = b[4] * 19;

        let mut t0 = a[0] * b[0] + a[1] * b4_19 + a[2] * b3_19 + a[3] * b2_19 + a[4] * b1_19;
        let mut t1 = a[0] * b[1] + a[1] * b[0] + a[2] * b4_19 + a[3] * b3_19 + a[4] * b2_19;
        let mut t2 = a[0] * b[2] + a[1] * b[1] + a[2] * b[0] + a[3] * b4_19 + a[4] * b3_19;
        let mut t3 = a[0] * b[3] + a[1] * b[2] + a[2] * b[1] + a[3] * b[0] + a[4] * b4_19;
        let mut t4 = a[0] * b[4] + a[1] * b[3] + a[2] * b[2] + a[3] * b[1] + a[4] * b[0];

        let mask = u128::from(MASK51);
        t1 += t0 >> 51;
        t0 &= mask;
        t2 += t1 >> 51;
        t1 &= mask;
        t3 += t2 >> 51;
        t2 &= mask;
        t4 += t3 >> 51;
        t3 &= mask;
        t0 += (t4 >> 51) * 19;
        t4 &= mask;
        t1 += t0 >> 51;
        t0 &= mask;

        Fe([t0 as u64, t1 as u64, t2 as u64, t3 as u64, t4 as u64])
    }

    #[inline]
    fn square(&self) -> Fe {
        self.mul(self)
    }

    #[inline]
    fn mul_a24(&self) -> Fe {
        let mask = u128::from(MASK51);
        let mut t0 = u128::from(self.0[0]) * A24;
        let mut t1 = u128::from(self.0[1]) * A24;
        let mut t2 = u128::from(self.0[2]) * A24;
        let mut t3 = u128::from(self.0[3]) * A24;
        let mut t4 = u128::from(self.0[4]) * A24;

        t1 += t0 >> 51;
        t0 &= mask;
        t2 += t1 >> 51;
        t1 &= mask;
        t3 += t2 >> 51;
        t2 &= mask;
        t4 += t3 >> 51;
        t3 &= mask;
        t0 += (t4 >> 51) * 19;
        t4 &= mask;
        t1 += t0 >> 51;
        t0 &= mask;

        Fe([t0 as u64, t1 as u64, t2 as u64, t3 as u64, t4 as u64])
    }

    fn sq_n(&self, n: usize) -> Fe {
        let mut out = *self;
        for _ in 0..n {
            out = out.square();
        }
        out
    }

    /// Multiplicative inverse `self^(p - 2) = self^(2^255 - 21) mod p` (maps 0 to 0).
    fn invert(&self) -> Fe {
        let z2 = self.square();
        let z9 = z2.sq_n(2).mul(self);
        let z11 = z9.mul(&z2);
        let t0 = z11.square().mul(&z9); // 2^5 - 1
        let t1 = t0.sq_n(5).mul(&t0); // 2^10 - 1
        let t2 = t1.sq_n(10).mul(&t1); // 2^20 - 1
        let t3 = t2.sq_n(20).mul(&t2); // 2^40 - 1
        let t4 = t3.sq_n(10).mul(&t1); // 2^50 - 1
        let t5 = t4.sq_n(50).mul(&t4); // 2^100 - 1
        let t6 = t5.sq_n(100).mul(&t5); // 2^200 - 1
        let t7 = t6.sq_n(50).mul(&t4); // 2^250 - 1
        t7.sq_n(5).mul(&z11) // 2^255 - 21
    }

    /// Constant-time conditional swap when `swap == 1` (no-op when `swap == 0`).
    #[inline]
    fn cswap(swap: u64, a: &mut Fe, b: &mut Fe) {
        let mask = 0u64.wrapping_sub(swap);
        for i in 0..5 {
            let t = mask & (a.0[i] ^ b.0[i]);
            a.0[i] ^= t;
            b.0[i] ^= t;
        }
    }
}
