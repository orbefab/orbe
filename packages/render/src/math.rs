//! Small f64 vectors and matrices. Every sine, cosine, power and root goes through `libm`, so
//! every machine gives the same bits.

use std::ops::{Add, Mul, Neg, Sub};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct V3 {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) z: f64,
}

pub(crate) const fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub(crate) fn from(a: [f64; 3]) -> V3 {
        v3(a[0], a[1], a[2])
    }

    pub(crate) fn of(a: [f32; 3]) -> V3 {
        v3(f64::from(a[0]), f64::from(a[1]), f64::from(a[2]))
    }

    pub(crate) fn f32(self) -> [f32; 3] {
        [self.x as f32, self.y as f32, self.z as f32]
    }

    pub(crate) fn dot(self, o: V3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub(crate) fn cross(self, o: V3) -> V3 {
        v3(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub(crate) fn len(self) -> f64 {
        libm::sqrt(self.dot(self))
    }

    /// Scaled to length 1, or itself at length 0.
    pub(crate) fn norm(self) -> V3 {
        let l = self.len();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }

    pub(crate) fn min(self, o: V3) -> V3 {
        v3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }

    pub(crate) fn max(self, o: V3) -> V3 {
        v3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
}

impl Add for V3 {
    type Output = V3;
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for V3 {
    type Output = V3;
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for V3 {
    type Output = V3;
    fn mul(self, s: f64) -> V3 {
        v3(self.x * s, self.y * s, self.z * s)
    }
}

impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}

/// A 4x4 transform in rows, acting on column vectors: p' = M p.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct M4(pub(crate) [[f64; 4]; 4]);

impl M4 {
    pub(crate) const I: M4 = M4([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);

    /// A matrix written column by column, as three's `Matrix4.elements` and the scene message
    /// write it.
    pub(crate) fn columns(e: &[f64; 16]) -> M4 {
        let mut m = [[0.0; 4]; 4];
        for (column, chunk) in e.as_chunks::<4>().0.iter().enumerate() {
            for (row, value) in chunk.iter().enumerate() {
                m[row][column] = *value;
            }
        }
        M4(m)
    }

    pub(crate) fn mul(&self, o: &M4) -> M4 {
        let mut r = [[0.0; 4]; 4];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = self.0[i][0] * o.0[0][j]
                    + self.0[i][1] * o.0[1][j]
                    + self.0[i][2] * o.0[2][j]
                    + self.0[i][3] * o.0[3][j];
            }
        }
        M4(r)
    }

    pub(crate) fn translate(t: V3) -> M4 {
        let mut m = M4::I;
        m.0[0][3] = t.x;
        m.0[1][3] = t.y;
        m.0[2][3] = t.z;
        m
    }

    pub(crate) fn scale(s: f64) -> M4 {
        let mut m = M4::I;
        m.0[0][0] = s;
        m.0[1][1] = s;
        m.0[2][2] = s;
        m
    }

    /// The turn of the unit quaternion `[x, y, z, w]`.
    pub(crate) fn quat(x: f64, y: f64, z: f64, w: f64) -> M4 {
        M4([
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
                0.0,
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
                0.0,
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
                0.0,
            ],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// A turn of `angle` radians about the unit `axis`, as three's `setFromAxisAngle`.
    pub(crate) fn axis_angle(axis: V3, angle: f64) -> M4 {
        let half = angle / 2.0;
        let s = libm::sin(half);
        M4::quat(axis.x * s, axis.y * s, axis.z * s, libm::cos(half))
    }

    pub(crate) fn point(&self, p: V3) -> V3 {
        let m = &self.0;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + m[0][3],
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + m[1][3],
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + m[2][3],
        )
    }

    pub(crate) fn dir(&self, p: V3) -> V3 {
        let m = &self.0;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z,
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z,
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z,
        )
    }

    /// Where the matrix puts the origin.
    pub(crate) fn origin(&self) -> V3 {
        v3(self.0[0][3], self.0[1][3], self.0[2][3])
    }

    /// The matrix that carries normals, the inverse transpose of the upper 3x3.
    pub(crate) fn normal_matrix(&self) -> M4 {
        let m = &self.0;
        let a = v3(m[0][0], m[1][0], m[2][0]);
        let b = v3(m[0][1], m[1][1], m[2][1]);
        let c = v3(m[0][2], m[1][2], m[2][2]);
        let r0 = b.cross(c);
        let r1 = c.cross(a);
        let r2 = a.cross(b);
        let det = a.dot(r0);
        let k = if det != 0.0 { 1.0 / det } else { 0.0 };
        M4([
            [r0.x * k, r1.x * k, r2.x * k, 0.0],
            [r0.y * k, r1.y * k, r2.y * k, 0.0],
            [r0.z * k, r1.z * k, r2.z * k, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }

    /// The inverse of an affine transform.
    pub(crate) fn inverse_affine(&self) -> M4 {
        let n = self.normal_matrix();
        let m = &self.0;
        let inv = [
            [n.0[0][0], n.0[1][0], n.0[2][0]],
            [n.0[0][1], n.0[1][1], n.0[2][1]],
            [n.0[0][2], n.0[1][2], n.0[2][2]],
        ];
        let t = v3(m[0][3], m[1][3], m[2][3]);
        let it = |row: [f64; 3]| -(row[0] * t.x + row[1] * t.y + row[2] * t.z);
        M4([
            [inv[0][0], inv[0][1], inv[0][2], it(inv[0])],
            [inv[1][0], inv[1][1], inv[1][2], it(inv[1])],
            [inv[2][0], inv[2][1], inv[2][2], it(inv[2])],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
}

/// The turn that carries unit `from` onto unit `to`, as three's `setFromUnitVectors`.
pub(crate) fn turn_between(from: V3, to: V3) -> M4 {
    let r = from.dot(to) + 1.0;
    let (x, y, z, w) = if r < f64::EPSILON {
        if from.x.abs() > from.z.abs() {
            (-from.y, from.x, 0.0, 0.0)
        } else {
            (0.0, -from.z, from.y, 0.0)
        }
    } else {
        let c = from.cross(to);
        (c.x, c.y, c.z, r)
    };
    let l = libm::sqrt(x * x + y * y + z * z + w * w);
    M4::quat(x / l, y / l, z / l, w / l)
}

/// CSS hex such as `#d12b2b` as linear RGB, as three's `Color.set` reads it.
pub(crate) fn hex_linear(hex: &str) -> [f32; 3] {
    let h = hex.trim_start_matches('#');
    let byte = |i: usize| {
        let pair = if h.len() == 3 {
            h.get(i / 2..i / 2 + 1).map(|c| c.repeat(2))
        } else {
            h.get(i..i + 2).map(str::to_string)
        };
        pair.and_then(|p| u8::from_str_radix(&p, 16).ok())
            .map_or(1.0, |v| f32::from(v) / 255.0)
    };
    [
        srgb_to_linear(byte(0)),
        srgb_to_linear(byte(2)),
        srgb_to_linear(byte(4)),
    ]
}

pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    if c < 0.04045 {
        c * 0.077_399_38
    } else {
        libm::powf(c * 0.947_867_3 + 0.052_132_7, 2.4)
    }
}

pub(crate) fn linear_to_srgb(c: f32) -> f32 {
    if c < 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * libm::powf(c, 1.0 / 2.4) - 0.055
    }
}

/// [`linear_to_srgb`] of `c` as a byte, `c` below 0 as 0 and above 1 as 255. A picture asks
/// this three times a pixel, so it looks `c` up among the least value of each byte.
pub(crate) fn srgb_byte(c: f32) -> u8 {
    static LEAST: LazyLock<[f32; 255]> = LazyLock::new(|| {
        std::array::from_fn(|byte| {
            // The floats from 0 to 1 sort as their bits do, so halve those.
            let (mut lo, mut hi) = (0, 1.0f32.to_bits());
            while lo < hi {
                let mid = (lo + hi) / 2;
                if libm::roundf(linear_to_srgb(f32::from_bits(mid)) * 255.0) > byte as f32 {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            f32::from_bits(lo)
        })
    });
    LEAST.partition_point(|&least| least <= c) as u8
}

pub(crate) fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// An axis-aligned box, empty until a point is added.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Box3 {
    pub(crate) min: V3,
    pub(crate) max: V3,
}

impl Box3 {
    pub(crate) const EMPTY: Box3 = Box3 {
        min: v3(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: v3(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    pub(crate) fn add(&mut self, p: V3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    pub(crate) fn union(&mut self, b: &Box3) {
        self.min = self.min.min(b.min);
        self.max = self.max.max(b.max);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.min.x > self.max.x || self.min.y > self.max.y || self.min.z > self.max.z
    }

    pub(crate) fn centre(&self) -> V3 {
        (self.min + self.max) * 0.5
    }

    pub(crate) fn corners(&self) -> [V3; 8] {
        let pick = |k: usize, axis: usize| {
            let (lo, hi) = match axis {
                0 => (self.min.x, self.max.x),
                1 => (self.min.y, self.max.y),
                _ => (self.min.z, self.max.z),
            };
            if k >> axis & 1 == 0 { lo } else { hi }
        };
        std::array::from_fn(|k| v3(pick(k, 0), pick(k, 1), pick(k, 2)))
    }

    /// The box around this box's corners carried by `m`.
    pub(crate) fn transformed(&self, m: &M4) -> Box3 {
        let mut out = Box3::EMPTY;
        if !self.is_empty() {
            for corner in self.corners() {
                out.add(m.point(corner));
            }
        }
        out
    }
}

/// The box around every box, or a point at the origin when there is none, as the viewer's
/// `union` gives it.
pub(crate) fn union(boxes: &[Box3]) -> Box3 {
    let mut out = Box3::EMPTY;
    for b in boxes {
        out.union(b);
    }
    if out.is_empty() {
        Box3 {
            min: V3::default(),
            max: V3::default(),
        }
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture's pixels stay as they were only while each byte is the formula's.
    #[test]
    fn a_looked_up_byte_is_the_one_the_formula_gives() {
        let formula = |c: f32| libm::roundf(linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0) as u8;
        // Across and beyond 0 to 1, and both sides of where each byte starts.
        let steps = (0..=1.0f32.to_bits()).step_by(4093).map(f32::from_bits);
        let edges = (0..=255u8).flat_map(|byte| {
            let at = srgb_to_linear((f32::from(byte) - 0.5) / 255.0).to_bits();
            (at.saturating_sub(64)..=at + 64).map(f32::from_bits)
        });
        for c in steps
            .chain(edges)
            .chain([-1.0, 2.0, f32::INFINITY, f32::NAN])
        {
            assert_eq!(srgb_byte(c), formula(c), "{c}");
        }
    }
}
