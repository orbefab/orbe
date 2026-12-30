//! The integrator's memory and its local truncation error. Pure: solutions in, a formula and an
//! error out.
//!
//! Every capacitor and inductor is a [`Store`]: a state that moves at a slope the rest of the
//! circuit sets. A step is backward Euler from a segment's start, t = 0 or a restart solve, and
//! the variable-step BDF formula of order 2 to 4 after it, whichever allows the longest step.
//! Orders 1 and 2 are L-stable, so a mode much faster than the step decays within it. Orders 3
//! and 4 are not stable on a ring that turns far in a step, so [`MOST_TURN`] holds them to the
//! steps at which they do not feed it.
//!
//! The error is Milne's: the step's state against a predictor of the same order through the
//! points before it, scaled by the ratio of the two formulas' error constants.

use orbe_model::Time;

use crate::netlist::{Model, Netlist};

use crate::element;
use crate::mna::{Layout, Node, Solution};
use crate::newton::{ABSTOL, Integration, RELTOL, VNTOL};
use crate::step::Plan;

/// The share of its range a store's state may be off by on one step. On a decay BDF2's error
/// has one sign on every step, so the errors of the few hundred steps of a swing add up. At this
/// share a 10 ns RC edge stays within 1e-5 of its swing.
const SHARE: f64 = 1e-7;

/// The charge a device's capacitance may be off by on one step, as SPICE's `chgtol`, up to
/// [`DEVICE_SHARE`] of its range. A junction or a gate of a few picofarads that swings is then
/// held to its charge and not to Newton's 1 nV.
const CHGTOL: f64 = 2e-16;

/// The share of its range a device's capacitance may be off by on one step, when its charge
/// floor is more. A 1 fF gate driven through 1 Gohm swings 5 V, and its charge floor of 0.2 V a
/// step left the ngspice reference by 80 times the bound. At this share, 30 times [`SHARE`], every
/// ngspice fixture holds its bound, the 1 fF gate an NE555 drives at 0.79 of it, and a BSS138's
/// few picofarads still take steps of nanoseconds.
///
/// The share is of the store's own range, as the bound is of each reading's own span. A floor
/// in volts on a store that has barely moved left a 1 fF gate and a 100 pF one that swing
/// 1.5 mV outside the bound, and a floor that is a share of the level left a 1.5 mV swing at
/// 5 V outside it. So an idle junction that ripples a few microvolts is held to about 1 nV.
const DEVICE_SHARE: f64 = 3e-6;

/// Volt. What a capacitor part's voltage may be off by on one step for [`RIPPLE_PS`] after a chip's
/// or a core's edge, however little it has moved since t = 0. A supply's capacitor sits charged and
/// moves a few microvolts to millivolts with each load a chip switches, and at [`SHARE`] of so small
/// a range the rail took about 50 steps to settle after every edge.
///
/// The errors of the steps after an edge add up, so this is far under the 5 uV that
/// `docs/engine/bars.md` keeps a supply an ADC measures against to. With a 100 mA load that a Nano's
/// pin switches at 31 kHz, its 5 V stays within 0.9 uV of a run at 0.5 us steps. At 30 nV it leaves
/// it by 1.2 uV, and at 0.2 uV by 5.2 uV, which moved 2 of 15000 codes by one.
///
/// A capacitor's current is read as a share of its own swing. A 1.5 mV step through 10 ohm onto
/// 1 uF at 5 V stays within 3.2e-4 of its closed form at twice this, a third of the 1e-3 the ngspice
/// references allow.
const RIPPLE: f64 = 2.2e-8;

/// Volt. While a capacitor part answers an edge and stays this near the voltage the edge found it
/// at, a step of backward Euler or BDF2 is not held to its estimate. Both settle a fast mode within
/// the step, so the voltage at the step's end is off by less than it has moved. The estimate reads
/// the slope the edge gave it as if it lasted the whole step, and holds the step to a share of the
/// mode. A 10 kohm pull-up on a UART's line moves an ESP32 board's 3.3 V by 1.2 uV at each bit, and
/// the rail took about 28 steps to follow it.
///
/// A dip that comes back cannot hide in such a step. The first one is at most the time the
/// capacitor takes to move half of this at the slope the edge gave it, and each step after it at
/// most doubles. A ring needs an inductor, whose current keeps its own check.
///
/// It is under the 5 uV `docs/engine/bars.md` keeps a net an ADC reads to. With that pull-up the
/// 3.3 V stays within 0.22 uV and the 5 V within 0.63 uV of a run at 0.5 us steps. An edge that
/// moves the capacitor further leaves it after its first microvolts, and [`RIPPLE`] holds the rest.
const NEAR_EDGE: f64 = 4e-6;

/// How long, in ps, a capacitor part is held to [`RIPPLE`] after a chip's or a core's edge, twice
/// the 24 us an Uno's 47 uF takes behind its 0.5 ohm. As for [`ANSWER_PS`], the chip's clock times
/// the next edge, so the error ends with the edge's answer. Held to it on every step, an LC ring
/// with no chip left its damping by 7%, and a rail's sag started 13 ps off when it was cut at
/// another time.
///
/// Every capacitor part takes it, whether or not the edge moved its slope. A capacitor behind a
/// resistance of its own carries no more current at the edge, and follows as the ones beside it
/// move.
const RIPPLE_PS: u64 = 50_000_000;

/// How long, in ps, a device capacitance whose slope a chip's or a core's edge moved is held to
/// its charge floor after that edge. Outside it the capacitance keeps 1 nV an end, as a
/// capacitor part does.
///
/// A chip's or a core's clock sets when its next edge comes, so the error the floor lets into an
/// edge's answer ends with that answer. A circuit that times itself carries each edge's error
/// into the next. A three-stage NMOS ring with 100 pF on each pin pair, held to its charge on
/// every step, drifted from ngspice by 0.42 mV each 40 us cycle, against 0.1 mV at 1 nV, and
/// left the bound by 2.3 times in 300 us. No chip times its edges, so it keeps 1 nV. An SCL edge
/// through a BSS138 shifter settles within 5 us, half a 100 kHz period, and this window keeps
/// every step the floor saves there. A 1 us window took 7% more steps.
const ANSWER_PS: u64 = 5_000_000;

/// The share of its range an edge has to move a device capacitance by, at the slope it changed
/// held for [`ANSWER_PS`], for the capacitance to answer it. A chip's edge also moves every
/// capacitance on its rail by a hair, and a circuit that times itself on that rail would then be
/// held to its charge on nearly every step. The 100 pF ring on an NE555's 5 V rail behind
/// 10 mohm moves at most 5.1e-4 of its range at an edge, and held to its charge after them it
/// left ngspice 1.8 times as far in 5 ms. A 2N2222 base 1 kohm from a Nano's pin moves at
/// least 6.4 times its range. At this share the ring stays 200 times under it, and a BSS138
/// shifter keeps all but 2% of the steps the floor saves. At 1 it kept all but 8%, since its
/// unused channels, which only ripple with the bus, move 0.1 to 1 of their small ranges.
const ANSWER_SHARE: f64 = 0.1;

/// A capacitor or an inductor. A capacitor's state is the voltage across it, and its slope
/// times its capacitance is its current. An inductor's state is its current, and its slope times
/// its inductance is the voltage across it.
struct Store {
    /// The nodes the state or the slope is the voltage across.
    ends: [Node; 2],
    /// The branch row of the current.
    branch: usize,
    /// Farad or henry.
    size: f64,
    inductor: bool,
    /// The charge floor: `CHGTOL` on a device's capacitance, and 0 on a capacitor part and an
    /// inductor. It applies only while the capacitance answers a chip's or a core's edge. A
    /// capacitor part has [`Store::ripple`] there instead. Its voltage and current are what a user
    /// reads, and at a charge floor a 1 pF RC edge's current leaves its closed form by more than
    /// 1e-4 of its swing.
    charge: f64,
    /// The index of the part the store is in, in netlist order.
    part: usize,
    /// Newton's floor on the flow: `ABSTOL`, or for capacitors in parallel the floor of the one
    /// that carries the largest share of their current, over that share.
    abstol: f64,
}

