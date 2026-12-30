//! `step`: time advanced in slices, with each slice's changes and a caller's hook between them.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;

use orbe_model::Time;

use orbe_engine::diagnostic::{Diagnostic as EngineDiagnostic, UndrivenRule};
use orbe_engine::{EdgeCursor, Probe, Status, SupplyMark};

use super::bound::Bound;
use super::light;
use super::serial::Batch;
use super::{Key, Open, Outcome, fail, failed, key, level, read_probe, t};
use crate::command::Step;
use crate::condition::Condition;
use crate::duration::Duration;
use crate::reply::{
    Change, Check, Code, Data, EdgeCount, Error, LedRead, Level, Light, Met, Stepped,
};

/// What `play` held, then what the step returned. A step that did not run has no list of
/// its own, so the held stretch is the whole reply. `from_ps` stays the start of that stretch.
fn held_then(mut held: Stepped, data: Data) -> Data {
    let Data::Stepped(mut own) = data else {
        return Data::Stepped(held);
    };
    held.more += own.more;
    held.changes.append(&mut own.changes);
    keep_edges(&mut held, own.edges, own.edges_more);
    add_counts(&mut held.edge_counts, &own.edge_counts);
    held.leds = own.leds;
    held.near.append(&mut own.near);
    held.met = own.met;
    held.check = own.check;
    Data::Stepped(held)
}

/// Whether a step lists `d` as it appears, as it does each finding with a time. `list_open` lists
/// each `rating.supply_low` and each gate nothing drives once the step ends, since what those say
/// goes on moving.
fn listable(d: &EngineDiagnostic) -> bool {
    d.at().is_some() && !matches!(d, EngineDiagnostic::RatingSupplyLow(_)) && !undriven_gate(d)
}

/// Whether `d` is about a MOSFET's gate that nothing drives.
fn undriven_gate(d: &EngineDiagnostic) -> bool {
    matches!(d, EngineDiagnostic::NetUndriven(net) if net.amps.is_some())
}

/// What a listing said of a gate nothing drives: its rule, and its longest stretch.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ListedGate {
    rule: UndrivenRule,
    since: Time,
    over_ps: u64,
}

/// Adds `edges` to `stepped`'s, up to [`EDGES`], and counts the rest.
fn keep_edges(stepped: &mut Stepped, mut edges: Vec<Change>, more: usize) {
    let room = EDGES.saturating_sub(stepped.edges.len());
    if edges.len() > room {
        stepped.edges_more += edges.len() - room;
        edges.truncate(room);
    }
    stepped.edges_more += more;
    stepped.edges.append(&mut edges);
}

/// Keeps what `play` held inside what a session sends, however long it plays, and returns how
/// many changes it left out. Every distinct warning stays, since a run that missed one would
/// read clean. One that ends and returns, tick after tick, keeps its first listing and its
/// latest, which say when it began and that it still comes. The other changes keep the first
/// [`EVENTS`], less [`WARNING_ROOM`] for each warning kept.
fn bound_held(changes: &mut Vec<Change>) -> usize {
    let before = changes.len();
    let mut listed: BTreeMap<_, (usize, usize)> = BTreeMap::new();
    for (index, change) in changes.iter().enumerate() {
        if let Change::Diagnostic { diagnostic, .. } = change {
            let ends = listed.entry(diagnostic.key()).or_insert((index, index));
            ends.1 = index;
        }
    }
    let kept: BTreeSet<usize> = listed.into_values().flat_map(<[usize; 2]>::from).collect();
    let mut room = EVENTS.saturating_sub(kept.len() * WARNING_ROOM);
    let mut index = 0;
    changes.retain(|change| {
        index += 1;
        if matches!(change, Change::Diagnostic { .. }) {
            return kept.contains(&(index - 1));
        }
        let fits = room > 0;
        room = room.saturating_sub(1);
        fits
    });
    before - changes.len()
}

/// Adds `more` to `counts`, pin by pin.
fn add_counts(counts: &mut Vec<EdgeCount>, more: &[EdgeCount]) {
    for edge in more {
        match counts.iter_mut().find(|c| c.pin == edge.pin) {
            Some(count) => {
                count.count += edge.count;
                count.level = edge.level;
                count.unwired |= edge.unwired;
            }
            None => counts.push(edge.clone()),
        }
    }
}

