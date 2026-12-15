use super::block::{DEGREE, Ladder, THETA};
use super::dense::{self, Lu};
use super::modes::{bends, phis, trapezoid_misses};
use super::path::Column;
use super::*;

/// A linear circuit around an island: `C x' = J(t) - Y x`, with the injection `J` moving on a
/// line, `j0 + j1 t`.
struct Circuit {
    farad: Vec<f64>,
    y: Vec<f64>,
    j0: Vec<f64>,
    j1: Vec<f64>,
}

impl Circuit {
    fn k(&self) -> usize {
        self.farad.len()
    }

    fn injection(&self, t: f64) -> Vec<f64> {
        self.j0
            .iter()
            .zip(&self.j1)
            .map(|(j0, j1)| j0 + j1 * t)
            .collect()
    }

    /// The slopes the circuit gives the states `x` at `t`, as a restart solve reads them.
    fn slope(&self, x: &[f64], t: f64) -> Vec<f64> {
        let k = self.k();
        let mut yx = vec![0.0; k];
        dense::apply(k, &self.y, x, &mut yx);
        let j = self.injection(t);
        (0..k).map(|i| (j[i] - yx[i]) / self.farad[i]).collect()
    }

    fn island(&self, block_only: bool) -> Island {
        let mut island = Island::new(self.farad.clone()).unwrap();
        island.block_only = block_only;
        island
    }

    /// The landing of `step` from `start` at `t1`: the circuit solved with the island's
    /// companion, as the step loop's Newton solve does, `(G + Y) x1 = J(t1) - s`.
    fn land(&self, step: &Step<'_>, start: Point<'_>, t1: f64) -> (Vec<f64>, Vec<f64>) {
        let k = self.k();
        let companion = step.companion(start).unwrap();
        let matrix: Vec<f64> = (0..k * k)
            .map(|idx| companion.conductance[idx] + self.y[idx])
            .collect();
        let j = self.injection(t1);
        let mut x: Vec<f64> = (0..k).map(|i| j[i] - companion.source[i]).collect();
        Lu::new(k, &matrix).unwrap().solve(&mut x);
        let mut gx = vec![0.0; k];
        dense::apply(k, companion.conductance, &x, &mut gx);
        let slope = (0..k)
            .map(|i| (gx[i] + companion.source[i]) / self.farad[i])
            .collect();
        (x, slope)
    }
}

/// The exact solution of a circuit of one or two stores, from `x0` at 0, at `t`: the states and
/// slopes, from the eigenvalues of `A` in closed form.
fn exact(circuit: &Circuit, x0: &[f64], t: f64) -> (Vec<f64>, Vec<f64>) {
    let c = &circuit.farad;
    let y = &circuit.y;
    if circuit.k() == 1 {
        let lambda = y[0] / c[0];
        let (g0, g1) = (circuit.j0[0] / c[0], circuit.j1[0] / c[0]);
        // x' = -l x + g0 + g1 t has the particular solution p0 + p1 t.
        let p1 = g1 / lambda;
        let p0 = (g0 - p1) / lambda;
        let e = libm::exp(-lambda * t);
        let x = p0 + p1 * t + (x0[0] - p0) * e;
        let slope = p1 - lambda * (x0[0] - p0) * e;
        return (vec![x], vec![slope]);
    }
    let a = [-y[0] / c[0], -y[1] / c[0], -y[2] / c[1], -y[3] / c[1]];
    let g0 = [circuit.j0[0] / c[0], circuit.j0[1] / c[1]];
    let g1 = [circuit.j1[0] / c[0], circuit.j1[1] / c[1]];
    let det = a[0] * a[3] - a[1] * a[2];
    let inverse = |v: [f64; 2]| {
        [
            (a[3] * v[0] - a[1] * v[1]) / det,
            (a[0] * v[1] - a[2] * v[0]) / det,
        ]
    };
    let p1 = inverse(g1).map(|v| -v);
    let p0 = inverse([p1[0] - g0[0], p1[1] - g0[1]]);
    let trace = a[0] + a[3];
    let fast = 0.5 * (trace - (trace * trace - 4.0 * det).sqrt());
    let slow = det / fast;
    // Of the two forms of each eigenvector, the one that does not cancel.
    let vector = |mu: f64| {
        let (one, other) = ([a[1], mu - a[0]], [mu - a[3], a[2]]);
        match one[0].abs() + one[1].abs() >= other[0].abs() + other[1].abs() {
            true => one,
            false => other,
        }
    };
    let (v1, v2) = (vector(fast), vector(slow));
    let e0 = [x0[0] - p0[0], x0[1] - p0[1]];
    let span = v1[0] * v2[1] - v1[1] * v2[0];
    let alpha1 = (e0[0] * v2[1] - e0[1] * v2[0]) / span;
    let alpha2 = (v1[0] * e0[1] - v1[1] * e0[0]) / span;
    let (e1, e2) = (libm::exp(fast * t), libm::exp(slow * t));
    let x = (0..2)
        .map(|i| p0[i] + p1[i] * t + alpha1 * v1[i] * e1 + alpha2 * v2[i] * e2)
        .collect();
    let slope = (0..2)
        .map(|i| p1[i] + alpha1 * fast * v1[i] * e1 + alpha2 * slow * v2[i] * e2)
        .collect();
    (x, slope)
}

fn seconds(ps: u64) -> f64 {
    ps as f64 / 1e12
}

fn max_gap(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f64::max)
}

/// A 10 uF store held at `target` volts through 0.1 ohm, the target moving `droop` volts a
/// second.
fn single(target: f64, droop: f64) -> Circuit {
    let g = 1.0 / 0.1;
    Circuit {
        farad: vec![10e-6],
        y: vec![g],
        j0: vec![g * target],
        j1: vec![g * droop],
    }
}

/// A 10 uF rail held by a regulator's 0.1 ohm, and a reset RC of 1 uF behind 4.7 kohm from the
/// rail, so 4.7 ms. The rail's load draws `load` amperes and ramps by `ramp` amperes a second.
fn rail_and_reset(load: f64, ramp: f64) -> Circuit {
    let (g_out, g_res) = (1.0 / 0.1, 1.0 / 4_700.0);
    Circuit {
        farad: vec![10e-6, 1e-6],
        y: vec![g_out + g_res, -g_res, -g_res, g_res],
        j0: vec![3.3 * g_out - load, 0.0],
        j1: vec![-ramp, 0.0],
    }
}

/// Runs `circuit` from `x0` over steps of `steps` ps, checking each landing and the path inside
/// each step against the closed form. Returns the largest gap in volts, and in amperes over the
/// larger of the largest current and the largest term the companion sums, `G x1` or `s`, whose
/// rounding a landing's current carries as BDF2's companion does.
fn run_against_exact(circuit: &Circuit, block_only: bool, x0: &[f64], steps: &[u64]) -> (f64, f64) {
    let k = circuit.k();
    let largest = circuit
        .slope(x0, 0.0)
        .iter()
        .zip(&circuit.farad)
        .fold(0.0f64, |m, (s, c)| m.max((s * c).abs()));
    let mut island = circuit.island(block_only);
    let mut x = x0.to_vec();
    let mut slope = circuit.slope(x0, 0.0);
    let mut now = 0u64;
    let (mut volts, mut amps) = (0.0f64, 0.0f64);
    let current =
        |slope: &[f64]| -> Vec<f64> { (0..k).map(|i| slope[i] * circuit.farad[i]).collect() };
    for &h in steps {
        let step = island.step(&circuit.y, h).unwrap();
        assert_eq!(
            step.form(),
            if block_only { Form::Block } else { Form::Modes }
        );
        let start = Point {
            state: &x,
            slope: &slope,
        };
        let (x1, slope1) = circuit.land(&step, start, seconds(now + h));
        let terms = {
            let companion = step.companion(start).unwrap();
            let mut gx = vec![0.0; k];
            dense::apply(k, companion.conductance, &x1, &mut gx);
            gx.iter()
                .chain(&companion.source)
                .fold(largest, |m, v| m.max(v.abs()))
        };
        let end = Point {
            state: &x1,
            slope: &slope1,
        };
        let path = step.path(start, end).unwrap();
        for inside in [0, h / 7, h / 3, h / 2, h - 1, h] {
            let (want_x, want_slope) = exact(circuit, x0, seconds(now + inside));
            let (got_x, got_slope) = path.at(inside).unwrap();
            volts = volts.max(max_gap(&got_x, &want_x));
            amps = amps.max(max_gap(&current(&got_slope), &current(&want_slope)) / terms);
        }
        let (want_x, want_slope) = exact(circuit, x0, seconds(now + h));
        volts = volts.max(max_gap(&x1, &want_x));
        amps = amps.max(max_gap(&current(&slope1), &current(&want_slope)) / terms);
        now += h;
        x = x1;
        slope = slope1;
    }
    (volts, amps)
}

/// Steps from 1 ns to 10 ms, 10,000 times the rail's 1 us time constant, none repeated.
const LONG_STEPS: [u64; 9] = [
    1_000,
    7_000,
    25_000,
    1_000_000,
    3_300_000,
    100_000_000,
    1_000_000_000,
    20_000_000,
    10_000_000_000,
];

#[test]
fn a_single_pole_with_a_ramped_target_lands_on_its_closed_form_at_rounding() {
    // Held at 3.3 V and drooping 50 V/s, from 3 V.
    let circuit = single(3.3, -50.0);
    for block_only in [false, true] {
        let (volts, amps) = run_against_exact(&circuit, block_only, &[3.0], &LONG_STEPS);
        // A few ulps of 3.3 V, and of the currents.
        assert!(volts < 8e-15, "block {block_only}: {volts:e} V");
        assert!(amps < 4e-14, "block {block_only}: {amps:e} of the currents");
    }
}

