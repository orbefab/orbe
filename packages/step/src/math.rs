//! Vectors, frames and placements in millimetres.

use std::ops::{Add, Mul, Neg, Sub};

pub use std::f64::consts::PI;
/// One full turn.
pub const TAU: f64 = 2.0 * PI;

/// Sine and cosine that give the same bits on every machine.
pub fn sin_cos(a: f64) -> (f64, f64) {
    libm::sincos(a)
}

/// A point or a direction in space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// Makes a [`V3`].
pub const fn v3(x: f64, y: f64, z: f64) -> V3 {
    V3 { x, y, z }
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
    fn mul(self, k: f64) -> V3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}

impl Neg for V3 {
    type Output = V3;
    fn neg(self) -> V3 {
        self * -1.0
    }
}

impl V3 {
    pub fn dot(self, o: V3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn cross(self, o: V3) -> V3 {
        v3(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }

    pub fn dist(self, o: V3) -> f64 {
        (self - o).len()
    }

    /// The direction with length one, or nothing for a zero or broken vector.
    pub fn unit(self) -> Option<V3> {
        let l = self.len();
        (l > 1e-300 && l.is_finite()).then(|| self * (1.0 / l))
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    pub fn array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    /// Any direction square to this unit vector.
    pub fn square(self) -> V3 {
        let a = if self.x.abs() < 0.6 {
            v3(1.0, 0.0, 0.0)
        } else {
            v3(0.0, 1.0, 0.0)
        };
        (a - self * a.dot(self)).unit().unwrap_or(a)
    }
}

/// An origin with three square unit axes, right-handed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub o: V3,
    pub x: V3,
    pub y: V3,
    pub z: V3,
}

impl Frame {
    pub const WORLD: Frame = Frame {
        o: v3(0.0, 0.0, 0.0),
        x: v3(1.0, 0.0, 0.0),
        y: v3(0.0, 1.0, 0.0),
        z: v3(0.0, 0.0, 1.0),
    };

    /// The frame at `o` whose z is `z` and whose x is `x` made square to it.
    pub fn new(o: V3, z: Option<V3>, x: Option<V3>) -> Frame {
        let z = z.and_then(V3::unit).unwrap_or(Frame::WORLD.z);
        let x = x
            .map(|x| x - z * x.dot(z))
            .filter(|x| x.len() > 1e-9)
            .and_then(V3::unit)
            .unwrap_or_else(|| z.square());
        Frame {
            o,
            x,
            y: z.cross(x),
            z,
        }
    }

    /// A point's coordinates in this frame.
    pub fn local(&self, p: V3) -> V3 {
        let d = p - self.o;
        v3(d.dot(self.x), d.dot(self.y), d.dot(self.z))
    }

    /// The point at these coordinates.
    pub fn point(&self, p: V3) -> V3 {
        self.o + self.dir(p)
    }

    /// The direction with these coordinates.
    pub fn dir(&self, p: V3) -> V3 {
        self.x * p.x + self.y * p.y + self.z * p.z
    }
}

/// A placement: three columns and an offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: V3,
    pub y: V3,
    pub z: V3,
    pub o: V3,
}

impl Placement {
    pub const IDENTITY: Placement = Placement {
        x: v3(1.0, 0.0, 0.0),
        y: v3(0.0, 1.0, 0.0),
        z: v3(0.0, 0.0, 1.0),
        o: v3(0.0, 0.0, 0.0),
    };

    pub fn dir(&self, d: V3) -> V3 {
        self.x * d.x + self.y * d.y + self.z * d.z
    }

    pub fn point(&self, p: V3) -> V3 {
        self.o + self.dir(p)
    }

    /// This placement after `inner`.
    pub fn after(&self, inner: &Placement) -> Placement {
        Placement {
            x: self.dir(inner.x),
            y: self.dir(inner.y),
            z: self.dir(inner.z),
            o: self.point(inner.o),
        }
    }

    /// The placement that undoes this one, or nothing when it is flat.
    pub fn inverse(&self) -> Option<Placement> {
        let det = self.det();
        if det.abs() < 1e-30 || !det.is_finite() {
            return None;
        }
        let k = 1.0 / det;
        let a = self.y.cross(self.z) * k;
        let b = self.z.cross(self.x) * k;
        let c = self.x.cross(self.y) * k;
        let m = Placement {
            x: v3(a.x, b.x, c.x),
            y: v3(a.y, b.y, c.y),
            z: v3(a.z, b.z, c.z),
            o: V3::default(),
        };
        Some(Placement {
            o: -m.dir(self.o),
            ..m
        })
    }

    /// Negative when the placement mirrors.
    pub fn det(&self) -> f64 {
        self.x.dot(self.y.cross(self.z))
    }

    pub fn is_identity(&self) -> bool {
        let i = Placement::IDENTITY;
        [
            self.x - i.x,
            self.y - i.y,
            self.z - i.z,
            self.o - i.o,
        ]
        .iter()
        .all(|d| d.len() < 1e-12)
    }
}

impl From<Frame> for Placement {
    fn from(f: Frame) -> Placement {
        Placement {
            x: f.x,
            y: f.y,
            z: f.z,
            o: f.o,
        }
    }
}

/// The box around a set of points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: V3,
    pub max: V3,
}

impl Bounds {
    pub const EMPTY: Bounds = Bounds {
        min: v3(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        max: v3(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    };

    pub fn add(&mut self, p: V3) {
        self.min = v3(
            self.min.x.min(p.x),
            self.min.y.min(p.y),
            self.min.z.min(p.z),
        );
        self.max = v3(
            self.max.x.max(p.x),
            self.max.y.max(p.y),
            self.max.z.max(p.z),
        );
    }

    /// The length of the box's diagonal, zero for an empty box.
    pub fn diagonal(&self) -> f64 {
        let d = self.max - self.min;
        if d.is_finite() { d.len() } else { 0.0 }
    }
}
