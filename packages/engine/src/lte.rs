//! The integrator's memory and its local truncation error. Pure: solutions in, a formula and an
//! error out.
//!
//! Every capacitor and inductor is a [`Store`]: a state that moves at a slope the rest of the
//! circuit sets. A step is backward Euler from a segment's start, t = 0 or a restart solve, and
//! the variable-step BDF2 formula after it. Both are L-stable, so a mode much faster than the
//! step decays within it, and a slow one keeps its amplitude to within BDF2's own damping,
//! `(w h)^4 / 4` a step.
//!
//! The error is Milne's: the step's state against a predictor of the same order through the
//! points before it, scaled by the ratio of the two formulas' error constants.

use orbe_model::Time;

use crate::netlist::{Model, Netlist};

use crate::element;
use crate::mna::{Layout, Node, Solution};
use crate::newton::{ABSTOL, Integration, RELTOL, VNTOL};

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
/// or a core's edge, up to [`RIPPLE_SHARE`] of its range. A supply's capacitor sits charged and
/// moves a few millivolts with each load a chip switches, and at [`SHARE`] of so small a range the
/// rail took about 50 steps to settle after every edge.
///
/// The errors of the steps after an edge add up, so this is far under the 5 uV that
/// `docs/engine/bars.md` keeps a supply an ADC measures against to. With a 100 mA load that a Nano's
/// pin switches at 31 kHz, its 5 V stays within 0.9 uV of a run at 0.5 us steps. At 30 nV it leaves
/// it by 1.2 uV, and at 0.2 uV by 5.2 uV, which moved 2 of 15000 codes by one.
const RIPPLE: f64 = 2.2e-8;