#[test]
fn a_ramped_target_leaves_the_trapezoid_s_error_at_rounding() {
    let circuit = single(3.3, -50.0);
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let x0 = vec![3.0];
        let s0 = circuit.slope(&x0, 0.0);
        let mut points = vec![(x0, s0)];
        let mut now = 0;
        // Growing as a step that keeps its error grows, at most twice a step.
        let steps = [400_000_000u64, 600_000_000, 900_000_000];
        for (n, &h) in steps.iter().enumerate() {
            let step = island.step(&circuit.y, h).unwrap();
            let point = |n: usize| Point {
                state: &points[n].0,
                slope: &points[n].1,
            };
            let start = point(n);
            let (x1, s1) = circuit.land(&step, start, seconds(now + h));
            let end = Point {
                state: &x1,
                slope: &s1,
            };
            let history = match n {
                0 => History::Start,
                1 => History::One(Before {
                    point: point(0),
                    h_ps: steps[0],
                }),
                _ => History::Two(
                    Before {
                        point: point(n - 1),
                        h_ps: steps[n - 1],
                    },
                    Before {
                        point: point(n - 2),
                        h_ps: steps[n - 2],
                    },
                ),
            };
            let error = step.error(start, history, end).unwrap();
            if n < 2 {
                // A segment's first two steps read the drive's ramp as error.
                assert_eq!(error.order, 1);
                assert!(error.by_store[0].abs() > 1e-9, "{error:?}");
            } else {
                assert_eq!(error.order, 2);
                // Rounding on the drive, 3.3 V times 10^5 a second, over the 1 us time constant.
                assert!(error.by_store[0].abs() < 1e-15, "{error:?}");
            }
            now += h;
            points.push((x1, s1));
        }
    }
}

#[test]
fn a_rail_pole_coupled_to_a_4_7_ms_rc_matches_its_closed_form() {
    // 20 mA drawn, ramping by 40 mA a millisecond, with the reset capacitor empty.
    let circuit = rail_and_reset(0.02, 40.0);
    for block_only in [false, true] {
        let (volts, amps) = run_against_exact(&circuit, block_only, &[3.3, 0.0], &LONG_STEPS);
        // The modal form keeps rounding. The block form solves with `h phi2`, whose eigenvalues
        // here span 2,700 to 1 at the 10 ms step, so it keeps about that many ulps.
        let (most_volts, most_amps) = if block_only {
            (1e-11, 1e-12)
        } else {
            (2e-14, 4e-14)
        };
        assert!(volts < most_volts, "block {block_only}: {volts:e} V");
        assert!(
            amps < most_amps,
            "block {block_only}: {amps:e} of the currents"
        );
    }
}

#[test]
fn a_step_input_lands_in_one_step_and_its_first_error_is_at_rounding() {
    // The rail settled at 10 mA, and a chip's edge raises the load to 60 mA at 0, so the drive
    // jumps there and holds.
    let settled = rail_and_reset(0.01, 0.0);
    let x0 = {
        let mut x = settled.j0.clone();
        Lu::new(2, &settled.y).unwrap().solve(&mut x);
        x
    };
    let circuit = rail_and_reset(0.06, 0.0);
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let s0 = circuit.slope(&x0, 0.0);
        let start = Point {
            state: &x0,
            slope: &s0,
        };
        // The whole 20 ms to the next edge, 4 of the reset RC's time constants.
        let h = 20_000_000_000;
        let step = island.step(&circuit.y, h).unwrap();
        let (x1, slope1) = circuit.land(&step, start, seconds(h));
        let end = Point {
            state: &x1,
            slope: &slope1,
        };
        let (want, want_slope) = exact(&circuit, &x0, seconds(h));
        assert!(max_gap(&x1, &want) < 1e-14, "{x1:?} {want:?}");
        assert!(
            max_gap(&slope1, &want_slope) < 1e-9,
            "{slope1:?} {want_slope:?}"
        );
        let error = step.error(start, History::Start, end).unwrap();
        assert_eq!(error.order, 1);
        // Today's tolerance on a store that has moved 0.5 V is 1e-7 of it, 50 nV.
        assert!(error.by_store.iter().all(|e| e.abs() < 1e-15), "{error:?}");
        let path = step.path(start, end).unwrap();
        // The rail dips by 5 mV within microseconds and the reset node follows it.
        let dip = path.at(5_000_000).unwrap().0;
        let (want_dip, _) = exact(&circuit, &x0, 5e-6);
        assert!(max_gap(&dip, &want_dip) < 1e-14, "{dip:?} {want_dip:?}");
    }
}

/// 5 V switched onto a 10 uF capacitor through 0.2 ohm, which feeds 100 uF through 1 ohm.
fn inrush() -> Circuit {
    let (g1, g2) = (1.0 / 0.2, 1.0);
    Circuit {
        farad: vec![10e-6, 100e-6],
        y: vec![g1 + g2, -g2, -g2, g2],
        j0: vec![5.0 * g1, 0.0],
        j1: vec![0.0, 0.0],
    }
}

