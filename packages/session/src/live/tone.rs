//! The frequency a listener would hear from a part whose reading is `"of": "hz"`.
//!
//! The promise, at every sample:
//!
//! - `hz` is 0, the note now playing, the note before it, or the last note before that played
//!   a full cycle at its pitch, within 0.5% of the timer frequency. No other pitch reads, but
//!   for a pin's first cycle and a note played again, below.
//! - A new note reads no later than the end of its first full cycle, rise to rise, that no
//!   interrupt moved, and from then on until it stops. A `tone()` start pulse is not a cycle.
//!   A drive whose high and low differ, such as narrow PWM, reads from the end of its second
//!   full cycle, the first that repeats the one before. A note within 8 us a cycle of the note
//!   before it on the same pin, with no rest between, reads from the end of its second full
//!   cycle at the latest, one cycle later than a note further away, as an interrupt can move
//!   one cycle that far.
//! - A pin's first cycle after it was still for longer than that cycle can begin part way
//!   through the timer's count, as `analogWrite` can, or with a start pulse cut short, as
//!   `tone()` can. Its own pitch may read until the pin's next full cycle ends, and no longer.
//! - When a pin's note is followed by cycles on another pin that do not count, as PWM's first
//!   two do not, and the first pin moves again, it may be playing that note again, as `tone()`
//!   at the same pitch does. Its note reads until the pin's edges show another, no longer than
//!   half a cycle of that note, or of the new one if that is shorter, and 0.5% and 8 us more.
//! - Once two cycles of a note count, an interrupt that delays an edge by up to 8 us does not
//!   move the reading.
//! - It reads 0 within 17 ms after the drive stops or the coil loses its swing. A steady PWM at
//!   any duty that sounds reads the PWM rate.
//!
//! Three cases do not keep this: glides of very short notes, when each note lasts one or two
//! cycles and each is within 8 us a cycle of the last, can show the note two back; a cycle
//! that spans two notes, 0.53% from the old note, can be taken as a new note and read a pitch
//! that matches neither; a same-pin note change with interrupt jitter can read a pitch
//! slightly off both notes for a few samples.
//!
//! How: a full cycle of a pin that can drive the coil counts when its high and low agree
//! within 0.5% of the cycle, as each cycle of `tone()` does, or when its high and low repeat
//! the cycle before, as each cycle of PWM does. A cycle that spans a note change has one half
//! of the old note or the new one and one of neither, so it counts only within 0.5% of one of
//! them. The cycles that count, in order, make notes. One within 0.5% of the note joins it, or
//! within 0.75 us, the jitter of the interrupt that toggles the pin, which is more than 0.5%
//! above 6.7 kHz. One further than 8 us from it starts a new note, and so does a pin's first
//! cycle, as the pin was still before it. One between those is held: an interrupt that delays
//! a rise lengthens the cycle before it and shortens the one after, so it starts a new note
//! when the next that counts agrees with it. It starts one at once when the cycle just before
//! it joined the note leaning the same way, at least half as far, or when it is shorter than
//! the note and the cycle before it is not longer, as it would be after a delayed rise. A
//! longer one that is the pin's latest full cycle starts one when the high after it is its own
//! half, nearer that than the note's, as the fall after a delayed rise comes early. A note of
//! one first cycle takes only a cycle within 0.5% of it and gives way to any other. A first
//! cycle followed by PWM's own, a full cycle within 2% of it whose high and low differ by more
//! than a tenth and that does not count yet, as after `analogWrite`, stops counting, unless it
//! is within 0.5% of that one. The reading is the median period of the note on the pin whose
//! cycle that counts ended last, and of an even count the mean of the middle two. A first cycle
//! that stopped counting after it reads 0.
//!
//! When another pin played full cycles after that one that do not count, and then a third pin
//! moved, the note on the pin that ended last is two notes back, and the reading is 0. When
//! that pin moved again instead, the note reads while each half-cycle since is the note's half
//! within 0.5% of the note and 8 us, and the first runs no longer than that. Then it reads 0
//! until a cycle that counts ends.
//!
//! A pin rests when it has not moved for 17 ms, longer than the half-cycle of 31 Hz, the
//! lowest note `tone()` plays on an Uno or Nano. When the pin with the latest cycle has
//! rested, the reading is 0, never an older note on another pin, and stays 0 when the pin
//! moves again until a cycle that counts ends on some pin. So `noTone()` or the end of
//! `tone(pin, f, ms)` reads 0 once 17 ms have passed with no edge.
//!
//! The coil must swing by 0.2 V from the start of that latest cycle to now, and within the
//! last 17 ms, so a coil whose supply is cut or whose circuit is open reads 0 within 17 ms of
//! its last swing, whatever the pins keep doing. A pin that has not rested moved within those
//! 17 ms, so a coil it still drives swings there. Play notes the coil on every step the engine
//! accepts, and keeps its average between notes too. Each pin edge lands a step, so a pulse of
//! any width moves it. A pitch above 20 kHz is not heard and reads 0.
//!
//! Earlier rules, a median per note, two agreeing cycles to start a note, a filter for pulses 4
//! times shorter than the half-cycles after them, a first cycle after a rest that never counts,
//! a note taken from the cycle before one that follows a counting cycle of another pitch, and a
//! 0.5% band with no allowance for jitter, each broke a case a random melody, `tone_cases` or
//! `tone_stress` finds.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use orbe_engine::Probe;
use orbe_engine::logic::{Change, Level as EngineLevel};
use orbe_engine::name::Quantity;
use orbe_scene::RefMap;

