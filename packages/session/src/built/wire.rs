// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
//! Where each jumper runs, from the wires' ends and the boxes of the parts, in the viewer's
//! world, mm with +Y up.
//!
//! A wire is one smooth arch from plug to plug. Its [`Shape`] says how high it rises and how far
//! it swings aside, and [`arch`] draws that shape between any two ends. The shape is picked once,
//! with the scene at rest, so ends that move with a joint keep it and the wire never jumps.

use super::math::{Aabb, V3, add, along, length, normalize, scale, sub};
use super::{Bounds, WireEnd};

/// The length of a female housing over a lead's tip, in mm.
pub(crate) const HOUSING_MM: f64 = 14.0;
/// How far a female housing slides over the lead's tip, in mm.
pub(crate) const INSERT_MM: f64 = 2.5;
/// The tube starts this far inside the housing, so no seam shows at its end and the curve a
/// viewer draws through the points has settled where the wire comes out.
const TUCK_MM: f64 = 2.5;

/// The bend radius the plain arch leaves its plugs with, which looks natural for a 1 mm jumper.
const BEND_MM: f64 = 6.0;
/// A bend tighter than this looks like a kink, so a shape pays for it.
const TIGHT_MM: f64 = 3.5;
/// How near a wire's middle may come to a part, to another wire's middle and to the middle of
/// another wire's housing. A wire is 1 mm thick and a housing 2.5 mm wide.
const PART_GAP_MM: f64 = 0.8;
const WIRE_GAP_MM: f64 = 1.15;
const PLUG_GAP_MM: f64 = 1.8;

/// The straight pieces the arch is drawn as, before a viewer smooths it.
const DRAWN: usize = 23;
/// The straight pieces a shape is checked as, and how many of them share one box.
const PIECES: usize = 48;
const RUN: usize = 8;

/// Two pieces whose boxes are this much farther apart than their gap are not measured. It is far
/// more than rounding moves a distance, so measuring them would find no touch either.
const CLEAR_MM: f64 = 0.01;

/// The most pairs of a piece and what it may hit that one scene's search compares, so a scene
/// of any size opens soon. Each wire still open then takes the best shape it has, the plain arch
/// at the least. It counts work, not time, so every machine stops at the same shape.
/// The densest Block takes a quarter of it.
const MOST_PAIRS: usize = 10_000_000;

/// How an arch differs from the plain one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    /// How far it reaches out of each plug, as a share of the plain arch's reach.
    rise: [f64; 2],
    /// How far its middle swings to one side, in mm.
    swing: f64,
}

/// The rises and swings a wire tries.
const RISES: [f64; 8] = [1.0, 0.75, 0.5, 1.3, 1.7, 2.2, 2.8, 3.4];
const SWINGS_MM: [f64; 11] = [
    0.0, 3.0, -3.0, 6.0, -6.0, 9.0, -9.0, 12.0, -12.0, 16.0, -16.0,
];
/// A swing is at most this share of the distance between the plugs.
const MOST_SWING: f64 = 0.6;

/// What a shape costs, on top of how far it is from the plain arch, for each thing it touches
/// and each mm it runs through a part or through another wire or its housing.
const TOUCH: f64 = 30.0;
const PART_PER_MM: f64 = 3.0;
const WIRE_PER_MM: f64 = 1.0;
/// What it costs to bend at half of [`TIGHT_MM`]. It grows as the bend tightens, up to
/// [`LEAST_BEND_MM`], where a tighter kink looks the same.
const BEND: f64 = 24.0;
const LEAST_BEND_MM: f64 = 0.5;

impl Shape {
    const PLAIN: Shape = Shape {
        rise: [1.0; 2],
        swing: 0.0,
    };

    /// What the shape alone costs, so the plainest of two that hit as little wins.
    fn cost(self) -> f64 {
        let rise = |rise: f64| {
            if rise < 1.0 {
                (1.0 - rise) * 6.0
            } else {
                (rise - 1.0) * 3.0
            }
        };
        rise(self.rise[0]) + rise(self.rise[1]) + self.swing.abs() * 0.35
    }
}