/// The first `t` at which the closed form's `f` turns to `want`, by bisection in seconds.
fn exact_turn(lo: f64, hi: f64, f: impl Fn(f64) -> bool) -> f64 {
    let (mut lo, mut hi) = (lo, hi);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if f(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

#[test]
fn an_inrush_s_25_a_peak_and_its_crossing_are_located_to_the_picosecond() {
    let circuit = inrush();
    let x0 = [0.0, 0.0];
    let current = |i: usize, t: f64| exact(&circuit, &x0, t).1[i] * circuit.farad[i];
    // The 100 uF current's rate is C x2'' = C (a21 x1' + a22 x2'), as the drive holds still.
    let rate = |t: f64| {
        let slope = exact(&circuit, &x0, t).1;
        -circuit.y[2] / circuit.farad[1] * slope[0] - circuit.y[3] / circuit.farad[1] * slope[1]
    };
    // The 10 uF current falls through 1 A, and the 100 uF one peaks where its rate turns.
    let falls = exact_turn(0.0, 1e-4, |t| current(0, t) <= 1.0);
    let peaks = exact_turn(0.0, 1e-4, |t| rate(t) <= 0.0);
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let s0 = circuit.slope(&x0, 0.0);
        let start = Point {
            state: &x0,
            slope: &s0,
        };
        // One step of 1 ms from the switch, 500 times the 2 us inrush.
        let h = 1_000_000_000;
        let step = island.step(&circuit.y, h).unwrap();
        let (x1, slope1) = circuit.land(&step, start, seconds(h));
        let path = step
            .path(
                start,
                Point {
                    state: &x1,
                    slope: &slope1,
                },
            )
            .unwrap();
        let farad = &circuit.farad;
        let input = Column::flow(farad, 0).unwrap();
        let peak = path.peak(&input, true).unwrap();
        assert_eq!(peak.at_ps, 0, "{peak:?}");
        assert!((peak.value - 25.0).abs() < 1e-13, "{peak:?}");
        assert!(
            path.extremes(&input).unwrap().is_empty(),
            "the 10 uF current only falls"
        );
        let crossing = path.crossing(&input, 1.0, false).unwrap().unwrap();
        let want = falls * 1e12;
        assert!(
            (crossing as f64 - want).abs() <= 1.0,
            "block {block_only}: crossed at {crossing} ps, closed form {want} ps"
        );
        assert_eq!(path.crossing(&input, 1.0, true), Some(None));
        let output = Column::flow(farad, 1).unwrap();
        let turns = path.extremes(&output).unwrap();
        assert_eq!(turns.len(), 1, "{turns:?}");
        let turn = turns[0];
        assert!(turn.high);
        let want = peaks * 1e12;
        assert!(
            (turn.at_ps as f64 - want).abs() <= 1.0,
            "block {block_only}: peaked at {} ps, closed form {want} ps",
            turn.at_ps
        );
        let want_value = current(1, seconds(turn.at_ps));
        assert!(
            (turn.value - want_value).abs() < 1e-12,
            "{turn:?} {want_value}"
        );
        assert_eq!(path.peak(&output, true), Some(turn));
    }
}

/// An island of `k` stores: a 10 uF rail held through 0.1 ohm, and `k - 1` capacitors hung from
/// it through resistors of time constants from 1 us to 10 ms.
fn rail(k: usize) -> Circuit {
    let g_out = 1.0 / 0.1;
    let branches = [
        (1e-6, 4_700.0),
        (100e-9, 10.0),
        (22e-6, 47.0),
        (1e-6, 10_000.0),
        (4.7e-6, 1_000.0),
    ];
    let mut farad = vec![10e-6];
    let mut y = vec![0.0; k * k];
    y[0] = g_out;
    for (b, &(c, r)) in branches.iter().take(k - 1).enumerate() {
        let i = b + 1;
        farad.push(c);
        let g = 1.0 / r;
        y[0] += g;
        y[i * k + i] = g;
        y[i * k] = -g;
        y[i] = -g;
    }
    let mut j0 = vec![0.0; k];
    j0[0] = 3.3 * g_out - 0.02;
    Circuit {
        farad,
        y,
        j0,
        j1: vec![0.0; k],
    }
}

#[test]
fn every_turn_found_is_a_turn_on_the_picoseconds_and_none_is_missed() {
    let k = 6;
    let circuit = rail(k);
    // Each branch charged to its own level, so the currents swap direction inside the step.
    let x0 = [3.0, 0.5, 4.0, 1.0, 2.5, 0.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    let h = 50_000_000_000;
    let mut island = circuit.island(false);
    let step = island.step(&circuit.y, h).unwrap();
    let (x1, slope1) = circuit.land(&step, start, seconds(h));
    let path = step
        .path(
            start,
            Point {
                state: &x1,
                slope: &slope1,
            },
        )
        .unwrap();
    let mut found = 0;
    for i in 0..k {
        for column in [Column::state(k, i), Column::flow(&circuit.farad, i)].map(Option::unwrap) {
            let value = |ps: u64| {
                let (x, slope) = path.at(ps).unwrap();
                dense::dot(&column.state, &x) + dense::dot(&column.slope, &slope)
            };
            let turns = path.extremes(&column).unwrap();
            // A scan on a grid fine where the modes act, from 1 ps to the step's end.
            let grid: Vec<u64> = (0..=400u64)
                .map(|n| (libm::pow(h as f64, n as f64 / 400.0)) as u64)
                .chain([h])
                .collect();
            let values: Vec<f64> = grid.iter().map(|&ps| value(ps)).collect();
            let scale = values.iter().fold(0.0f64, |s, v| s.max(v.abs()));
            let noise = 1e-12 * scale;
            // Each turn is the top or the bottom of the column from 1 ps to 10 ns either side.
            for turn in &turns {
                for d in [1, 10, 100, 1_000, 10_000] {
                    for ps in [turn.at_ps.saturating_sub(d), (turn.at_ps + d).min(h)] {
                        let other = value(ps);
                        match turn.high {
                            true => assert!(turn.value >= other - noise, "{turn:?} {ps} {other}"),
                            false => assert!(turn.value <= other + noise, "{turn:?} {ps} {other}"),
                        }
                    }
                }
            }
            let mut scanned = 0;
            for (w, v) in grid.windows(3).zip(values.windows(3)) {
                let (a, b, c) = (v[0], v[1], v[2]);
                if (b > a + noise && b > c + noise) || (b < a - noise && b < c - noise) {
                    scanned += 1;
                    assert!(
                        turns
                            .iter()
                            .any(|turn| turn.at_ps >= w[0] && turn.at_ps <= w[2]),
                        "store {i}: a turn near {} ps is missing from {turns:?}",
                        w[1]
                    );
                }
            }
            assert!(turns.len() >= scanned);
            found += turns.len();
        }
    }
    assert!(found >= 4, "the case turns its columns, found {found}");
}

/// On spans of a 50 ms step from 1 ns to the whole of it, each store leaves the line between its
/// ends by no more than the bound says, and the split falls strictly inside the span.
#[test]
fn a_bend_bounds_each_store_s_departure_from_its_line() {
    let k = 6;
    let circuit = rail(k);
    let x0 = [3.0, 0.5, 4.0, 1.0, 2.5, 0.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    let h = 50_000_000_000;
    let mut island = circuit.island(false);
    let step = island.step(&circuit.y, h).unwrap();
    let (x1, slope1) = circuit.land(&step, start, seconds(h));
    let end = Point {
        state: &x1,
        slope: &slope1,
    };
    let path = step.path(start, end).unwrap();
    let limit = [1e-3, 2e-3, 1e-3, 5e-4, 1e-3, 1e-3];
    let mut bent = 0;
    for span in [
        (0, 1_000),
        (0, h),
        (1_000_000, 1_000_000_000),
        (10_000_000, 20_000_000_000),
        (20_000_000_000, h),
    ] {
        let (ratio, split) = path.bend(span, &limit).unwrap();
        assert!(span.0 < split && split < span.1, "{span:?} {split}");
        let states = |ps: u64| path.at(ps).unwrap().0;
        let (from, to) = (states(span.0), states(span.1));
        let width = (span.1 - span.0) as f64;
        // Linear and logarithmic in the span, fine where the fast modes act.
        let grid = (1..2000u64)
            .map(|n| span.0 + (width * n as f64 / 2000.0) as u64)
            .chain((0..400).map(|n| span.0 + libm::pow(width, n as f64 / 400.0) as u64));
        let mut seen = 0.0f64;
        for ps in grid.filter(|&ps| ps > span.0 && ps < span.1) {
            let x = states(ps);
            let share = (ps - span.0) as f64 / width;
            for i in 0..k {
                let line = from[i] + (to[i] - from[i]) * share;
                seen = seen.max((x[i] - line).abs() / limit[i]);
            }
        }
        assert!(
            seen <= ratio * (1.0 + 1e-9) + 1e-9,
            "{span:?}: {seen} over the bound {ratio}"
        );
        bent += usize::from(ratio > 1.0);
    }
    assert!(bent >= 2, "the case bends its spans");
    let mut block = circuit.island(true);
    let step = block.step(&circuit.y, h).unwrap();
    let (x1, slope1) = circuit.land(&step, start, seconds(h));
    let path = step
        .path(
            start,
            Point {
                state: &x1,
                slope: &slope1,
            },
        )
        .unwrap();
    assert_eq!(
        path.bend((0, h), &limit),
        None,
        "the block form has no modes to bound"
    );
}

/// Each store's integral over each piece of a 50 ms step, past the trapezoid through the
/// piece's ends, reads what Simpson's rule on a grid graded toward each piece's start reads of
/// the closed form, where the rail's fast modes act.
#[test]
fn a_departure_reads_the_closed_form_s_integral_past_the_trapezoid() {
    let k = 6;
    let circuit = rail(k);
    let x0 = [3.0, 0.5, 4.0, 1.0, 2.5, 0.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    let h = 50_000_000_000;
    let mut island = circuit.island(false);
    let step = island.step(&circuit.y, h).unwrap();
    let (x1, slope1) = circuit.land(&step, start, seconds(h));
    let end = Point {
        state: &x1,
        slope: &slope1,
    };
    let path = step.path(start, end).unwrap();
    let states = |ps: u64| path.at(ps).unwrap().0;
    for rows in [
        vec![0, h],
        vec![0, 1_000_000, h],
        vec![0, 2_000, 30_000_000, 4_000_000_000, h],
    ] {
        let got = path.departures(&rows).unwrap();
        let mut want = vec![0.0; k];
        for pair in rows.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Even picoseconds from `a`, graded as the fourth power, so each midpoint is whole.
            let mut grid: Vec<u64> = (0..=4000u64)
                .map(|n| {
                    let share = libm::pow(n as f64 / 4000.0, 4.0);
                    a + 2 * (libm::round(share * (b - a) as f64 / 2.0) as u64)
                })
                .collect();
            grid.push(b);
            grid.dedup();
            let (from, to) = (states(a), states(b));
            for cell in grid.windows(2) {
                let (u, v) = (cell[0], cell[1]);
                if v - u < 2 {
                    continue;
                }
                let (fu, fm, fv) = (states(u), states((u + v) / 2), states(v));
                for i in 0..k {
                    want[i] += seconds(v - u) * (fu[i] + 4.0 * fm[i] + fv[i]) / 6.0;
                }
            }
            for i in 0..k {
                want[i] -= seconds(b - a) * 0.5 * (from[i] + to[i]);
            }
        }
        let largest = want.iter().fold(0.0f64, |m, w| m.max(w.abs()));
        assert!(
            largest > 1e-9,
            "{rows:?}: the case departs from its trapezoid"
        );
        for i in 0..k {
            assert!(
                (got[i] - want[i]).abs() <= 1e-6 * largest + 1e-15,
                "{rows:?} store {i}: {} against {}",
                got[i],
                want[i]
            );
        }
    }
    assert_eq!(
        path.departures(&[0, h, h]),
        None,
        "times that do not ascend"
    );
    assert_eq!(path.departures(&[0, h + 1]), None, "a time past the step");
}

/// The trapezoid's miss on a mode is its series below `|z| = 1` and its closed form above, and the
/// two meet there. With no decay it is the trapezoid's `-T^3 f'' / 12` on a quadratic.
#[test]
fn a_trapezoid_s_miss_meets_its_series() {
    for z in [-1.0, 1.0] {
        let below = trapezoid_misses(z * (1.0 - 1e-12));
        let n = libm::exp(z) * (1.0 - 0.5 * z) - 1.0 - 0.5 * z;
        let above = (n / (z * z), n / (z * z * z));
        assert!((below.0 - above.0).abs() <= 1e-10 * above.0.abs(), "{z}");
        assert!((below.1 - above.1).abs() <= 1e-10 * above.1.abs(), "{z}");
    }
    assert_eq!(trapezoid_misses(0.0), (0.0, -1.0 / 12.0));
    // A stiff mode settles at once, `y' / l` from its start, where the trapezoid through its
    // ends takes half of that over the piece, so it misses by `T y' / (2 l)`.
    let (slope, rate) = trapezoid_misses(-1e6);
    assert!((slope * 1e6 - 0.5).abs() < 1e-5 && (rate * 1e12 + 0.5).abs() < 1e-5);
}

#[test]
fn the_block_form_finds_the_turns_the_modes_find() {
    let k = 3;
    let circuit = rail(k);
    let x0 = [3.0, 0.5, 4.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    let h = 5_000_000_000;
    let mut turns = Vec::new();
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, h).unwrap();
        let (x1, slope1) = circuit.land(&step, start, seconds(h));
        let path = step
            .path(
                start,
                Point {
                    state: &x1,
                    slope: &slope1,
                },
            )
            .unwrap();
        turns.push(
            (0..k)
                .flat_map(|i| [Column::state(k, i), Column::flow(&circuit.farad, i)])
                .map(|column| path.extremes(&column.unwrap()).unwrap())
                .collect::<Vec<_>>(),
        );
    }
    assert!(turns[0].iter().any(|t| !t.is_empty()));
    for (modal, block) in turns[0].iter().zip(&turns[1]) {
        assert_eq!(modal.len(), block.len(), "{modal:?} {block:?}");
        for (m, b) in modal.iter().zip(block) {
            assert!(m.at_ps.abs_diff(b.at_ps) <= 1, "{m:?} {b:?}");
            assert!(
                (m.value - b.value).abs() <= 1e-12 * m.value.abs().max(1e-3),
                "{m:?} {b:?}"
            );
        }
    }
}

/// The exponential of the whole 3k by 3k block matrix, by the same Taylor degree and scaling,
/// with every product a full one: `E`, `h phi1` and `h^2 phi2` from its top block row.
fn full_block(k: usize, a: &[f64], h: f64) -> [Vec<f64>; 3] {
    let n = 3 * k;
    let mut m = vec![0.0; n * n];
    for i in 0..k {
        for j in 0..k {
            m[i * n + j] = a[i * k + j];
        }
        m[i * n + k + i] = 1.0;
        m[(k + i) * n + 2 * k + i] = 1.0;
    }
    let mut scaled = dense::norm(n, &m) * h;
    let mut delta = h;
    let mut squarings = 0;
    while scaled > THETA {
        scaled *= 0.5;
        delta *= 0.5;
        squarings += 1;
    }
    let x: Vec<f64> = m.iter().map(|m| m * delta).collect();
    let mut term = dense::identity(n);
    let mut sum = dense::identity(n);
    let mut next = vec![0.0; n * n];
    for j in 1..=DEGREE {
        dense::mul(n, &term, &x, &mut next);
        for (t, nx) in term.iter_mut().zip(&next) {
            *t = nx / j as f64;
        }
        for (s, t) in sum.iter_mut().zip(&term) {
            *s += t;
        }
    }
    for _ in 0..squarings {
        dense::mul(n, &sum, &sum, &mut next);
        sum.copy_from_slice(&next);
    }
    let pick = |col: usize| -> Vec<f64> {
        (0..k * k)
            .map(|idx| sum[(idx / k) * n + col * k + idx % k])
            .collect()
    };
    [pick(0), pick(1), pick(2)]
}

#[test]
fn the_structured_squaring_is_the_block_exponential() {
    for k in [1, 2, 6] {
        let circuit = rail(k);
        let a: Vec<f64> = (0..k * k)
            .map(|idx| -circuit.y[idx] / circuit.farad[idx / k])
            .collect();
        for h in [1e-9, 3.3e-6, 1e-3, 2e-2] {
            let ladder = Ladder::new(k, &a, h).unwrap();
            let (e, f1, f2) = ladder.top();
            let [fe, ff1, ff2] = full_block(k, &a, h);
            for (got, want, scale) in [(e, &fe, 1.0), (f1, &ff1, h), (f2, &ff2, h * h)] {
                let gap = max_gap(got, want) / scale;
                assert!(gap < 1e-12, "k {k}, h {h}: {gap:e}");
            }
        }
    }
}

#[test]
fn the_modes_and_the_block_form_give_the_same_companion() {
    let circuit = rail(6);
    let x0 = [3.0, 0.5, 4.0, 1.0, 2.5, 0.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    for h in [1_000, 2_000_000, 1_000_000_000, 20_000_000_000] {
        let mut modal = circuit.island(false);
        let mut block = circuit.island(true);
        let m = modal.step(&circuit.y, h).unwrap();
        let b = block.step(&circuit.y, h).unwrap();
        let (cm, cb) = (m.companion(start).unwrap(), b.companion(start).unwrap());
        let scale = cm.conductance.iter().fold(0.0f64, |s, g| s.max(g.abs()));
        assert!(
            max_gap(cm.conductance, cb.conductance) < 1e-11 * scale,
            "h {h}"
        );
        let scale = cm.source.iter().fold(0.0f64, |s, g| s.max(g.abs()));
        assert!(max_gap(&cm.source, &cb.source) < 1e-11 * scale, "h {h}");
    }
}

#[test]
fn a_repeated_fit_and_step_give_the_bits_of_a_fresh_one() {
    let circuit = rail(6);
    let x0 = [3.0, 0.5, 4.0, 1.0, 2.5, 0.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    for block_only in [false, true] {
        let bits = |island: &mut Island, h: u64| -> Vec<u64> {
            let step = island.step(&circuit.y, h).unwrap();
            let companion = step.companion(start).unwrap();
            companion
                .conductance
                .iter()
                .chain(&companion.source)
                .map(|v| v.to_bits())
                .collect()
        };
        let mut cached = circuit.island(block_only);
        let first = bits(&mut cached, 3_000_000);
        let _ = bits(&mut cached, 5_000_000);
        let again = bits(&mut cached, 3_000_000);
        let fresh = bits(&mut circuit.island(block_only), 3_000_000);
        assert_eq!(first, again);
        assert_eq!(first, fresh);
    }
}

#[test]
fn a_growing_mode_too_fast_for_f64_refuses_the_step() {
    let mut island = Island::new(vec![1e-12]).unwrap();
    // A negative 1 ohm, so the store grows by e^(1e12 t).
    assert!(island.step(&[-1.0], 1_000_000).is_none());
    assert!(island.step(&[f64::NAN], 1_000).is_none());
}

#[test]
fn a_step_of_0_ps_is_refused() {
    let circuit = rail(2);
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        assert!(island.step(&circuit.y, 0).is_none());
        // Also once a fit and a step are cached.
        assert!(island.step(&circuit.y, 1_000).is_some());
        assert!(island.step(&circuit.y, 0).is_none());
    }
}

#[test]
fn an_admittance_of_the_wrong_size_is_refused() {
    let circuit = rail(2);
    let mut island = circuit.island(false);
    for y in [&circuit.y[..3], &[1.0, 0.0, 0.0, 1.0, 0.0][..], &[][..]] {
        assert!(island.step(y, 1_000).is_none(), "{y:?}");
    }
    assert!(island.step(&circuit.y, 1_000).is_some());
    assert!(island.step(&circuit.y[..1], 1_000).is_none());
}

#[test]
fn a_capacitance_that_is_zero_negative_or_not_finite_is_refused() {
    for farad in [0.0, -0.0, -1e-6, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(Island::new(vec![farad]).is_none(), "{farad}");
        assert!(Island::new(vec![1e-6, farad]).is_none(), "{farad}");
    }
    assert!(Island::new(Vec::new()).is_none());
    assert!(Island::new(vec![1e-6, 1e-12]).is_some());
}

#[test]
fn an_admittance_that_is_not_finite_is_refused() {
    let circuit = rail(2);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        // On the diagonal, where `Y` stays symmetric, and off it, where it takes the block form.
        for idx in [0, 1] {
            for block_only in [false, true] {
                let mut island = circuit.island(block_only);
                let mut y = circuit.y.clone();
                y[idx] = bad;
                assert!(island.step(&y, 1_000).is_none(), "{idx} {bad}");
                // A refused fit leaves no cache behind.
                assert!(island.step(&circuit.y, 1_000).is_some());
            }
        }
    }
}

#[test]
fn a_state_or_slope_that_is_not_finite_or_of_the_wrong_size_is_refused() {
    let circuit = rail(2);
    let x = [3.3, 1.0];
    let slope = circuit.slope(&x, 0.0);
    let good = Point {
        state: &x,
        slope: &slope,
    };
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, 1_000_000).unwrap();
        let before = Before {
            point: good,
            h_ps: 1_000_000,
        };
        assert!(step.companion(good).is_some());
        assert!(step.path(good, good).is_some());
        assert!(
            step.error(good, History::Two(before, before), good)
                .is_some()
        );
        let nan = [f64::NAN, 1.0];
        let inf = [3.3, f64::INFINITY];
        let short = [3.3];
        let bad = [
            Point {
                state: &nan,
                slope: &slope,
            },
            Point {
                state: &x,
                slope: &inf,
            },
            Point {
                state: &short,
                slope: &slope,
            },
            Point {
                state: &x,
                slope: &short,
            },
        ];
        for point in bad {
            assert!(step.companion(point).is_none(), "{point:?}");
            assert!(step.path(point, good).is_none(), "{point:?}");
            assert!(step.path(good, point).is_none(), "{point:?}");
            assert!(step.error(point, History::Start, good).is_none());
            assert!(step.error(good, History::Start, point).is_none());
            let at = Before {
                point,
                h_ps: 1_000_000,
            };
            assert!(step.error(good, History::One(at), good).is_none());
            assert!(step.error(good, History::Two(before, at), good).is_none());
        }
        // A point before the start that is no step before it.
        let none = Before {
            point: good,
            h_ps: 0,
        };
        assert!(step.error(good, History::One(none), good).is_none());
        assert!(step.error(good, History::Two(before, none), good).is_none());
        // A state so large that the source is not finite.
        let huge = [1e308, -1e308];
        let far = Point {
            state: &huge,
            slope: &slope,
        };
        assert!(step.companion(far).is_none());
    }
}

