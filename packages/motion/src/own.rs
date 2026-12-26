//! The trial's own solver. The state is one number per joint, so a joint never drifts apart and
//! a light motor on a heavy arm is no harder than two like weights. Each step solves the smooth
//! motion with one Cholesky factor, then the loops, stops, friction and contacts as impulses
//! with bounds, by projected Gauss-Seidel on the small dense system between them.

use crate::math::{
    M3, V3, about, add, compose, cross, dot, norm, scale, squared, sub, transpose, turn, z_axis,
};
use crate::{Contact, GRAVITY, Joint, Model, Push, Solver};

/// The share of an overlap or a loop's gap a step takes back.
const RECOVER: f64 = 0.2;
/// A contact is looked at from this far, in metres, so a step never passes through one.
const NEAR: f64 = 0.004;
const MOST_SWEEPS: usize = 400;

pub struct Own {
    model: Model,
    /// The first freedom of each body, and the count at the end.
    first: Vec<usize>,
    /// The freedoms that move each body, its own last.
    moves: Vec<Vec<usize>>,
    q: Vec<f64>,
    v: Vec<f64>,
    /// Each body's frame, kept for a loose body and worked out for the rest.
    pose: Vec<(V3, M3)>,
}

/// How one freedom moves a body: its turning, and the velocity of a point `p` as
/// `line + spin x (p - about)`.
#[derive(Clone, Copy)]
struct Motion {
    spin: V3,
    line: V3,
    about: V3,
}

impl Motion {
    fn at(&self, p: V3) -> V3 {
        add(self.line, cross(self.spin, sub(p, self.about)))
    }
}

/// One impulse: it holds `row . v` at or above `target` within its bounds.
struct Row {
    j: Vec<f64>,
    target: f64,
    bound: Bound,
}

enum Bound {
    Free,
    Push,
    Within(f64),
    /// Friction: up to `mu` times the impulse of row `of`.
    Share {
        mu: f64,
        of: usize,
    },
}

impl Own {
    pub fn new(model: &Model) -> Own {
        let mut first = vec![0];
        let mut moves: Vec<Vec<usize>> = Vec::new();
        for body in &model.bodies {
            let start = first[first.len() - 1];
            let count = body.joint.freedoms();
            let mut own = body.parent.map_or(Vec::new(), |p| moves[p].clone());
            own.extend(start..start + count);
            moves.push(own);
            first.push(start + count);
        }
        let count = first[model.bodies.len()];
        let mut own = Own {
            pose: model.bodies.iter().map(|b| (b.at, b.turn)).collect(),
            model: model.clone(),
            first,
            moves,
            q: vec![0.0; count],
            v: vec![0.0; count],
        };
        own.place();
        own
    }

    /// Works out each jointed body's frame from the joint values.
    fn place(&mut self) {
        for (i, body) in self.model.bodies.iter().enumerate() {
            if matches!(body.joint, Joint::Loose) {
                continue;
            }
            let (at, facing) = match body.parent {
                Some(p) => {
                    let (at, facing) = self.pose[p];
                    (
                        add(at, turn(&facing, body.at)),
                        compose(&facing, &body.turn),
                    )
                }
                None => (body.at, body.turn),
            };
            let q = self.q[self.first[i]];
            self.pose[i] = match body.joint {
                Joint::Turn { .. } => (at, compose(&facing, &about([0.0, 0.0, 1.0], q))),
                _ => (add(at, scale(z_axis(&facing), q)), facing),
            };
        }
    }

    fn motions(&self) -> Vec<Motion> {
        let mut out = Vec::with_capacity(self.q.len());
        for (i, body) in self.model.bodies.iter().enumerate() {
            let (at, facing) = &self.pose[i];
            let (z, none) = (z_axis(facing), [0.0; 3]);
            match body.joint {
                Joint::Turn { .. } => out.push(Motion {
                    spin: z,
                    line: none,
                    about: *at,
                }),
                Joint::Slide { .. } => out.push(Motion {
                    spin: none,
                    line: z,
                    about: *at,
                }),
                Joint::Loose => {
                    let unit = crate::math::IDENTITY;
                    out.extend(unit.map(|line| Motion {
                        spin: none,
                        line,
                        about: *at,
                    }));
                    out.extend(unit.map(|spin| Motion {
                        spin,
                        line: none,
                        about: *at,
                    }));
                }
            }
        }
        out
    }

