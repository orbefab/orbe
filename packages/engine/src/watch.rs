//! Watches: the levels chips read from the solution. A chip declares its watches, and the
//! loop owns them. It evaluates them after every accepted step, locates a flip to the
//! picosecond, and hands the levels to the chips at that time, so a chip never sees a step.

use std::ops::Range;

use orbe_model::Time;

use crate::mna::{Node, Solution};
use crate::netlist::NetId;
use crate::newton::{Converged, Failure};
use crate::ratings::least_quiet_supply;

/// Volt. Margin inside a part's supply levels so a rail exactly at one reads as at it, and 1-ULP
/// solver rounding does not move it across.
pub(crate) const SUPPLY_BOUND_INSIDE_V: f64 = 1e-6;

/// `Σ coefficient * V(node) - offset`. Linear in the solution.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Signal {
    pub(crate) terms: Vec<(Node, f64)>,
    pub(crate) offset: f64,
}

impl Signal {
    pub(crate) fn at(&self, x: &Solution) -> f64 {
        let sum: f64 = self
            .terms
            .iter()
            .map(|&(node, coefficient)| coefficient * x.node(node))
            .sum();
        sum - self.offset
    }
}

/// A level a chip reads. Low turns high when `rise` is above 0, and high turns low when
/// `fall` is at or below 0. Equal forms make a plain comparator.
///
/// A level turns only where both forms agree on the new one: low turns high when both are
/// above 0, and high turns low when both are at or below 0. Where `rise` sits at or below
/// `fall`, as hysteresis puts it, that is the rule above. Where a solution puts `rise` above
/// `fall`, the band is inside out and the level holds. A pad's thresholds are fractions of its
/// chip's supply, so a dead rail a few nanovolts under the chip's ground turns its band inside
/// out. Read with one form, its pads would flip at every read of the same solution.
///
/// A `gate` at or below 0 holds the level low, whatever the forms read: an input whose chip
/// has no supply reads nothing. While the gate is above 0 the forms alone decide.
///
/// An input whose `rise` and `fall` are where a typical part switches, inside the sheet's
/// guaranteed band, carries that band in `guaranteed`. While nothing but leakage holds its net,
/// it reads against the band instead, so a floating input keeps the level it has, as it did
/// before it had a typical part, and does not flip on a few microvolts at the typical point.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Watch {
    pub(crate) rise: Signal,
    pub(crate) fall: Signal,
    pub(crate) gate: Option<Signal>,
    pub(crate) guaranteed: Option<Box<Guaranteed>>,
}

/// The sheet's guaranteed `VIH` as `rise` and `VIL` as `fall`, of an input that switches at a
/// typical part's points, and the net it reads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Guaranteed {
    pub(crate) rise: Signal,
    pub(crate) fall: Signal,
    pub(crate) net: NetId,
}

impl Guaranteed {
    /// The guaranteed band of `threshold` on `net`, when `threshold` also gives where a typical
    /// part switches, and `None` otherwise. `forms(low, high)` gives the `rise` and `fall` forms
    /// for a `VIL` and a `VIH`, the way the input's own switch points take them.
    pub(crate) fn of(
        threshold: &crate::netlist::Threshold,
        net: NetId,
        forms: impl FnOnce(f64, f64) -> (Signal, Signal),
    ) -> Option<Box<Guaranteed>> {
        let (low, high) = threshold.guaranteed()?;
        let (rise, fall) = forms(low, high);
        Some(Box::new(Guaranteed { rise, fall, net }))
    }
}

/// Which watches read against their guaranteed band, because only leakage holds their net.
/// Empty when none do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Undriven(pub(crate) Vec<bool>);

impl Undriven {
    /// No watch reads against its guaranteed band.
    pub(crate) const NONE: &Undriven = &Undriven(Vec::new());

    fn of(&self, k: usize) -> bool {
        self.0.get(k).copied().unwrap_or(false)
    }
}

impl Watch {
    pub(crate) fn comparator(signal: Signal) -> Watch {
        Watch {
            rise: signal.clone(),
            fall: signal,
            gate: None,
            guaranteed: None,
        }
    }

