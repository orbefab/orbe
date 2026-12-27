//! The `sd_card` part, an SD card on SPI. [`model`] is the device, the same one on every chip.
//! This file is its netlist struct, its JSON wire type, its row in the device table, and its
//! electrical side. A host that sends `Spi` records reads the card's answers in them. On a bus
//! that keeps its edges the card reads its pins and drives `DO`.

use serde::Deserialize;

use orbe_model::{Drive, Time};

use crate::active::native::{Env, Hosting, Native, Port as HostPort};
use crate::active::spi::{Bus, Engine};
use crate::active::spi_pins::{Lines, Mode, Pins};
use crate::active::{Chip, Core, Floor, InputLevels, Output, SpiTarget, Stage, Takes};
use crate::blob::{Blob, Role};
use crate::link::{Answers, LinkRow};
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, resolve_pins};
use crate::netlist::{NetId, Netlist, PartId, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::watch::{Guaranteed, Signal, Watch};

pub(crate) mod model;
#[cfg(test)]
mod tests;

const VCC: usize = 0;
const GND: usize = 1;
const CS: usize = 2;
const SCLK: usize = 3;
const DI: usize = 4;
const DO: usize = 5;

/// `DO` to both rails.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(DO, VCC), (DO, GND)];

/// No events.
pub(crate) const ROW: crate::device::Row = crate::device::Row::new(&[]);

/// The card's bus: its pins on a bus that keeps its edges, and the records' engine elsewhere.
#[derive(Clone, Debug)]
pub(crate) struct Port {
    edges: bool,
    pins: Pins,
    records: Engine,
}

impl HostPort<model::SdCard> for Port {
    const PINS: usize = 1;

    fn drive(&self, image: &mut [Drive]) {
        if self.edges {
            HostPort::<model::SdCard>::drive(&self.pins, image);
        } else {
            image[0] = Drive::Off;
        }
    }

    fn due_at(&self) -> Option<Time> {
        HostPort::<model::SdCard>::due_at(&self.pins)
    }

    fn take_due(&mut self, dev: &mut Hosting<model::SdCard>, env: Env<'_>, at: Time) -> bool {
        self.pins.take_due(dev, env, at)
    }

    fn input(&mut self, dev: &mut Hosting<model::SdCard>, env: Env<'_>, at: Time, levels: &[bool]) {
        if self.edges {
            self.pins.input(dev, env, at, levels);
        }
    }

    fn take_records(
        &mut self,
        dev: &mut Hosting<model::SdCard>,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        answers: &mut Answers,
    ) {
        self.records.take_records(dev, env, at, records, answers);
    }

    fn miswired(&self) -> Option<(Time, u16)> {
        HostPort::<model::SdCard>::miswired(&self.records)
    }
}

pub(crate) fn chip(part: PartId, card: &SdCard, edges: bool) -> Chip {
    let pins = card.pins;
    let threshold = &card.input_threshold;
    let against = |pin: usize, fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[pin]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let watch = |pin: usize| Watch {
        rise: against(pin, threshold.rise()),
        fall: against(pin, threshold.fall()),
        gate: None,
        guaranteed: Guaranteed::of(threshold, pins[pin], |low, high| {
            (against(pin, high), against(pin, low))
        }),
    };
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let disk = model::Disk::new(card.image.bytes.clone(), card.blocks);
    let port = Port {
        edges,
        pins: Pins::new(
            Lines {
                cs: model::WATCH_CS,
                sclk: model::WATCH_SCLK,
                mosi: model::WATCH_DI,
            },
            Mode {
                cpol: false,
                cpha: false,
                lsb_first: false,
            },
        ),
        records: Engine::new(Bus {
            data: [pins[DI], pins[DO], pins[DI], pins[DI]],
            reset: None,
            miso: true,
        }),
    };
    Chip {
        part: Some(part),
        outputs: vec![Output {
            pin: pins[DO],
            vcc: pins[VCC],
            gnd: pins[GND],
            high: stage(&card.output.high_drop, &card.output.high_resistance),
            low: stage(&card.output.low_drop, &card.output.low_resistance),
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }],
        watches: vec![watch(CS), watch(SCLK), watch(DI)],
        signals: vec![
            (SdCard::PINS[CS], model::WATCH_CS),
            (SdCard::PINS[DI], model::WATCH_DI),
            (SdCard::PINS[SCLK], model::WATCH_SCLK),
        ],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: Takes {
            spi: (!edges).then_some(SpiTarget {
                cs: pins[CS],
                sclk: pins[SCLK],
                pins: Some([CS, SCLK, DI, DO, DI, DI]),
                shifts: None,
                answers: true,
            }),
            levels: (!edges).then_some(InputLevels {
                vcc: pins[VCC],
                gnd: pins[GND],
                low: threshold.fall(),
                high: threshold.rise(),
                band: threshold.guaranteed(),
                volts: false,
                below: None,
                above: None,
                floor: Floor::Volts(2.7),
            }),
            ..Takes::default()
        },
        core: Core::Device(Box::new(Native::new(
            model::SdCard::with_disk(disk),
            port,
            0,
        ))),
    }
}

/// `chip`, when it is an SD card, reading its pins, for a bus that keeps its edges.
pub(crate) fn keep_edges(netlist: &Netlist, chip_in: &mut Chip) {
    if let Some(part) = chip_in.part
        && let crate::netlist::Model::Chip(crate::netlist::Chip::SdCard(card)) =
            &netlist.part(part).model
    {
        *chip_in = chip(part, card, true);
    }
}

/// What the card in `core` holds, when it is one.
pub(crate) fn disk(core: &Core) -> Option<&model::Disk> {
    let Core::Device(core) = core else {
        return None;
    };
    let native = core
        .as_any()
        .downcast_ref::<Native<model::SdCard, Port>>()?;
    Some(native.device().disk())
}

pub(crate) fn input_bands(card: &SdCard) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [CS, SCLK, DI].map(|pin| (SdCard::PINS[pin], card.pins[pin])),
        card.pins[VCC],
        card.pins[GND],
        &card.input_threshold,
        false,
    )
}

/// An SD card on SPI, a high capacity one, with `blocks` blocks of 512 bytes whose first bytes
/// are `image`'s.
#[derive(Clone, Debug, PartialEq)]
pub struct SdCard {
    pub pins: [NetId; 6],
    pub output: OutputStage,
    pub input_threshold: Threshold,
    pub image: Blob,
    pub blocks: u32,
}

impl SdCard {
    pub const PINS: [&'static str; 6] = ["VCC", "GND", "CS", "SCLK", "DI", "DO"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSdCard {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    input_threshold: WireThreshold,
    image: crate::mcu::espressif::WireBlob,
    blocks: u32,
}

impl WireSdCard {
    pub(crate) fn blob_names(&self) -> Vec<crate::blob::Sha256> {
        vec![self.image.sha256]
    }
}

pub(crate) fn resolve_sd_card(ctx: ParseCtx<'_>, wire: WireSdCard) -> Option<SdCard> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        blobs,
        ..
    } = ctx;
    let pins = resolve_pins(name, SdCard::PINS, &wire.pins.0, nets, out);
    let output = resolve_output_stage(part_ref, wire.output, out);
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let image = crate::mcu::espressif::find(part_ref, Role::Card, &wire.image, blobs, out);
    Some(SdCard {
        pins: pins?,
        output: output?,
        input_threshold: input_threshold?,
        image: image?,
        blocks: wire.blocks.next_multiple_of(model::CAPACITY_STEP),
    })
}