impl Store {
    fn volts(&self, x: &Solution) -> f64 {
        x.node(self.ends[0]) - x.node(self.ends[1])
    }

    fn state(&self, x: &Solution) -> f64 {
        match self.inductor {
            false => self.volts(x),
            true => x.get(self.branch),
        }
    }

    fn slope(&self, x: &Solution) -> f64 {
        self.flow(x) / self.size
    }

    /// The slope times the size: a capacitor's current or the voltage across an inductor.
    fn flow(&self, x: &Solution) -> f64 {
        match self.inductor {
            false => x.get(self.branch),
            true => self.volts(x),
        }
    }

    /// Newton's tolerance on the flow at `x`. A branch row is settled to `RELTOL` of its
    /// current plus its floor, and each end on a row to `RELTOL` of its voltage plus `VNTOL`.
    fn flow_resolved(&self, x: &Solution) -> f64 {
        match self.inductor {
            false => RELTOL * x.get(self.branch).abs() + self.abstol,
            true => self
                .ends
                .iter()
                .map(|&end| match end {
                    Node::Ground => 0.0,
                    Node::Row(_) => RELTOL * x.node(end).abs() + VNTOL,
                })
                .sum(),
        }
    }

    /// How far the state moved on the solve's last Newton iteration, by `moved`.
    fn moved(&self, moved: &[f64]) -> f64 {
        match self.inductor {
            false => self
                .ends
                .iter()
                .map(|&end| match end {
                    Node::Ground => 0.0,
                    Node::Row(row) => moved[row],
                })
                .sum(),
            true => moved[self.branch],
        }
    }

    /// The absolute tolerance on a state that has moved `range` since t = 0: `ABSTOL` on an
    /// inductor's current, and on a capacitor `VNTOL` for each end on a row, or, while it
    /// `answers` a chip's or a core's edge, its charge floor over its capacitance when that is
    /// more. The charge floor is at most `DEVICE_SHARE` of the range.
    fn floor(&self, range: f64, answers: bool) -> f64 {
        match self.inductor {
            false => {
                let ends = self
                    .ends
                    .iter()
                    .filter(|end| matches!(end, Node::Row(_)))
                    .count();
                let charge = match answers {
                    true => (self.charge / self.size).min(DEVICE_SHARE * range),
                    false => 0.0,
                };
                (ends as f64 * VNTOL).max(charge)
            }
            true => ABSTOL,
        }
    }

    /// A capacitor part, not a device's capacitance or an inductor.
    fn is_part(&self) -> bool {
        !self.inductor && self.charge == 0.0
    }

    /// How far off a capacitor part's voltage may be on one step while it `answers` a chip's or a
    /// core's edge: [`RIPPLE`]. 0 otherwise.
    fn ripple(&self, answers: bool) -> f64 {
        match answers && self.is_part() {
            true => RIPPLE,
            false => 0.0,
        }
    }

    /// The ratio of a step of `order` from `last` to `next` that ends within [`NEAR_EDGE`] of
    /// `edge`, the voltage the last edge found a capacitor part at. At most 1 when the step moved
    /// it by no more than the rest of the way out, and the power makes the plan's next step move
    /// it by that at most. Infinite outside, and on an order that may feed a ring.
    fn near_edge(&self, order: usize, edge: f64, last: f64, next: f64) -> f64 {
        let left = NEAR_EDGE - (next - edge).abs();
        let moved = (next - last).abs() / left;
        match (left > 0.0, order) {
            (true, 1) => moved * moved,
            (true, 2) => moved * moved * moved,
            _ => f64::INFINITY,
        }
    }

    /// `SHARE` of the range `lo` to `hi` plus the floor, or the ripple's when that is more.
    fn tolerance(&self, (lo, hi): (f64, f64), answers: bool) -> f64 {
        let range = hi - lo;
        (SHARE * range + self.floor(range, answers)).max(self.ripple(answers))
    }

    /// Whether the slope at `held` left the one at `step` by more than Newton's tolerance on
    /// the flow.
    fn slope_moved(&self, step: &Solution, held: &Solution) -> bool {
        (self.flow(step) - self.flow(held)).abs()
            > self.flow_resolved(step).max(self.flow_resolved(held))
    }

    /// Whether a device capacitance answers the edge between `step` and its restart solve
    /// `held`: the edge moved its slope, and at the change held for `ANSWER_PS` it would move
    /// `ANSWER_SHARE` of `range` or more.
    fn answers(&self, step: &Solution, held: &Solution, range: f64) -> bool {
        let change = (self.slope(held) - self.slope(step)).abs();
        self.charge > 0.0
            && self.slope_moved(step, held)
            && change * seconds(ANSWER_PS) >= ANSWER_SHARE * range
    }
}

/// Every capacitor and inductor of a circuit, capacitors first, in part order.
pub(crate) struct Stores {
    stores: Vec<Store>,
}

impl Stores {
    pub(crate) fn new(netlist: &Netlist, layout: &Layout) -> Stores {
        let mut stores = Vec::new();
        for (id, part) in netlist.parts() {
            let parallel = layout.parallel(id);
            if parallel.is_some_and(|parallel| !parallel.first) {
                continue;
            }
            for cap in element::Device::charges(&part.model) {
                let (size, abstol) = match parallel {
                    None => (cap.farad, ABSTOL),
                    Some(parallel) => (parallel.farad, ABSTOL * parallel.farad / parallel.largest),
                };
                stores.push(Store {
                    ends: cap.ends.map(|end| end.node(layout, id)),
                    branch: layout.branch_row(id, cap.k),
                    size,
                    inductor: false,
                    charge: match part.model {
                        Model::Capacitor(_) => 0.0,
                        _ => CHGTOL,
                    },
                    part: id.index(),
                    abstol,
                });
            }
        }
        for (id, part) in netlist.parts() {
            for coil in element::Device::inductors(&part.model) {
                stores.push(Store {
                    ends: coil.ends.map(|end| end.node(layout, id)),
                    branch: layout.branch_row(id, layout.flux_branch(id, coil.k)),
                    size: coil.henry,
                    inductor: true,
                    charge: 0.0,
                    part: id.index(),
                    abstol: ABSTOL,
                });
            }
        }
        Stores { stores }
    }

    pub(crate) fn len(&self) -> usize {
        self.stores.len()
    }

    /// The index of the part store `k` is in, in netlist order.
    pub(crate) fn part(&self, k: usize) -> usize {
        self.stores[k].part
    }

    /// Whether a restart solve `held` left every store's slope where the step `step` put it,
    /// within Newton's tolerance on a capacitor's current or an inductor's voltage. The states
    /// are held across a restart, so then the points before it still lie on one smooth curve,
    /// and the next step reads them.
    pub(crate) fn smooth(&self, step: &Solution, held: &Solution) -> bool {
        !self
            .stores
            .iter()
            .any(|store| store.slope_moved(step, held))
    }