/// `step` advances in slices this long, so `--until` and a caller see each one.
/// LED samples and state holds run on [`light::SAMPLE_GRID`], independent of slice boundaries.
const SLICE: Duration = Duration::from_ms(1);
/// The most events one `step` lists: serial, LEDs and the network. A step never cuts them
/// below this, which only keeps a reply inside what a session sends. It lists every warning
/// past this too.
pub const EVENTS: usize = 10_000;
/// How many of [`EVENTS`] one warning `play` holds takes the room of. A line of serial takes
/// about 110 bytes of a reply, and a warning with its fix up to about 1,500.
const WARNING_ROOM: usize = 20;
/// The most raw pin edges one `step` keeps for `--edges`. Every edge is counted.
pub const EDGES: usize = 2_000;

/// Where a running step stands after a slice, for a caller that shows frames or stops it.
pub struct Progress<'a> {
    pub(super) open: &'a Open,
    pub from_ps: u64,
    pub end_ps: u64,
}

impl Progress<'_> {
    pub fn t_ps(&self) -> u64 {
        self.open.engine.now().as_ps()
    }
}

#[derive(Default)]
struct Slice {
    changes: Vec<Change>,
    arrived: Batch,
}

/// What a step that ran reports at its end: the check of its `until`, each LED's light, and
/// the hint for a light that held steady short of `until`.
#[derive(Default)]
struct StepEnd {
    check: Option<Check>,
    leds: Vec<LedRead>,
    steady: Option<String>,
}

impl Open {
    /// The coil voltage at `now`. The pitch comes from the pin edges, so this only has to
    /// show whether the coil is actually moving.
    fn note_tone(&mut self) -> Result<(), Error> {
        if self.tone.is_empty() {
            return Ok(());
        }
        let probe = read_probe(&self.engine, &self.refs)?;
        self.tone.note(&probe, self.engine.now().as_ps());
        Ok(())
    }

    /// Advances to `to`. A part that reads `hz` notes the coil on each step the engine accepts
    /// before `to`, where the row is already solved, so a note costs no solve. Each pin edge
    /// lands a step, so a pulse of any width moves the coil watermark. The slice's read notes
    /// the coil at `to`.
    fn advance_for(&mut self, to: u64) -> Result<Status, Error> {
        if self.tone.is_empty() {
            return Ok(self.engine.advance_to(Time::from_ps(to)));
        }
        loop {
            let now = self.engine.now().as_ps();
            if now >= to || self.engine.status() != Status::Running {
                break;
            }
            // A step held for an input declared at `now` lands no sooner, so go past it.
            let landing = (self.engine.next_at()).map_or(to, |at| at.as_ps().max(now + 1).min(to));
            self.engine.advance_to(Time::from_ps(landing));
            if landing < to && self.engine.on_step() {
                self.note_tone()?;
            }
        }
        Ok(self.engine.status())
    }

    /// Why a wait for a level on `pin`, chip signal `signal`, cannot be answered now: the
    /// signal carries a bus that runs as records, whose pins hold their level through each byte.
    /// `from` is the time the wait has reached, for a bus whose hardware started during it.
    fn runs_as_records(&self, pin: &str, signal: usize, from: Option<u64>) -> Option<Error> {
        let bus = self.engine.runs_as_records(signal)?;
        let since = from.map_or(String::new(), |at| format!(" by t={}", t(at)));
        if bus == "NeoPixel" {
            return Some(Error::new(
                Code::NoReading,
                format!(
                    "`{pin}` takes whole messages from the pixel before it, so its edges are not simulated"
                ),
                "wait for the first pixel's data pin or read a pixel's colour instead, or step for a time",
            ));
        }
        Some(Error::new(
            Code::NoReading,
            format!(
                "`{pin}` carries an {bus} bus that runs as records{since}, so its clock and data edges are not simulated"
            ),
            "wait for what the bus does instead, such as a screen's pixels or a serial line, or step for a time",
        ))
    }

