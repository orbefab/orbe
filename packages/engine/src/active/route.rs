//! Record routing. A `Pulses` or `Spi` record carries no pin edges, so it reaches its takers
//! only on a line the model can read without them, and only when what those takers would read
//! is what the record says.
//!
//! A line is the record's net and every net it reaches through resistors, stopping at fixed
//! supply and ground rails. It may hold only the sender's own pin, pins that take that record
//! kind, and resistors, so a series resistor or a pull-up or pull-down is fine. On an SPI line,
//! an LED fed from the sender's pin through a resistor whose net holds nothing else, back to
//! the sender's own supply or ground, reads nothing and is fine too, as the Nano's L LED on SCK
//! is, and so is a capacitor to a rail that [`capacitors`] finds small enough for the record's
//! clock. Anything else on it, such as a transistor or another chip's pin, would miss the edges,
//! and the first such record ends the run with `chip.link_unsupported`.
//!
//! An SPI target whose CS is on another net than the record's, such as a CS the firmware drives
//! as a GPIO, takes the record while its CS reads low at the record's end, and not while it
//! reads high. A CS between its VIL and VIH warns `chip.link_levels` and takes nothing. A shift
//! register that shifts on every clock whatever its CS reads, such as a MAX7219, takes every
//! record on its clock line, and its CS is a latch whose edges the run solves.
//!
//! Each record that passes is then held to the levels it implies. The sender's high and low,
//! from its output stage through the line's resistors and LED loads to the rails as the
//! solution holds them at the record's end, should each read as that level at every taker's
//! input, within the input's rating. On an SPI clock or data line the level a taker reads is
//! the one the line reaches half a clock period after the other level, into the capacitance of
//! the chip pins on the taker's net and of its wiring, as the edge check counts them in
//! `crate::edges`, since the line must settle inside that half period for the taker to read it.
//! On a pulse line it is the one the line reaches in the train's shortest whole pulse.
//! A level that fails warns `chip.link_levels`, which names the net, the level and the limit,
//! and the run goes on. A taker that would not read a level as sent, past its
//! VIH or VIL, does not take the record, as the part ignores data it cannot read. Nor does a
//! taker whose supply is below what it reads at, as an unpowered part reads nothing, and that
//! warns nothing but its input rating. What it reads at is its model's own powered state:
//! the level of the supply watch it powers on and off by, release band and all, or the floor
//! it reads its supply against at each landing. A model with neither reads at its part's rated
//! minimum supply. The other takers on the line still take it. MISO on a read is driven by the
//! target, so it keeps the stricter rule: its net holds only the two pins and pulls to a fixed
//! rail.
//!
//! A `Duty` record drives real pin edges too, so its line is not restricted, and it reaches a
//! taker anywhere on its line, as a pulse record does. It is held to the same levels, each
//! level it carries alone: a duty of 0 has no high and a full duty no low. A taker that would
//! not read one, or whose supply is under what it reads at, does not take it, as an unpowered
//! module's backlight stays dark. Parts other than resistors on its line are left out of the
//! levels.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use orbe_model::{Miso, Time};

use crate::active::pulse::Relay;
use crate::active::{Chip, Core, Floor, InputLevels, Output, SpiTarget, Takes};
use crate::device::sd_card;
use crate::diagnostic::{
    Diagnostic, InputKind, InputLevel, LinkKind, LinkLevel, LinkLevels, LinkLimit, ProtocolRule,
};
use crate::link::{Record, RecordKind};
use crate::mna::Solution;
use crate::name::{Name, Ref};
use crate::netlist::{Model, NetId, Netlist, PartId, Rating};
use crate::newton::{Circuit, Side};
use crate::ratings::{Ceiling, PinCurrent};
use crate::semiconductor::junction::Shockley;
use crate::watch::Levels;

/// Which signal an active line carries.
#[derive(Clone, Copy)]
enum Line {
    Pulses,
    SpiCs,
    SpiSclk,
    SpiData,
    Duty,
}

/// What a sender's pin drives a line with.
#[derive(Clone, Copy)]
struct Drive {
    /// Volt, the source behind `resistance`.
    volts: f64,
    /// Ohm.
    resistance: f64,
    /// Ohm to the sender's `VCC` and again to its `GND`, when the pin leaks.
    leakage: Option<(f64, f64, f64)>,
}

/// What a netlist part that takes records reads, and the supply it reads at.
#[derive(Clone, Copy)]
struct Taker {
    input: InputLevels,
    reads_at: ReadsAt,
}

/// The supply a taker reads at, as its model powers on and off.
#[derive(Clone, Copy)]
enum ReadsAt {
    /// While the watch at this index, in the circuit's order, reads high.
    Watch(usize),
    /// At and above this many volts over its ground: the model's own floor, or else its part's
    /// rated minimum supply on `VCC`.
    Volts(f64),
    /// At any supply over its ground, when it has neither.
    Any,
}

/// The solution and the watch levels a landing settled on.
#[derive(Clone, Copy)]
pub(crate) struct Landed<'a> {
    pub(crate) x: &'a Solution,
    pub(crate) levels: &'a Levels,
    /// When each framed SPI target's `CS` last changed, as [`Routing::note_cs`] keeps it.
    pub(crate) cs_moved: &'a [Option<CsMove>],
}

/// A change of a framed SPI target's `CS`.
#[derive(Clone, Copy)]
pub(crate) struct CsMove {
    at: Time,
    /// The target ignored its bus then, as [`Routing::ignores_bus`] says.
    ignored: bool,
}

impl Taker {
    /// Volt of its supply over its ground in `x`.
    fn span(&self, x: &Solution) -> f64 {
        x.voltage(self.input.vcc) - x.voltage(self.input.gnd)
    }

    /// Whether its supply in `x` and `levels` lets it read at all, as its model has it.
    fn reads(&self, x: &Solution, levels: &Levels) -> bool {
        match self.reads_at {
            ReadsAt::Watch(k) => levels.of(k..k + 1)[0],
            ReadsAt::Volts(min) => self.span(x) >= min,
            ReadsAt::Any => self.span(x) > 0.0,
        }
    }
}

/// A taker's input and the level it warns at: its net, the level, then its part and pin.
pub(crate) type TakerLevel = (NetId, LinkLevel, PartId, usize);

/// Each level a taker would not read, or its rating would not take, with the input it reaches.
pub(crate) type LevelWarnings = Vec<(TakerLevel, Diagnostic)>;

impl Landed<'_> {
    /// Whether every `CS` stood still through `record`, a sent SPI message, but for its first
    /// clock.
    pub(crate) fn framed(&self, record: &Record) -> bool {
        let sampled = first_clock_end(record);
        let still = |moved: &Option<CsMove>| moved.is_none_or(|moved| moved.at.as_ps() <= sampled);
        sampled > 0 && self.cs_moved.iter().all(still)
    }
}

/// When the first clock of `record`, an SPI message, ends, in ps, and 0 for any other.
fn first_clock_end(record: &Record) -> u64 {
    let RecordKind::Spi { spi, .. } = &record.kind else {
        return 0;
    };
    let clock = 1_000_000_000_000 / u64::from(spi.clock_hz.max(1));
    record.start.as_ps().saturating_add(clock)
}

/// Whether [`Routing::check`] finds the same of two records of one sender that end on one
/// solution: they differ only in when they ran and in what their bytes hold.
pub(crate) fn checks_alike(a: &Record, b: &Record) -> bool {
    let (
        RecordKind::Spi {
            spi: x,
            nets: x_nets,
            pins: x_pins,
            bang: x_bang,
        },
        RecordKind::Spi {
            spi: y,
            nets: y_nets,
            pins: y_pins,
            bang: y_bang,
        },
    ) = (&a.kind, &b.kind)
    else {
        return false;
    };
    let lanes = |spi: &orbe_model::Spi| spi.phases.iter().map(|phase| phase.lanes.count()).max();
    let none = |miso: Miso| miso == Miso::None;
    (a.peripheral, a.pin) == (b.peripheral, b.pin)
        && (x_nets, x_pins) == (y_nets, y_pins)
        && (x.clock_hz, x.lanes, x.cs) == (y.clock_hz, y.lanes, y.cs)
        && none(x.miso) == none(y.miso)
        && lanes(x) == lanes(y)
        && x_bang.is_some() == y_bang.is_some()
}

/// What [`Routing::check`] found on a record's lines.
#[derive(Default)]
pub(crate) struct Checked {
    /// The pin on a line that would miss the record, which ends the run.
    pub(crate) fault: Option<Diagnostic>,
    /// Each level a taker would not read, or its rating would not take, with the input it reaches.
    pub(crate) levels: LevelWarnings,
    /// The takers that would not read a level as sent, and the SPI targets framed by their
    /// own `CS` that it does not select. They do not take the record.
    pub(crate) refused: Vec<PartId>,
    /// A target its `CS` does not select holds the record's MISO low.
    pub(crate) miso_held: bool,
    /// The high of a `Pulses` record at each pin that takes one: the pin, its volts over its
    /// part's ground, and its part's supply.
    pub(crate) highs: Vec<(Ref, f64, f64)>,
}

