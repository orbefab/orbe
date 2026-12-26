//! Trial. Groups a scene's parts into the rigid bodies the engine moves. Parts mounted on one
//! another move as one. A part that `turns`, `slides` or stands `loose` starts a body, and so
//! does what sits on a servo's horn. Parts on no such body stand still and need no weight.

use std::collections::BTreeMap;

use orbe_motion::math::{M3, V3};
use orbe_motion::{Body, Contact, Drive, DriveKind, Joint, Model, Piece, Pin, Plane};

use super::fit::mesh_triangles;
use super::footprint::{Aabb, BoxCache, Mat4};
use super::frame::Frame;
use super::mount::{Cache, Pose};
use super::{Circuit, ROOT, Written};
use crate::diagnostic::Code;
use crate::model::Ref;
use crate::motion::{How, Motion, Weight};

/// What starts a body: a scene part, or a joint of one that a servo turns.
type Key = (usize, Option<String>);

/// How far apart a pin's two ends may be drawn, in mm. The joints pull them together at once.
const LOOSE_PIN_MM: f64 = 0.5;

/// Mass, its first moment and its second moment about a frame's origin.
#[derive(Clone, Copy, Default)]
struct Heavy {
    mass: f64,
    first: V3,
    second: M3,
}

impl Heavy {
    fn add(&mut self, mass: f64, points: &[(V3, f64)]) {
        self.mass += mass;
        for (p, w) in points {
            for i in 0..3 {
                self.first[i] += mass * w * p[i];
                for j in 0..3 {
                    self.second[i][j] += mass * w * p[i] * p[j];
                }
            }
        }
    }

    /// A solid tetrahedron with one corner at the origin: its second moment is a twentieth of
    /// its corners' squares plus a twentieth of their sum's square.
    fn tetra(&mut self, corners: [V3; 3], density: f64) -> f64 {
        let [a, b, c] = corners;
        let volume = (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
            + a[2] * (b[0] * c[1] - b[1] * c[0]))
            / 6.0;
        let mass = volume * density;
        let sum = [0, 1, 2].map(|k| a[k] + b[k] + c[k]);
        self.mass += mass;
        for i in 0..3 {
            self.first[i] += mass * sum[i] / 4.0;
            for j in 0..3 {
                let squares = a[i] * a[j] + b[i] * b[j] + c[i] * c[j];
                self.second[i][j] += mass / 20.0 * (squares + sum[i] * sum[j]);
            }
        }
        volume
    }

    fn com(&self) -> V3 {
        self.first.map(|v| v / self.mass)
    }

    /// The inertia about the centre of mass.
    fn inertia(&self) -> M3 {
        let com = self.com();
        let about = |i: usize, j: usize| self.second[i][j] - self.mass * com[i] * com[j];
        let trace = about(0, 0) + about(1, 1) + about(2, 2);
        [0, 1, 2].map(|i| [0, 1, 2].map(|j| if i == j { trace } else { 0.0 } - about(i, j)))
    }
}

fn metres(p: [f64; 3]) -> V3 {
    p.map(|v| v * 1e-3)
}

struct Bodies<'m> {
    motion: &'m Motion,
    cache: Cache,
    boxes: BoxCache,
    index: BTreeMap<Key, usize>,
    /// Each body's frame in the scene at rest, in mm, with the parts it carries.
    found: Vec<(Frame, Vec<usize>)>,
    bodies: Vec<Body>,
    drives: Vec<Drive>,
}

