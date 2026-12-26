//! Trial. What moves in a build: rigid pieces in a tree of joints, the loops that close it, the
//! ground they touch, and the servos and motors that drive it. [`Rig::tick`] takes what the
//! circuit did since the last tick and gives back where each shaft is and what it asks of the
//! circuit. Lengths are metres, angles radians, and Z points up.
//!
//! [`own`] is the solver written for this trial. With the feature `rapier`, a model may ask for
//! Rapier instead, so one build runs on both.

pub mod math;
pub mod own;
#[cfg(feature = "rapier")]
pub mod rapier;
mod rig;

pub use rig::{In, Out, Reading, Rig};

use math::{M3, V3};
use serde::{Deserialize, Serialize};

pub const GRAVITY: f64 = 9.806_65;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// `own` or `rapier`.
    #[serde(default)]
    pub engine: Engine,
    /// Microseconds of simulated time between two exchanges with the circuit.
    pub tick_us: u64,
    /// Solver steps in a tick.
    pub steps: u32,
    /// Each parent before its children.
    pub bodies: Vec<Body>,
    pub pins: Vec<Pin>,
    pub ground: Vec<Plane>,
    pub drives: Vec<Drive>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Own,
    Rapier,
}

/// Parts that move as one. Its frame is its joint's, whose axis is Z.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Body {
    /// The scene part that carries the joint.
    pub name: String,
    /// The body it hangs from, or none for one joined to the world.
    pub parent: Option<usize>,
    pub joint: Joint,
    /// The joint's frame in the parent's, at joint value 0.
    pub at: V3,
    pub turn: M3,
    pub mass: f64,
    /// Centre of mass in the body's frame.
    pub com: V3,
    /// About the centre of mass, in the body's axes.
    pub inertia: M3,
    pub contacts: Vec<Contact>,
    /// The scene's parts it carries.
    #[serde(default)]
    pub parts: Vec<Piece>,
}

/// A scene part's frame in its body's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub name: String,
    pub at: V3,
    pub turn: M3,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Joint {
    /// Turns about Z. `friction` is N*m at any speed.
    Turn {
        range: Option<[f64; 2]>,
        friction: f64,
    },
    /// Slides along Z. `friction` is N at any speed.
    Slide {
        range: Option<[f64; 2]>,
        friction: f64,
    },
    /// Moves freely, from `at` and `turn` in the world.
    Loose,
}

impl Joint {
    pub fn freedoms(&self) -> usize {
        match self {
            Joint::Loose => 6,
            _ => 1,
        }
    }
    pub fn range(&self) -> Option<[f64; 2]> {
        match *self {
            Joint::Turn { range, .. } | Joint::Slide { range, .. } => range,
            Joint::Loose => None,
        }
    }
    pub fn friction(&self) -> f64 {
        match *self {
            Joint::Turn { friction, .. } | Joint::Slide { friction, .. } => friction,
            Joint::Loose => 0.0,
        }
    }
}

/// Where a body can touch the ground.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Contact {
    Point(V3),
    /// A wheel's rim around the body's Z axis, in the middle of its tread.
    Rim {
        at: V3,
        radius: f64,
    },
}

/// Two points, one on each body or on the world, held together: how a loop closes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub a: Option<usize>,
    pub at_a: V3,
    pub b: Option<usize>,
    pub at_b: V3,
}

/// Solid below a plane: the points `p` with `normal . p < offset`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plane {
    pub normal: V3,
    pub offset: f64,
    pub friction: f64,
}

/// A part of the circuit that turns a body's joint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    /// The engine part, such as `servo` or `motor`.
    pub part: String,
    pub body: usize,
    pub kind: DriveKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DriveKind {
    /// A hobby servo, by its output shaft. At joint value 0 the shaft is at `zero_deg`.
    Servo { zero_deg: f64 },
    /// A motor that turns `ratio` times for each turn of the joint. The constants are the
    /// motor's own, at its shaft.
    Motor {
        ratio: f64,
        constant: f64,
        inertia: f64,
        friction: f64,
    },
}

/// What pushes one joint over a step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Push {
    pub torque: f64,
    /// N*m*s/rad, against the joint's speed.
    pub damping: f64,
    pub friction: f64,
    /// The drive's own inertia, as the joint feels it.
    pub inertia: f64,
}

/// A solver, one step at a time. `push` has one entry per body.
pub trait Solver: Send {
    fn step(&mut self, dt: f64, push: &[Push]);
    /// The joint's value and speed. A loose body gives its height and its speed along X.
    fn joint(&self, body: usize) -> [f64; 2];
    /// The body's frame in the world.
    fn pose(&self, body: usize) -> (V3, M3);
}
