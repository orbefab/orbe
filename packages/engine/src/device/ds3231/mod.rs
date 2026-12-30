//! The `ds3231` clock part. [`model`] is the device: the registers, the alarms, the square wave
//! and the thermometer. This file is its netlist struct, its JSON wire type and the electrical
//! side. `SDA` and `INT` are open drain, and `SCL` is an input. The host's I2C engine runs the bus
//! at address 0x68. The cell behind `VBAT` is the live input `cell` and no pin, so it costs the
//! circuit nothing.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::i2c::{Bus, Engine};
use crate::active::native::Native;
use crate::active::{Chip, Core, Output, Stage};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule, WorldRule};
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::temperature::{WireTemperatureRange, resolve_temperature_range};
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins, resolve_value};
use crate::netlist::{NetId, PartId, TemperatureRange, Threshold, Value};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const VCC: usize = 0;
const GND: usize = 1;
const SCL: usize = 2;
const SDA: usize = 3;
const INT: usize = 4;

const BUS: Bus = Bus {
    address: model::ADDRESS,
    scl: model::WATCH_SCL,
    sda: model::WATCH_SDA,
    reset: None,
    address_high: None,
    power: &[model::WATCH_VCC_MIN],
};

/// `SDA` and `INT` can pull to `GND`.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(SDA, GND), (INT, GND)];

/// `cell`: true while a cell with charge is on `VBAT`.
const CELL: InputSpec = InputSpec {
    name: "cell",
    initial_field: "cell.initial",
    events_field: "cell.events",
    unit: "1",
    kind: InputKind::Bool,
};

/// No events. One live input, and the world's temperature.
pub(crate) const ROW: Row = Row::with_inputs(&[], &[CELL]);

const _: () = ROW.check_inputs(model::Ds3231::INPUTS);

/// 2000-01-01 00:00:00 and 2099-12-31 23:59:59, the years the registers count.
const TIMES: (f64, f64) = (946_684_800.0, 4_102_444_799.0);

/// A Maxim DS3231 real-time clock, an active chip whose clock the netlist never sees. It is an I2C
/// target at 0x68 while `VCC` is up. `SDA` and `INT` are open drain into `GND` through
/// `low_resistance`. `SCL` and `SDA` read through `input_threshold`, fractions of `VCC`. It keeps
/// its time on `VCC` or on its cell, and reads the netlist's `temperature`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ds3231 {
    pub pins: [NetId; 5],
    /// Ohm.
    pub low_resistance: Value,
    pub input_threshold: Threshold,
    /// What the clock reads at t = 0, in seconds from 1970-01-01 00:00:00 on the clock itself.
    /// `None` is a new chip, which never had a supply.
    pub time: Option<i64>,
    /// An EEPROM sits beside the chip on its module, and nothing models it.
    pub eeprom: bool,
    pub inputs: LiveInputs,
    pub ratings: Ds3231Ratings,
}

/// The sheet's absolute maximums and operating range. `supply_voltage` is the ceiling on every
/// pin over `GND`, and `pin_margin` how far one may sit below it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ds3231Ratings {
    /// Volt, greater than 0.
    pub supply_voltage: Value,
    /// Volt, greater than 0.
    pub pin_margin: Value,
    /// Volt, greater than 0. The least operating `VCC`.
    pub supply_min: Option<Value>,
    /// Volt, greater than 0. The most operating `VCC`.
    pub supply_max: Option<Value>,
    pub temperature: Option<TemperatureRange>,
}