#[test]
fn an_error_whose_fit_is_not_finite_is_refused() {
    // Drives that change by 1e300 a picosecond overflow each step's divided difference, so the
    // curvature is inf - inf. A 1 uF store through 1 ohm, and the 2-store rail in both forms.
    let one = Circuit {
        farad: vec![1e-6],
        y: vec![1.0],
        j0: vec![0.0],
        j1: vec![0.0],
    };
    for (circuit, block_only) in [
        (&one, false),
        (&one, true),
        (&rail(2), false),
        (&rail(2), true),
    ] {
        let k = circuit.k();
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, 1).unwrap();
        let zero = vec![0.0; k];
        let (up, down) = (vec![1e300; k], vec![-1e300; k]);
        let point = |slope| Point {
            state: &zero,
            slope,
        };
        let last = Before {
            point: point(&down),
            h_ps: 1,
        };
        let older = Before {
            point: point(&up),
            h_ps: 1,
        };
        let (start, end) = (point(&zero), point(&up));
        assert_eq!(step.error(start, History::Two(last, older), end), None);
        assert_eq!(step.error(start, History::One(last), end), None);
        // The same points a step of 1 ms apart are finite.
        let step = island.step(&circuit.y, 1_000_000_000).unwrap();
        let last = Before {
            point: point(&down),
            h_ps: 1_000_000_000,
        };
        assert!(step.error(start, History::One(last), end).is_some());
    }
}