/// The share of its range a capacitor part may be off by on one step, when [`RIPPLE`] is more. A
/// capacitor's current is read as a share of its own swing, whatever the level under it. A
/// 1.5 mV step through 10 ohm onto 1 uF at 5 V, held to this share, stays within 3.2e-4 of its
/// closed form, a third of the 1e-3 the ngspice references allow. Held to 0.5 uV, 11 times this
/// share, it leaves that bound at 2.0e-3.
const RIPPLE_SHARE: f64 = 3e-5;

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

    /// How far off a capacitor part's voltage may be on one step for a swing of `range` while it
    /// `answers` a chip's or a core's edge: [`RIPPLE`], up to [`RIPPLE_SHARE`] of the swing. 0
    /// otherwise.
    fn ripple(&self, range: f64, answers: bool) -> f64 {
        match answers && self.is_part() {
            true => RIPPLE.min(RIPPLE_SHARE * range),
            false => 0.0,
        }
    }

    /// `SHARE` of the range `lo` to `hi` plus the floor, or the ripple's when that is more.
    fn tolerance(&self, (lo, hi): (f64, f64), answers: bool) -> f64 {
        let range = hi - lo;
        (SHARE * range + self.floor(range, answers)).max(self.ripple(range, answers))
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
        for (k, (store, (&range, &until))) in self
            .stores
            .iter()
            .zip(ranges.spans.iter().zip(&ranges.until))
            .enumerate()
        {
            let tolerance = store.tolerance(range, at.as_ps() < until);
            let decays = tolerance / store.slope(held).abs();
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

/// The accepted points before the latest one that the next step reads, since its segment
/// started at t = 0 or at a restart solve.
#[derive(Clone, Debug)]
pub(crate) enum Past {
    /// The latest point starts a segment. Its slopes are the circuit's own, so the next step
    /// is backward Euler, and its estimate starts from them.
    Start,
    /// The segment's start, the one point before the latest. Its slopes are exact, so the
    /// estimate reads them.
    One {
        start: (Time, Solution),
        since_edge: usize,
    },
    /// The two points before the latest, the newer first.
    ///
    /// `since_edge` counts those since the last restart solve. The stores run on across one that
    /// moves no slope, and every other unknown may jump there.
    Two {
        before: (Time, Solution),
        older: (Time, Solution),
        since_edge: usize,
    },
}

impl Past {
    /// After a step from `(at, last)` is accepted. `keep` is false when the next step would be
    /// more than twice the one accepted, as after a step a breakpoint or a watch cut short.
    /// BDF2 is zero-stable only while a step is under `1 + sqrt(2)` times the one before, so
    /// `(at, last)` is left out, and the next step reads the points before it.
    pub(crate) fn advance(self, at: Time, last: Solution, keep: bool) -> Past {
        if !keep {
            return self;
        }
        match self {
            Past::Start => Past::One {
                start: (at, last),
                since_edge: 1,
            },
            Past::One { start, since_edge } => Past::Two {
                before: (at, last),
                older: start,
                since_edge: since_edge + 1,
            },
            Past::Two {
                before, since_edge, ..
            } => Past::Two {
                before: (at, last),
                older: before,
                since_edge: (since_edge + 1).min(2),
            },
        }
    }

    /// The same points before a restart solve that moved no store's slope.
    pub(crate) fn across_edge(mut self) -> Past {
        match &mut self {
            Past::Start => {}
            Past::One { since_edge, .. } | Past::Two { since_edge, .. } => *since_edge = 0,
        }
        self
    }

    /// 1 for backward Euler, 2 for BDF2.
    pub(crate) fn order(&self) -> u32 {
        match self {
            Past::Start => 1,
            Past::One { .. } | Past::Two { .. } => 2,
        }
    }

    /// Where the line through `last` at `at` and the one point before it, or the parabola through
    /// it and the two before, leads after `h` ps. It reads no point before an edge. `None` when
    /// the last edge was at `last`.
    pub(crate) fn predict(&self, at: Time, last: &Solution, h: u64) -> Option<Solution> {
        let ahead = |then: Time| (at.as_ps() + h - then.as_ps()) as f64;
        let h = h as f64;
        let of = |weight: f64, x: &Solution| -> Vec<f64> {
            x.components().iter().map(|x| weight * x).collect()
        };
        let sum = |mut sum: Vec<f64>, weight: f64, x: &Solution| {
            for (sum, x) in sum.iter_mut().zip(x.components()) {
                *sum += weight * x;
            }
            sum
        };
        let predicted = match self {
            Past::Start | Past::One { since_edge: 0, .. } | Past::Two { since_edge: 0, .. } => {
                return None;
            }
            Past::One {
                start: (then, near),
                ..
            }
            | Past::Two {
                before: (then, near),
                since_edge: 1,
                ..
            } => {
                let b1 = ahead(*then);
                sum(of(b1 / (b1 - h), last), h / (h - b1), near)
            }
            Past::Two {
                before: (then, before),
                older: (old, older),
                ..
            } => {
                let (b1, b2) = (ahead(*then), ahead(*old));
                let own = b1 * b2 / ((b1 - h) * (b2 - h));
                let near = sum(of(own, last), h * b2 / ((h - b1) * (b2 - b1)), before);
                sum(near, h * b1 / ((h - b2) * (b1 - b2)), older)
            }
        };
        Some(Solution::from(predicted))
    }

    /// The formula for a step of `h` ps from `previous` at `at`. BDF2 is the slope at the step's
    /// end of the parabola through the step's end, `previous` and the point before it, with
    /// `w` the step over the one before: `((1 + 2w) / (1 + w) * x - (1 + w) * x0 +
    /// w^2 / (1 + w) * x1) / h`.
    pub(crate) fn integration<'p>(
        &'p self,
        at: Time,
        previous: &'p Solution,
        h_ps: u64,
    ) -> Integration<'p> {
        let before = match self {
            Past::Start => None,
            Past::One { start: point, .. } | Past::Two { before: point, .. } => Some(point),
        };
        let (coefficients, before) = match before {
            None => ([1.0, -1.0, 0.0], None),
            Some((then, solution)) => {
                let w = h_ps as f64 / (at.as_ps() - then.as_ps()) as f64;
                let coefficients = [(1.0 + 2.0 * w) / (1.0 + w), -(1.0 + w), w * w / (1.0 + w)];
                (coefficients, Some(solution))
            }
        };
        Integration {
            h_ps,
            coefficients,
            previous,
            before,
        }
    }
}

/// Each store's lowest and highest state since t = 0, in `Stores` order, and the time in ps
/// before which a step that starts is held to its charge floor, or to a capacitor part's ripple.
/// The tolerance is a share of that range, so it does not depend on the level the store sits at.
#[derive(Clone, Debug)]
pub(crate) struct Ranges {
    spans: Vec<(f64, f64)>,
    until: Vec<u64>,
}

