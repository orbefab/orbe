//! Where a rating's test changes inside one accepted step.
//!
//! A rating that goes over, comes back under, or opens or closes an episode on an accepted step
//! changed somewhere inside that step. [`cross`] finds the first picosecond there where the
//! rating's own test reads the new answer. It solves rows inside the step on a scratch copy of
//! the run's solver, the way a trace's grid rows are solved, so the run's own steps do not move.
//! The time it finds is the same whatever steps the solver took around it.

use orbe_model::Time;

use crate::finite::Finite;

/// The crossings one rating locates by solving rows. A rating that keeps flipping past them,
/// such as a pin under PWM, takes the secant between its step's ends with no solve, so a long
/// run of flips costs no more than this many searches.
pub(super) const SOLVED_CROSSINGS: u32 = 64;

/// The rows inside one accepted step, `(from, to]`.
pub(crate) trait StepRows {
    /// The step's start, the accepted step before it.
    fn start(&self) -> Time;
    /// The row at [`Self::start`]. After a restart it holds the state before the edge, and
    /// [`cross`] does not read it.
    fn start_row(&self) -> &[Finite];
    /// The row at `at`, strictly inside the step, or `None` when its solve fails.
    fn row(&mut self, at: Time) -> Option<&[Finite]>;
}

/// `rows` reborrowed for one call.
pub(crate) fn again<'s>(rows: &'s mut Option<&mut dyn StepRows>) -> Option<&'s mut dyn StepRows> {
    rows.as_mut().map(|rows| &mut **rows as &mut dyn StepRows)
}

/// How many crossings a rating has located, for [`SOLVED_CROSSINGS`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Flips(u32);

/// The first picosecond in `(from, at]` where `test` reads `want`. `row` is the row at `at`,
/// where it does, and the sample before did not.
///
/// `test` returns its answer and a margin, a number that crosses zero near where the answer
/// changes. The margin steers the search, regula falsi with a bisection fallback, and the answer
/// alone moves its ends, so the search ends on the exact picosecond the answer changes.
///
/// After a restart, `edge`, the row at `from` holds the state before the edge, so the search
/// starts from a row solved 1 ps after it. When that row already reads `want`, the edge
/// changed it, and the answer is `from`, the edge itself.
pub(super) fn cross(
    rows: &mut dyn StepRows,
    flips: &mut Flips,
    at: Time,
    row: &[Finite],
    edge: bool,
    want: bool,
    mut test: impl FnMut(Time, &[Finite]) -> (bool, f64),
) -> Time {
    let from = rows.start();
    debug_assert!(from < at, "a step from {from:?} to {at:?}");
    let start = from.as_ps();
    let solved = flips.0 < SOLVED_CROSSINGS;
    flips.0 = flips.0.saturating_add(1);
    if edge && (!solved || at.as_ps() - start == 1) {
        return from;
    }
    let (_, f_at) = test(at, row);
    if !solved {
        let (_, f_from) = test(from, rows.start_row());
        return Time::from_ps(start + secant(at.as_ps() - start, f_from, f_at));
    }
    let (mut lo, mut f_lo) = if edge {
        let first = Time::from_ps(start + 1);
        match rows.row(first).map(|row| test(first, row)) {
            Some((true, _)) if want => return from,
            Some((false, _)) if !want => return from,
            Some((_, margin)) => (start + 1, margin),
            None => (start, f64::NAN),
        }
    } else {
        (start, test(from, rows.start_row()).1)
    };
    let (mut hi, mut f_hi) = (at.as_ps(), f_at);
    // Which end moved last, `true` for `hi`, and how many times in a row.
    let mut run: Option<(bool, u32)> = None;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        let guess = match run {
            Some((_, moves)) if moves >= 3 => mid,
            _ => falsi(lo, hi, f_lo, f_hi).unwrap_or(mid),
        };
        let (probe, (answer, margin)) = match rows
            .row(Time::from_ps(guess))
            .map(|row| test(Time::from_ps(guess), row))
        {
            Some(read) => (guess, read),
            None if guess != mid => match rows
                .row(Time::from_ps(mid))
                .map(|row| test(Time::from_ps(mid), row))
            {
                Some(read) => (mid, read),
                None => break,
            },
            None => break,
        };
        let moved_hi = answer == want;
        if moved_hi {
            hi = probe;
            f_hi = margin;
        } else {
            lo = probe;
            f_lo = margin;
        }
        let moves = match run {
            Some((last, moves)) if last == moved_hi => moves + 1,
            _ => 1,
        };
        // Illinois: an end left in place twice weighs half, so both ends close in.
        if moves >= 2 {
            if moved_hi {
                f_lo *= 0.5;
            } else {
                f_hi *= 0.5;
            }
        }
        run = Some((moved_hi, moves));
    }
    Time::from_ps(hi)
}

