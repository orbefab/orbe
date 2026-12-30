//! The step policy. Pure, like the ladder: each function sees one outcome and
//! names the next plan.
//!
//! A segment starts at t = 0 and at every restart solve. Its first step is `EDGE_STEP`, or
//! after a chip's or a core's edge the step its stores allow, from their slopes and the jump
//! the edge gave them, when that is longer. From then on the local truncation error sets it. An
//! accepted step grows by `0.9 * ratio^(-1/(p+1))`, at most what order p allows, and a rejected
//! one shrinks by the same rule, between 0.25 and 0.9. p is the order of the step's formula, 1
//! for backward Euler. After it the next order is the one from 2 to one more than the last that
//! allows the longest step. A store that rings holds orders 3 and 4 to the part of its turn at
//! which they do not feed it.

use orbe_model::Time;

use crate::lte::{Error, MAX_ORDER, MOST_GROWTH, MOST_TURN, Reach};
use crate::netlist::Transient;

/// The first step of a segment, in ps. It must equal `Transient::MIN_MAX_STEP_PS`.
pub(crate) const EDGE_STEP: u64 = 1_000;

const _: () = assert!(EDGE_STEP == Transient::MIN_MAX_STEP_PS);

const SAFETY: f64 = 0.9;
const MOST_SHRINK: f64 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The step wanted before it is cut to the next breakpoint. 1 to `max_step`.
    pub(crate) h: u64,
    /// The order of the formula it is wanted for.
    pub(crate) order: usize,
}

impl Plan {
    pub(crate) const RESTART: Plan = Plan {
        h: EDGE_STEP,
        order: 1,
    };

    /// After an accepted step of `tried` ps with `error`: the longest step an order allows, at the
    /// lowest order of any tie. After backward Euler that is order 2, with the growth backward
    /// Euler's own error gives. A ratio of 0 grows by the most the order may. A factor over 1
    /// that rounds to no growth grows by 1 ps when the error predicted at that step is within
    /// the tolerance, so a step can leave the 1 ps floor without being rejected. Capped at
    /// `max_step`.
    ///
    /// `reach` is what an order would make of the step, `None` for one the step may not leave
    /// for. It is asked from order 2 up, and not where a lower order already allows the most
    /// that order may.
    pub(crate) fn accepted(
        tried: u64,
        error: &Error,
        reach: impl Fn(usize) -> Option<Reach>,
        max_step: u64,
    ) -> Plan {
        let grown = |order: usize, reach: Reach| {
            let factor = factor(reach.ratio, order).min(MOST_TURN[order] / reach.turn);
            let h = scaled(tried, factor.min(MOST_GROWTH[order]));
            // `factor / SAFETY` is the growth that predicts the error right at the tolerance.
            let h = match factor > 1.0 && (tried + 1) as f64 <= tried as f64 * factor / SAFETY {
                true => h.max(tried + 1),
                false => h,
            };
            h.min(max_step)
        };
        let most = |order: usize| {
            let h = scaled(tried, MOST_GROWTH[order]).max(tried + 1);
            h.min(max_step)
        };
        let mut longest = Plan { h: 0, order: 2 };
        for order in 2..=MAX_ORDER {
            if longest.h >= most(order) {
                continue;
            }
            let h = reach(order).map_or(0, |reach| grown(order, reach));
            if h > longest.h {
                longest = Plan { h, order };
            }
        }
        if longest.h == 0 {
            let own = Reach {
                ratio: error.ratio,
                turn: 0.0,
            };
            longest.h = grown(error.order, own);
        }
        longest
    }

    /// The first step of a segment a chip's or a core's edge starts, from `estimate` ps, the
    /// step its stores allow, as `Stores::restart_step` says. At least `EDGE_STEP`: a
    /// rejection shrinks a step by up to 4 and an accepted step grows by at most 2, so a
    /// first step too long costs fewer solves than one too short. At most `max_step`.
    pub(crate) fn driven(estimate: u64, max_step: u64) -> Plan {
        Plan {
            h: estimate.clamp(EDGE_STEP, max_step),
            order: 1,
        }
    }

    /// Whether an accepted step whose error was `ratio` of its tolerance grows the next by the
    /// most it may, so that the growth cap and not the error sets it.
    pub(crate) fn grows_at_cap(ratio: f64, order: usize) -> bool {
        factor(ratio, order) >= MOST_GROWTH[order]
    }

    /// After a step of `tried` ps whose error was `ratio` of its tolerance, over 1.
    pub(crate) fn rejected(tried: u64, ratio: f64, order: usize) -> Plan {
        let factor = factor(ratio, order).clamp(MOST_SHRINK, SAFETY);
        Plan {
            h: scaled(tried, factor),
            order,
        }
    }