#[test]
fn a_conductance_past_f64_refuses_the_step() {
    // 1e300 F at 1 ps is a conductance of 2e312 S.
    for (farad, y) in [
        (vec![1e300], vec![0.0]),
        (vec![1e300], vec![1.0]),
        (vec![1e300, 1e300], vec![1.0, -0.5, -0.5, 1.0]),
        (vec![f64::MAX], vec![0.0]),
    ] {
        for block_only in [false, true] {
            let mut island = Island::new(farad.clone()).unwrap();
            island.block_only = block_only;
            assert!(island.step(&y, 1).is_none(), "{farad:?} {block_only}");
            // A step of 1 s, for a conductance of 2e300 S, is taken.
            let fits = farad[0] == 1e300;
            assert_eq!(island.step(&y, 1_000_000_000_000).is_some(), fits);
        }
    }
}

#[test]
fn a_path_that_is_not_finite_is_refused() {
    // A 1 fF store through 1 mS, a rate of 1e12 a second, whose slope of 1e300 has a
    // curvature past f64, on a step that starts and ends alike.
    let fast = Circuit {
        farad: vec![1e-15],
        y: vec![1e-3],
        j0: vec![0.0],
        j1: vec![0.0],
    };
    let (zero, slope) = ([0.0], [1e300]);
    let still = Point {
        state: &zero,
        slope: &slope,
    };
    for block_only in [false, true] {
        let mut island = fast.island(block_only);
        let step = island.step(&fast.y, 1_000).unwrap();
        assert!(step.path(still, still).is_none(), "block {block_only}");
    }
    // States and slopes whose sum along the step overflows.
    let circuit = rail(2);
    let (huge, steep) = ([1e308, -1e308], [1e308, 1e308]);
    let far = Point {
        state: &huge,
        slope: &steep,
    };
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, 1_000_000_000).unwrap();
        assert!(step.path(far, far).is_none(), "block {block_only}");
    }
    // A store of 1e12 F at 1e303 V, past f64 on the modes' coordinates, `sqrt(C) x`.
    let large = Circuit {
        farad: vec![1e12],
        y: vec![1.0],
        j0: vec![0.0],
        j1: vec![0.0],
    };
    let (high, flat) = ([1e303], [0.0]);
    let held = Point {
        state: &high,
        slope: &flat,
    };
    let mut island = large.island(false);
    let step = island.step(&large.y, 1_000).unwrap();
    assert!(step.path(held, held).is_none());
    // A path that holds, read through weights so large that the column is not finite.
    let x = [3.3, 1.0];
    let slope = circuit.slope(&x, 0.0);
    let start = Point {
        state: &x,
        slope: &slope,
    };
    let column = Column {
        state: vec![1e308, 1e308],
        slope: vec![0.0, 0.0],
    };
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, 1_000_000).unwrap();
        let (x1, s1) = circuit.land(&step, start, seconds(1_000_000));
        let end = Point {
            state: &x1,
            slope: &s1,
        };
        let path = step.path(start, end).unwrap();
        assert!(path.at(500_000).is_some());
        assert_eq!(path.extremes(&column), None, "block {block_only}");
        assert_eq!(path.peak(&column, true), None, "block {block_only}");
        assert_eq!(
            path.crossing(&column, 0.0, true),
            None,
            "block {block_only}"
        );
    }
}

#[test]
fn a_column_that_does_not_fit_the_island_is_refused() {
    assert_eq!(Column::state(2, 2), None);
    assert_eq!(Column::flow(&[1e-6], 1), None);
    assert!(Column::state(2, 1).is_some());
    assert!(Column::flow(&[1e-6], 0).is_some());
    let circuit = rail(2);
    let x = [3.3, 1.0];
    let slope = circuit.slope(&x, 0.0);
    let start = Point {
        state: &x,
        slope: &slope,
    };
    let column = |state: &[f64], slope: &[f64]| Column {
        state: state.to_vec(),
        slope: slope.to_vec(),
    };
    let bad = [
        column(&[1.0], &[0.0]),
        column(&[1.0, 0.0, 0.0], &[0.0, 0.0, 0.0]),
        column(&[1.0, 0.0], &[0.0]),
        column(&[1.0, 0.0], &[0.0, 0.0, 0.0]),
        column(&[f64::NAN, 0.0], &[0.0, 0.0]),
        column(&[1.0, 0.0], &[f64::INFINITY, 0.0]),
    ];
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, 1_000_000).unwrap();
        let (x1, s1) = circuit.land(&step, start, seconds(1_000_000));
        let end = Point {
            state: &x1,
            slope: &s1,
        };
        let path = step.path(start, end).unwrap();
        for column in &bad {
            assert_eq!(path.extremes(column), None, "{column:?}");
            assert_eq!(path.peak(column, true), None, "{column:?}");
            assert_eq!(path.crossing(column, 3.0, false), None, "{column:?}");
        }
        let good = Column::state(2, 0).unwrap();
        assert!(path.extremes(&good).is_some());
        assert!(path.peak(&good, false).is_some());
        assert!(path.crossing(&good, 3.0, false).is_some());
        assert_eq!(path.crossing(&good, f64::NAN, false), None);
    }
}

/// A small generator, xorshift64*, so the random cases are the same on every run and target.
struct Rng(u64);

impl Rng {
    /// Uniform on `[0, 1)`.
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.next()
    }

    /// Uniform in the logarithm, from `lo` to `hi`.
    fn spread(&mut self, lo: f64, hi: f64) -> f64 {
        libm::exp(self.between(libm::log(lo), libm::log(hi)))
    }
}

/// A time in seconds as whole picoseconds, at least 1.
fn picoseconds(seconds: f64) -> u64 {
    ((seconds * 1e12) as u64).max(1)
}

/// One mode's drive, in seconds from the step's start: a cubic and a sum of exponentials.
#[derive(Clone, Debug)]
struct Drive {
    cubic: [f64; 4],
    exponentials: Vec<(f64, f64)>,
}

impl Drive {
    fn at(&self, s: f64) -> f64 {
        let c = &self.cubic;
        let poly = ((c[3] * s + c[2]) * s + c[1]) * s + c[0];
        poly + self
            .exponentials
            .iter()
            .map(|&(a, mu)| a * libm::exp(mu * s))
            .sum::<f64>()
    }

    /// `L(s) - b(s)` at `s = h - u`, with `L` the chord over `[0, h]`, which is what the step lands
    /// above the closed form there. Written so it does not cancel as `u` or `h` goes to 0: the
    /// cubic's is `s (h - s) (c2 + c3 (s + h))`, and an exponential's is
    /// `s (h - s) mu^2 sum (mu h)^(n-2) (1 + r + ... + r^(n-2)) / n!` with `r = s / h`, or, once
    /// `|mu h|` is over 1, `e^(mu h) (1 - e^(-mu u)) - u (e^(mu h) - 1) / h`.
    fn departure(&self, h: f64, u: f64) -> f64 {
        let s = h - u;
        let c = &self.cubic;
        let mut sum = s * u * (c[2] + c[3] * (s + h));
        for &(a, mu) in &self.exponentials {
            let x = mu * h;
            sum += a * if x.abs() <= 1.0 {
                let r = s / h;
                let (mut series, mut power, mut ones, mut factorial) = (0.0, 1.0, 1.0, 2.0);
                for n in 2..32 {
                    series += power * ones / factorial;
                    power *= x;
                    ones = 1.0 + r * ones;
                    factorial *= (n + 1) as f64;
                }
                s * u * mu * mu * series
            } else {
                -libm::exp(x) * libm::expm1(-mu * u) - u * libm::expm1(x) / h
            };
        }
        sum
    }
}

/// `int_0^h e^(-l (h - s)) (L(s) - b(s)) ds`: how far a step of `h` lands from the closed form
/// on a mode of rate `l` under `drive`, by 8-point Gauss-Legendre on two panels an octave in
/// `u = h - s`, from the top, where `e^(-l u)` has fallen by `e^-60` or `u` is `h`, down 40
/// octaves.
fn true_error(lambda: f64, h: f64, drive: &Drive) -> f64 {
    const NODES: [f64; 4] = [
        0.183_434_642_495_649_8,
        0.525_532_409_916_329,
        0.796_666_477_413_626_7,
        0.960_289_856_497_536_3,
    ];
    const WEIGHTS: [f64; 4] = [
        0.362_683_783_378_362,
        0.313_706_645_877_887_3,
        0.222_381_034_453_374_5,
        0.101_228_536_290_376_3,
    ];
    let mut hi = h.min(60.0 / lambda);
    let mut sum = 0.0;
    for _ in 0..80 {
        let lo = 0.5 * hi;
        let (mid, half) = (0.5 * (hi + lo), 0.5 * (hi - lo));
        for (node, weight) in NODES.iter().zip(WEIGHTS) {
            for u in [mid - half * node, mid + half * node] {
                sum += half * weight * libm::exp(-lambda * u) * drive.departure(h, u);
            }
        }
        hi = lo;
    }
    sum
}

/// An island of `k` stores whose modes are known: its admittance, each mode's rate, and the
/// matrix that reads the stores from the modes, k by k and row-major.
struct Known {
    farad: Vec<f64>,
    y: Vec<f64>,
    lambda: Vec<f64>,
    out: Vec<f64>,
}