    /// Advances to `to`, or to the first edge of `pin` to its level at or after `from`. A wait
    /// on a line whose bus starts to run as records on the way ends there with `no_reading`,
    /// since the bus's hardware holds the line from then on.
    fn advance(
        &mut self,
        to: u64,
        end: u64,
        from: u64,
        pin: Option<(usize, Level, &str)>,
    ) -> Result<(Status, Option<u64>), Error> {
        let Some((signal, want, name)) = pin else {
            return Ok((self.advance_for(to)?, None));
        };
        let mut seen = 0;
        loop {
            let edge = self.engine.edges_since(self.edges).and_then(|(edges, _)| {
                let found = edges[seen..]
                    .iter()
                    .find(|e| e.signal == signal && level(e.level) == want && e.at.as_ps() >= from);
                seen = edges.len();
                found.map(|e| e.at.as_ps())
            });
            if let Some(at) = edge {
                let after = at + 1;
                if self.engine.now().as_ps() < after && after <= end {
                    self.engine.advance_to(Time::from_ps(after));
                    self.note_tone()?;
                }
                return Ok((self.engine.status(), Some(at)));
            }
            let now = self.engine.now().as_ps();
            if let Some(error) = self.runs_as_records(name, signal, Some(now)) {
                return Err(error);
            }
            if now >= to || self.engine.status() != Status::Running {
                return Ok((self.engine.status(), None));
            }
            let landing = self.engine.next_at().map_or(to, |at| at.as_ps().min(to));
            self.engine.advance_to(Time::from_ps(landing));
            self.note_tone()?;
        }
    }

    /// Advances one slice up to `to`, stopping at any fixed light-grid tick strictly before `to`
    /// to record LED samples and emit any completed light-state hold. Returns the status, any
    /// pin edge that stopped the slice early, and whether `engine.now()` landed on a light-grid
    /// tick still to be sampled with the slice's probe.
    fn advance_slice(
        &mut self,
        to: u64,
        end: u64,
        from: u64,
        pin: Option<(usize, Level, &str)>,
        found: &mut Vec<Change>,
    ) -> Result<(Status, Option<u64>, bool), Error> {
        if self.light.lamps().is_empty() {
            let (status, edge) = self.advance(to, end, from, pin)?;
            return Ok((status, edge, false));
        }
        loop {
            let now = self.engine.now().as_ps();
            let grid = light::Log::next_sample_after(now);
            let target = grid.map_or(to, |g| g.min(to));
            let (status, edge) = self.advance(target, end, from, pin)?;
            let reached = self.engine.now().as_ps();
            let on_grid = grid == Some(reached);
            if edge.is_some() || status != Status::Running || reached >= to {
                return Ok((status, edge, on_grid));
            }
            if on_grid {
                let probe = read_probe(&self.engine, &self.refs)?;
                found.extend(self.light.sample(&probe));
            }
        }
    }

    /// When a condition read from the circuit or the serial first held in the slice that just
    /// ran: by the slice's end. A pin's edge is found by `advance`.
    fn met_in(&self, bound: &Bound, slice: &Slice) -> Result<Option<Met>, Error> {
        let by_ps = self.engine.now().as_ps();
        Ok(match bound {
            Bound::Level { .. } => None,
            Bound::SerialContains { on, needle } => self
                .serial
                .met(&slice.arrived, on, needle)
                .map(|sent_at_ps| Met::Serial { by_ps, sent_at_ps }),
            _ => self.observe(bound)?.0.then_some(Met::By(by_ps)),
        })
    }

    /// What the slice that just ran to `now` reads at its end, after the edges and bytes it
    /// drained: the light-grid sample it landed on, the light `asked` waits for once met, and
    /// each warning not yet in `known`. The tone notes the coil there, and `seen` takes the
    /// findings there.
    fn read_slice(
        &mut self,
        now: u64,
        sample_at_end: bool,
        asked: Option<(usize, Light)>,
        known: &mut BTreeSet<Key>,
        seen: &mut BTreeSet<Key>,
    ) -> Result<Vec<Change>, Error> {
        let mut found = Vec::new();
        let probe = read_probe(&self.engine, &self.refs)?;
        if sample_at_end {
            found.extend(self.light.sample(&probe));
        }
        self.tone.note(&probe, now);
        if let Some((index, want)) = asked
            && let Some(change) = self.light.list_asked(index, want, &probe)
        {
            found.push(change);
        }
        let findings = self.findings(&probe);
        for d in &findings {
            if listable(d) && known.insert(key(d)) {
                found.push(Change::Diagnostic {
                    by_ps: d.at().map_or(now, Time::as_ps),
                    diagnostic: self.diagnostic(d),
                });
            }
        }
        *seen = findings.iter().map(key).collect();
        Ok(found)
    }

