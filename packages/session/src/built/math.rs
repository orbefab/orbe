//! Small f64 vector and matrix types. Transcendentals go through `libm`, so every platform gives
//! the same bits.

use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub const fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub fn dot(self, o: V3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn norm(self) -> V3 {
        let l = self.len();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
    pub fn min(self, o: V3) -> V3 {
        v3(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    pub fn max(self, o: V3) -> V3 {
        v3(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    pub fn arr(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    pub fn f32(self) -> [f32; 3] {
        [self.x as f32, self.y as f32, self.z as f32]
    }
    pub fn from(a: [f64; 3]) -> V3 {
        v3(a[0], a[1], a[2])
    }
    pub fn get(self, i: usize) -> f64 {
        match i {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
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

/// Row-major 4x4, acting on column vectors: p' = M p.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct M4(pub [[f64; 4]; 4]);

impl M4 {
    pub const I: M4 = M4([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);

    pub fn mul(&self, o: &M4) -> M4 {
        let mut r = [[0.0; 4]; 4];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..4).map(|k| self.0[i][k] * o.0[k][j]).sum();
            }
        }
        M4(r)
    }
    pub fn translate(t: V3) -> M4 {
        let mut m = M4::I;
        m.0[0][3] = t.x;
        m.0[1][3] = t.y;
        m.0[2][3] = t.z;
        m
    }
    pub fn scale(s: f64) -> M4 {
        let mut m = M4::I;
        m.0[0][0] = s;
        m.0[1][1] = s;
        m.0[2][2] = s;
        m
    }
    pub fn scale3(s: V3) -> M4 {
        let mut m = M4::I;
        m.0[0][0] = s.x;
        m.0[1][1] = s.y;
        m.0[2][2] = s.z;
        m
    }
    pub fn quat(x: f64, y: f64, z: f64, w: f64) -> M4 {
        M4([
            [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y - z * w), 2.0 * (x * z + y * w), 0.0],
            [2.0 * (x * y + z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z - x * w), 0.0],
            [2.0 * (x * z - y * w), 2.0 * (y * z + x * w), 1.0 - 2.0 * (x * x + y * y), 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
    pub fn rot_x(a: f64) -> M4 {
        let (s, c) = (libm::sin(a), libm::cos(a));
        M4([[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }
    pub fn rot_y(a: f64) -> M4 {
        let (s, c) = (libm::sin(a), libm::cos(a));
        M4([[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }
    pub fn rot_z(a: f64) -> M4 {
        let (s, c) = (libm::sin(a), libm::cos(a));
        M4([[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]])
    }
    /// A placement: `at + Rz·Ry·Rx p`, the angles in degrees.
    pub fn placement(at: V3, rotate: V3) -> M4 {
        let d = std::f64::consts::PI / 180.0;
        M4::translate(at)
            .mul(&M4::rot_z(rotate.z * d))
            .mul(&M4::rot_y(rotate.y * d))
            .mul(&M4::rot_x(rotate.x * d))
    }
    pub fn point(&self, p: V3) -> V3 {
        let m = &self.0;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z + m[0][3],
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z + m[1][3],
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z + m[2][3],
        )
    }
    pub fn dir(&self, p: V3) -> V3 {
        let m = &self.0;
        v3(
            m[0][0] * p.x + m[0][1] * p.y + m[0][2] * p.z,
            m[1][0] * p.x + m[1][1] * p.y + m[1][2] * p.z,
            m[2][0] * p.x + m[2][1] * p.y + m[2][2] * p.z,
        )
    }
    /// The matrix that carries normals: the inverse transpose of the upper 3x3.
    pub fn normal_matrix(&self) -> M4 {
        let m = &self.0;
        let a = v3(m[0][0], m[1][0], m[2][0]);
        let b = v3(m[0][1], m[1][1], m[2][1]);
        let c = v3(m[0][2], m[1][2], m[2][2]);
        let r0 = b.cross(c);
        let r1 = c.cross(a);
        let r2 = a.cross(b);
        let det = a.dot(r0);
        let k = if det != 0.0 { 1.0 / det } else { 0.0 };
        // Rows r0, r1, r2 over det are A^-1; their transpose carries normals.
        M4([
            [r0.x * k, r1.x * k, r2.x * k, 0.0],
            [r0.y * k, r1.y * k, r2.y * k, 0.0],
            [r0.z * k, r1.z * k, r2.z * k, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
    /// Inverse of a rigid or uniformly scaled affine transform, in general form.
    pub fn inverse_affine(&self) -> M4 {
        let n = self.normal_matrix(); // (A^-1)^T
        let m = &self.0;
        let inv = [
            [n.0[0][0], n.0[1][0], n.0[2][0]],
            [n.0[0][1], n.0[1][1], n.0[2][1]],
            [n.0[0][2], n.0[1][2], n.0[2][2]],
        ];
        let t = v3(m[0][3], m[1][3], m[2][3]);
        let it = v3(
            -(inv[0][0] * t.x + inv[0][1] * t.y + inv[0][2] * t.z),
            -(inv[1][0] * t.x + inv[1][1] * t.y + inv[1][2] * t.z),
            -(inv[2][0] * t.x + inv[2][1] * t.y + inv[2][2] * t.z),
        );
        M4([
            [inv[0][0], inv[0][1], inv[0][2], it.x],
            [inv[1][0], inv[1][1], inv[1][2], it.y],
            [inv[2][0], inv[2][1], inv[2][2], it.z],
            [0.0, 0.0, 0.0, 1.0],
        ])
    }
}

/// Quaternion that turns unit `from` onto unit `to`, as three's `setFromUnitVectors`.
pub fn quat_from_units(from: V3, to: V3) -> M4 {
    let mut r = from.dot(to) + 1.0;
    let (x, y, z, w);
    if r < f64::EPSILON {
        r = 0.0;
        if from.x.abs() > from.z.abs() {
            x = -from.y;
            y = from.x;
            z = 0.0;
            w = r;
        } else {
            x = 0.0;
            y = -from.z;
            z = from.y;
            w = r;
        }
    } else {
        let c = from.cross(to);
        x = c.x;
        y = c.y;
        z = c.z;
        w = r;
    }
    let l = (x * x + y * y + z * z + w * w).sqrt();
    M4::quat(x / l, y / l, z / l, w / l)
}

/// sRGB hex such as `#d12b2b` to linear RGB, as three's `Color.set` does.
pub fn hex_linear(hex: &str) -> [f32; 3] {
    let h = hex.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255) as f32 / 255.0;
    [srgb_to_linear(p(0)), srgb_to_linear(p(2)), srgb_to_linear(p(4))]
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c < 0.04045 { c * 0.0773993808 } else { libm::powf(c * 0.9478672986 + 0.0521327014, 2.4) }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    if c < 0.0031308 { c * 12.92 } else { 1.055 * libm::powf(c, 0.41666) - 0.055 }
}

pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}
