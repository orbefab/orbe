//! The rail island in the step loop: which stores take [`crate::island`]'s coupled exact step,
//! the admittance each step refits, and the past its error reads.
//!
//! The island is every capacitor part with one end on ground, a parallel group counted once,
//! whose other end is not held to ground by ideal voltage sources alone and has a DC path to
//! ground through some part. A store held by sources cannot move apart from them, so it has no
//! mode of its own, and its admittance would be infinite. A store with no DC path, as on a
//! crystal pin, sees only `gmin`: no part drives it, so its step has no error to bound and the
//! island would only carry it. A store on an inductor's end is left out too. The island reads
//! the rest of the circuit as an admittance and a drive, and a coil rings with the store at a
//! rate no admittance holds: an LC tank stepped so gained 4.6e-6 of its amplitude over 20
//! periods, where its 1 uohm takes 2e-6. The selection reads the netlist and nothing else.
//!
//! Each landing refits `Y`, the admittance the rest of the circuit shows the island, from the
//! factorization of the landing's own solve: perturbing each island branch's right-hand side by
//! one moves its states by `dv` and its currents by `di`, and the rest of the circuit gives
//! `di = -Y dv` whatever the island's companion was, so `Y = -DI DV^-1`. A reciprocal
//! neighbourhood gives a symmetric `Y`, which the factorization's rounding leaves a few ulps
//! off. Each pair within `SYMMETRIC` of each other takes the value between them nearest zero,
//! so such a `Y` takes the modal form. That value adds no coupling either direction lacks. A
//! part that carries one member's voltage to another's node and nothing back, as a pin's input
//! does, leaves one entry 0 and the other small, and their mean coupled the second member back
//! into the first: on a Nano, a 3V3 rail its regulator holds still followed the OLED's rail by
//! 2.5 pV, and its regulator's current by 2.5 pA. A coupling the fit drops is drive, which the
//! step's error reads as any misfit. `Y` is then rounded to `KEPT_BITS` of mantissa, so a neighbourhood that does not
//! change gives the same bits from step to step and the island's fit is reused.
//!
//! The island's error reads the drive at the two accepted points before a step's start. A
//! restart at a chip's or a core's edge holds every state and moves the slopes. An edge that
//! leaves `Y` as it was, as a draw that steps does, jumps the drive by the change of slope, and
//! the drive then goes on along the curve it was on. So a restart refits `Y` on its own solve,
//! and where `Y` held the island's past goes on across the edge, with each earlier
//! slope moved by the jump, and its error keeps its order. An edge that moves `Y`, as a pin that
//! lets go of a line does, sets the drive on a curve the past does not show, so there the island
//! starts again from the new fit, with no past. It starts again too at t = 0, at a source's or a
//! contact's edge, and after a step that converged only as backward Euler. Its stores take a
//! segment's first step on the formula, as every store does, since that step's estimate is the
//! one [`crate::island`] says can fall furthest under the truth. The second step's can too, and
//! it is short: a scheduled edge's segment starts at 1 ns, and every step grows by at most 2.
//!
//! Every refusal of the island's math falls back to the step BDF2 takes today for that step.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

use orbe_model::Time;

use crate::island::dense::Lu;
use crate::island::path::{Column, Path};
use crate::island::{Before, Error, Form, History, Island, Lanes, Point};
use crate::lte::{Ranges, Stores};
use crate::mna::{Layout, Node, Solution, Solver};
use crate::netlist::{Model, Netlist};
use crate::topology::{find, unite};

/// How far apart, over the geometric mean of their rows' diagonal entries, two entries of `Y`
/// across its diagonal may be and still be taken as one. The factorization leaves a reciprocal
/// pair a few ulps apart.
const SYMMETRIC: f64 = 1e-3;

/// The mantissa bits `Y` keeps. Rounding it there moves it by under 3e-8 of itself, which the
/// error estimate reads as drive like any misfit.
const KEPT_BITS: u32 = 24;

/// How far, relative to `Y`'s diagonal, an entry of `Y` may move across an edge for the island's
/// past to go on across it. A refit of a neighbourhood the edge left as it was moves `Y` by under
/// 1e-5, a few of its kept bits, and one whose pin let go of a line or took it moves `Y` by a
/// tenth of its diagonal or more.
const MOVED: f64 = 1e-5;