impl Checked {
    /// Whether the taker on netlist part `part` takes the record.
    pub(crate) fn takes(&self, part: Option<PartId>) -> bool {
        part.is_none_or(|part| !self.refused.contains(&part))
    }

    fn refuse(&mut self, part: PartId) {
        if !self.refused.contains(&part) {
            self.refused.push(part);
        }
    }
}

/// Precomputed net incidence, fixed rails, lines and record-taking pins for fast routing checks.
#[derive(Default)]
pub(crate) struct Routing {
    /// Indexed by `NetId::index()`. True for ground, DC voltage-source pins, and linear
    /// regulator output/ground pins. A fixed rail is one a line's resistors cannot move, not
    /// one at a set voltage: [`Self::solve`] holds it where the run has it at each record. A
    /// regulator in dropout still holds its output, through its dropout resistance, at the
    /// voltage its input leaves it.
    fixed_rails: Vec<bool>,
    /// Indexed by `NetId::index()`. Every `(part, pin_index)` wired to that net, in part order
    /// then pin order.
    net_pins: Vec<Vec<(PartId, usize)>>,
    /// Indexed by `NetId::index()`. The index in `lines` of the line the net is on.
    line_of: Vec<usize>,
    /// Each line's nets in index order. A fixed rail is a line of its own.
    lines: Vec<Vec<NetId>>,
    /// Netlist parts that take `Spi` records, with package pin indices `[CS, SCLK, D0..D3]`.
    spi_targets: Vec<(PartId, [usize; 6])>,
    /// The watch on each of `spi_targets`' `CS`, in the circuit's order, `None` for a shifter.
    cs_watches: Vec<Option<usize>>,
    /// The watch on each of `spi_targets`' reset pin, where it has one.
    reset_watches: Vec<Option<usize>>,
    /// The SPI targets that shift on every clock whatever their `CS` reads, which no `CS`
    /// frames.
    shifters: Vec<PartId>,
    /// The SD cards that hold `DO` on a net another chip answers on.
    holders: Vec<PartId>,
    /// Netlist parts that take `Pulses` records, with their `Pulses` input package pin index.
    pulses_targets: Vec<(PartId, usize)>,
    /// What each netlist part that takes records reads on its record inputs.
    levels: Vec<(PartId, Taker)>,
    /// Netlist parts that take `Duty` records, with their `Duty` input package pin index.
    duty_targets: Vec<(PartId, usize)>,
    /// The output pins of each netlist part that sends records.
    outputs: Vec<(PartId, Output)>,
    /// Each LED a resistor feeds from a net, which an SPI line holds as it holds a resistor.
    led_loads: Vec<LedLoad>,
    /// The capacitors on each line in `lines` that a chip's SPI messages run past, as
    /// [`capacitors`] says, and `None` where one there needs the edges.
    capacitors: Vec<Option<Held>>,
}

impl Routing {
    pub(crate) fn new(circuit: &Circuit, has_senders: bool) -> Routing {
        if !has_senders {
            return Routing::default();
        }
        let net_count = circuit.netlist.nets().len();
        let fixed_rails = fixed_rails(&circuit.netlist);
        let mut net_pins = vec![Vec::new(); net_count];
        for (part_id, part) in circuit.netlist.parts() {
            for (pin_idx, &net) in part.model.pins().iter().enumerate() {
                net_pins[net.index()].push((part_id, pin_idx));
            }
        }
        let (line_of, lines) = lines(&circuit.netlist, &fixed_rails);
        let mut spi_targets = Vec::new();
        let mut cs_watches = Vec::new();
        let mut reset_watches = Vec::new();
        let mut shifters = Vec::new();
        let mut holders = Vec::new();
        let mut pulses_targets = Vec::new();
        let mut levels = Vec::new();
        let mut duty_targets = Vec::new();
        let mut outputs = Vec::new();
        for (k, chip) in circuit.actives.iter().enumerate() {
            let Some(part) = chip.part else {
                continue;
            };
            if let Some(target) = chip.takes.spi
                && let Some(pins) = target.pins
            {
                spi_targets.push((part, pins));
                let watch = |own: usize| circuit.active_watches(k).start + own;
                cs_watches.push(target.cs_watch.map(watch));
                reset_watches.push(target.reset_watch.map(watch));
                if target.shifts.is_some() {
                    shifters.push(part);
                }
                if let Some((_, card)) = sd_card::card(&circuit.netlist, chip)
                    && card.holds_output
                    && sd_card::shares_do(&circuit.actives, part, card)
                {
                    holders.push(part);
                }
            }
            if let Some(pin) = chip.takes.pulses_pin {
                pulses_targets.push((part, pin));
            }
            if let Some(input) = chip.takes.levels {
                let reads_at = match input.floor {
                    Floor::Watch(own) => ReadsAt::Watch(circuit.active_watches(k).start + own),
                    Floor::Volts(min) => ReadsAt::Volts(min),
                    Floor::Rated => rated_supply_min(&circuit.netlist, part, &input)
                        .map_or(ReadsAt::Any, ReadsAt::Volts),
                };
                levels.push((part, Taker { input, reads_at }));
            }
            if let Some(pin) = chip.takes.duty_pin {
                duty_targets.push((part, pin));
            }
            if chip.sends {
                outputs.extend(chip.outputs.iter().map(|output| (part, output.clone())));
            }
        }
        let led_loads = led_loads(&circuit.netlist);
        let net_lines = NetLines::new(&circuit.netlist);
        let mut held = vec![Some(Held::default()); lines.len()];
        for chip in circuit.actives.iter().filter(|chip| chip.sends) {
            for output in &chip.outputs {
                let own = capacitors(&circuit.netlist, &net_lines, &led_loads, chip, output);
                let line = &mut held[line_of[output.pin.index()]];
                *line = own.zip(*line).map(|(a, b)| Held {
                    farads: a.farads,
                    gap: a.gap.max(b.gap),
                });
            }
        }
        Routing {
            fixed_rails,
            net_pins,
            line_of,
            lines,
            spi_targets,
            cs_watches,
            reset_watches,
            shifters,
            holders,
            pulses_targets,
            levels,
            duty_targets,
            outputs,
            led_loads,
            capacitors: held,
        }
    }

    /// When each framed SPI target's `CS` last changed, before any did.
    pub(crate) fn cs_still(&self) -> Vec<Option<CsMove>> {
        vec![None; self.cs_watches.len()]
    }

    /// Notes in `moved` each framed SPI target whose `CS` changes at `at`.
    pub(crate) fn note_cs(
        &self,
        moved: &mut [Option<CsMove>],
        at: Time,
        x: &Solution,
        before: &Levels,
        after: &Levels,
    ) {
        for (target, (moved, watch)) in moved.iter_mut().zip(&self.cs_watches).enumerate() {
            if let Some(k) = *watch
                && before.of(k..k + 1) != after.of(k..k + 1)
            {
                let ignored = self.ignores_bus(target, x, after);
                *moved = Some(CsMove { at, ignored });
            }
        }
    }

    /// Whether the `target`th SPI target takes nothing from its bus: its reset pin reads low, as
    /// an ST7789V's `RESX` does (v1.6, section 9.1.1), or its supply does not let it read.
    fn ignores_bus(&self, target: usize, x: &Solution, levels: &Levels) -> bool {
        self.reset_watches[target].is_some_and(|k| !levels.of(k..k + 1)[0])
            || (self.taker(self.spi_targets[target].0)).is_some_and(|taker| !taker.reads(x, levels))
    }

    /// The diagnostic that ends the run if any active net of `record` reaches a pin that will
    /// not receive the record faithfully, and otherwise each level a taker would not read or
    /// its rating would not take with the rails at `landed`, and the takers that do not take
    /// the record for it. Without `landed` only the lines are checked. `Duty` records also
    /// drive real pin edges, so their lines are not restricted, but their levels are checked
    /// as the others' are.
    pub(crate) fn check(
        &self,
        netlist: &Netlist,
        sender: Option<PartId>,
        record: &Record,
        at: Time,
        landed: Option<Landed<'_>>,
    ) -> Checked {
        let mut checked = Checked::default();
        let Some(sender) = sender else {
            return checked;
        };
        if let RecordKind::Duty { duty, net } = &record.kind {
            // A released pin is a plain level again, whose levels the pins themselves carry.
            if let (Some(landed), Some(duty)) = (landed, duty) {
                let sent = Sent {
                    sender,
                    pin: record.pin,
                    net: *net,
                    peripheral: record.peripheral,
                    line: Line::Duty,
                    at,
                    high: duty.duty > 0,
                    low: u64::from(duty.duty) < 1 << duty.resolution,
                    settle: None,
                    gap: None,
                };
                let nets = &self.lines[self.line(*net)][..];
                self.check_levels(netlist, &sent, nets, landed, &mut checked);
            }
            return checked;
        }
        // An I2C record runs only on a bus the build armed, whose lines hold nothing but the
        // sender's pins, its targets' and pull-ups, as `crate::mcu::i2c_records` says.
        if let RecordKind::I2c { .. } = &record.kind {
            return checked;
        }
        checked.fault = self.check_lines(netlist, sender, record, at, landed, &mut checked);
        if checked.fault.is_some() {
            checked.levels.clear();
            checked.refused.clear();
        } else if let Some(landed) = landed {
            self.frame_by_cs(netlist, sender, record, at, landed, &mut checked);
        }
        checked
    }