    /// What a step that ran reports at its end, after `met`.
    fn step_end(
        &self,
        until: Option<(&Condition, &Bound)>,
        met: Option<Met>,
    ) -> Result<StepEnd, Error> {
        let check = match until {
            None => None,
            Some((condition, bound)) => {
                let (passed, actual) = match (met, bound) {
                    (Some(Met::At(at) | Met::Edge(at)), Bound::Level { pin, want, .. }) => {
                        (true, format!("{pin} {} at {}", want.as_str(), t(at)).into())
                    }
                    (met, _) => (met.is_some(), self.observe(bound)?.1),
                };
                Some(Check {
                    passed,
                    expected: condition.to_string(),
                    actual,
                    near: None,
                    notes: Vec::new(),
                })
            }
        };
        let probe = read_probe(&self.engine, &self.refs)?;
        let leds = self
            .light
            .glows(&probe)
            .into_iter()
            .enumerate()
            .map(|(index, glow)| LedRead {
                part: self.light.lamps()[index].path.clone(),
                state: glow.state,
                brightness: glow.amperes,
                over_ps: glow.over_ps,
            })
            .collect();
        let steady = until.and_then(|(_, bound)| {
            let Bound::Light { index, want, .. } = bound else {
                return None;
            };
            let end = self.light.glow(*index, &probe);
            self.light.steady_hint(*index, *want, end)
        });
        Ok(StepEnd {
            check,
            leds,
            steady,
        })
    }

    /// The LED fact a check that waited for light on it needs, when it holds so far.
    pub(super) fn light_facts(&self, bound: &Bound) -> Vec<String> {
        let Bound::Light { index, want, part } = bound else {
            return Vec::new();
        };
        let probe = read_probe(&self.engine, &self.refs).ok();
        let life = self.light.life(*index, &self.engine, probe.as_ref());
        (crate::verdict::reversed(part, &[&life]).into_iter())
            .filter(|_| *want != Light::Off)
            .collect()
    }

    pub(super) fn stop_name(&self) -> String {
        if self.stop_ps == orbe_scene::STOP_PS {
            "2-hour".into()
        } else {
            t(self.stop_ps).to_string()
        }
    }

    /// A CLI `step`. What `play` held is listed first, under its own cap of [`CHANGES`], then
    /// this step's own changes under the same cap, and the hold is cleared. `from_ps` stays
    /// the start of the stretch that was held.
    pub(super) fn step_and_list(
        &mut self,
        step: &Step,
        during: &mut dyn FnMut(&Progress) -> ControlFlow<()>,
    ) -> Outcome {
        match self.step(step, during) {
            Ok(data) => self.after_held(data),
            Err(mut failed) => {
                failed.data = match self.after_held(failed.data) {
                    Ok(data) => data,
                    Err(listed) => listed.data,
                };
                Err(failed)
            }
        }
    }

    /// What `play` held, then `data`, with what [`Self::list_open`] adds. A
    /// probe that fails there replies with its fault and that data.
    fn after_held(&mut self, data: Data) -> Outcome {
        let mut data = match self.unlisted.take() {
            Some(held) => held_then(held, data),
            None => data,
        };
        if let Data::Stepped(stepped) = &mut data
            && let Err(error) = self.list_open(stepped)
        {
            return Err(failed(error, data));
        }
        Ok(data)
    }

    /// Adds to `stepped`'s changes each `rating.supply_low` episode that opened or closed since the
    /// last listing, as the snapshot shows it now, and puts them all in the order of their times. A
    /// loose input is found up to 50 ms after the time it names, past changes listed by then. An episode lists once on the
    /// first listing that ends inside it and once more on the one where it closes with a warning.
    /// One that opens and closes between listings lists once. A power cycle that closes before
    /// its first listing never lists, and the snapshot leaves it out too.
    ///
    /// Each gate nothing drives lists the same way, once on the first listing that finds it, and
    /// again on one that finds another rule or another stretch, or the stretch listed over.
    pub(super) fn list_open(&mut self, stepped: &mut Stepped) -> Result<(), Error> {
        let probe = read_probe(&self.engine, &self.refs)?;
        let gates = self.gates_to_list(&probe, stepped);
        let marks = self.engine.supply_marks(&probe);
        let fresh = |mark: &SupplyMark| {
            let listed = self.listed_supply.iter().find(|m| m.pin == mark.pin);
            let (began, closed) = listed.map_or((0, 0), |m| (m.began, m.closed));
            mark.closed > closed || (mark.open && mark.began > began)
        };
        if marks.iter().any(fresh) {
            let found = self.findings(&probe);
            for mark in marks.iter().filter(|m| fresh(m)) {
                let Some(d) = found.iter().find(
                    |d| matches!(d, EngineDiagnostic::RatingSupplyLow(e) if e.pin == mark.pin),
                ) else {
                    continue;
                };
                stepped.changes.push(Change::Diagnostic {
                    by_ps: d.at().map_or(probe.at().as_ps(), Time::as_ps),
                    diagnostic: self.diagnostic(d),
                });
            }
        }
        drop(probe);
        stepped.changes.sort_by_key(Change::ps);
        self.listed_supply = marks;
        self.listed_gates.extend(gates);
        Ok(())
    }