/// A symmetric island, `Y = D Q L Q^T D` with `D = diag(sqrt(C))` and `Q` orthogonal, or with
/// `skewed` one whose `-C^-1 Y` is `-V L V^-1` for a `V` that is not orthogonal. Rates from
/// `slowest` to `slowest * spread`.
fn known(rng: &mut Rng, k: usize, slowest: f64, spread: f64, skewed: bool) -> Known {
    let farad: Vec<f64> = (0..k).map(|_| rng.spread(1e-9, 1e-5)).collect();
    let mut lambda: Vec<f64> = (0..k).map(|_| slowest * rng.spread(1.0, spread)).collect();
    lambda.sort_by(f64::total_cmp);
    // Columns of Q by Gram-Schmidt on random columns, or V = I plus a random part.
    let mut v: Vec<f64> = (0..k * k).map(|_| rng.between(-1.0, 1.0)).collect();
    if skewed {
        for (idx, v) in v.iter_mut().enumerate() {
            *v = if idx / k == idx % k { 1.0 } else { 0.0 } + *v * 0.5 / k as f64;
        }
    } else {
        for m in 0..k {
            for p in 0..m {
                let dot: f64 = (0..k).map(|i| v[i * k + m] * v[i * k + p]).sum();
                for i in 0..k {
                    v[i * k + m] -= dot * v[i * k + p];
                }
            }
            let norm = (0..k)
                .map(|i| v[i * k + m] * v[i * k + m])
                .sum::<f64>()
                .sqrt();
            for i in 0..k {
                v[i * k + m] /= norm;
            }
        }
    }
    let mut y = vec![0.0; k * k];
    let out: Vec<f64> = if skewed {
        let lu = Lu::new(k, &v).unwrap();
        let identity = dense::identity(k);
        let inverse = lu.solve_matrix(&identity);
        for i in 0..k {
            for j in 0..k {
                let a: f64 = (0..k)
                    .map(|m| v[i * k + m] * lambda[m] * inverse[m * k + j])
                    .sum();
                y[i * k + j] = farad[i] * a;
            }
        }
        v
    } else {
        let d: Vec<f64> = farad.iter().map(|c| c.sqrt()).collect();
        for i in 0..k {
            for j in 0..=i {
                let s: f64 = (0..k)
                    .map(|m| v[i * k + m] * lambda[m] * v[j * k + m])
                    .sum();
                y[i * k + j] = d[i] * s * d[j];
                y[j * k + i] = y[i * k + j];
            }
        }
        (0..k * k).map(|idx| v[idx] / d[idx / k]).collect()
    };
    Known {
        farad,
        y,
        lambda,
        out,
    }
}

/// The kinds of drive the random cases take.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Bend {
    Constant,
    Line,
    Quadratic,
    Cubic,
    /// Exponentials whose time constants are at least the span of the four points.
    Smooth,
    /// Decaying exponentials whose time constants are down to a tenth of that span.
    Decaying,
    /// Growing exponentials whose time constants are a tenth of that span to the span.
    Fast,
}

/// A random case: an island, its steps `h`, `h1` and `h2` in ps, and each mode's drive.
struct Case {
    island: Known,
    steps: [u64; 3],
    drives: Vec<Drive>,
}

/// Each step over the one before it, from `SHRINKING.0` to `SHRINKING.1`: the earlier steps
/// from 1/2 to 16 times the step.
const SHRINKING: (f64, f64) = (1.0 / 16.0, 2.0);

/// Each step 2 to 10 times the one before it.
const GROWING: (f64, f64) = (2.0, 10.0);

fn case(rng: &mut Rng, k: usize, bend: Bend, skewed: bool) -> Case {
    case_in(rng, k, bend, skewed, SHRINKING)
}

/// A random case whose each step over the one before it is from `growth.0` to `growth.1`.
fn case_in(rng: &mut Rng, k: usize, bend: Bend, skewed: bool, growth: (f64, f64)) -> Case {
    let spread = [1.0, 1e3, 1e6][(rng.next() * 3.0) as usize];
    let slowest = rng.spread(10.0, 1e7);
    let island = known(rng, k, slowest, spread, skewed);
    let h = picoseconds(rng.spread(1e-12, 0.1));
    let h1 = picoseconds(seconds(h) / rng.spread(growth.0, growth.1));
    let h2 = picoseconds(seconds(h1) / rng.spread(growth.0, growth.1));
    let span = seconds(h + h1 + h2);
    let tau = seconds(h) * rng.spread(0.3, 100.0);
    let drives = (0..k)
        .map(|_| {
            let mut cubic = [0.0; 4];
            let degree = match bend {
                Bend::Constant => 0,
                Bend::Line => 1,
                Bend::Quadratic => 2,
                Bend::Cubic => 3,
                Bend::Smooth | Bend::Decaying | Bend::Fast => 0,
            };
            for (j, c) in cubic.iter_mut().enumerate().take(degree + 1) {
                *c = rng.between(-1.0, 1.0) / libm::pow(tau, j as f64);
            }
            let exponentials = match bend {
                Bend::Smooth | Bend::Decaying | Bend::Fast => (0..1 + (rng.next() * 3.0) as usize)
                    .map(|_| {
                        let (rate, sign) = match bend {
                            Bend::Smooth => (
                                rng.spread(1e-3, 1.0),
                                if rng.next() < 0.5 { -1.0 } else { 1.0 },
                            ),
                            Bend::Fast => (rng.spread(1.0, 10.0), 1.0),
                            _ => (rng.spread(1e-3, 10.0), -1.0),
                        };
                        (rng.between(-1.0, 1.0), sign * rate / span)
                    })
                    .collect(),
                _ => Vec::new(),
            };
            Drive {
                cubic,
                exponentials,
            }
        })
        .collect();
    Case {
        island,
        steps: [h, h1, h2],
        drives,
    }
}

impl Case {
    /// Each store's true error over the step, and the sum of the sizes of the modes' shares in
    /// it, whose rounding the store's error carries.
    fn truth(&self) -> Vec<(f64, f64)> {
        let k = self.drives.len();
        let h = seconds(self.steps[0]);
        let modal: Vec<f64> = (0..k)
            .map(|m| true_error(self.island.lambda[m], h, &self.drives[m]))
            .collect();
        (0..k)
            .map(|i| {
                let shares = (0..k).map(|m| self.island.out[i * k + m] * modal[m]);
                (shares.clone().sum(), shares.map(f64::abs).sum())
            })
            .collect()
    }

    /// The island's estimate of the step's error, with the states at 0 and each slope the
    /// drive, since the estimate reads only the drive, `x' - A x`.
    fn estimate(&self, block_only: bool) -> Vec<f64> {
        self.estimate_after(block_only, 2)
    }

    /// The estimate with `before` accepted points before the step's start, 1 or 2.
    fn estimate_after(&self, block_only: bool, before: usize) -> Vec<f64> {
        let k = self.drives.len();
        let [h, h1, h2] = self.steps;
        let drive = |s: f64| -> Vec<f64> {
            let modal: Vec<f64> = self.drives.iter().map(|d| d.at(s)).collect();
            (0..k)
                .map(|i| (0..k).map(|m| self.island.out[i * k + m] * modal[m]).sum())
                .collect()
        };
        let times = [-seconds(h1 + h2), -seconds(h1), 0.0, seconds(h)];
        let slopes: Vec<Vec<f64>> = times.iter().map(|&t| drive(t)).collect();
        let zero = vec![0.0; k];
        let point = |n: usize| Point {
            state: &zero,
            slope: &slopes[n],
        };
        let mut island = Island::new(self.island.farad.clone()).unwrap();
        island.block_only = block_only;
        let step = island.step(&self.island.y, h).unwrap();
        let last = Before {
            point: point(1),
            h_ps: h1,
        };
        let history = match before {
            1 => History::One(last),
            _ => History::Two(
                last,
                Before {
                    point: point(0),
                    h_ps: h2,
                },
            ),
        };
        let error = step.error(point(2), history, point(3)).unwrap();
        assert_eq!(error.order, before as u32);
        error.by_store.to_vec()
    }
}

/// The largest true error over its estimate on the stores of `cases` random cases of `bend`,
/// from `seed`, with `k` from 1 to 6, in the modal form and in the block form on the same
/// symmetric `Y`, and on a skewed `Y`. Skips a store whose error is under a thousandth of its
/// modes' shares, which carries their rounding more than it does the estimate's.
fn worst_ratio(seed: u64, cases: usize, bend: Bend) -> f64 {
    let mut rng = Rng(seed);
    let mut worst = 0.0f64;
    for n in 0..cases {
        let k = 1 + n % 6;
        for skewed in [false, true] {
            let case = case(&mut rng, k, bend, skewed);
            let truth = case.truth();
            for block_only in [false, true] {
                if skewed && !block_only {
                    continue;
                }
                let estimate = case.estimate(block_only);
                for ((t, shares), e) in truth.iter().zip(&estimate) {
                    if t.abs() < 1e-3 * shares {
                        continue;
                    }
                    worst = worst.max(t.abs() / e.abs());
                }
            }
        }
    }
    worst
}

