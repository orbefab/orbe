//! The frequency a listener would hear from a part whose reading is `"of": "hz"`.
//!
//! The promise, at every sample:
//!
//! - `hz` is 0, the note now playing, the note before it, or the last note before that played
//!   a full cycle at its pitch, within 0.5% of the timer frequency. No other pitch reads, but
//!   for a pin's first cycle below.
//! - A new note reads no later than the end of its first full cycle, rise to rise, that no
//!   interrupt moved, and from then on until it stops. A `tone()` start pulse is not a cycle.
//!   A drive whose high and low differ, such as narrow PWM, reads from the end of its second
//!   full cycle, the first that repeats the one before. A note within 8 us a cycle of the note
//!   before it on the same pin, with no rest between, reads from the end of its second full
//!   cycle, as an interrupt can move one cycle that far.
//! - A pin's first cycle after it was still for longer than that cycle can begin part way
//!   through the timer's count, as `analogWrite` can, or with a start pulse cut short, as
//!   `tone()` can. Its own pitch may read until the pin's next full cycle ends, and no longer.
//! - Once two cycles of a note count, an interrupt that delays an edge by up to 8 us does not
//!   move the reading.
//! - It reads 0 within 17 ms after the drive stops or the coil loses its swing. A steady PWM at
//!   any duty that sounds reads the PWM rate.
//!
//! How: a full cycle of a pin that can drive the coil counts when its high and low agree
//! within 0.5% of the cycle, as each cycle of `tone()` does, or when its high and low repeat
//! the cycle before, as each cycle of PWM does. A cycle that spans a note change has one half
//! of the old note or the new one and one of neither, so it counts only within 0.5% of one of
//! them. The cycles that count, in order, make notes. One within 0.5% of the note joins it. One
//! further than 8 us from it starts a new note, and so does a pin's first cycle, as the pin was
//! still before it. One between those is held: an interrupt that delays a rise lengthens the
//! cycle before it and shortens the one after, so it starts a new note only when the next that
//! counts is within 0.5% of it. A note of one first cycle gives way to the next that counts. A
//! first cycle followed by PWM's own, a full cycle within 2% of it whose high and low differ by
//! more than a tenth and that does not count yet, as after `analogWrite`, stops counting. The
//! reading is the median period of the note on the pin whose cycle that counts ended last, and
//! of an even count the mean of the middle two. A first cycle that stopped counting after it
//! reads 0.
//!
//! When another pin played full cycles after that one that do not count, as PWM's first two
//! do not, and then a third pin or that one moved, the note on the pin that ended last is two
//! notes back, and the reading is 0.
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
//! 17 ms, so a coil it still drives swings there. Play probes the coil every 20 us and keeps
//! its average between probes too, so a pulse narrower than that still moves it. A pitch
//! above 20 kHz is not heard and reads 0.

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
        if readings.iter().any(|(other, reading)| {
            other.signal != track.signal
                && reading
                    .ended
                    .is_some_and(|ended| ended > cycle.to && moved_on(other, ended))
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
        // ends, and not after.
        let mut dropped: Option<Cycle> = None;
        for k in 0..cycles.len() {
            let pwm = cycles.get(k + 1).is_some_and(|(next, _)| {
                next.from == cycles[k].0.to
                    && next.high().abs_diff(next.low()) as f64 > 0.1 * next.period() as f64
                    && next.period().abs_diff(cycles[k].0.period()) as f64
                        <= 0.02 * next.period() as f64
            });
            if counted[k] && first(k) && pwm && !counted[k + 1] {
                counted[k] = false;
                dropped = Some(cycles[k].0);
            }
        }
        // The note's cycles, sorted, and a cycle that counts but is not yet the note's.
        let mut note: Vec<u64> = Vec::new();
        let mut doubt: Option<u64> = None;
        let mut weak = false;
        let mut last: Option<Cycle> = None;
        for k in (0..cycles.len()).filter(|&k| counted[k]) {
            let cycle = cycles[k].0;
            let period = cycle.period();
            last = Some(cycle);
            if note.is_empty() || first(k) {
                // A new note on a pin that was still.
                note = vec![period];
                doubt = None;
                weak = first(k);
                continue;
            }
            let now = median(&note);
            if same_note(period, now) {
                let at = note.partition_point(|p| *p < period);
                note.insert(at, period);
                doubt = None;
                weak = false;
            } else if period.abs_diff(now) <= INTERRUPT_PS && !weak {
                // An interrupt can move one cycle this far, but not two in a row the same way.
                match doubt {
                    Some(before) if same_note(period, before) => {
                        note = vec![before.min(period), before.max(period)];
                        doubt = None;
                    }
                    _ => doubt = Some(period),
                }
            } else {
                note = vec![period];
                doubt = None;
                weak = false;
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
mod tests {
    use super::*;

    /// A pin fed `edges`, each its time in ps and whether it rises.
    fn track(edges: &[(u64, bool)]) -> Track {
        let mut track = Track::new(0);
        for &(at, high) in edges {
            track.push(Flip { at, high });
        }
        track
    }

    fn hz(track: &Track) -> Option<f64> {
        track
            .latest()
            .latest
            .and_then(|(_, period)| period)
            .map(|period| 1e12 / period as f64)
    }

    fn near(got: Option<f64>, want: f64) -> bool {
        got.is_some_and(|got| (got - want).abs() <= 0.005 * want)
    }

    /// `tone(8, 4000)` on a Nano, where an interrupt delays the last rise by 2.2 us, so the
    /// latest cycle is 252.2 us long.
    #[test]
    fn a_rise_an_interrupt_delayed_keeps_the_note() {
        let edges = [
            (8_036_936_750_000, true),
            (8_037_061_750_000, false),
            (8_037_186_750_000, true),
            (8_037_311_937_500, false),
            (8_037_436_875_000, true),
            (8_037_562_187_500, false),
            (8_037_686_750_000, true),
            (8_037_812_437_500, false),
            (8_037_938_937_500, true),
        ];
        let got = hz(&track(&edges));
        assert!(near(got, 4000.0), "read {got:?}");
    }

    /// `analogWrite(5, 1)` on a Nano, after D5 rested since `analogWrite(5, 128)`. Timer0 keeps
    /// the old compare value until the cycle ends, so the first cycle is a 507 us high from part
    /// way through the cycle, then a 508 us low, 985 Hz. The duty-1 cycle after it does not
    /// count, so from its end nothing reads.
    #[test]
    fn the_first_cycle_after_a_rest_reads_only_until_the_next_ends() {
        let mut edges = vec![
            (9_340_465_437_500, true),
            (9_340_972_875_000, false),
            (9_341_480_875_000, true),
            (9_341_488_875_000, false),
        ];
        let got = hz(&track(&edges));
        assert!(near(got, 984.8), "read {got:?}");
        edges.push((9_342_504_875_000, true));
        let got = hz(&track(&edges));
        assert!(got.is_none(), "read {got:?}");
    }

    /// `tone(8, 2976)` 7 ms after `noTone(8)` ended 563 Hz. Its start pulse is 1.75 us short of
    /// a half, so its cycle counts at 2994 Hz, and one full cycle follows it.
    #[test]
    fn a_start_pulse_and_one_full_cycle_read_the_note() {
        let edges = [
            (10_155_180_875_000, false),
            (10_156_068_750_000, true),
            (10_156_956_750_000, false),
            (10_157_845_375_000, true),
            (10_158_732_750_000, false),
            (10_166_006_750_000, true),
            (10_166_173_000_000, false),
            (10_166_340_750_000, true),
            (10_166_508_750_000, false),
            (10_166_676_750_000, true),
            (10_166_844_750_000, false),
        ];
        let got = hz(&track(&edges));
        assert!(near(got, 2976.19), "read {got:?}");
    }

    /// A pin that rests keeps when its last cycle ended, though its edges go.
    #[test]
    fn a_rest_keeps_when_the_last_cycle_ended() {
        let half = 1_020_000_000;
        let mut edges: Vec<(u64, bool)> = (0..10).map(|k| (k * half, k % 2 == 0)).collect();
        edges.push((9 * half + REST_PS + 1, true));
        let pin = track(&edges);
        assert_eq!(pin.lost, 8 * half);
        assert!(hz(&pin).is_none());
    }

    /// `tone(8, 31)` from silence on a Nano. Its first rise starts a full cycle.
    #[test]
    fn a_note_from_silence_reads_at_the_end_of_its_first_cycle() {
        let edges = [
            (86_469_687_500, true),
            (102_572_750_000, false),
            (118_700_750_000, true),
        ];
        let got = hz(&track(&edges));
        assert!(near(got, 31.002), "read {got:?}");
    }

    /// `tone(8, 4000)` on a Nano, where an interrupt delays a rise by 2.7 us: the cycle before
    /// it is long and does not count, and the one after it is short, 4043 Hz, and counts.
    #[test]
    fn a_cycle_an_interrupt_shortened_keeps_the_note() {
        let edges = [
            (4_262_722_250_000, true),
            (4_262_847_250_000, false),
            (4_262_972_250_000, true),
            (4_263_097_250_000, false),
            (4_263_222_375_000, true),
            (4_263_347_312_500, false),
            (4_263_474_937_500, true),
            (4_263_598_062_500, false),
            (4_263_722_250_000, true),
        ];
        let got = hz(&track(&edges));
        assert!(near(got, 4000.0), "read {got:?}");
    }

    /// 992 Hz, then 500, 300, 702, 200, 400 and 801 Hz for two cycles each with no rest between.
    /// Each note but 200 Hz, whose second cycle spans the change to 400, plays a full cycle of
    /// its own, and reads at the end of it.
    #[test]
    fn short_notes_with_no_rest_between_each_read_after_one_cycle() {
        let edges = [
            (2_830_620_750_000, true),
            (2_831_125_250_000, false),
            (2_831_628_750_000, true),
            (2_832_133_375_000, false),
            (2_832_636_750_000, true),
            (2_833_141_500_000, false),
            (2_833_644_750_000, true),
            (2_834_600_750_000, false),
            (2_835_600_750_000, true),
            (2_836_600_750_000, false),
            (2_837_600_875_000, true),
            (2_838_948_750_000, false),
            (2_840_612_750_000, true),
            (2_842_276_750_000, false),
            (2_843_940_812_500, true),
            (2_845_068_812_500, false),
            (2_845_780_750_000, true),
            (2_846_492_937_500, false),
            (2_847_204_750_000, true),
            (2_851_708_750_000, false),
            (2_854_204_750_000, true),
            (2_856_701_187_500, false),
            (2_858_660_750_000, true),
            (2_859_909_375_000, false),
            (2_861_156_750_000, true),
            (2_862_404_750_000, false),
            (2_863_484_875_000, true),
            (2_864_108_812_500, false),
            (2_864_733_250_000, true),
            (2_865_356_750_000, false),
        ];
        for (end, want) in [
            (2_837_600_875_000, 500.0),
            (2_843_940_812_500, 300.48),
            (2_847_204_750_000, 702.25),
            (2_861_156_750_000, 400.64),
            (2_864_733_250_000, 801.28),
        ] {
            let upto: Vec<(u64, bool)> = edges.iter().copied().filter(|e| e.0 <= end).collect();
            let got = hz(&track(&upto));
            assert!(near(got, want), "read {got:?} for {want}");
        }
    }

    /// 694 Hz, then 698 Hz with no rest between, 0.56% apart. An interrupt can move one cycle
    /// that far, so 698 reads from the end of its second full cycle.
    #[test]
    fn a_note_half_a_percent_from_the_last_reads_from_its_second_cycle() {
        let edges = [
            (5_178_021_500_000, false),
            (5_178_741_437_500, true),
            (5_179_460_750_000, false),
            (5_180_180_750_000, true),
            (5_180_900_937_500, false),
            (5_181_620_750_000, true),
            (5_182_340_750_000, false),
            (5_183_057_187_500, true),
            (5_183_772_750_000, false),
            (5_184_488_750_000, true),
            (5_185_204_750_000, false),
            (5_185_920_750_000, true),
        ];
        let first: Vec<(u64, bool)> = edges
            .iter()
            .copied()
            .filter(|e| e.0 <= 5_184_488_750_000)
            .collect();
        let got = hz(&track(&first));
        assert!(near(got, 694.44), "read {got:?} after one cycle");
        let got = hz(&track(&edges));
        assert!(near(got, 698.32), "read {got:?} after two");
    }

    /// `analogWrite(5, 1)` on a Nano 5.7 ms after `analogWrite(5, 0)` ended 976 Hz at duty 128.
    /// Its first cycle is a 507 us high from part way through the timer's count and a 508 us
    /// low, 985 Hz, and the duty-1 cycle after it does not count, so 985 Hz never reads past it.
    #[test]
    fn analog_write_part_way_through_the_count_reads_no_other_pitch() {
        let edges = [
            (8_833_144_875_000, false),
            (8_833_652_875_000, true),
            (8_834_168_875_000, false),
            (8_834_676_875_000, true),
            (8_835_192_875_000, false),
            (8_835_700_875_000, true),
            (8_836_216_875_000, false),
            (8_836_724_875_000, true),
            (8_837_159_062_500, false),
            (8_842_877_937_500, true),
            (8_843_384_875_000, false),
            (8_843_892_875_000, true),
            (8_843_900_875_000, false),
            (8_844_916_875_000, true),
            (8_844_924_875_000, false),
            (8_845_940_875_000, true),
            (8_845_948_875_000, false),
        ];
        for end in [8_844_916_875_000, 8_845_940_875_000] {
            let upto: Vec<(u64, bool)> = edges.iter().copied().filter(|e| e.0 <= end).collect();
            let got = hz(&track(&upto));
            assert!(got.is_none() || near(got, 976.5625), "read {got:?}");
        }
    }

    /// D8 plays 437 Hz, then PWM at duty 1 on D3 for 5.5 ms, whose cycles never count, then
    /// D8 rises again for a 43 Hz note. 437 Hz is two notes back.
    #[test]
    fn a_note_two_back_on_another_pin_reads_0() {
        let d8 = [
            (32_046_748_750_000, true),
            (32_047_893_500_000, false),
            (32_049_036_750_000, true),
            (32_050_180_750_000, false),
            (32_056_372_375_000, true),
        ];
        let d3 = [
            (32_050_572_062_500, true),
            (32_051_388_875_000, false),
            (32_052_408_875_000, true),
            (32_052_416_875_000, false),
            (32_054_448_875_000, true),
            (32_054_456_875_000, false),
        ];
        let mut edges: Vec<(u64, usize, bool)> = d8.iter().map(|&(at, h)| (at, 8, h)).collect();
        edges.extend(d3.iter().map(|&(at, h)| (at, 3, h)));
        edges.sort_unstable();
        // The coil follows the switch, on while either pin is high.
        let mut coil = VecDeque::new();
        let mut high = [false; 2];
        let mut changes = Vec::new();
        for &(at, signal, rise) in &edges {
            high[usize::from(signal == 8)] = rise;
            let volts = if high.contains(&true) { 5.0 } else { 0.0 };
            coil.push_back((at, volts, volts));
            changes.push(Change {
                at: orbe_model::Time::from_ps(at),
                signal,
                level: if rise {
                    EngineLevel::High
                } else {
                    EngineLevel::Low
                },
            });
        }
        let hz = |now: u64| {
            let mut log = Log {
                meters: vec![Meter {
                    path: "bz".to_string(),
                    reading: "hz".to_string(),
                    column: orbe_engine::name::Ref::Part(
                        orbe_engine::name::Name::new("bz").unwrap(),
                    ),
                    tracks: vec![Track::new(3), Track::new(8)],
                    coil: coil.clone(),
                    area: None,
                }],
            };
            log.note_edges(&changes, now);
            log.hz(0, now)
        };
        // While D3 plays, the note before it reads.
        assert!(near(Some(hz(32_055_000_000_000)), 437.06));
        assert_eq!(hz(32_060_000_000_000), 0.0);
    }
}