    /// Adds each gate [`Self::list_open`] lists to `stepped`, and returns what it said of each.
    fn gates_to_list(&self, probe: &Probe, stepped: &mut Stepped) -> Vec<(Key, ListedGate)> {
        let mut gates = Vec::new();
        for d in &self.findings(probe) {
            let EngineDiagnostic::NetUndriven(gate) = d else {
                continue;
            };
            let now = ListedGate {
                rule: gate.rule,
                since: gate.at,
                over_ps: gate.over_ps,
            };
            let lasts = gate.at.as_ps() + gate.over_ps == probe.at().as_ps();
            let listed = self.listed_gates.get(&key(d)).is_some_and(|was| {
                *was == now || lasts && (was.rule, was.since) == (now.rule, now.since)
            });
            if undriven_gate(d) && !listed {
                stepped.changes.push(Change::Diagnostic {
                    by_ps: gate.at.as_ps(),
                    diagnostic: self.diagnostic(d),
                });
                gates.push((key(d), now));
            }
        }
        gates
    }

    /// Steps as `step` asks. A step that runs ends `play`, and one refused before it runs
    /// leaves it running. The changes it returns are this step's own. What `play` held stays
    /// where it is, for [`Self::step_and_list`] or `pause`.
    pub(super) fn step(
        &mut self,
        step: &Step,
        during: &mut dyn FnMut(&Progress) -> ControlFlow<()>,
    ) -> Outcome {
        let until = match step {
            Step::For(_) => None,
            Step::Until { condition, timeout } => {
                let bound = self.bind(condition, "step --until").map_err(fail)?;
                self.note_read(&bound);
                Some((condition, *timeout, bound))
            }
        };
        match (self.engine.status(), step) {
            (Status::Faulted, _) => return Err(fail(self.faulted())),
            (Status::Stopped, Step::For(_)) => {
                return Err(fail(Error::new(
                    Code::Ended,
                    format!("the session reached its {} stop", self.stop_name()),
                    "run `open` to start again",
                )));
            }
            _ => {}
        }
        // Where `--until` stops is not known in advance, so no declared input waits past it.
        if until.is_some() {
            self.engine.declare(&[]);
        }
        let pin = until.as_ref().and_then(|(_, _, bound)| match bound {
            Bound::Level { pin, signal, want } => Some((*signal, *want, pin.as_str())),
            _ => None,
        });
        // A bus that runs as records holds its pins through each byte, so a wait for a level on
        // it would never see the byte's edges. One whose hardware starts later ends the wait
        // there, in `advance`.
        if let Some((signal, _, name)) = pin
            && let Some(error) = self.runs_as_records(name, signal, None)
        {
            return Err(fail(error));
        }
        let from = self.engine.now().as_ps();
        let end = match step {
            Step::For(length) => from
                .checked_add(length.as_ps())
                .filter(|&end| end <= self.stop_ps)
                .ok_or_else(|| {
                    fail(Error::new(
                        Code::PastStop,
                        format!(
                            "the step would end past the session's {} stop",
                            self.stop_name()
                        ),
                        format!(
                            "the session has {} left; step at most that",
                            crate::duration::ms_text(self.stop_ps - from)
                        ),
                    ))
                })?,
            Step::Until { timeout, .. } => from.saturating_add(timeout.as_ps()).min(self.stop_ps),
        };
        self.playing = false;
        let probe = match read_probe(&self.engine, &self.refs) {
            Ok(probe) => probe,
            Err(error) => {
                return Err(fail(error));
            }
        };
        self.tone.note(&probe, from);
        let found = self.findings(&probe);
        let mut known: BTreeSet<Key> = found.iter().map(key).collect();
        let mut first: Vec<Change> = found
            .iter()
            .filter(|d| listable(d) && !self.seen.contains(&key(d)))
            .map(|d| Change::Diagnostic {
                by_ps: d.at().map_or(from, Time::as_ps),
                diagnostic: self.diagnostic(d),
            })
            .collect();
        let mut seen = known.clone();
        drop(probe);
        let mut changes = Vec::new();
        let mut more = 0;
        let mut edges = Vec::new();
        let mut edges_more = 0;
        let mut counts: Vec<EdgeCount> = Vec::new();
        let mut list = |found: Vec<Change>| {
            for change in found {
                if let Change::Edge { pin, level, .. } = &change {
                    add_counts(
                        &mut counts,
                        &[EdgeCount {
                            pin: pin.clone(),
                            count: 1,
                            level: *level,
                            unwired: false,
                        }],
                    );
                    if edges.len() < EDGES {
                        edges.push(change);
                    } else {
                        edges_more += 1;
                    }
                } else if changes.len() < EVENTS || matches!(change, Change::Diagnostic { .. }) {
                    changes.push(change);
                } else {
                    more += 1;
                }
            }
        };
        let mut status = self.engine.status();
        first.extend(self.drain(status != Status::Running).changes);
        first.sort_by_key(Change::ps);
        list(first);
        // A probe that fails ends the step with its fault.
        let mut fault = None;
        let mut met = None;
        if let Some((_, _, bound)) = &until {
            match self.observe(bound) {
                Ok((held, _)) => met = held.then_some(Met::At(from)),
                Err(error) => fault = Some(error),
            }
        }
        let asked = |until: &Option<(&Condition, Duration, Bound)>| match until {
            Some((_, _, Bound::Light { index, want, .. })) => Some((*index, *want)),
            _ => None,
        };
        let mut now = from;
        let mut cancelled = false;
        while fault.is_none() && met.is_none() && now < end && status == Status::Running {
            let to = now.saturating_add(SLICE.as_ps()).min(end);
            let mut found = Vec::new();
            let mut edge = None;
            let mut sample_at_end = false;
            match self.advance_slice(to, end, from, pin, &mut found) {
                Ok(ran) => (status, edge, sample_at_end) = ran,
                Err(error) => {
                    status = self.engine.status();
                    fault = Some(error);
                }
            }
            now = self.engine.now().as_ps();
            let slice = self.drain(status != Status::Running);
            if let Some((_, _, bound)) = &until
                && fault.is_none()
            {
                met = match edge {
                    Some(at) => Some(Met::Edge(at)),
                    None => self.met_in(bound, &slice).unwrap_or_else(|error| {
                        fault = Some(error);
                        None
                    }),
                };
            }
            found.extend(slice.changes);
            if fault.is_none() {
                let waited = asked(&until).filter(|_| met.is_some());
                match self.read_slice(now, sample_at_end, waited, &mut known, &mut seen) {
                    Ok(read) => found.extend(read),
                    Err(error) => fault = Some(error),
                }
            }
            found.sort_by_key(Change::ps);
            list(found);
            if fault.is_some() {
                break;
            }
            let progress = Progress {
                open: self,
                from_ps: from,
                end_ps: end,
            };
            let stop = during(&progress).is_break();
            if stop && met.is_none() && now < end && status == Status::Running {
                cancelled = true;
                break;
            }
        }
        self.seen = seen;
        for count in &mut counts {
            count.unwired = (self.unwired.iter())
                .any(|pin| pin.name == count.pin && self.engine.drove(pin.signal) == Some(true));
        }
        let ended = match fault {
            Some(error) => Err(error),
            None => self.step_end(
                until
                    .as_ref()
                    .map(|(condition, _, bound)| (*condition, bound)),
                met,
            ),
        };
        let (
            StepEnd {
                check,
                leds,
                steady,
            },
            fault,
        ) = match ended {
            Ok(end) => (end, None),
            Err(error) => (StepEnd::default(), Some(error)),
        };
        let data = Data::Stepped(Stepped {
            from_ps: from,
            met,
            changes,
            more,
            edges,
            edges_more,
            edge_counts: counts,
            check,
            leds,
            near: self.unlisted_near(),
        });
        if let Some(error) = fault {
            return Err(failed(error, data));
        }
        if cancelled {
            return Err(failed(
                Error::new(
                    Code::Cancelled,
                    format!("the step was cancelled at t={}", t(now)),
                    "the session stands there; step again to go on",
                ),
                data,
            ));
        }
        match (status, until) {
            (Status::Faulted, _) => Err(failed(self.faulted(), data)),
            (_, Some((_, timeout, _))) if met.is_none() => {
                let error = if from.saturating_add(timeout.as_ps()) > self.stop_ps {
                    Error::new(
                        Code::Ended,
                        "the session reached its stop before the condition held",
                        "run `open` to start again",
                    )
                } else {
                    Error::new(
                        Code::UntilTimeout,
                        format!("the condition did not hold within {timeout}"),
                        steady.unwrap_or_else(|| {
                            "step longer with `--timeout`, or check the circuit with `get`"
                                .to_string()
                        }),
                    )
                };
                Err(failed(error, data))
            }
            _ => Ok(data),
        }
    }