    /// Refuses each SPI target on `record`'s `SCLK` line whose `CS` is off the record's own
    /// `CS` line, such as one a GPIO drives while the host drives no `CS` of its own, unless
    /// its `CS` reads low at `landed`, as a target on the bench takes the clocks only while
    /// selected. A `CS` that changed inside the transfer refuses it too, and warns: the target
    /// took a part of the clocks, and a record has no part. One that ignored its bus at that
    /// change and at the end, as in reset, took none. An SD card part that holds `DO` all the time
    /// holds the record's MISO then. A `CS` that reads neither low nor high also warns
    /// `chip.link_levels`. A shift register takes the clocks whatever its `CS` reads, so none
    /// frames it.
    fn frame_by_cs(
        &self,
        netlist: &Netlist,
        sender: PartId,
        record: &Record,
        at: Time,
        landed: Landed<'_>,
        checked: &mut Checked,
    ) {
        let RecordKind::Spi { nets, pins, .. } = &record.kind else {
            return;
        };
        // A record starts with its first clock, after any time the host holds for `CS`. A `CS`
        // that falls within that clock, as its edge ends, is still set up in time.
        let sampled = first_clock_end(record);
        let (Some(sclk), Some(sclk_pin)) = (nets.sclk, pins.sclk) else {
            return;
        };
        let x = landed.x;
        for (k, (&(part, target), moved)) in
            (self.spi_targets.iter().zip(landed.cs_moved)).enumerate()
        {
            let wired = netlist.part(part).model.pins();
            let cs = wired[target[0]];
            if self.line(wired[target[1]]) != self.line(sclk)
                || nets.cs.is_some_and(|own| self.line(own) == self.line(cs))
                || self.shifters.contains(&part)
            {
                continue;
            }
            let Some(taker) = self.taker(part) else {
                checked.refuse(part);
                continue;
            };
            if let Some(moved) = moved.filter(|moved| moved.at.as_ps() > sampled)
                && !(moved.ignored && self.ignores_bus(k, x, landed.levels))
            {
                checked.refuse(part);
                let cut = Diagnostic::ChipProtocol {
                    part: Ref::Part(netlist.part(part).name.clone()),
                    at: moved.at,
                    rule: ProtocolRule::CsInTransfer,
                };
                let input = (cs, LinkLevel::Low, part, target[0]);
                checked.levels.push((input, cut));
                continue;
            }
            let input = &taker.input;
            let span = taker.span(x);
            let volts = x.voltage(cs) - x.voltage(input.gnd);
            if volts <= input.low_at(span) {
                continue;
            }
            checked.refuse(part);
            if let Model::Chip(crate::netlist::Chip::SdCard(card)) = &netlist.part(part).model
                && nets.data[1].is_some_and(|miso| sd_card::holds(card, miso))
                && taker.reads(landed.x, landed.levels)
            {
                checked.miso_held = true;
                if self.holders.contains(&part) {
                    let held = Diagnostic::ChipProtocol {
                        part: Ref::Part(netlist.part(part).name.clone()),
                        at,
                        rule: ProtocolRule::MisoHeld,
                    };
                    let input = (cs, LinkLevel::High, part, target[0]);
                    checked.levels.push((input, held));
                }
            }
            if volts <= input.high_at(span) {
                let sent = Sent {
                    sender,
                    pin: sclk_pin,
                    net: sclk,
                    peripheral: record.peripheral,
                    line: Line::SpiCs,
                    at,
                    high: false,
                    low: true,
                    settle: None,
                    gap: None,
                };
                let diagnostic = Diagnostic::ChipLinkLevels(Box::new(LinkLevels {
                    pin: sent.pin_ref(netlist),
                    other: pin_ref(netlist, part, target[0]),
                    net: Ref::Net(netlist.net_name(cs).clone()),
                    at,
                    peripheral: record.peripheral,
                    kind: LinkKind::Spi,
                    level: LinkLevel::Low,
                    volts,
                    limit: LinkLimit::Vil,
                    limit_volts: input.low_at(span),
                }));
                let input = (cs, LinkLevel::Low, part, target[0]);
                checked.levels.push((input, diagnostic));
            }
        }
    }