/// On 3,000 random cases of each drive, step growth and history, k from 1 to 6, by form: the
/// worst true error over its estimate, with its k, the worst at k = 1, how many stores are
/// above 1.05, and the estimate over the truth at the median, the 90th and the 99th percentile.
/// Skips a store as [`worst_ratio`] does.
#[test]
#[ignore = "a sweep, to run in release"]
fn sweep() {
    for (label, growth) in [("shrinking", SHRINKING), ("growing", GROWING)] {
        for before in [2, 1] {
            for (seed, bend) in [
                (11, Bend::Quadratic),
                (12, Bend::Cubic),
                (13, Bend::Smooth),
                (14, Bend::Decaying),
                (15, Bend::Fast),
            ] {
                let mut rng = Rng(seed);
                // By form: the worst ratio and its k, the worst at k = 1, the count above
                // 1.05, and every estimate over its truth.
                let mut forms: [(f64, usize, f64, usize, Vec<f64>); 3] =
                    std::array::from_fn(|_| (0.0, 0, 0.0, 0, Vec::new()));
                for n in 0..3000 {
                    let k = 1 + n % 6;
                    for skewed in [false, true] {
                        let case = case_in(&mut rng, k, bend, skewed, growth);
                        let truth = case.truth();
                        for block_only in [false, true] {
                            if skewed && !block_only {
                                continue;
                            }
                            let form = &mut forms[usize::from(block_only) + usize::from(skewed)];
                            let estimate = case.estimate_after(block_only, before);
                            for ((t, shares), e) in truth.iter().zip(&estimate) {
                                if t.abs() < 1e-3 * shares {
                                    continue;
                                }
                                let ratio = t.abs() / e.abs();
                                if ratio > form.0 {
                                    (form.0, form.1) = (ratio, k);
                                }
                                if k == 1 {
                                    form.2 = form.2.max(ratio);
                                }
                                form.3 += usize::from(ratio > 1.05);
                                form.4.push(e.abs() / t.abs());
                            }
                        }
                    }
                }
                for (name, form) in ["modes", "block", "skewed"].iter().zip(&mut forms) {
                    form.4.sort_by(f64::total_cmp);
                    let over = &form.4;
                    let at = |p: f64| over[((over.len() - 1) as f64 * p) as usize];
                    println!(
                        "{label:9} {before} {bend:9?} {name:6}: worst {:9.4} k{} k1 {:9.4} \
                         >1.05 {:5} of {:5}, est/truth median {:.3} p90 {:.3} p99 {:.3}",
                        form.0,
                        form.1,
                        form.2,
                        form.3,
                        over.len(),
                        at(0.5),
                        at(0.9),
                        at(0.99),
                    );
                }
            }
        }
    }
}

#[test]
fn the_error_bounds_the_true_error_of_any_cubic_drive() {
    for (seed, bend) in [(1, Bend::Quadratic), (2, Bend::Cubic)] {
        let worst = worst_ratio(seed, 24, bend);
        assert!(
            worst > 0.5,
            "{bend:?}: the cases have an error, worst {worst}"
        );
        assert!(worst <= 1.0 + 1e-6, "{bend:?}: {worst}");
    }
}

#[test]
fn the_error_bounds_the_true_error_of_a_smooth_drive_on_these_cases_to_5_percent() {
    // Exponentials rising or falling, whose time constants are at least the span of the four
    // points. Their fourth derivative moves the cubic from the drive by a share that falls
    // with the square of that span over the time constant. A store whose modes' errors cancel
    // can be further under the truth: `sweep` finds up to 1.38 in the modal form, 1.31 in the
    // block form on a skewed `Y`, and 2.9 in the block form on a symmetric one.
    let worst = worst_ratio(3, 24, Bend::Smooth);
    assert!(worst > 0.5 && worst <= 1.05, "{worst}");
    // Decaying ones whose time constants are down to a tenth of the span: the quadratic
    // through the last three points bounds what the cubic's longer reach misses.
    let worst = worst_ratio(4, 24, Bend::Decaying);
    assert!(worst > 0.1 && worst <= 1.0, "{worst}");
}

#[test]
fn a_smooth_drive_whose_modes_cancel_on_a_store_is_bounded() {
    // The 647th symmetric case from seed 13, on 5 stores. On store 1 the modes' errors cancel to
    // 0.4% of their sizes, and each of the four fits' own sums falls 2.9 times under the truth.
    let mut rng = Rng(13);
    let mut found = None;
    for n in 0..=646 {
        for skewed in [false, true] {
            let case = case_in(&mut rng, 1 + n % 6, Bend::Smooth, skewed, SHRINKING);
            if n == 646 && !skewed {
                found = Some(case);
            }
        }
    }
    let case = found.unwrap();
    let (truth, shares) = case.truth()[1];
    assert!(truth.abs() < 1e-2 * shares, "{truth:e} {shares:e}");
    let modes = case.estimate(false)[1];
    assert!(modes.abs() >= truth.abs(), "{truth:e} {modes:e}");
    // The block form has no modes to range over, and takes the largest of the five on a store.
    // The four polynomial fits fall 2.9 times under the truth there, and the fit of a curvature
    // that sets in at the step's start, which reads this drive's third derivative, is over it.
    let block = case.estimate(true)[1];
    assert!(block.abs() >= truth.abs(), "{truth:e} {block:e}");
}

#[test]
fn a_curvature_that_sets_in_at_a_short_step_s_start_is_bounded() {
    // A store through a 100 us pole whose drive is flat until the step's start and bends from
    // there, as a draw entering its ramp at a chip's edge does, on a step a twentieth of the
    // two before it. The polynomials through the four values spread the bend over their reach,
    // and fell 14 times under the truth.
    let lambda = 1.0 / 100e-6;
    let (h, h1) = (5_000_000, 100_000_000);
    let bend = Drive {
        cubic: [0.0, 0.0, 1e9, 0.0],
        exponentials: Vec::new(),
    };
    let truth = true_error(lambda, seconds(h), &bend);
    let (zero, end) = ([0.0], [bend.at(seconds(h))]);
    let flat = Point {
        state: &zero,
        slope: &zero,
    };
    let before = Before {
        point: flat,
        h_ps: h1,
    };
    for block_only in [false, true] {
        let mut island = Island::new(vec![1e-6]).unwrap();
        island.block_only = block_only;
        let step = island.step(&[lambda * 1e-6], h).unwrap();
        let end = Point {
            state: &zero,
            slope: &end,
        };
        let error = step.error(flat, History::Two(before, before), end).unwrap();
        let estimate = error.by_store[0];
        assert!(estimate.abs() >= truth.abs(), "{truth:e} {estimate:e}");
        assert!(
            estimate.abs() <= 3.5 * truth.abs(),
            "{truth:e} {estimate:e}"
        );
    }
}

#[test]
fn a_drive_on_a_line_leaves_the_error_at_rounding() {
    for (seed, bend) in [(5, Bend::Constant), (6, Bend::Line)] {
        let mut rng = Rng(seed);
        for n in 0..12 {
            let case = case(&mut rng, 1 + n % 6, bend, n % 2 == 1);
            let largest = case
                .drives
                .iter()
                .flat_map(|d| d.cubic)
                .fold(0.0f64, |m, c| m.max(c.abs()));
            for block_only in [false, true] {
                // Rounding on drives of about 1, against an error of `h^3` times a curvature
                // of `1 / tau^2`, so far under any step's tolerance.
                for e in case.estimate(block_only) {
                    assert!(e.abs() < 1e-14 * largest.max(1.0), "{bend:?} {e:e}");
                }
            }
        }
    }
}

#[test]
fn a_cubic_drive_whose_curvature_rises_through_the_step_is_bounded() {
    // A store held at 1 V through a 100 us pole, whose target rises as 0.05 (t / tau)^3 from
    // the earliest point, with three steps of 100 us. Three points read the curvature at the
    // step's start, 4/5 of what it is at the middle, and fell 22% under the truth. The fit of a
    // curvature that sets in at the step's start reads this one's third derivative, and holds
    // the estimate at twice the truth.
    let tau = 100e-6;
    let h_ps = 100_000_000;
    let lambda = 1.0 / tau;
    let drive = Drive {
        cubic: [0.0, 0.0, 0.0, lambda * 0.05 / (tau * tau * tau)],
        exponentials: Vec::new(),
    };
    // From the step's start, which is two steps after the earliest point.
    let start = seconds(2 * h_ps);
    let shifted = Drive {
        cubic: {
            let c3 = drive.cubic[3];
            [
                lambda + c3 * start * start * start,
                3.0 * c3 * start * start,
                3.0 * c3 * start,
                c3,
            ]
        },
        exponentials: Vec::new(),
    };
    let case = Case {
        island: Known {
            farad: vec![1e-6],
            y: vec![lambda * 1e-6],
            lambda: vec![lambda],
            out: vec![1.0],
        },
        steps: [h_ps; 3],
        drives: vec![shifted],
    };
    let (truth, _) = case.truth()[0];
    for block_only in [false, true] {
        let estimate = case.estimate(block_only)[0];
        assert!(
            estimate.abs() >= truth.abs() * (1.0 - 1e-9),
            "{truth:e} {estimate:e}"
        );
        assert!(
            estimate.abs() <= 2.1 * truth.abs(),
            "{truth:e} {estimate:e}"
        );
        assert_eq!(estimate.signum(), truth.signum());
    }
}