    /// The first step, in whole ps, of the segment a chip's or a core's edge starts. `step` is
    /// the landing the edge came on, `held` its restart solve, and `before` the accepted point
    /// one step of `h_before` seconds earlier.
    ///
    /// Backward Euler's error is half the step times the change of slope over it, and a store
    /// allows the longer of two steps that each hold that to its tolerance. On a slope that
    /// decays the change is at most the slope, so the first is the tolerance over the slope on
    /// `held`. The second reads the slope as the curve it was on, which bends, plus the jump the
    /// edge gave it, which decays back. It is the tolerance over the jump, and at most the root
    /// of the tolerance over the bend, read from the slopes at `before` and `step`, which holds
    /// each part to half the tolerance. A jump or a bend within Newton's tolerance on the flow
    /// is none. So a store that only drifts, such as a slow RC ramp, does not set the step of
    /// every edge on its rail. A first step that is still too long is rejected and shrunk, as
    /// any step is, so the bound does not move. `u64::MAX` when no store moves. With it, the
    /// store that set it, the first of any tie, or `None` when no store moves.
    pub(crate) fn restart_step(
        &self,
        (step, held): (&Solution, &Solution),
        (before, h_before): (&Solution, f64),
        ranges: &Ranges,
        at: Time,
    ) -> (u64, Option<usize>) {
        let mut seconds = f64::INFINITY;
        let mut set_by = None;
        for (k, (store, (&range, answer))) in self
            .stores
            .iter()
            .zip(ranges.spans.iter().zip(&ranges.answers))
            .enumerate()
        {
            let answers = at.as_ps() < answer.until;
            let tolerance = store.tolerance(range, answers);
            // Half of `NEAR_EDGE` leaves as much for the next step, as `near_edge` asks.
            let moves = match answers && store.is_part() {
                true => tolerance.max(NEAR_EDGE / 2.0),
                false => tolerance,
            };
            let decays = moves / store.slope(held).abs();
            // A store allows at least `decays`, so one at or past the shortest yet is not it.
            if decays >= seconds {
                continue;
            }
            let change = |from: &Solution, to: &Solution| match store.slope_moved(to, from) {
                true => (store.slope(to) - store.slope(from)).abs(),
                false => 0.0,
            };
            let jump = tolerance / change(step, held);
            let bend = (tolerance * h_before / change(before, step)).sqrt();
            let allows = decays.max(jump.min(bend));
            if allows < seconds {
                seconds = allows;
                set_by = Some(k);
            }
        }
        ((seconds * 1e12) as u64, set_by)
    }
}

/// The highest order of the step's formula.
pub(crate) const MAX_ORDER: usize = 4;

/// The most one step may be of the one before it, by the order of its formula. A formula of
/// variable step is zero-stable while no step is over `1 + sqrt(2)` times the last at order 2,
/// 1.618 times at order 3 and 1.28 times at order 4.
pub(crate) const MOST_GROWTH: [f64; MAX_ORDER + 1] = [2.0, 2.0, 2.0, 1.5, 1.25];

/// The most of a radian a ring may turn in one step, by the order of its formula. Backward Euler
/// and BDF2 damp a ring at any step. The formulas of order 3 and 4 feed one that turns far in a
/// step, by up to 5% and 21% a step, so a ring too small to set the step would never die, and
/// would then hold every step to a share of its turn. At these steps they feed it by 2.5e-5 and
/// 2.1e-5 a step, less than a ring of a Q under 2000 and 4800 loses.
pub(crate) const MOST_TURN: [f64; MAX_ORDER + 1] =
    [f64::INFINITY, f64::INFINITY, f64::INFINITY, 0.1, 0.2];

/// How many times as far before a step's end each point an estimate reads may be as the point
/// after it, for an order above 2. The estimate divides by those distances. With a point left long
/// before the others, by steps cut short between them, it misses a bend beside the step, and the
/// step runs over it. A retry falls to a quarter of its step at the least, which leaves the step's
/// start 5 times nearer than the point before it.
const MOST_BACK: f64 = 5.0;

/// The accepted points before the latest one, since its segment started at t = 0 or at a restart
/// solve, and the order of the formula the next step takes through them.
#[derive(Clone, Debug)]
pub(crate) struct Past {
    /// The newest first, at most `MAX_ORDER`.
    points: Vec<(Time, Solution)>,
    /// The last of `points` starts the segment. Its slopes are the circuit's own, so an estimate
    /// reads them as one more point.
    from_start: bool,
    /// How many of `points`, the newest first, are since the last restart solve. The stores run
    /// on across one that moves no slope, and every other unknown may jump there.
    since_edge: usize,
    order: usize,
}

impl Past {
    /// The latest point starts a segment. Its slopes are the circuit's own, so the next step is
    /// backward Euler, and its estimate starts from them.
    pub(crate) const START: &'static Past = &Past {
        points: Vec::new(),
        from_start: true,
        since_edge: 0,
        order: 1,
    };

    /// The same points before a restart solve that moved no store's slope.
    pub(crate) fn across_edge(self) -> Past {
        Past {
            since_edge: 0,
            ..self
        }
    }

    /// After a step from `(at, last)` to `now` is accepted, with `plan` the next one. A step a
    /// breakpoint or a watch cut short may leave the next one more than twice as long. Then
    /// `(at, last)` is left out, and the next step reads the points before it. The order is the
    /// plan's, or the highest under it that has its points and allows the growth.
    pub(crate) fn advance(mut self, (at, last): (Time, Solution), now: Time, plan: Plan) -> Past {
        let landed = now.as_ps() - at.as_ps();
        if landed.saturating_mul(2) < plan.h {
            return self;
        }
        if self.points.len() == MAX_ORDER {
            self.points.pop();
            self.from_start = false;
        }
        self.points.insert(0, (at, last));
        self.since_edge = (self.since_edge + 1).min(MAX_ORDER);
        let known = self.points.len() + 1;
        let mut order = plan.order.max(2).min(known);
        while order > 2
            && (plan.h as f64 > MOST_GROWTH[order] * landed as f64
                || !self.reads_near(now, plan.h, order))
        {
            order -= 1;
        }
        Past { order, ..self }
    }

    /// Whether each point the estimate of `order` reads for a step of `h` ps from `at` is near the
    /// one after it, by [`MOST_BACK`].
    fn reads_near(&self, at: Time, h: u64, order: usize) -> bool {
        (0..order).all(|k| self.since(at, h, k + 1) <= MOST_BACK * self.since(at, h, k))
    }

    /// How many points an estimate can read, the start's slope counted as one, with the latest.
    fn known(&self) -> usize {
        1 + self.points.len() + usize::from(self.from_start)
    }

    /// How long before the end of a step of `h` ps from `at` point `k` is, in seconds. 0 is the
    /// latest point, and one past the segment's start is its slope.
    fn since(&self, at: Time, h: u64, k: usize) -> f64 {
        let end = at.as_ps() + h;
        let then = match k.min(self.points.len()) {
            0 => at,
            k => self.points[k - 1].0,
        };
        seconds(end - then.as_ps())
    }

    /// Where the polynomial through `last` at `at` and the points before it, as many as the
    /// order, leads after `h` ps. It reads no point before an edge. `None` when the last edge
    /// was at `last`.
    pub(crate) fn predict(&self, at: Time, last: &Solution, h: u64) -> Option<Solution> {
        let points = &self.points[..self.order.min(self.since_edge)];
        if points.is_empty() {
            return None;
        }
        let base = last.components();
        // Since Lagrange weights sum to 1, `sum(w_i * x_i) = x_0 + sum_{i>=1} w_i * (x_i - x_0)`,
        // which preserves a constant solution bit-for-bit without cancellation.
        let predicted: Vec<f64> = match points {
            [(_, p1)] => {
                let b0 = seconds(h);
                let b1 = self.since(at, h, 1);
                let w1 = b0 / (b0 - b1);
                base.iter()
                    .zip(p1.components())
                    .map(|(&x0, &x1)| x0 + w1 * (x1 - x0))
                    .collect()
            }
            [(_, p1), (_, p2)] => {
                let [b0, b1, b2] = [seconds(h), self.since(at, h, 1), self.since(at, h, 2)];
                let w1 = (b0 / (b0 - b1)) * (b2 / (b2 - b1));
                let w2 = (b0 / (b0 - b2)) * (b1 / (b1 - b2));
                base.iter()
                    .zip(p1.components())
                    .zip(p2.components())
                    .map(|((&x0, &x1), &x2)| x0 + w1 * (x1 - x0) + w2 * (x2 - x0))
                    .collect()
            }
            _ => {
                let mut back = [0.0; MAX_ORDER + 1];
                for (k, back) in back.iter_mut().enumerate().take(points.len() + 1) {
                    *back = self.since(at, h, k);
                }
                let back = &back[..=points.len()];
                let weight = |i: usize| {
                    let others = (back.iter().enumerate()).filter(|&(j, _)| j != i);
                    others.fold(1.0, |product, (_, other)| {
                        product * other / (other - back[i])
                    })
                };
                match points {
                    [(_, p1), (_, p2), (_, p3)] => {
                        let [w1, w2, w3] = [weight(1), weight(2), weight(3)];
                        base.iter()
                            .zip(p1.components())
                            .zip(p2.components())
                            .zip(p3.components())
                            .map(|(((&x0, &x1), &x2), &x3)| {
                                x0 + w1 * (x1 - x0) + w2 * (x2 - x0) + w3 * (x3 - x0)
                            })
                            .collect()
                    }
                    _ => {
                        let mut predicted = base.to_vec();
                        for (k, (_, point)) in points.iter().enumerate() {
                            let w = weight(k + 1);
                            for ((out, &x0), &xk) in
                                predicted.iter_mut().zip(base).zip(point.components())
                            {
                                *out += w * (xk - x0);
                            }
                        }
                        predicted
                    }
                }
            }
        };
        Some(Solution::from(predicted))
    }

    /// The formula for a step of `h` ps from `previous` at `at`: the slope at the step's end of
    /// the polynomial through the step's end, `previous` and the points before it, as many as
    /// the order. It is backward Euler at order 1.
    pub(crate) fn integration<'p>(
        &'p self,
        at: Time,
        previous: &'p Solution,
        h_ps: u64,
    ) -> Integration<'p> {
        let mut coefficients = [0.0; MAX_ORDER + 1];
        match self.order {
            1 => {
                coefficients[0] = 1.0;
                coefficients[1] = -1.0;
            }
            2 => {
                let b0 = seconds(h_ps);
                let b1 = self.since(at, h_ps, 1);
                coefficients[0] = 1.0 + b0 / b1;
                coefficients[1] = -b1 / (b1 - b0);
                coefficients[2] = (-b0 / b1) * (b0 / (b0 - b1));
            }
            order => {
                let h = seconds(h_ps);
                let mut back = [0.0; MAX_ORDER];
                for (k, back) in back.iter_mut().enumerate().take(order) {
                    *back = self.since(at, h_ps, k);
                }
                let back = &back[..order];
                for (i, &own) in back.iter().enumerate() {
                    coefficients[0] += h / own;
                    let others = (back.iter().enumerate()).filter(|&(j, _)| j != i);
                    coefficients[i + 1] = others.fold(-h / own, |product, (_, &other)| {
                        product * other / (other - own)
                    });
                }
            }
        }
        Integration {
            h_ps,
            coefficients,
            previous,
            before: &self.points[..self.order - 1],
        }
    }
}