/// The share of its range a member may leave the line between two rows a step's readers take,
/// [`Rail::inside`]. A BDF2 step held to 1e-7 of a decay's range, `2/9 (lh)^3`, leaves the line
/// between its ends by `(lh)^2 / 8`, about 1e-5 of it, so the readers take the island's step as
/// finely as they took BDF2's. At 1e-4 a capacitor's current, which a fast mode bends more than
/// its voltage, lost 1e-3 of its span in its integral on the DevKitC rail.
const BEND: f64 = 1e-5;

/// The most rows [`Rail::inside`] takes inside one step.
const MOST_ROWS: usize = 256;

/// The landings a fit serves before the next refit. A fit that has drifted from the circuit
/// leaves its misfit in the drive, which the island's error reads, so a stale fit costs steps,
/// never accuracy, while a refit costs `k` substitutions on each landing it runs on.
const REFIT: u32 = 8;

/// The island a run's stores form, or none.
#[derive(Debug, Default)]
pub(crate) struct Rail {
    /// Each member's index in `Stores`, ascending.
    members: Vec<usize>,
    /// Each member's node row, its branch row, and the sign its state reads its node with.
    nodes: Vec<usize>,
    branches: Vec<usize>,
    signs: Vec<f64>,
    /// Whether each store in `Stores` is a member.
    mask: Vec<bool>,
    /// The members' capacitances and the fit and step last taken. A cache: a step from the same
    /// bits of `Y` and `h` gives the same bits fitted afresh.
    island: Option<RefCell<Island>>,
    /// The refit's work space, kept between refits so that one allocates only its `Y`.
    fit: RefCell<Fit>,
}

/// A refit's transposes of `DV` and `-DI`.
#[derive(Debug, Default)]
struct Fit {
    dv_t: Vec<f64>,
    minus_di_t: Vec<f64>,
}

/// The whole solution's response to a unit of each member's companion source on one
/// factorization, [`Rail::responses`], and `DV`, how each member's state answers each.
pub(crate) struct Responses {
    size: usize,
    /// Member `m`'s response at `m * size`.
    dx: Vec<f64>,
    /// Row `j`, column `m`: member `j`'s state in member `m`'s response.
    dv: Vec<f64>,
    states: Lu,
}

impl Responses {
    /// `x += scale * sum_m delta_m dx_m`.
    fn add(&self, delta: &[f64], scale: f64, x: &mut [f64]) {
        for (d, dx) in delta.iter().zip(self.dx.chunks_exact(self.size)) {
            let d = d * scale;
            if d != 0.0 {
                for (x, dx) in x.iter_mut().zip(dx) {
                    *x += d * dx;
                }
            }
        }
    }
}

impl Rail {
    /// The island of `stores`, as the module says.
    pub(crate) fn select(netlist: &Netlist, layout: &Layout, stores: &Stores) -> Rail {
        let index = |node: Node| match node {
            Node::Ground => layout.size(),
            Node::Row(row) => row,
        };
        let mut parent: Vec<usize> = (0..=layout.size()).collect();
        for (_, part) in netlist.parts() {
            if let Model::VoltageSource(source) = &part.model
                && source.series_resistance.is_none()
            {
                let [p, n] = source.pins.map(Node::from);
                unite(&mut parent, index(p), index(n));
            }
        }
        let ground = find(&mut parent, layout.size());
        let mut conducting: Vec<usize> = (0..=layout.size()).collect();
        for (_, part) in netlist.parts() {
            // A capacitor's own path is its hold at t = 0.
            if matches!(part.model, Model::Capacitor(_)) {
                continue;
            }
            let pins = part.model.pins();
            for &(left, right) in part.model.dc_paths() {
                let [left, right] = [pins[left], pins[right]].map(|net| index(Node::from(net)));
                unite(&mut conducting, left, right);
            }
        }
        let grounded = find(&mut conducting, layout.size());
        let mut rail = Rail {
            mask: vec![false; stores.len()],
            ..Rail::default()
        };
        let coils = stores.coil_rows();
        let mut farad = Vec::new();
        for k in 0..stores.len() {
            let Some((node, branch, size, sign)) = stores.grounded_part(k) else {
                continue;
            };
            if find(&mut parent, node) == ground
                || find(&mut conducting, node) != grounded
                || coils.contains(&node)
            {
                continue;
            }
            rail.members.push(k);
            rail.nodes.push(node);
            rail.branches.push(branch);
            rail.signs.push(sign);
            rail.mask[k] = true;
            farad.push(size);
        }
        rail.island = Island::new(farad).map(RefCell::new);
        if rail.island.is_none() {
            rail.mask.fill(false);
        }
        rail
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.island.is_none()
    }

    /// Whether each store in `Stores` steps with the island.
    pub(crate) fn mask(&self) -> &[bool] {
        &self.mask
    }