impl Ranges {
    pub(crate) fn start(stores: &Stores, x: &Solution) -> Ranges {
        Ranges {
            spans: stores
                .stores
                .iter()
                .map(|store| (store.state(x), store.state(x)))
                .collect(),
            until: vec![0; stores.stores.len()],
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
            until: self.until.clone(),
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
            until: stores
                .stores
                .iter()
                .zip(self.spans.iter().zip(&self.until))
                .map(|(store, (&(lo, hi), &until))| match store.is_part() {
                    true => until.max(end(RIPPLE_PS)),
                    false if store.answers(step, held, hi - lo) => until.max(end(ANSWER_PS)),
                    false => until,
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
    pub(crate) order: u32,
}

/// The error of a step of `h` ps from `last` at `at` to `next`, the step's end with how far its
/// last Newton iteration moved each unknown. Each store's state is held to
/// `SHARE` of its range, the step's end included, plus its floor, so a store whose range is
/// still 0 is held to a few nanovolts. A device capacitance that answers a chip's or a core's
/// edge at `at` may use its charge floor, and a capacitor part its ripple's. On a nonlinear
/// circuit the step is also allowed how far the solve's last iteration moved it: Newton stops
/// within its own tolerance of the level, and an error under that is the solve's, not the step's.
///
/// The predictor is the polynomial of the formula's order through the points the formula
/// reads: the state and the slope at a segment's start for backward Euler, and for BDF2 the
/// last two points with the slope at the start, or the last three. With `h` the step, `h1`
/// the one before and `h2` the one before that, 0 where the start's slope stands in for a
/// point, the error is the step's state less the predictor's, times `1/2` for backward Euler and
/// `h (h + h1) / (h (h + h1) + (2h + h1)(h + h1 + h2))` for BDF2, `2/11` at a constant step.
///
/// Its one caller, the step's check, inlines it wherever the crate's code units split.
#[inline]
pub(crate) fn error(
    stores: &Stores,
    past: &Past,
    at: Time,
    last: &Solution,
    h_ps: u64,
    (next, moved): (&Solution, &[f64]),
    ranges: &Ranges,
) -> Error {
    error_with(stores, past, at, last, h_ps, (next, moved), ranges)
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn error_with(
    stores: &Stores,
    past: &Past,
    at: Time,
    last: &Solution,
    h_ps: u64,
    (next, moved): (&Solution, &[f64]),
    ranges: &Ranges,
) -> Error {
    let h = seconds(h_ps);
    let since = |then: Time| seconds(at.as_ps() - then.as_ps());
    let mut ratio = 0.0f64;
    let mut worst = None;
    for (k, (store, (&(lo, hi), &until))) in stores
        .stores
        .iter()
        .zip(ranges.spans.iter().zip(&ranges.until))
        .enumerate()
    {
        let x0 = store.state(last);
        let x = store.state(next);
        let predicted = |h1: f64, h2: f64, d1: f64, d2: f64| {
            let curve = (d1 - d2) / (h1 + h2);
            x0 + h * d1 + h * (h + h1) * curve
        };
        let error = match past {
            Past::Start => (x - (x0 + h * store.slope(last))) / 2.0,
            Past::One {
                start: (then, start),
                ..
            } => {
                let h1 = since(*then);
                let d1 = (x0 - store.state(start)) / h1;
                let p = predicted(h1, 0.0, d1, store.slope(start));
                (x - p) * h / (3.0 * h + h1)
            }
            Past::Two {
                before: (then, before),
                older: (old, older),
                ..
            } => {
                let h1 = since(*then);
                let h2 = seconds(then.as_ps() - old.as_ps());
                let d1 = (x0 - store.state(before)) / h1;
                let d2 = (store.state(before) - store.state(older)) / h2;
                let p = predicted(h1, h2, d1, d2);
                let near = h * (h + h1);
                (x - p) * near / (near + (2.0 * h + h1) * (h + h1 + h2))
            }
        };
        let answers = at.as_ps() < until;
        let tolerance = store.tolerance((lo.min(x), hi.max(x)), answers) + store.moved(moved);
        let over = error.abs() / tolerance;
        if over > ratio {
            worst = Some(k);
        }
        ratio = ratio.max(over);
    }
    Error {
        ratio,
        worst,
        order: past.order(),
    }
}

fn seconds(ps: u64) -> f64 {
    ps as f64 / 1e12
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Ranges {
        /// Spans with no store answering an edge.
        fn of(spans: Vec<(f64, f64)>) -> Ranges {
            let until = vec![0; spans.len()];
            Ranges { spans, until }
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

    /// The estimate against the true local error of each formula on `v = t^3`, whose third
    /// derivative is constant, so each estimate is exact up to rounding.
    #[test]
    fn the_estimate_is_the_local_error_of_bdf2_on_a_cubic() {
        let v = |t: f64| t * t * t;
        let dv = |t: f64| 3.0 * t * t;
        let stores = one_cap();
        let wide = Ranges::of(vec![(-1e9, 1e9)]);
        // Steps of 2, 3 and 5 s, in ps.
        let t = [
            1_000_000_000_000u64,
            3_000_000_000_000,
            6_000_000_000_000,
            11_000_000_000_000,
        ];
        let [p0, p1, p2, _] = t.map(|t| point(v, dv, t));
        let past = Past::Two {
            before: p1.clone(),
            older: p0.clone(),
            since_edge: 2,
        };
        // BDF2's own step to t3 from the exact past, solved for v'(t3) = 3 t3^2.
        let step = past.integration(p2.0, &p2.1, t[3] - t[2]);
        let h = step.h();
        let [a0, a1, a2] = step.coefficients;
        let x = (h * dv(seconds(t[3])) - a1 * v(seconds(t[2])) - a2 * v(seconds(t[1]))) / a0;
        let next = Solution::from(vec![x, dv(seconds(t[3]))]);
        let wanted = (x - v(seconds(t[3]))).abs();
        let got = error(
            &stores,
            &past,
            p2.0,
            &p2.1,
            t[3] - t[2],
            (&next, &[0.0; 2]),
            &wide,
        );
        let estimated = got.ratio * SHARE * 2e9;
        assert!(
            (estimated - wanted).abs() <= 1e-9 * wanted,
            "{estimated} vs {wanted}"
        );
        assert_eq!(got.order, 2);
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
            &Past::Start,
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
            error(
                &stores,
                &Past::Start,
                at,
                &last,
                h,
                (&next, &moved),
                &ranges,
            )
            .ratio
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

    /// A capacitor part that ripples after a chip's edge is held to a share of its own swing, up to
    /// 22 nV, at any level. One that swings more than 0.21 V keeps `SHARE` of it, and so does each
    /// outside an edge's answer. A device's capacitance and an inductor keep their floors.
    #[test]
    fn a_capacitor_part_that_ripples_is_held_to_a_share_of_its_swing() {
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
            assert_eq!(of(0.0), VNTOL);
            assert!(near(of(5e-4), 1.5e-8), "{level} V: {}", of(5e-4));
            assert!(near(of(0.1), 2.2e-8), "{level} V: {}", of(0.1));
            assert!(near(of(5.0), 5e-7 + VNTOL), "{level} V: {}", of(5.0));
            let idle = part.tolerance((level, level + 0.1), false);
            assert!(near(idle, 1e-8 + VNTOL), "{level} V: {idle}");
        }
        let coil = store(true, 0.0).tolerance((0.0, 0.1), true);
        assert!(near(coil, 1e-8 + ABSTOL), "{coil}");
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
        let ranges = Ranges::of(vec![(0.0, 3.3); 4]).answer(&stores, &step, &held, at);
        assert_eq!(ranges.until, [7_000 + ANSWER_PS, 0, 7_000 + RIPPLE_PS, 0]);
        let later = ranges.answer(&stores, &held, &held, Time::from_ps(9_000));
        assert_eq!(later.until, [7_000 + ANSWER_PS, 0, 9_000 + RIPPLE_PS, 0]);
        let again = ranges.answer(&stores, &step, &held, Time::from_ps(9_000));
        assert_eq!(again.until, [9_000 + ANSWER_PS, 0, 9_000 + RIPPLE_PS, 0]);
        // 5 mV is over a tenth of a 40 mV range.
        let small = Ranges::of(vec![(0.0, 3.3), (0.0, 3.3), (0.0, 3.3), (1.0, 1.04)]);
        let nudged = small.answer(&stores, &step, &held, at);
        assert_eq!(
            nudged.until,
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
                &Past::Start,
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

    #[test]
    fn a_step_more_than_twice_the_last_leaves_the_last_point_out() {
        let a = (Time::from_ps(0), Solution::from(vec![0.0]));
        let b = (Time::from_ps(10), Solution::from(vec![1.0]));
        let one = Past::Start.advance(a.0, a.1.clone(), true);
        assert!(matches!(&one, Past::One { start, .. } if start.0 == a.0));
        let same = one.clone().advance(b.0, b.1.clone(), false);
        assert!(matches!(&same, Past::One { start, .. } if start.0 == a.0));
        let two = one.advance(b.0, b.1, true);
        assert!(
            matches!(&two, Past::Two { before, older, .. } if before.0 == b.0 && older.0 == a.0)
        );
        assert!(matches!(Past::Start.advance(a.0, a.1, false), Past::Start));
    }

    /// A prediction reads the points since the last edge, up to three, and is exact on a
    /// polynomial of as many.
    #[test]
    fn a_prediction_reads_no_point_before_an_edge() {
        let at = |k: u64| {
            let t = k as f64;
            (Time::from_ps(k), Solution::from(vec![t * t]))
        };
        let mut past = Past::Start;
        assert_eq!(past.predict(Time::from_ps(0), &at(0).1, 1), None);
        for k in 0..3 {
            past = past.advance(at(k).0, at(k).1, true);
        }
        let ahead = |past: &Past| {
            past.predict(Time::from_ps(3), &at(3).1, 2)
                .map(|x| x.get(0))
        };
        assert!((ahead(&past).unwrap() - 25.0).abs() < 1e-12);
        let crossed = past.across_edge();
        assert_eq!(ahead(&crossed), None);
        let one = crossed.advance(at(3).0, at(3).1, true);
        // The line through 9 at 3 and 16 at 4.
        let line = one.predict(Time::from_ps(4), &at(4).1, 1).unwrap().get(0);
        assert!((line - 23.0).abs() < 1e-12);
    }
}