use crate::reply::Code;

/// Below this swing across the coil since the latest cycle began and within a rest, the coil
/// is not driven.
const EDGE_V: f64 = 0.2;
/// The pin has rested when it has not moved for this long.
const REST_PS: u64 = orbe_engine::passive::DRIVE_REST_PS;
/// A cycle's high and low, or two cycles' highs and lows, agree within this fraction of the
/// cycle.
const AGREE: f64 = 0.005;
/// A cycle that counts is the note's within this fraction of its period, the reading's
/// accuracy. A semitone is 6%.
const SAME_NOTE: f64 = 0.005;
/// How far an interrupt can move one cycle: the rise that ends it comes late by up to this, as
/// the interrupt that toggles the pin waits for another to return.
const INTERRUPT_PS: u64 = 8_000_000;
/// How far the latency of the interrupt that toggles a pin moves a cycle with nothing else
/// running, 12 cycles of a 16 MHz clock. Above 6.7 kHz it is more than [`SAME_NOTE`].
const JITTER_PS: u64 = 750_000;
/// Above this no one hears a pitch.
const AUDIBLE_HZ: f64 = 20_000.0;
/// Edges kept per pin, 16 ms of a 4 kHz note, where the latest cycle that counts is found.
const HISTORY: usize = 128;

#[derive(Clone, Copy, Debug)]
struct Flip {
    at: u64,
    high: bool,
}

/// One pin that can drive the coil, and its edges since it last rested.
#[derive(Clone, Debug)]
struct Track {
    signal: usize,
    flips: VecDeque<Flip>,
    /// When the latest cycle that counted before the pin last rested ended, or 0.
    lost: u64,
}

#[derive(Clone, Debug)]
struct Meter {
    path: String,
    reading: String,
    column: orbe_engine::name::Ref,
    tracks: Vec<Track>,
    /// The coil voltage at each probe, and its average since the probe before, back to the
    /// longest cycle a note can have.
    coil: VecDeque<(u64, f64, f64)>,
    /// The time and the coil voltage's integral at the last probe.
    area: Option<(u64, f64)>,
}

pub(super) struct Log {
    meters: Vec<Meter>,
}

fn rail(net: &str) -> bool {
    let tail = net.rsplit("__").next().unwrap_or(net);
    matches!(tail, "GND" | "5V" | "3V3" | "VCC" | "VIN")
}