    fn k(&self) -> usize {
        self.members.len()
    }

    /// The island's states and slopes in `x`.
    fn point(&self, x: &Solution) -> (Lanes, Lanes) {
        let Some(island) = &self.island else {
            return (Lanes::new(), Lanes::new());
        };
        let island = island.borrow();
        let farad = island.farad();
        let state = (self.nodes.iter().zip(&self.signs))
            .map(|(&node, &sign)| sign * x.get(node))
            .collect();
        let slope = (self.branches.iter().zip(farad))
            .map(|(&branch, &c)| x.get(branch) / c)
            .collect();
        (state, slope)
    }

    /// Whether a step from a point with past `past` refits on its landing: without a fit, at a
    /// segment's start on a fit the island steps on, and once the fit has served [`REFIT`]
    /// landings.
    pub(crate) fn due(&self, past: &Past) -> bool {
        let Some(y) = past.y.as_deref() else {
            return self.island.is_some();
        };
        (past.earlier[0].is_none() && symmetric(self.k(), y)) || past.age + 1 >= REFIT
    }

    /// `Y` from the factorization of the last system `solver` solved, as the module says.
    /// `None` without an island, when the memo answered that system, or when `DV` is singular
    /// or a value is not finite.
    pub(crate) fn refit(&self, solver: &mut Solver, size: usize) -> Option<Vec<f64>> {
        self.fit(&self.responses(solver, size)?)
    }

    /// The whole solution's response to a unit of each member's companion source, on the
    /// factorization of the last system `solver` solved: `k` substitutions. `None` without an
    /// island, or when `DV` is singular or a value is not finite.
    pub(crate) fn responses(&self, solver: &mut Solver, size: usize) -> Option<Responses> {
        self.island.as_ref()?;
        let k = self.k();
        let mut b = vec![0.0; size];
        let mut dx = vec![0.0; k * size];
        for (m, out) in dx.chunks_exact_mut(size).enumerate() {
            b[self.branches[m]] = 1.0;
            solver.substitute(&b, out)?;
            b[self.branches[m]] = 0.0;
        }
        let mut dv = vec![0.0; k * k];
        for j in 0..k {
            for m in 0..k {
                dv[j * k + m] = self.signs[j] * dx[m * size + self.nodes[j]];
            }
        }
        let states = Lu::new(k, &dv)?;
        dx.iter().all(|v| v.is_finite()).then_some(Responses {
            size,
            dx,
            dv,
            states,
        })
    }

    /// `Y = -DI DV^-1` from `responses`, as the module says. `None` when `DV` is singular or a
    /// value is not finite.
    pub(crate) fn fit(&self, responses: &Responses) -> Option<Vec<f64>> {
        let k = self.k();
        let size = responses.size;
        let mut fit = self.fit.borrow_mut();
        let Fit {
            dv_t, minus_di_t, ..
        } = &mut *fit;
        dv_t.resize(k * k, 0.0);
        minus_di_t.resize(k * k, 0.0);
        // `Y DV = -DI`, so `DV^T Y^T = -DI^T`, solved column by column of `Y^T`. Response `m`
        // gives column `m` of `DV` and `DI`, so row `m` of their transposes.
        for m in 0..k {
            for j in 0..k {
                dv_t[m * k + j] = responses.dv[j * k + m];
                minus_di_t[m * k + j] = -responses.dx[m * size + self.branches[j]];
            }
        }
        let lu = Lu::new(k, dv_t)?;
        let y_t = lu.solve_matrix(minus_di_t);
        let mut y: Vec<f64> = (0..k * k).map(|idx| y_t[(idx % k) * k + idx / k]).collect();
        for i in 0..k {
            for j in 0..i {
                let (a, b) = (y[i * k + j], y[j * k + i]);
                let scale = (y[i * k + i] * y[j * k + j]).abs().sqrt();
                if (a - b).abs() <= SYMMETRIC * scale {
                    let nearest = match a.signum() == b.signum() {
                        true if a.abs() <= b.abs() => a,
                        true => b,
                        false => 0.0,
                    };
                    y[i * k + j] = nearest;
                    y[j * k + i] = nearest;
                }
            }
        }
        for value in &mut y {
            *value = round(*value);
        }
        y.iter().all(|y| y.is_finite()).then_some(y)
    }