    /// The first pin on `record`'s lines that would miss it, gathering into `checked` the
    /// levels its takers would not read on the lines before.
    fn check_lines(
        &self,
        netlist: &Netlist,
        sender: PartId,
        record: &Record,
        at: Time,
        landed: Option<Landed<'_>>,
        checked: &mut Checked,
    ) -> Option<Diagnostic> {
        let settle = match &record.kind {
            RecordKind::Spi { spi, .. } => Some(0.5 / f64::from(spi.clock_hz)),
            RecordKind::Pulses { pulses, .. } => {
                shortest_pulse(&pulses.pulses).map(|ps| ps as f64 * 1e-12)
            }
            RecordKind::Duty { .. } | RecordKind::I2c { .. } => None,
        };
        // A level the line already stood at when the record began was read when it came.
        let (high, low) = match &record.kind {
            RecordKind::Pulses { pulses, .. } => {
                let comes = |level: bool| {
                    pulses.pulses.iter().any(|&(at, _)| at == level)
                        || (pulses.idle == level && !pulses.pulses.is_empty())
                };
                (comes(true), comes(false))
            }
            _ => (true, true),
        };
        let mut lane = |pin: &'static str, net: NetId, line: Line, through: bool| {
            self.check_line(
                netlist,
                Sent {
                    sender,
                    pin,
                    net,
                    peripheral: record.peripheral,
                    line,
                    at,
                    high,
                    low,
                    settle: settle.filter(|_| !matches!(line, Line::SpiCs)),
                    gap: settle,
                },
                through,
                landed,
                checked,
            )
        };
        match &record.kind {
            RecordKind::Duty { .. } => unreachable!("a duty record's line is not restricted"),
            RecordKind::I2c { .. } => {
                unreachable!("an I2C record's lines are armed when the run is built")
            }
            RecordKind::Pulses { net, .. } => lane(record.pin, *net, Line::Pulses, true),
            RecordKind::Spi {
                spi, nets, pins, ..
            } => {
                let read = if spi.miso == Miso::None { 1 } else { 2 };
                let used = spi
                    .phases
                    .iter()
                    .map(|phase| phase.lanes.count())
                    .chain([spi.lanes.count(), read])
                    .max()
                    .unwrap_or(1);
                if let (Some(net), Some(pin)) = (nets.cs, pins.cs)
                    && let Some(d) = lane(pin, net, Line::SpiCs, true)
                {
                    return Some(d);
                }
                if let (Some(net), Some(pin)) = (nets.sclk, pins.sclk)
                    && let Some(d) = lane(pin, net, Line::SpiSclk, true)
                {
                    return Some(d);
                }
                for k in 0..usize::from(used) {
                    // D1 carries what a read reads, which the target drives.
                    let driven = !(k == 1 && spi.miso != Miso::None);
                    if let (Some(net), Some(pin)) = (nets.data[k], pins.data[k])
                        && let Some(d) = lane(pin, net, Line::SpiData, driven)
                    {
                        return Some(d);
                    }
                }
                None
            }
        }
    }

    /// `record` as the chip that `takes` it reads it, with each net it shares with the chip's
    /// own record pin through a line's resistors put on the chip's own net. `None` when the
    /// chip does not take it. `part` is the chip's netlist part, which names its data pins.
    pub(crate) fn seen_by<'a>(
        &self,
        netlist: &Netlist,
        part: Option<PartId>,
        takes: Takes,
        record: &'a Record,
    ) -> Option<Cow<'a, Record>> {
        let same = |a: NetId, b: NetId| a == b || self.line(a) == self.line(b);
        match &record.kind {
            RecordKind::I2c { scl, sda, .. } => {
                let take = takes.i2c?;
                (same(take.scl, *scl) && same(take.sda, *sda)).then_some(Cow::Borrowed(record))
            }
            RecordKind::Duty { net, .. } => {
                let own = takes.duty.filter(|&own| same(own, *net))?;
                if own == *net {
                    return Some(Cow::Borrowed(record));
                }
                let mut seen = record.clone();
                if let RecordKind::Duty { net, .. } = &mut seen.kind {
                    *net = own;
                }
                Some(Cow::Owned(seen))
            }
            RecordKind::Pulses { net, .. } => {
                let own = takes.pulses.filter(|&own| same(own, *net))?;
                if own == *net {
                    return Some(Cow::Borrowed(record));
                }
                let mut seen = record.clone();
                if let RecordKind::Pulses { net, .. } = &mut seen.kind {
                    *net = own;
                }
                Some(Cow::Owned(seen))
            }
            RecordKind::Spi { nets, .. } => {
                let target = takes.spi?;
                if !same(target.sclk, nets.sclk?) {
                    return None;
                }
                // A netlist target whose `CS` is off the record's own takes it framed by its
                // own `CS`, which [`Routing::check`] read. A test's target reads no level.
                if part.is_none() && !nets.cs.is_some_and(|cs| same(target.cs, cs)) {
                    return None;
                }
                let data = match (part, target.pins) {
                    (Some(part), Some(pins)) => {
                        let model = netlist.part(part).model.pins();
                        [2, 3, 4, 5].map(|k| Some(model[pins[k]]))
                    }
                    _ => [None; 4],
                };
                let mapped = data
                    .iter()
                    .zip(&nets.data)
                    .map(|(&own, &sent)| match (own, sent) {
                        (Some(own), Some(sent)) if same(own, sent) => Some(own),
                        _ => sent,
                    });
                let mut seen_nets = *nets;
                seen_nets.cs = Some(target.cs);
                seen_nets.sclk = Some(target.sclk);
                for (slot, net) in seen_nets.data.iter_mut().zip(mapped) {
                    *slot = net;
                }
                if seen_nets == *nets {
                    return Some(Cow::Borrowed(record));
                }
                let mut seen = record.clone();
                if let RecordKind::Spi { nets, .. } = &mut seen.kind {
                    *nets = seen_nets;
                }
                Some(Cow::Owned(seen))
            }
        }
    }

    /// Whether a netlist part that takes records reads them at levels its line is held to.
    pub(crate) fn has_levels(&self) -> bool {
        !self.levels.is_empty()
    }

    /// The nets of `net`'s line, `net` among them.
    pub(crate) fn nets_with(&self, net: NetId) -> &[NetId] {
        &self.lines[self.line(net)]
    }

    /// The index of `net`'s line, or the net's own index before the lines are built.
    fn line(&self, net: NetId) -> usize {
        self.line_of
            .get(net.index())
            .copied()
            .unwrap_or(net.index())
    }

    /// The first pin on the line of `sent.net` that would miss the record. When none would,
    /// each taker's levels go into `checked`. With `through` false, only `sent.net` itself, its
    /// takers and pulls to a fixed rail may be there, and the levels are not checked.
    fn check_line(
        &self,
        netlist: &Netlist,
        sent: Sent,
        through: bool,
        landed: Option<Landed<'_>>,
        checked: &mut Checked,
    ) -> Option<Diagnostic> {
        let nets = if through {
            &self.lines[self.line(sent.net)][..]
        } else {
            std::slice::from_ref(&sent.net)
        };
        for &net in nets {
            for &(other_part, other_pin) in &self.net_pins[net.index()] {
                let part = netlist.part(other_part);
                let other_pin_name = part.model.pin_names()[other_pin];
                if other_part == sent.sender && other_pin_name == sent.pin {
                    continue;
                }
                if self.takes(other_part, other_pin, sent.line) {
                    continue;
                }
                let resistor = matches!(part.model, Model::Resistor(_));
                if resistor && (through || self.is_pull_resistor(netlist, other_part, net)) {
                    continue;
                }
                if self.lights(&sent, other_part) {
                    continue;
                }
                let capacitor = matches!(part.model, Model::Capacitor(_));
                let held = (self.capacitors[self.line(net)].zip(sent.gap))
                    .filter(|_| through && sent.on_spi() && capacitor);
                if held.is_some_and(|(held, gap)| held.gap <= gap) {
                    continue;
                }
                return Some(Diagnostic::ChipLinkUnsupported {
                    pin: sent.pin_ref(netlist),
                    other: pin_ref(netlist, other_part, other_pin),
                    at: sent.at,
                    peripheral: sent.peripheral,
                    kind: sent.kind(),
                    clock_hz: held.map(|(_, gap)| (0.5 / gap).round() as u32),
                });
            }
        }
        if through && let Some(landed) = landed {
            self.check_levels(netlist, &sent, nets, landed, checked);
        }
        None
    }

    /// Puts into `checked` each taker on the line's `nets` that would not read the sender's
    /// high as high or its low as low, of the levels `sent` carries, or whose input rating
    /// would not take one, and refuses each taker that would read one wrong or whose supply is
    /// too low to read at all.
    fn check_levels(
        &self,
        netlist: &Netlist,
        sent: &Sent,
        nets: &[NetId],
        landed: Landed<'_>,
        checked: &mut Checked,
    ) {
        let x = landed.x;
        let output = self
            .outputs
            .iter()
            .find(|(part, output)| *part == sent.sender && output.pin == sent.net)
            .map(|(_, output)| output);
        let refuse = |checked: &mut Checked, part: PartId| {
            if !checked.refused.contains(&part) {
                checked.refused.push(part);
            }
        };
        let mut solved: Option<(Solved, Solved)> = None;
        for &net in nets {
            for &(part, pin) in &self.net_pins[net.index()] {
                if !self.takes(part, pin, sent.line) {
                    continue;
                }
                let Some(taker) = self.taker(part) else {
                    continue;
                };
                let input = &taker.input;
                let gnd = x.voltage(input.gnd);
                let span = taker.span(x);
                // A taker under the supply it reads at reads nothing, so it takes nothing, and
                // warns only past its input rating.
                let reads = taker.reads(landed.x, landed.levels);
                if !reads {
                    refuse(checked, part);
                }
                let Some(output) = output else {
                    continue;
                };
                let (high, low) = solved.get_or_insert_with(|| {
                    let drive = |high: bool| {
                        let (stage, volts) = if high {
                            (output.high, x.voltage(output.vcc) - output.high.drop)
                        } else {
                            (output.low, x.voltage(output.gnd) + output.low.drop)
                        };
                        Drive {
                            volts,
                            resistance: stage.resistance,
                            leakage: output
                                .leakage
                                .map(|r| (r, x.voltage(output.vcc), x.voltage(output.gnd))),
                        }
                    };
                    (
                        self.solve(netlist, nets, sent, output, drive(true), x),
                        self.solve(netlist, nets, sent, output, drive(false), x),
                    )
                });
                let k = nets.binary_search(&net).expect("the net is on its line");
                // Farad on the taker's net: each chip pin the record reaches there, the
                // sender's among them, and the net's wiring.
                let farads = {
                    let mut parts: Vec<PartId> = (self.net_pins[net.index()].iter())
                        .filter(|&&(other, pin)| {
                            other == sent.sender || self.takes(other, pin, sent.line)
                        })
                        .map(|&(other, _)| other)
                        .collect();
                    parts.sort_unstable();
                    parts.dedup();
                    let pins: f64 = (parts.iter())
                        .map(|&part| netlist.pin_farads(part).unwrap_or(crate::edges::PIN_FARADS))
                        .sum();
                    let loads = self.capacitors[self.line(net)].map_or(0.0, |held| held.farads);
                    pins + netlist.wiring(net) + loads
                };
                let (dc_high, dc_low) = (high.volts[k] - gnd, low.volts[k] - gnd);
                // What the line reaches in the time it has after the other level, through the
                // stage that drives it.
                let settle = |solved: &Solved| {
                    let (Some(time), Some(&ohm)) = (sent.settle, solved.ohms.get(k)) else {
                        return 1.0;
                    };
                    1.0 - libm::exp(-time / (ohm * farads))
                };
                let (rise, fall) = (settle(high), settle(low));
                let seen_high = if rise < 1.0 {
                    dc_low + (dc_high - dc_low) * rise
                } else {
                    dc_high
                };
                let seen_low = if fall < 1.0 {
                    dc_high - (dc_high - dc_low) * fall
                } else {
                    dc_low
                };
                let (high, low) = (dc_high, dc_low);
                if matches!(sent.line, Line::Pulses) {
                    checked
                        .highs
                        .push((pin_ref(netlist, part, pin), high, span));
                }
                let (reads_high, reads_low) = (reads && sent.high, reads && sent.low);
                let breaks = [
                    (reads_high && seen_high <= input.high_at(span)).then_some((
                        LinkLevel::High,
                        seen_high,
                        LinkLimit::Vih,
                        input.high_at(span),
                    )),
                    input
                        .above
                        .map(|ceiling| match ceiling {
                            Ceiling::OverSupply(margin) => span + margin,
                            Ceiling::Fixed(volts) => volts,
                        })
                        .filter(|&max| sent.high && high > max)
                        .map(|max| (LinkLevel::High, high, LinkLimit::Max, max)),
                    (reads_low && seen_low > input.low_at(span)).then_some((
                        LinkLevel::Low,
                        seen_low,
                        LinkLimit::Vil,
                        input.low_at(span),
                    )),
                    input
                        .below
                        .filter(|&margin| sent.low && low < -margin)
                        .map(|margin| (LinkLevel::Low, low, LinkLimit::Min, -margin)),
                ];
                // A level the typical part reads but the sheet does not guarantee is a margin
                // case: the record lands, and the pin warns once.
                if let Some((vil, vih)) = input.band {
                    // A supply that sags may leave a high the line already stood at in the band.
                    let stands_high = reads && (sent.high || matches!(sent.line, Line::Pulses));
                    let held = [
                        (stands_high
                            && seen_high > input.high_at(span)
                            && seen_high < input.at(vih, span))
                        .then_some(seen_high),
                        (reads_low
                            && seen_low <= input.low_at(span)
                            && seen_low > input.at(vil, span))
                        .then_some(seen_low),
                    ];
                    if let Some(volts) = held.into_iter().flatten().next() {
                        let level = if volts > input.high_at(span) {
                            LinkLevel::High
                        } else {
                            LinkLevel::Low
                        };
                        let diagnostic = Diagnostic::ChipInputLevel(Box::new(InputLevel {
                            pin: pin_ref(netlist, part, pin),
                            at: sent.at,
                            volts,
                            kind: InputKind::Held,
                            low: input.at(vil, span),
                            high: input.at(vih, span),
                            fall: input.low_at(span),
                            rise: input.high_at(span),
                        }));
                        checked.levels.push(((net, level, part, pin), diagnostic));
                    }
                }
                for (level, volts, limit, limit_volts) in breaks.into_iter().flatten() {
                    if matches!(limit, LinkLimit::Vih | LinkLimit::Vil) {
                        refuse(checked, part);
                    }
                    let diagnostic = Diagnostic::ChipLinkLevels(Box::new(LinkLevels {
                        pin: sent.pin_ref(netlist),
                        other: pin_ref(netlist, part, pin),
                        net: Ref::Net(netlist.net_name(net).clone()),
                        at: sent.at,
                        peripheral: sent.peripheral,
                        kind: sent.kind(),
                        level,
                        volts,
                        limit,
                        limit_volts,
                    }));
                    checked.levels.push(((net, level, part, pin), diagnostic));
                }
            }
        }
    }

    /// The voltage of each of the line's `nets` while the sender's pin drives `drive`: a nodal
    /// solve of the line's resistors, with each resistor's far end on a fixed rail held where
    /// `x` has it, and on an SPI line each LED load `output` feeds, with its junction's own law
    /// and series resistance. Takers draw no current. On a line whose levels have a time to settle in, each
    /// net's resistance to the sources too, with each LED load left out, which only raises it.
    fn solve(
        &self,
        netlist: &Netlist,
        nets: &[NetId],
        sent: &Sent,
        output: &Output,
        drive: Drive,
        x: &Solution,
    ) -> Solved {
        let n = nets.len();
        let mut g = vec![0.0; n * n];
        let mut b = vec![0.0; n];
        let index = |net: NetId| nets.binary_search(&net).ok();
        let to = |g: &mut [f64], b: &mut [f64], i: usize, ohm: f64, volts: f64| {
            g[i * n + i] += 1.0 / ohm;
            b[i] += volts / ohm;
        };
        let s = index(sent.net).expect("the sender's net is on its line");
        to(&mut g, &mut b, s, drive.resistance, drive.volts);
        if let Some((ohm, vcc, gnd)) = drive.leakage {
            to(&mut g, &mut b, s, ohm, vcc);
            to(&mut g, &mut b, s, ohm, gnd);
        }
        for (i, &net) in nets.iter().enumerate() {
            for &(part, pin) in &self.net_pins[net.index()] {
                let Model::Resistor(resistor) = &netlist.part(part).model else {
                    continue;
                };
                let far = resistor.pins[1 - pin];
                if far == net {
                    continue;
                }
                let ohm = resistor.resistance.read(Side::Before, sent.at);
                match index(far) {
                    // Each resistor inside the line once, from its first pin.
                    Some(j) if pin == 0 => {
                        g[i * n + i] += 1.0 / ohm;
                        g[j * n + j] += 1.0 / ohm;
                        g[i * n + j] -= 1.0 / ohm;
                        g[j * n + i] -= 1.0 / ohm;
                    }
                    Some(_) => {}
                    None => to(&mut g, &mut b, i, ohm, x.voltage(far)),
                }
            }
        }
        let ohms = if sent.settle.is_some() {
            (0..n)
                .map(|k| {
                    let mut g = g.clone();
                    let mut unit = vec![0.0; n];
                    unit[k] = 1.0;
                    gauss(&mut g, &mut unit, n);
                    unit[k]
                })
                .collect()
        } else {
            Vec::new()
        };
        let branches = self.led_branches(netlist, sent, output, x);
        if branches.is_empty() {
            gauss(&mut g, &mut b, n);
            return Solved { volts: b, ohms };
        }
        // Each LED load's resistor joins the pin's net to a net that holds only it and its LED,
        // so the loads draw their current from the pin's net alone. The line is linear past
        // them, so its voltages are those with no load, less its resistance from each net to
        // the pin's net times what the loads draw, which the pin's own voltage sets.
        let mut z = vec![0.0; n];
        z[s] = 1.0;
        let mut gz = g.clone();
        gauss(&mut gz, &mut z, n);
        gauss(&mut g, &mut b, n);
        let draw = |v: f64| {
            branches.iter().fold((0.0, 0.0), |(i, di), branch| {
                let (current, slope) = branch.draw(v);
                (i + current, di + slope)
            })
        };
        let rails = branches.iter().map(|branch| branch.rail);
        let lo = rails.clone().fold(b[s], f64::min);
        let hi = rails.fold(b[s], f64::max);
        let pin = root(lo, hi, |v| {
            let (current, slope) = draw(v);
            (v - b[s] + z[s] * current, 1.0 + z[s] * slope)
        });
        let (current, _) = draw(pin);
        let volts = (b.iter().zip(&z))
            .map(|(&free, &ohm)| free - ohm * current)
            .collect();
        Solved { volts, ohms }
    }

    /// Each LED load on `sent`'s SPI line that `output` feeds, as [`Routing::lights`] admits it.
    fn led_branches(
        &self,
        netlist: &Netlist,
        sent: &Sent,
        output: &Output,
        x: &Solution,
    ) -> Vec<LedBranch> {
        if !sent.on_spi() {
            return Vec::new();
        }
        (self.led_loads.iter())
            .filter(|load| load.on(sent.net, [output.vcc, output.gnd]))
            .map(|load| {
                let Model::Led(led) = &netlist.part(load.led).model else {
                    unreachable!("an LED load is an LED");
                };
                let Model::Resistor(resistor) = &netlist.part(load.resistor).model else {
                    unreachable!("an LED load's resistor is a resistor");
                };
                LedBranch {
                    law: led.law(),
                    ohm: resistor.resistance.read(Side::Before, sent.at)
                        + led.series_resistance.si.get(),
                    forward: led.pins[1] == load.to,
                    rail: x.voltage(load.to),
                }
            })
            .collect()
    }

    /// The supply and ground nets the levels between `parts` are read against.
    pub(crate) fn rails(&self, parts: &BTreeSet<PartId>) -> BTreeSet<NetId> {
        let takers = (self.levels.iter())
            .filter(|(part, _)| parts.contains(part))
            .map(|(_, taker)| [taker.input.vcc, taker.input.gnd]);
        let outputs = (self.outputs.iter())
            .filter(|(part, _)| parts.contains(part))
            .map(|(_, output)| [output.vcc, output.gnd]);
        takers.chain(outputs).flatten().collect()
    }

    fn taker(&self, part: PartId) -> Option<&Taker> {
        self.levels
            .iter()
            .find(|(taker, _)| *taker == part)
            .map(|(_, taker)| taker)
    }

    fn takes(&self, part: PartId, pin: usize, line: Line) -> bool {
        match line {
            Line::Pulses => self.pulses_targets.contains(&(part, pin)),
            Line::SpiCs => self
                .spi_targets
                .iter()
                .any(|&(target, pins)| target == part && pins[0] == pin),
            Line::SpiSclk => self
                .spi_targets
                .iter()
                .any(|&(target, pins)| target == part && pins[1] == pin),
            Line::SpiData => self
                .spi_targets
                .iter()
                .any(|&(target, pins)| target == part && pins[2..6].contains(&pin)),
            Line::Duty => self.duty_targets.contains(&(part, pin)),
        }
    }

    /// Whether `part` is an LED that a resistor feeds from the SPI lane `sent` and that returns
    /// its current to the sender's own `VCC` or `GND`. It shows the level the lane is held at.
    fn lights(&self, sent: &Sent, part: PartId) -> bool {
        if !sent.on_spi() {
            return false;
        }
        let Some((_, output)) = (self.outputs.iter())
            .find(|(sender, output)| *sender == sent.sender && output.pin == sent.net)
        else {
            return false;
        };
        (self.led_loads.iter())
            .any(|load| load.led == part && load.on(sent.net, [output.vcc, output.gnd]))
    }

    /// True for a 2-pin resistor whose other end sits on a fixed supply or ground rail.
    fn is_pull_resistor(&self, netlist: &Netlist, part: PartId, on_net: NetId) -> bool {
        let Model::Resistor(resistor) = &netlist.part(part).model else {
            return false;
        };
        let other = if resistor.pins[0] == on_net {
            resistor.pins[1]
        } else {
            resistor.pins[0]
        };
        other != on_net && self.fixed_rails[other.index()]
    }
}

