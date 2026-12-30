//! The colour TFT controller parts on 4-wire SPI: `st7789`, `ili9341` and `gc9a01`. [`model`] is the device
//! all of them share, the command decoder, the registers and the frame memory, with a row per
//! chip. [`glass`] draws what the panel shows. This file is each part's netlist struct, its JSON
//! wire type, its row in the device table, and the electrical side: it reads `DC`, `RST`, `CS`
//! and `SCLK` through watches and its supply through a comparator, and drives no pin. The host's
//! SPI engine takes the `Spi` records on its `CS` and `SCLK` nets, or reads the edges of `CS`,
//! `SCLK` and `DIN` where a line keeps them, and its PWM pin takes the `Duty` records on `BL`.

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use crate::active::native::Native;
use crate::active::{Chip, Core, Floor, InputLevels, SpiTarget, Takes, duty, spi};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::inputs::Pace;
use crate::mna::Node;
use crate::name::Ref;
use crate::netlist::NetId;
use crate::netlist::PartId;
use crate::netlist::Threshold;
use crate::netlist::Value;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

mod glass;
pub(crate) mod model;

use model::Sheet;
#[cfg(test)]
mod tests;

pub use glass::glass;

const VCC: usize = 0;
const GND: usize = 1;
const CS: usize = 2;
const SCLK: usize = 3;
const DIN: usize = 4;
const DC: usize = 5;
const RST: usize = 6;
const BL: usize = 7;

/// The interface supply minimum, volt. ST7789V v1.6 section 7.2 names `VDDI` 1.65 V. ILI9341
/// V1.11 section 2 and the `VDDI` pin in section 4 name 1.65 V to 3.3 V. GC9A01A rev 1.0
/// section 1 names `IOVCC` 1.65 V to 3.3 V, and section 3.2 the `VDDI` pin the same range.
/// The controller starts once its supply rises to it. There is no upper
/// bound: over its ratings the controller keeps running, as the real part mostly does.
const VDDI_MIN_V: f64 = 1.65;
/// The controller stops, and loses its frame memory, once its supply falls below 90 % of the
/// minimum. The sheets give no falling threshold, so the band is a guess.
const VDDI_RELEASE_V: f64 = 0.9 * VDDI_MIN_V;

/// The pin pairs the chip joins at DC, for `net.floating`: none, since it drives no pin.
pub(crate) const DC_PATHS: [(usize, usize); 0] = [];

/// No events. A panel takes its commands from the bus.
pub(crate) const ROW: crate::device::Row = crate::device::Row::new(&[]);

/// The host engines of its SPI bus and of its `BL` pin.
pub(crate) type Port = (spi::Engine, duty::Pin);

/// Leaves `chip`, a panel no chip sends SPI records, on its pins alone, and shows them.
pub(crate) fn keep_edges(chip: &mut Chip) {
    chip.takes.spi = None;
    chip.signals.extend([
        (St7789::PINS[CS], model::WATCH_CS),
        (St7789::PINS[SCLK], model::WATCH_SCLK),
        (St7789::PINS[DIN], model::WATCH_DIN),
    ]);
    chip.signals.sort_unstable();
}

pub(crate) fn chip<C: model::Sheet>(part: PartId, panel: &St7789) -> Chip {
    let pins = panel.pins;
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
    let (low, high) = (threshold.fall(), threshold.rise());
    let watch = |pin: usize| Watch {
        rise: against(pin, high),
        fall: against(pin, low),
        gate: None,
        guaranteed: Guaranteed::of(threshold, pins[pin], |low, high| {
            (against(pin, high), against(pin, low))
        }),
    };
    let supply = Watch::supply(pins[VCC], pins[GND], VDDI_MIN_V, VDDI_RELEASE_V);
    Chip {
        part: Some(part),
        outputs: Vec::new(),
        watches: vec![
            watch(DC),
            watch(RST),
            supply,
            watch(CS),
            watch(SCLK),
            watch(DIN),
        ],
        signals: vec![
            (St7789::PINS[DC], model::WATCH_DC),
            (St7789::PINS[RST], model::WATCH_RST),
        ],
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
                pins: Some([CS, SCLK, DIN, DIN, DIN, DIN]),
                shifts: None,
                cs_watch: Some(model::WATCH_CS),
                reset_watch: Some(model::WATCH_RST),
                edges: true,
            }),
            i2c: None,
            duty: Some(pins[BL]),
            duty_pin: Some(BL),
            pulses: None,
            pulses_pin: None,
            levels: Some(InputLevels {
                vcc: pins[VCC],
                gnd: pins[GND],
                low,
                high,
                band: threshold.guaranteed(),
                volts: false,
                below: panel
                    .ratings
                    .as_ref()
                    .and_then(|ratings| ratings.rail_margin.as_ref())
                    .map(|margin| margin.si.get()),
                above: panel
                    .ratings
                    .as_ref()
                    .and_then(|ratings| ratings.rail_margin.as_ref())
                    .map(|margin| crate::ratings::Ceiling::OverSupply(margin.si.get())),
                // The controller powers on and off by its own supply watch.
                floor: Floor::Watch(model::WATCH_VCC),
            }),
        },
        core: Core::Device(Box::new(Native::new(
            device::<C>(panel.glass),
            port(&pins),
            model::OUTPUTS,
        ))),
    }
}

