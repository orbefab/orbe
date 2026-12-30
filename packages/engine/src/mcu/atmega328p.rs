//! The `atmega328p` part: its netlist struct and how parse reads it, and the outputs, watches
//! and samples its package pins give the circuit around `orbe_microchip::Bridge`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::active::route::{
    HeldLoad, LedLoad, NetLines, capacitors, gauss, leave_on_edges, led_loads,
};
use crate::active::{Chip, Core, Output, Supply};
use crate::device::sd_card;
use crate::diagnostic::{Diagnostic, FirmwareRule, ValueRule};
use crate::mna::Node;
use crate::name::{Name, Ref};
use crate::netlist::IntValue;
use crate::netlist::Model;
use crate::netlist::NetId;
use crate::netlist::Netlist;
use crate::netlist::PartId;
use crate::netlist::Rating;
use crate::netlist::Threshold;
use crate::netlist::Value;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::WireThreshold;
use crate::netlist::json::threshold::resolve_threshold;
use crate::netlist::json::{
    PinMap, WireInt, WireRating, WireValue, resolve_int, resolve_limit, resolve_rating,
    resolve_some_pins, resolve_value,
};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::ratings::{Ceiling, PinCurrent, PinRatings, PinWindow, SupplyMax, SupplyMin};
use crate::watch::{Signal, Watch};
use crate::world::Param;
use orbe_microchip::{
    Bridge, FuseBytes, HexRule, PACKAGE, PORT_PINS, Pad, Port, parse_hex, port_index,
};

/// The supply at which the chip's own conductance draws `active_current` or `reset_current`,
/// volt.
const ACTIVE_AT: f64 = 5.0;

/// `RESET` while `RSTDISBL` is unprogrammed.
const RESET: Pad = Pad::Port(Port::C, 6);

const VCC: usize = 6;
const GND_8: usize = 7;
const AREF: usize = 20;
const GND_22: usize = 21;
const _: () = assert!(matches!(PACKAGE[VCC], Pad::Vcc));
const _: () = assert!(matches!(PACKAGE[GND_8], Pad::Gnd));
const _: () = assert!(matches!(PACKAGE[AREF], Pad::Aref));
const _: () = assert!(matches!(PACKAGE[GND_22], Pad::Agnd));

/// The pin pairs the chip joins at DC, for `net.floating`, by package index: each port pin to
/// VCC and to `GND_8` through its leakage, which every drive state stamps, and `AREF` to `GND_8`
/// through the reference input's 32 kohm (Table 29-15, RREF). Nothing stamps that one. The sheet
/// asks for only a capacitor there while the chip makes its own reference (§24.5.2), so an open
/// `AREF` is no fault until a conversion uses it, which `net.undriven` names. The crystal pins,
/// `ADC6` and `ADC7` join nothing. Neither does `AVCC`: every stage draws from VCC, and
/// `AVCC` is read only at a sample. Parse puts `GND_22` on `GND_8`'s net.
pub(crate) const DC_PATHS: [(usize, usize); 43] = {
    let mut paths = [(AREF, GND_8); 43];
    let mut k = 0;
    while k < PORT_PINS.len() {
        let pin = PORT_PINS[k];
        paths[2 * k] = (pin, VCC);
        paths[2 * k + 1] = (pin, GND_8);
        k += 1;
    }
    paths
};

/// The package index of `pad`.
fn package_pin(pad: Pad) -> usize {
    PACKAGE
        .iter()
        .position(|&p| p == pad)
        .expect("a pad of the package")
}