    /// A part's supply: high once `V(vcc) - V(gnd)` rises to where a part of least supply `min`
    /// starts, which is [`least_quiet_supply`], and low once it falls below `release`. The band
    /// between keeps a part on while its own draw pulls the supply down. Each level sits
    /// [`SUPPLY_BOUND_INSIDE_V`] under its figure.
    pub(crate) fn supply(vcc: NetId, gnd: NetId, min: f64, release: f64) -> Watch {
        let start = least_quiet_supply(min);
        let release = release.min(start);
        let margin = SUPPLY_BOUND_INSIDE_V.min(0.25 * release);
        let at = |volts: f64| Signal {
            terms: vec![(Node::from(vcc), 1.0), (Node::from(gnd), -1.0)],
            offset: volts - margin,
        };
        Watch {
            rise: at(start),
            fall: at(release),
            gate: None,
            guaranteed: None,
        }
    }

    /// High while something holds `net` at a level, and low while nothing but leakage does.
    pub(crate) fn driven(net: NetId) -> Watch {
        let fixed = |value: f64| Signal {
            terms: Vec::new(),
            offset: -value,
        };
        Watch {
            guaranteed: Some(Box::new(Guaranteed {
                rise: fixed(-1.0),
                fall: fixed(-1.0),
                net,
            })),
            ..Watch::comparator(fixed(1.0))
        }
    }

    /// The value that decides the level next, from the level `high` in force: the level is
    /// high on `x` when it is above 0. From low it is the lower form, which is `rise` on an
    /// ordered band, and from high the higher, `fall` on an ordered band. A closed gate decides
    /// with its own value, at or below 0. An `undriven` input with a guaranteed band reads
    /// against that band.
    fn decider(&self, x: &Solution, high: bool, undriven: bool) -> f64 {
        if let Some(gate) = self.gate.as_ref().map(|gate| gate.at(x))
            && gate <= 0.0
        {
            return gate;
        }
        let (rise, fall) = match &self.guaranteed {
            Some(band) if undriven => (band.rise.at(x), band.fall.at(x)),
            _ => (self.rise.at(x), self.fall.at(x)),
        };
        if high { rise.max(fall) } else { rise.min(fall) }
    }

    fn level(&self, x: &Solution, prior: Option<bool>, undriven: bool) -> bool {
        self.decider(x, prior.unwrap_or(false), undriven) > 0.0
    }
}

/// Every watch of a circuit, chips in part order and each chip's in its own order.
pub(crate) struct Watches {
    watches: Vec<Watch>,
    by_chip: Vec<Range<usize>>,
}

/// One level per watch, in `Watches` order. `true` is high.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Levels(Vec<bool>);

impl Levels {
    pub(crate) fn of(&self, range: Range<usize>) -> &[bool] {
        &self.0[range]
    }

    /// These levels, except that each watch whose level differs between `before` and `after`
    /// takes its `after` level.
    pub(crate) fn with_flips(&self, before: &Levels, after: &Levels) -> Levels {
        Levels(
            self.0
                .iter()
                .zip(before.0.iter().zip(&after.0))
                .map(|(&own, (&before, &after))| if before == after { own } else { after })
                .collect(),
        )
    }
}

impl Watches {
    /// Each chip's watches, by chip slot.
    pub(crate) fn new(chips: Vec<Vec<Watch>>) -> Watches {
        let mut watches = Vec::new();
        let mut by_chip = Vec::with_capacity(chips.len());
        for chip in chips {
            let start = watches.len();
            watches.extend(chip);
            by_chip.push(start..watches.len());
        }
        Watches { watches, by_chip }
    }

    /// The levels on `x`. With no `prior`, at t = 0, every watch reads as from low. Each watch
    /// `undriven` names reads against its guaranteed band.
    pub(crate) fn levels(
        &self,
        x: &Solution,
        prior: Option<&Levels>,
        undriven: &Undriven,
    ) -> Levels {
        Levels(
            self.watches
                .iter()
                .enumerate()
                .map(|(k, watch)| watch.level(x, prior.map(|prior| prior.0[k]), undriven.of(k)))
                .collect(),
        )
    }