fn bridges(refs: &RefMap) -> BTreeMap<String, Vec<String>> {
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for part in refs.parts.values() {
        for engine in &part.engine {
            if !matches!(
                engine.kind.as_str(),
                "resistor" | "npn" | "pnp" | "nmos" | "pmos"
            ) {
                continue;
            }
            let nets: Vec<&str> = engine.pins.values().map(String::as_str).collect();
            for &a in &nets {
                for &b in &nets {
                    if a != b && !rail(a) && !rail(b) {
                        adj.entry(a.to_string()).or_default().push(b.to_string());
                    }
                }
            }
        }
    }
    adj
}

fn reach(
    start: impl IntoIterator<Item = String>,
    adj: &BTreeMap<String, Vec<String>>,
) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    for net in start {
        if rail(&net) {
            continue;
        }
        if seen.insert(net.clone()) {
            queue.push_back(net);
        }
    }
    while let Some(net) = queue.pop_front() {
        for next in adj.get(&net).into_iter().flatten() {
            if seen.insert(next.clone()) {
                queue.push_back(next.clone());
            }
        }
    }
    seen
}

impl Log {
    pub(super) fn build(
        refs: &RefMap,
        reports: &BTreeMap<String, Vec<Quantity>>,
        signals: &BTreeMap<String, usize>,
    ) -> Log {
        let adj = bridges(refs);
        let mut meters = Vec::new();
        for (path, part) in &refs.parts {
            let Some(reading) = part
                .readings
                .iter()
                .find(|(_, reading)| reading.of == "hz")
                .map(|(name, _)| name.clone())
            else {
                continue;
            };
            let Ok(engine) = crate::target::one_engine(path, part, Code::NoReading) else {
                continue;
            };
            let reported = reports.get(&engine).map(Vec::as_slice).unwrap_or(&[]);
            if !reported.contains(&Quantity::V) {
                continue;
            }
            let start = part.pins.values().filter_map(|net| net.clone());
            let mut watched: Vec<usize> = reach(start, &adj)
                .iter()
                .filter_map(|net| signals.get(net).copied())
                .collect();
            watched.sort_unstable();
            watched.dedup();
            meters.push(Meter {
                path: path.clone(),
                reading,
                column: super::quantity(&engine, Quantity::V),
                tracks: watched.into_iter().map(Track::new).collect(),
                coil: VecDeque::new(),
                area: None,
            });
        }
        Log { meters }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.meters.is_empty()
    }

    pub(super) fn position(&self, path: &str) -> Option<usize> {
        self.meters.iter().position(|meter| meter.path == path)
    }

    /// The voltage across meter `index`'s part.
    pub(super) fn column(&self, index: usize) -> &orbe_engine::name::Ref {
        &self.meters[index].column
    }

    pub(super) fn reading(&self, index: usize) -> &str {
        &self.meters[index].reading
    }

    /// The coil voltage at `now_ps`, and its average since the last probe, from its integral.
    /// The average holds a pulse narrower than the time between probes.
    pub(super) fn note(&mut self, probe: &Probe, now_ps: u64) {
        for meter in &mut self.meters {
            let volts = probe.get(&meter.column).expect("a checked column").get();
            let slot = probe
                .refs()
                .iter()
                .position(|r| *r == meter.column)
                .expect("a checked column");
            let integral = probe.integrals()[slot];
            let mean = match meter.area {
                Some((at, before)) if at < now_ps => (integral - before) / (now_ps - at) as f64,
                _ => volts,
            };
            meter.area = Some((now_ps, integral));
            if meter.coil.back().is_some_and(|&(at, _, _)| at >= now_ps) {
                meter.coil.pop_back();
            }
            meter.coil.push_back((now_ps, volts, mean));
            // One sample older than the longest cycle stays, as the level that cycle began at.
            let oldest = now_ps.saturating_sub(2 * REST_PS);
            while meter.coil.get(1).is_some_and(|&(at, _, _)| at <= oldest) {
                meter.coil.pop_front();
            }
        }
    }