pub(crate) fn chip(part: PartId, mcu: &Atmega328p) -> Chip {
    let node = |pad: Pad| Node::from(mcu.pins[package_pin(pad)]);
    let (vcc, gnd) = (node(Pad::Vcc), node(Pad::Gnd));
    let clock_hz = u32::try_from(mcu.clock_hz.value).expect("parse keeps the clock in u32");
    let fuses = mcu.fuses;
    let mut bridge = Bridge::new(
        clock_hz,
        FuseBytes {
            low: fuses.low(),
            high: fuses.high(),
            extended: fuses.extended(),
        },
        match mcu.bootloader {
            Some(Bootloader::Optiboot) => orbe_microchip::Bootloader::Optiboot,
            None => orbe_microchip::Bootloader::None,
        },
        mcu.firmware.flash(),
    );
    if mcu.start == Start::PowerOn {
        bridge.power_on();
    }

    // `RSTDISBL` unprogrammed: `PC6` is `RESET`, with its own pull-up and thresholds.
    let reset = fuses.has_reset().then(|| port_index(RESET));
    // `VPOT` falling and rising, Table 29-11. Under `VPOT` falling the power-on reset holds the
    // chip whatever its pins read, so its pads read low there.
    let (vpot_below, vpot_above) = bridge.cpu().power_on_window();
    let pads = super::Pads {
        vcc: mcu.pins[package_pin(Pad::Vcc)],
        gnd: mcu.pins[package_pin(Pad::Gnd)],
        output: &mcu.output,
        leakage: mcu.leakage_resistance.si.get(),
        off: f64::from(vpot_below) / 1000.0,
        pads: PORT_PINS
            .iter()
            .enumerate()
            .map(|(n, &k)| {
                let (pull_up, threshold) = if reset == Some(n) {
                    (&mcu.reset_pull_up_resistance, &mcu.reset_threshold)
                } else {
                    (&mcu.pull_up_resistance, &mcu.input_threshold)
                };
                super::Pad {
                    net: mcu.pins[k],
                    stage: None,
                    pull_up: Some(pull_up.si.get()),
                    strong_pull_up: None,
                    pull_down: None,
                    threshold,
                }
            })
            .collect(),
    };
    let (outputs, mut watches) = pads.build();
    let mut signals: Vec<(&'static str, usize)> = PORT_PINS
        .iter()
        .enumerate()
        .map(|(n, &k)| (Atmega328p::PINS[k], n))
        .collect();
    let supply = |millivolts: u16| Signal {
        terms: vec![(vcc, 1.0), (gnd, -1.0)],
        offset: f64::from(millivolts) / 1000.0,
    };
    if let Some((below, above)) = bridge.cpu().brown_out_window() {
        signals.push((Atmega328p::PINS[VCC], watches.len()));
        watches.push(Watch {
            rise: supply(above),
            fall: supply(below),
            gate: None,
            guaranteed: None,
        });
    }
    // The power-on reset's comparator, `VCC` against `VPOT` (Table 29-11). It has no signal:
    // below it the chip is held whatever its pins read, which `#net.vcc` shows.
    watches.push(Watch {
        rise: supply(vpot_above),
        fall: supply(vpot_below),
        gate: None,
        guaranteed: None,
    });
    signals.sort_unstable();

    // ADC0 to ADC5 are `PC0` to `PC5`. A part without `ADC6` or `ADC7`, as the DIP is, reads
    // 0 V there.
    let samples = (0..6)
        .map(|bit| Pad::Port(Port::C, bit))
        .chain([Pad::Adc(6), Pad::Adc(7), Pad::Avcc, Pad::Aref])
        .map(|pad| Signal {
            terms: match mcu.net(pad) {
                Some(net) => vec![(Node::from(net), 1.0), (node(Pad::Agnd), -1.0)],
                None => Vec::new(),
            },
            offset: 0.0,
        })
        .collect();

    let output_pins = PORT_PINS.iter().map(|&k| Atmega328p::PINS[k]).collect();
    let mut chip = super::chip(
        part,
        outputs,
        output_pins,
        watches,
        signals,
        samples,
        bridge,
    );
    // It sends only once `hold_spi` arms its SPI master, or `hold_i2c` its TWI.
    chip.sends = false;
    let conductance = |current: Option<&Value>| current.map(|c| c.si.get() / ACTIVE_AT);
    let running = conductance(mcu.active_current.as_ref());
    let held = conductance(mcu.reset_current.as_ref()).or(running);
    // The bridge's load is 0 while the core runs and 1 while a reset holds it.
    chip.supply = held.map(|held| Supply {
        vcc: mcu.pins[VCC],
        gnd: mcu.pins[GND_8],
        conductances: [running.unwrap_or(0.0), held].into(),
        ramp: 0,
        held: std::sync::Arc::from([]),
        lows: [None, None],
    });
    chip
}

/// Arms each ATmega328P whose SPI master drives only targets that read `Spi` records to send
/// its bursts as records. A line is a net and every net it reaches through resistors, stopping
/// at fixed supply and ground rails, as `active/route.rs` has it. Every part on the lines of its
/// `SCK` and its `MOSI` is one of those targets, a resistor, or an LED a resistor feeds from the
/// pin to the chip's own `VCC` or `GND` with nothing else between them, or a capacitor to a rail
/// that [`capacitors`] finds too small to matter. So a series resistor or a divider that brings
/// the levels down to a target on another supply keeps the records. Each target's `SCLK` is on the line of `SCK` and its `D0` on the line of `MOSI`, and none but an
/// SD card, with a `CS` a port pin drives, is on `MISO`. Each target's `CS` is on the line of
/// one port pin of its own, with nothing but targets' `CS` pins and resistors there, or is tied:
/// on a fixed rail, or on a line of only targets' `CS` pins and resistors. A tied target takes
/// the bytes no pin selects, framed by its own `CS` as each record's end reads it. A `CS` with
/// no path to a rail floats, so it is not tied. Each target reads on the chip's own ground, and
/// on the chip's own supply reads its highs and lows. A target on another supply, or behind a
/// resistor, takes the records too, held to their levels at each record's end. Any other part on
/// those lines, such as a larger capacitor, a part that reads the edges or another pin of the
/// chip, keeps the edges, which a TFT and an SD card then read, and so does a line whose resistors
/// or LED loads could break a rating at a level the records never put on it, as
/// [`within_ratings`] says.
///
/// A bus of shift registers, each of which shifts on every clock whatever its `CS` reads, as a
/// MAX7219 does, runs as records under [`shift_bus`]'s rules instead. So does a bus of them
/// whose clock and data inputs sit on two port pins the firmware toggles, as `shiftOut` does,
/// a MAX7219 chain or a 74HC595, as [`bang_buses`] finds them. A shift register on no bus that
/// runs as records takes none, and keeps its edges.
pub(crate) fn hold_spi(netlist: &Netlist, actives: &mut [Chip]) {
    let host = |chip: &Chip| matches!(chip.core, Core::Mcu(super::Mcu::Atmega328p(_)));
    if !actives.iter().any(host) {
        // Only an ATmega328P's bit-banged bus reaches a 74HC595 as records.
        for chip in actives.iter_mut() {
            if chip.takes.spi.is_some_and(|t| t.shifts.is_some()) && !max7219(netlist, chip) {
                keep_edges(netlist, chip);
            }
        }
        return;
    }
    let lines = NetLines::new(netlist);
    let mut shift_clocks = Vec::new();
    let mut sends = Vec::new();
    let [sck, mosi, _] = Bridge::spi_outputs();
    for k in 0..actives.len() {
        let spi = Wires {
            clock: sck,
            data: mosi,
            spi: true,
        };
        let latch = shift_bus(netlist, &lines, actives, k, spi);
        let framed = match latch {
            Some(_) => None,
            None => record_bus(netlist, &lines, actives, k),
        };
        // Each pin with a load that draws takes a slot of the chip's two held shares: `SCK`
        // and `MOSI` theirs on a bus of shift registers, and each bit-banged bus's pins the
        // next free one. A bus whose loads find no slot keeps its edges.
        let mut slots = match latch {
            Some(_) => vec![sck, mosi],
            None => Vec::new(),
        };
        let mut bangs = Vec::new();
        for (wires, latch) in bang_buses(netlist, &lines, actives, k) {
            let mut next = slots.clone();
            let taken = [wires.clock, wires.data].map(|output| {
                if held_loads(netlist, &actives[k], &[output]).is_empty() {
                    return None;
                }
                Some(next.iter().position(|&o| o == output).unwrap_or_else(|| {
                    next.push(output);
                    next.len() - 1
                }))
            });
            if next.len() <= 2 {
                slots = next;
                bangs.push((wires, latch, taken));
            }
        }
        let held = held_loads(netlist, &actives[k], &slots);
        if host(&actives[k]) {
            for output in 0..PORT_PINS.len() {
                if framed.is_none() || output != sck {
                    card_edges(netlist, &lines, actives, actives[k].outputs[output].pin);
                }
            }
        }
        let chip = &mut actives[k];
        let Core::Mcu(super::Mcu::Atmega328p(host)) = &mut chip.core else {
            continue;
        };
        match (latch, framed) {
            (Some(latch), _) => {
                let draws = [0, 1].map(|line| held.iter().any(|load| load.line() == line));
                host.mcu.hold_shift_spi(&latch, draws);
                shift_clocks.push(chip.outputs[sck].pin);
            }
            (None, Some((cs, tied, reads))) => {
                host.mcu.hold_spi(&cs, tied, &reads);
                sends.push((k, sck));
            }
            (None, None) if bangs.is_empty() => continue,
            (None, None) => {}
        }
        for (wires, latch, taken) in &bangs {
            host.mcu.hold_bang([wires.clock, wires.data], latch, *taken);
            shift_clocks.push(chip.outputs[wires.clock].pin);
        }
        if !held.is_empty() {
            host.held = Some(super::Held::idle());
            let (vcc, gnd) = (chip.outputs[slots[0]].vcc, chip.outputs[slots[0]].gnd);
            let supply = chip.supply.get_or_insert_with(|| Supply::idle(vcc, gnd));
            supply.held = held.into();
        }
        chip.sends = true;
    }
    leave_on_edges(&lines, actives, host, &sends);
    for chip in actives.iter_mut() {
        if let Some(target) = chip.takes.spi
            && target.shifts.is_some()
            && !shift_clocks
                .iter()
                .any(|&clock| lines.same(clock, target.sclk))
        {
            keep_edges(netlist, chip);
        }
    }
}

/// Whether `chip` is a MAX7219.
fn max7219(netlist: &Netlist, chip: &Chip) -> bool {
    chip.part.is_some_and(|part| {
        matches!(
            netlist.part(part).model,
            Model::Chip(crate::netlist::Chip::Max7219(_))
        )
    })
}

/// Leaves `chip`, a shift register on no bus that runs as records, on its pins alone.
fn keep_edges(netlist: &Netlist, chip: &mut Chip) {
    if max7219(netlist, chip) {
        crate::device::max7219::keep_edges(chip);
    } else {
        chip.takes.spi = None;
        chip.takes.levels = None;
    }
}

/// Has each SD card with its clock on the line of `clock`, a port pin that sends it no records,
/// read its pins.
fn card_edges(netlist: &Netlist, lines: &NetLines, actives: &mut [Chip], clock: NetId) {
    for k in 0..actives.len() {
        let chip = &actives[k];
        if (chip.takes.spi).is_some_and(|bus| lines.same(bus.sclk, clock))
            && let Some((part, card)) = sd_card::card(netlist, chip)
        {
            let shared = sd_card::shares_do(actives, part, card);
            actives[k] = sd_card::chip(part, card, sd_card::On::Edges { shared });
        }
    }
}

/// The clock and data outputs of a bus of shift registers, and whether the SPI master drives
/// them or the firmware toggles them as port pins.
#[derive(Clone, Copy, Debug)]
struct Wires {
    clock: usize,
    data: usize,
    spi: bool,
}

/// Each bus of shift registers the firmware of `actives[k]` may shift bits out on by toggling
/// two port pins, as `shiftOut` does, with the outputs of its latch pins, where [`shift_bus`]
/// says the records give the answer the edges would. A bus's clock is the port pin on the line
/// of a chain head's clock, and its data pin the one on the line of that head's data input.
/// The bus on `SCK` and `MOSI` may be one too, for a sketch that toggles those pins by hand.
fn bang_buses(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
) -> Vec<(Wires, Vec<usize>)> {
    let chip = &actives[k];
    if !matches!(chip.core, Core::Mcu(super::Mcu::Atmega328p(_))) {
        return Vec::new();
    }
    let net = |output: usize| chip.outputs[output].pin;
    let port_pin = |line: NetId| (0..PORT_PINS.len()).find(|&o| lines.same(net(o), line));
    let mut buses: Vec<(Wires, Vec<usize>)> = Vec::new();
    for (j, target) in actives.iter().enumerate() {
        let Some(bus) = target
            .takes
            .spi
            .filter(|bus| j != k && bus.shifts == Some(0))
        else {
            continue;
        };
        let (Some(id), Some(pins)) = (target.part, bus.pins) else {
            continue;
        };
        let din = netlist.part(id).model.pins()[pins[2]];
        let (Some(clock), Some(data)) = (port_pin(bus.sclk), port_pin(din)) else {
            continue;
        };
        let wires = Wires {
            clock,
            data,
            spi: false,
        };
        let held = |(w, _): &(Wires, Vec<usize>)| [w.clock, w.data];
        if buses.iter().flat_map(held).any(|o| o == clock || o == data) {
            continue;
        }
        if let Some(latch) = shift_bus(netlist, lines, actives, k, wires) {
            buses.push((wires, latch));
        }
    }
    buses
}

/// The outputs of the latch pins of `actives[k]`'s bus of shift registers on `wires`, when the
/// clock and data pins drive only shift registers that take `Spi` records, each of which shifts
/// on every clock whatever its `CS` reads, as a MAX7219 does, and the records give the answer
/// the edges would. `SCK` and `MOSI` below are those pins, of the SPI master or of the port
/// pins a sketch toggles.
/// Then every byte the master shifts reaches them, whatever its `CS` pins drive, and a burst
/// ends at each drive change, so each part latches what it holds as `LOAD` rises, as on its
/// pins. All of these hold.
///
/// - Every target on the line of `SCK` is such a shift register. A bus with another kind of
///   target keeps its edges.
/// - The `SCK` and `MOSI` lines hold only the chip's own pin, the targets' clocks and the head
///   of each chain's data input, resistors, and LEDs a resistor feeds from the pin to the
///   chip's own `VCC` or `GND` through a net the maker does not wire, as a board's own LED is.
///   An LED the maker wires shows each edge, so its bus keeps them.
/// - Each part behind a chain's head takes its data from the part before it alone, which is a
///   target on this bus, and each part's serial out reaches nothing but the next part's data
///   input. A 74HC595 takes a bit-banged bus's records only with nothing on its `QHp`, so a
///   chain of them keeps its edges.
/// - Each target's `CS` is on the line of one port pin of the chip, the latch, with nothing but
///   targets' `CS` pins, resistors and those LEDs there. The latch moves on its edges as ever,
///   and a store that moves it while a byte shifts ends the run, as
///   `orbe_microchip::Cpu::hold_shift_spi` says.
/// - The records keep every level and rating the edges would check. Each line passes
///   [`within_ratings`], and each target reads the chip's levels on the chip's own supply and
///   ground, as [`reads_levels`] says, at its rated minimum supply. A target on another
///   supply keeps the edges, where the run judges its levels and its input ratings at each
///   edge, as it would with no records.
/// - The edge check would pass every line the maker wires on the bus with room, `SCK`, `MOSI`
///   and each chain link, at the fastest clock the master can run, as
///   `crate::edges::settles` says. A line the check would warn on or mark near keeps its
///   edges, so the check judges them as ever.
fn shift_bus(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
    wires: Wires,
) -> Option<Vec<usize>> {
    let chip = &actives[k];
    let Core::Mcu(super::Mcu::Atmega328p(_)) = &chip.core else {
        return None;
    };
    let part = chip.part?;
    let Wires {
        clock: sck,
        data: mosi,
        spi,
    } = wires;
    // A bit-banged bus reads nothing back, so it has no `MISO`.
    let miso = if spi { Bridge::spi_outputs()[2] } else { mosi };
    let net = |output: usize| chip.outputs[output].pin;
    let targets: Vec<&Chip> = actives
        .iter()
        .enumerate()
        .filter(|&(j, other)| {
            j != k && (other.takes.spi).is_some_and(|t| lines.same(t.sclk, net(sck)))
        })
        .map(|(_, other)| other)
        .collect();
    let shifts = |target: &&Chip| target.takes.spi.is_some_and(|t| t.shifts.is_some());
    if targets.is_empty() || !targets.iter().all(shifts) {
        return None;
    }
    let on = |net: NetId| -> Vec<(PartId, usize)> {
        let line = lines.line(net);
        netlist
            .parts()
            .flat_map(|(id, part)| {
                let pins = part.model.pins();
                (0..pins.len())
                    .filter(move |&pin| line.contains(&pins[pin]))
                    .map(move |pin| (id, pin))
            })
            .collect()
    };
    // The target pin `lane` of `CS`, `SCLK` and `D0` to `D3`, of a chain's head for `D0`.
    let target_pin = |lane: usize, (id, pin): (PartId, usize)| {
        targets.iter().any(|target| {
            target.part == Some(id)
                && target.takes.spi.is_some_and(|t| {
                    t.pins.map(|p| p[lane]) == Some(pin) && (lane < 2 || t.shifts == Some(0))
                })
        })
    };
    let resistor = |(id, _): (PartId, usize)| matches!(netlist.part(id).model, Model::Resistor(_));
    let loads = led_loads(netlist);
    // An LED of the board's own, which the maker does not wire, fed from the pin to its rail.
    let lights = |net: NetId, output: usize, (id, _): (PartId, usize)| {
        let output = &chip.outputs[output];
        (loads.iter()).any(|load| {
            load.led == id
                && load.on(net, [output.vcc, output.gnd])
                && led_between(netlist, load).is_some_and(|between| !netlist.wired(between))
        })
    };
    let only = |output: usize, lane: usize| {
        let net = net(output);
        on(net).into_iter().all(|pin| {
            pin == (part, PORT_PINS[output])
                || target_pin(lane, pin)
                || resistor(pin)
                || lights(net, output, pin)
        })
    };
    if !only(sck, 1) || !only(mosi, 2) {
        return None;
    }
    let Model::Chip(crate::netlist::Chip::Atmega328p(model)) = &netlist.part(part).model else {
        return None;
    };
    let ratings = model.ratings.as_ref();
    let volts = ratings.and_then(|r| r.supply_voltage.as_ref().map(|v| v.si.get()));
    let pin_current = ratings.and_then(|r| r.pin_current.as_ref().map(|r| r.si.get()));
    let rated = |output: usize| {
        within_ratings(
            netlist,
            lines,
            &loads,
            &chip.outputs[output],
            volts,
            pin_current,
        )
    };
    // The shortest gap between two edges of `SCK` is one oscillator cycle, at `SPI2X` with a
    // divider of 2 (DS40002061B Table 19-5), and so is the gap between two stores that move a
    // port pin, an `OUT` a cycle.
    let shortest = 1.0 / model.clock_hz.value as f64;
    let stage = |output: usize| {
        let output = &chip.outputs[output];
        output.high.resistance.max(output.low.resistance)
    };
    let settles =
        |net: NetId, drive: f64| crate::edges::settles(netlist, lines, net, drive, shortest);
    if !settles(net(sck), stage(sck)) || !settles(net(mosi), stage(mosi)) {
        return None;
    }
    let on_bus = |id: PartId| targets.iter().any(|target| target.part == Some(id));
    let mut latch = Vec::new();
    for target in &targets {
        let bus = target.takes.spi?;
        let (id, pins) = (target.part?, bus.pins?);
        let wired = netlist.part(id).model.pins();
        let chain = match netlist.part(id).model {
            Model::Chip(crate::netlist::Chip::Max7219(_)) => {
                crate::device::max7219::chain_holds(netlist, id, &on_bus, &settles)
            }
            // A 74HC595 takes the records of a bit-banged bus alone, with nothing on `QHp`.
            Model::Chip(crate::netlist::Chip::Hc595(_)) => {
                !spi && bus.shifts == Some(0) && crate::device::hc595::alone(netlist, id)
            }
            _ => false,
        };
        if (spi && pins[2..].iter().any(|&d| lines.same(wired[d], net(miso))))
            || (bus.shifts == Some(0)) != lines.same(wired[pins[2]], net(mosi))
            || !chain
        {
            return None;
        }
        let select = (0..PORT_PINS.len()).find(|&output| {
            output != sck && output != mosi && output != miso && lines.same(net(output), bus.cs)
        })?;
        if !only(select, 0) {
            return None;
        }
        if !latch.contains(&select) {
            latch.push(select);
        }
        let own_supply = target.takes.levels.is_some_and(|input| {
            [sck, mosi, select].iter().all(|&k| {
                let output = &chip.outputs[k];
                input.vcc == output.vcc && input.gnd == output.gnd
            })
        });
        if !own_supply
            || !reads_at_min(netlist, &chip.outputs, &[sck, mosi], target, volts)
            || ![sck, mosi, select].iter().all(|&k| rated(k))
        {
            return None;
        }
    }
    Some(latch)
}

/// The LED loads on each of `outputs` of `chip`, its index the line of its held shares, that
/// one of the pin's levels lights, as on `SCK` and `MOSI`, lines 0 and 1, of a bus of shift
/// registers. A burst of records holds each line at one level, and the chip's supply draws
/// what the loads would draw at the other on the edges, by the share of the time the chip
/// gives, so a rail with resistance sags as it would.
fn held_loads(netlist: &Netlist, chip: &Chip, outputs: &[usize]) -> Vec<HeldLoad> {
    let loads = led_loads(netlist);
    (outputs.iter().copied())
        .enumerate()
        .flat_map(|(line, k)| {
            let output = &chip.outputs[k];
            (loads.iter())
                .filter(|load| load.on(output.pin, [output.vcc, output.gnd]))
                .filter_map(|load| HeldLoad::new(netlist, load, output, line))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The net between an LED load's resistor and its LED.
fn led_between(netlist: &Netlist, load: &LedLoad) -> Option<NetId> {
    let Model::Resistor(resistor) = &netlist.part(load.resistor).model else {
        return None;
    };
    resistor.pins.into_iter().find(|&end| end != load.from)
}

/// Whether `target` reads each of `outputs` as [`reads_levels`] says, with levels in volts read
/// at the edges of the supply, each high at the target's rated minimum supply, and each low at
/// `volts`, the chip's rated supply. A target with neither rated keeps its edges.
fn reads_at_min(
    netlist: &Netlist,
    outputs: &[Output],
    used: &[usize],
    target: &Chip,
    volts: Option<f64>,
) -> bool {
    let Some(input) = target.takes.levels.filter(|input| input.volts) else {
        return reads_levels(outputs, used, target);
    };
    let min = target
        .part
        .and_then(|part| match &netlist.part(part).model {
            Model::Chip(chip) => crate::chip::pin_ratings(chip),
            _ => None,
        })
        .and_then(|ratings| {
            (ratings.supply_mins.iter())
                .filter(|min| min.net == input.vcc && min.gnd == input.gnd)
                .map(|min| min.min)
                .reduce(f64::max)
        });
    let (Some(min), Some(max)) = (min, volts) else {
        return false;
    };
    used.iter().all(|&k| {
        let output = &outputs[k];
        let leak = output.leakage.map_or(0.0, |ohm| 1.0 / ohm);
        let (up, down) = (1.0 / output.high.resistance, 1.0 / output.low.resistance);
        let high = (up + leak) / (up + 2.0 * leak);
        let low = leak / (down + 2.0 * leak);
        input.gnd == output.gnd
            && output.high.drop == 0.0
            && output.low.drop == 0.0
            && (input.vcc != output.vcc
                || (high * min > input.high_at(min) && low * max <= input.low_at(max)))
    })
}

/// The active slots of each ATmega328P that sends SPI records now with its `SCK` or `MOSI` on
/// `net`, each with `cores` its core now.
pub(crate) fn spi_masters_on(actives: &[Chip], cores: &[Core], net: NetId) -> Vec<usize> {
    let [sck, mosi, _] = Bridge::spi_outputs();
    (actives.iter().zip(cores).enumerate())
        .filter(|(_, (chip, core))| {
            runs_spi_records(core)
                && (chip.outputs[sck].pin == net || chip.outputs[mosi].pin == net)
        })
        .map(|(k, _)| k)
        .collect()
}

/// Whether an ATmega328P runs a bit-banged bus as records now with its clock or data pin on
/// `net`: one the build armed whose two pins its port drives, each with `cores` its core now.
pub(crate) fn bangs_on(actives: &[Chip], cores: &[Core], net: NetId) -> bool {
    (actives.iter().zip(cores)).any(|(chip, core)| match core {
        Core::Mcu(super::Mcu::Atmega328p(host)) => (host.mcu.bang_running().iter())
            .flatten()
            .any(|&output| chip.outputs[output].pin == net),
        _ => false,
    })
}

/// Whether `core` is an ATmega328P the build armed to send SPI records whose SPI master drives
/// its pins now, with `SPE` and `MSTR` set. A sketch that bit-bangs the same pins moves them as
/// ever.
pub(crate) fn runs_spi_records(core: &Core) -> bool {
    matches!(core, Core::Mcu(super::Mcu::Atmega328p(host)) if host.mcu.runs_spi_records())
}

/// The outputs of the chip selects of `actives[k]`'s SPI targets, whether a target's `CS` is
/// tied, and the outputs of the chip selects of those that answer on `MISO`, when every part on
/// its bus takes records as [`hold_spi`] says.
fn record_bus(
    netlist: &Netlist,
    lines: &NetLines,
    actives: &[Chip],
    k: usize,
) -> Option<(Vec<usize>, bool, Vec<usize>)> {
    let chip = &actives[k];
    let Core::Mcu(super::Mcu::Atmega328p(_)) = &chip.core else {
        return None;
    };
    let part = chip.part?;
    let [sck, mosi, miso] = Bridge::spi_outputs();
    let net = |output: usize| chip.outputs[output].pin;
    let targets: Vec<&Chip> = actives
        .iter()
        .enumerate()
        .filter(|&(j, other)| {
            j != k && (other.takes.spi).is_some_and(|t| lines.same(t.sclk, net(sck)))
        })
        .map(|(_, other)| other)
        .collect();
    // A shift register takes every byte whatever its `CS` reads, which [`shift_bus`] holds.
    if targets.is_empty()
        || targets
            .iter()
            .any(|t| t.takes.spi.is_some_and(|t| t.shifts.is_some()))
    {
        return None;
    }
    // Every part pin on the line of `net`.
    let on = |net: NetId| -> Vec<(PartId, usize)> {
        let line = lines.line(net);
        netlist
            .parts()
            .flat_map(|(id, part)| {
                let pins = part.model.pins();
                (0..pins.len())
                    .filter(move |&pin| line.contains(&pins[pin]))
                    .map(move |pin| (id, pin))
            })
            .collect()
    };
    // Its own pin on the net, or the target pin `lane` of `CS`, `SCLK` and `D0` to `D3`.
    let target_pin = |lane: usize, (id, pin): (PartId, usize)| {
        targets.iter().any(|target| {
            target.part == Some(id)
                && target.takes.spi.and_then(|t| t.pins).map(|p| p[lane]) == Some(pin)
        })
    };
    let resistor = |(id, _): (PartId, usize)| matches!(netlist.part(id).model, Model::Resistor(_));
    // An LED a resistor feeds from the pin to the chip's own rail draws current and reads
    // nothing, so it shows the pin's idle level while the bytes go as records.
    let loads = led_loads(netlist);
    let lights = |net: NetId, output: usize, (id, _): (PartId, usize)| {
        let output = &chip.outputs[output];
        (loads.iter()).any(|load| load.led == id && load.on(net, [output.vcc, output.gnd]))
    };
    let Model::Chip(crate::netlist::Chip::Atmega328p(model)) = &netlist.part(part).model else {
        return None;
    };
    // The shortest gap between two edges of `SCK`, as [`shift_bus`] has it.
    let shortest = 1.0 / model.clock_hz.value as f64;
    // Every part on the line of `output`'s own pin, which an LED load hangs from.
    let only = |output: usize, lane: usize| {
        let net = net(output);
        on(net).into_iter().all(|pin| {
            pin == (part, PORT_PINS[output])
                || target_pin(lane, pin)
                || resistor(pin)
                || lights(net, output, pin)
                || matches!(netlist.part(pin.0).model, Model::Capacitor(_))
        }) && capacitors(netlist, lines, &loads, chip, &chip.outputs[output])
            .is_some_and(|held| held.gap <= shortest)
    };
    if !only(sck, 1) || !only(mosi, 2) {
        return None;
    }
    let ratings = model.ratings.as_ref();
    let volts = ratings.and_then(|r| r.supply_voltage.as_ref().map(|v| v.si.get()));
    let pin_current = ratings.and_then(|r| r.pin_current.as_ref().map(|r| r.si.get()));
    let rated = |output: usize| {
        within_ratings(
            netlist,
            lines,
            &loads,
            &chip.outputs[output],
            volts,
            pin_current,
        )
    };
    let mut cs = Vec::new();
    let mut reads = Vec::new();
    let mut tied = false;
    for target in &targets {
        let bus = target.takes.spi?;
        let answers = sd_card::card(netlist, target).is_some();
        if let (Some(id), Some(pins)) = (target.part, bus.pins) {
            let wired = netlist.part(id).model.pins();
            if !lines.same(wired[pins[2]], net(mosi))
                || (!answers && pins[3..].iter().any(|&d| lines.same(wired[d], net(miso))))
            {
                return None;
            }
        }
        let select = (0..PORT_PINS.len()).find(|&output| {
            output != sck && output != mosi && output != miso && lines.same(net(output), bus.cs)
        });
        let used = match select {
            Some(select) => {
                if !only(select, 0) {
                    return None;
                }
                if !cs.contains(&select) {
                    cs.push(select);
                }
                if answers {
                    reads.push(select);
                }
                vec![sck, mosi, select]
            }
            // No pin says which byte an answering target takes.
            None if answers => return None,
            None => {
                // A resistor from the line to a rail holds it, and with none it floats.
                let pulled = |(id, _): (PartId, usize)| {
                    let Model::Resistor(r) = &netlist.part(id).model else {
                        return false;
                    };
                    r.pins.iter().any(|&end| lines.fixed(end))
                };
                let pins = on(bus.cs);
                let held = lines.fixed(bus.cs)
                    || (pins.iter().all(|&pin| target_pin(0, pin) || resistor(pin))
                        && pins.into_iter().any(pulled));
                if !held {
                    return None;
                }
                tied = true;
                vec![sck, mosi]
            }
        };
        if !reads_levels(&chip.outputs, &used, target) || !used.iter().all(|&k| rated(k)) {
            return None;
        }
    }
    Some((cs, tied, reads))
}

/// Whether no rating on the line of `output`'s pin can break at either level the pin drives.
/// A record leaves the line at the pin's idle level, so the run never solves the other level
/// there and checks no rating on it, as it does for each edge. Every net of a line of
/// resistors sits between the levels of its sources, so with the pin's supply and each rail
/// at most `volts`, the chip's rated supply, a resistor carries at most `volts` across it, an
/// LED load at most what its LED's own law lets through with `volts` over the two, and the pin
/// at most `volts` over its weaker stage and the line's resistance to its rails with each LED
/// load shorted. When one of those bounds passes a resistor's power or voltage rating, an
/// LED's current or power rating, or its reverse voltage where the pin can reverse it, or the
/// pin's current rating, or a world quantity drives a resistor on the line, or a resistor is a
/// sounding drive, or a rating cannot be bounded with no rated supply, the line keeps its
/// edges, where the run solves each level and checks every rating on it.
fn within_ratings(
    netlist: &Netlist,
    lines: &NetLines,
    loads: &[LedLoad],
    output: &Output,
    volts: Option<f64>,
    pin_current: Option<f64>,
) -> bool {
    let line = lines.line(output.pin);
    let n = line.len();
    let index = |net: NetId| line.binary_search(&net).ok();
    let mut g = vec![0.0; n * n];
    let to_rail = |g: &mut [f64], i: usize, ohm: f64| g[i * n + i] += 1.0 / ohm;
    let under = |bound: f64, rating: Option<&Rating>| {
        rating.is_none_or(|rating| volts.is_some_and(|_| bound <= rating.si.get()))
    };
    let v = volts.unwrap_or(f64::INFINITY);
    let across = |rating: Option<&Value>| rating.is_none_or(|max| v <= max.si.get());
    for (id, part) in netlist.parts() {
        let Model::Resistor(resistor) = &part.model else {
            continue;
        };
        let [a, b] = resistor.pins.map(index);
        if a.is_none() && b.is_none() {
            continue;
        }
        let Param::Fixed(value) = &resistor.resistance else {
            return false;
        };
        let ohm = value.si.get();
        // The LED of a load is in series with its resistor and takes its share of `volts`.
        let load = (loads.iter())
            .find(|load| load.resistor == id && load.on(output.pin, [output.vcc, output.gnd]));
        let current = match (load, volts) {
            (Some(load), Some(volts)) => load.most_current(netlist, ohm, volts),
            _ => v / ohm,
        };
        if !under(current * current * ohm, resistor.max_power.as_ref())
            || !across(resistor.max_voltage.as_ref())
            || resistor.operating.is_some()
        {
            return false;
        }
        match (a, b) {
            (Some(a), Some(b)) => {
                g[a * n + a] += 1.0 / ohm;
                g[b * n + b] += 1.0 / ohm;
                g[a * n + b] -= 1.0 / ohm;
                g[b * n + a] -= 1.0 / ohm;
            }
            (Some(i), None) | (None, Some(i)) => to_rail(&mut g, i, ohm),
            (None, None) => unreachable!("the resistor is on the line"),
        }
    }
    for load in loads
        .iter()
        .filter(|load| load.on(output.pin, [output.vcc, output.gnd]))
    {
        let Model::Led(led) = &netlist.part(load.led).model else {
            unreachable!("an LED load is an LED");
        };
        let Model::Resistor(resistor) = &netlist.part(load.resistor).model else {
            unreachable!("an LED load's resistor is a resistor");
        };
        let Param::Fixed(value) = &resistor.resistance else {
            return false;
        };
        let series = led.series_resistance.si.get();
        let ohm = value.si.get();
        let current = volts.map_or(v, |volts| load.most_current(netlist, ohm, volts));
        // The pin can hold it reversed only when it conducts toward the rail the pin rises
        // to, or away from the one it falls to.
        let forward = led.pins[1] == load.to;
        let reversed = (forward && load.to == output.vcc) || (!forward && load.to == output.gnd);
        if !under(current, led.max_current.as_ref())
            || !under(current * (v - current * ohm), led.max_power.as_ref())
            || (reversed && !across(led.reverse_voltage.as_ref()))
        {
            return false;
        }
        // Shorted, it is its series resistance from the net between to its rail.
        let between = resistor.pins.into_iter().find(|&end| end != load.from);
        if let Some(i) = between.and_then(index) {
            to_rail(&mut g, i, series);
        }
    }
    let Some(rating) = pin_current else {
        return true;
    };
    if volts.is_none() {
        return false;
    }
    // The line's resistance from the pin to its rails: a unit current into the pin's net, with
    // a gigaohm on each net so a line with no path to a rail still solves.
    for i in 0..n {
        g[i * n + i] += 1e-9;
    }
    let mut r = vec![0.0; n];
    let s = index(output.pin).expect("the pin's net is on its line");
    r[s] = 1.0;
    gauss(&mut g, &mut r, n);
    let stage = output.high.resistance.min(output.low.resistance);
    v / (stage + r[s]) <= rating
}

/// Whether `target` can take records from each of `outputs` on its own ground. On the chip's
/// own supply it must read each high as high and each low as low, through the pin's leakage to
/// both rails, as the record's level check does. On another supply the levels hang on two rails
/// the run sets, so the record's level check alone holds them at each record's end, as
/// `active/route.rs` says: a taker that would not read a level does not take the record, and a
/// level past its input rating warns.
fn reads_levels(outputs: &[Output], used: &[usize], target: &Chip) -> bool {
    let Some(input) = target.takes.levels else {
        return true;
    };
    // Levels in volts are read against the supply's rated edges, as [`reads_at_min`] does.
    if input.volts {
        return false;
    }
    used.iter().all(|&k| {
        let output = &outputs[k];
        let leak = output.leakage.map_or(0.0, |ohm| 1.0 / ohm);
        let (up, down) = (1.0 / output.high.resistance, 1.0 / output.low.resistance);
        let high = (up + leak) / (up + 2.0 * leak);
        let low = leak / (down + 2.0 * leak);
        input.gnd == output.gnd
            && output.high.drop == 0.0
            && output.low.drop == 0.0
            && (input.vcc != output.vcc || (high > input.high && low <= input.low))
    })
}

/// Minimum operating VCC for `clock_hz` per DS40002061B Figure 29-1 (Safe Operating Area):
/// 1.8 V up to 4 MHz, 2.7 V at 10 MHz, 4.5 V at 20 MHz, linear in between.
pub(crate) fn soa_min_voltage(clock_hz: u32) -> f64 {
    if clock_hz <= 4_000_000 {
        1.8
    } else if clock_hz <= 10_000_000 {
        (1800.0 + f64::from(clock_hz - 4_000_000) * 900.0 / 6_000_000.0) / 1000.0
    } else if clock_hz <= 20_000_000 {
        (2700.0 + f64::from(clock_hz - 10_000_000) * 1800.0 / 10_000_000.0) / 1000.0
    } else {
        4.5
    }
}

/// The part's ratings on its pins, `None` when it has no `ratings` object. Each port pin is an
/// output, in `PORT_PINS` order. Every pin it has but the two ground pins has a window over
/// `GND_8`: `rail_margin` below it, and `rail_margin` above `VCC`, but for `VCC`, whose
/// ceiling is `supply_voltage`, and `PC6` while it is `RESET`, whose ceiling is
/// `reset_voltage` (DS40002061B §29.1).
pub(crate) fn pin_ratings(mcu: &Atmega328p) -> Option<PinRatings> {
    let ratings = mcu.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|value| value.si.get());
    let margin = si(&ratings.rail_margin);
    let reset = mcu.fuses.has_reset().then(|| package_pin(RESET));
    let windows = (0..mcu.pins.len())
        .filter(|&k| k != GND_8 && k != GND_22)
        .filter_map(|k| {
            let above = if k == VCC {
                si(&ratings.supply_voltage).map(Ceiling::Fixed)
            } else if Some(k) == reset {
                si(&ratings.reset_voltage).map(Ceiling::Fixed)
            } else {
                margin.map(Ceiling::OverSupply)
            };
            (margin.is_some() || above.is_some()).then(|| PinWindow {
                pin: mcu.names[k],
                net: mcu.pins[k],
                below: margin,
                above,
            })
        })
        .collect();
    let clock_hz = u32::try_from(mcu.clock_hz.value).expect("parse keeps the clock in u32");
    let supply_mins = si(&ratings.supply_min)
        .map(|base| SupplyMin {
            pin: Atmega328p::PINS[VCC],
            net: mcu.pins[VCC],
            gnd: mcu.pins[GND_8],
            min: base.max(soa_min_voltage(clock_hz)),
            clock_hz: Some(clock_hz),
        })
        .into_iter()
        .collect();
    let supply_max = si(&ratings.supply_max).map(|max| SupplyMax {
        pin: Atmega328p::PINS[VCC],
        net: mcu.pins[VCC],
        gnd: mcu.pins[GND_8],
        max,
        abs_max: si(&ratings.supply_voltage),
    });
    Some(PinRatings {
        outputs: PORT_PINS.iter().map(|&k| Atmega328p::PINS[k]).collect(),
        pin_current: ratings.pin_current.clone().map(PinCurrent::Each),
        supply_current: ratings.supply_current.clone(),
        vcc: (Atmega328p::PINS[VCC], mcu.pins[VCC]),
        gnd: (Atmega328p::PINS[GND_8], mcu.pins[GND_8]),
        windows,
        supply_mins,
        supply_max,
    })
}

/// An ATmega328P running `firmware` from power-on, in its 28-pin DIP or in a package that adds
/// `ADC6` and `ADC7`, as the TQFP does. Microchip DS40002061B.
///
/// Each I/O pin drives through `output` from VCC and into `GND_8`, pulls up through
/// `pull_up_resistance`, or is off, as the firmware sets it, leaks to VCC and to `GND_8` through
/// `leakage_resistance`, and reads its level through `input_threshold`. `PC6` is `RESET` while
/// `RSTDISBL` is unprogrammed, with its own pull-up and thresholds. `PB6` and `PB7` hold the
/// crystal or resonator the fuses select, and `clock_hz` is its frequency. Only parse builds
/// one, so `GND_8` and `GND_22` name one net.
#[derive(Clone, Debug, PartialEq)]
pub struct Atmega328p {
    /// The net of each pin the part has, in `PINS` order: the DIP's 28, then `ADC6` and `ADC7`
    /// where it has them.
    pub pins: Vec<NetId>,
    /// The name of each of `pins`.
    pub names: Vec<&'static str>,
    pub firmware: Firmware,
    /// Hertz, greater than 0, at most `u32::MAX`.
    pub clock_hz: IntValue,
    pub fuses: Fuses,
    /// What the boot section holds, which runs from the reset vector while `BOOTRST` is
    /// programmed. `None` leaves the boot section erased, and parse then refuses a programmed
    /// `BOOTRST`.
    pub bootloader: Option<Bootloader>,
    /// Where the run finds the chip at 0 ps.
    pub start: Start,
    pub output: OutputStage,
    /// Ohm. Every I/O pin's pull-up.
    pub pull_up_resistance: Value,
    /// Ohm. `PC6`'s pull-up while it is `RESET`.
    pub reset_pull_up_resistance: Value,
    /// Ohm. Every port pin's to VCC and again to `GND_8`, in every drive state, `PC6` as
    /// `RESET` included.
    pub leakage_resistance: Value,
    /// Every I/O pin's.
    pub input_threshold: Threshold,
    /// `PC6`'s while it is `RESET`.
    pub reset_threshold: Threshold,
    /// Ampere, greater than 0. The core's own draw at `VCC` = 5 V while it runs, a conductance
    /// from `VCC` to `GND_8`. `None` when the part leaves it out, and the chip then draws only
    /// what its pins pass while it runs.
    pub active_current: Option<Value>,
    /// Ampere, greater than 0. The core's own draw at `VCC` = 5 V while a reset, from `RESET`
    /// or brown-out, holds it, a conductance from `VCC` to `GND_8` in place of
    /// `active_current`'s. `None` when the part leaves it out, and the chip then draws
    /// `active_current` while held too.
    pub reset_current: Option<Value>,
    /// The absolute maximum ratings the run checks. `None` when the part has no `ratings`
    /// object, which leaves the chip unrated.
    pub ratings: Option<Atmega328pRatings>,
}

/// An ATmega328P's absolute maximum ratings. Each is `None` when the part leaves it unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct Atmega328pRatings {
    /// Ampere. The current through any one port pin.
    pub pin_current: Option<Rating>,
    /// Ampere. The current through `VCC`, and the current through the ground pins.
    pub supply_current: Option<Rating>,
    /// Volt. How far a pin may go below `GND_8`, and every pin but `VCC` and `RESET` above
    /// `VCC`.
    pub rail_margin: Option<Value>,
    /// Volt. The most `PC6` may sit above `GND_8` while it is `RESET`.
    pub reset_voltage: Option<Value>,
    /// Volt. The most `VCC` may sit above `GND_8`.
    pub supply_voltage: Option<Value>,
    /// Volt. The least operating `VCC` may sit above `GND_8`.
    pub supply_min: Option<Value>,
    /// Volt. The most operating `VCC` may sit above `GND_8`.
    pub supply_max: Option<Value>,
}

impl Atmega328p {
    /// DIP order, DS40002061B Figure 1-1, then `ADC6` and `ADC7`, which the TQFP has and the DIP
    /// does not (§1.1.9). The two ground pins carry their pin numbers.
    pub const PINS: [&'static str; 30] = [
        "PC6", "PD0", "PD1", "PD2", "PD3", "PD4", "VCC", "GND_8", "PB6", "PB7", "PD5", "PD6",
        "PD7", "PB0", "PB1", "PB2", "PB3", "PB4", "PB5", "AVCC", "AREF", "GND_22", "PC0", "PC1",
        "PC2", "PC3", "PC4", "PC5", "ADC6", "ADC7",
    ];
    /// The DIP's pins, which every part wires. A part may leave `ADC6` and `ADC7` out.
    pub(crate) const REQUIRED: usize = 28;
    /// The flash, 32 KB, DS40002061B Table 2-1.
    pub const FLASH_BYTES: usize = orbe_microchip::FLASH_BYTES;

    /// The pins it draws its supply from, `VCC` and `AVCC` (DS40002061B §1.1.1 and §1.1.6),
    /// with their nets.
    pub(crate) fn supply_pins(&self) -> Vec<(&'static str, NetId)> {
        [Pad::Vcc, Pad::Avcc]
            .into_iter()
            .filter_map(|pad| Some((Atmega328p::PINS[package_pin(pad)], self.net(pad)?)))
            .collect()
    }

    /// The net of `pad`'s pin, `None` for `ADC6` or `ADC7` when the part leaves it out.
    fn net(&self, pad: Pad) -> Option<NetId> {
        let name = Atmega328p::PINS[package_pin(pad)];
        let k = self.names.iter().position(|&wired| wired == name)?;
        Some(self.pins[k])
    }
}

/// A program image from flash address 0. Only parse builds one, so it fits the flash.
#[derive(Clone, Debug, PartialEq)]
pub struct Firmware {
    flash: Vec<u8>,
}

impl Firmware {
    /// At most `Atmega328p::FLASH_BYTES`. A gap between records is erased flash, `0xFF`.
    pub fn flash(&self) -> &[u8] {
        &self.flash
    }
}

/// Where the run finds the chip at 0 ps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Start {
    /// At its first instruction, as if its supply had come up and the start from reset had
    /// ended before the run.
    #[default]
    FirstInstruction,
    /// At power-on: its supply rises at 0 ps, and the start from reset the fuses select, then
    /// the bootloader, run before the first instruction.
    PowerOn,
}

/// A bootloader a board burns into the boot section. The chip runs what it does on the way to
/// the sketch, not its code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bootloader {
    /// Optiboot, `optiboot_atmega328.hex` of Arduino's avr core, at byte `0x7E00`.
    Optiboot,
}