/// An LED that a resistor feeds from `from`, with nothing but the two of them on the net
/// between them, and its other pin on `to`. It draws current from `from` and reads nothing
/// back, so it shows whatever level `from` holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LedLoad {
    pub(crate) led: PartId,
    pub(crate) resistor: PartId,
    pub(crate) from: NetId,
    pub(crate) to: NetId,
}

impl LedLoad {
    /// Whether it hangs from `net` and returns its current to one of `rails`.
    pub(crate) fn on(&self, net: NetId, rails: [NetId; 2]) -> bool {
        self.from == net && rails.contains(&self.to)
    }

    /// Ampere, the most it carries with `volts` across it, by the LED's own law with nothing but
    /// `ohm`, its resistor's resistance, and the LED's series resistance to hold it.
    pub(crate) fn most_current(&self, netlist: &Netlist, ohm: f64, volts: f64) -> f64 {
        let Model::Led(led) = &netlist.part(self.led).model else {
            unreachable!("an LED load is an LED");
        };
        let branch = LedBranch {
            law: led.law(),
            ohm: ohm + led.series_resistance.si.get(),
            forward: true,
            rail: 0.0,
        };
        branch.draw(volts).0
    }
}

/// Every [`LedLoad`] in `netlist`.
pub(crate) fn led_loads(netlist: &Netlist) -> Vec<LedLoad> {
    let mut net_pins: Vec<Vec<(PartId, usize)>> = vec![Vec::new(); netlist.nets().len()];
    for (id, part) in netlist.parts() {
        for (pin, &net) in part.model.pins().iter().enumerate() {
            net_pins[net.index()].push((id, pin));
        }
    }
    let mut loads = Vec::new();
    for (led, part) in netlist.parts() {
        let Model::Led(junction) = &part.model else {
            continue;
        };
        for (k, &between) in junction.pins.iter().enumerate() {
            let [first, second] = net_pins[between.index()][..] else {
                continue;
            };
            let (resistor, end) = if first == (led, k) { second } else { first };
            let Model::Resistor(r) = &netlist.part(resistor).model else {
                continue;
            };
            let from = r.pins[1 - end];
            let to = junction.pins[1 - k];
            if from != between && to != between {
                loads.push(LedLoad {
                    led,
                    resistor,
                    from,
                    to,
                });
            }
        }
    }
    loads
}

