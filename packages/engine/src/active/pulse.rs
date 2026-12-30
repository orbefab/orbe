//! The host's pulse engine. It watches one line, times each level, and calls [`PulseTarget`]
//! when a level ends. It owns the idle timer, the undo for a record that starts before an idle,
//! and the cut when a run ends inside a record. On an open-drain line it also plays the trains
//! the device queues: it pulls the line low for each low level and releases it for each high
//! one, each edge at its exact time. With a relay, it gathers the edges a device passes and hands
//! them on as records of its own. The device owns what the levels mean, and what it shows.
//!
//! One [`Hosted::take`](super::native::Hosted::take) or [`Hosted::cut`](super::native::Hosted::cut)
//! enters per landing. The walk below then calls the device on the concrete type.

use std::sync::Arc;

use orbe_model::{Device, Drive, PulseTarget, Pulses, Time};

use super::native::{Env, Hosting, Port};
use crate::link::{Answers, LinkRow, Record, RecordKind};
use crate::netlist::NetId;

/// Where the line is, against the level it rests at. `Fresh` is before the first level, so a
/// line that rests from power-on arms no idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Fresh,
    /// Away from rest since `since`.
    Away {
        since: Time,
    },
    /// Away from rest, from power-on or from a record's return to its own idle level. The hold
    /// is no pulse, so its end calls nothing, and the next record times its first level from
    /// its own start.
    Held,
    /// At rest since `since`.
    Rest {
        since: Time,
    },
}

/// The device and the line before an idle a stop made. A record lands only at its end, so a
/// record that started before that idle shows the rest was shorter, and both go back.
struct Spare<D> {
    dev: Hosting<D>,
    line: Line,
    idle_at: Option<Time>,
}

impl<D: Device> Clone for Spare<D> {
    fn clone(&self) -> Self {
        Spare {
            dev: self.dev.clone(),
            line: self.line,
            idle_at: self.idle_at,
        }
    }
}

/// A train the device queued, as the port plays it.
#[derive(Clone, Debug)]
struct Playing {
    levels: Arc<[(bool, u64)]>,
    /// The level that starts at `next`. Past the last level, `next` is the release.
    k: usize,
    next: Time,
}

/// The most edges a relay gathers with no latch to send them. A line that never rests, such as
/// one on a fast PWM, sends them on at this many.
const FULL: usize = 1 << 16;

/// The edges a device passes to its output, gathered until [`Relay::send`] makes them one
/// `Pulses` record on the net of that output. The parts on it take the record there, each edge
/// at its own time.
#[derive(Debug)]
pub(crate) struct Relay {
    pin: &'static str,
    net: NetId,
    /// Whether the output's line takes records whoever drives this device, as
    /// [`super::route::pulse_chain`] says. Otherwise only what a record brought goes on here,
    /// and the device drives its output for the rest.
    carries: bool,
    /// The edges passed and not sent, in time order.
    edges: Vec<(Time, bool)>,
    /// How many times `edges` lost some. Between two losses it only grows.
    losses: u64,
    /// The level the last record left the output at, and when it ended.
    level: bool,
    sent_to: Time,
    /// When the edges go on though no latch sends them.
    due: Option<Time>,
    /// How many records it made.
    seq: u64,
}

impl Clone for Relay {
    fn clone(&self) -> Self {
        Relay {
            edges: self.edges.clone(),
            ..*self
        }
    }

    /// A landing copies the state, so this copies only the edges `self` does not hold yet.
    fn clone_from(&mut self, source: &Self) {
        let mut edges = std::mem::take(&mut self.edges);
        if self.losses != source.losses || edges.len() > source.edges.len() {
            edges.clear();
        }
        debug_assert_eq!(edges, source.edges[..edges.len()], "a relay only gathers");
        edges.extend_from_slice(&source.edges[edges.len()..]);
        *self = Relay { edges, ..*source };
    }
}