    /// Edges through `now_ps`. An edge at `now_ps` comes again in the next batch.
    pub(super) fn note_edges(&mut self, edges: &[Change], now_ps: u64) {
        for meter in &mut self.meters {
            for edge in edges {
                let at = edge.at.as_ps();
                if at > now_ps {
                    continue;
                }
                let Some(track) = meter.tracks.iter_mut().find(|t| t.signal == edge.signal) else {
                    continue;
                };
                track.push(Flip {
                    at,
                    high: edge.level == EngineLevel::High,
                });
            }
        }
    }

    pub(super) fn hz(&self, index: usize, now_ps: u64) -> f64 {
        let meter = &self.meters[index];
        let readings: Vec<(&Track, Reading)> = meter
            .tracks
            .iter()
            .map(|track| (track, track.latest()))
            .collect();
        let latest = readings
            .iter()
            .filter_map(|(track, reading)| Some((*track, reading.latest?)))
            .max_by_key(|(_, (cycle, _))| cycle.to);
        let Some((track, (cycle, Some(period)))) = latest else {
            return 0.0;
        };
        // A pin that rested and moved again lost its edges, but its cycle still ended last.
        if meter.tracks.iter().any(|other| other.lost > cycle.to) {
            return 0.0;
        }
        // Another pin played full cycles after that one, which do not count, as PWM's first
        // do not, and then a third pin or that one moved: that note is two notes back.
        let moved_on = |pin: &Track, ended: u64| {
            meter.tracks.iter().any(|other| {
                other.signal != pin.signal && other.flips.back().is_some_and(|f| f.at > ended)
            })
        };
        // But when only that pin moved, and each half since is half its note, it may be playing
        // that note again, as `tone()` at the same pitch would, and the note still reads.
        let again = |pin: &Track, ended: u64| {
            let others = meter.tracks.iter().any(|third| {
                third.signal != track.signal
                    && third.signal != pin.signal
                    && third.flips.back().is_some_and(|f| f.at > ended)
            });
            let half = period / 2;
            let slack = (SAME_NOTE * period as f64) as u64 + INTERRUPT_PS;
            let since: Vec<u64> = track
                .flips
                .iter()
                .map(|f| f.at)
                .filter(|&at| at > ended)
                .chain([now_ps.max(ended)])
                .collect();
            !others
                && since.windows(2).enumerate().all(|(k, w)| {
                    let gap = w[1] - w[0];
                    if k + 2 < since.len() {
                        gap.abs_diff(half) <= slack
                    } else {
                        // Once a half matched, the pin plays on until it rests.
                        k > 0 || gap <= half + slack
                    }
                })
        };
        if readings.iter().any(|(other, reading)| {
            other.signal != track.signal
                && reading.ended.is_some_and(|ended| {
                    ended > cycle.to && moved_on(other, ended) && !again(other, ended)
                })
        }) {
            return 0.0;
        }
        let hz = 1e12 / period as f64;
        let since = cycle.from.max(now_ps.saturating_sub(REST_PS));
        let heard =
            !track.rested(now_ps) && meter.swing(since, now_ps) >= EDGE_V && hz <= AUDIBLE_HZ;
        if heard { hz } else { 0.0 }
    }
}

/// What one pin's edges read.
struct Reading {
    /// The latest full cycle that counts, or a first cycle the pin dropped if that ended
    /// later, and the period of the note the cycles that count play, if any.
    latest: Option<(Cycle, Option<u64>)>,
    /// When the pin's latest full cycle ended, whether it counts or not.
    ended: Option<u64>,
}

/// One full cycle of a pin: a rise, the fall after it, and the next rise.
#[derive(Clone, Copy, Debug)]
struct Cycle {
    from: u64,
    fall: u64,
    to: u64,
}

impl Cycle {
    fn high(&self) -> u64 {
        self.fall - self.from
    }

    fn low(&self) -> u64 {
        self.to - self.fall
    }

    fn period(&self) -> u64 {
        self.to - self.from
    }

    fn agree(&self, a: u64, b: u64) -> bool {
        a.abs_diff(b) as f64 <= AGREE * (self.to - self.from) as f64
    }

    /// Whether the cycle counts, given the cycle just before it.
    fn counts(&self, before: Option<&Cycle>) -> bool {
        self.agree(self.high(), self.low())
            || before.is_some_and(|before| {
                self.agree(self.high(), before.high()) && self.agree(self.low(), before.low())
            })
    }
}