impl Ds3231 {
    pub const PINS: [&'static str; 5] = ["VCC", "GND", "SCL", "SDA", "INT"];

    /// The supply pins that power the part, each with its ground.
    pub(crate) fn supplies(&self) -> Vec<(NetId, NetId)> {
        vec![(self.pins[VCC], self.pins[GND])]
    }
}

pub(crate) fn chip(part: PartId, dev: &Ds3231) -> Chip {
    let pins = dev.pins;
    let low = Stage {
        drop: 0.0,
        resistance: dev.low_resistance.si.get(),
    };
    let open_drain = |pin: usize| Output {
        pin: pins[pin],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: low,
        low,
        pull_up: None,
        pull_down: None,
        strong_pull_up: None,
        leakage: None,
    };
    let watch = |pin: usize| {
        let against = |fraction: f64| Signal {
            terms: vec![
                (Node::from(pins[pin]), 1.0),
                (Node::from(pins[VCC]), -fraction),
                (Node::from(pins[GND]), fraction - 1.0),
            ],
            offset: 0.0,
        };
        Watch {
            rise: against(dev.input_threshold.rise()),
            fall: against(dev.input_threshold.fall()),
            gate: None,
            guaranteed: Guaranteed::of(&dev.input_threshold, pins[pin], |low, high| {
                (against(high), against(low))
            }),
        }
    };
    let supply = |min, release| Watch::supply(pins[VCC], pins[GND], min, release);
    let cell = dev.inputs.schedule(0).initial.si.get() != 0.0;
    let mut params = vec![("cell", FieldValue::Bool(cell))];
    params.extend(dev.time.map(|time| ("time", FieldValue::Int(time))));
    let device = model::Ds3231::new(&Fields::new(&params)).expect("parse bounds the time");
    let bus = Engine::new(BUS).beside(dev.eeprom.then_some(model::EEPROM_ADDRESS));
    Chip {
        part: Some(part),
        outputs: vec![open_drain(SDA), open_drain(INT)],
        watches: vec![
            watch(SCL),
            watch(SDA),
            supply(model::VCC_MIN_V, model::VCC_RELEASE_V),
            supply(model::VPF_V, model::VPF_V),
        ],
        signals: vec![
            (Ds3231::PINS[SCL], model::WATCH_SCL),
            (Ds3231::PINS[SDA], model::WATCH_SDA),
        ],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: crate::active::Takes::default(),
        core: Core::Device(Box::new(Native::new(device, bus, model::OUTPUTS))),
    }
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Ds3231) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [SCL, SDA].map(|pin| (Ds3231::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    )
}

/// Every pin but `GND` between `pin_margin` below it and `supply_voltage` above it, and `VCC` in
/// its operating range.
pub(crate) fn pin_ratings(dev: &Ds3231) -> Option<PinRatings> {
    let ratings = &dev.ratings;
    let most = ratings.supply_voltage.si.get();
    let (name, vcc, gnd) = (Ds3231::PINS[VCC], dev.pins[VCC], dev.pins[GND]);
    let window = |pin: usize| PinWindow {
        pin: Ds3231::PINS[pin],
        net: dev.pins[pin],
        below: Some(ratings.pin_margin.si.get()),
        above: Some(Ceiling::Fixed(most)),
    };
    let supply_min = ratings.supply_min.as_ref().map(|min| SupplyMin {
        pin: name,
        net: vcc,
        gnd,
        min: min.si.get(),
        clock_hz: None,
    });
    let supply_max = ratings.supply_max.as_ref().map(|max| SupplyMax {
        pin: name,
        net: vcc,
        gnd,
        max: max.si.get(),
        abs_max: Some(most),
    });
    Some(PinRatings {
        outputs: vec![Ds3231::PINS[SDA], Ds3231::PINS[INT]],
        pin_current: None,
        supply_current: None,
        vcc: (name, vcc),
        gnd: (Ds3231::PINS[GND], gnd),
        windows: [VCC, SCL, SDA, INT].map(window).into(),
        supply_mins: supply_min.into_iter().collect(),
        supply_max,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireDs3231 {
    pub(crate) name: String,
    pins: PinMap,
    low_resistance: WireValue,
    input_threshold: WireThreshold,
    #[serde(default)]
    time: Option<WireValue>,
    cell: WirePosition,
    #[serde(default)]
    eeprom: bool,
    ratings: WireRatings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    supply_voltage: WireValue,
    pin_margin: WireValue,
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
    #[serde(default)]
    temperature: Option<WireTemperatureRange>,
}

/// `time` in whole seconds of the years 2000 to 2099. A chip with no cell has none to keep.
pub(super) fn resolve_time(ctx: &mut ParseCtx<'_>, wire: WireValue, cell: bool) -> Option<i64> {
    let number = resolve_value(ctx.part, "time", "s", false, wire, ctx.out)?
        .si
        .get();
    let rule = if number.fract() != 0.0 || number < TIMES.0 || number > TIMES.1 {
        ValueRule::Range(Bounds::Span {
            unit: "s",
            min: Some(TIMES.0),
            max: Some(TIMES.1),
        })
    } else if !cell {
        ValueRule::NoCell
    } else {
        return Some(number as i64);
    };
    ctx.out.push(Diagnostic::NetlistValue {
        part: ctx.part.clone(),
        field: "time".into(),
        value: number,
        rule,
    });
    None
}

pub(crate) fn resolve_ds3231(mut ctx: ParseCtx<'_>, wire: WireDs3231) -> Option<Ds3231> {
    let (part, name) = (ctx.part, ctx.name);
    let pins = resolve_pins(name, Ds3231::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let mut value = |field, unit, wire| resolve_value(part, field, unit, true, wire, ctx.out);
    let low_resistance = value("low_resistance", "ohm", wire.low_resistance);
    let supply_voltage = value("ratings.supply_voltage", "V", wire.ratings.supply_voltage);
    let pin_margin = value("ratings.pin_margin", "V", wire.ratings.pin_margin);
    let mut limit = |field, wire| resolve_limit(part, field, "V", wire, ctx.out);
    let supply_min = limit("ratings.supply_min", wire.ratings.supply_min);
    let supply_max = limit("ratings.supply_max", wire.ratings.supply_max);
    let input_threshold = resolve_threshold(
        part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        ctx.out,
    );
    let temperature = resolve_temperature_range(part, wire.ratings.temperature, ctx.out);
    let cell = super::resolve_live_input(part, &CELL, wire.cell, ctx.out);
    let fitted = (cell.as_ref()).is_none_or(|cell| cell.initial.si.get() != 0.0);
    let time = match wire.time {
        None => Some(None),
        Some(wire) => resolve_time(&mut ctx, wire, fitted).map(Some),
    };
    let mut declared = true;
    for &quantity in model::Ds3231::WORLD {
        if ctx.world.schedule(quantity).is_none() {
            declared = false;
            ctx.out.push(Diagnostic::NetlistWorld {
                part: Some(part.clone()),
                field: Cow::Borrowed("kind"),
                name: quantity.name().into(),
                rule: WorldRule::Undeclared,
            });
        }
    }
    let ds3231 = Ds3231 {
        pins: pins?,
        low_resistance: low_resistance?,
        input_threshold: input_threshold?,
        time: time?,
        eeprom: wire.eeprom,
        inputs: LiveInputs::new(vec![cell?]),
        ratings: Ds3231Ratings {
            supply_voltage: supply_voltage?,
            pin_margin: pin_margin?,
            supply_min: supply_min?,
            supply_max: supply_max?,
            temperature: temperature?,
        },
    };
    declared.then_some(ds3231)
}