    /// After Newton stalled on a step of `tried` ps: half of it, at the same order.
    /// `None` when `tried` was 1 ps.
    pub(crate) fn halve(self, tried: u64) -> Option<Plan> {
        let h = tried / 2;
        (tried > 1).then_some(Plan { h, ..self })
    }

    /// The step to take from `now`. `next` is the next breakpoint, after `now`.
    pub(crate) fn clip(self, now: Time, next: Time) -> u64 {
        self.h.min(next.as_ps() - now.as_ps())
    }
}

/// `SAFETY * ratio^(-1/(p+1))`, `p` being `order`. Infinite at a ratio of 0.
fn factor(ratio: f64, order: usize) -> f64 {
    let root = match order {
        1 => ratio.sqrt(),
        2 => libm::cbrt(ratio),
        3 => ratio.sqrt().sqrt(),
        _ => libm::pow(ratio, 1.0 / (order + 1) as f64),
    };
    SAFETY / root
}

/// `tried * factor`, floored to whole picoseconds, at least 1.
fn scaled(tried: u64, factor: f64) -> u64 {
    ((tried as f64 * factor) as u64).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: u64 = 20_000_000;

    /// The next step after one of `tried` ps whose error is known at its own order alone.
    fn accepted(tried: u64, ratio: f64, order: usize, max_step: u64) -> Plan {
        let error = Error {
            ratio,
            worst: None,
            order,
        };
        Plan::accepted(tried, &error, |_| None, max_step)
    }

    #[test]
    fn no_error_doubles_up_to_max_step() {
        let mut h = EDGE_STEP;
        let mut steps = vec![h];
        while h < MAX {
            h = accepted(h, 0.0, 2, MAX).h;
            steps.push(h);
        }
        assert_eq!(steps.len(), 16, "{steps:?}");
        assert_eq!(steps[14], 16_384_000);
        assert_eq!(steps[15], MAX);
        assert_eq!(accepted(MAX, 0.0, 1, MAX).h, MAX);
    }

    #[test]
    fn an_accepted_step_grows_by_the_root_of_its_order() {
        // 0.9 / sqrt(0.36) = 1.5, and 0.9 / cbrt(0.125) = 1.8.
        assert_eq!(accepted(1_000, 0.36, 1, MAX).h, 1_500);
        assert_eq!(accepted(1_000, 0.125, 2, MAX).h, 1_800);
        // A step right at its tolerance shrinks by the safety factor.
        assert_eq!(accepted(1_000, 1.0, 2, MAX).h, 900);
    }

    #[test]
    fn the_next_order_is_the_one_that_allows_the_longest_step() {
        let plan = |order: usize, ratios: [f64; 3]| {
            let error = Error {
                ratio: ratios[order - 2],
                worst: None,
                order,
            };
            let reach = |order: usize| {
                let ratio = ratios[order - 2];
                Some(Reach { ratio, turn: 0.0 })
            };
            Plan::accepted(1_000, &error, reach, MAX)
        };
        // 0.9 / 0.5^(1/4) is about 1.07, and 0.9 / 0.5^(1/5) about 1.03.
        assert_eq!(plan(2, [1.0, 0.5, 0.5]), Plan { h: 1_070, order: 3 });
        assert_eq!(plan(3, [1.0, 1.0, 0.5]), Plan { h: 1_033, order: 4 });
        // No error grows order 2 the most, and a tie takes the lowest.
        assert_eq!(plan(4, [0.0; 3]), Plan { h: 2_000, order: 2 });
        assert_eq!(plan(4, [1.0; 3]), Plan { h: 900, order: 2 });
        // Backward Euler gives way to order 2 whatever its error.
        assert_eq!(accepted(1_000, 0.81, 1, MAX), Plan { h: 1_000, order: 2 });
    }

    /// Order 2 may double a step, order 3 grow it by half and order 4 by a quarter.
    #[test]
    fn an_order_is_not_weighed_where_a_lower_one_allows_all_it_may() {
        let asked = |second: f64, tried: u64, max_step: u64| {
            let error = Error {
                ratio: second,
                worst: None,
                order: 4,
            };
            let asked = std::cell::RefCell::new(Vec::new());
            let reach = |order: usize| {
                asked.borrow_mut().push(order);
                Some(Reach {
                    ratio: second,
                    turn: 0.0,
                })
            };
            Plan::accepted(tried, &error, reach, max_step);
            asked.into_inner()
        };
        assert_eq!(asked(0.0, 1_000, MAX), [2]);
        assert_eq!(asked(0.5, MAX, MAX), [2]);
        assert_eq!(asked(0.5, MAX - 1, MAX), [2]);
        // 0.9 / cbrt(0.3) is about 1.34, more than order 4 may grow.
        assert_eq!(asked(0.3, 1_000, MAX), [2, 3]);
        assert_eq!(asked(1.0, 1_000, MAX), [2, 3, 4]);
    }

    /// Order 4 may turn a ring by 0.2 rad a step and order 2 by any angle.
    #[test]
    fn a_ring_holds_the_higher_orders_to_their_turn() {
        let plan = |ratio: f64, turn: f64| {
            let error = Error {
                ratio,
                worst: None,
                order: 4,
            };
            let reach = |order: usize| match order {
                2 => Some(Reach {
                    ratio: 8.0 * ratio,
                    turn: 0.0,
                }),
                4 => Some(Reach { ratio, turn }),
                _ => None,
            };
            Plan::accepted(1_000, &error, reach, MAX)
        };
        assert_eq!(plan(0.5, 0.0).order, 4);
        // Four fifths of the step, and still longer than order 2 allows.
        let held = plan(0.5, 0.25);
        assert_eq!(held, Plan { h: 800, order: 4 });
        assert_eq!(plan(0.5, 0.5), Plan { h: 566, order: 2 });
        // A ring under the tolerance leaves the step to order 2, which damps it.
        assert_eq!(plan(1e-6, 0.2), Plan { h: 2_000, order: 2 });
    }

    #[test]
    fn a_step_grows_at_its_cap_while_its_error_is_far_under_its_tolerance() {
        // 0.9 / cbrt(0.09) is just over 2, and 0.9 / sqrt(0.2) just over 2.
        assert!(Plan::grows_at_cap(0.09, 2));
        assert!(!Plan::grows_at_cap(0.1, 2));
        assert!(Plan::grows_at_cap(0.2, 1));
        assert!(!Plan::grows_at_cap(0.21, 1));
        assert!(Plan::grows_at_cap(0.0, 2));
    }

    #[test]
    fn an_accepted_step_that_may_grow_grows_by_at_least_one_picosecond() {
        // 0.9 / cbrt(0.7) is about 1.01, and 11 ps predicts 0.7 * 1.1^3, about 0.93.
        assert_eq!(accepted(10, 0.7, 2, MAX).h, 11);
        // 0.9 / cbrt(0.1) is about 1.94, and 2 ps predicts 0.1 * 8 = 0.8.
        assert_eq!(accepted(1, 0.1, 2, MAX).h, 2);
        // 0.9 / sqrt(0.9) is under 1, so the step shrinks.
        assert_eq!(accepted(10, 0.9, 1, MAX).h, 9);
        assert_eq!(accepted(1, 1.0, 1, MAX).h, 1);
    }

    /// 1 ps more is 2 times a 1 ps step and 1.5 times a 2 ps one, so the error it predicts is
    /// 8 and 3.4 times the last on BDF2. Taken over the tolerance it would be rejected.
    #[test]
    fn a_picosecond_more_waits_until_its_predicted_error_fits() {
        // 0.9 / cbrt(0.5) is about 1.13, but 2 ps predicts 4 and 3 ps from 2 ps 1.7.
        assert_eq!(accepted(1, 0.5, 2, MAX).h, 1);
        assert_eq!(accepted(2, 0.5, 2, MAX).h, 2);
        // 3 ps from 2 ps predicts 0.25 * 3.4, about 0.84.
        assert_eq!(accepted(2, 0.25, 2, MAX).h, 3);
        // Backward Euler: 2 ps from 1 ps predicts 0.3 * 4 = 1.2, and 0.2 * 4 = 0.8.
        assert_eq!(accepted(1, 0.3, 1, MAX).h, 1);
        assert_eq!(accepted(1, 0.2, 1, MAX).h, 2);
    }

    #[test]
    fn a_rejected_step_shrinks_between_a_quarter_and_nine_tenths() {
        // 0.9 / sqrt(4) = 0.45.
        assert_eq!(Plan::rejected(1_000, 4.0, 1).h, 450);
        assert_eq!(Plan::rejected(1_000, 1e12, 2).h, 250);
        assert_eq!(Plan::rejected(1_000, 1.0 + 1e-12, 2).h, 899);
        assert_eq!(Plan::rejected(3, 1e12, 1).h, 1);
    }

    #[test]
    fn a_driven_edge_s_first_step_is_its_estimate_from_1_ns_to_max_step() {
        assert_eq!(Plan::driven(1, MAX).h, EDGE_STEP);
        assert_eq!(Plan::driven(250_000, MAX).h, 250_000);
        assert_eq!(Plan::driven(u64::MAX, MAX).h, MAX);
    }

    #[test]
    fn halving_stops_at_one_picosecond() {
        let plan = Plan { h: 3, order: 3 };
        assert_eq!(plan.halve(3), Some(Plan { h: 1, order: 3 }));
        assert_eq!(plan.halve(1), None);
        let mut tried = EDGE_STEP;
        let mut attempts = 1;
        while let Some(plan) = plan.halve(tried) {
            tried = plan.h;
            attempts += 1;
        }
        assert_eq!((tried, attempts), (1, 10));
    }
}