impl Track {
    fn new(signal: usize) -> Track {
        Track {
            signal,
            flips: VecDeque::new(),
            lost: 0,
        }
    }

    fn push(&mut self, flip: Flip) {
        if let Some(last) = self.flips.back() {
            if flip.at < last.at || (flip.at == last.at && flip.high == last.high) {
                return;
            }
            if flip.at == last.at {
                // A pulse of no width is no edge.
                self.flips.pop_back();
                return;
            }
            if flip.at - last.at > REST_PS {
                if let Some((cycle, _)) = self.latest().latest {
                    self.lost = self.lost.max(cycle.to);
                }
                self.flips.clear();
            }
        }
        self.flips.push_back(flip);
        while self.flips.len() > HISTORY {
            self.flips.pop_front();
        }
    }

    /// Whether the pin has not moved for longer than a rest.
    fn rested(&self, now_ps: u64) -> bool {
        self.flips
            .back()
            .is_none_or(|last| now_ps.saturating_sub(last.at) > REST_PS)
    }

    /// What the pin's edges since it last rested read.
    fn latest(&self) -> Reading {
        // Each full cycle, and how long the pin was still before its rise.
        let mut cycles: Vec<(Cycle, u64)> = Vec::new();
        let mut rise: Option<(u64, u64)> = None;
        let mut fall: Option<u64> = None;
        let mut moved: Option<u64> = None;
        for flip in &self.flips {
            let still = moved.map_or(u64::MAX, |at| flip.at - at);
            match (flip.high, rise, fall) {
                (true, Some((from, gap)), Some(down)) => {
                    cycles.push((
                        Cycle {
                            from,
                            fall: down,
                            to: flip.at,
                        },
                        gap,
                    ));
                    rise = Some((flip.at, still));
                    fall = None;
                }
                (true, _, _) => {
                    rise = Some((flip.at, still));
                    fall = None;
                }
                (false, Some(_), None) => fall = Some(flip.at),
                (false, _, _) => {}
            }
            moved = Some(flip.at);
        }
        // A first cycle: the pin was still for longer than it before its rise.
        let first = |k: usize| cycles[k].1 > cycles[k].0.period();
        let mut counted: Vec<bool> = (0..cycles.len())
            .map(|k| cycles[k].0.counts(k.checked_sub(1).map(|b| &cycles[b].0)))
            .collect();
        // A first cycle can start part way through the timer's count, as `analogWrite` can.
        // Then the next is PWM's own: its high and low differ by more than a tenth of it, it is
        // within 2% of the first, and it does not count yet. The first counts until that one
        // ends, and not after, unless it is within 0.5% of it.
        let mut dropped: Option<Cycle> = None;
        for k in 0..cycles.len() {
            let pwm = cycles.get(k + 1).is_some_and(|(next, _)| {
                next.from == cycles[k].0.to
                    && next.high().abs_diff(next.low()) as f64 > 0.1 * next.period() as f64
                    && next.period().abs_diff(cycles[k].0.period()) as f64
                        <= 0.02 * next.period() as f64
            });
            let rate = cycles
                .get(k + 1)
                .is_some_and(|(next, _)| same_note(cycles[k].0.period(), next.period()));
            if counted[k] && first(k) && pwm && !counted[k + 1] && !rate {
                counted[k] = false;
                dropped = Some(cycles[k].0);
            }
        }
        // The note's cycles, sorted, and a cycle that counts but is not yet the note's.
        let mut note: Vec<u64> = Vec::new();
        let mut doubt: Option<(u64, usize)> = None;
        // Where the note began.
        let mut began = 0;
        let mut last: Option<Cycle> = None;
        for k in (0..cycles.len()).filter(|&k| counted[k]) {
            let cycle = cycles[k].0;
            let period = cycle.period();
            last = Some(cycle);
            if note.is_empty() || first(k) {
                // A new note on a pin that was still.
                note = vec![period];
                doubt = None;
                began = k;
                continue;
            }
            let now = median(&note);
            // A first cycle alone can start part way through the timer's count, so it takes
            // only a cycle within 0.5% and gives way to any other.
            let alone = note.len() == 1 && first(began);
            if same_note(period, now) || (!alone && joins(period, now)) {
                let at = note.partition_point(|p| *p < period);
                note.insert(at, period);
                doubt = None;
            } else if period.abs_diff(now) <= INTERRUPT_PS && !alone {
                // An interrupt can move one cycle this far, but not two in a row the same way.
                // The cycle just before, which joined the note leaning the same way, at least
                // half as far, began the new note.
                let edge = k.checked_sub(1).filter(|&b| {
                    let before = cycles[b].0.period();
                    counted[b]
                        && cycles[b].0.to == cycle.from
                        && joins(period, before)
                        && (before > now) == (period > now)
                        && 2 * before.abs_diff(now) >= period.abs_diff(now)
                });
                // An interrupt shortens a cycle by delaying the rise that starts it, which
                // lengthens the cycle before. A shorter cycle after one that is not longer than
                // the note is a new note.
                let shorter = period < now
                    && k.checked_sub(1).is_some_and(|b| {
                        cycles[b].0.to == cycle.from
                            && cycles[b].0.period() <= now + (now - period) / 2
                    });
                match doubt.or(edge.map(|b| (cycles[b].0.period(), b))) {
                    Some((before, b)) if joins(period, before) => {
                        note = vec![before.min(period), before.max(period)];
                        doubt = None;
                        began = b;
                    }
                    _ if shorter => {
                        note = vec![period];
                        doubt = None;
                        began = k;
                    }
                    _ => doubt = Some((period, k)),
                }
            } else {
                note = vec![period];
                doubt = None;
                began = k;
            }
        }
        // A longer cycle held as doubt is the latest full cycle. The rise that ends it came late
        // if an interrupt moved it, and then the fall after it comes early. A fall half the
        // cycle after that rise, nearer it than the note's half, makes it a new note.
        if let (Some((held, k)), Some((from, _)), Some(down)) = (doubt, rise, fall) {
            let now = median(&note);
            let high = down - from;
            if held > now
                && k + 1 == cycles.len()
                && cycles[k].0.to == from
                && (2 * high).abs_diff(held) as f64 <= AGREE * held as f64
                && 4 * high >= now + held
            {
                note = vec![held];
            }
        }
        // A first cycle dropped after the latest that counts leaves no note: the ones before
        // it ended when the pin was still.
        let latest = match (last, dropped) {
            (Some(cycle), Some(gone)) if gone.to > cycle.to => Some((gone, None)),
            (Some(cycle), _) => Some((cycle, Some(median(&note)))),
            (None, Some(gone)) => Some((gone, None)),
            (None, None) => None,
        };
        Reading {
            latest,
            ended: cycles.last().map(|(cycle, _)| cycle.to),
        }
    }
}

/// The middle of `sorted`, or of an even count the mean of the middle two.
fn median(sorted: &[u64]) -> u64 {
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2
    } else {
        sorted[mid]
    }
}

fn same_note(period: u64, note: u64) -> bool {
    period.abs_diff(note) as f64 <= SAME_NOTE * note as f64
}

/// Whether a cycle that counts is the note's: within [`SAME_NOTE`], or within [`JITTER_PS`] of
/// a note so short that is less.
fn joins(period: u64, note: u64) -> bool {
    same_note(period, note) || period.abs_diff(note) <= JITTER_PS
}

impl Meter {
    /// The coil's swing from `from_ps` to `to_ps`, counting the level it held at `from_ps` and
    /// the average between probes.
    fn swing(&self, from_ps: u64, to_ps: u64) -> f64 {
        let start = self.coil.partition_point(|&(at, _, _)| at <= from_ps);
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for &(at, volts, mean) in self.coil.range(start.saturating_sub(1)..) {
            if at > to_ps {
                break;
            }
            low = low.min(volts).min(mean);
            high = high.max(volts).max(mean);
        }
        if low > high { 0.0 } else { high - low }
    }
}

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests;