/// A line's voltage at each of its nets, and on a line with a clock each net's resistance to
/// the line's sources.
struct Solved {
    volts: Vec<f64>,
    /// Ohm, by net, or empty on a line with no clock.
    ohms: Vec<f64>,
}

/// An LED load on a line a chip holds at one level while it runs as records, such as a board's
/// LED on an SPI master's `SCK`, as the chip's supply sees it. On the edges the pin spends part
/// of the time at the other level, where the load draws from the supply through the chip's own
/// stage, or draws nothing where the held level lights it. The supply draws that difference,
/// by the share of the time the chip gives for the line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HeldLoad {
    /// The line's index in the shares [`super::Core::held_level`] gives.
    line: usize,
    /// The LED, with its resistor, its series resistance and the chip's stage that lights it,
    /// from the supply over its ground.
    branch: LedBranch,
    /// Volt that stage drops.
    drop: f64,
    /// 1 when the pin's high lights it, -1 when its low does.
    sign: f64,
}

impl HeldLoad {
    /// The load `load` on the pin of `output`, held as line `line`, when one of the pin's
    /// levels lights it: an LED that conducts from the pin to its ground, or from its supply to
    /// the pin. `None` for an LED that neither level lights, or a resistor whose value changes.
    pub(crate) fn new(
        netlist: &Netlist,
        load: &LedLoad,
        output: &Output,
        line: usize,
    ) -> Option<HeldLoad> {
        let Model::Led(led) = &netlist.part(load.led).model else {
            return None;
        };
        let Model::Resistor(resistor) = &netlist.part(load.resistor).model else {
            return None;
        };
        let crate::world::Param::Fixed(ohm) = &resistor.resistance else {
            return None;
        };
        // Its cathode on the rail conducts toward it.
        let toward = led.pins[1] == load.to;
        let (stage, sign) = match (load.to == output.gnd, load.to == output.vcc) {
            (true, _) if toward => (&output.high, 1.0),
            (_, true) if !toward => (&output.low, -1.0),
            _ => return None,
        };
        Some(HeldLoad {
            line,
            branch: LedBranch {
                law: led.law(),
                ohm: stage.resistance + ohm.si.get() + led.series_resistance.si.get(),
                forward: true,
                rail: 0.0,
            },
            drop: stage.drop,
            sign,
        })
    }

    /// The line's index in the held shares.
    pub(crate) fn line(&self) -> usize {
        self.line
    }

    /// Its line's share in `shares`, signed so the supply draws that share of [`Self::draw`].
    pub(crate) fn signed(&self, shares: &[f64]) -> f64 {
        shares.get(self.line).copied().unwrap_or(0.0) * self.sign
    }

    /// Ampere it draws while lit with the supply `volts` over its ground, and its slope.
    pub(crate) fn draw(&self, volts: f64) -> (f64, f64) {
        self.branch.draw(volts - self.drop)
    }
}

/// An LED load as the pin's net sees it: its resistor, then its LED to a rail.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LedBranch {
    law: Shockley,
    /// Ohm, its resistor and its LED's series resistance.
    ohm: f64,
    /// Its anode is on the resistor's side, so it conducts while the pin's net is above `rail`.
    forward: bool,
    /// Volt, where its rail sits.
    rail: f64,
}

impl LedBranch {
    /// Ampere the branch draws from the pin's net at `v` volts, and its slope.
    fn draw(&self, v: f64) -> (f64, f64) {
        let across = if self.forward {
            v - self.rail
        } else {
            self.rail - v
        };
        // The junction takes what the resistance leaves: `vj + i(vj) * ohm = across`.
        let current = |vj: f64| {
            let (id, gd, _, voltage) = self.law.evaluate(vj);
            // Past the law's cap, its linear extension, as a solve stamps it.
            (id + gd * (vj - voltage), gd)
        };
        let vj = root(across.min(0.0), across.max(0.0), |vj| {
            let (i, gd) = current(vj);
            (vj + i * self.ohm - across, 1.0 + gd * self.ohm)
        });
        let (i, gd) = current(vj);
        let slope = gd / (1.0 + gd * self.ohm);
        if self.forward {
            (i, slope)
        } else {
            (-i, slope)
        }
    }
}

/// The root of `f`, which rises across `[lo, hi]` from at most 0 to at least 0, by Newton's
/// steps kept inside the bracket, and halving where a step would leave it. `f` gives its value
/// and its slope.
fn root(mut lo: f64, mut hi: f64, f: impl Fn(f64) -> (f64, f64)) -> f64 {
    let mut x = 0.5 * (lo + hi);
    for _ in 0..200 {
        let (y, slope) = f(x);
        if y == 0.0 {
            return x;
        }
        if y < 0.0 {
            lo = x;
        } else {
            hi = x;
        }
        let step = x - y / slope;
        let next = if slope > 0.0 && step > lo && step < hi {
            step
        } else {
            0.5 * (lo + hi)
        };
        let tolerance = 1e-15 * x.abs().max(1.0);
        if (next - x).abs() <= tolerance || hi - lo <= tolerance {
            return next;
        }
        x = next;
    }
    x
}

/// One record line: who sent it, on which pin and net, and when it ended.
struct Sent {
    sender: PartId,
    pin: &'static str,
    net: NetId,
    peripheral: &'static str,
    line: Line,
    at: Time,
    /// Whether the record carries a high, and a low. A duty of 0 carries no high, and a full
    /// duty no low.
    high: bool,
    low: bool,
    /// Seconds each level has to settle: half the clock's period on an SPI record's clock and
    /// data lines, and the shortest whole pulse on a pulse record's.
    settle: Option<f64>,
    /// Seconds between two edges of an SPI record's clock.
    gap: Option<f64>,
}

impl Sent {
    fn on_spi(&self) -> bool {
        matches!(self.line, Line::SpiCs | Line::SpiSclk | Line::SpiData)
    }

    fn pin_ref(&self, netlist: &Netlist) -> Ref {
        Ref::Pin(
            netlist.part(self.sender).name.clone(),
            Name::new(self.pin).expect("a part pin name is a valid Name"),
        )
    }

    fn kind(&self) -> LinkKind {
        match self.line {
            Line::Pulses => LinkKind::Pulses,
            Line::SpiCs | Line::SpiSclk | Line::SpiData => LinkKind::Spi,
            Line::Duty => LinkKind::Duty,
        }
    }
}