/// Each store's lowest and highest state since t = 0, in `Stores` order, and its answer to the last
/// edge. The tolerance is a share of that range, so it does not depend on the level the store sits
/// at.
#[derive(Clone, Debug)]
pub(crate) struct Ranges {
    spans: Vec<(f64, f64)>,
    answers: Vec<Answer>,
}

/// How a store answers a chip's or a core's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Answer {
    /// The time in ps before which a step that starts is held to a device capacitance's charge
    /// floor, or to a capacitor part's ripple.
    until: u64,
    /// The state the last such edge found the store at.
    edge: f64,
}

impl Ranges {
    pub(crate) fn start(stores: &Stores, x: &Solution) -> Ranges {
        Ranges {
            spans: stores
                .stores
                .iter()
                .map(|store| (store.state(x), store.state(x)))
                .collect(),
            answers: vec![Answer::default(); stores.stores.len()],
        }
    }

    /// The ranges widened to the states at `x`.
    #[inline]
    pub(crate) fn with(&self, stores: &Stores, x: &Solution) -> Ranges {
        Ranges {
            spans: stores
                .stores
                .iter()
                .zip(&self.spans)
                .map(|(store, &(lo, hi))| {
                    let state = store.state(x);
                    (lo.min(state), hi.max(state))
                })
                .collect(),
            answers: self.answers.clone(),
        }
    }

    /// After a chip's or a core's edge at `at`, whose restart solve `held` follows the step's
    /// end `step`: each device capacitance that answers it is held to its charge floor for
    /// `ANSWER_PS`, and each capacitor part to its ripple's for `RIPPLE_PS`.
    pub(crate) fn answer(
        &self,
        stores: &Stores,
        step: &Solution,
        held: &Solution,
        at: Time,
    ) -> Ranges {
        let end = |ps: u64| at.as_ps().saturating_add(ps);
        Ranges {
            spans: self.spans.clone(),
            answers: stores
                .stores
                .iter()
                .zip(self.spans.iter().zip(&self.answers))
                .map(|(store, (&(lo, hi), &Answer { until, .. }))| Answer {
                    until: match store.is_part() {
                        true => until.max(end(RIPPLE_PS)),
                        false if store.answers(step, held, hi - lo) => until.max(end(ANSWER_PS)),
                        false => until,
                    },
                    edge: store.state(held),
                })
                .collect(),
        }
    }
}

/// A step's local truncation error.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Error {
    /// The worst store's error over its tolerance. At most 1 accepts.
    pub(crate) ratio: f64,
    /// The worst store, the first of any tie. `None` when every error is 0.
    pub(crate) worst: Option<usize>,
    /// The order of the step's formula, which sets how the next step grows or shrinks.
    pub(crate) order: usize,
}

/// What one order would make of a step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Reach {
    /// The worst store's error over its tolerance.
    pub(crate) ratio: f64,
    /// How far, in radians, the worst store's ring turned in the step, and 0 when it does not
    /// ring.
    pub(crate) turn: f64,
}

/// One order's estimate for one step, as every store reads it.
#[derive(Clone, Copy)]
struct Estimate {
    order: usize,
    /// The share of the step's departure from the predictor that is the formula's error.
    share: f64,
    /// The step's departure from the predictor over this is the state's derivative of the next
    /// order, times the step to the same power.
    bend: f64,
    /// The predictor's weight on the latest point, each point before it and the start's slope.
    weights: [f64; MAX_ORDER + 2],
    slope: f64,
}

impl Estimate {
    /// The predictor of `order` is the polynomial through the latest `order + 1` points, the
    /// start's slope standing in for the one before the start.
    fn new(past: &Past, at: Time, h: u64, order: usize) -> Estimate {
        let mut back = [0.0; MAX_ORDER + 1];
        for (k, back) in back.iter_mut().enumerate().take(order + 1) {
            *back = past.since(at, h, k);
        }
        let back = &back[..=order];
        let mut weights = [0.0; MAX_ORDER + 2];
        let mut slope = 0.0;
        let doubled = order > past.points.len();
        let nodes = back.len() - usize::from(doubled);
        for i in 0..nodes {
            let own = back[i];
            let mut weight = 1.0;
            // The sum of `1 / (own - other)`, which is how the weight bends at its own point.
            let mut bend = 0.0;
            for (j, &other) in back[..nodes].iter().enumerate() {
                if j != i {
                    weight *= other / (other - own);
                    bend += 1.0 / (other - own);
                }
            }
            if doubled {
                let start = back[nodes - 1];
                if i == nodes - 1 {
                    slope = weight * own;
                    weight *= 1.0 - own * bend;
                } else {
                    weight *= start / (start - own);
                }
            }
            weights[i] = weight;
        }
        let step = back[0];
        let bend = (back.iter().enumerate())
            .fold(1.0, |bend, (k, back)| bend * back / (step * (k + 1) as f64));
        let formula = 1.0 / back[..order].iter().map(|back| 1.0 / back).sum::<f64>();
        Estimate {
            order,
            share: formula / (formula + back[order]),
            bend,
            weights,
            slope,
        }
    }

