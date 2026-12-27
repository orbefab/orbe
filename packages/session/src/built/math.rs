//! The little 3D math the scene build needs, in f64 and with three.js's own formulas, so a
//! viewer that draws the built scene with three.js lands every point where the build put it.

/// A point or a direction.
pub(crate) type V3 = [f64; 3];

pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(a: V3, by: f64) -> V3 {
    [a[0] * by, a[1] * by, a[2] * by]
}

pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn length(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// `a` scaled to length 1, or `a` itself at length 0, as three's `normalize`.
pub(crate) fn normalize(a: V3) -> V3 {
    let length = length(a);
    if length == 0.0 {
        a
    } else {
        scale(a, 1.0 / length)
    }
}

/// `point` moved `distance` along `axis`.
pub(crate) fn along(point: V3, axis: V3, distance: f64) -> V3 {
    add(point, scale(axis, distance))
}

/// A 4x4 transform, column-major as three's `Matrix4.elements`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct M4(pub(crate) [f64; 16]);

impl M4 {
    pub(crate) const IDENTITY: M4 = M4([
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]);

    /// `self · other`, as three's `multiplyMatrices(self, other)`.
    pub(crate) fn mul(&self, other: &M4) -> M4 {
        let (a, b) = (&self.0, &other.0);
        let mut out = [0.0; 16];
        for row in 0..4 {
            for column in 0..4 {
                out[column * 4 + row] = a[row] * b[column * 4]
                    + a[4 + row] * b[column * 4 + 1]
                    + a[8 + row] * b[column * 4 + 2]
                    + a[12 + row] * b[column * 4 + 3];
            }
        }
        M4(out)
    }

    /// A uniform scale.
    pub(crate) fn scaling(by: f64) -> M4 {
        let mut m = M4::IDENTITY;
        m.0[0] = by;
        m.0[5] = by;
        m.0[10] = by;
        m
    }

    /// Translation, rotation as a unit quaternion `[x, y, z, w]`, then scale, as three's
    /// `compose`.
    pub(crate) fn compose(at: V3, turn: [f64; 4], size: V3) -> M4 {
        let [x, y, z, w] = turn;
        let (x2, y2, z2) = (x + x, y + y, z + z);
        let (xx, xy, xz) = (x * x2, x * y2, x * z2);
        let (yy, yz, zz) = (y * y2, y * z2, z * z2);
        let (wx, wy, wz) = (w * x2, w * y2, w * z2);
        let [sx, sy, sz] = size;
        M4([
            (1.0 - (yy + zz)) * sx,
            (xy + wz) * sx,
            (xz - wy) * sx,
            0.0,
            (xy - wz) * sy,
            (1.0 - (xx + zz)) * sy,
            (yz + wx) * sy,
            0.0,
            (xz + wy) * sz,
            (yz - wx) * sz,
            (1.0 - (xx + yy)) * sz,
            0.0,
            at[0],
            at[1],
            at[2],
            1.0,
        ])
    }

    /// A turn of `x`, `y` and `z` radians about the fixed X, then Y, then Z axes, R = Rz·Ry·Rx,
    /// at `at`, as three's `makeRotationFromEuler` in order `ZYX` with the position set after.
    pub(crate) fn euler_zyx(at: V3, [x, y, z]: V3) -> M4 {
        let (a, b) = (libm::cos(x), libm::sin(x));
        let (c, d) = (libm::cos(y), libm::sin(y));
        let (e, f) = (libm::cos(z), libm::sin(z));
        let (ae, af, be, bf) = (a * e, a * f, b * e, b * f);
        M4([
            c * e,
            c * f,
            -d,
            0.0,
            be * d - af,
            bf * d + ae,
            b * c,
            0.0,
            ae * d + bf,
            af * d - be,
            a * c,
            0.0,
            at[0],
            at[1],
            at[2],
            1.0,
        ])
    }

    /// The inverse, as three's `invert`, or all zeros when there is none.
    pub(crate) fn invert(&self) -> M4 {
        let te = &self.0;
        let (n11, n21, n31, n41) = (te[0], te[1], te[2], te[3]);
        let (n12, n22, n32, n42) = (te[4], te[5], te[6], te[7]);
        let (n13, n23, n33, n43) = (te[8], te[9], te[10], te[11]);
        let (n14, n24, n34, n44) = (te[12], te[13], te[14], te[15]);
        let t11 =
            n23 * n34 * n42 - n24 * n33 * n42 + n24 * n32 * n43 - n22 * n34 * n43 - n23 * n32 * n44
                + n22 * n33 * n44;
        let t12 =
            n14 * n33 * n42 - n13 * n34 * n42 - n14 * n32 * n43 + n12 * n34 * n43 + n13 * n32 * n44
                - n12 * n33 * n44;
        let t13 =
            n13 * n24 * n42 - n14 * n23 * n42 + n14 * n22 * n43 - n12 * n24 * n43 - n13 * n22 * n44
                + n12 * n23 * n44;
        let t14 =
            n14 * n23 * n32 - n13 * n24 * n32 - n14 * n22 * n33 + n12 * n24 * n33 + n13 * n22 * n34
                - n12 * n23 * n34;
        let det = n11 * t11 + n21 * t12 + n31 * t13 + n41 * t14;
        if det == 0.0 {
            return M4([0.0; 16]);
        }
        let inv = 1.0 / det;
        M4([
            t11 * inv,
            (n24 * n33 * n41 - n23 * n34 * n41 - n24 * n31 * n43
                + n21 * n34 * n43
                + n23 * n31 * n44
                - n21 * n33 * n44)
                * inv,
            (n22 * n34 * n41 - n24 * n32 * n41 + n24 * n31 * n42
                - n21 * n34 * n42
                - n22 * n31 * n44
                + n21 * n32 * n44)
                * inv,
            (n23 * n32 * n41 - n22 * n33 * n41 - n23 * n31 * n42
                + n21 * n33 * n42
                + n22 * n31 * n43
                - n21 * n32 * n43)
                * inv,
            t12 * inv,
            (n13 * n34 * n41 - n14 * n33 * n41 + n14 * n31 * n43
                - n11 * n34 * n43
                - n13 * n31 * n44
                + n11 * n33 * n44)
                * inv,
            (n14 * n32 * n41 - n12 * n34 * n41 - n14 * n31 * n42
                + n11 * n34 * n42
                + n12 * n31 * n44
                - n11 * n32 * n44)
                * inv,
            (n12 * n33 * n41 - n13 * n32 * n41 + n13 * n31 * n42
                - n11 * n33 * n42
                - n12 * n31 * n43
                + n11 * n32 * n43)
                * inv,
            t13 * inv,
            (n14 * n23 * n41 - n13 * n24 * n41 - n14 * n21 * n43
                + n11 * n24 * n43
                + n13 * n21 * n44
                - n11 * n23 * n44)
                * inv,
            (n12 * n24 * n41 - n14 * n22 * n41 + n14 * n21 * n42
                - n11 * n24 * n42
                - n12 * n21 * n44
                + n11 * n22 * n44)
                * inv,
            (n13 * n22 * n41 - n12 * n23 * n41 - n13 * n21 * n42
                + n11 * n23 * n42
                + n12 * n21 * n43
                - n11 * n22 * n43)
                * inv,
            t14 * inv,
            (n13 * n24 * n31 - n14 * n23 * n31 + n14 * n21 * n33
                - n11 * n24 * n33
                - n13 * n21 * n34
                + n11 * n23 * n34)
                * inv,
            (n14 * n22 * n31 - n12 * n24 * n31 - n14 * n21 * n32
                + n11 * n24 * n32
                + n12 * n21 * n34
                - n11 * n22 * n34)
                * inv,
            (n12 * n23 * n31 - n13 * n22 * n31 + n13 * n21 * n32
                - n11 * n23 * n32
                - n12 * n21 * n33
                + n11 * n22 * n33)
                * inv,
        ])
    }

    /// `point` transformed, as three's `Vector3.applyMatrix4`.
    pub(crate) fn point(&self, [x, y, z]: V3) -> V3 {
        let e = &self.0;
        let w = 1.0 / (e[3] * x + e[7] * y + e[11] * z + e[15]);
        [
            (e[0] * x + e[4] * y + e[8] * z + e[12]) * w,
            (e[1] * x + e[5] * y + e[9] * z + e[13]) * w,
            (e[2] * x + e[6] * y + e[10] * z + e[14]) * w,
        ]
    }

    /// `direction` turned and scaled to length 1, as three's `transformDirection`.
    pub(crate) fn direction(&self, [x, y, z]: V3) -> V3 {
        let e = &self.0;
        normalize([
            e[0] * x + e[4] * y + e[8] * z,
            e[1] * x + e[5] * y + e[9] * z,
            e[2] * x + e[6] * y + e[10] * z,
        ])
    }
}

/// An axis-aligned box, empty until a point is added.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Aabb {
    pub(crate) min: V3,
    pub(crate) max: V3,
}

impl Aabb {
    pub(crate) const EMPTY: Aabb = Aabb {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
    };

    pub(crate) fn is_empty(&self) -> bool {
        self.max[0] < self.min[0] || self.max[1] < self.min[1] || self.max[2] < self.min[2]
    }

    pub(crate) fn add(&mut self, point: V3) {
        self.union(&Aabb {
            min: point,
            max: point,
        });
    }

    pub(crate) fn union(&mut self, other: &Aabb) {
        for axis in 0..3 {
            self.min[axis] = self.min[axis].min(other.min[axis]);
            self.max[axis] = self.max[axis].max(other.max[axis]);
        }
    }

    /// The box around this box's eight corners transformed, as three's `Box3.applyMatrix4`.
    pub(crate) fn transformed(&self, matrix: &M4) -> Aabb {
        if self.is_empty() {
            return *self;
        }
        let mut out = Aabb::EMPTY;
        for corner in 0..8 {
            let pick = |axis: usize| {
                if corner >> axis & 1 == 0 {
                    self.min[axis]
                } else {
                    self.max[axis]
                }
            };
            out.add(matrix.point([pick(0), pick(1), pick(2)]));
        }
        out
    }
}