/// The three fuse bytes as programmed, DS40002061B Tables 28-6, 28-8 and 28-9, where a
/// programmed bit is 0. Only parse builds one, so `CKSEL` selects a crystal or ceramic
/// resonator (Table 9-1, `0110` to `1111`), `CKOUT` and `DWEN` are unprogrammed, `BOOTRST` is
/// unprogrammed unless the part names a bootloader, and `BODLEVEL` is a level of Table 29-12 or
/// disabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fuses {
    low: u8,
    high: u8,
    extended: u8,
}

impl Fuses {
    pub fn low(self) -> u8 {
        self.low
    }

    pub fn high(self) -> u8 {
        self.high
    }

    pub fn extended(self) -> u8 {
        self.extended
    }

    /// `RSTDISBL` unprogrammed: `PC6` is `RESET`.
    pub fn has_reset(self) -> bool {
        self.high & 0x80 != 0
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireAtmega328p {
    pub(crate) name: String,
    pins: PinMap,
    firmware: String,
    clock_hz: WireInt<u32>,
    fuses: WireFuses,
    /// Optional, so a netlist written before the chip ran a bootloader keeps its meaning.
    #[serde(default)]
    bootloader: Option<Bootloader>,
    /// Optional, so a netlist written before the chip ran its power-on start keeps its meaning.
    #[serde(default)]
    start: Start,
    output: WireOutputStage,
    pull_up_resistance: WireValue,
    reset_pull_up_resistance: WireValue,
    leakage_resistance: WireValue,
    input_threshold: WireThreshold,
    reset_threshold: WireThreshold,
    /// Optional, so a netlist written before the chip drew its own current keeps its meaning.
    #[serde(default)]
    active_current: Option<WireValue>,
    /// Optional, so a netlist written before the chip drew less in reset keeps its meaning.
    #[serde(default)]
    reset_current: Option<WireValue>,
    /// Optional, so a netlist written before the chip had ratings keeps its meaning.
    #[serde(default)]
    ratings: Option<WireRatings>,
}

/// Every key is required, and `null` leaves that rating out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    pin_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    reset_voltage: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireFuses {
    low: u8,
    high: u8,
    extended: u8,
}

pub(crate) fn resolve_atmega328p(ctx: ParseCtx<'_>, wire: WireAtmega328p) -> Option<Atmega328p> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let ohm = |field, value, out: &mut Vec<Diagnostic>| {
        resolve_value(part_ref, field, "ohm", true, value, out)
    };
    let pins = resolve_some_pins(
        name,
        &Atmega328p::PINS,
        Atmega328p::REQUIRED,
        &wire.pins.0,
        nets,
        out,
    )
    .and_then(|(pins, names)| one_ground(name, pins, nets, out).map(|pins| (pins, names)));
    let firmware = match parse_hex(&wire.firmware) {
        Ok(flash) => Some(Firmware { flash }),
        Err(fault) => {
            out.push(Diagnostic::NetlistFirmware {
                part: part_ref.clone(),
                line: fault.line,
                rule: firmware_rule(fault.rule),
            });
            None
        }
    };
    let clock_hz = resolve_int(part_ref, "clock_hz", "Hz", wire.clock_hz, out);
    let fuses = resolve_fuses(part_ref, &wire.fuses, wire.bootloader.is_some(), out);
    let output = resolve_output_stage(part_ref, wire.output, out);
    let pull_up = ohm("pull_up_resistance", wire.pull_up_resistance, out);
    let reset_pull_up = ohm(
        "reset_pull_up_resistance",
        wire.reset_pull_up_resistance,
        out,
    );
    let leakage = ohm("leakage_resistance", wire.leakage_resistance, out);
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let reset_threshold = resolve_threshold(
        part_ref,
        ["reset_threshold.low", "reset_threshold.high"],
        wire.reset_threshold,
        out,
    );
    let active_current = match wire.active_current {
        None => Some(None),
        Some(value) => resolve_value(part_ref, "active_current", "A", true, value, out).map(Some),
    };
    let reset_current = match wire.reset_current {
        None => Some(None),
        Some(value) => resolve_value(part_ref, "reset_current", "A", true, value, out).map(Some),
    };
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => resolve_ratings(part_ref, wire, out).map(Some),
    };
    let (pins, names) = pins?;
    Some(Atmega328p {
        pins,
        names,
        firmware: firmware?,
        clock_hz: clock_hz?,
        fuses: fuses?,
        bootloader: wire.bootloader,
        start: wire.start,
        output: output?,
        pull_up_resistance: pull_up?,
        reset_pull_up_resistance: reset_pull_up?,
        leakage_resistance: leakage?,
        input_threshold: input_threshold?,
        reset_threshold: reset_threshold?,
        active_current: active_current?,
        reset_current: reset_current?,
        ratings: ratings?,
    })
}

