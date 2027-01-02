//! The coverage list: what a netlist runs simplified, so a run can say what it did not check.
//!
//! A bus that runs as records carries whole records in place of pin edges, as
//! `docs/engine/avr.md` and `active/route.rs` say which lines may. The run then solves no edge
//! on those lines. A reading of one of their nets reads the line's idle level while a record is
//! held, and an LED or resistor an ATmega328P's SPI line feeds shows the pin's idle level for the
//! whole burst. The list names each such bus once, with the nets and parts it touches. A
//! reading of one of those is affected, and a run shows the note beside it.
//!
//! The edge check judges only a clocked bus's clock and data lines, as `crate::edges` says. The
//! list names each line it leaves unjudged once, with every chip pin on it, such as a 1-Wire
//! line or a latch. That line's readings are solved as ever, so no reading carries its note.
//!
//! When the netlist has a `wiring`, the list keeps only what reaches a net it names, one the
//! maker wires. A board's own simplification that no wiring reaches, such as the records to its
//! own LED, is the board's design, which its card lists.

use crate::active::Core;
use crate::active::route::{NetLines, led_loads, pulse_chain};
use crate::edges::Edges;
use crate::mcu::Mcu;
use crate::name::Ref;
use crate::netlist::{Model, NetId, Netlist, PartId};
use crate::newton::Circuit;

/// What a netlist runs simplified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Covering {
    /// A part takes SPI as whole records.
    SpiRecords,
    /// A part takes its pulse train as whole records.
    PulseRecords,
    /// A microcontroller runs its I2C bus as whole records while its I2C hardware drives the
    /// pins. The edge check still judges each line from the edges the records carry.
    I2cRecords,
    /// A microcontroller sends SPI as records past parts that do not read the bus.
    IdleLoads,
    /// A part takes the bits a microcontroller's firmware shifts out on two port pins as whole
    /// records while its port drives both pins.
    BangRecords,
    /// An ATmega328P sends the bits its firmware shifts out on two port pins as records past
    /// parts that do not read the bus.
    BangIdleLoads,
    /// A chip pin's line follows no bus clock, such as a 1-Wire line or a latch, so the edge check
    /// does not judge it.
    UnjudgedEdges,
}

/// One simplified bus.
#[derive(Clone, Debug, PartialEq)]
pub struct Covered {
    pub kind: Covering,
    /// The part that takes the records, the chip that sends them past its loads, or the first
    /// chip on a line the edge check does not judge.
    pub part: Ref,
    /// The loads that show an idle level, for [`Covering::IdleLoads`], or every chip pin on a
    /// line the edge check does not judge, for [`Covering::UnjudgedEdges`].
    pub loads: Vec<Ref>,
    /// The nets the records run on.
    pub nets: Vec<Ref>,
}

impl Covered {
    /// One sentence, with refs named by `namer`.
    pub fn message_in(&self, namer: &dyn Fn(&Ref) -> String) -> String {
        let part = namer(&self.part);
        match self.kind {
            Covering::SpiRecords => format!(
                "{part} takes SPI as whole records while its master's SPI hardware drives the bus, so the run solves no edge on its clock and data lines then"
            ),
            Covering::PulseRecords => format!(
                "{part} takes its pulse train as whole records, so the run solves no edge on its data line"
            ),
            Covering::I2cRecords => format!(
                "{part} runs I2C as whole records while its I2C hardware drives SCL and SDA, so the run solves no edge on those lines and checks each edge's rise from the records"
            ),
            Covering::IdleLoads => {
                let loads: Vec<String> = self.loads.iter().map(namer).collect();
                format!(
                    "{part} sends SPI as records while its SPI hardware drives SCK and MOSI, so {} on those lines show the pin's idle level while a burst is held",
                    loads.join(", ")
                )
            }
            Covering::BangRecords => format!(
                "{part} takes the bits its master's firmware shifts out on two port pins as whole records while the port drives both pins, so the run solves no edge on its clock and data lines then"
            ),
            Covering::BangIdleLoads => {
                let loads: Vec<String> = self.loads.iter().map(namer).collect();
                format!(
                    "{part} sends the bits its firmware shifts out on two port pins as records while its port drives both pins, so {} on those lines show the level the pin held before each burst while it is held",
                    loads.join(", ")
                )
            }
            Covering::UnjudgedEdges => {
                let pins: Vec<String> = self.loads.iter().map(namer).collect();
                let pins = match pins.as_slice() {
                    [rest @ .., last] if !rest.is_empty() => {
                        format!("{} and {last}", rest.join(", "))
                    }
                    _ => pins.concat(),
                };
                format!(
                    "the line on {pins} follows no bus clock, so the edge check does not judge how fast its edges are"
                )
            }
        }
    }

