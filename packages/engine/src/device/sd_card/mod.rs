//! The `sd_card` part, an SD card on SPI. [`model`] is the device, the same one on every chip.
//! This file is its netlist struct, its JSON wire type, its row in the device table, and its
//! electrical side. A host that sends `Spi` records reads the card's answers in them. On a bus
//! that keeps its edges the card reads its pins and drives `DO`.

use serde::Deserialize;

use orbe_model::{Device, Drive, Time};

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::native::{Env, Hosting, Native, Port as HostPort};
use crate::active::spi::{Bus, Engine};
use crate::active::spi_pins::{Lines, Mode, Pins};
use crate::active::{Chip, Core, Floor, InputLevels, Output, SpiTarget, Stage, Takes};
use crate::blob::{Blob, Role, Sha256};
use crate::diagnostic::{Bounds, Diagnostic, ProtocolRule, ValueRule};
use crate::link::{Answers, LinkRow};
use crate::mcu::espressif::{WireBlob, find};
use crate::mna::Node;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{ParseCtx, PinMap, WireValue, bounded, resolve_limit, resolve_pins};
use crate::netlist::{Model, NetId, Netlist, PartId, Schedule, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

pub(crate) mod model;
#[cfg(test)]
mod tests;

pub(crate) use model::Disk;

const VCC: usize = 0;
const GND: usize = 1;
const CS: usize = 2;
const SCLK: usize = 3;
const DI: usize = 4;
const DO: usize = 5;

/// `DO` to both rails.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(DO, VCC), (DO, GND)];

/// `inserted`: true while the card is in its socket.
const INSERTED: InputSpec = InputSpec {
    name: "inserted",
    initial_field: "inserted.initial",
    events_field: "inserted.events",
    unit: "1",
    kind: InputKind::Bool,
};

/// No events. `inserted` is a live input.
pub(crate) const ROW: Row = Row::with_inputs(&[], &[INSERTED]);

const _: () = ROW.check_inputs(model::SdCard::INPUTS);

/// The card's bus: the records' engine, or its pins on a bus that keeps its edges.
#[derive(Clone, Debug)]
pub(crate) enum Port {
    Records(Engine),
    Edges(Edges),
}

/// The card's pins, with what a part that holds `DO` does while its `CS` is high.
#[derive(Clone, Debug)]
pub(crate) struct Edges {
    pins: Pins,
    holds: bool,
    /// Whether another chip answers on the line it holds.
    shared: bool,
    sclk: bool,
    /// The first clock another part was to answer, with `DO` held.
    held: Option<Time>,
}

type Dev = Hosting<model::SdCard>;

impl HostPort<model::SdCard> for Port {
    const PINS: usize = 1;

    fn drive(&self, image: &mut [Drive]) {
        match self {
            Port::Records(_) => image[0] = Drive::Off,
            Port::Edges(edges) => {
                HostPort::<model::SdCard>::drive(&edges.pins, image);
                if edges.holds && image[0] == Drive::Off {
                    image[0] = Drive::Low;
                }
            }
        }
    }

    fn due_at(&self) -> Option<Time> {
        match self {
            Port::Records(_) => None,
            Port::Edges(edges) => HostPort::<model::SdCard>::due_at(&edges.pins),
        }
    }

    fn take_due(&mut self, dev: &mut Dev, env: Env<'_>, at: Time) -> bool {
        match self {
            Port::Records(engine) => engine.take_due(dev, env, at),
            Port::Edges(edges) => edges.pins.take_due(dev, env, at),
        }
    }

    fn input(&mut self, dev: &mut Dev, env: Env<'_>, at: Time, levels: &[bool]) {
        if let Port::Edges(edges) = self {
            let sclk = levels[model::WATCH_SCLK];
            if edges.shared && levels[model::WATCH_CS] && sclk && !edges.sclk {
                edges.held.get_or_insert(at);
            }
            edges.sclk = sclk;
            edges.pins.input(dev, env, at, levels);
        }
    }

    fn broke(&self, found: &mut Vec<(ProtocolRule, Time)>) {
        if let Port::Edges(Edges { held: Some(at), .. }) = self {
            found.push((ProtocolRule::MisoHeld, *at));
        }
    }

    fn take_records(
        &mut self,
        dev: &mut Dev,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        answers: &mut Answers,
    ) {
        if let Port::Records(engine) = self {
            engine.take_records(dev, env, at, records, answers);
        }
    }

    fn miswired(&self) -> Option<(Time, u16)> {
        match self {
            Port::Records(engine) => HostPort::<model::SdCard>::miswired(engine),
            Port::Edges(_) => None,
        }
    }
}

/// How a card meets its bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum On {
    /// It takes `Spi` records.
    Records,
    /// It reads its pins. `shared` when another chip answers on the line of its `DO`.
    Edges { shared: bool },
}

/// Whether a chip in `actives` other than a microcontroller and `part` answers on the net of
/// `card`'s `DO`, which a card that holds it keeps from the host.
pub(crate) fn shares_do(actives: &[Chip], part: PartId, card: &SdCard) -> bool {
    actives.iter().any(|chip| {
        chip.part != Some(part)
            && !matches!(chip.core, Core::Mcu(_))
            && (chip.outputs.iter()).any(|output| output.pin == card.pins[DO])
    })
}