fn resolve_ratings(
    part: &Ref,
    wire: WireRatings,
    out: &mut Vec<Diagnostic>,
) -> Option<Atmega328pRatings> {
    let pin_current = resolve_rating(part, "ratings.pin_current", "A", wire.pin_current, out);
    let supply_current = resolve_rating(
        part,
        "ratings.supply_current",
        "A",
        wire.supply_current,
        out,
    );
    let rail_margin = resolve_limit(part, "ratings.rail_margin", "V", wire.rail_margin, out);
    let reset_voltage = resolve_limit(part, "ratings.reset_voltage", "V", wire.reset_voltage, out);
    let supply_voltage = resolve_limit(
        part,
        "ratings.supply_voltage",
        "V",
        wire.supply_voltage,
        out,
    );
    let supply_min = resolve_limit(part, "ratings.supply_min", "V", wire.supply_min, out);
    let supply_max = resolve_limit(part, "ratings.supply_max", "V", wire.supply_max, out);
    Some(Atmega328pRatings {
        pin_current: pin_current?,
        supply_current: supply_current?,
        rail_margin: rail_margin?,
        reset_voltage: reset_voltage?,
        supply_voltage: supply_voltage?,
        supply_min: supply_min?,
        supply_max: supply_max?,
    })
}

/// Figure 1-1 names pins 8 and 22 `GND`, one function, so they name one net.
fn one_ground(
    part: &Name,
    pins: Vec<NetId>,
    nets: &BTreeMap<String, NetId>,
    out: &mut Vec<Diagnostic>,
) -> Option<Vec<NetId>> {
    let index = |pin| Atmega328p::PINS.iter().position(|&p| p == pin).unwrap();
    let (gnd_8, gnd_22) = (pins[index("GND_8")], pins[index("GND_22")]);
    if gnd_8 == gnd_22 {
        return Some(pins);
    }
    let name = |id| {
        let (net, _) = nets.iter().find(|&(_, &net)| net == id).unwrap();
        Name::new(net).expect("a resolved net name")
    };
    let pin = |pin| Ref::Pin(part.clone(), Name::new(pin).expect("kind pin name"));
    out.push(Diagnostic::NetlistSameNet {
        pin: pin("GND_22"),
        with: pin("GND_8"),
        found: name(gnd_22),
        expected: name(gnd_8),
    });
    None
}