/// Regula falsi's guess strictly inside `(lo, hi)`, or `None` when the margins do not straddle
/// zero.
fn falsi(lo: u64, hi: u64, f_lo: f64, f_hi: f64) -> Option<u64> {
    if !(f_lo.is_finite() && f_hi.is_finite()) || f_lo * f_hi >= 0.0 {
        return None;
    }
    let width = hi - lo;
    let offset = libm::round(width as f64 * f_lo / (f_lo - f_hi));
    Some(lo + (offset as u64).clamp(1, width - 1))
}

/// The secant's crossing in `(0, width]` between margin `f_from` at 0 and `f_at` at `width`, or
/// `width` when they do not straddle zero.
fn secant(width: u64, f_from: f64, f_at: f64) -> u64 {
    if !(f_from.is_finite() && f_at.is_finite()) || f_from * f_at >= 0.0 {
        return width;
    }
    let offset = libm::ceil(width as f64 * f_from / (f_from - f_at));
    (offset as u64).clamp(1, width)
}

/// The first `t` in `1..=span` where `reads`, which holds at `span`, not at 0, and turns once
/// between. The search widens out from `guess` and then halves.
pub(super) fn first_of(span: u64, guess: Option<u64>, reads: impl Fn(u64) -> bool) -> u64 {
    let (mut lo, mut hi) = (0, span);
    if let Some(guess) = guess.filter(|guess| (1..span).contains(guess)) {
        let mut reach = 1;
        if reads(guess) {
            hi = guess;
            while hi - lo > 1 {
                let probe = hi.saturating_sub(reach).max(lo + 1);
                if !reads(probe) {
                    lo = probe;
                    break;
                }
                hi = probe;
                reach *= 2;
            }
        } else {
            lo = guess;
            while hi - lo > 1 {
                let probe = (lo + reach).min(hi - 1);
                if reads(probe) {
                    hi = probe;
                    break;
                }
                lo = probe;
                reach *= 2;
            }
        }
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if reads(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// Where `exceeds_rounded(x, limit)` turns true as `x` rises, near enough to steer a search,
/// for `limit` rounded to 3 significant digits.
pub(super) fn rounded_up(limit: f64) -> f64 {
    if limit > 0.0 {
        limit + 0.5 * libm::pow(10.0, libm::floor(libm::log10(limit)) - 2.0)
    } else {
        limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step whose rows are `f` of their time in ps.
    struct Curve<F> {
        from: Time,
        from_row: Vec<Finite>,
        f: F,
        /// Probes whose solve fails, by their index.
        fails: Vec<usize>,
        probes: Vec<u64>,
        row: Vec<Finite>,
    }

    impl<F: Fn(u64) -> f64> Curve<F> {
        fn new(from: u64, f: F) -> Self {
            Curve {
                from: Time::from_ps(from),
                from_row: vec![finite(f(from))],
                f,
                fails: Vec::new(),
                probes: Vec::new(),
                row: vec![finite(0.0)],
            }
        }

        fn cross(&mut self, flips: &mut Flips, to: u64, edge: bool, test: fn(f64) -> bool) -> u64 {
            let row = vec![finite((self.f)(to))];
            let want = test(row[0].get());
            cross(
                self,
                flips,
                Time::from_ps(to),
                &row,
                edge,
                want,
                |_, row| {
                    let x = row[0].get();
                    (test(x), x)
                },
            )
            .as_ps()
        }
    }

    impl<F: Fn(u64) -> f64> StepRows for Curve<F> {
        fn start(&self) -> Time {
            self.from
        }

        fn start_row(&self) -> &[Finite] {
            &self.from_row
        }

        fn row(&mut self, at: Time) -> Option<&[Finite]> {
            assert!(self.from < at, "a probe at {at:?} before the step");
            let k = self.probes.len();
            self.probes.push(at.as_ps());
            if self.fails.contains(&k) {
                return None;
            }
            self.row[0] = finite((self.f)(at.as_ps()));
            Some(&self.row)
        }
    }

    fn finite(x: f64) -> Finite {
        Finite::new(x).unwrap()
    }

    /// The first ps in `(from, to]` where `test` of `f` holds, by trying each.
    fn first(from: u64, to: u64, f: impl Fn(u64) -> f64, test: fn(f64) -> bool) -> u64 {
        (from + 1..=to).find(|&t| test(f(t))).unwrap()
    }

    #[test]
    fn a_linear_crossing_lands_on_its_picosecond_in_two_solves() {
        let f = |t: u64| 3.0 * t as f64 / 1e6 - 1.345_678;
        let test: fn(f64) -> bool = |x| x > 0.0;
        let mut curve = Curve::new(0, f);
        let got = curve.cross(&mut Flips::default(), 1_000_000, false, test);
        assert_eq!(got, first(0, 1_000_000, f, test));
        assert!(curve.probes.len() <= 2, "{:?}", curve.probes);
    }

    #[test]
    fn a_curved_crossing_lands_on_its_picosecond() {
        // An RC discharge from 3.3 V falling under 1.71 V, as a supply cut is.
        let decay = |t: u64| 1.71 - 3.3 * libm::exp(-(t as f64) / 500_000.0);
        let test: fn(f64) -> bool = |x| x > 0.0;
        let mut curve = Curve::new(0, decay);
        let got = curve.cross(&mut Flips::default(), 2_000_000, false, test);
        assert_eq!(got, first(0, 2_000_000, decay, test));
        assert!(curve.probes.len() <= 8, "{:?}", curve.probes);

        // A steep power curve that regula falsi alone creeps along.
        let steep = |t: u64| libm::pow(t as f64 / 1e6, 40.0) - 0.5;
        let mut curve = Curve::new(0, steep);
        let got = curve.cross(&mut Flips::default(), 1_000_000, false, test);
        assert_eq!(got, first(0, 1_000_000, steep, test));
        assert!(curve.probes.len() <= 30, "{:?}", curve.probes);
    }

    #[test]
    fn a_falling_crossing_lands_on_its_picosecond() {
        let f = |t: u64| 2.0 - t as f64 / 1e5;
        let test: fn(f64) -> bool = |x| x > 0.7;
        let mut curve = Curve::new(3_000, f);
        let row = vec![finite(f(400_000))];
        let got = cross(
            &mut curve,
            &mut Flips::default(),
            Time::from_ps(400_000),
            &row,
            false,
            false,
            |_, row| (test(row[0].get()), row[0].get() - 0.7),
        );
        assert_eq!(got.as_ps(), first(3_000, 400_000, f, |x| x <= 0.7));
    }

    #[test]
    fn after_a_restart_the_search_starts_from_a_row_solved_1_ps_after_the_edge() {
        let (t0, t1) = (5_000_000, 6_000_000);
        let test: fn(f64) -> bool = |x| x > 2.5;

        // The edge itself changes the answer: the row 1 ps after it already reads it.
        let jump = |t: u64| if t > t0 { 5.0 } else { 0.0 };
        let mut curve = Curve::new(t0, jump);
        assert_eq!(curve.cross(&mut Flips::default(), t1, true, test), t0);
        assert_eq!(curve.probes, [t0 + 1]);

        // A ramp that starts at the edge. The row at `t0`, before the edge, reads 999 and is
        // never read.
        let ramp = |t: u64| {
            let dt = t.saturating_sub(t0) as f64 / 1e6;
            10.0 * dt * dt
        };
        let mut curve = Curve::new(t0, ramp);
        curve.from_row = vec![finite(999.0)];
        let got = curve.cross(&mut Flips::default(), t1, true, test);
        assert_eq!(got, first(t0, t1, ramp, test));
        assert_eq!(curve.probes[0], t0 + 1);
    }

    #[test]
    fn a_failed_solve_falls_back_to_the_midpoint() {
        let f = |t: u64| t as f64 / 1000.0 - 2.5;
        let test: fn(f64) -> bool = |x| x > 0.0;
        let mut curve = Curve::new(0, f);
        curve.fails = vec![0];
        let got = curve.cross(&mut Flips::default(), 10_000, false, test);
        assert_eq!(got, 2_501);
        assert_eq!(curve.probes[1], 5_000);
    }

    #[test]
    fn past_its_solved_crossings_a_rating_takes_the_secant_with_no_solve() {
        let f = |t: u64| t as f64 / 1000.0 - 2.5;
        let test: fn(f64) -> bool = |x| x > 0.0;
        let mut flips = Flips::default();
        for _ in 0..SOLVED_CROSSINGS {
            let mut curve = Curve::new(1_000, f);
            assert_eq!(curve.cross(&mut flips, 4_000, false, test), 2_501);
            assert!(!curve.probes.is_empty());
        }
        let mut curve = Curve::new(1_000, f);
        assert_eq!(curve.cross(&mut flips, 4_000, false, test), 2_500);
        assert!(curve.probes.is_empty());
        let mut curve = Curve::new(1_000, f);
        assert_eq!(curve.cross(&mut flips, 4_000, true, test), 1_000);
        assert!(curve.probes.is_empty());
    }

    #[test]
    fn first_of_finds_the_turn_from_any_guess() {
        let turn = 123_457;
        for guess in [
            None,
            Some(1),
            Some(turn - 1),
            Some(turn),
            Some(turn + 5),
            Some(999_999),
        ] {
            assert_eq!(first_of(1_000_000, guess, |t| t >= turn), turn, "{guess:?}");
        }
        assert_eq!(first_of(1, None, |_| true), 1);
        assert_eq!(
            first_of(1_000_000, Some(500), |t| t >= 1_000_000),
            1_000_000
        );
    }

    #[test]
    fn rounded_up_is_where_a_rounded_comparison_turns() {
        use crate::diagnostic::{exceeds_rounded, significant};
        for limit in [0.02, 1.71, 3.3, 9.99, 40e-3, 125.0] {
            let rounded = significant(limit);
            let edge = rounded_up(rounded);
            assert!(exceeds_rounded(edge * (1.0 + 1e-9), rounded), "{limit}");
            assert!(!exceeds_rounded(edge * (1.0 - 1e-9), rounded), "{limit}");
        }
    }
}