impl Relay {
    /// The relay of the output `pin` on `net`.
    pub(crate) fn new(pin: &'static str, net: NetId) -> Relay {
        Relay {
            pin,
            net,
            carries: false,
            edges: Vec::new(),
            losses: 0,
            level: false,
            sent_to: Time::ZERO,
            due: None,
            seq: 0,
        }
    }

    /// The net of its output.
    pub(crate) fn net(&self) -> NetId {
        self.net
    }

    /// Its output's line takes records, so every edge the device passes goes on as one.
    pub(crate) fn carry(&mut self) {
        self.carries = true;
    }

    pub(crate) fn carries(&self) -> bool {
        self.carries
    }

    /// When the last record ended, if it left the output high.
    pub(crate) fn left_high(&self) -> Option<Time> {
        self.level.then_some(self.sent_to)
    }

    /// The high the output has stood at to `at`, as a record with no edge, and when it began.
    /// `None` when the output is low. The next one starts at `at`.
    pub(crate) fn stands_high(&mut self, at: Time) -> Option<(Record, Time)> {
        let since = self.left_high().filter(|&since| since < at)?;
        self.sent_to = at;
        Some((self.record(at, at, Vec::new()), since))
    }

    /// The next record, which leaves the output at `level`.
    fn record(&self, start: Time, end: Time, pulses: Vec<(bool, u64)>) -> Record {
        Record {
            seq: self.seq,
            start,
            end,
            peripheral: self.pin,
            pin: self.pin,
            kind: RecordKind::Pulses {
                pulses: Pulses {
                    idle: self.level,
                    pulses: Arc::from(pulses),
                },
                net: self.net,
            },
        }
    }

    /// How many of the edges it holds go on by `through`. A rise at `through` itself waits for the
    /// next record, since this one would end on a high of no width and the fall after it would
    /// end no pulse.
    fn ready(&self, through: Time) -> usize {
        let due = self.edges.partition_point(|&(at, _)| at <= through);
        due - usize::from(self.edges[..due].last() == Some(&(through, true)))
    }

    /// Whether an edge it holds goes on by `through`.
    pub(crate) fn holds(&self, through: Time) -> bool {
        self.ready(through) > 0
    }

    /// The edges due by `through` as a record that ends there. The record starts at the first
    /// edge, holds each level to the next edge, and rests at the last level. `None` when no edge
    /// was due.
    pub(crate) fn send(&mut self, through: Time) -> Option<Record> {
        let ready = self.ready(through);
        let &(start, _) = self.edges[..ready].first()?;
        let ends = (self.edges[..ready].iter().skip(1)).map(|&(at, _)| at);
        let pulses: Vec<(bool, u64)> = (self.edges[..ready].iter())
            .zip(ends.chain([through]))
            .map(|(&(at, level), next)| (level, next.as_ps() - at.as_ps()))
            .filter(|&(_, ps)| ps > 0)
            .collect();
        self.level = self.edges[ready - 1].1;
        self.sent_to = through;
        self.edges.drain(..ready);
        self.losses += 1;
        self.due = self.due.filter(|&due| due > through);
        let record = self.record(start, through, pulses);
        self.seq += 1;
        Some(record)
    }

    /// The device lost its supply at `at`. The edges still due are lost with it, and an output
    /// that was high falls 1 ps later, as every change a level makes does.
    fn lose(&mut self, at: Time) {
        let kept = self.edges.partition_point(|&(due, _)| due <= at);
        self.edges.truncate(kept);
        self.losses += 1;
        if self.edges.last().map_or(self.level, |&(_, level)| level) {
            self.edges.push((Time::from_ps(at.as_ps() + 1), false));
        }
        self.due = (!self.edges.is_empty()).then(|| Time::from_ps(at.as_ps() + 1));
    }
}