impl Circuit<'_> {
    /// The scene's moving pieces, or `None` when it has none or a finding says why.
    pub(super) fn motion(&mut self, motion: &Motion, parts: &[Written]) -> Option<Model> {
        let mut all = Bodies {
            motion,
            cache: Cache::default(),
            boxes: BoxCache::default(),
            index: BTreeMap::new(),
            found: Vec::new(),
            bodies: Vec::new(),
            drives: Vec::new(),
        };
        let clean = self.out.is_empty();
        let tops: Vec<usize> = self.insts[ROOT].children.values().copied().collect();
        for inst in tops {
            if let Some(body) = self.body_of(inst, parts, &mut all) {
                all.found[body].1.push(inst);
            }
        }
        for body in 0..all.found.len() {
            self.weigh(body, &mut all);
        }
        let pins: Vec<Pin> = (motion.pins.iter())
            .filter_map(|ends| self.pin(ends, parts, &mut all))
            .collect();
        if motion.ground.is_empty()
            && let Some(loose) = motion.moves.iter().find(|m| matches!(m.how, How::Loose))
        {
            self.out.push(
                Code::Layout,
                loose.span,
                format!("`{}` is loose and nothing is under it", loose.name),
                "add \"ground\": [{ \"floor\": 0 }] to the scene's `motion`".into(),
            );
        }
        let Bodies { bodies, drives, .. } = all;
        (clean && self.out.is_empty() && !bodies.is_empty()).then(|| Model {
            engine: if motion.engine == "rapier" {
                orbe_motion::Engine::Rapier
            } else {
                orbe_motion::Engine::Own
            },
            tick_us: motion.tick_us,
            steps: motion.steps,
            bodies,
            pins,
            ground: (motion.ground.iter())
                .map(|&(normal, offset, friction)| Plane {
                    normal,
                    offset: offset * 1e-3,
                    friction,
                })
                .collect(),
            drives,
        })
    }

    /// The body a scene part moves with, or `None` when it stands still.
    fn body_of(&mut self, inst: usize, parts: &[Written], all: &mut Bodies) -> Option<usize> {
        let name = self.insts[inst].path.last()?.clone();
        let own = all.motion.moves.iter().find(|m| m.name == name);
        if let Some(&done) = all.index.get(&(inst, None)) {
            return Some(done);
        }
        // What carries it, and the frame of its joint in the scene, when a joint is between.
        let rest = Pose::default();
        let frame = self.scene_frame(inst, &rest, &mut all.cache)?;
        let mounted = self.mounted.get(&inst);
        let (top, joint) = match (mounted, self.seated.get(&inst), self.mated.get(&inst)) {
            (Some(m), ..) => (
                Some(m.top),
                m.on_joint().map(|joint| (m.target(), joint.to_string())),
            ),
            (_, Some(s), _) => {
                let board = s.contacts.first()?.board;
                (
                    self.insts[ROOT]
                        .children
                        .get(&self.insts[board].path[0])
                        .copied(),
                    None,
                )
            }
            (.., Some(m)) => (Some(m.top), None),
            _ => (None, None),
        };
        // The mount's own frame: the entry's `at` and `rotate` shift the part on it, not its axis.
        let axis = mounted.map_or(frame, |m| frame.then(&m.offset().inverse()));
        let parent = top.and_then(|top| self.body_of(top, parts, all));
        let near = |inside: &Frame| -> (V3, M3) {
            let at = parent.map_or(*inside, |p| all.found[p].0.inverse().then(inside));
            (metres(at.at), at.turn)
        };
        if let Some(own) = own {
            let joint = match own.how {
                How::Turns { range, friction } => Joint::Turn {
                    range: range.map(|r| r.map(f64::to_radians)),
                    friction: friction * 1e-3,
                },
                How::Slides { range, friction } => Joint::Slide {
                    range: range.map(|r| r.map(|v| v * 1e-3)),
                    friction,
                },
                How::Loose => Joint::Loose,
            };
            let frame = if matches!(own.how, How::Loose) {
                frame
            } else {
                axis
            };
            let (at, turn) = near(&frame);
            let body = all.start((inst, None), &name, parent, joint, at, turn, frame);
            if let Some((motor, ratio)) = &own.gear
                && let Some(kind) = self.motor(motor, *ratio, parts)
            {
                all.drives.push(Drive {
                    part: kind.0,
                    body,
                    kind: kind.1,
                });
            }
            return Some(body);
        }
        let Some((target, joint)) = joint else {
            return parent;
        };
        let servo = parts
            .iter()
            .find(|w| w.inst == target && w.fields["kind"] == "sg90");
        let Some(servo) = servo else {
            return parent;
        };
        let key = (target, Some(joint.clone()));
        if let Some(&done) = all.index.get(&key) {
            return Some(done);
        }
        let shown = self.joints_of(target, &mut all.cache).remove(&joint)?;
        let zero_deg = self.joint_value(target, &joint, &shown, &rest, &mut all.cache)?;
        let (at, turn) = near(&axis);
        let joint = Joint::Turn {
            range: None,
            friction: 0.0,
        };
        let body = all.start(key, &name, parent, joint, at, turn, axis);
        let part = servo.name.clone();
        all.drives.push(Drive {
            part,
            body,
            kind: DriveKind::Servo { zero_deg },
        });
        Some(body)
    }

    fn motor(&mut self, name: &Ref, ratio: f64, parts: &[Written]) -> Option<(String, DriveKind)> {
        let found = parts
            .iter()
            .find(|w| w.fields["kind"] == "dc_motor" && self.insts[w.inst].path == name.segs);
        let Some(found) = found else {
            self.out.push(
                Code::Layout,
                name.span,
                format!("`{}` is no motor", name.text),
                "name a DC motor in \"parts\"".into(),
            );
            return None;
        };
        let of = |key: &str| {
            let field = &found.fields[key];
            field
                .as_f64()
                .or_else(|| field["value"].as_f64())
                .unwrap_or(0.0)
        };
        Some((
            found.name.clone(),
            DriveKind::Motor {
                ratio,
                constant: of("motor_constant"),
                inertia: of("inertia"),
                friction: of("friction_torque"),
            },
        ))
    }

    /// Fills in what the body's parts weigh and where they touch the ground.
    fn weigh(&mut self, body: usize, all: &mut Bodies) {
        let (frame, insts) = all.found[body].clone();
        let mut heavy = Heavy::default();
        let mut touch: Option<Aabb> = None;
        for inst in insts {
            let Some(part) = self.part(inst) else {
                continue;
            };
            let (label, weight, wheel) = (part.label.clone(), part.mech.weight, part.mech.wheel);
            let glb = self.glb_bytes(part);
            let Some(placed) = self.scene_frame(inst, &Pose::default(), &mut all.cache) else {
                continue;
            };
            let inside = frame.inverse().then(&placed);
            let to_body = |p: [f64; 3]| metres(inside.point(p));
            let name = self.insts[inst].dotted();
            all.bodies[body].parts.push(Piece {
                name: name.clone(),
                at: metres(inside.at),
                turn: inside.turn,
            });
            let boxes =
                self.instance_boxes(inst, &Mat4::IDENTITY, &mut all.cache.trees, &mut all.boxes);
            let around = Aabb::union_all(&boxes);
            match (weight, around) {
                (Some(Weight::Grams(g)), Some(around)) => {
                    // An even box: eight points at a root of a third of the way to its corners.
                    let share = 1.0 / libm::sqrt(3.0);
                    let points = around.corners(share).map(|p| (to_body(p), 0.125));
                    heavy.add(g * 1e-3, &points);
                }
                (Some(Weight::Dense(density)), _) if glb.is_some() => {
                    let shape = glb.and_then(|glb| mesh_triangles(&glb).ok());
                    let mut volume = 0.0;
                    for tri in shape.iter().flat_map(|shape| &shape.tris) {
                        volume += heavy.tetra(tri.corners().map(to_body), density * 1e3);
                    }
                    if volume <= 0.0 {
                        self.no_weight(
                            inst,
                            &name,
                            &label,
                            "its model holds no closed solid to weigh",
                        );
                    }
                }
                (Some(_), _) => self.no_weight(inst, &name, &label, "it has no model to weigh"),
                (None, _) => self.no_weight(inst, &name, &label, "it has no `weight`"),
            }
            if let Some(wheel) = wheel {
                let rim = Contact::Rim {
                    at: to_body(wheel.at),
                    radius: wheel.radius * 1e-3,
                };
                all.bodies[body].contacts.push(rim);
            } else if let Some(around) = around {
                let corners = around.corners(1.0).map(|p| {
                    let p = inside.point(p);
                    Aabb { min: p, max: p }
                });
                let seen: Vec<Aabb> = corners.into_iter().chain(touch).collect();
                touch = Aabb::union_all(&seen);
            }
        }
        let to = &mut all.bodies[body];
        if let Some(touch) = touch.filter(|_| !all.motion.ground.is_empty()) {
            let points = touch.corners(1.0).map(|p| Contact::Point(metres(p)));
            to.contacts.extend(points);
        }
        if heavy.mass > 0.0 {
            to.mass = heavy.mass;
            to.com = heavy.com();
            to.inertia = heavy.inertia();
        }
    }

    fn no_weight(&mut self, inst: usize, name: &str, label: &str, why: &str) {
        let span = self.insts[inst].top_span;
        self.out.push(
            Code::Layout,
            span,
            format!("`{name}` moves and orbe does not know its weight: {why}"),
            format!("add \"weight\": {{ \"g\": 9 }} to the part file of {label}, as weighed"),
        );
    }

    fn pin(&mut self, ends: &[Ref; 2], parts: &[Written], all: &mut Bodies) -> Option<Pin> {
        let mut at = Vec::new();
        for end in ends {
            let (mount, part) = end.segs.split_last()?;
            let inst = (part.len() == 1)
                .then(|| self.insts[ROOT].children.get(&part[0]).copied())
                .flatten();
            let decl = inst.and_then(|inst| {
                self.part(inst)?
                    .mech
                    .mounts
                    .iter()
                    .find(|m| &m.name == mount)
                    .map(|m| m.at)
            });
            let (Some(inst), Some(decl)) = (inst, decl) else {
                self.out.push(
                    Code::Layout,
                    end.span,
                    format!("no part and mount is named `{}`", end.text),
                    "a pin joins two mounts, such as [\"rod.far\", \"lid.lug\"]".into(),
                );
                return None;
            };
            let frame = self.scene_frame(inst, &Pose::default(), &mut all.cache)?;
            let scene = frame.point(decl);
            let body = self.body_of(inst, parts, all);
            let inside = body.map_or(scene, |b| all.found[b].0.inverse().point(scene));
            at.push((body, metres(inside), scene));
        }
        let [(a, at_a, one), (b, at_b, other)] = at[..] else {
            return None;
        };
        let off = [0, 1, 2].map(|k| one[k] - other[k]);
        let gap = libm::sqrt(off[0] * off[0] + off[1] * off[1] + off[2] * off[2]);
        let wrong = if a == b {
            Some("already move as one".to_string())
        } else {
            (gap > LOOSE_PIN_MM).then(|| {
                format!(
                    "are {gap:.1} mm apart as the layout draws them, off by [{:.2}, {:.2}, {:.2}]",
                    off[0], off[1], off[2]
                )
            })
        };
        if let Some(wrong) = wrong {
            self.out.push(
                Code::Layout,
                ends[0].span,
                format!("`{}` and `{}` {wrong}", ends[0].text, ends[1].text),
                "place the pieces so that the pin's two mounts meet".into(),
            );
            return None;
        }
        Some(Pin { a, at_a, b, at_b })
    }
}

impl Bodies<'_> {
    #[allow(clippy::too_many_arguments)]
    fn start(
        &mut self,
        key: Key,
        name: &str,
        parent: Option<usize>,
        joint: Joint,
        at: V3,
        turn: M3,
        frame: Frame,
    ) -> usize {
        let body = self.bodies.len();
        self.index.insert(key, body);
        self.found.push((frame, Vec::new()));
        self.bodies.push(Body {
            name: name.into(),
            parent,
            joint,
            at,
            turn,
            mass: 0.0,
            com: [0.0; 3],
            inertia: [[0.0; 3]; 3],
            contacts: Vec::new(),
            parts: Vec::new(),
        });
        body
    }
}