    /// The velocity of point `p` on `body` per unit of each freedom, along `along`.
    fn row(&self, motions: &[Motion], body: usize, p: V3, along: V3) -> Vec<f64> {
        let mut j = vec![0.0; self.q.len()];
        for &k in &self.moves[body] {
            j[k] = dot(motions[k].at(p), along);
        }
        j
    }

    /// The mass matrix and the forces of gravity and of turning.
    fn dynamics(&self, motions: &[Motion]) -> (Vec<Vec<f64>>, Vec<f64>) {
        let n = self.q.len();
        let mut mass = vec![vec![0.0; n]; n];
        let mut force = vec![0.0; n];
        // Each body's spin, and its spin and origin's accelerations with the joints' own at 0.
        let mut carried: Vec<[V3; 3]> = Vec::with_capacity(self.pose.len());
        for (i, body) in self.model.bodies.iter().enumerate() {
            let (at, facing) = &self.pose[i];
            let k = self.first[i];
            let still = [[0.0; 3]; 3];
            let [spin, spin_up, up] = if matches!(body.joint, Joint::Loose) {
                [
                    [self.v[k + 3], self.v[k + 4], self.v[k + 5]],
                    [0.0; 3],
                    [0.0; 3],
                ]
            } else {
                let [w, dw, a] = body.parent.map_or(still, |p| carried[p]);
                let r = body.parent.map_or([0.0; 3], |p| sub(*at, self.pose[p].0));
                let mut a = add(a, add(cross(dw, r), cross(w, cross(w, r))));
                let z = scale(z_axis(facing), self.v[k]);
                match body.joint {
                    Joint::Turn { .. } => [add(w, z), add(dw, cross(w, z)), a],
                    _ => {
                        a = add(a, scale(cross(w, z), 2.0));
                        [w, dw, a]
                    }
                }
            };
            carried.push([spin, spin_up, up]);
            let com = turn(facing, body.com);
            let centre = add(*at, com);
            let inertia = compose(&compose(facing, &body.inertia), &transpose(facing));
            let a = add(up, add(cross(spin_up, com), cross(spin, cross(spin, com))));
            let pull = scale(add(a, [0.0, 0.0, GRAVITY]), -body.mass);
            let twist = add(turn(&inertia, spin_up), cross(spin, turn(&inertia, spin)));
            for (nth, &d) in self.moves[i].iter().enumerate() {
                let (line, turning) = (motions[d].at(centre), motions[d].spin);
                force[d] += dot(line, pull) - dot(turning, twist);
                let (p, l) = (scale(line, body.mass), turn(&inertia, turning));
                for &e in &self.moves[i][..=nth] {
                    let m = dot(motions[e].at(centre), p) + dot(motions[e].spin, l);
                    mass[d][e] += m;
                }
            }
        }
        (mass, force)
    }