/// The line of a [`PulseTarget`] `D`, which declares the level the line rests at and when that
/// rest is idle.
pub(crate) struct Pulse<D> {
    line: Line,
    /// When the rest the line is on becomes idle. Armed when the line comes to rest, never at
    /// power-on.
    idle_at: Option<Time>,
    undo: Option<Box<Spare<D>>>,
    playing: Option<Playing>,
    /// Whether the open drain pulls the line low now.
    low: bool,
    /// Where the edges the device passes go. `None` on a device with no output to pass them to.
    relay: Option<Relay>,
    /// Watch index of the supply comparator, when the device has a minimum supply. Below it the
    /// port ignores edges and records and starts fresh when power returns.
    supply: Option<usize>,
    /// Whether an output pulled the line low at the last landing, when the part has that watch,
    /// its last one.
    pulled_low: bool,
    /// Whether the supply watch reads high. Always true when `supply` is `None`.
    powered: bool,
    /// Whether only another device's relay feeds the line, so its levels come in records and
    /// the pin rests low.
    linked: bool,
    /// The level the last record left a linked line at.
    heard: bool,
    /// The levels before this are read, or came before the supply last rose. A record that
    /// started earlier is read from here on.
    read_to: Time,
    /// The idle time put off while a record read in part is still coming.
    paused: Option<Time>,
}

impl<D: Device> Clone for Pulse<D> {
    fn clone(&self) -> Self {
        Pulse {
            line: self.line,
            idle_at: self.idle_at,
            undo: self.undo.clone(),
            playing: self.playing.clone(),
            low: self.low,
            relay: self.relay.clone(),
            supply: self.supply,
            pulled_low: self.pulled_low,
            powered: self.powered,
            linked: self.linked,
            heard: self.heard,
            read_to: self.read_to,
            paused: self.paused,
        }
    }

    /// Reuses the spare's box, so a landing's commit copies only what the spare holds.
    fn clone_from(&mut self, source: &Self) {
        self.line = source.line;
        self.idle_at = source.idle_at;
        self.undo.clone_from(&source.undo);
        self.playing.clone_from(&source.playing);
        self.low = source.low;
        self.relay.clone_from(&source.relay);
        self.supply = source.supply;
        self.pulled_low = source.pulled_low;
        self.powered = source.powered;
        self.linked = source.linked;
        self.heard = source.heard;
        self.read_to = source.read_to;
        self.paused = source.paused;
    }
}

impl<D: PulseTarget> Pulse<D> {
    pub(crate) fn new() -> Pulse<D> {
        Pulse {
            line: Line::Fresh,
            idle_at: None,
            undo: None,
            playing: None,
            low: false,
            relay: None,
            supply: None,
            pulled_low: false,
            powered: true,
            linked: false,
            heard: false,
            read_to: Time::ZERO,
            paused: None,
        }
    }

    /// The line of a device that passes edges on through `relay`.
    pub(crate) fn relaying(relay: Relay) -> Pulse<D> {
        Pulse {
            relay: Some(relay),
            ..Pulse::new()
        }
    }

    /// Gates edges and records on the supply comparator at watch index `watch`.
    pub(crate) fn with_supply(mut self, watch: usize) -> Pulse<D> {
        self.supply = Some(watch);
        self
    }

    /// Keeps the edge the last call on the device passed.
    fn passed(&mut self, dev: &mut Hosting<D>) {
        if let Some(edge) = dev.take_passed() {
            self.relay
                .as_mut()
                .expect("only a device with a relay passes an edge")
                .edges
                .push(edge);
        }
    }

