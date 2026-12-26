//! A model between the circuit and the solver: what each drive's electrical side did over a tick
//! becomes torque on its joint, and the joint's motion becomes what the drive asks next.

use crate::math::{V3, compose, quaternion, turn};
use crate::{Drive, DriveKind, Engine, Joint, Model, Push, Solver, own};

/// Tower Pro's SG90 page gives 1.8 kgf*cm of stall torque at 4.8 V.
const STALL_NM: f64 = 0.176_52;
/// 0.12 s per 60 degrees at 4.8 V, the same page, in rad/s.
const FREE_RAD_S: f64 = 8.726_646;
const RATED_V: f64 = 4.8;
/// SunFounder SF0180 at 4.8 V: 520 mA stalled, 140 mA running free and 5 mA stopped, so the
/// motor inside takes 515 mA and 135 mA.
const HOLD_A: f64 = 0.005;
const STALL_A: f64 = 0.515;
const FREE_A: f64 = 0.135;
/// The motor inside a servo, seen at the output shaft. The four numbers above fix all of it.
const OHM: f64 = RATED_V / STALL_A;
const NM_PER_A: f64 = STALL_NM / (STALL_A - FREE_A);
const FRICTION_NM: f64 = NM_PER_A * FREE_A;
const V_PER_RAD_S: f64 = (RATED_V - FREE_A * OHM) / FREE_RAD_S;
/// Estimate: a 3e-9 kg*m^2 rotor behind about 300 to 1.
const SERVO_INERTIA: f64 = 2.7e-4;
/// Estimate: the error, in degrees, at which the controller drives its motor all the time.
const BAND_DEG: f64 = 5.0;
/// Under this supply the controller drives nothing, as the `sg90` model says.
const SERVO_FLOOR_V: f64 = 2.995;
/// Fully driven and slower than this, for this long, is stalled.
const STALLED_RAD_S: f64 = 0.02;
const STALLED_S: f64 = 1.0;

/// What a drive's electrical side did since the last tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum In {
    /// The angle the pulses ask for, or none while they are idle, and the supply.
    Servo {
        command_deg: Option<f64>,
        volts: f64,
    },
    /// The winding's mean current.
    Motor { amps: f64 },
}

/// What a drive asks of the circuit until the next tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    Servo {
        deg: f64,
        amps: f64,
        stalled: bool,
    },
    /// The speed the motor's own shaft has at the next tick.
    Motor {
        rad_s: f64,
    },
}

/// One body for a page or a test.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub name: String,
    pub at: [f64; 3],
    /// `[x, y, z, w]`.
    pub turn: [f64; 4],
    /// Radians for a joint that turns, metres for one that slides, and the height of a loose
    /// body, each with its speed.
    pub joint: [f64; 2],
    pub turns: bool,
    /// N*m its drive put into the joint over the last step, friction taken off.
    pub torque: f64,
}

pub struct Rig {
    model: Model,
    solver: Box<dyn Solver>,
    ticks: u64,
    torque: Vec<f64>,
    /// How long each drive has been stalled.
    stuck: Vec<f64>,
    /// Each motor's speed at the last tick.
    speed: Vec<f64>,
}

impl Rig {
    pub fn new(model: Model) -> Result<Rig, String> {
        let solver: Box<dyn Solver> = match model.engine {
            Engine::Own => Box::new(own::Own::new(&model)),
            #[cfg(feature = "rapier")]
            Engine::Rapier => Box::new(crate::rapier::Rapier::new(&model)),
            #[cfg(not(feature = "rapier"))]
            Engine::Rapier => return Err("this build of orbe holds no Rapier".into()),
        };
        Ok(Rig {
            torque: vec![0.0; model.bodies.len()],
            stuck: vec![0.0; model.drives.len()],
            speed: vec![0.0; model.drives.len()],
            solver,
            ticks: 0,
            model,
        })
    }

    pub fn drives(&self) -> &[Drive] {
        &self.model.drives
    }

    /// The time of the next tick, in picoseconds.
    pub fn next_ps(&self) -> u64 {
        (self.ticks + 1) * self.model.tick_us * 1_000_000
    }