    fn rows(&self, dt: f64, push: &[Push], motions: &[Motion]) -> Vec<Row> {
        let n = self.q.len();
        let mut rows = Vec::new();
        // The speed that closes a gap in this step, or takes back a share of an overlap.
        let toward = |gap: f64| -gap / dt * if gap > 0.0 { 1.0 } else { RECOVER };
        for (i, body) in self.model.bodies.iter().enumerate() {
            let k = self.first[i];
            let friction = body.joint.friction() + push[i].friction;
            if friction > 0.0 && body.joint.freedoms() == 1 {
                let mut j = vec![0.0; n];
                j[k] = 1.0;
                rows.push(Row {
                    j,
                    target: 0.0,
                    bound: Bound::Within(friction * dt),
                });
            }
            if let Some([low, high]) = body.joint.range() {
                for (sign, gap) in [(1.0, self.q[k] - low), (-1.0, high - self.q[k])] {
                    if gap + sign * self.v[k] * dt < 0.05 {
                        let mut j = vec![0.0; n];
                        j[k] = sign;
                        rows.push(Row {
                            j,
                            target: toward(gap),
                            bound: Bound::Push,
                        });
                    }
                }
            }
            for contact in &body.contacts {
                let (at, facing) = &self.pose[i];
                for plane in &self.model.ground {
                    let p = match contact {
                        Contact::Point(p) => add(*at, turn(facing, *p)),
                        Contact::Rim { at: hub, radius } => {
                            let axis = z_axis(facing);
                            let down = sub(scale(axis, dot(axis, plane.normal)), plane.normal);
                            let length = norm(down).max(1e-9);
                            add(add(*at, turn(facing, *hub)), scale(down, radius / length))
                        }
                    };
                    let gap = dot(plane.normal, p) - plane.offset;
                    if gap > NEAR {
                        continue;
                    }
                    let of = rows.len();
                    let j = self.row(motions, i, p, plane.normal);
                    rows.push(Row {
                        j,
                        target: toward(gap),
                        bound: Bound::Push,
                    });
                    let across = [0.0, 1.0, 0.0];
                    let across = sub(across, scale(plane.normal, dot(across, plane.normal)));
                    let across = scale(across, 1.0 / norm(across));
                    for along in [across, cross(across, plane.normal)] {
                        let j = self.row(motions, i, p, along);
                        let bound = Bound::Share {
                            mu: plane.friction,
                            of,
                        };
                        rows.push(Row {
                            j,
                            target: 0.0,
                            bound,
                        });
                    }
                }
            }
        }
        for pin in &self.model.pins {
            let point = |body: Option<usize>, at: V3| match body {
                Some(i) => add(self.pose[i].0, turn(&self.pose[i].1, at)),
                None => at,
            };
            let (a, b) = (point(pin.a, pin.at_a), point(pin.b, pin.at_b));
            for along in crate::math::IDENTITY {
                let mut j = vec![0.0; n];
                for (body, p, sign) in [(pin.a, a, 1.0), (pin.b, b, -1.0)] {
                    let Some(body) = body else { continue };
                    for (sum, v) in j.iter_mut().zip(self.row(motions, body, p, along)) {
                        *sum += sign * v;
                    }
                }
                let target = -RECOVER * dot(sub(a, b), along) / dt;
                rows.push(Row {
                    j,
                    target,
                    bound: Bound::Free,
                });
            }
        }
        rows
    }
}

/// `lower * lowerᵀ = m`, from the lower half of `m`.
fn factor(mut m: Vec<Vec<f64>>) -> Vec<Vec<f64>> {
    for i in 0..m.len() {
        for j in 0..=i {
            let sum: f64 = m[i][j] - (0..j).map(|k| m[i][k] * m[j][k]).sum::<f64>();
            m[i][j] = if i == j { sum.sqrt() } else { sum / m[j][j] };
        }
    }
    m
}

fn solve(lower: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut x = b.to_vec();
    for i in 0..n {
        x[i] = (x[i] - (0..i).map(|k| lower[i][k] * x[k]).sum::<f64>()) / lower[i][i];
    }
    for i in (0..n).rev() {
        x[i] = (x[i] - (i + 1..n).map(|k| lower[k][i] * x[k]).sum::<f64>()) / lower[i][i];
    }
    x
}