/// The shapes a wire whose plugs are `apart` mm from each other tries, the plainest first.
fn shapes(apart: f64) -> Vec<Shape> {
    let mut out = Vec::new();
    for from in RISES {
        for to in RISES {
            for swing in SWINGS_MM {
                if swing.abs() <= apart * MOST_SWING {
                    let rise = [from, to];
                    out.push(Shape { rise, swing });
                }
            }
        }
    }
    out.sort_by(|a, b| a.cost().total_cmp(&b.cost()));
    out
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Where a wire leaves the housing on `end`.
fn mouth(end: WireEnd) -> V3 {
    along(end.at, end.axis, HOUSING_MM - INSERT_MM)
}

/// The arch of `shape` between `ends`, as `pieces + 1` points: a cubic Bezier that leaves each
/// plug straight, pushed aside most at its middle and not at all at its ends.
fn arch(ends: [WireEnd; 2], shape: Shape, pieces: usize) -> Vec<V3> {
    let [from, to] = ends.map(mouth);
    let across = sub(to, from);
    let apart = length(across);
    // Between two plugs that point the same way, an arch with handles h bends to a radius of
    // 1.5 h² / d at its ends and 0.375 d² / h at its middle. The two meet at h = 0.63 d.
    let reach = (BEND_MM * apart / 1.5).sqrt().min(apart * 0.63);
    let controls = [
        from,
        along(from, ends[0].axis, reach * shape.rise[0]),
        along(to, ends[1].axis, reach * shape.rise[1]),
        to,
    ];
    let aside = scale(normalize([across[2], 0.0, -across[0]]), shape.swing);
    (0..=pieces)
        .map(|k| {
            let t = k as f64 / pieces as f64;
            let u = 1.0 - t;
            let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let on = controls
                .iter()
                .zip(weights)
                .fold([0.0; 3], |sum, (&c, w)| add(sum, scale(c, w)));
            add(on, scale(aside, 16.0 * t * t * u * u))
        })
        .collect()
}

/// The radius of the tightest bend of `line`.
fn tightest(line: &[V3]) -> f64 {
    line.windows(3)
        .map(|p| {
            let (a, b) = (sub(p[1], p[0]), sub(p[2], p[1]));
            let turn = length(sub(normalize(b), normalize(a)));
            (length(a) + length(b)) / 2.0 / turn.max(1e-9)
        })
        .fold(f64::INFINITY, f64::min)
}

/// The square of the shortest distance between the segments `p` and `q`.
fn apart_squared(p: [V3; 2], q: [V3; 2]) -> f64 {
    let (d1, d2, r) = (sub(p[1], p[0]), sub(q[1], q[0]), sub(p[0], q[0]));
    let (a, e, f) = (dot(d1, d1), dot(d2, d2), dot(d2, r));
    let (b, c) = (dot(d1, d2), dot(d1, r));
    let share = |over: f64, under: f64| {
        if under > 1e-12 {
            (over / under).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let mut s = share(b * f - c * e, a * e - b * b);
    let along_q = if e > 1e-12 { (b * s + f) / e } else { 0.0 };
    let t = along_q.clamp(0.0, 1.0);
    if t != along_q {
        s = share(b * t - c, a);
    }
    let gap = sub(along(p[0], d1, s), along(q[0], d2, t));
    dot(gap, gap)
}

/// Whether the segment `p` passes through `area` grown by `gap` on every side.
fn enters(p: [V3; 2], area: &Aabb, gap: f64) -> bool {
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for (axis, start) in p[0].into_iter().enumerate() {
        let step = p[1][axis] - start;
        let (low, high) = (area.min[axis] - gap, area.max[axis] + gap);
        if step.abs() < 1e-12 {
            if start < low || start > high {
                return false;
            }
            continue;
        }
        let (a, b) = ((low - start) / step, (high - start) / step);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    from <= to
}

fn near(a: &Aabb, b: &Aabb, gap: f64) -> bool {
    (0..3).all(|axis| a.min[axis] - gap <= b.max[axis] && b.min[axis] - gap <= a.max[axis])
}

fn box_around(points: &[V3]) -> Aabb {
    let mut area = Aabb::EMPTY;
    for &point in points {
        area.add(point);
    }
    area
}

/// A wire's line in runs of [`RUN`] pieces, each with the box around it, so two wires far from
/// each other compare no pieces.
struct Line {
    points: Vec<V3>,
    area: Aabb,
    runs: Vec<Aabb>,
}

impl Line {
    fn new(points: Vec<V3>) -> Line {
        Line {
            area: box_around(&points),
            runs: (0..points.len() - 1)
                .step_by(RUN)
                .map(|at| box_around(&points[at..=(at + RUN).min(points.len() - 1)]))
                .collect(),
            points,
        }
    }

    /// The pieces of run `k`.
    fn run(&self, k: usize) -> impl Iterator<Item = [V3; 2]> {
        let end = ((k + 1) * RUN).min(self.points.len() - 1);
        self.points[k * RUN..=end].windows(2).map(|p| [p[0], p[1]])
    }

    /// The length of the pieces of run `k` that `hit` holds for.
    fn within(&self, k: usize, hit: impl Fn([V3; 2]) -> bool) -> f64 {
        self.run(k)
            .filter(|&piece| hit(piece))
            .map(|[a, b]| length(sub(b, a)))
            .sum()
    }
}

/// What a wire keeps clear of: the parts' boxes, every wire's two housings, and the wires that
/// have their place.
struct Around<'b> {
    parts: &'b [Aabb],
    /// The middle of each housing, short of its mouth by the gap, so its own wire leaves clear.
    plugs: Vec<Line>,
    /// Each wire that has its place.
    wires: Vec<Option<Line>>,
    /// How many more pairs the search may compare.
    pairs: usize,
}

impl Around<'_> {
    /// What it costs `line` to come within the gap of the parts, and of the other wires and
    /// their housings: each one it touches, and each mm it runs through it. Neither cost
    /// falls on the way, so once their sum has `lost` it only counts the pairs left.
    fn hits(&mut self, line: &Line, lost: impl Fn(f64) -> bool) -> [f64; 2] {
        let touch = |through: f64, per_mm: f64| {
            if through > 0.0 {
                TOUCH + through * per_mm
            } else {
                0.0
            }
        };
        let mut cost = [0.0; 2];
        // Comparing two boxes is far quicker than comparing two runs of pieces.
        let mut pairs = (self.parts.len() + self.plugs.len() + self.wires.len()) / RUN;
        for area in self
            .parts
            .iter()
            .filter(|a| near(a, &line.area, PART_GAP_MM))
        {
            let mut through = 0.0;
            for (k, run) in line.runs.iter().enumerate() {
                if near(area, run, PART_GAP_MM) {
                    pairs += RUN;
                    if lost(cost[0] + touch(through, PART_PER_MM)) {
                        continue;
                    }
                    through += line.within(k, |piece| enters(piece, area, PART_GAP_MM));
                }
            }
            cost[0] += touch(through, PART_PER_MM);
        }
        let plugs = self.plugs.iter().map(|plug| (plug, PLUG_GAP_MM));
        let wires = self.wires.iter().flatten().map(|wire| (wire, WIRE_GAP_MM));
        for (other, gap) in plugs.chain(wires) {
            if !near(&other.area, &line.area, gap) {
                continue;
            }
            let mut through = 0.0;
            for (k, run) in line.runs.iter().enumerate() {
                if !near(&other.area, run, gap) {
                    continue;
                }
                for (j, other_run) in other.runs.iter().enumerate() {
                    if near(run, other_run, gap) {
                        pairs += RUN * RUN;
                        if lost(cost[0] + (cost[1] + touch(through, WIRE_PER_MM))) {
                            continue;
                        }
                        let close = |piece, by| apart_squared(piece, by) < gap * gap;
                        through += line.within(k, |piece| {
                            near(&box_around(&piece), other_run, gap + CLEAR_MM)
                                && other.run(j).any(|by| close(piece, by))
                        });
                    }
                }
            }
            cost[1] += touch(through, WIRE_PER_MM);
        }
        self.pairs = self.pairs.saturating_sub(pairs);
        cost
    }

    /// The shape a wire takes between `ends`: of those it tries, the one that costs least, by
    /// what it hits, how tightly it bends and how far it is from the plain arch.
    fn pick(&mut self, ends: [WireEnd; 2]) -> Shape {
        let mut best = (f64::INFINITY, Shape::PLAIN);
        for shape in shapes(length(sub(mouth(ends[1]), mouth(ends[0])))) {
            if self.pairs == 0 || shape.cost() >= best.0 {
                break;
            }
            let points = arch(ends, shape, PIECES);
            let bend = (TIGHT_MM / tightest(&points).max(LEAST_BEND_MM) - 1.0).max(0.0);
            let mut cost = shape.cost() + BEND * bend;
            if cost >= best.0 {
                continue;
            }
            let lost = |hits: f64| cost + hits >= best.0;
            cost += self.hits(&Line::new(points), lost).iter().sum::<f64>();
            if cost < best.0 {
                best = (cost, shape);
            }
        }
        best.1
    }
}

/// Each wire's points between its two ends, clear of `parts` and of the other wires where a shape
/// it tries is. The shortest wire picks first, so a short hop stays low and a long run goes over
/// it. Then each wire that still touches another picks again, with every wire in its place.
pub(crate) fn routes(wires: &[[WireEnd; 2]], parts: &[Aabb]) -> Vec<Vec<V3>> {
    routes_within(wires, parts, MOST_PAIRS)
}

/// [`routes`], comparing at most about `pairs`.
pub(super) fn routes_within(wires: &[[WireEnd; 2]], parts: &[Aabb], pairs: usize) -> Vec<Vec<V3>> {
    let housing = |end: &WireEnd| {
        let short = PLUG_GAP_MM + 0.2;
        Line::new(vec![
            along(end.at, end.axis, -INSERT_MM),
            along(mouth(*end), end.axis, -short),
        ])
    };
    let mut around = Around {
        parts,
        plugs: wires.iter().flatten().map(housing).collect(),
        wires: wires.iter().map(|_| None).collect(),
        pairs,
    };
    let span = |k: usize| length(sub(wires[k][1].at, wires[k][0].at));
    let mut order: Vec<usize> = (0..wires.len()).collect();
    order.sort_by(|&a, &b| span(a).total_cmp(&span(b)));
    let mut shapes = vec![Shape::PLAIN; wires.len()];
    for again in [false, true] {
        for &k in &order {
            if let Some(line) = around.wires[k].take()
                && again
                && around.hits(&line, |_| false)[1] == 0.0
            {
                around.wires[k] = Some(line);
                continue;
            }
            shapes[k] = around.pick(wires[k]);
            around.wires[k] = Some(Line::new(arch(wires[k], shapes[k], PIECES)));
        }
    }
    wires
        .iter()
        .zip(shapes)
        .map(|(&ends, shape)| {
            let [from, to] = ends.map(|end| along(mouth(end), end.axis, -TUCK_MM));
            let mut points = vec![from];
            points.extend(arch(ends, shape, DRAWN));
            points.push(to);
            points
        })
        .collect()
}

/// The box around a wire's points.
pub(crate) fn wire_box(points: &[V3]) -> Bounds {
    Bounds::of(&box_around(points))
}