    /// Each watch with a guaranteed band, by its index, with the net it reads.
    pub(crate) fn guaranteed_nets(&self) -> impl Iterator<Item = (usize, NetId)> + '_ {
        self.watches
            .iter()
            .enumerate()
            .filter_map(|(k, watch)| Some((k, watch.guaranteed.as_ref()?.net)))
    }

    /// How many watches there are.
    pub(crate) fn len(&self) -> usize {
        self.watches.len()
    }

    /// The watches of chip `slot`.
    pub(crate) fn of(&self, slot: usize) -> Range<usize> {
        self.by_chip[slot].clone()
    }

    /// Each watch's deciding value on `x`, from the levels `before`.
    fn signals(&self, x: &Solution, before: &Levels, undriven: &Undriven) -> Vec<f64> {
        self.watches
            .iter()
            .zip(&before.0)
            .enumerate()
            .map(|(k, (watch, &high))| watch.decider(x, high, undriven.of(k)))
            .collect()
    }
}

/// Which end of the bracket a probe moved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Lo,
    Hi,
}

/// The first picosecond in `(from, to]` at which some level differs from `before`, or `margin`
/// is at or below 0, and the solve there. `to` is past. `solve(h, last)` re-solves one step of
/// `h` ps from the accepted point at `from` with the same method, so every probe is a step of the
/// same integrator. `last` says that a stall there ends the search. `margin` is how far a
/// solution is from moving a value a core holds between landings, as
/// [`orbe_model::Device::margin`] gives it.
///
/// Each probe is regula falsi on the flipped watches' deciding values and on `margin` once it
/// is at or below 0, the earliest estimate, rounded to the picosecond and kept inside the
/// bracket. After two moves of one end the next
/// probe bisects. It stops at a 1 ps bracket and returns the later end, the first solved time past
/// the threshold. A probe whose Newton stalls is replaced by the bisection point, and a stall
/// there is that probe's failure, at its time. `undriven` holds for the whole step, since a
/// drive or a contact changes only where a step starts.
pub(crate) fn locate(
    watches: &Watches,
    undriven: &Undriven,
    before: &Levels,
    margin: impl Fn(&Solution) -> f64,
    from: (Time, &Solution),
    to: (Time, Converged),
    mut solve: impl FnMut(u64, bool) -> Result<Converged, Failure>,
) -> Result<(Time, Converged), (Time, Failure)> {
    let start = from.0.as_ps();
    let (mut lo, mut hi) = (start, to.0.as_ps());
    let mut at_lo = watches.signals(from.1, before, undriven);
    let mut at_hi = watches.signals(&to.1.iterate.solution, before, undriven);
    let mut margin_lo = margin(from.1);
    let mut margin_hi = margin(&to.1.iterate.solution);
    let mut solved = to.1;
    let mut flipped = watches.levels(&solved.iterate.solution, Some(before), undriven);
    let mut moves: Option<(End, u32)> = None;
    let mut stalled = false;
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        let probe = match moves {
            _ if stalled => mid,
            Some((_, count)) if count >= 2 => mid,
            _ => falsi(
                (lo, hi),
                (&at_lo, &at_hi),
                (before, &flipped),
                (margin_lo, margin_hi),
            )
            .unwrap_or(mid),
        };
        let converged = match solve(probe - start, stalled || probe == mid) {
            Ok(converged) => converged,
            Err(Failure::Stalled(_)) if !stalled && probe != mid => {
                stalled = true;
                continue;
            }
            Err(failure) => return Err((Time::from_ps(probe), failure)),
        };
        stalled = false;
        let levels = watches.levels(&converged.iterate.solution, Some(before), undriven);
        let held = margin(&converged.iterate.solution);
        let end = if levels == *before && held > 0.0 {
            lo = probe;
            at_lo = watches.signals(&converged.iterate.solution, before, undriven);
            margin_lo = held;
            End::Lo
        } else {
            hi = probe;
            at_hi = watches.signals(&converged.iterate.solution, before, undriven);
            margin_hi = held;
            solved = converged;
            flipped = levels;
            End::Hi
        };
        moves = Some(match moves {
            Some((last, count)) if last == end => (end, count + 1),
            _ => (end, 1),
        });
    }
    Ok((Time::from_ps(hi), solved))
}