    /// How far a store whose state is `x` at the step's end is from the predictor. `share` of it
    /// is the formula's error.
    #[inline]
    fn departure(&self, store: &Store, past: &Past, last: &Solution, x: f64) -> f64 {
        let mut predicted = self.weights[0] * store.state(last);
        let used = self.order.min(past.points.len());
        match &past.points[..used] {
            [] => {}
            [(_, p1)] => predicted += self.weights[1] * store.state(p1),
            [(_, p1), (_, p2)] => {
                predicted += self.weights[1] * store.state(p1);
                predicted += self.weights[2] * store.state(p2);
            }
            [(_, p1), (_, p2), (_, p3)] => {
                predicted += self.weights[1] * store.state(p1);
                predicted += self.weights[2] * store.state(p2);
                predicted += self.weights[3] * store.state(p3);
            }
            points => {
                for ((_, point), weight) in points.iter().zip(&self.weights[1..]) {
                    predicted += weight * store.state(point);
                }
            }
        }
        if self.slope != 0.0 {
            let start = past.points.last().map_or(last, |(_, start)| start);
            predicted += self.slope * store.slope(start);
        }
        x - predicted
    }
}

/// A solved step, as its error is read.
#[derive(Clone, Copy)]
pub(crate) struct Taken<'s> {
    pub(crate) stores: &'s Stores,
    pub(crate) past: &'s Past,
    /// Where it starts, and the solution there.
    pub(crate) at: Time,
    pub(crate) last: &'s Solution,
    pub(crate) h_ps: u64,
    /// The solution at its end, and how far the last Newton iteration moved each unknown.
    pub(crate) next: &'s Solution,
    pub(crate) moved: &'s [f64],
    pub(crate) ranges: &'s Ranges,
}

impl Taken<'_> {
    /// The step's error. Each store's state is held to `SHARE` of its range, the step's end
    /// included, plus its floor, so a store whose range is still 0 is held to a few nanovolts. A
    /// device capacitance that answers a chip's or a core's edge at `at` may use its charge
    /// floor, and a capacitor part its ripple's, or none within [`NEAR_EDGE`] of the edge. On a nonlinear circuit the step is also allowed
    /// how far the solve's last iteration moved it: Newton stops within its own tolerance of the
    /// level, and an error under that is the solve's, not the step's.
    ///
    /// The predictor is the polynomial of the formula's order through the points before the
    /// step's end: the state and the slope at a segment's start for backward Euler, and one more
    /// point for each order more, the start's slope standing in for the point before the start.
    /// With `T` how long before the step's end its oldest point is, and `1 / H` the sum over the
    /// others of one over the same, the error is the step's state less the predictor's, times
    /// `H / (H + T)`. At a constant step that is `1/2`, `2/11`, `3/25` and `12/137` at orders 1
    /// to 4.
    #[inline]
    pub(crate) fn error(&self) -> Error {
        let order = self.past.order;
        let (ratio, worst) = self.worst(&self.estimate(order));
        Error {
            ratio,
            worst,
            order,
        }
    }

    /// What `order` would make of the step, whose own error is `own`. `None` for an order under
    /// 2, over one more than the step's own, or with too few points.
    pub(crate) fn reach(&self, own: &Error, order: usize) -> Option<Reach> {
        let highest = MAX_ORDER.min(own.order + 1).min(self.past.known() - 1);
        if !(2..=highest).contains(&order)
            || order > 2 && !self.past.reads_near(self.at, self.h_ps, order)
        {
            return None;
        }
        let limited = MOST_TURN[order].is_finite();
        if order == own.order && !limited {
            let turn = 0.0;
            return Some(Reach {
                ratio: own.ratio,
                turn,
            });
        }
        let estimate = self.estimate(order);
        let (ratio, worst) = match order == own.order {
            true => (own.ratio, own.worst),
            false => self.worst(&estimate),
        };
        let turn = match worst {
            Some(k) if limited => self.turn(&estimate, &self.stores.stores[k]),
            _ => 0.0,
        };
        Some(Reach { ratio, turn })
    }

    fn estimate(&self, order: usize) -> Estimate {
        Estimate::new(self.past, self.at, self.h_ps, order)
    }

    /// The worst store's error over its tolerance as `estimate` has it, and that store.
    #[inline]
    fn worst(&self, estimate: &Estimate) -> (f64, Option<usize>) {
        let mut ratio = 0.0f64;
        let mut worst = None;
        let ranges = self.ranges.spans.iter().zip(&self.ranges.answers);
        for (k, (store, (&(lo, hi), answer))) in self.stores.stores.iter().zip(ranges).enumerate() {
            let x = store.state(self.next);
            let answers = self.at.as_ps() < answer.until;
            let tolerance =
                store.tolerance((lo.min(x), hi.max(x)), answers) + store.moved(self.moved);
            let error = estimate.departure(store, self.past, self.last, x) * estimate.share;
            let mut over = error.abs() / tolerance;
            if answers && store.is_part() {
                let last = store.state(self.last);
                over = over.min(store.near_edge(estimate.order, answer.edge, last, x));
            }
            if over > ratio {
                worst = Some(k);
            }
            ratio = ratio.max(over);
        }
        (ratio, worst)
    }

    /// How far, in radians, the ring `store` is on turned in the step, and 0 when it is on none.
    /// Two orders apart the derivatives of a ring that turns `a` a step are `-a^2` apart, and
    /// those of a decay have one sign.
    fn turn(&self, estimate: &Estimate, store: &Store) -> f64 {
        let x = store.state(self.next);
        let bend = |estimate: &Estimate| {
            estimate.departure(store, self.past, self.last, x) / estimate.bend
        };
        let squared = -bend(estimate) / bend(&self.estimate(estimate.order - 2));
        match squared > 0.0 {
            true => squared.sqrt(),
            false => 0.0,
        }
    }
}