    /// The row a step from `x0` to `x1` reads at `share` of it, where the members stand at
    /// `state`, from `responses` on `x1`'s factorization: the line between the step's ends, moved
    /// along the responses until each member's state is its own. Every other unknown answers
    /// the members' departure from the line as the landing's linearized circuit does, and the
    /// rest of the circuit's drive moves on its line, as the island's step takes it to. `None`
    /// where a value is not finite.
    pub(crate) fn linear_row(
        &self,
        responses: &Responses,
        (x0, x1): (&Solution, &Solution),
        share: f64,
        state: &[f64],
    ) -> Option<Solution> {
        let k = self.k();
        let (x0, x1) = (x0.components(), x1.components());
        let mut x: Vec<f64> = x0
            .iter()
            .zip(x1)
            .map(|(a, b)| a + share * (b - a))
            .collect();
        let mut delta: Lanes = (0..k)
            .map(|j| state[j] - self.signs[j] * x[self.nodes[j]])
            .collect();
        responses.states.solve(&mut delta);
        responses.add(&delta, 1.0, &mut x);
        x.iter().all(|v| v.is_finite()).then(|| Solution::from(x))
    }

    /// `x` moved along `responses` until each member's state has moved by `by` times `scale`.
    pub(crate) fn moved(
        &self,
        responses: &Responses,
        x: &Solution,
        by: &[f64],
        scale: f64,
    ) -> Option<Solution> {
        let mut delta: Lanes = by.iter().copied().collect();
        responses.states.solve(&mut delta);
        let mut x = x.components().to_vec();
        responses.add(&delta, scale, &mut x);
        x.iter().all(|v| v.is_finite()).then(|| Solution::from(x))
    }

