//! The coverage list: what a netlist runs simplified, so a run can say what it did not check.
//!
//! A bus that runs as records carries whole records in place of pin edges, as
//! `docs/engine/avr.md` and `active/route.rs` say which lines may. The run then solves no edge
//! on those lines. A reading of one of their nets reads the line's idle level while a record is
//! held, and an LED or resistor an ATmega328P's SPI line feeds shows the pin's idle level for the
//! whole burst. The list names each such bus once, with the nets and parts it touches. A
//! reading of one of those is affected, and a run shows the note beside it.

use crate::active::route::{NetLines, led_loads};
use crate::name::Ref;
use crate::netlist::{Model, NetId, Netlist};
use crate::newton::Circuit;

/// What a netlist runs simplified.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Covering {
    /// A part takes SPI as whole records.
    SpiRecords,
    /// A part takes its pulse train as whole records.
    PulseRecords,
    /// An ATmega328P sends SPI as records past parts that do not read the bus.
    IdleLoads,
}

/// One simplified bus.
#[derive(Clone, Debug, PartialEq)]
pub struct Covered {
    pub kind: Covering,
    /// The part that takes the records, or the chip that sends them past its loads.
    pub part: Ref,
    /// The loads that show an idle level, for [`Covering::IdleLoads`].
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
                "{part} takes SPI as whole records, so the run solves no edge on its clock and data lines"
            ),
            Covering::PulseRecords => format!(
                "{part} takes its pulse train as whole records, so the run solves no edge on its data line"
            ),
            Covering::IdleLoads => {
                let loads: Vec<String> = self.loads.iter().map(namer).collect();
                format!(
                    "{part} sends SPI as records, so {} on its SCK and MOSI lines show the pin's idle level while a burst is held",
                    loads.join(", ")
                )
            }
        }
    }

    /// Every ref a reading of which it affects: its nets, and its loads.
    pub fn refs(&self) -> impl Iterator<Item = &Ref> {
        self.nets.iter().chain(&self.loads)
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
    let on_lines = |nets: &[NetId]| -> Vec<Ref> {
        let mut all: Vec<NetId> = nets
            .iter()
            .flat_map(|&n| lines.line(n).iter().copied())
            .filter(|&n| !lines.fixed(n))
            .collect();
        all.sort_unstable();
        all.dedup();
        all.into_iter().map(net).collect()
    };
    let mut covered = Vec::new();
    for chip in &circuit.actives {
        let Some(part) = chip.part else {
            continue;
        };
        let name = Ref::Part(netlist.part(part).name.clone());
        if let Some(spi) = chip.takes.spi {
            covered.push(Covered {
                kind: Covering::SpiRecords,
                part: name.clone(),
                loads: Vec::new(),
                nets: on_lines(&[spi.cs, spi.sclk]),
            });
        }
        if let Some(pulses) = chip.takes.pulses {
            covered.push(Covered {
                kind: Covering::PulseRecords,
                part: name.clone(),
                loads: Vec::new(),
                nets: on_lines(&[pulses]),
            });
        }
        let avr = matches!(
            netlist.part(part).model,
            Model::Chip(crate::netlist::Chip::Atmega328p(_))
        );
        if avr && chip.sends {
            let [sck, mosi, _] = orbe_microchip::Bridge::spi_outputs();
            let pins = [chip.outputs[sck].pin, chip.outputs[mosi].pin];
            let loads: Vec<Ref> = led_loads(netlist)
                .iter()
                .filter(|load| pins.iter().any(|&pin| lines.same(load.from, pin)))
                .flat_map(|load| [load.resistor, load.led])
                .map(|id| Ref::Part(netlist.part(id).name.clone()))
                .collect();
            if !loads.is_empty() {
                covered.push(Covered {
                    kind: Covering::IdleLoads,
                    part: name,
                    loads,
                    nets: on_lines(&pins),
                });
            }
        }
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
            "#u1 sends SPI as records, so #r1, #led1 on its SCK and MOSI lines show the pin's idle level while a burst is held"
        );
    }
}