/// The phi functions, a step's conductance and its error at fixed inputs, by both forms, as
/// bits. Each target must give these exact bits: `packages/engine/scripts/wasi-check.sh` runs
/// this test under `wasm32-wasip1` too.
#[test]
fn phi_bits_match_the_table() {
    let mut got: Vec<u64> = Vec::new();
    for z in [-1e-9, -0.25, -0.999, -1.0, -3.5, -40.0, -800.0, 0.7] {
        let p = phis(z);
        got.extend([p.e, p.phi1, p.phi2, p.phi1_minus_phi2].map(f64::to_bits));
    }
    let a = [-2.0e5, 3.0e4, 1.5e3, -7.0e2];
    let ladder = Ladder::new(2, &a, 3.3e-3).unwrap();
    let (e, f1, f2) = ladder.top();
    got.extend(e.iter().chain(f1).chain(f2).map(|v| v.to_bits()));
    let circuit = rail(3);
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let step = island.step(&circuit.y, 2_500_000_000).unwrap();
        let x0 = [3.0, 0.5, 4.0];
        let s0 = circuit.slope(&x0, 0.0);
        let companion = step
            .companion(Point {
                state: &x0,
                slope: &s0,
            })
            .unwrap();
        got.extend(
            companion
                .conductance
                .iter()
                .chain(&companion.source)
                .map(|v| v.to_bits()),
        );
    }
    // The inrush's in-step peak and crossing, which read `exp`, `expm1` and `log`.
    let circuit = inrush();
    let x0 = [0.0, 0.0];
    let s0 = circuit.slope(&x0, 0.0);
    let start = Point {
        state: &x0,
        slope: &s0,
    };
    for block_only in [false, true] {
        let mut island = circuit.island(block_only);
        let h = 1_000_000_000;
        let step = island.step(&circuit.y, h).unwrap();
        let (x1, slope1) = circuit.land(&step, start, seconds(h));
        let path = step
            .path(
                start,
                Point {
                    state: &x1,
                    slope: &slope1,
                },
            )
            .unwrap();
        let turn = path
            .peak(&Column::flow(&circuit.farad, 1).unwrap(), true)
            .unwrap();
        let crossing = path.crossing(&Column::flow(&circuit.farad, 0).unwrap(), 1.0, false);
        got.extend([turn.at_ps, turn.value.to_bits(), crossing.unwrap().unwrap()]);
    }
    // The error's weights, which read `e^z`, and a cubic drive's error on a 3-store island.
    for z in [-1e-9, -0.25, -0.999, -1.0, -3.5, -40.0, -800.0, 0.7] {
        let (w2, w3) = bends(z, phis(z).e);
        got.extend([w2, w3].map(f64::to_bits));
    }
    let case = case(&mut Rng(7), 3, Bend::Cubic, false);
    for block_only in [false, true] {
        got.extend(case.estimate(block_only).iter().map(|e| e.to_bits()));
    }
    let table: Vec<String> = got.iter().map(|bits| format!("{bits:#018x}")).collect();
    assert_eq!(
        got,
        PHI_BITS,
        "the table on this target:\n{}",
        table.join(",\n")
    );
}

/// `e^z`, `phi1`, `phi2` and `phi1 - phi2` at each `z`, the ladder's `E`, `F1` and `F2`, the
/// modal then the block companion's conductance and source, the modal then the block path's
/// peak picosecond, peak value and crossing picosecond, `phi2 - 2 phi3` and `2 phi3 - 6 phi4` at
/// each `z`, and the modal then the block form's error.
const PHI_BITS: [u64; 96] = [
    // z = -1e-9
    0x3fefffffff768fa1,
    0x3fefffffffbb47d0,
    0x3fdfffffffd22fe0,
    0x3fdfffffffa45fc0,
    // z = -0.25
    0x3fe8ebef9eac820b,
    0x3fec5041854df7d4,
    0x3fdd7df3d590415d,
    0x3fdb228f350bae4c,
    // z = -0.999
    0x3fd7915dfb498dfe,
    0x3fe43c7f37675baa,
    0x3fd78d09000a61e0,
    0x3fd0ebf56ec45574,
    // z = -1
    0x3fd78b56362cef38,
    0x3fe43a54e4e98864,
    0x3fd78b56362cef38,
    0x3fd0e95393a62190,
    // z = -3.5
    0x3f9eec1018e4ff66,
    0x3fd1bbc8dafbe927,
    0x3fca701f82ddc3e9,
    0x3fb20ee466341cca,
    // z = -40
    0x3c539792499b1a24,
    0x3f9999999999999a,
    0x3f98f5c28f5c28f6,
    0x3f447ae147ae147a,
    // z = -800
    0x0000000000000000,
    0x3f547ae147ae147b,
    0x3f5474538ef34d6a,
    0x3eba36e2eb1c432d,
    // z = 0.7
    0x40001c2a61268987,
    0x3ff72be6cc6e1b38,
    0x3fe47d6eda5f2932,
    0x3fe9da5ebe7d0d3e,
    // E, F1 and F2
    0x3f2eeb9f1420be47,
    0x3fa010f06594cfef,
    0x3f59b4b3d5bae64f,
    0x3fcab6a2e939d675,
    0x3edcd1eae7b81c09,
    0x3f305c7d52492132,
    0x3eea2d95507501f0,
    0x3f5b4933f9c12ce9,
    0x3e55d26a81497558,
    0x3ea14239ecf17755,
    0x3e5b9d297b1bf229,
    0x3eccd594d2ccc845,
    // The modal conductance and source
    0x3f7063fb7d3ef42a,
    0x3e7322a66fab3734,
    0x3e5131885c870000,
    0x3e7322a66fab3736,
    0x3f4816c2908d4e16,
    0x3e087c9bf0905234,
    0x3e5131885c86e000,
    0x3e087c9bf0905230,
    0x3f04fae103bf8e1e,
    0xbf8b0726ec352fe9,
    0xbf4c651208566106,
    0xbf214e077f56c7c8,
    // The block conductance and source
    0x3f7063fb7d3ef42b,
    0x3e7322a66fab3f07,
    0x3e5131885c870c6f,
    0x3e7322a66fab3de0,
    0x3f4816c2908d51e7,
    0x3e087c9bf0905ab2,
    0x3e5131885c86fff1,
    0x3e087c9bf09057a5,
    0x3f04fae103bf8e1c,
    0xbf8b0726ec353051,
    0xbf4c65120856689e,
    0xbf214e077f56c7e4,
    // The paths.
    0x00000000006e1e88,
    0x400f4e0d0391fcb8,
    0x000000000053585b,
    0x00000000006e1e88,
    0x400f4e0d0391fcba,
    0x000000000053585b,
    // phi2 - 2 phi3 and 2 phi3 - 6 phi4
    // z = -1e-9
    0x3fc5555555278535,
    0x3fb555555530aed5,
    // z = -0.25
    0x3fc2db250424988b,
    0x3fb353c4f595c8ca,
    // z = -0.999
    0x3fba8b19d0d2c5e4,
    0x3fad2d25354b331e,
    // z = -1
    0x3fba880a8a1b36a0,
    0x3fad2a7274c43200,
    // z = -3.5
    0x3fa3e5585b28cf73,
    0x3f9a528bfc905c2e,
    // z = -40
    0x3f4374bc6a7ef9db,
    0x3f428240b780346e,
    // z = -800
    0x3eba261bf37b8d3f,
    0x3eba1565170600f6,
    // z = 0.7
    0x3fcea55ace61a968,
    0x3fbc821772734300,
    // The modal then the block error
    0xbe2ed75eec2dea5d,
    0x3e37ef0cc4e2556f,
    0xbe271044895f514f,
    0xbe2ebdcec93e9247,
    0x3e37ef0cc4e3e176,
    0xbe271044880e4b36,
];

/// Times the island's work for one step, in ns, on islands of 1, 2 and 6 stores. Run it alone,
/// in release, as the speed checks run:
/// `scripts/queue.sh --quiet cargo test --release -p orbe-engine --features rail-island --lib island::tests::cost -- --ignored --nocapture`.
#[test]
#[ignore = "a timing, to run alone in release"]
#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
fn cost() {
    use std::hint::black_box;
    use std::time::Instant;
    const STEPS: u64 = 20_000;
    for k in [1, 2, 6] {
        let circuit = rail(k);
        let x0: Vec<f64> = [3.0, 0.5, 4.0, 1.0, 2.5, 0.0][..k].to_vec();
        let s0 = circuit.slope(&x0, 0.0);
        let start = Point {
            state: &x0,
            slope: &s0,
        };
        for block_only in [false, true] {
            let mut island = circuit.island(block_only);
            let columns: Vec<Column> = (0..k)
                .flat_map(|i| [Column::state(k, i), Column::flow(island.farad(), i)])
                .map(Option::unwrap)
                .collect();
            let base = 1_000_000_000u64;
            let (x1, s1) = {
                let step = island.step(&circuit.y, base).unwrap();
                circuit.land(&step, start, seconds(base))
            };
            let end = Point {
                state: &x1,
                slope: &s1,
            };
            let before = Before {
                point: start,
                h_ps: base,
            };
            let history = History::Two(before, before);
            let mut ys: Vec<Vec<f64>> = Vec::new();
            for n in 0..64 {
                let mut y = circuit.y.clone();
                y[0] *= 1.0 + n as f64 * 1e-12;
                ys.push(y);
            }
            for (label, fresh_h, fresh_y) in [
                ("repeated h", false, false),
                ("fresh h", true, false),
                ("fresh Y and h", true, true),
            ] {
                // 0 times the step and its companion, 1 adds the error, 2 adds the path and
                // every column's extremes.
                let mut time = |work: u32| -> f64 {
                    let started = Instant::now();
                    for n in 0..STEPS {
                        let h = if fresh_h { base + n } else { base };
                        let y = if fresh_y {
                            &ys[(n % 64) as usize]
                        } else {
                            &circuit.y
                        };
                        let step = island.step(y, h).unwrap();
                        black_box(step.companion(start));
                        if work >= 1 {
                            black_box(step.error(start, history, end));
                        }
                        if work >= 2 {
                            let path = step.path(start, end).unwrap();
                            for column in &columns {
                                black_box(path.extremes(column));
                            }
                        }
                    }
                    started.elapsed().as_nanos() as f64 / STEPS as f64
                };
                let companion = time(0);
                let error = time(1) - companion;
                let extremes = (time(2) - companion - error) / columns.len() as f64;
                let form = if block_only { "block" } else { "modes" };
                println!(
                    "k {k} {form:5} {label:13}: step and companion {companion:7.0} ns, \
                     error {error:6.0} ns, extremes {extremes:6.0} ns a column"
                );
            }
        }
        let a: Vec<f64> = (0..k * k)
            .map(|idx| -circuit.y[idx] / circuit.farad[idx / k])
            .collect();
        let started = Instant::now();
        for n in 0..STEPS / 10 {
            black_box(full_block(k, &a, seconds(1_000_000_000 + n)));
        }
        let full = started.elapsed().as_nanos() as f64 / (STEPS / 10) as f64;
        println!("k {k} the full 3k by 3k exponential alone, fresh h: {full:8.0} ns");
    }
}