    /// The companion of a step of `h_ps` from `at` on `x`. `None` without an island, without a
    /// fit at `at`, or when the island's math refuses the step.
    pub(crate) fn companion<'r>(
        &'r self,
        at: &Past,
        x: &Solution,
        h_ps: u64,
    ) -> Option<Stamped<'r>> {
        let y = at.y.as_deref()?;
        let (state, slope) = self.point(x);
        let mut island = self.island.as_ref()?.borrow_mut();
        let step = island.step(y, h_ps)?;
        let companion = step.companion(Point {
            state: &state,
            slope: &slope,
        })?;
        Some(Stamped {
            rail: self,
            conductance: companion.conductance.to_vec(),
            source: companion.source,
        })
    }

    /// The island's error on a step of `h_ps` from `from` at `at`, with past `past`, to `next`.
    /// `None` without an island or a fit, or when the island's math refuses it.
    pub(crate) fn error(
        &self,
        past: &Past,
        (at, from): (Time, &Solution),
        h_ps: u64,
        next: &Solution,
    ) -> Option<Error> {
        let y = past.y.as_deref()?;
        let (state, slope) = self.point(from);
        let (end_state, end_slope) = self.point(next);
        let mut island = self.island.as_ref()?.borrow_mut();
        let step = island.step(y, h_ps)?;
        fn before(earlier: &Earlier, to: Time) -> Before<'_> {
            Before {
                point: Point {
                    state: &earlier.state,
                    slope: &earlier.slope,
                },
                h_ps: to.as_ps() - earlier.at.as_ps(),
            }
        }
        let history = match &past.earlier {
            [None, _] => History::Start,
            [Some(last), None] => History::One(before(last, at)),
            [Some(last), Some(older)] => History::Two(before(last, at), before(older, last.at)),
        };
        step.error(
            Point {
                state: &state,
                slope: &slope,
            },
            history,
            Point {
                state: &end_state,
                slope: &end_slope,
            },
        )
    }

    /// The past after a step from `(at, from)` landed, with `y` fitted at its landing. `keep`
    /// as [`crate::lte::Past::advance`] takes it. A restart at the landing, `held` after
    /// `landed`, moves each earlier slope by the jump it gave the island.
    pub(crate) fn advance(
        &self,
        past: &Past,
        (at, from): (Time, &Solution),
        keep: bool,
        y: Option<Vec<f64>>,
        restart: Option<(&Solution, &Solution)>,
    ) -> Past {
        if self.island.is_none() {
            return Past::default();
        }
        let mut earlier = past.earlier;
        if keep {
            let (state, slope) = self.point(from);
            earlier = [Some(Earlier { at, state, slope }), earlier[0]];
        }
        if let Some((landed, held)) = restart {
            let (_, before) = self.point(landed);
            let (_, after) = self.point(held);
            for earlier in earlier.iter_mut().flatten() {
                for ((slope, a), b) in earlier.slope.iter_mut().zip(&after).zip(&before) {
                    *slope += a - b;
                }
            }
        }
        Past::after(past, y, earlier)
    }

    /// What a chip's or a core's edge did to the island: `Y` refitted on the factorization of
    /// the last system `solver` solved, the restart's, against the fit at the landing, `y` or
    /// else the one `past` holds, each entry within [`MOVED`] of the diagonal. A fit the island
    /// takes no step on is not refitted, and its stores restart as every other store does.
    pub(crate) fn edge(
        &self,
        past: &Past,
        y: Option<&[f64]>,
        solver: &mut Solver,
        size: usize,
    ) -> Edge {
        let k = self.k();
        if y.or(past.y.as_deref())
            .is_some_and(|fit| !symmetric(k, fit))
        {
            return Edge::Network(None);
        }
        let after = self.refit(solver, size);
        let held = |fit: &[f64], after: &[f64]| {
            (0..k * k).all(|idx| {
                let (i, j) = (idx / k, idx % k);
                let scale = (after[i * k + i] * after[j * k + j]).abs().sqrt();
                (fit[idx] - after[idx]).abs() <= MOVED * scale
            })
        };
        match (y.or(past.y.as_deref()), &after) {
            (Some(fit), Some(after)) if held(fit, after) => Edge::Drive,
            _ => Edge::Network(after),
        }
    }

    /// A past with no earlier point, keeping the fit at `y`, or the one `past` holds.
    pub(crate) fn start(&self, past: &Past, y: Option<Vec<f64>>) -> Past {
        Past::after(past, y, [None, None])
    }

    /// Whether the island can take a step of `h_ps` from a point with past `past`: it has a fit
    /// there, an accepted point before it in its segment, and its math takes the step in the
    /// modal form. The block form's error takes the largest of its fits on each store, and where
    /// a fast mode and a slow one cancel on a store that falls far under the truth.
    pub(crate) fn ready(&self, past: &Past, h_ps: u64) -> bool {
        let (Some(island), Some(y), Some(_)) = (&self.island, past.y.as_deref(), &past.earlier[0])
        else {
            return false;
        };
        island
            .borrow_mut()
            .step(y, h_ps)
            .is_some_and(|step| step.form() == Form::Modes)
    }

    /// The times strictly inside the island's step of `h_ps` from `from` at `at` to `next` where
    /// the step's readers, the ratings, the envelope and the integrals, take a row as they take
    /// a landing, earliest first, each member's state there, whether the step bent, and how far
    /// the members' closed form integrates past the trapezoid through those rows. Every reader
    /// takes the rows as if the circuit moved straight between them, as it does over a short
    /// step.
    ///
    /// The island's step can be thousands of times longer than BDF2's, and its closed form can
    /// swing a member far from the line between its ends. Every other reading of the circuit
    /// moves with the members' states, so a step where some member leaves that line by more than
    /// [`BEND`] of its range is bent. Its rows split it at the time the member leaves its line
    /// most, and again in each piece, until no member leaves the line of a piece by more than
    /// that, or [`MOST_ROWS`] are taken. A step that does not bend takes a row where a member's
    /// voltage turns past both its ends by more than its tolerance, which the ends would miss.
    /// Each member's range from [`crate::island::Step::reach`] rules most such turns out without
    /// the closed form. Empty without a fit, or where the island's math refuses the step.
    pub(crate) fn inside(
        &self,
        past: &Past,
        (at, from): (Time, &Solution),
        h_ps: u64,
        (next, moved): (&Solution, &[f64]),
        (stores, ranges): (&Stores, &Ranges),
    ) -> Inside {
        let (Some(island), Some(y)) = (&self.island, past.y.as_deref()) else {
            return Inside::default();
        };
        let (state, slope) = self.point(from);
        let (end_state, end_slope) = self.point(next);
        let mut island = island.borrow_mut();
        let k = self.k();
        let Some(step) = island.step(y, h_ps) else {
            return Inside::default();
        };
        let start = Point {
            state: &state,
            slope: &slope,
        };
        let end = Point {
            state: &end_state,
            slope: &end_slope,
        };
        let to = Time::from_ps(at.as_ps() + h_ps);
        let Some(path) = step.path(start, end) else {
            return Inside::default();
        };
        let limit: Lanes = (self.members.iter())
            .map(|&member| {
                let (range, tolerance) = stores.range(member, to, next, ranges);
                BEND * range + tolerance
            })
            .collect();
        let pieces = split(&path, h_ps, &limit);
        let (rows, bent) = match pieces.is_empty() {
            false => (pieces, true),
            true => {
                let beyond = |m: usize, (lo, hi): (f64, f64)| {
                    let (a, b) = (state[m].min(end_state[m]), state[m].max(end_state[m]));
                    let past = (a - lo).max(hi - b).max(0.0);
                    stores.over(self.members[m], past, to, (next, moved), ranges) > 1.0
                };
                let reach = step.reach(start, end);
                let wide: Vec<usize> = (0..k)
                    .filter(|&m| reach.as_ref().is_none_or(|reach| beyond(m, reach[m])))
                    .collect();
                let mut turns: Vec<u64> = wide
                    .into_iter()
                    .filter_map(|m| Some((m, path.extremes(&Column::state(k, m)?)?)))
                    .flat_map(|(m, extremes)| {
                        extremes
                            .into_iter()
                            .filter(move |turn| beyond(m, (turn.value, turn.value)))
                    })
                    .map(|turn| turn.at_ps)
                    .collect();
                turns.sort_unstable();
                turns.dedup();
                (turns, false)
            }
        };
        let states: Vec<Lanes> = (rows.iter())
            .map_while(|&ps| {
                path.at(ps)
                    .map(|(state, _)| state.iter().copied().collect())
            })
            .collect();
        if states.len() < rows.len() {
            return Inside::default();
        }
        let departures =
            self.departures_on(&path, &rows, h_ps, (stores, ranges), to, (next, moved));
        Inside {
            at: (rows.into_iter())
                .map(|ps| Time::from_ps(at.as_ps() + ps))
                .collect(),
            states,
            bent,
            departures,
        }
    }

    /// How far the members' closed form on `path` integrates past the trapezoid through rows at
    /// `rows` picoseconds into its step of `h_ps`, and whether any member's exceeds its
    /// tolerance times the step, as [`Departures`] says.
    fn departures_on(
        &self,
        path: &Path<'_>,
        rows: &[u64],
        h_ps: u64,
        (stores, ranges): (&Stores, &Ranges),
        to: Time,
        next: (&Solution, &[f64]),
    ) -> Option<Departures> {
        let times: Vec<u64> = (std::iter::once(0).chain(rows.iter().copied()))
            .chain([h_ps])
            .collect();
        let by_member = path.departures(&times)?;
        let h = h_ps as f64 / 1e12;
        let over = (self.members.iter().zip(by_member.iter()))
            .any(|(&member, &e)| stores.over(member, e / h, to, next, ranges) > 1.0);
        Some(Departures { by_member, over })
    }

    /// [`Inside::departures`] again, for rows at `rows`, ascending and strictly inside the step,
    /// where the readers took other rows than [`Self::inside`] gave.
    pub(crate) fn departures(
        &self,
        past: &Past,
        (at, from): (Time, &Solution),
        h_ps: u64,
        (next, moved): (&Solution, &[f64]),
        (stores, ranges): (&Stores, &Ranges),
        rows: &[Time],
    ) -> Option<Departures> {
        let (island, y) = (self.island.as_ref()?, past.y.as_deref()?);
        let (state, slope) = self.point(from);
        let (end_state, end_slope) = self.point(next);
        let mut island = island.borrow_mut();
        let step = island.step(y, h_ps)?;
        let path = step.path(
            Point {
                state: &state,
                slope: &slope,
            },
            Point {
                state: &end_state,
                slope: &end_slope,
            },
        )?;
        let rows: Vec<u64> = rows.iter().map(|t| t.as_ps() - at.as_ps()).collect();
        let to = Time::from_ps(at.as_ps() + h_ps);
        self.departures_on(&path, &rows, h_ps, (stores, ranges), to, (next, moved))
    }

    /// The rows that halve each piece rows at `rows` split the island's step of `h_ps` from
    /// `from` at `at` to `next` into, as [`Self::inside`] gives rows, with the members' states
    /// there, and the departures through `rows` and them together. Where the members' closed
    /// form integrates past the trapezoid through `rows` by more than its tolerance, and the
    /// landing's linearized circuit cannot carry that to each column, these rows bring the
    /// trapezoid to it: halving each piece takes its miss to a quarter. `None` where the halves
    /// would pass [`MOST_ROWS`], where a piece is a picosecond, or where the island's math
    /// refuses the step.
    pub(crate) fn finer(
        &self,
        past: &Past,
        (at, from): (Time, &Solution),
        h_ps: u64,
        (next, moved): (&Solution, &[f64]),
        (stores, ranges): (&Stores, &Ranges),
        rows: &[Time],
    ) -> Option<Inside> {
        if 2 * rows.len() + 1 > MOST_ROWS {
            return None;
        }
        let (island, y) = (self.island.as_ref()?, past.y.as_deref()?);
        let (state, slope) = self.point(from);
        let (end_state, end_slope) = self.point(next);
        let mut island = island.borrow_mut();
        let step = island.step(y, h_ps)?;
        let path = step.path(
            Point {
                state: &state,
                slope: &slope,
            },
            Point {
                state: &end_state,
                slope: &end_slope,
            },
        )?;
        let old: Vec<u64> = rows.iter().map(|t| t.as_ps() - at.as_ps()).collect();
        let ends: Vec<u64> = (std::iter::once(0).chain(old.iter().copied()))
            .chain([h_ps])
            .collect();
        let halves: Vec<u64> = (ends.windows(2))
            .map(|piece| piece[0] + (piece[1] - piece[0]) / 2)
            .collect();
        if ends.windows(2).any(|piece| piece[1] - piece[0] < 2) {
            return None;
        }
        let states = (halves.iter())
            .map(|&ps| Some(path.at(ps)?.0.iter().copied().collect()))
            .collect::<Option<Vec<Lanes>>>()?;
        let mut all: Vec<u64> = old.into_iter().chain(halves.iter().copied()).collect();
        all.sort_unstable();
        let to = Time::from_ps(at.as_ps() + h_ps);
        let departures = self.departures_on(&path, &all, h_ps, (stores, ranges), to, (next, moved));
        Some(Inside {
            at: (halves.into_iter())
                .map(|ps| Time::from_ps(at.as_ps() + ps))
                .collect(),
            states,
            bent: false,
            departures,
        })
    }

    /// The worst member's error over its tolerance, as [`crate::lte::error`] reads a store's,
    /// and that member's index in `Stores`, the first of any tie, `None` when every error is 0.
    pub(crate) fn ratio(
        &self,
        stores: &Stores,
        by_store: &[f64],
        at: Time,
        next: (&Solution, &[f64]),
        ranges: &Ranges,
    ) -> (f64, Option<usize>) {
        let mut ratio = 0.0f64;
        let mut worst = None;
        for (&k, &error) in self.members.iter().zip(by_store) {
            let over = stores.over(k, error, at, next, ranges);
            if over > ratio {
                worst = Some(k);
            }
            ratio = ratio.max(over);
        }
        (ratio, worst)
    }
}