    /// Moves everything over one tick. `inputs` and the answer are in the order of `drives`.
    pub fn tick(&mut self, inputs: &[In]) -> Vec<Out> {
        self.ticks += 1;
        let tick = self.model.tick_us as f64 * 1e-6;
        let dt = tick / f64::from(self.model.steps);
        let mut amps = vec![0.0; inputs.len()];
        for _ in 0..self.model.steps {
            let mut push = vec![Push::default(); self.model.bodies.len()];
            for (k, (drive, input)) in self.model.drives.iter().zip(inputs).enumerate() {
                let [q, v] = self.solver.joint(drive.body);
                push[drive.body] = match (drive.kind, *input) {
                    (DriveKind::Servo { zero_deg }, In::Servo { command_deg, volts }) => {
                        let on = match command_deg {
                            Some(to) if volts >= SERVO_FLOOR_V => {
                                ((to - zero_deg - q.to_degrees()) / BAND_DEG).clamp(-1.0, 1.0)
                            }
                            _ => 0.0,
                        };
                        // The bridge drives for a share of the time and brakes for the rest.
                        let share = on.abs();
                        let brakes = if share > 0.0 {
                            NM_PER_A * V_PER_RAD_S / OHM
                        } else {
                            0.0
                        };
                        let winding = (on * volts - V_PER_RAD_S * v) / OHM;
                        amps[k] += (winding * on).max(0.0) / f64::from(self.model.steps);
                        let slow = share > 0.999 && v.abs() < STALLED_RAD_S;
                        self.stuck[k] = if slow { self.stuck[k] + dt } else { 0.0 };
                        Push {
                            torque: NM_PER_A * on * volts / OHM,
                            damping: brakes,
                            friction: FRICTION_NM,
                            inertia: SERVO_INERTIA,
                        }
                    }
                    (
                        DriveKind::Motor {
                            ratio,
                            constant,
                            inertia,
                            friction,
                        },
                        In::Motor { amps },
                    ) => Push {
                        torque: ratio * constant * amps,
                        damping: 0.0,
                        friction: ratio.abs() * friction,
                        inertia: ratio * ratio * inertia,
                    },
                    _ => unreachable!("each drive takes its own kind of input"),
                };
                self.torque[drive.body] = push[drive.body].torque - push[drive.body].damping * v;
            }
            self.solver.step(dt, &push);
        }
        (self.model.drives.iter().enumerate())
            .map(|(k, drive)| {
                let [q, v] = self.solver.joint(drive.body);
                match drive.kind {
                    DriveKind::Servo { zero_deg } => Out::Servo {
                        deg: q.to_degrees() + zero_deg,
                        amps: HOLD_A + amps[k],
                        stalled: self.stuck[k] >= STALLED_S,
                    },
                    DriveKind::Motor { ratio, .. } => {
                        // The circuit takes this tick's current now, so it runs one tick ahead:
                        // it gets the speed the shaft will have at the next one.
                        let speed = ratio * v;
                        let ahead = speed + (speed - self.speed[k]);
                        self.speed[k] = speed;
                        Out::Motor { rad_s: ahead }
                    }
                }
            })
            .collect()
    }

    /// Each scene part's name, place in metres and turn in the scene.
    pub fn pieces(&self) -> impl Iterator<Item = (&str, V3, [f64; 4])> {
        self.model.bodies.iter().enumerate().flat_map(|(i, body)| {
            let (at, own) = self.solver.pose(i);
            body.parts.iter().map(move |piece| {
                let moved = turn(&own, piece.at);
                let place = [0, 1, 2].map(|k| at[k] + moved[k]);
                (
                    piece.name.as_str(),
                    place,
                    quaternion(&compose(&own, &piece.turn)),
                )
            })
        })
    }

    /// `x`, `y` or `z` of a part in metres, or the `turn` in degrees of one that turns.
    pub fn value(&self, part: &str, what: &str) -> Option<f64> {
        if what == "turn" {
            let i = self.model.bodies.iter().position(|b| b.name == part)?;
            return Some(self.solver.joint(i)[0].to_degrees());
        }
        let axis = ["x", "y", "z"].iter().position(|name| *name == what)?;
        self.pieces()
            .find(|(name, ..)| *name == part)
            .map(|(_, at, _)| at[axis])
    }

    pub fn readings(&self) -> Vec<Reading> {
        (self.model.bodies.iter().enumerate())
            .map(|(i, body)| {
                let (at, turn) = self.solver.pose(i);
                Reading {
                    name: body.name.clone(),
                    at,
                    turn: quaternion(&turn),
                    joint: self.solver.joint(i),
                    turns: matches!(body.joint, Joint::Turn { .. }),
                    torque: self.torque[i],
                }
            })
            .collect()
    }
}