/// The picoseconds of the shortest pulse `train` holds whole, if any. Its first and last pulses
/// may be parts of longer ones, which the records before and after it or the end of the run cut.
fn shortest_pulse(train: &[(bool, u64)]) -> Option<u64> {
    let mut whole: Vec<(bool, u64)> = Vec::with_capacity(train.len());
    for &(level, ps) in train.iter().filter(|&&(_, ps)| ps > 0) {
        match whole.last_mut() {
            Some(last) if last.0 == level => last.1 += ps,
            _ => whole.push((level, ps)),
        }
    }
    let inner = whole.get(1..whole.len().saturating_sub(1))?;
    inner.iter().map(|&(_, ps)| ps).min()
}

/// The highest minimum supply netlist part `part` rates on `input`'s `VCC` over its `GND`.
fn rated_supply_min(netlist: &Netlist, part: PartId, input: &InputLevels) -> Option<f64> {
    let Model::Chip(chip) = &netlist.part(part).model else {
        return None;
    };
    crate::chip::pin_ratings(chip)?
        .supply_mins
        .iter()
        .filter(|min| min.net == input.vcc && min.gnd == input.gnd)
        .map(|min| min.min)
        .reduce(f64::max)
}

fn pin_ref(netlist: &Netlist, part: PartId, pin: usize) -> Ref {
    let part = netlist.part(part);
    Ref::Pin(
        part.name.clone(),
        Name::new(part.model.pin_names()[pin]).expect("a part pin name is a valid Name"),
    )
}

/// Ohm, the most series resistance between a steady source and a rail it still sets, such as an
/// Uno's 5V behind its USB fuse and switch, 0.28 ohm.
const FEED_OHMS: f64 = 1.0;

/// Indexed by `NetId::index()`. True for ground, DC voltage-source pins, linear regulator
/// output and ground pins, and the nets [`fed`] names, the rails a line's resistors cannot move.
fn fixed_rails(netlist: &Netlist) -> Vec<bool> {
    let mut fixed_rails: Vec<bool> = fed(netlist).iter().map(Option::is_some).collect();
    fixed_rails[NetId::GROUND.index()] = true;
    for (_, part) in netlist.parts() {
        match &part.model {
            Model::VoltageSource(vs)
                if vs.voltage.as_steps().is_some_and(|s| s.events().is_empty()) =>
            {
                fixed_rails[vs.pins[0].index()] = true;
                fixed_rails[vs.pins[1].index()] = true;
            }
            Model::LinearRegulator(reg) => {
                // `LinearRegulator::PINS` is `["in", "out", "gnd"]`.
                fixed_rails[reg.pins[1].index()] = true;
                fixed_rails[reg.pins[2].index()] = true;
            }
            _ => {}
        }
    }
    fixed_rails
}

/// Indexed by `NetId::index()`. Volt and ohm, the set voltage of the steady grounded source that
/// feeds each net through the least resistance, at most [`FEED_OHMS`], and that resistance.
fn fed(netlist: &Netlist) -> Vec<Option<(f64, f64)>> {
    let mut fed = vec![None; netlist.nets().len()];
    let mut links = Vec::new();
    for (_, part) in netlist.parts() {
        match &part.model {
            Model::VoltageSource(source) if source.pins[1] == NetId::GROUND => {
                let ohms = (source.series_resistance.as_ref()).map_or(0.0, |ohms| ohms.si.get());
                if let Some(steps) = source.voltage.as_steps()
                    && steps.events().is_empty()
                    && ohms <= FEED_OHMS
                {
                    fed[source.pins[0].index()] = Some((steps.initial().si.get(), ohms));
                }
            }
            Model::Resistor(resistor) => {
                if let Some(ohms) = resistor.resistance.fixed() {
                    let [a, b] = resistor.pins;
                    links.extend([(a, b, ohms.si.get()), (b, a, ohms.si.get())]);
                }
            }
            _ => {}
        }
    }
    // Each step finds a net a shorter path, so it ends.
    while let Some((net, feed)) = links.iter().find_map(|&(from, to, ohms)| {
        let (volts, before) = fed[from.index()]?;
        let total = before + ohms;
        let nearer = fed[to.index()].is_none_or(|(_, now)| total < now);
        (total <= FEED_OHMS && to != NetId::GROUND && nearer).then_some((to, (volts, total)))
    }) {
        fed[net.index()] = Some(feed);
    }
    fed
}

/// A netlist's fixed rails and lines, as [`Routing`] runs a record's line through them, for a
/// chip that decides before the run whether its records reach their takers.
pub(crate) struct NetLines {
    fixed_rails: Vec<bool>,
    fed: Vec<Option<(f64, f64)>>,
    line_of: Vec<usize>,
    lines: Vec<Vec<NetId>>,
}

impl NetLines {
    pub(crate) fn new(netlist: &Netlist) -> NetLines {
        let fixed_rails = fixed_rails(netlist);
        let (line_of, lines) = lines(netlist, &fixed_rails);
        NetLines {
            fixed_rails,
            fed: fed(netlist),
            line_of,
            lines,
        }
    }

    /// Whether `net` is a rail a line's resistors cannot move.
    pub(crate) fn fixed(&self, net: NetId) -> bool {
        self.fixed_rails[net.index()]
    }

    /// Volt, the set voltage of the source that feeds `net` through at most [`FEED_OHMS`].
    pub(crate) fn fed_volts(&self, net: NetId) -> Option<f64> {
        self.fed[net.index()].map(|(volts, _)| volts)
    }

    /// The nets of `net`'s line, `net` among them.
    pub(crate) fn line(&self, net: NetId) -> &[NetId] {
        &self.lines[self.line_of[net.index()]]
    }

    /// Whether `a` and `b` are on one line.
    pub(crate) fn same(&self, a: NetId, b: NetId) -> bool {
        self.line_of[a.index()] == self.line_of[b.index()]
    }
}

/// The capacitors on a line that SPI messages run past.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Held {
    farads: f64,
    /// Second, the shortest gap between two edges of the clock at which a message on the line is
    /// what its edges are, 0 with no capacitor.
    pub(crate) gap: f64,
}

/// The capacitors on the line of `output` of `chip`, where an SPI message on it is what its edges
/// are at some clock: they give the same bytes and no warning. `None` when they may not.
///
/// Each capacitor goes from the line to a rail and is not reversed by the pin's levels. The line
/// is through its edges in a quarter of the clock's shortest gap, as [`crate::edges::quickest`]
/// says, so each level is there long before a taker reads it. The current that charges and
/// empties the capacitors at that clock, by its RMS as the pin's rating has it, keeps to that
/// rating beside the most the line's resistors and LEDs draw. Each edge leaves half of `C V^2`
/// in the pin's stage.
pub(crate) fn capacitors(
    netlist: &Netlist,
    lines: &NetLines,
    loads: &[LedLoad],
    chip: &Chip,
    output: &Output,
) -> Option<Held> {
    let line = lines.line(output.pin);
    let (mut farads, mut amps) = (0.0, 0.0);
    let mut resistors = Vec::new();
    for (id, part) in netlist.parts() {
        let Some(at) = (part.model.pins().iter()).position(|net| line.contains(net)) else {
            continue;
        };
        let far = |pins: [NetId; 2]| Some(pins[1 - at]).filter(|&far| lines.fixed(far));
        match &part.model {
            Model::Capacitor(capacitor) => {
                let to = far(capacitor.pins)?;
                if capacitor.reverse_voltage.is_some() && (at, to) != (0, output.gnd) {
                    return None;
                }
                farads += capacitor.capacitance.si.get();
            }
            Model::Resistor(resistor) => {
                let load = loads.iter().find(|load| load.resistor == id);
                resistors.push((resistor, far(resistor.pins).is_some(), load));
            }
            _ => {}
        }
    }
    if farads == 0.0 {
        return Some(Held::default());
    }
    let Model::Chip(model) = &netlist.part(chip.part?).model else {
        return None;
    };
    let ratings = crate::chip::pin_ratings(model)?;
    let volts = (ratings.windows.iter()).find_map(|window| match window.above {
        Some(Ceiling::Fixed(volts)) if window.net == output.vcc => Some(volts),
        _ => None,
    })?;
    for (resistor, pulls, load) in resistors {
        let ohm = resistor.resistance.fixed()?.si.get();
        amps += match load {
            Some(load) => load.most_current(netlist, ohm, volts),
            None if pulls => volts / ohm,
            None => 0.0,
        };
    }
    let stages = [output.high.resistance, output.low.resistance];
    let mut gap = crate::edges::quickest(netlist, lines, output.pin, stages[0].max(stages[1]))?;
    // The square of the RMS current by the gap. Half of the edges go each way.
    let squares = stages.map(|ohm| farads * volts * volts / (4.0 * ohm));
    let mut under = |square: f64, rating: Option<&Rating>| {
        let Some(rating) = rating else {
            return true;
        };
        let left = rating.si.get() - amps;
        gap = gap.max(square / (left * left));
        left > 0.0
    };
    let rated = match &ratings.pin_current {
        None => true,
        Some(PinCurrent::Each(rating)) => under(squares[0] + squares[1], Some(rating)),
        Some(PinCurrent::Ways(ways)) => {
            let k = chip.outputs.iter().position(|own| own.pin == output.pin)?;
            let mut ways = ways[k].iter().zip(squares);
            ways.all(|(rating, square)| under(square, rating.as_ref()))
        }
    };
    rated.then_some(Held { farads, gap })
}

