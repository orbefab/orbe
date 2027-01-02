//! The round panel controllers on a QSPI bus, `st77916` and `co5300`. [`model`] is the device both
//! share: the command decoder, the registers and the frame memory, with a [`model::Chip`] per
//! controller. [`glass`] draws what the panel shows. This file is each part's netlist struct, its
//! JSON wire type, its row in the device table, and the electrical side: it reads `RST`, `CS` and,
//! on an `st77916`, `BLK` through watches and drives `TE`.
//! The host's SPI engine takes the `Spi` records on its `CS` and `SCLK` nets, and its PWM pin the
//! `Duty` records on `BLK`.

use std::marker::PhantomData;

use serde::de::Error;
use serde::{Deserialize, Deserializer};

use orbe_model::{Device, Fields};

use super::tft::glass_fits;

use crate::active::native::Native;
use crate::active::{Chip, Core, Floor, InputLevels, Output, SpiTarget, Stage, Takes, duty, spi};
use crate::mna::Node;
use crate::netlist::NetId;
use crate::netlist::Netlist;
use crate::netlist::PartId;
use crate::netlist::Threshold;
use crate::netlist::Value;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::ratings::{PinRatings, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

mod glass;
pub(crate) mod model;
#[cfg(test)]
mod tests;

pub use glass::glass;
use model::{Chip as Sheet, QspiPanel as Panel, Window};

const VCC: usize = 0;
const GND: usize = 1;
const CS: usize = 2;
const SCLK: usize = 3;
const D0: usize = 4;
const RST: usize = 8;
const TE: usize = 9;
/// On an `st77916` alone.
const BLK: usize = 10;

/// The pins, of which a `co5300` has the first 10.
const PINS: [&str; 11] = [
    "VCC", "GND", "CS", "SCLK", "D0", "D1", "D2", "D3", "RST", "TE", "BLK",
];

/// The pin pairs the chip joins at DC, for `net.floating`: TE to `VCC` and to `GND`.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(TE, VCC), (TE, GND)];

/// No events. A panel takes its commands from the bus.
pub(crate) const ROW: crate::device::Row = crate::device::Row::new(&[]);

/// The host engines of its SPI bus and of its `BLK` pin, where it has one.
pub(crate) type Port = (spi::Engine, duty::Pin);

pub(crate) fn chip<C: Sheet, const N: usize>(
    part: PartId,
    panel: &QspiPanel<N>,
    netlist: &Netlist,
) -> Chip {
    let pins = panel.pins;
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let output = Output {
        pin: pins[TE],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: stage(&panel.output.high_drop, &panel.output.high_resistance),
        low: stage(&panel.output.low_drop, &panel.output.low_resistance),
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    // V(pin) - f * V(VCC) - (1 - f) * V(GND): the pin against a fraction of the chip's supply.
    let against = |pin: usize, fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[pin]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let threshold = &panel.input_threshold;
    let watch = |pin: usize| Watch {
        rise: against(pin, threshold.rise()),
        fall: against(pin, threshold.fall()),
        gate: None,
        guaranteed: Guaranteed::of(threshold, pins[pin], |low, high| {
            (against(pin, high), against(pin, low))
        }),
    };
    // Only the check of a glass's settings reads the light. A backlight pin wired to nothing counts
    // as lit.
    let blk = pins.get(BLK).copied();
    let wired = blk.is_some_and(|net| {
        (netlist.parts()).any(|(other, own)| other != part && own.model.pins().contains(&net))
    });
    let light = if panel.glass_settings.is_some() && wired {
        Watch {
            guaranteed: None,
            ..watch(BLK)
        }
    } else {
        Watch::comparator(Signal {
            terms: Vec::new(),
            offset: -1.0,
        })
    };
    let mut device = Panel::<C>::new(&Fields::NONE).expect("a QSPI panel takes no params");
    if let Some(GlassArea {
        x,
        y,
        width,
        height,
    }) = panel.glass
    {
        device = device.with_window(Window {
            x0: x,
            y0: y,
            x1: x + width - 1,
            y1: y + height - 1,
        });
    }
    if let Some(glass) = &panel.glass_settings {
        device = device.with_glass(&glass.list);
    }
    Chip {
        part: Some(part),
        outputs: vec![output],
        watches: vec![watch(RST), watch(CS), light],
        signals: vec![(PINS[RST], model::WATCH_RST)],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: Takes {
            spi: Some(SpiTarget {
                cs: pins[CS],
                sclk: pins[SCLK],
                pins: Some([CS, SCLK, D0, D0 + 1, D0 + 2, D0 + 3]),
                shifts: None,
                cs_watch: Some(model::WATCH_CS),
                reset_watch: Some(model::WATCH_RST),
                edges: false,
            }),
            i2c: None,
            duty: blk,
            duty_pin: blk.map(|_| BLK),
            pulses: None,
            pulses_pin: None,
            levels: Some(InputLevels {
                vcc: pins[VCC],
                gnd: pins[GND],
                low: threshold.fall(),
                high: threshold.rise(),
                band: threshold.guaranteed(),
                volts: false,
                below: None,
                above: None,
                floor: Floor::Rated,
            }),
        },
        core: Core::Device(Box::new(Native::new(device, port(&pins), model::OUTPUTS))),
    }
}

fn port(pins: &[NetId]) -> Port {
    let bus = spi::Bus {
        data: [D0, D0 + 1, D0 + 2, D0 + 3].map(|k| pins[k]),
        reset: Some(model::WATCH_RST),
        miso: true,
        clocked: None,
    };
    (spi::Engine::new(bus), duty::Pin)
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands<const N: usize>(dev: &QspiPanel<N>) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [CS, RST].map(|pin| (PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    )
}

/// The part's minimum operating supply voltage on `VCC` over `GND`, `None` when unrated.
pub(crate) fn pin_ratings<const N: usize>(panel: &QspiPanel<N>) -> Option<PinRatings> {
    let min = panel.ratings.as_ref()?.supply_min.as_ref()?.si.get();
    Some(PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc: (PINS[VCC], panel.pins[VCC]),
        gnd: (PINS[GND], panel.pins[GND]),
        windows: Vec::new(),
        supply_mins: vec![SupplyMin {
            pin: PINS[VCC],
            net: panel.pins[VCC],
            gnd: panel.pins[GND],
            min,
            clock_hz: None,
        }],
        supply_max: None,
    })
}

/// A QSPI panel controller, an active chip with no clock of its own. It takes the `Spi` records on
/// its `CS` and `SCLK` nets and, on an `st77916`, the `Duty` records on `BLK`. It reads `RST`, `CS`
/// and, for `glass_settings`, `BLK` through `input_threshold`, fractions of its supply, and
/// drives `TE` through `output` from `VCC` and into `GND`.
#[derive(Clone, Debug, PartialEq)]
pub struct QspiPanel<const N: usize> {
    pub pins: [NetId; N],
    pub output: OutputStage,
    pub input_threshold: Threshold,
    pub ratings: Option<QspiPanelRatings>,
    /// What its glass shows of the frame memory. All of it when `None`.
    pub glass: Option<GlassArea>,
    pub glass_settings: Option<GlassSettings>,
}

/// A 360 by 360 controller whose glass a backlight on `BLK` lights.
pub type St77916 = QspiPanel<11>;
/// A 480 by 480 controller whose glass makes its own light.
pub type Co5300 = QspiPanel<10>;

/// Columns `x` to `x + width - 1` and rows `y` to `y + height - 1` of a frame memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlassArea {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// The settings a panel's glass needs from its firmware.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlassSettings {
    /// The file a sketch can take them from, which a warning names.
    pub file: String,
    /// Each command with its parameters, in the order the file sends them.
    pub list: Vec<Vec<u8>>,
}

/// The file `part`, a panel that gives its glass's settings, names for them.
pub(crate) fn glass_list(netlist: &Netlist, part: Option<PartId>) -> &str {
    let part = part.expect("a panel is a part");
    match &netlist.part(part).model {
        crate::netlist::Model::Chip(crate::netlist::Chip::St77916(panel)) => &panel.glass_settings,
        crate::netlist::Model::Chip(crate::netlist::Chip::Co5300(panel)) => &panel.glass_settings,
        _ => unreachable!("only a QSPI panel checks its glass's settings"),
    }
    .as_ref()
    .map_or("", |glass| &glass.file)
}

/// A QSPI panel's ratings.
#[derive(Clone, Debug, PartialEq)]
pub struct QspiPanelRatings {
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
}

impl St77916 {
    pub const PINS: [&'static str; 11] = PINS;
}

impl Co5300 {
    pub const PINS: [&'static str; 10] = *PINS.first_chunk().expect("the first ten");
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSt77916 {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    input_threshold: WireThreshold,
    #[serde(default)]
    ratings: Option<WireRatings>,
    #[serde(default)]
    glass_settings: Option<WireGlassSettings<model::st77916::St77916>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCo5300 {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    input_threshold: WireThreshold,
    #[serde(default)]
    ratings: Option<WireRatings>,
    #[serde(default)]
    glass: Option<GlassArea>,
    #[serde(default)]
    glass_settings: Option<WireGlassSettings<model::co5300::Co5300>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound = "")]
struct WireGlassSettings<C: Sheet> {
    file: String,
    #[serde(deserialize_with = "glass_commands::<_, C>")]
    list: Vec<Vec<u8>>,
    #[serde(skip)]
    chip: PhantomData<C>,
}

impl<C: Sheet> From<WireGlassSettings<C>> for GlassSettings {
    fn from(WireGlassSettings { file, list, .. }: WireGlassSettings<C>) -> GlassSettings {
        GlassSettings { file, list }
    }
}

/// Each command as hex bytes apart by spaces, such as `"F0 28"`.
fn glass_commands<'de, D: Deserializer<'de>, C: Sheet>(
    deserializer: D,
) -> Result<Vec<Vec<u8>>, D::Error> {
    let bytes = |entry: &String| -> Option<Vec<u8>> {
        let hex = |word: &str| (word.len() == 2).then(|| u8::from_str_radix(word, 16).ok())?;
        let bytes: Vec<u8> = entry.split(' ').map(hex).collect::<Option<_>>()?;
        (bytes.len() <= 1 + model::PARAMS).then_some(bytes)
    };
    let list: Vec<Vec<u8>> = Vec::<String>::deserialize(deserializer)?
        .iter()
        .map(|entry| {
            bytes(entry).ok_or_else(|| {
                D::Error::custom(format!(
                    "`{entry}` is no command: it takes the command and up to {} parameters as hex bytes, such as `F0 28`",
                    model::PARAMS
                ))
            })
        })
        .collect::<Result<_, _>>()?;
    match model::setting_bytes::<C>(&list) {
        0 => Err(D::Error::custom(
            "the list sets no register on an open page",
        )),
        1..=model::GLASS_BYTES => Ok(list),
        bytes => Err(D::Error::custom(format!(
            "the list sets {bytes} register bytes, and orbe checks up to {}",
            model::GLASS_BYTES
        ))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    supply_min: Option<WireValue>,
}

pub(crate) fn resolve_st77916(mut ctx: ParseCtx<'_>, wire: WireSt77916) -> Option<St77916> {
    let pins = resolve_pins(ctx.name, St77916::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let sides = resolve_sides(&mut ctx, wire.output, wire.input_threshold, wire.ratings);
    let (output, input_threshold, ratings) = sides?;
    Some(QspiPanel {
        pins: pins?,
        output,
        input_threshold,
        ratings,
        glass: None,
        glass_settings: wire.glass_settings.map(Into::into),
    })
}

pub(crate) fn resolve_co5300(mut ctx: ParseCtx<'_>, wire: WireCo5300) -> Option<Co5300> {
    let pins = resolve_pins(ctx.name, Co5300::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let sides = resolve_sides(&mut ctx, wire.output, wire.input_threshold, wire.ratings);
    let table = model::co5300::Co5300::TABLE;
    let fits = wire.glass.is_none_or(|glass| {
        let area = [glass.x, glass.y, glass.width, glass.height];
        glass_fits(ctx.part, area, (table.width, table.height), true, ctx.out)
    });
    let (output, input_threshold, ratings) = sides?;
    Some(QspiPanel {
        pins: pins?,
        output,
        input_threshold,
        ratings,
        glass: fits.then_some(wire.glass)?,
        glass_settings: wire.glass_settings.map(Into::into),
    })
}

/// The electrical fields both parts have.
fn resolve_sides(
    ctx: &mut ParseCtx<'_>,
    output: WireOutputStage,
    input_threshold: WireThreshold,
    ratings: Option<WireRatings>,
) -> Option<(OutputStage, Threshold, Option<QspiPanelRatings>)> {
    let ParseCtx {
        part: part_ref,
        out,
        ..
    } = ctx;
    let output = resolve_output_stage(part_ref, output, out);
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        input_threshold,
        out,
    );
    let ratings = match ratings {
        None => Some(None),
        Some(wire) => resolve_limit(part_ref, "ratings.supply_min", "V", wire.supply_min, out)
            .map(|supply_min| Some(QspiPanelRatings { supply_min })),
    };
    Some((output?, input_threshold?, ratings?))
}