/// The earliest linear estimate of a flipped watch's crossing, or of `margin`'s crossing of 0
/// once it is at or below 0 at `hi`, rounded to the picosecond and strictly inside `(lo, hi)`.
/// `None` when nothing that crossed moved.
fn falsi(
    (lo, hi): (u64, u64),
    (at_lo, at_hi): (&[f64], &[f64]),
    (before, flipped): (&Levels, &Levels),
    (margin_lo, margin_hi): (f64, f64),
) -> Option<u64> {
    let width = (hi - lo) as f64;
    let watched = (0..at_lo.len())
        .filter(|&k| before.0[k] != flipped.0[k] && at_lo[k] != at_hi[k])
        .map(|k| (at_lo[k], at_hi[k]));
    let held = (margin_hi <= 0.0 && margin_lo > 0.0 && margin_lo.is_finite())
        .then_some((margin_lo, margin_hi));
    let estimate = watched
        .chain(held)
        .map(|(at_lo, at_hi)| width * at_lo / (at_lo - at_hi))
        .min_by(f64::total_cmp)?;
    let offset = (estimate.round() as u64).clamp(1, hi - lo - 1);
    Some(lo + offset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newton::{Iterate, Offender, Stall};

    fn above(threshold: f64) -> Watch {
        Watch::comparator(Signal {
            terms: vec![(Node::Row(0), 1.0)],
            offset: threshold,
        })
    }

    fn x(volts: f64) -> Solution {
        Solution::from(vec![volts])
    }

    #[test]
    fn a_comparator_is_high_only_strictly_above_its_threshold() {
        let watches = Watches::new(vec![vec![above(1.0)]]);
        assert_eq!(
            watches.levels(&x(1.0), None, Undriven::NONE),
            Levels(vec![false])
        );
        assert_eq!(
            watches.levels(&x(1.0 + 1e-12), None, Undriven::NONE),
            Levels(vec![true])
        );
        let high = Levels(vec![true]);
        assert_eq!(
            watches.levels(&x(1.0), Some(&high), Undriven::NONE),
            Levels(vec![false])
        );
    }

    #[test]
    fn hysteresis_keeps_the_level_between_the_two_forms() {
        let watch = Watch {
            rise: above(2.0).rise,
            fall: above(1.0).fall,
            gate: None,
            guaranteed: None,
        };
        let watches = Watches::new(vec![vec![watch]]);
        let (low, high) = (Levels(vec![false]), Levels(vec![true]));
        assert_eq!(watches.levels(&x(1.5), Some(&low), Undriven::NONE), low);
        assert_eq!(watches.levels(&x(1.5), Some(&high), Undriven::NONE), high);
        assert_eq!(watches.levels(&x(1.5), None, Undriven::NONE), low);
        assert_eq!(watches.levels(&x(2.5), Some(&low), Undriven::NONE), high);
        assert_eq!(watches.levels(&x(0.5), Some(&high), Undriven::NONE), low);
    }

    /// A pad's band on a dead rail: VCC at -6.2 nV and the pad at half of it, between the two
    /// thresholds, 0.52 and 0.42 of the supply, which the negative supply has swapped.
    #[test]
    fn a_band_turned_inside_out_holds_its_level() {
        let against = |fraction: f64| Signal {
            terms: vec![(Node::Row(0), 1.0), (Node::Row(1), -fraction)],
            offset: 0.0,
        };
        let watch = Watch {
            rise: against(0.52),
            fall: against(0.42),
            gate: None,
            guaranteed: None,
        };
        let watches = Watches::new(vec![vec![watch]]);
        let dead = Solution::from(vec![-3.1e-9, -6.2e-9]);
        let (low, high) = (Levels(vec![false]), Levels(vec![true]));
        assert_eq!(watches.levels(&dead, None, Undriven::NONE), low);
        assert_eq!(watches.levels(&dead, Some(&low), Undriven::NONE), low);
        assert_eq!(watches.levels(&dead, Some(&high), Undriven::NONE), high);
        // On a 5 V rail the same watch is an ordered band, read as before.
        let at = |pad: f64| Solution::from(vec![pad, 5.0]);
        assert_eq!(watches.levels(&at(2.5), Some(&low), Undriven::NONE), low);
        assert_eq!(watches.levels(&at(2.5), Some(&high), Undriven::NONE), high);
        assert_eq!(watches.levels(&at(2.7), Some(&low), Undriven::NONE), high);
        assert_eq!(watches.levels(&at(2.0), Some(&high), Undriven::NONE), low);
    }

    /// A pad gated on its chip's supply over 1.3 V reads low on any rail at or under it, a
    /// little under ground or a little over, from either level, and reads its band above it.
    #[test]
    fn a_closed_gate_reads_low() {
        let against = |fraction: f64| Signal {
            terms: vec![(Node::Row(0), 1.0), (Node::Row(1), -fraction)],
            offset: 0.0,
        };
        let watch = Watch {
            rise: against(0.52),
            fall: against(0.42),
            gate: Some(Signal {
                terms: vec![(Node::Row(1), 1.0)],
                offset: 1.3,
            }),
            guaranteed: None,
        };
        let watches = Watches::new(vec![vec![watch]]);
        let (low, high) = (Levels(vec![false]), Levels(vec![true]));
        let at = |pad: f64, vcc: f64| Solution::from(vec![pad, vcc]);
        for (pad, vcc) in [
            (-1.2e-11, -6.2e-9),
            (-1e-6, -1e-6),
            (0.0, 0.0),
            (1e-6, 1e-6),
            (1.3, 1.3),
        ] {
            for prior in [None, Some(&low), Some(&high)] {
                assert_eq!(
                    watches.levels(&at(pad, vcc), prior, Undriven::NONE),
                    low,
                    "{pad} V on {vcc} V"
                );
            }
        }
        assert_eq!(
            watches.levels(&at(1.4, 1.4), Some(&low), Undriven::NONE),
            high
        );
        assert_eq!(
            watches.levels(&at(2.5, 5.0), Some(&low), Undriven::NONE),
            low
        );
        assert_eq!(
            watches.levels(&at(2.5, 5.0), Some(&high), Undriven::NONE),
            high
        );
        assert_eq!(
            watches.levels(&at(2.7, 5.0), Some(&low), Undriven::NONE),
            high
        );
        assert_eq!(
            watches.levels(&at(2.0, 5.0), Some(&high), Undriven::NONE),
            low
        );
    }

    /// The watch reads what holds the net, whatever its voltage and the level before.
    #[test]
    fn a_driven_watch_reads_whether_anything_holds_its_net() {
        let watch = Watch::driven(NetId::GROUND);
        for volts in [0.0, 5.0] {
            let x = x(volts);
            for prior in [None, Some(false), Some(true)] {
                assert!(watch.level(&x, prior, false));
                assert!(!watch.level(&x, prior, true));
            }
        }
    }

    /// A typical part switching at 2.5 V inside a guaranteed 0.8 V to 3.5 V band. Undriven,
    /// a line at 2.6 V keeps the level it has, and reads past the band's edges only.
    #[test]
    fn an_undriven_input_reads_against_its_guaranteed_band() {
        let watch = Watch {
            guaranteed: Some(Box::new(Guaranteed {
                rise: above(3.5).rise,
                fall: above(0.8).fall,
                net: NetId::GROUND,
            })),
            ..above(2.5)
        };
        let watches = Watches::new(vec![vec![watch]]);
        let (low, high) = (Levels(vec![false]), Levels(vec![true]));
        let undriven = Undriven(vec![true]);
        assert_eq!(watches.levels(&x(2.6), None, Undriven::NONE), high);
        assert_eq!(watches.levels(&x(2.6), None, &undriven), low);
        assert_eq!(watches.levels(&x(2.6), Some(&low), &undriven), low);
        assert_eq!(watches.levels(&x(2.4), Some(&high), &undriven), high);
        assert_eq!(watches.levels(&x(3.6), Some(&low), &undriven), high);
        assert_eq!(watches.levels(&x(0.7), Some(&high), &undriven), low);
    }

    #[test]
    fn each_chip_owns_a_contiguous_range() {
        let watches = Watches::new(vec![vec![above(0.0), above(1.0)], vec![above(2.0)]]);
        assert_eq!(watches.of(0), 0..2);
        assert_eq!(watches.of(1), 2..3);
        let levels = watches.levels(&x(1.5), None, Undriven::NONE);
        assert_eq!(levels.of(watches.of(0)), [true, true]);
        assert_eq!(levels.of(watches.of(1)), [false]);
    }

    fn converged(volts: f64) -> Converged {
        Converged {
            iterate: Iterate {
                solution: x(volts),
                junctions: Vec::new(),
            },
            iterations: 1,
            moved: Vec::new(),
        }
    }

    /// `locate` over `(0, to]` on the waveform `v`, with every probe's time recorded. The
    /// probes counted in `stalls` stall.
    fn run(
        watches: &Watches,
        v: impl Fn(u64) -> f64,
        to: u64,
        stalls: &[usize],
    ) -> (Result<u64, u64>, Vec<u64>) {
        run_held(watches, |_: &Solution| f64::INFINITY, v, to, stalls)
    }

    /// [`run`], with `margin` as a held value's margin.
    fn run_held(
        watches: &Watches,
        margin: impl Fn(&Solution) -> f64,
        v: impl Fn(u64) -> f64,
        to: u64,
        stalls: &[usize],
    ) -> (Result<u64, u64>, Vec<u64>) {
        let before = watches.levels(&x(v(0)), None, Undriven::NONE);
        let mut probes = Vec::new();
        let found = locate(
            watches,
            Undriven::NONE,
            &before,
            margin,
            (Time::ZERO, &x(v(0))),
            (Time::from_ps(to), converged(v(to))),
            |h, last| {
                probes.push(h);
                if stalls.contains(&(probes.len() - 1)) {
                    // Only the midpoint that follows a stall is out of retries.
                    assert_eq!(last, probes.len() == 2);
                    return Err(Failure::Stalled(Stall {
                        iterations: 50,
                        offender: Offender::Row(0),
                    }));
                }
                Ok(converged(v(h)))
            },
        );
        let found = match found {
            Ok((at, solved)) => {
                assert_eq!(solved.iterate.solution, x(v(at.as_ps())));
                Ok(at.as_ps())
            }
            Err((at, _)) => Err(at.as_ps()),
        };
        (found, probes)
    }

    fn first_past(v: impl Fn(u64) -> f64, past: impl Fn(f64) -> bool) -> u64 {
        (0..).find(|&t| past(v(t))).unwrap()
    }

    #[test]
    fn a_rising_crossing_is_the_first_picosecond_past_its_threshold() {
        let v = |t: u64| {
            let x = t as f64 / 1000.0;
            x * x
        };
        let watches = Watches::new(vec![vec![above(2.0)]]);
        let (found, probes) = run(&watches, v, 10_000, &[]);
        assert_eq!(found, Ok(first_past(v, |v| v > 2.0)));
        assert_eq!(found, Ok(1415));
        // The chord from 0 is far off this curve, and it costs no more than bisection would.
        assert!(probes.len() <= 14, "{probes:?}");
    }

    #[test]
    fn a_nearly_straight_crossing_takes_few_probes() {
        // Bent by 1e-3 of its rise over the step, about as much as a 555 step bends.
        let v = |t: u64| {
            let x = t as f64 * 1e-6;
            1.0 + x + 1e-3 * (x * x)
        };
        let watches = Watches::new(vec![vec![above(1.0123456)]]);
        let (found, probes) = run(&watches, v, 1_000_000, &[]);
        assert_eq!(found, Ok(first_past(v, |v| v > 1.0123456)));
        assert!(probes.len() <= 4, "{probes:?}");
    }

    #[test]
    fn a_falling_crossing_is_the_first_picosecond_at_or_under_its_threshold() {
        let v = |t: u64| 5.0 * libm::exp(-(t as f64) / 3000.0);
        let watches = Watches::new(vec![vec![above(1.0)]]);
        let (found, _) = run(&watches, v, 20_000, &[]);
        assert_eq!(found, Ok(first_past(v, |v| v <= 1.0)));
    }

    #[test]
    fn the_earliest_of_two_flips_wins() {
        let v = |t: u64| t as f64 / 100.0;
        let watches = Watches::new(vec![vec![above(70.0)], vec![above(30.5)]]);
        let (found, _) = run(&watches, v, 10_000, &[]);
        assert_eq!(found, Ok(3051));
    }

    #[test]
    fn a_stuck_end_turns_to_bisection() {
        // Regula falsi on this curve keeps moving the early end by a picosecond or two.
        let v = |t: u64| libm::pow(t as f64 / 1e6, 40.0);
        let watches = Watches::new(vec![vec![above(0.5)]]);
        let (found, probes) = run(&watches, v, 1_000_000, &[]);
        assert_eq!(found, Ok(first_past(v, |v| v > 0.5)));
        // Bisection alone needs 20. A creeping regula falsi would need thousands.
        assert!(probes.len() <= 45, "{} probes", probes.len());
    }

    #[test]
    fn a_stalled_probe_is_replaced_by_the_bisection_point() {
        let v = |t: u64| t as f64 / 1000.0;
        let watches = Watches::new(vec![vec![above(2.5)]]);
        let (clean, probes) = run(&watches, v, 10_000, &[]);
        assert_eq!(clean, Ok(2501));
        let (found, retried) = run(&watches, v, 10_000, &[0]);
        assert_eq!(found, Ok(2501));
        assert_eq!(retried[..2], [probes[0], 5_000]);
        let (failed, _) = run(&watches, v, 10_000, &[0, 1]);
        assert_eq!(failed, Err(5_000));
    }

    /// A held value read at 2.0 that moves once the solution leaves it by 0.5%, on a falling
    /// RC curve, lands at the first picosecond 0.5% under 2.0, with no watch.
    #[test]
    fn a_held_value_lands_where_its_margin_reaches_zero() {
        let v = |t: u64| 2.0 * libm::exp(-(t as f64) / 1e6);
        let margin = |x: &Solution| 0.005 * 2.0 - (x.node(Node::Row(0)) - 2.0).abs();
        let watches = Watches::new(vec![vec![above(-1.0)]]);
        let (found, probes) = run_held(&watches, margin, v, 100_000, &[]);
        let first = first_past(v, |v| 0.01 - (v - 2.0).abs() <= 0.0);
        assert_eq!(found, Ok(first));
        assert!(probes.len() <= 6, "{probes:?}");
        // Either a watch's flip or the margin, whichever comes first.
        let watches = Watches::new(vec![vec![above(1.995)]]);
        let (found, _) = run_held(&watches, margin, v, 100_000, &[]);
        assert_eq!(found, Ok(first_past(v, |v| v <= 1.995)));
        // A margin already at 0 where the step starts lands 1 ps in.
        let (found, _) = run_held(&watches, |_: &Solution| 0.0, v, 100_000, &[]);
        assert_eq!(found, Ok(1));
    }

    #[test]
    fn the_located_point_does_not_flip_again() {
        // Rise above 2, fall at or under 1. Once located, the level holds between the two.
        let watch = Watch {
            rise: above(2.0).rise,
            fall: above(1.0).fall,
            gate: None,
            guaranteed: None,
        };
        let watches = Watches::new(vec![vec![watch]]);
        let v = |t: u64| if t < 5_000 { t as f64 / 1000.0 } else { 1.5 };
        let (found, _) = run(&watches, v, 4_000, &[]);
        let at = found.unwrap();
        let after = watches.levels(&x(v(at)), None, Undriven::NONE);
        assert_eq!(after, Levels(vec![true]));
        for t in [at, at + 1, 4_000, 9_000] {
            assert_eq!(
                watches.levels(&x(v(t)), Some(&after), Undriven::NONE),
                after,
                "{t}"
            );
        }
    }
}