    /// Every ref a reading of which it affects: its nets, and its loads. A line the edge check
    /// leaves unjudged is solved as ever, so none of its readings is affected.
    pub fn refs(&self) -> Box<dyn Iterator<Item = &Ref> + '_> {
        match self.kind {
            Covering::UnjudgedEdges => Box::new(std::iter::empty()),
            _ => Box::new(self.nets.iter().chain(&self.loads)),
        }
    }
}

/// The coverage list of `netlist`, in part order. Empty when the netlist builds no circuit.
pub fn coverage(netlist: &Netlist) -> Vec<Covered> {
    Circuit::new(netlist.clone()).map_or_else(|_| Vec::new(), |circuit| of(&circuit))
}

/// The coverage list of `circuit`.
pub(crate) fn of(circuit: &Circuit) -> Vec<Covered> {
    let netlist = &circuit.netlist;
    let lines = NetLines::new(netlist);
    let net = |id: NetId| Ref::Net(netlist.net_name(id).clone());
    let on_lines = |nets: &[NetId]| -> Vec<NetId> {
        let mut all: Vec<NetId> = nets
            .iter()
            .flat_map(|&n| lines.line(n).iter().copied())
            .filter(|&n| !lines.fixed(n))
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    // The capacitors on the lines of `pins`.
    let capacitors = |pins: &[NetId]| -> Vec<PartId> {
        let on = |net: &NetId| pins.iter().any(|&pin| lines.same(*net, pin));
        let parts = netlist.parts().filter(|(_, part)| {
            matches!(part.model, Model::Capacitor(_)) && part.model.pins().iter().any(on)
        });
        parts.map(|(id, _)| id).collect()
    };
    let mut covered = Vec::new();
    // Each item with the nets it runs on, kept only when the maker's wiring reaches one.
    let mut push = |kind, part: Ref, loads: Vec<Ref>, nets: Vec<NetId>| {
        if nets.iter().any(|&n| netlist.wired(n)) {
            covered.push(Covered {
                kind,
                part,
                loads,
                nets: nets.into_iter().map(net).collect(),
            });
        }
    };
    // The clock and pulse nets of each bus a chip is armed to run as records.
    let mut spi_clocks = Vec::new();
    let mut bang_clocks = Vec::new();
    let mut pulse_senders = Vec::new();
    let push_bits = |nets: &mut Vec<NetId>, outputs: &[crate::active::Output], bits: u64| {
        for (k, out) in outputs.iter().enumerate() {
            if bits >> k & 1 != 0 {
                nets.push(out.pin);
            }
        }
    };
    for chip in &circuit.actives {
        match &chip.core {
            Core::Mcu(Mcu::Atmega328p(host)) => {
                let [sck, _, _] = orbe_microchip::Bridge::spi_outputs();
                if host.mcu.holds_spi() {
                    spi_clocks.push(chip.outputs[sck].pin);
                }
                bang_clocks.extend(
                    (host.mcu.holds_bang().iter()).map(|&[clock, _]| chip.outputs[clock].pin),
                );
            }
            Core::Mcu(Mcu::Esp32(host)) => {
                let [spi, pulses] = host.mcu.armed();
                push_bits(&mut spi_clocks, &chip.outputs, spi);
                push_bits(&mut pulse_senders, &chip.outputs, pulses);
            }
            Core::Mcu(Mcu::Esp32s3(host)) => {
                let [spi, pulses] = host.mcu.armed();
                push_bits(&mut spi_clocks, &chip.outputs, spi);
                push_bits(&mut pulse_senders, &chip.outputs, pulses);
            }
            _ if chip.sends
                && !matches!(&chip.core, Core::Mcu(_))
                && !matches!(&chip.core, Core::Device(core) if core.relay().is_some()) =>
            {
                for out in &chip.outputs {
                    spi_clocks.push(out.pin);
                    pulse_senders.push(out.pin);
                }
            }
            _ => {}
        }
    }
    let linked_pulses: Vec<usize> = pulse_chain(netlist, &circuit.actives)
        .into_iter()
        .filter(|link| link.linked)
        .map(|link| link.slot)
        .collect();
    let on_clock = |clocks: &[NetId], sclk: NetId| clocks.iter().any(|&net| lines.same(net, sclk));
    let mut records: Vec<NetId> = Vec::new();
    for (slot, chip) in circuit.actives.iter().enumerate() {
        let Some(part) = chip.part else {
            continue;
        };
        let model = &netlist.part(part).model;
        let name = Ref::Part(netlist.part(part).name.clone());
        if let Some(spi) = chip.takes.spi {
            // The clock and the data lanes, not chip select, whose edges the run solves.
            let mut pins = vec![spi.sclk];
            if let Some(indices) = spi.pins {
                pins.extend(
                    indices[2..]
                        .iter()
                        .filter_map(|&k| model.pins().get(k).copied()),
                );
            }
            let nets = on_lines(&pins);
            let hard = on_clock(&spi_clocks, spi.sclk);
            let bang = on_clock(&bang_clocks, spi.sclk);
            if hard || bang {
                records.extend(&nets);
            }
            if hard {
                push(Covering::SpiRecords, name.clone(), Vec::new(), nets.clone());
                let held = capacitors(&pins);
                let sender = circuit.actives.iter().find(|sender| {
                    matches!(&sender.core, Core::Mcu(Mcu::Esp32(_) | Mcu::Esp32s3(_)))
                        && (sender.outputs.iter()).any(|out| lines.same(out.pin, spi.sclk))
                });
                if let Some(sender) = sender.and_then(|sender| sender.part)
                    && !held.is_empty()
                {
                    let name = |id: PartId| Ref::Part(netlist.part(id).name.clone());
                    let held = held.into_iter().map(name).collect();
                    push(Covering::IdleLoads, name(sender), held, on_lines(&pins));
                }
            }
            if bang {
                push(Covering::BangRecords, name.clone(), Vec::new(), nets);
            }
        }
        if let Some(pulses) = chip.takes.pulses
            && (linked_pulses.contains(&slot) || on_clock(&pulse_senders, pulses))
        {
            let nets = on_lines(&[pulses]);
            records.extend(&nets);
            push(Covering::PulseRecords, name.clone(), Vec::new(), nets);
        }
        for lines in crate::mcu::i2c_records::armed_lines(chip) {
            let nets = on_lines(&lines);
            records.extend(&nets);
            push(Covering::I2cRecords, name.clone(), Vec::new(), nets);
        }
        let spi = matches!(&chip.core, Core::Mcu(Mcu::Atmega328p(host)) if host.mcu.holds_spi());
        if spi {
            let [sck, mosi, _] = orbe_microchip::Bridge::spi_outputs();
            let pins = [chip.outputs[sck].pin, chip.outputs[mosi].pin];
            let loads: Vec<Ref> = led_loads(netlist)
                .iter()
                .filter(|load| pins.iter().any(|&pin| lines.same(load.from, pin)))
                .flat_map(|load| [load.resistor, load.led])
                .chain(capacitors(&pins))
                .map(|id| Ref::Part(netlist.part(id).name.clone()))
                .collect();
            if !loads.is_empty() {
                push(Covering::IdleLoads, name.clone(), loads, on_lines(&pins));
            }
        }
        if let Core::Mcu(Mcu::Atmega328p(host)) = &chip.core {
            let pins: Vec<NetId> = (host.mcu.holds_bang().iter())
                .flatten()
                .map(|&output| chip.outputs[output].pin)
                .collect();
            let loads: Vec<Ref> = led_loads(netlist)
                .iter()
                .filter(|load| pins.iter().any(|&pin| lines.same(load.from, pin)))
                .flat_map(|load| [load.resistor, load.led])
                .map(|id| Ref::Part(netlist.part(id).name.clone()))
                .collect();
            if !loads.is_empty() {
                push(Covering::BangIdleLoads, name, loads, on_lines(&pins));
            }
        }
    }
    // Each line the edge check leaves unjudged, with every chip pin on it, past a line that runs
    // as records, which its own note already names.
    let edges = Edges::new(netlist, &circuit.actives, &circuit.logic_refs());
    let mut unjudged: Vec<(NetId, PartId, Vec<Ref>)> = Vec::new();
    for line in edges.unjudged() {
        if records.contains(&line.net) {
            continue;
        }
        let pin = Ref::Logic(netlist.part(line.part).name.clone(), line.pin.clone());
        match unjudged.iter_mut().find(|(net, _, _)| *net == line.net) {
            Some((_, first, pins)) => {
                *first = (*first).min(line.part);
                pins.push(pin);
            }
            None => unjudged.push((line.net, line.part, vec![pin])),
        }
    }
    unjudged.sort_by_key(|(_, first, _)| *first);
    for (net, first, mut pins) in unjudged {
        pins.sort();
        let name = Ref::Part(netlist.part(first).name.clone());
        push(Covering::UnjudgedEdges, name, pins, vec![net]);
    }
    covered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::name::Name;

    fn part(name: &str) -> Ref {
        Ref::Part(Name::new(name).expect("a valid name"))
    }

    #[test]
    fn an_idle_load_note_names_each_load() {
        let covered = Covered {
            kind: Covering::IdleLoads,
            part: part("u1"),
            loads: vec![part("r1"), part("led1")],
            nets: Vec::new(),
        };
        assert_eq!(
            covered.message_in(&|r| r.to_string()),
            "#u1 sends SPI as records while its SPI hardware drives SCK and MOSI, so #r1, #led1 on those lines show the pin's idle level while a burst is held"
        );
    }
}