/// Each byte the model would not run is `unsupported`: a `CKSEL` outside the crystal and
/// ceramic resonator rows of Table 9-1 or a programmed `CKOUT` (Table 28-9), a programmed
/// `DWEN`, or a programmed `BOOTRST` with no `bootloader` to run from the boot section
/// (Table 28-8), or a reserved `BODLEVEL` (Table 29-12).
fn resolve_fuses(
    part: &Ref,
    wire: &WireFuses,
    bootloader: bool,
    out: &mut Vec<Diagnostic>,
) -> Option<Fuses> {
    let bootrst = if bootloader { 0x00 } else { 0x01 };
    let checks = [
        (
            "fuses.low",
            wire.low,
            matches!(wire.low & 0x0F, 0b0110..=0b1111) && wire.low & 0x40 != 0,
        ),
        (
            "fuses.high",
            wire.high,
            wire.high & 0x40 != 0 && wire.high & bootrst == bootrst,
        ),
        (
            "fuses.extended",
            wire.extended,
            matches!(wire.extended & 0x07, 0b100..=0b111),
        ),
    ];
    let mut ok = true;
    for (field, byte, supported) in checks {
        if !supported {
            ok = false;
            out.push(Diagnostic::NetlistValue {
                part: part.clone(),
                field: field.into(),
                value: f64::from(byte),
                rule: ValueRule::Unsupported,
            });
        }
    }
    ok.then_some(Fuses {
        low: wire.low,
        high: wire.high,
        extended: wire.extended,
    })
}

/// The rule a firmware breaks for each rule the chip's HEX reader names.
fn firmware_rule(rule: HexRule) -> FirmwareRule {
    match rule {
        HexRule::Record => FirmwareRule::Record,
        HexRule::Checksum => FirmwareRule::Checksum,
        HexRule::RecordType => FirmwareRule::RecordType,
        HexRule::AfterEnd => FirmwareRule::AfterEnd,
        HexRule::NoEnd => FirmwareRule::NoEnd,
        HexRule::Empty => FirmwareRule::Empty,
        HexRule::PastFlash => FirmwareRule::PastFlash,
        HexRule::Overlap => FirmwareRule::Overlap,
    }
}