#[cfg(feature = "island-check")]
impl Rail {
    /// How far `plain` lands from `island` on the worst member, over its tolerance at `next`,
    /// and that member's index in `Stores`.
    pub(crate) fn apart(
        &self,
        stores: &Stores,
        (island, plain): (&Solution, &Solution),
        at: Time,
        next: (&Solution, &[f64]),
        ranges: &Ranges,
    ) -> (f64, Option<usize>) {
        let (island, _) = self.point(island);
        let (plain, _) = self.point(plain);
        let apart: Lanes = island.iter().zip(&plain).map(|(a, b)| a - b).collect();
        self.ratio(stores, &apart, at, next, ranges)
    }
}

/// Where a step's readers take rows inside it, each member's state there, whether it bent, and
/// how far the members' closed form leaves the trapezoid through those rows, [`Rail::inside`].
#[derive(Debug, Default)]
pub(crate) struct Inside {
    /// Ascending, strictly inside the step.
    pub(crate) at: Vec<Time>,
    /// Each member's state at each of `at`.
    pub(crate) states: Vec<Lanes>,
    pub(crate) bent: bool,
    /// `None` where the island's math refuses it.
    pub(crate) departures: Option<Departures>,
}

/// How far each member's closed form over a step integrates past the trapezoid through the rows
/// its readers take, in volt seconds, and whether one is over its tolerance times the step.
/// Every reader integrates a column on that trapezoid, and every column moves with the members
/// through the circuit, so a column's integral misses by its response to the members' moving
/// by these. Under a member's tolerance per second of the step, the miss is under what BDF2's
/// own error leaves in it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Departures {
    pub(crate) by_member: Lanes,
    pub(crate) over: bool,
}