/// The device of row `C`, with its glass window as params.
fn device<C: model::Sheet>(glass: GlassWindow) -> model::Tft<C> {
    let int = |value: u16| FieldValue::Int(i64::from(value));
    let flag = |set: bool| FieldValue::Int(i64::from(set));
    let fields = [
        ("glass_x", int(glass.x)),
        ("glass_y", int(glass.y)),
        ("glass_width", int(glass.width)),
        ("glass_height", int(glass.height)),
        ("glass_flip_x", flag(glass.flip_x)),
        ("glass_flip_y", flag(glass.flip_y)),
        ("glass_inverted", flag(glass.inverted)),
    ];
    model::Tft::<C>::new(&Fields::new(&fields))
        .expect("parse keeps the glass inside the frame memory")
}

/// One data lane, `DIN`, and no MISO: a transaction that reads leaves its read to the host.
fn port(pins: &[NetId; 8]) -> Port {
    let bus = spi::Bus {
        data: [pins[DIN]; 4],
        reset: Some(model::WATCH_RST),
        miso: false,
        clocked: Some(spi::Clocked {
            cs: model::WATCH_CS,
            sclk: model::WATCH_SCLK,
            data: model::WATCH_DIN,
            power: model::WATCH_VCC,
        }),
    };
    (spi::Engine::new(bus), duty::Pin)
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &St7789) -> Vec<crate::inputs::Band> {
    let mut bands = crate::inputs::Band::of(
        [CS, SCLK, DIN, DC, RST].map(|pin| (St7789::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    );
    let paces = [Pace::Select, Pace::Clock, Pace::Data, Pace::Byte];
    for (band, pace) in bands.iter_mut().zip(paces) {
        band.bus = Some((pace, [dev.pins[CS], dev.pins[SCLK]]));
    }
    bands
}

/// The part's voltage ratings on `VCC` and its logic inputs, `None` when it has no `ratings`
/// object. Every window is over `GND`: `VCC` takes `-rail_margin` to `supply_voltage`, and `CS`,
/// `SCLK`, `DIN`, `DC` and `RST` take `-rail_margin` to `VCC + rail_margin`.
pub(crate) fn pin_ratings(panel: &St7789) -> Option<PinRatings> {
    let ratings = panel.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|value| value.si.get());
    let margin = si(&ratings.rail_margin);
    let supply = si(&ratings.supply_voltage);
    let mut windows = Vec::new();
    if margin.is_some() || supply.is_some() {
        windows.push(PinWindow {
            pin: St7789::PINS[VCC],
            net: panel.pins[VCC],
            below: margin,
            above: supply.map(Ceiling::Fixed),
        });
    }
    if let Some(margin) = margin {
        for pin in [CS, SCLK, DIN, DC, RST] {
            windows.push(PinWindow {
                pin: St7789::PINS[pin],
                net: panel.pins[pin],
                below: Some(margin),
                above: Some(Ceiling::OverSupply(margin)),
            });
        }
    }
    let supply_mins = si(&ratings.supply_min)
        .map(|min| SupplyMin {
            pin: St7789::PINS[VCC],
            net: panel.pins[VCC],
            gnd: panel.pins[GND],
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    Some(PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc: (St7789::PINS[VCC], panel.pins[VCC]),
        gnd: (St7789::PINS[GND], panel.pins[GND]),
        windows,
        supply_mins,
        supply_max: None,
    })
}

/// A colour TFT controller on 4-wire SPI, an active chip with no clock of its own. `st7789`,
/// `ili9341` and `gc9a01` share these pins and fields. The row sizes the frame memory. It takes
/// the `Spi` records on its `CS` and `SCLK` nets with their data on `DIN`, and the `Duty`
/// records on `BL`. It reads `DC` and `RST` through `input_threshold`, fractions of its supply,
/// and runs while `V(VCC) - V(GND)` is at least 1.65 V. Its glass shows `glass` of that frame
/// memory. It drives no pin.
#[derive(Clone, Debug, PartialEq)]
pub struct St7789 {
    pub pins: [NetId; 8],
    pub input_threshold: Threshold,
    pub glass: GlassWindow,
    /// The pin voltage ratings the run checks. `None` when the part has no `ratings` object.
    pub ratings: Option<St7789Ratings>,
}

/// Columns `x` to `x + width - 1` and rows `y` to `y + height - 1` of a controller's frame
/// memory, with MADCTL's MV clear, that its glass shows, and how the glass is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassWindow {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    /// The glass scans its columns from the window's last, so its left column shows column
    /// `x + width - 1`.
    pub flip_x: bool,
    /// The glass scans its rows from the window's last, so its top row shows row
    /// `y + height - 1`.
    pub flip_y: bool,
    /// The glass is built inverted, so each channel shows inverted from what the controller's
    /// INVON state gives, as an IPS glass that shows true colour under INVON does.
    pub inverted: bool,
}

/// An ST7789's voltage ratings. Each is `None` when the part leaves it unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct St7789Ratings {
    /// Volt. How far `VCC` and the logic inputs may sit below `GND`, and the logic inputs above
    /// `VCC`.
    pub rail_margin: Option<Value>,
    /// Volt. The most `VCC` may sit above `GND`.
    pub supply_voltage: Option<Value>,
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
}