pub(crate) fn chip(part: PartId, card: &SdCard, on: On) -> Chip {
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
    let margin = (card.ratings.as_ref())
        .and_then(|ratings| ratings.rail_margin.as_ref())
        .map(|margin| margin.si.get());
    let most = (card.ratings.as_ref())
        .and_then(|ratings| ratings.input_voltage.as_ref())
        .map(|most| Ceiling::Fixed(most.si.get()));
    let (port, takes) = if let On::Edges { shared } = on {
        let lines = Lines {
            cs: model::WATCH_CS,
            sclk: model::WATCH_SCLK,
            mosi: model::WATCH_DI,
        };
        let mode = Mode {
            cpol: false,
            cpha: false,
            lsb_first: false,
        };
        let edges = Edges {
            pins: Pins::new(lines, mode),
            holds: card.holds_output,
            shared: card.holds_output && shared,
            sclk: false,
            held: None,
        };
        (Port::Edges(edges), Takes::default())
    } else {
        let bus = Bus {
            data: [pins[DI], pins[DO], pins[DI], pins[DI]],
            reset: None,
            miso: true,
            clocked: None,
        };
        let takes = Takes {
            spi: Some(SpiTarget {
                cs: pins[CS],
                sclk: pins[SCLK],
                pins: Some([CS, SCLK, DI, DO, DI, DI]),
                shifts: None,
                cs_watch: Some(model::WATCH_CS),
                reset_watch: None,
                edges: false,
            }),
            levels: Some(InputLevels {
                vcc: pins[VCC],
                gnd: pins[GND],
                low: threshold.fall(),
                high: threshold.rise(),
                band: threshold.guaranteed(),
                volts: false,
                below: margin,
                above: most.or(margin.map(Ceiling::OverSupply)),
                floor: Floor::Volts(model::VDD_MIN_V),
            }),
            ..Takes::default()
        };
        (Port::Records(Engine::new(bus)), takes)
    };
    let image = (card.image.as_ref()).map_or_else(|| [].into(), |image| image.bytes.clone());
    let device = model::SdCard::holding(Disk::new(image, card.blocks), card.write_time_ps)
        .held_low(card.holds_output);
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
        takes,
        core: Core::Device(Box::new(Native::new(device, port, 0))),
    }
}

/// Whether `card` holds `net`, its `DO`, while its `CS` is high.
pub(crate) fn holds(card: &SdCard, net: NetId) -> bool {
    card.holds_output && card.pins[DO] == net
}

/// The card `chip` is, when it is one.
pub(crate) fn card<'n>(netlist: &'n Netlist, chip: &Chip) -> Option<(PartId, &'n SdCard)> {
    let part = chip.part?;
    match &netlist.part(part).model {
        Model::Chip(crate::netlist::Chip::SdCard(card)) => Some((part, card)),
        _ => None,
    }
}

/// What the card in `core` holds, when it is one.
pub(crate) fn disk(core: &Core) -> Option<&Disk> {
    let Core::Device(core) = core else {
        return None;
    };
    let native = (core.as_any()).downcast_ref::<Native<model::SdCard, Port>>()?;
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

/// The card's voltage ratings, `None` when it has no `ratings` object. `VCC` takes `-rail_margin`
/// to `supply_voltage` over `GND`, and each input `-rail_margin` to `VCC + rail_margin`, or to
/// `input_voltage` when the part gives it.
pub(crate) fn pin_ratings(card: &SdCard) -> Option<PinRatings> {
    let ratings = card.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|value| value.si.get());
    let below = si(&ratings.rail_margin);
    let window = |pin: usize, above: Option<Ceiling>| {
        (below.is_some() || above.is_some()).then_some(PinWindow {
            pin: SdCard::PINS[pin],
            net: card.pins[pin],
            below,
            above,
        })
    };
    let supply = window(VCC, si(&ratings.supply_voltage).map(Ceiling::Fixed));
    let most = (si(&ratings.input_voltage).map(Ceiling::Fixed)).or(below.map(Ceiling::OverSupply));
    let inputs = [CS, SCLK, DI].map(|pin| window(pin, most));
    let supply_min = si(&ratings.supply_min).map(|min| SupplyMin {
        pin: SdCard::PINS[VCC],
        net: card.pins[VCC],
        gnd: card.pins[GND],
        min,
        clock_hz: None,
    });
    Some(PinRatings {
        outputs: vec![SdCard::PINS[DO]],
        pin_current: None,
        supply_current: None,
        vcc: (SdCard::PINS[VCC], card.pins[VCC]),
        gnd: (SdCard::PINS[GND], card.pins[GND]),
        windows: supply
            .into_iter()
            .chain(inputs.into_iter().flatten())
            .collect(),
        supply_mins: supply_min.into_iter().collect(),
        supply_max: None,
    })
}