fn along(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The impulses that hold every row: the loops exactly, and the bounded rows by sweeps until
/// none moves, each sweep with the loops held.
fn impulses(rows: &[Row], answers: &[Vec<f64>], v: &[f64]) -> Vec<f64> {
    let mut between: Vec<Vec<f64>> = (rows.iter())
        .map(|row| answers.iter().map(|answer| along(&row.j, answer)).collect())
        .collect();
    let mut wanted: Vec<f64> = rows
        .iter()
        .map(|row| row.target - along(&row.j, v))
        .collect();
    let mut hits = vec![0.0; rows.len()];
    // The loops' rows come last.
    let bounded = (rows.iter())
        .position(|row| matches!(row.bound, Bound::Free))
        .unwrap_or(rows.len());
    let loops = held(&between, bounded);
    let by_loops: Vec<Vec<f64>> = (0..bounded)
        .map(|i| solve(&loops, &between[i][bounded..]))
        .collect();
    for i in 0..bounded {
        wanted[i] -= along(&by_loops[i], &wanted[bounded..]);
        let taken: Vec<f64> = (between[..bounded].iter())
            .map(|row| along(&by_loops[i], &row[bounded..]))
            .collect();
        for (left, taken) in between[i].iter_mut().zip(taken) {
            *left -= taken;
        }
    }
    for _ in 0..MOST_SWEEPS {
        let (mut moved, mut most) = (0.0_f64, 0.0_f64);
        for (i, row) in rows[..bounded].iter().enumerate() {
            // A row nothing can move.
            if between[i][i] < 1e-12 {
                continue;
            }
            let short = wanted[i] - along(&between[i][..bounded], &hits[..bounded]);
            let free = hits[i] + short / between[i][i];
            let hit = match row.bound {
                Bound::Free => unreachable!("the loops are held apart"),
                Bound::Push => free.max(0.0),
                Bound::Within(most) => free.clamp(-most, most),
                Bound::Share { mu, of } => free.clamp(-mu * hits[of], mu * hits[of]),
            };
            moved = moved.max(((hit - hits[i]) * between[i][i]).abs());
            most = most.max((hit * between[i][i]).abs());
            hits[i] = hit;
        }
        if moved <= 1e-10 * most {
            break;
        }
    }
    let left: Vec<f64> = (bounded..rows.len())
        .map(|i| wanted[i] - along(&between[i][..bounded], &hits[..bounded]))
        .collect();
    hits.splice(bounded.., solve(&loops, &left));
    hits
}

/// The factor of the loops' own block. A direction no joint can give, such as a flat loop's
/// sideways one, gets a pivot of its own and no impulse worth the name.
fn held(between: &[Vec<f64>], bounded: usize) -> Vec<Vec<f64>> {
    let mut block: Vec<Vec<f64>> = (between[bounded..].iter())
        .map(|row| row[bounded..].to_vec())
        .collect();
    let most = (0..block.len()).fold(0.0_f64, |most, i| most.max(block[i][i]));
    for (i, row) in block.iter_mut().enumerate() {
        let small = row[i] < 1e-9 * most;
        row[i] += if small { most } else { 1e-10 * most };
    }
    factor(block)
}

impl Solver for Own {
    fn step(&mut self, dt: f64, push: &[Push]) {
        let motions = self.motions();
        let (mut mass, mut force) = self.dynamics(&motions);
        for (i, push) in push.iter().enumerate() {
            let k = self.first[i];
            if self.model.bodies[i].joint.freedoms() == 1 {
                force[k] += push.torque - push.damping * self.v[k];
                mass[k][k] += push.inertia + dt * push.damping;
            }
        }
        let lower = factor(mass);
        for (v, a) in self.v.iter_mut().zip(solve(&lower, &force)) {
            *v += dt * a;
        }
        let rows = self.rows(dt, push, &motions);
        let answers: Vec<Vec<f64>> = rows.iter().map(|row| solve(&lower, &row.j)).collect();
        for (hit, answer) in impulses(&rows, &answers, &self.v).iter().zip(&answers) {
            for (v, a) in self.v.iter_mut().zip(answer) {
                *v += hit * a;
            }
        }
        for (q, v) in self.q.iter_mut().zip(&self.v) {
            *q += dt * v;
        }
        for (i, body) in self.model.bodies.iter().enumerate() {
            if matches!(body.joint, Joint::Loose) {
                let k = self.first[i];
                let spin = [self.v[k + 3], self.v[k + 4], self.v[k + 5]];
                let speed = norm(spin);
                let (at, facing) = &mut self.pose[i];
                *at = add(*at, scale([self.v[k], self.v[k + 1], self.v[k + 2]], dt));
                if speed > 0.0 {
                    let by = about(scale(spin, 1.0 / speed), speed * dt);
                    *facing = squared(&compose(&by, facing));
                }
            }
        }
        self.place();
    }

    fn joint(&self, body: usize) -> [f64; 2] {
        let k = self.first[body];
        match self.model.bodies[body].joint {
            Joint::Loose => [self.pose[body].0[2], self.v[k]],
            _ => [self.q[k], self.v[k]],
        }
    }

    fn pose(&self, body: usize) -> (V3, M3) {
        self.pose[body]
    }
}