    /// The train's edges due at `at`: each level that starts there, or the release after the
    /// last. A level of no width gives way to the next at once.
    fn play(&mut self, at: Time) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        while playing.next == at {
            let Some(&(level, ps)) = playing.levels.get(playing.k) else {
                self.low = false;
                self.playing = None;
                return;
            };
            self.low = !level;
            playing.k += 1;
            playing.next = Time::from_ps(at.as_ps().saturating_add(ps));
        }
    }

    /// `undo` keeps the device and the line from before this idle. A record that lands later,
    /// and that started during the rest, restores them. An idle inside a record does not: that
    /// record is the one that made it. Nor does an idle of a device that samples its supply,
    /// since the samples it takes after the idle would be lost. Such a device hears a long level
    /// begin, as [`orbe_model::Pulses::splits`] says, so the idle comes too early for short
    /// levels alone.
    fn fire(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time, undo: bool) {
        if self.idle_at != Some(at) {
            return;
        }
        debug_assert!(matches!(self.line, Line::Rest { .. }), "only a rest idles");
        let spare = (undo && !D::TRACKS_SUPPLY).then(|| {
            Box::new(Spare {
                dev: dev.clone(),
                line: self.line,
                idle_at: self.idle_at,
            })
        });
        self.idle_at = None;
        let level = D::IDLE.level;
        dev.call(env, at, |device, cx| device.idle(cx, at, level));
        if let Some(spare) = spare {
            self.undo = Some(spare);
        }
    }

    /// Drops the spare, or restores it when `start` is before the idle it undoes.
    fn restore(&mut self, dev: &mut Hosting<D>, start: Time) {
        let Some(before) = self.undo.take() else {
            return;
        };
        if before.idle_at.is_some_and(|idle| start < idle) {
            dev.clone_from(&before.dev);
            self.line = before.line;
            self.idle_at = before.idle_at;
        }
    }

    fn settle(&mut self, at: Time) {
        self.line = Line::Rest { since: at };
        self.idle_at = at.as_ps().checked_add(D::IDLE.after).map(Time::from_ps);
    }

    /// The line at `level` from `at`. With `passes`, the device's output runs as records, and its
    /// call says so.
    fn feed(&mut self, dev: &mut Hosting<D>, env: Env<'_>, level: bool, at: Time, passes: bool) {
        let rest = D::IDLE.level;
        let call = |dev: &mut Hosting<D>, level: bool, width: u64| {
            let pulse =
                |device: &mut D, cx: &mut orbe_model::Cx| device.pulse(cx, at, level, width);
            if passes {
                dev.passing(env, at, pulse);
            } else {
                dev.call(env, at, pulse);
            }
        };
        match self.line {
            Line::Fresh => {
                self.line = if level == rest {
                    Line::Rest { since: at }
                } else {
                    Line::Held
                };
            }
            Line::Held if level == rest => self.settle(at),
            Line::Away { since } if level == rest => {
                let width = at.as_ps().saturating_sub(since.as_ps());
                call(dev, !rest, width);
                self.settle(at);
            }
            Line::Rest { since } if level != rest => {
                debug_assert!(
                    self.idle_at.is_none_or(|idle| at < idle),
                    "the idle lands before the line leaves rest"
                );
                let width = at.as_ps().saturating_sub(since.as_ps());
                call(dev, rest, width);
                self.idle_at = None;
                self.line = Line::Away { since: at };
            }
            Line::Away { .. } | Line::Held | Line::Rest { .. } => {}
        }
        if passes {
            self.passed(dev);
        }
    }

    /// The pulses from `start` up to `until`, and a level that starts at `until`, as a landing
    /// there would feed it. A held line leaves rest at `start`, so the train's first level is
    /// timed from the record, and a train that opens at rest comes to rest with no pulse. A record
    /// with no levels only says where the line goes, so [`rest`](Self::rest) moves a held line. A
    /// rest that passes its idle time idles there, inside the pulse.
    fn walk(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        start: Time,
        idle: bool,
        pulses: &[(bool, u64)],
        until: Time,
    ) {
        self.restore(dev, start);
        self.idle_at = self.paused.take().or(self.idle_at);
        if let Some(idle_at) = self.idle_at.filter(|&idle_at| idle_at <= start) {
            self.fire(dev, env, idle_at, false);
        }
        if self.line == Line::Fresh {
            self.feed(dev, env, idle, start, true);
        }
        if self.line == Line::Held {
            match pulses.first() {
                Some(&(level, _)) if level == D::IDLE.level => self.settle(start),
                Some(_) => self.line = Line::Away { since: start },
                None => {}
            }
        }
        self.levels(dev, env, start, pulses, start, until);
    }

    /// The levels of a record that started at `start`, from `from` up to `until`.
    fn levels(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        start: Time,
        pulses: &[(bool, u64)],
        from: Time,
        until: Time,
    ) {
        let (from_ps, until_ps) = (from.as_ps(), until.as_ps());
        let mut t = start.as_ps();
        for &(level, ps) in pulses {
            if t > until_ps {
                break;
            }
            let next = t.saturating_add(ps);
            if t >= from_ps || next > from_ps {
                self.feed(dev, env, level, Time::from_ps(t.max(from_ps)), true);
                if let Some(idle_at) = self.idle_at
                    && idle_at.as_ps() <= next.min(until_ps)
                {
                    self.fire(dev, env, idle_at, false);
                }
            }
            t = next;
        }
    }

    /// The part of a record sent from `read_to` to `until`, when part of it is read already or
    /// went by before the supply rose. A line first read inside the record stands at the level
    /// the record has there, not at the one its pin rests at.
    fn resume(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        start: Time,
        pulses: &[(bool, u64)],
        until: Time,
    ) {
        self.idle_at = self.paused.take().or(self.idle_at);
        if self.idle_at.is_none() && !matches!(self.line, Line::Away { .. }) {
            self.line = Line::Fresh;
        }
        self.undo = None;
        self.levels(dev, env, start, pulses, self.read_to, until);
    }

    /// The line back at `idle`, the record's own idle level, at its end. A level a pulse began
    /// keeps its start.
    fn rest(&mut self, dev: &mut Hosting<D>, env: Env<'_>, idle: bool, at: Time) {
        let leaves = idle != D::IDLE.level && matches!(self.line, Line::Rest { .. });
        self.feed(dev, env, idle, at, true);
        if leaves {
            self.line = Line::Held;
        }
    }

    fn land(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        start: Time,
        idle: bool,
        pulses: &[(bool, u64)],
        end: Time,
    ) {
        if start < self.read_to {
            self.resume(dev, env, start, pulses, end);
        } else {
            self.walk(dev, env, start, idle, pulses, end);
        }
        self.rest(dev, env, idle, end);
    }
}