impl St7789 {
    pub const PINS: [&'static str; 8] = ["VCC", "GND", "CS", "SCLK", "DIN", "DC", "RST", "BL"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSt7789 {
    pub(crate) name: String,
    pins: PinMap,
    input_threshold: WireThreshold,
    #[serde(default)]
    glass: Option<WireGlass>,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireGlass {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    #[serde(default)]
    flip_x: bool,
    #[serde(default)]
    flip_y: bool,
    #[serde(default)]
    inverted: bool,
}

/// `rail_margin` and `supply_voltage` are required, and `null` leaves that rating out.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
}

pub(crate) fn resolve_st7789(ctx: ParseCtx<'_>, wire: WireSt7789) -> Option<St7789> {
    resolve(ctx, wire, model::St7789v::TABLE)
}

pub(crate) fn resolve_ili9341(ctx: ParseCtx<'_>, wire: WireSt7789) -> Option<St7789> {
    resolve(ctx, wire, model::Ili9341::TABLE)
}

pub(crate) fn resolve_gc9a01(ctx: ParseCtx<'_>, wire: WireSt7789) -> Option<St7789> {
    resolve(ctx, wire, model::Gc9a01::TABLE)
}

fn resolve(ctx: ParseCtx<'_>, wire: WireSt7789, table: model::Table) -> Option<St7789> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, St7789::PINS, &wire.pins.0, nets, out);
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let glass = match wire.glass {
        None => Some(GlassWindow {
            x: 0,
            y: 0,
            width: table.width,
            height: table.height,
            flip_x: false,
            flip_y: false,
            inverted: false,
        }),
        Some(glass) => {
            let area = [glass.x, glass.y, glass.width, glass.height];
            let memory = (table.width, table.height);
            let fits = glass_fits(part_ref, area, memory, table.round, out);
            fits.then_some(GlassWindow {
                x: glass.x,
                y: glass.y,
                width: glass.width,
                height: glass.height,
                flip_x: glass.flip_x,
                flip_y: glass.flip_y,
                inverted: glass.inverted,
            })
        }
    };
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => {
            let rail_margin =
                resolve_limit(part_ref, "ratings.rail_margin", "V", wire.rail_margin, out);
            let supply_voltage = resolve_limit(
                part_ref,
                "ratings.supply_voltage",
                "V",
                wire.supply_voltage,
                out,
            );
            let supply_min =
                resolve_limit(part_ref, "ratings.supply_min", "V", wire.supply_min, out);
            Some(Some(St7789Ratings {
                rail_margin: rail_margin?,
                supply_voltage: supply_voltage?,
                supply_min: supply_min?,
            }))
        }
    };
    Some(St7789 {
        pins: pins?,
        input_threshold: input_threshold?,
        glass: glass?,
        ratings: ratings?,
    })
}

/// Whether a glass that shows `width` columns from `x` and `height` rows from `y` lies inside a
/// frame memory of `memory` columns and rows. Adds a finding for each field that breaks it.
pub(super) fn glass_fits(
    part_ref: &Ref,
    [x, y, width, height]: [u16; 4],
    memory: (u16, u16),
    round: bool,
    out: &mut Vec<Diagnostic>,
) -> bool {
    let before = out.len();
    let mut within = |field: &'static str, value: u16, min: u16, max: u16| {
        if !(min..=max).contains(&value) {
            out.push(Diagnostic::NetlistValue {
                part: part_ref.clone(),
                field: field.into(),
                value: f64::from(value),
                rule: ValueRule::Range(Bounds::Span {
                    unit: "1",
                    min: Some(f64::from(min)),
                    max: Some(f64::from(max)),
                }),
            });
        }
    };
    within("glass.x", x, 0, memory.0 - 1);
    within("glass.y", y, 0, memory.1 - 1);
    within("glass.width", width, 1, memory.0 - x.min(memory.0 - 1));
    within("glass.height", height, 1, memory.1 - y.min(memory.1 - 1));
    // The circle is about the glass centre. Unequal sides would place it at half the width on
    // both axes.
    if round && width != height {
        out.push(Diagnostic::NetlistValue {
            part: part_ref.clone(),
            field: "glass.height".into(),
            value: f64::from(height),
            rule: ValueRule::Square,
        });
    }
    out.len() == before
}