/// A high capacity SD card on SPI, with `blocks` blocks of 512 bytes. Its first bytes are
/// `image`'s, and every byte past them, or with no `image` every byte, is 0. `inputs` holds the
/// `inserted` schedule.
#[derive(Clone, Debug, PartialEq)]
pub struct SdCard {
    pub pins: [NetId; 6],
    pub output: OutputStage,
    pub input_threshold: Threshold,
    pub image: Option<Blob>,
    pub blocks: u32,
    /// Picoseconds the card is busy after each block it takes.
    pub write_time_ps: u64,
    /// Drives `DO` while its `CS` is high too, as a module whose buffer is always on does.
    pub holds_output: bool,
    pub inputs: LiveInputs,
    pub ratings: Option<SdCardRatings>,
}

/// An SD card's voltage ratings. Each is `None` when the part leaves it unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct SdCardRatings {
    /// Volt. How far `VCC` and the inputs may sit below `GND`, and the inputs above `VCC`.
    pub rail_margin: Option<Value>,
    /// Volt. The most an input may sit above `GND` whatever `VCC` is, as a buffer in front of
    /// the card takes. It replaces the inputs' ceiling of `rail_margin`.
    pub input_voltage: Option<Value>,
    /// Volt. The most `VCC` may sit above `GND`.
    pub supply_voltage: Option<Value>,
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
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
    #[serde(default)]
    image: Option<WireBlob>,
    blocks: u32,
    #[serde(default)]
    write_time: Option<WireValue>,
    #[serde(default)]
    holds_output: bool,
    #[serde(default)]
    inserted: Option<WirePosition>,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    rail_margin: Option<WireValue>,
    #[serde(default)]
    input_voltage: Option<WireValue>,
    #[serde(default)]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
}

impl WireSdCard {
    pub(crate) fn blob_names(&self) -> Vec<Sha256> {
        self.image.iter().map(|image| image.sha256).collect()
    }
}

pub(crate) fn resolve_sd_card(ctx: ParseCtx<'_>, wire: WireSdCard) -> Option<SdCard> {
    let ParseCtx {
        name,
        part,
        nets,
        out,
        blobs,
        ..
    } = ctx;
    let pins = resolve_pins(name, SdCard::PINS, &wire.pins.0, nets, out);
    let output = resolve_output_stage(part, wire.output, out);
    let input_threshold = resolve_threshold(
        part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    // The CSD counts in steps of 512 KB, and the card is no smaller than what it came with.
    let held = wire.image.as_ref().map_or(0, |image| image.bytes);
    let min = held
        .div_ceil(model::BLOCK as u64)
        .max(u64::from(model::CAPACITY_STEP));
    let blocks = wire.blocks;
    let fits = blocks.is_multiple_of(model::CAPACITY_STEP)
        && (min..=u64::from(model::CAPACITY_MAX)).contains(&u64::from(blocks));
    if !fits {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: "blocks".into(),
            value: f64::from(blocks),
            rule: ValueRule::Range(Bounds::Span {
                unit: "blocks in steps of 1024",
                min: Some(min.next_multiple_of(u64::from(model::CAPACITY_STEP)) as f64),
                max: Some(f64::from(model::CAPACITY_MAX)),
            }),
        });
    }
    let image = match &wire.image {
        None => Some(None),
        Some(image) => find(part, Role::Card, image, blobs, out).map(Some),
    };
    let write_time_ps = match wire.write_time {
        None => Some(model::WRITE_PS),
        Some(time) => {
            let whole = |ps: f64| {
                let fits = ps.fract() == 0.0 && (1.0..=model::WRITE_MAX_PS as f64).contains(&ps);
                (!fits).then_some(ValueRule::Range(Bounds::Time {
                    min_ps: 1,
                    max_ps: model::WRITE_MAX_PS,
                }))
            };
            bounded(part, "write_time", "ps", time, whole, out).map(|time| time.si.get() as u64)
        }
    };
    let inserted = match wire.inserted {
        None => Some(Schedule {
            initial: Value {
                si: crate::finite::Finite::new(1.0).expect("one is finite"),
            },
            events: Vec::new(),
        }),
        Some(wire) => super::resolve_live_input(part, &INSERTED, wire, out),
    };
    let ratings = wire.ratings.map(|wire| {
        let mut limit = |field, value| resolve_limit(part, field, "V", value, out);
        let rail_margin = limit("ratings.rail_margin", wire.rail_margin);
        let input_voltage = limit("ratings.input_voltage", wire.input_voltage);
        let supply_voltage = limit("ratings.supply_voltage", wire.supply_voltage);
        let supply_min = limit("ratings.supply_min", wire.supply_min);
        Some(SdCardRatings {
            rail_margin: rail_margin?,
            input_voltage: input_voltage?,
            supply_voltage: supply_voltage?,
            supply_min: supply_min?,
        })
    });
    let ratings = match ratings {
        Some(None) => return None,
        ratings => ratings.flatten(),
    };
    Some(SdCard {
        pins: pins?,
        output: output?,
        input_threshold: input_threshold?,
        image: image?,
        blocks: fits.then_some(blocks)?,
        write_time_ps: write_time_ps?,
        holds_output: wire.holds_output,
        inputs: LiveInputs::new(vec![inserted?]),
        ratings,
    })
}
