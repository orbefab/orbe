//! The `cst816` touch controller part. [`model`] is the device: the register file, `INT` and
//! `RST`. This file is its netlist struct, its JSON wire type, its row in the device table, and
//! the electrical side: `SDA` and `INT` are open drain, and `SCL` is an input the part does not
//! hold. The host's I2C engine runs the bus at address 0x15. The `cst9217` has the same netlist
//! struct and electrical side, and a pull-up on `RST` beside it.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::{EventSpec, Events, FieldSpec, Row, resolve_events};
use crate::active::i2c::{Bus, Engine};
use crate::active::native::Native;
use crate::active::{Chip, Core, Output, Stage};
use crate::diagnostic::{Diagnostic, ValueRule};
use crate::mna::Node;
use crate::name::Ref;
use crate::netlist::NetId;
use crate::netlist::PartId;
use crate::netlist::Threshold;
use crate::netlist::Value;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins, resolve_value};
use crate::ratings::{PinRatings, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

pub(crate) const VCC: usize = 0;
pub(crate) const GND: usize = 1;
const SCL: usize = 2;
pub(crate) const SDA: usize = 3;
pub(crate) const INT_PIN: usize = 4;
pub(crate) const RST: usize = 5;

/// 7-bit address. A write byte is 0x2A and a read byte is 0x2B.
const ADDRESS: u8 = 0x15;

/// The bus the I2C engine runs for the part. `RST` low holds it in reset.
const BUS: Bus = Bus {
    address: ADDRESS,
    scl: model::WATCH_SCL,
    sda: model::WATCH_SDA,
    reset: Some(model::WATCH_RST),
    address_high: None,
    power: &[],
};

/// The largest `x` or `y` of a touch.
const COORD_MAX: i64 = 4095;

/// A finger: down at `(x, y)`, or up.
pub(crate) const TOUCH: EventSpec = EventSpec {
    name: "touch",
    field: "touches",
    fields: &[
        ("x", FieldSpec::Int { max: COORD_MAX }),
        ("y", FieldSpec::Int { max: COORD_MAX }),
        ("down", FieldSpec::Bool),
    ],
};

pub(crate) const ROW: Row = Row::new(&[TOUCH]);

/// The pin pairs the chip joins at DC, for `net.floating`: SDA and INT can each pull to GND.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(SDA, GND), (INT_PIN, GND)];

pub(crate) fn chip(part: PartId, dev: &Cst816) -> Chip {
    let core = Core::Device(Box::new(Native::new(
        model::Cst816::new(&Fields::NONE).expect("a cst816 takes no params"),
        Engine::new(BUS),
        model::OUTPUTS,
    )));
    chip_of(part, dev, core)
}

/// The electrical side of a touch controller around its `core`, which watches `SCL`, `SDA`,
/// `INT` and `RST` in that order and drives `SDA`, then `INT`.
pub(crate) fn chip_of(part: PartId, dev: &Cst816, core: Core) -> Chip {
    let pins = dev.pins;
    let low = Stage {
        drop: dev.low_drop.si.get(),
        resistance: dev.low_resistance.si.get(),
    };
    let output = |pin| Output {
        pin,
        vcc: pins[VCC],
        gnd: pins[GND],
        high: low,
        low,
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let against = |pin: usize, fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[pin]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let watch = |pin: usize| Watch {
        rise: against(pin, dev.input_threshold.rise()),
        fall: against(pin, dev.input_threshold.fall()),
        gate: None,
        guaranteed: Guaranteed::of(&dev.input_threshold, pins[pin], |low, high| {
            (against(pin, high), against(pin, low))
        }),
    };
    let mut signals = [
        (Cst816::PINS[SCL], model::WATCH_SCL),
        (Cst816::PINS[SDA], model::WATCH_SDA),
        (Cst816::PINS[INT_PIN], model::WATCH_INT),
        (Cst816::PINS[RST], model::WATCH_RST),
    ];
    signals.sort_unstable();
    Chip {
        part: Some(part),
        outputs: vec![output(pins[SDA]), output(pins[INT_PIN])],
        watches: vec![watch(SCL), watch(SDA), watch(INT_PIN), watch(RST)],
        signals: signals.to_vec(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: crate::active::Takes::default(),
        core,
    }
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Cst816) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [SCL, SDA, INT_PIN, RST].map(|pin| (Cst816::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    )
}

/// The part's minimum operating supply voltage on `VCC` over `GND`, `None` when unrated.
pub(crate) fn pin_ratings(dev: &Cst816) -> Option<PinRatings> {
    let min = dev.ratings.as_ref()?.supply_min.as_ref()?.si.get();
    Some(PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc: (Cst816::PINS[VCC], dev.pins[VCC]),
        gnd: (Cst816::PINS[GND], dev.pins[GND]),
        windows: Vec::new(),
        supply_mins: vec![SupplyMin {
            pin: Cst816::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            min,
            clock_hz: None,
        }],
        supply_max: None,
    })
}

/// A CST816 touch controller, an active chip with no clock of its own. It is an I2C target at
/// address 0x15. `SDA` and `INT` are open drain into `GND` through `low_resistance` above
/// `low_drop`. `SCL` is an input, and the part does not hold it. `RST` low clears it. It reads
/// each of those four pins through `input_threshold`, fractions of its supply.
///
/// A `cst9217` part is one of these too, at its own address and with its own span of a touch.
///
/// `events` are the finger's touches. Each is one point, after t = 0 and at least
/// [`MIN_GAP_PS`](crate::netlist::MIN_GAP_PS) after the previous one. `x` and `y` run from 0 to
/// 4095.
#[derive(Clone, Debug, PartialEq)]
pub struct Cst816 {
    pub pins: [NetId; 6],
    /// Volt, at least 0. The open-drain low side.
    pub low_drop: Value,
    /// Ohm.
    pub low_resistance: Value,
    pub input_threshold: Threshold,
    pub events: Events,
    pub ratings: Option<Cst816Ratings>,
}

/// A CST816's ratings.
#[derive(Clone, Debug, PartialEq)]
pub struct Cst816Ratings {
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
}

impl Cst816 {
    pub const PINS: [&'static str; 6] = ["VCC", "GND", "SCL", "SDA", "INT", "RST"];

    /// The nets of `VCC` and `GND`.
    pub(crate) fn supply(&self) -> [NetId; 2] {
        [self.pins[VCC], self.pins[GND]]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCst816 {
    pub(crate) name: String,
    pins: PinMap,
    low_drop: WireValue,
    low_resistance: WireValue,
    input_threshold: WireThreshold,
    #[serde(default)]
    touches: Vec<WireTouch>,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    supply_min: Option<WireValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireTouch {
    t_ps: u64,
    x: u16,
    y: u16,
    down: bool,
}

pub(crate) fn resolve_cst816(ctx: ParseCtx<'_>, wire: WireCst816) -> Option<Cst816> {
    resolve(ctx, wire, &TOUCH)
}

/// A touch controller's part, whose `touches` are each a `touch`.
pub(crate) fn resolve(
    ctx: ParseCtx<'_>,
    wire: WireCst816,
    touch: &'static EventSpec,
) -> Option<Cst816> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Cst816::PINS, &wire.pins.0, nets, out);
    let low_drop = resolve_drop(part_ref, wire.low_drop, out);
    let low_resistance = resolve_value(
        part_ref,
        "low_resistance",
        "ohm",
        true,
        wire.low_resistance,
        out,
    );
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let touches = wire
        .touches
        .into_iter()
        .map(|touch| {
            let fields = vec![
                ("x".to_string(), FieldValue::Int(touch.x.into())),
                ("y".to_string(), FieldValue::Int(touch.y.into())),
                ("down".to_string(), FieldValue::Bool(touch.down)),
            ];
            (touch.t_ps, fields)
        })
        .collect();
    let events = resolve_events(part_ref, touch, touches, out);
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => resolve_limit(part_ref, "ratings.supply_min", "V", wire.supply_min, out)
            .map(|supply_min| Some(Cst816Ratings { supply_min })),
    };
    Some(Cst816 {
        pins: pins?,
        low_drop: low_drop?,
        low_resistance: low_resistance?,
        input_threshold: input_threshold?,
        events: events?,
        ratings: ratings?,
    })
}

fn resolve_drop(
    part: &Ref,
    wire: WireValue,
    out: &mut Vec<Diagnostic>,
) -> Option<crate::netlist::Value> {
    let volts = wire.value.get();
    let value = resolve_value(part, "low_drop", "V", false, wire, out)?;
    if volts < 0.0 {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: "low_drop".into(),
            value: volts,
            rule: ValueRule::NonNegative,
        });
        return None;
    }
    Some(value)
}
