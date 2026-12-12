//! A rigid frame, a turn and a shift, as a layout, a mate and a mount place a part. The trig is
//! `libm`'s, so a placement has the same bits on every target.

use super::plug::{compose, rotation, round, turn};
use super::view::Placement;

pub(super) type Matrix = [[f64; 3]; 3];

/// A rotation and a shift: a point `p` in the frame lands at `turn * p + at`.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    pub(super) turn: Matrix,
    pub(super) at: [f64; 3],
}

impl Frame {
    pub(super) fn of(at: [f64; 3], rotate: [f64; 3]) -> Frame {
        Frame {
            turn: rotation(rotate),
            at,
        }
    }

    pub(super) fn placed(placement: Placement) -> Frame {
        Frame::of(placement.at, placement.rotate)
    }

    /// `inner` placed in this frame.
    pub(super) fn then(&self, inner: &Frame) -> Frame {
        Frame {
            turn: compose(&self.turn, &inner.turn),
            at: self.point(inner.at),
        }
    }

    pub(super) fn inverse(&self) -> Frame {
        let back = [0, 1, 2].map(|r| [0, 1, 2].map(|c| self.turn[c][r]));
        let at = turn(&back, self.at).map(|v| -v);
        Frame { turn: back, at }
    }

    /// Where the frame's point `p` lands.
    pub(super) fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let moved = turn(&self.turn, p);
        [0, 1, 2].map(|k| self.at[k] + moved[k])
    }

    /// The frame's X, Y and Z axes, each a unit vector in the frame it sits in.
    pub(super) fn axes(&self) -> [[f64; 3]; 3] {
        [0, 1, 2].map(|c| [0, 1, 2].map(|r| self.turn[r][c]))
    }

    /// As a layout writes it: `at`, and `rotate` about fixed X, then Y, then Z.
    pub(super) fn placement(&self) -> Placement {
        let m = &self.turn;
        let ry = libm::asin((-m[2][0]).clamp(-1.0, 1.0));
        let (rx, rz) = if libm::cos(ry).abs() > 1e-9 {
            (libm::atan2(m[2][1], m[2][2]), libm::atan2(m[1][0], m[0][0]))
        } else {
            (libm::atan2(-m[1][2], m[1][1]), 0.0)
        };
        Placement {
            at: self.at.map(round),
            rotate: [rx, ry, rz].map(|a| round(a.to_degrees())),
        }
    }
}

/// A right-handed turn of `deg` degrees about `axis`, a unit vector.
pub(super) fn about(axis: [f64; 3], deg: f64) -> Matrix {
    let (s, c) = libm::sincos(deg.to_radians());
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}