    /// Keeps what one `play` tick ran, after the changes already held, as [`bound_held`] bounds
    /// them, and up to [`EDGES`] edges.
    pub(super) fn hold(&mut self, mut stepped: Stepped) {
        let Some(held) = self.unlisted.as_mut() else {
            self.unlisted = Some(stepped);
            return;
        };
        held.changes.append(&mut stepped.changes);
        held.more += bound_held(&mut held.changes) + stepped.more;
        keep_edges(held, stepped.edges, stepped.edges_more);
        add_counts(&mut held.edge_counts, &stepped.edge_counts);
        held.leds = stepped.leds;
    }

    /// Takes the edges and bytes the engine logged since the last drain. Every edge through
    /// `now` is listed once. The cursor stays before an edge at `now`, which reads still
    /// leave out until time moves past it. Serial text is dated by `now`, when the session
    /// read it.
    fn drain(&mut self, ended: bool) -> Slice {
        let now = self.engine.now();
        let mut slice = Slice::default();
        if let Some((edges, _)) = self.engine.edges_since(self.edges) {
            self.tone.note_edges(edges, now.as_ps());
            let base = u64::from(self.edges);
            let listed = (u64::from(self.listed) - base) as usize;
            // Two chips' pins on one net make the same edge on the same scene pin. It lists once.
            let mut made: BTreeSet<(u64, &str, bool)> = BTreeSet::new();
            for edge in &edges[listed..] {
                let pin = self.signal_pins[edge.signal].as_str();
                let level = level(edge.level);
                if !made.insert((edge.at.as_ps(), pin, level == Level::High)) {
                    continue;
                }
                slice.changes.push(Change::Edge {
                    at_ps: edge.at.as_ps(),
                    pin: pin.to_string(),
                    level,
                });
            }
            let read = if ended {
                edges.len()
            } else {
                edges
                    .iter()
                    .position(|e| e.at >= now)
                    .unwrap_or(edges.len())
            };
            self.listed = EdgeCursor::from(base + edges.len() as u64);
            let next = EdgeCursor::from(base + read as u64);
            self.edges = next;
            self.engine.forget_edges(next);
        }
        if let Some((bytes, next)) = self.engine.serial_since(self.serial.cursor) {
            slice.arrived = self.serial.arrive(bytes, ended);
            self.serial.cursor = next;
            self.engine.forget_serial(next);
        }
        slice
            .changes
            .extend(self.serial.changes(&slice.arrived, now.as_ps()));
        slice.changes.extend(self.drain_network());
        slice
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reply::Diagnostic;

    fn serial(n: u64) -> Change {
        Change::Serial {
            by_ps: n,
            sent_at_ps: n,
            part: "nano".into(),
            port: "USART0".into(),
            name: None,
            text: "x".into(),
        }
    }

    /// A warning on `part` at `n`, of the size a real one with its fix takes.
    fn warning(n: u64, part: &str, now: bool) -> Change {
        Change::Diagnostic {
            by_ps: n,
            diagnostic: Diagnostic {
                code: "rating.current".into(),
                json: serde_json::json!({
                    "code": "rating.current",
                    "message": "m".repeat(1_300),
                    "data": { "now": now, "average": "rms" },
                }),
                source: format!("#{part}.i"),
            },
        }
    }

    fn warnings(changes: &[Change]) -> Vec<u64> {
        (changes.iter())
            .filter(|c| matches!(c, Change::Diagnostic { .. }))
            .map(Change::ps)
            .collect()
    }

    /// Two hours of `play`, in 3,000 ticks that each hold ten lines of serial and two warnings
    /// that end and return, hold each warning's first listing and its latest, and one that came
    /// once an hour in. The list keeps its time order, counts what it left out, and never
    /// passes what a session sends.
    #[test]
    fn two_hours_of_play_hold_every_warning_inside_a_reply() {
        const TICK_PS: u64 = 2_400_000_000_000;
        const TICKS: u64 = 3_000;
        const LINES: u64 = 10;
        let mut held = Vec::new();
        let mut left = 0;
        let mut longest = 0;
        for tick in 1..=TICKS {
            let at = tick * TICK_PS;
            held.extend((0..LINES).map(|n| serial(at + n)));
            held.push(warning(at + LINES, "r1", true));
            held.push(warning(at + LINES, "r1", false));
            if tick == TICKS / 2 {
                held.push(warning(at + LINES, "led1", true));
            }
            left += bound_held(&mut held);
            longest = longest.max(held.len());
        }
        let last = TICKS * TICK_PS;
        let [first, once, latest] = [TICK_PS, last / 2, last].map(|at| at + LINES);
        assert_eq!(warnings(&held), [first, first, once, latest, latest]);
        assert!(held.is_sorted_by_key(Change::ps));
        assert_eq!(held.len(), EVENTS - 5 * WARNING_ROOM + 5);
        assert!(longest <= EVENTS, "{longest}");
        assert_eq!(left as u64, (LINES + 2) * TICKS + 1 - held.len() as u64);
        let sent = serde_json::to_string(&held).unwrap().len();
        assert!(sent < 2 << 20, "{sent} bytes");
    }

    /// Warnings take their room from the other changes, so a stretch full of both is no longer
    /// than one with no warning.
    #[test]
    fn held_warnings_never_lengthen_a_full_reply() {
        let at = 7_200_000_000_000_000;
        let mut plain: Vec<Change> = (0..EVENTS as u64).map(|n| serial(at + n)).collect();
        let mut full = plain.clone();
        full.extend((0..300).map(|n| warning(at + EVENTS as u64 + n, &format!("r{n}"), true)));
        assert_eq!(bound_held(&mut plain), 0);
        assert_eq!(bound_held(&mut full), 300 * WARNING_ROOM);
        assert_eq!(warnings(&full).len(), 300);
        let sent = |changes: &[Change]| serde_json::to_string(changes).unwrap().len();
        assert!(
            sent(&full) <= sent(&plain),
            "{} {}",
            sent(&full),
            sent(&plain)
        );
        assert!(sent(&plain) < 2 << 20, "{}", sent(&plain));
    }

    /// Two warnings of one code on one part, such as two unmodeled features or two protocol rules,
    /// keep distinct keys both when `read_slice` inserts them into `known` and when `bound_held`
    /// keeps each warning.
    #[test]
    fn two_warnings_of_one_code_on_one_part_are_both_kept() {
        use orbe_engine::diagnostic::{Feature, LowSupplyWork, ProtocolRule};
        use orbe_engine::name::Ref as EngineRef;

        let part: EngineRef = "#rtc__u1".parse().unwrap();
        let pairs = [
            (
                EngineDiagnostic::ChipUnmodeledFeature {
                    part: part.clone(),
                    at: Time::from_ps(1),
                    feature: Feature::ModuleEeprom,
                },
                EngineDiagnostic::ChipUnmodeledFeature {
                    part: part.clone(),
                    at: Time::from_ps(2),
                    feature: Feature::Output32Khz,
                },
            ),
            (
                EngineDiagnostic::ChipProtocol {
                    part: part.clone(),
                    at: Time::from_ps(3),
                    rule: ProtocolRule::InitWait,
                },
                EngineDiagnostic::ChipProtocol {
                    part: part.clone(),
                    at: Time::from_ps(4),
                    rule: ProtocolRule::Font,
                },
            ),
            (
                EngineDiagnostic::ChipSupplyLow {
                    part: part.clone(),
                    at: Time::from_ps(5),
                    work: LowSupplyWork::Move,
                },
                EngineDiagnostic::ChipSupplyLow {
                    part,
                    at: Time::from_ps(6),
                    work: LowSupplyWork::BusCycle,
                },
            ),
        ];
        let mut known: BTreeSet<Key> = BTreeSet::new();
        let mut held = Vec::new();
        for (a, b) in &pairs {
            assert!(known.insert(key(a)));
            assert!(known.insert(key(b)));
            assert!(!known.insert(key(a)));
            held.push(Change::Diagnostic {
                by_ps: a.at().unwrap().as_ps(),
                diagnostic: Diagnostic::new(a),
            });
            held.push(Change::Diagnostic {
                by_ps: b.at().unwrap().as_ps(),
                diagnostic: Diagnostic::new(b),
            });
        }
        assert_eq!(bound_held(&mut held), 0);
        assert_eq!(warnings(&held).len(), pairs.len() * 2);
    }
}