/// Leaves each TFT on its pins alone where no output of a chip that is a `host` and is on its
/// clock line sends it messages, as `sends` says by the chip's slot and the output. Another MCU
/// on that line has its own say.
pub(crate) fn leave_on_edges(
    lines: &NetLines,
    actives: &mut [Chip],
    host: impl Fn(&Chip) -> bool,
    sends: &[(usize, usize)],
) {
    for k in 0..actives.len() {
        let Some(target) = actives[k].takes.spi.filter(SpiTarget::reads_edges) else {
            continue;
        };
        let drives = |(_, output): &(usize, &Output)| lines.same(output.pin, target.sclk);
        let sent = actives.iter().enumerate().any(|(slot, chip)| {
            let mut own = chip.outputs.iter().enumerate().filter(drives);
            match chip.core {
                Core::Mcu(_) if host(chip) => {
                    own.any(|(output, _)| sends.contains(&(slot, output)))
                }
                Core::Mcu(_) => own.next().is_some(),
                _ => false,
            }
        });
        if !sent {
            crate::device::tft::keep_edges(&mut actives[k]);
        }
    }
}

/// One part that takes `Pulses` records, by its slot, and whether its output and its own line run
/// as records whoever drives the first part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PulseLink {
    pub(crate) slot: usize,
    /// Its output's line goes to the input of one other such part, straight or through resistors
    /// in series, or to nothing. Nothing else is on it, and the same is true of each line after
    /// it. So no part there needs an edge, which a record would bring too late, and nothing
    /// there has a rating or a current that a record would not show.
    pub(crate) carries: bool,
    /// Its own line is one of those, so it brings records alone.
    pub(crate) linked: bool,
}

/// Every part of `actives` that takes `Pulses` records, each after the part that feeds it. The
/// wiring alone decides it, before the run. A ring of parts that feed one another carries
/// nothing as records.
pub(crate) fn pulse_chain(netlist: &Netlist, actives: &[Chip]) -> Vec<PulseLink> {
    let relay = |k: usize| match &actives[k].core {
        Core::Device(core) => core.relay().map(Relay::net),
        _ => None,
    };
    let edges = |slot| PulseLink {
        slot,
        carries: false,
        linked: false,
    };
    let takers: Vec<usize> = (0..actives.len())
        .filter(|&k| actives[k].part.is_some() && actives[k].takes.pulses.is_some())
        .collect();
    if takers.iter().all(|&k| relay(k).is_none()) {
        return takers.into_iter().map(edges).collect();
    }
    let lines = NetLines::new(netlist);
    let mut pins = vec![Vec::new(); netlist.nets().len()];
    for (id, part) in netlist.parts() {
        for (pin, &net) in part.model.pins().iter().enumerate() {
            pins[net.index()].push((id, pin));
        }
    }
    let slot_of: BTreeMap<(PartId, usize), usize> = (takers.iter())
        .filter_map(|&k| Some(((actives[k].part?, actives[k].takes.pulses_pin?), k)))
        .collect();
    // The parts each output's line feeds, and whether it is a line of messages.
    let mut feeds: BTreeMap<usize, (Vec<usize>, bool)> = BTreeMap::new();
    let mut feeders: BTreeMap<usize, usize> = takers.iter().map(|&k| (k, 0)).collect();
    for &k in &takers {
        let Some(out) = relay(k) else {
            continue;
        };
        let line = lines.line(out);
        let (mut fed, mut others) = (Vec::new(), 0);
        for &(part, pin) in line.iter().flat_map(|net| &pins[net.index()]) {
            if let Some(&taker) = slot_of.get(&(part, pin)) {
                fed.push(taker);
                *feeders.get_mut(&taker).expect("a taker") += 1;
            } else if !matches!(&netlist.part(part).model, Model::Resistor(resistor)
                if !resistor.pins.iter().any(|&end| lines.fixed(end)))
            {
                others += 1;
            }
        }
        // With at most two pins on each net and no pin but the output's own, an input's and
        // resistors', the line runs from the output through each resistor to one input or to
        // nothing.
        let row = line.iter().all(|net| pins[net.index()].len() <= 2);
        feeds.insert(k, (fed, row && others == 1));
    }
    let mut order: Vec<usize> = Vec::with_capacity(takers.len());
    let mut next: Vec<usize> = (takers.iter().rev().copied())
        .filter(|k| feeders[k] == 0)
        .collect();
    while let Some(slot) = next.pop() {
        order.push(slot);
        for taker in feeds
            .get(&slot)
            .iter()
            .flat_map(|(fed, _)| fed.iter().rev())
        {
            let left = feeders.get_mut(taker).expect("a taker");
            *left -= 1;
            if *left == 0 {
                next.push(*taker);
            }
        }
    }
    let mut carries: BTreeSet<usize> = BTreeSet::new();
    let mut linked: BTreeSet<usize> = BTreeSet::new();
    for slot in order.iter().rev() {
        if let Some((fed, true)) = feeds.get(slot)
            && fed
                .iter()
                .all(|k| relay(*k).is_none() || carries.contains(k))
        {
            carries.insert(*slot);
            linked.extend(fed);
        }
    }
    // What is left is in a ring, or fed by one.
    let ring: Vec<usize> = (takers.into_iter()).filter(|k| feeders[k] > 0).collect();
    (order.into_iter())
        .map(|slot| PulseLink {
            slot,
            carries: carries.contains(&slot),
            linked: linked.contains(&slot),
        })
        .chain(ring.into_iter().map(edges))
        .collect()
}

/// The slot of each part of `actives` that passes the pulses it takes on to a line that needs their
/// edges, as [`PulseLink::carries`] says. A record it took would come too late there.
pub(crate) fn passes_on_edges(netlist: &Netlist, actives: &[Chip]) -> Vec<usize> {
    let relays =
        |slot: usize| matches!(&actives[slot].core, Core::Device(core) if core.relay().is_some());
    (pulse_chain(netlist, actives).into_iter())
        .filter(|link| !link.carries && relays(link.slot))
        .map(|link| link.slot)
        .collect()
}

/// Tells each part of `actives` how `chain`, from [`pulse_chain`], runs its line and its output.
pub(crate) fn link_pulses(chain: &[PulseLink], actives: &mut [Chip]) {
    for link in chain {
        let Core::Device(core) = &mut actives[link.slot].core else {
            continue;
        };
        if link.linked {
            core.link();
        }
        if link.carries
            && let Some(relay) = core.relay_mut()
        {
            relay.carry();
        }
    }
}

/// The line of each net and each line's nets: the nets joined through resistors whose ends
/// are both off the fixed rails.
fn lines(netlist: &Netlist, fixed_rails: &[bool]) -> (Vec<usize>, Vec<Vec<NetId>>) {
    let count = fixed_rails.len();
    let mut parent: Vec<usize> = (0..count).collect();
    fn root(parent: &mut [usize], mut k: usize) -> usize {
        while parent[k] != k {
            parent[k] = parent[parent[k]];
            k = parent[k];
        }
        k
    }
    for (_, part) in netlist.parts() {
        let Model::Resistor(resistor) = &part.model else {
            continue;
        };
        let [a, b] = resistor.pins.map(NetId::index);
        if fixed_rails[a] || fixed_rails[b] {
            continue;
        }
        let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
        parent[ra.max(rb)] = ra.min(rb);
    }
    let mut line_of = vec![usize::MAX; count];
    let mut lines: Vec<Vec<NetId>> = Vec::new();
    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    for &id in &ids {
        let r = root(&mut parent, id.index());
        if line_of[r] == usize::MAX {
            line_of[r] = lines.len();
            lines.push(Vec::new());
        }
        line_of[id.index()] = line_of[r];
        lines[line_of[r]].push(id);
    }
    for line in &mut lines {
        line.sort_unstable();
    }
    (line_of, lines)
}

/// Solves `g · v = b` in place, `g` being `n` by `n` row-major, leaving `v` in `b`. A line's
/// matrix is diagonally dominant with the sender's stage on its diagonal, so it pivots on the
/// diagonal.
pub(crate) fn gauss(g: &mut [f64], b: &mut [f64], n: usize) {
    for col in 0..n {
        let pivot = g[col * n + col];
        for row in col + 1..n {
            let factor = g[row * n + col] / pivot;
            if factor == 0.0 {
                continue;
            }
            for k in col..n {
                g[row * n + k] -= factor * g[col * n + k];
            }
            b[row] -= factor * b[col];
        }
    }
    for col in (0..n).rev() {
        let mut sum = b[col];
        for k in col + 1..n {
            sum -= g[col * n + k] * b[k];
        }
        b[col] = sum / g[col * n + col];
    }
}