impl<D: PulseTarget> Port<D> for Pulse<D> {
    const PINS: usize = D::OPEN_DRAIN as usize;

    fn drive(&self, image: &mut [Drive]) {
        if D::OPEN_DRAIN {
            image[0] = if self.low { Drive::Low } else { Drive::Off };
        }
    }

    fn due_at(&self) -> Option<Time> {
        [
            self.idle_at,
            self.playing.as_ref().map(|playing| playing.next),
            self.relay.as_ref().and_then(|relay| relay.due),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn take_due(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time) -> bool {
        self.play(at);
        let idles = self.idle_at == Some(at);
        if !self.linked {
            self.fire(dev, env, at, true);
        }
        let Some(relay) = &mut self.relay else {
            return idles && self.linked;
        };
        let due = relay.due == Some(at);
        if due {
            relay.due = None;
        }
        due || (idles && (self.linked || relay.holds(at)))
    }

    fn idle_linked(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time) -> bool {
        let idles = self.linked && self.idle_at == Some(at);
        if idles {
            self.fire(dev, env, at, true);
        }
        idles
    }

    fn input(&mut self, dev: &mut Hosting<D>, env: Env<'_>, at: Time, levels: &[bool]) {
        let watches = if self.supply.is_some() { 2 } else { 1 };
        let pulled_low = levels.get(watches).copied().unwrap_or(false);
        assert!(
            levels.len() <= watches + 1,
            "a pulse target watches one line"
        );
        let taken_low = pulled_low && !self.pulled_low;
        self.pulled_low = pulled_low;
        self.undo = None;
        if let Some(watch) = self.supply {
            if !levels[watch] {
                self.powered = false;
                self.line = Line::Fresh;
                self.idle_at = None;
                self.paused = None;
                self.playing = None;
                self.low = false;
                dev.clear_latched();
                if let Some(relay) = &mut self.relay {
                    relay.lose(at);
                }
                return;
            }
            if !self.powered {
                self.powered = true;
                self.read_to = at;
                self.line = Line::Fresh;
                self.idle_at = None;
            }
        }
        let level = if self.linked { self.heard } else { levels[0] };
        // A line nothing drives reads low inside the guaranteed band. When an output then pulls it
        // low, what the wire still holds may read high until it drains. An output that pulls low
        // starts no high, so no edge starts this one.
        if taken_low
            && level
            && level != D::IDLE.level
            && !self.linked
            && matches!(self.line, Line::Rest { .. })
        {
            self.line = Line::Held;
            self.idle_at = None;
        }
        let carries = self.relay.as_ref().is_some_and(Relay::carries);
        self.feed(dev, env, level, at, carries);
        if let Some(relay) = &mut self.relay
            && relay.edges.len() >= FULL
        {
            relay.due = Some(Time::from_ps(at.as_ps() + 1));
        }
    }

    fn supply_released(&mut self, dev: &mut Hosting<D>) {
        if self.supply.is_none() {
            return;
        }
        self.undo = None;
        self.powered = false;
        self.line = Line::Fresh;
        self.idle_at = None;
        self.playing = None;
        self.low = false;
        dev.clear_latched();
    }

    fn claim(&mut self, dev: &mut Hosting<D>, at: Time) {
        let Some((start, train)) = dev.take_queued() else {
            return;
        };
        assert!(
            D::OPEN_DRAIN,
            "only a pulse target on an open-drain line queues a train"
        );
        assert!(
            self.playing.is_none(),
            "a device queues a train after its last one ends"
        );
        assert!(start > at, "a train starts after the call that queues it");
        self.playing = Some(Playing {
            levels: train.pulses,
            k: 0,
            next: start,
        });
    }

    fn take_records(
        &mut self,
        dev: &mut Hosting<D>,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        _answers: &mut Answers,
    ) {
        debug_assert!(
            !D::OPEN_DRAIN,
            "an open-drain line is read from its watch, not from records"
        );
        for row in records {
            let RecordKind::Pulses { pulses, .. } = &row.record.kind else {
                continue;
            };
            debug_assert_eq!(row.record.end, at);
            self.heard = pulses.idle;
            if !self.powered {
                continue;
            }
            self.land(dev, env, row.record.start, pulses.idle, &pulses.pulses, at);
        }
    }

    fn cut_record(&mut self, dev: &mut Hosting<D>, env: Env<'_>, by: Time, record: &Record) {
        let RecordKind::Pulses { pulses, .. } = &record.kind else {
            return;
        };
        debug_assert!(by < record.end);
        if !self.powered || by < record.start {
            return;
        }
        if record.start < self.read_to {
            self.resume(dev, env, record.start, &pulses.pulses, by);
        } else {
            self.walk(dev, env, record.start, pulses.idle, &pulses.pulses, by);
        }
        self.read_to = by;
        self.paused = self.idle_at.take();
    }

    fn relay(&self) -> Option<&Relay> {
        self.relay.as_ref()
    }

    fn relay_mut(&mut self) -> Option<&mut Relay> {
        self.relay.as_mut()
    }

    fn link(&mut self) {
        self.linked = true;
    }

    fn stands_at(&mut self, level: bool) {
        self.heard = level;
    }
}