fn seconds(ps: u64) -> f64 {
    ps as f64 / 1e12
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(
        stores: &Stores,
        past: &Past,
        at: Time,
        last: &Solution,
        h_ps: u64,
        (next, moved): (&Solution, &[f64]),
        ranges: &Ranges,
    ) -> Error {
        reaches(stores, past, at, last, h_ps, (next, moved), ranges).0
    }

    /// The step's error, and what each order would make of it.
    fn reaches(
        stores: &Stores,
        past: &Past,
        at: Time,
        last: &Solution,
        h_ps: u64,
        (next, moved): (&Solution, &[f64]),
        ranges: &Ranges,
    ) -> (Error, [Option<Reach>; MAX_ORDER + 1]) {
        let taken = Taken {
            stores,
            past,
            at,
            last,
            h_ps,
            next,
            moved,
            ranges,
        };
        let error = taken.error();
        (
            error,
            std::array::from_fn(|order| taken.reach(&error, order)),
        )
    }

    impl Ranges {
        /// Spans with no store answering an edge.
        fn of(spans: Vec<(f64, f64)>) -> Ranges {
            let answers = vec![Answer::default(); spans.len()];
            Ranges { spans, answers }
        }
    }

    /// One grounded capacitor of 1 F on net row 0, whose current is row 1.
    fn one_cap() -> Stores {
        Stores {
            stores: vec![Store {
                ends: [Node::Row(0), Node::Ground],
                branch: 1,
                size: 1.0,
                inductor: false,
                charge: CHGTOL,
                part: 0,
                abstol: ABSTOL,
            }],
        }
    }

    /// The state `v(t)` and its slope as row 0 and row 1 at `t` ps.
    fn point(v: impl Fn(f64) -> f64, dv: impl Fn(f64) -> f64, t: u64) -> (Time, Solution) {
        let s = seconds(t);
        (Time::from_ps(t), Solution::from(vec![v(s), dv(s)]))
    }

    /// The estimate against the true local error of each formula on `v = t^(p+1)`, whose last
    /// derivative is constant, so each estimate is exact up to rounding. With one point fewer
    /// the slope at the segment's start stands in for it.
    #[test]
    fn the_estimate_is_the_local_error_of_each_order() {
        let stores = one_cap();
        let wide = Ranges::of(vec![(-1e9, 1e9)]);
        // Steps of 2, 3, 4, 5 and 6 s, in ps.
        let t = [1, 3, 6, 10, 15, 21].map(|s| s * 1_000_000_000_000u64);
        for order in 1..=MAX_ORDER {
            for from_start in [false, true] {
                let p = order as i32;
                let v = |t: f64| (0..=p).map(|_| t).product::<f64>();
                let dv = |t: f64| f64::from(p + 1) * (0..p).map(|_| t).product::<f64>();
                let points = t[4 - order + usize::from(from_start)..4]
                    .iter()
                    .rev()
                    .map(|&t| point(v, dv, t))
                    .collect();
                let past = Past {
                    points,
                    from_start,
                    since_edge: 0,
                    order,
                };
                let (at, last) = point(v, dv, t[4]);
                // The formula's own step to the end from the exact past, solved for v' there.
                let step = past.integration(at, &last, t[5] - t[4]);
                let (g, rhs) = step.companion(1.0, |x| x.get(0));
                let x = (dv(seconds(t[5])) - rhs) / g;
                let next = Solution::from(vec![x, dv(seconds(t[5]))]);
                let wanted = (x - v(seconds(t[5]))).abs();
                let got = error(
                    &stores,
                    &past,
                    at,
                    &last,
                    t[5] - t[4],
                    (&next, &[0.0; 2]),
                    &wide,
                );
                let estimated = got.ratio * SHARE * 2e9;
                assert!(
                    (estimated - wanted).abs() <= 1e-9 * wanted,
                    "order {order}, start {from_start}: {estimated} vs {wanted}"
                );
                assert_eq!(got.order, order);
            }
        }
    }

    /// A step may leave for any order from 2 to one over its own that has its points.
    #[test]
    fn each_order_a_step_may_leave_for_is_estimated_where_the_points_reach() {
        let v = |t: f64| t * t * t;
        let dv = |t: f64| 3.0 * t * t;
        let stores = one_cap();
        let wide = Ranges::of(vec![(-1e9, 1e9)]);
        let t = [1, 2, 3, 4, 5].map(|s| s * 1_000_000_000_000u64);
        let beside = |points: &[u64], from_start: bool, order: usize| {
            let past = Past {
                points: points.iter().map(|&t| point(v, dv, t)).collect(),
                from_start,
                since_edge: 0,
                order,
            };
            let (at, last) = point(v, dv, t[3]);
            let (_, next) = point(v, dv, t[4]);
            let h = t[4] - t[3];
            let next = (&next, &[0.0; 2][..]);
            reaches(&stores, &past, at, &last, h, next, &wide)
                .1
                .map(|reach| reach.map(|reach| reach.ratio))
        };
        let [_, _, second, third, fourth] = beside(&[t[2], t[1], t[0]], false, 3);
        // The third difference of t^3 is 6, and BDF2's share of it is 2/11.
        let second = second.unwrap() * SHARE * 2e9;
        assert!((second - 12.0 / 11.0).abs() < 1e-9, "{second}");
        assert!(third.unwrap() * SHARE * 2e9 < 1e-9);
        assert_eq!(fourth, None, "three points and no slope reach order 3");
        assert!(beside(&[t[2], t[1], t[0]], true, 3)[4].is_some());
        assert!(beside(&[t[2], t[1], t[0]], true, 2)[4].is_none());
        assert!(beside(&[t[2], t[1], t[0]], true, 4)[2].is_some());
        let [_, first, second, third, _] = beside(&[t[2]], true, 2);
        assert_eq!((first, third), (None, None));
        assert!(second.is_some());
    }

    /// A ring turns by its angular frequency times the step, at both orders that ask. A decay
    /// does not ring, however fast.
    #[test]
    fn a_ring_s_turn_is_read_from_the_points_and_a_decay_s_is_none() {
        let stores = one_cap();
        let wide = Ranges::of(vec![(-1.0, 1.0)]);
        let turns = |v: &dyn Fn(f64) -> f64, dv: &dyn Fn(f64) -> f64| {
            let at = |k: u64| point(v, dv, k * 100_000_000_000);
            let past = Past {
                points: vec![at(13), at(12), at(11), at(10)],
                from_start: false,
                since_edge: 4,
                order: 4,
            };
            let ((now, last), (_, next)) = (at(14), at(15));
            let next = (&next, &[0.0; 2][..]);
            let h = 100_000_000_000;
            let (_, orders) = reaches(&stores, &past, now, &last, h, next, &wide);
            [2, 3, 4].map(|order: usize| orders[order].unwrap().turn)
        };
        // 2 rad/s and 0.1 s a step.
        let [second, third, fourth] =
            turns(&|t| libm::cos(2.0 * t), &|t| -2.0 * libm::sin(2.0 * t));
        assert_eq!(second, 0.0, "order 2 has no limit and does not ask");
        assert!((third - 0.2).abs() < 0.04, "{third}");
        assert!((fourth - 0.2).abs() < 0.04, "{fourth}");
        let decay = turns(&|t| libm::exp(-2.0 * t), &|t| -2.0 * libm::exp(-2.0 * t));
        assert_eq!(decay, [0.0; 3]);
    }

    /// From a segment's start, backward Euler's estimate is half its step's departure from the
    /// start's tangent, the true error on a parabola.
    #[test]
    fn backward_euler_from_a_start_reads_the_start_s_slope() {
        let v = |t: f64| t * t;
        let dv = |t: f64| 2.0 * t;
        let stores = one_cap();
        let wide = Ranges::of(vec![(-1e9, 1e9)]);
        let (at, last) = point(v, dv, 1_000_000_000_000);
        let h = 1_000_000_000_000;
        // v(2) = v(1) + h v'(2) with v' exact: 1 + 4 = 5 against the true 4.
        let next = Solution::from(vec![5.0, 4.0]);
        let got = error(
            &stores,
            Past::START,
            at,
            &last,
            h,
            (&next, &[0.0; 2]),
            &wide,
        );
        assert!(
            (got.ratio * SHARE * 2e9 - 1.0).abs() < 1e-9,
            "{}",
            got.ratio
        );
        assert_eq!(got.order, 1);
    }

    /// A store is also allowed how far its ends moved on the solve's last Newton iteration,
    /// and its current's own move does not count.
    #[test]
    fn the_tolerance_takes_the_last_newton_move_at_the_ends() {
        let stores = one_cap();
        let ranges = Ranges::of(vec![(0.0, 0.0)]);
        let (at, last) = point(|t| t * t, |t| 2.0 * t, 1_000_000_000_000);
        let next = Solution::from(vec![5.0, 4.0]);
        let ratio = |moved: [f64; 2]| {
            let h = 1_000_000_000_000;
            error(&stores, Past::START, at, &last, h, (&next, &moved), &ranges).ratio
        };
        // Backward Euler's error is half of 5 against the tangent's 3, and the range is 0 to 5.
        let tolerance = SHARE * 5.0 + VNTOL;
        assert!((ratio([0.0, 0.0]) * tolerance - 1.0).abs() < 1e-12);
        assert!((ratio([1e-6, 0.0]) * (tolerance + 1e-6) - 1.0).abs() < 1e-12);
        assert_eq!(ratio([0.0, 1.0]), ratio([0.0, 0.0]));
    }

    /// A device's capacitance is held to its charge, 2e-16 C, up to 3e-6 of its range. One that
    /// has not moved, a capacitor part and a large capacitance keep Newton's 1 nV an end.
    #[test]
    fn a_device_s_capacitance_is_held_to_its_charge_up_to_a_share_of_its_swing() {
        let cap = |farad: f64, charge: f64| Store {
            ends: [Node::Row(0), Node::Row(1)],
            branch: 2,
            size: farad,
            inductor: false,
            charge,
            part: 0,
            abstol: ABSTOL,
        };
        let near = |got: f64, want: f64| (got - want).abs() <= 1e-9 * want;
        // 1 pF that has not moved, or has rippled 0.1 mV: 3e-6 of it is under 1 nV an end.
        assert_eq!(cap(1e-12, CHGTOL).floor(0.0, true), 2.0 * VNTOL);
        assert_eq!(cap(1e-12, CHGTOL).floor(1e-4, true), 2.0 * VNTOL);
        // 1 fF over 1.5 mV: 3e-6 of it, 4.5 nV, not 0.2 V.
        assert!(near(cap(1e-15, CHGTOL).floor(1.5e-3, true), 4.5e-9));
        // 1 fF over 5 V: 3e-6 of 5 V, not 0.2 V.
        assert!(near(cap(1e-15, CHGTOL).floor(5.0, true), 1.5e-5));
        // 21 pF over 3.3 V: its charge, 9.5 uV, is under 3e-6 of 3.3 V.
        assert!(near(cap(21e-12, CHGTOL).floor(3.3, true), CHGTOL / 21e-12));
        assert_eq!(cap(1e-6, CHGTOL).floor(0.0, true), 2.0 * VNTOL);
        assert_eq!(cap(1e-12, 0.0).floor(0.0, true), 2.0 * VNTOL);
        assert_eq!(cap(1e-12, 0.0).floor(5.0, true), 2.0 * VNTOL);
        // Outside an edge's answer every capacitance keeps 1 nV an end.
        assert_eq!(cap(1e-15, CHGTOL).floor(5.0, false), 2.0 * VNTOL);
        assert_eq!(cap(21e-12, CHGTOL).floor(3.3, false), 2.0 * VNTOL);
    }

    /// A capacitor part that ripples after a chip's edge is held to 22 nV, at any level and however
    /// little it has swung. One that swings more than 0.21 V keeps `SHARE` of it, and so does each
    /// outside an edge's answer. A device's capacitance and an inductor keep their floors.
    #[test]
    fn a_capacitor_part_that_ripples_is_held_to_22_nv() {
        let store = |inductor: bool, charge: f64| Store {
            ends: [Node::Row(0), Node::Ground],
            branch: 1,
            size: 1e-7,
            inductor,
            charge,
            part: 0,
            abstol: ABSTOL,
        };
        let part = store(false, 0.0);
        let near = |got: f64, want: f64| (got - want).abs() <= 1e-6 * want;
        for level in [0.0, 5.0, 60.0] {
            let of = |swing: f64| part.tolerance((level, level + swing), true);
            assert_eq!(of(0.0), RIPPLE);
            assert!(near(of(0.1), 2.2e-8), "{level} V: {}", of(0.1));
            assert!(near(of(5.0), 5e-7 + VNTOL), "{level} V: {}", of(5.0));
            let idle = part.tolerance((level, level + 0.1), false);
            assert!(near(idle, 1e-8 + VNTOL), "{level} V: {idle}");
        }
        let coil = store(true, 0.0).tolerance((0.0, 0.1), true);
        assert!(near(coil, 1e-8 + ABSTOL), "{coil}");
    }

    /// Within `NEAR_EDGE` of the voltage an edge found it at, a capacitor part's step may move it by
    /// half of what is left, on an order that settles a fast mode.
    #[test]
    fn a_capacitor_part_near_the_edge_s_voltage_may_move_half_the_way_out() {
        let part = Store {
            ends: [Node::Row(0), Node::Ground],
            branch: 1,
            size: 1e-5,
            inductor: false,
            charge: 0.0,
            part: 0,
            abstol: ABSTOL,
        };
        let ratio = |order: usize, last: f64, next: f64| {
            part.near_edge(order, 0.0, last * NEAR_EDGE, next * NEAR_EDGE)
        };
        for (order, last, next) in [(1, 0.0, 0.5), (2, 0.0, -0.5), (2, 0.5, 0.75)] {
            let all = ratio(order, last, next);
            assert!((all - 1.0).abs() < 1e-12, "{all}");
        }
        assert!(ratio(1, 0.0, 0.51) > 1.0);
        // One that has settled there may grow its step by the most.
        assert_eq!(ratio(2, 0.5, 0.5), 0.0);
        for (order, next) in [(1, 1.0), (2, -1.5), (3, 0.1), (4, 0.1)] {
            assert_eq!(ratio(order, 0.0, next), f64::INFINITY);
        }
    }

    /// A device's capacitance whose slope a chip's or a core's edge moved, by enough to move
    /// `ANSWER_SHARE` of its range in `ANSWER_PS`, answers it for `ANSWER_PS`. One whose slope
    /// stayed and one the edge only nudged do not, and an edge that moves nothing leaves each
    /// answer as it was. A capacitor part answers every edge, for `RIPPLE_PS`.
    #[test]
    fn a_device_s_capacitance_answers_the_edge_that_moved_it() {
        let cap = |branch: usize, charge: f64| Store {
            ends: [Node::Row(0), Node::Ground],
            branch,
            size: 1e-12,
            inductor: false,
            charge,
            part: 0,
            abstol: ABSTOL,
        };
        let stores = Stores {
            stores: vec![cap(1, CHGTOL), cap(2, CHGTOL), cap(3, 0.0), cap(4, CHGTOL)],
        };
        // The fourth's 1 nA is over Newton's tolerance, and moves 1 pF 5 mV in 5 us.
        let step = Solution::from(vec![1.0, 0.0, 1e-6, 0.0, 0.0]);
        let held = Solution::from(vec![1.0, 1e-6, 1e-6, 1e-6, 1e-9]);
        let at = Time::from_ps(7_000);
        let until = |ranges: &Ranges| -> Vec<u64> {
            ranges.answers.iter().map(|answer| answer.until).collect()
        };
        let ranges = Ranges::of(vec![(0.0, 3.3); 4]).answer(&stores, &step, &held, at);
        assert_eq!(until(&ranges), [7_000 + ANSWER_PS, 0, 7_000 + RIPPLE_PS, 0]);
        let later = ranges.answer(&stores, &held, &held, Time::from_ps(9_000));
        assert_eq!(until(&later), [7_000 + ANSWER_PS, 0, 9_000 + RIPPLE_PS, 0]);
        let again = ranges.answer(&stores, &step, &held, Time::from_ps(9_000));
        assert_eq!(until(&again), [9_000 + ANSWER_PS, 0, 9_000 + RIPPLE_PS, 0]);
        // 5 mV is over a tenth of a 40 mV range.
        let small = Ranges::of(vec![(0.0, 3.3), (0.0, 3.3), (0.0, 3.3), (1.0, 1.04)]);
        let nudged = small.answer(&stores, &step, &held, at);
        assert_eq!(
            until(&nudged),
            [7_000 + ANSWER_PS, 0, 7_000 + RIPPLE_PS, 7_000 + ANSWER_PS]
        );
    }

    /// The first step after an edge: the store's tolerance over the jump the edge gave its
    /// slope, at most the root of the tolerance over the bend its slope had before, or the
    /// tolerance over its slope when that is longer. A store that only drifts sets no step,
    /// however fast it drifts.
    #[test]
    fn a_store_s_jump_and_bend_set_the_restart_step_and_its_drift_does_not() {
        let stores = one_cap();
        let ranges = Ranges::of(vec![(0.0, 1.0)]);
        let tolerance = SHARE + VNTOL;
        // On 1 F the slope is the current, row 1.
        let at = |slope: f64| Solution::from(vec![0.5, slope]);
        let first = |before: f64, step: f64, held: f64| {
            stores
                .restart_step(
                    (&at(step), &at(held)),
                    (&at(before), 1.0),
                    &ranges,
                    Time::ZERO,
                )
                .0
        };
        let by = |before: f64, step: f64, held: f64| {
            stores
                .restart_step(
                    (&at(step), &at(held)),
                    (&at(before), 1.0),
                    &ranges,
                    Time::ZERO,
                )
                .1
        };
        // A drift of 3 V/s, which the old rule held to the tolerance over 3 V/s, 34 ns.
        assert_eq!(first(3.0, 3.0, 3.0), u64::MAX);
        assert_eq!(by(3.0, 3.0, 3.0), None);
        // A jump of an eighth of the tolerance a second: 8 s.
        assert_eq!(first(0.0, 0.0, tolerance / 8.0), 8_000_000_000_000);
        assert_eq!(by(0.0, 0.0, tolerance / 8.0), Some(0));
        assert_eq!(first(3.0, 3.0, 3.0 + 1e9), 0);
        // A bend of 1 V/s over the second before: the root of the tolerance, about 318 us.
        assert_eq!(first(2.0, 3.0, 3.0), (tolerance.sqrt() * 1e12) as u64);
        // The shorter of the two.
        assert_eq!(
            first(2.0, 3.0, 3.0 + tolerance / 8.0),
            (tolerance.sqrt() * 1e12) as u64
        );
        assert_eq!(first(2.0, 3.0, 3.0 + 1.0), (tolerance * 1e12) as u64);
        // A jump within Newton's tolerance on the current, 1e-6 of it, is none.
        assert_eq!(first(1.0, 1.0, 1.0 + 5e-7), u64::MAX);
        assert_eq!(first(1.0 + 5e-7, 1.0, 1.0), u64::MAX);
        // A slope that has decayed to 1 uV/s keeps the tolerance over it, 101 ms, though its
        // bend alone would allow 10 ms.
        assert_eq!(first(1e-3, 1e-6, 1e-6), (tolerance / 1e-6 * 1e12) as u64);
    }

    /// The tolerance is a share of the range, so the same motion on another level gives the
    /// same ratio.
    #[test]
    fn the_tolerance_is_the_range_s_share_and_not_the_level_s() {
        let stores = one_cap();
        let ratio = |level: f64| {
            let last = Solution::from(vec![level, 1e-3]);
            let next = Solution::from(vec![level + 1e-3 + 1e-6, 1e-3]);
            let ranges = Ranges::of(vec![(level - 1.0, level + 1.0)]);
            error(
                &stores,
                Past::START,
                Time::from_ps(1),
                &last,
                1_000_000_000_000,
                (&next, &[0.0; 2]),
                &ranges,
            )
            .ratio
        };
        for level in [5.0, 1e3] {
            assert!(
                (ratio(0.0) - ratio(level)).abs() <= 1e-6 * ratio(0.0),
                "{level}"
            );
        }
    }

    /// A prediction reads the points since the last edge, up to the order, and is exact on a
    /// polynomial of as many.
    #[test]
    fn a_prediction_reads_no_point_before_an_edge() {
        let at = |k: u64| {
            let t = k as f64;
            (Time::from_ps(k), Solution::from(vec![t * t]))
        };
        let plan = Plan { h: 1, order: 2 };
        let mut past = Past::START.clone();
        assert_eq!(past.predict(Time::from_ps(0), &at(0).1, 1), None);
        for k in 0..3 {
            past = past.advance(at(k), Time::from_ps(k + 1), plan);
        }
        let ahead = |past: &Past| {
            past.predict(Time::from_ps(3), &at(3).1, 2)
                .map(|x| x.get(0))
        };
        assert!((ahead(&past).unwrap() - 25.0).abs() < 1e-12);
        let crossed = past.across_edge();
        assert_eq!(ahead(&crossed), None);
        let one = crossed.advance(at(3), Time::from_ps(4), plan);
        // The line through 9 at 3 and 16 at 4.
        let line = one.predict(Time::from_ps(4), &at(4).1, 1).unwrap().get(0);
        assert!((line - 23.0).abs() < 1e-12);
    }

    fn times(past: &Past) -> Vec<u64> {
        past.points.iter().map(|(at, _)| at.as_ps()).collect()
    }

    #[test]
    fn a_step_more_than_twice_the_last_leaves_the_last_point_out() {
        let solution = Solution::from(vec![0.0]);
        let plan = |h: u64| Plan { h, order: 2 };
        let from = |at: u64| (Time::from_ps(at), solution.clone());
        let now = Time::from_ps;
        let one = Past::START.clone().advance(from(0), now(10), plan(20));
        assert_eq!((times(&one), one.order), (vec![0], 2));
        let same = one.clone().advance(from(10), now(20), plan(21));
        assert_eq!(times(&same), [0]);
        let two = one.advance(from(10), now(20), plan(20));
        assert_eq!((times(&two), two.order), (vec![10, 0], 2));
        let start = Past::START.clone().advance(from(0), now(10), plan(21));
        assert_eq!((times(&start), start.order), (vec![], 1));
    }

    #[test]
    fn an_order_over_2_waits_until_its_estimate_reads_near_points_alone() {
        let solution = Solution::from(vec![0.0]);
        // Three steps of 100 ps that follow a point `gap` ps before them.
        let orders = |gap: u64| {
            let mut past = Past::START.clone();
            let mut at = 0;
            let mut orders = Vec::new();
            for landed in [gap, 100, 100, 100] {
                let from = (Time::from_ps(at), solution.clone());
                at += landed;
                let plan = Plan { h: 100, order: 4 };
                past = past.advance(from, Time::from_ps(at), plan);
                orders.push(past.order);
            }
            orders
        };
        assert_eq!(orders(100), [2, 3, 4, 4]);
        // Its end is 200 ps from where the step before it starts and 1000 ps, or 1001, from the
        // point before that.
        assert_eq!(orders(800), [2, 3, 4, 4]);
        assert_eq!(orders(801), [2, 2, 4, 4]);
        assert_eq!(orders(100_000), [2, 2, 2, 3]);
    }

    #[test]
    fn the_order_waits_for_its_points_and_for_a_step_its_growth_allows() {
        let solution = Solution::from(vec![0.0]);
        let mut past = Past::START.clone();
        let mut orders = Vec::new();
        for k in 0..6 {
            let from = (Time::from_ps(100 * k), solution.clone());
            let now = Time::from_ps(100 * (k + 1));
            let after = |h: u64| {
                past.clone()
                    .advance(from.clone(), now, Plan { h, order: 4 })
            };
            orders.push([after(100), after(126), after(151)].map(|past| past.order));
            past = after(100);
        }
        assert_eq!(
            orders,
            [
                [2, 2, 2],
                [3, 3, 2],
                [4, 3, 2],
                [4, 3, 2],
                [4, 3, 2],
                [4, 3, 2]
            ]
        );
        assert_eq!(times(&past), [500, 400, 300, 200]);
        assert!(!past.from_start);
    }
}