/// The picoseconds into a step of `h_ps` on `path` that split it into pieces on which no member
/// leaves its line by more than its `limit`, ascending, at most [`MOST_ROWS`]. The piece
/// furthest over splits first, so a step that needs more rows than that keeps them where its
/// members bend most.
fn split(path: &Path<'_>, h_ps: u64, limit: &[f64]) -> Vec<u64> {
    let mut out = Vec::new();
    let mut open: Vec<(f64, u64, u64, u64)> = Vec::new();
    let try_piece = |open: &mut Vec<(f64, u64, u64, u64)>, from: u64, to: u64| {
        if let Some((ratio, at)) = path.bend((from, to), limit)
            && ratio > 1.0
        {
            open.push((ratio, from, to, at));
        }
    };
    try_piece(&mut open, 0, h_ps);
    while out.len() < MOST_ROWS {
        let worst = (0..open.len())
            .max_by(|&i, &j| (open[i].0.total_cmp(&open[j].0)).then(open[j].1.cmp(&open[i].1)));
        let Some(worst) = worst else {
            break;
        };
        let (_, from, to, at) = open.swap_remove(worst);
        out.push(at);
        try_piece(&mut open, from, at);
        try_piece(&mut open, at, to);
    }
    out.sort_unstable();
    out
}

/// Whether `y` is symmetric bit for bit, the only `Y` the island steps on.
fn symmetric(k: usize, y: &[f64]) -> bool {
    (0..k).all(|i| (0..i).all(|j| y[i * k + j].to_bits() == y[j * k + i].to_bits()))
}

/// Each store's skip: a member of the island, as `mask` marks it, or one `also` marks.
pub(crate) fn skip<'m>(mask: &'m [bool], also: &[bool]) -> Cow<'m, [bool]> {
    match also.is_empty() {
        true => Cow::Borrowed(mask),
        false => Cow::Owned(mask.iter().zip(also).map(|(a, b)| *a || *b).collect()),
    }
}

/// `value` rounded to [`KEPT_BITS`] of mantissa, half away from zero.
fn round(value: f64) -> f64 {
    let drop = 52 - KEPT_BITS;
    let bits = value.to_bits();
    let half = 1u64 << (drop - 1);
    let rounded = (bits + half) & !((1u64 << drop) - 1);
    let out = f64::from_bits(rounded);
    if out.is_finite() { out } else { value }
}

/// What an accepted point keeps for the island's next step: the admittance fitted at it, and the
/// accepted points before it in the island's segment, the newer first, at most two.
#[derive(Clone, Debug, Default)]
pub(crate) struct Past {
    y: Option<Arc<[f64]>>,
    /// The landings since `y` was fitted.
    age: u32,
    earlier: [Option<Earlier>; 2],
}

impl Past {
    fn after(past: &Past, y: Option<Vec<f64>>, earlier: [Option<Earlier>; 2]) -> Past {
        match y {
            Some(y) => Past {
                y: Some(y.into()),
                age: 0,
                earlier,
            },
            None => Past {
                y: past.y.clone(),
                age: past.age.saturating_add(1),
                earlier,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Earlier {
    at: Time,
    state: Lanes,
    slope: Lanes,
}

/// What a chip's or a core's edge did to the island.
pub(crate) enum Edge {
    /// It left `Y` as it was and moved only the drive.
    Drive,
    /// It moved `Y`, to the fit here, `None` when the refit was refused or the island takes no
    /// step on its fit.
    Network(Option<Vec<f64>>),
}

/// A step's companion on the island's branch rows, ready to stamp.
#[derive(Debug, PartialEq)]
pub(crate) struct Stamped<'r> {
    rail: &'r Rail,
    conductance: Vec<f64>,
    source: Lanes,
}

impl PartialEq for Rail {
    fn eq(&self, other: &Rail) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Stamped<'_> {
    /// The member whose branch row is `branch`, with its row of the companion: each member's
    /// node and the conductance on it, and the source.
    #[inline]
    pub(crate) fn row(&self, branch: usize) -> Option<Row<'_>> {
        let m = self.rail.branches.iter().position(|&b| b == branch)?;
        let k = self.rail.k();
        Some(Row {
            nodes: &self.rail.nodes,
            signs: &self.rail.signs,
            conductance: &self.conductance[m * k..(m + 1) * k],
            source: self.source[m],
        })
    }
}

/// One member's companion row: its current is `sum conductance_j state_j + source`.
pub(crate) struct Row<'s> {
    pub(crate) nodes: &'s [usize],
    pub(crate) signs: &'s [f64],
    pub(crate) conductance: &'s [f64],
    pub(crate) source: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_keeps_the_kept_bits_and_repeats() {
        let a = 1.234_567_890_123_456;
        let b = a * (1.0 + 1e-15);
        assert_eq!(round(a).to_bits(), round(b).to_bits());
        assert!((round(a) - a).abs() <= 3e-8 * a);
        assert_eq!(round(0.0), 0.0);
        assert_eq!(round(-a), -round(a));
    }
}
