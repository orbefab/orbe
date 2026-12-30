//! The `neo6m` GPS receiver. [`model`] is the device: the sentences, the fix, the time pulse and
//! the commands it hears. This file is its netlist struct, its JSON wire type and the electrical
//! side. `TXD` and `TIMEPULSE` are push-pull. `RXD` is an input with a pull-up. The part drives
//! each edge of a byte as a change of its pin, so it needs no peripheral of the host.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::mna::Node;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{
    ParseCtx, PinMap, WireRating, WireValue, resolve_limit, resolve_pins, resolve_rating,
    resolve_value,
};
use crate::netlist::{NetId, PartId, Rating, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};
use crate::ratings::{Ceiling, PinCurrent, PinRatings, PinWindow, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const VCC: usize = 0;
const GND: usize = 1;
const TXD: usize = 2;
const RXD: usize = 3;
const TIMEPULSE: usize = 4;

/// `RXD`'s leakage to `VCC` and to `GND`. It keeps the pin with the chip when the supply is gone, as
/// on a module whose `GND` is not wired. The sheet gives none, so this is the ATmega328P's 1 uA at
/// 5.5 V.
const LEAKAGE_OHM: f64 = 5.5e6;

/// Each output reaches both rails, and `RXD` has its pull-up and its leakage.
pub(crate) const DC_PATHS: [(usize, usize); 6] = [
    (TXD, VCC),
    (TXD, GND),
    (TIMEPULSE, VCC),
    (TIMEPULSE, GND),
    (RXD, VCC),
    (RXD, GND),
];

macro_rules! live {
    ($name:literal, $unit:literal, $kind:expr) => {
        InputSpec {
            name: $name,
            initial_field: concat!($name, ".initial"),
            events_field: concat!($name, ".events"),
            unit: $unit,
            kind: $kind,
        }
    };
}

const fn from(min: f64, max: f64) -> InputKind {
    InputKind::Range {
        min: Some(min),
        max: Some(max),
    }
}

/// Where the receiver is and how it moves, over the globe and the sheet's 50,000 m and 500 m/s
/// (Table 2), and whether it sees the sky.
const INPUTS: [InputSpec; 6] = [
    live!("latitude", "deg", from(-90.0, 90.0)),
    live!("longitude", "deg", from(-180.0, 180.0)),
    live!("altitude", "m", from(-1_000.0, 50_000.0)),
    live!("speed", "m/s", from(0.0, 500.0)),
    live!("course", "deg", from(0.0, 360.0)),
    live!("fix", "1", InputKind::Bool),
];

pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::Neo6m::INPUTS);

/// A u-blox NEO-6M GPS receiver on its serial port, an active chip whose clock the netlist never
/// sees. `TXD` sends its sentences at 9600 baud, and `TIMEPULSE` is high for the first 100 ms of
/// each second with a fix. Both go through `output`. `RXD` reads through `input_threshold`,
/// fractions of `VCC`, with `pull_up` to `VCC`.
#[derive(Clone, Debug, PartialEq)]
pub struct Neo6m {
    pub pins: [NetId; 5],
    pub output: OutputStage,
    /// Ohm.
    pub pull_up: Value,
    pub input_threshold: Threshold,
    /// UTC at t = 0, in seconds from 1970-01-01 00:00:00.
    pub time: i64,
    /// Picoseconds with the sky in sight from power-up to the first fix.
    pub first_fix_ps: i64,
    pub inputs: LiveInputs,
    pub ratings: Neo6mRatings,
}

/// The sheet's absolute maximums and operating range. `supply_voltage` is the ceiling on `VCC`
/// and `RXD` over `GND`, and `pin_margin` how far one may sit below it.
#[derive(Clone, Debug, PartialEq)]
pub struct Neo6mRatings {
    /// Volt, greater than 0.
    pub supply_voltage: Value,
    /// Volt, greater than 0.
    pub pin_margin: Value,
    /// Ampere. The current through `TXD` or `TIMEPULSE`.
    pub pin_current: Option<Rating>,
    /// Volt, greater than 0. The least operating `VCC`.
    pub supply_min: Option<Value>,
    /// Volt, greater than 0. The most operating `VCC`.
    pub supply_max: Option<Value>,
}

impl Neo6m {
    pub const PINS: [&'static str; 5] = ["VCC", "GND", "TXD", "RXD", "TIMEPULSE"];
}

pub(crate) fn chip(part: PartId, dev: &Neo6m) -> Chip {
    let pins = dev.pins;
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let output = |pin: usize, pull_up: Option<f64>| Output {
        pin: pins[pin],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: stage(&dev.output.high_drop, &dev.output.high_resistance),
        low: stage(&dev.output.low_drop, &dev.output.low_resistance),
        pull_up,
        strong_pull_up: None,
        pull_down: None,
        leakage: pull_up.map(|_| LEAKAGE_OHM),
    };
    let against = |fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[RXD]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let rxd = Watch {
        rise: against(dev.input_threshold.rise()),
        fall: against(dev.input_threshold.fall()),
        gate: None,
        guaranteed: Guaranteed::of(&dev.input_threshold, pins[RXD], |low, high| {
            (against(high), against(low))
        }),
    };
    let params = [
        ("time", FieldValue::Int(dev.time)),
        ("first_fix_ps", FieldValue::Int(dev.first_fix_ps)),
    ];
    let device = model::Neo6m::new(&Fields::new(&params)).expect("parse bounds the times");
    Chip {
        part: Some(part),
        outputs: vec![
            output(TXD, None),
            output(TIMEPULSE, None),
            output(RXD, Some(dev.pull_up.si.get())),
        ],
        watches: vec![
            Watch::supply(pins[VCC], pins[GND], model::VCC_MIN_V, model::VCC_RELEASE_V),
            rxd,
        ],
        signals: vec![(Neo6m::PINS[RXD], model::WATCH_RXD)],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Quiet, model::OUTPUTS))),
    }
}

/// `RXD`, which the chip reads against `input_threshold`. A serial port reads the middle of each bit,
/// so a level shorter than half of one is no bit. A sketch's software port makes one as it opens,
/// when it turns its pin's pull-up on just before it drives the pin.
pub(crate) fn input_bands(dev: &Neo6m) -> Vec<crate::inputs::Band> {
    let mut bands = crate::inputs::Band::of(
        [(Neo6m::PINS[RXD], dev.pins[RXD])],
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    );
    for band in &mut bands {
        band.hold = 500_000_000_000 / u64::from(model::BAUD);
    }
    bands
}

/// `VCC` and `RXD` between `pin_margin` below `GND` and `supply_voltage` above it, the current of
/// each output, and `VCC` in its operating range.
pub(crate) fn pin_ratings(dev: &Neo6m) -> Option<PinRatings> {
    let ratings = &dev.ratings;
    let most = ratings.supply_voltage.si.get();
    let (name, vcc, gnd) = (Neo6m::PINS[VCC], dev.pins[VCC], dev.pins[GND]);
    let window = |pin: usize| PinWindow {
        pin: Neo6m::PINS[pin],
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
        outputs: [TXD, TIMEPULSE, RXD].map(|pin| Neo6m::PINS[pin]).into(),
        pin_current: ratings.pin_current.clone().map(PinCurrent::Each),
        supply_current: None,
        vcc: (name, vcc),
        gnd: (Neo6m::PINS[GND], gnd),
        windows: [VCC, RXD].map(window).into(),
        supply_mins: supply_min.into_iter().collect(),
        supply_max,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireNeo6m {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    pull_up: WireValue,
    input_threshold: WireThreshold,
    time: WireValue,
    first_fix: WireValue,
    latitude: WirePosition,
    longitude: WirePosition,
    altitude: WirePosition,
    speed: WirePosition,
    course: WirePosition,
    fix: WirePosition,
    ratings: WireRatings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    supply_voltage: WireValue,
    pin_margin: WireValue,
    #[serde(default)]
    pin_current: Option<WireRating>,
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
}

pub(crate) fn resolve_neo6m(mut ctx: ParseCtx<'_>, wire: WireNeo6m) -> Option<Neo6m> {
    let time = super::ds3231::resolve_time(&mut ctx, wire.time, true);
    let first_fix = super::hc_sr501::resolve_ps(
        &mut ctx,
        "first_fix",
        wire.first_fix,
        (model::HOT_START_PS, model::FIRST_FIX_MAX_PS),
    );
    let (part, out) = (ctx.part, ctx.out);
    let pins = resolve_pins(ctx.name, Neo6m::PINS, &wire.pins.0, ctx.nets, out);
    let output = resolve_output_stage(part, wire.output, out);
    let input_threshold = resolve_threshold(
        part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let pull_up = resolve_value(part, "pull_up", "ohm", true, wire.pull_up, out);
    let mut volts = |field, wire| resolve_value(part, field, "V", true, wire, out);
    let supply_voltage = volts("ratings.supply_voltage", wire.ratings.supply_voltage);
    let pin_margin = volts("ratings.pin_margin", wire.ratings.pin_margin);
    let mut limit = |field, wire| resolve_limit(part, field, "V", wire, out);
    let supply_min = limit("ratings.supply_min", wire.ratings.supply_min);
    let supply_max = limit("ratings.supply_max", wire.ratings.supply_max);
    let pin_current = resolve_rating(
        part,
        "ratings.pin_current",
        "A",
        wire.ratings.pin_current,
        out,
    );
    let live = [
        wire.latitude,
        wire.longitude,
        wire.altitude,
        wire.speed,
        wire.course,
        wire.fix,
    ];
    let inputs: Vec<_> = (INPUTS.iter().zip(live))
        .map(|(spec, wire)| super::resolve_live_input(part, spec, wire, out))
        .collect();
    Some(Neo6m {
        pins: pins?,
        output: output?,
        pull_up: pull_up?,
        input_threshold: input_threshold?,
        time: time?,
        first_fix_ps: first_fix?,
        inputs: LiveInputs::new(inputs.into_iter().collect::<Option<_>>()?),
        ratings: Neo6mRatings {
            supply_voltage: supply_voltage?,
            pin_margin: pin_margin?,
            pin_current: pin_current?,
            supply_min: supply_min?,
            supply_max: supply_max?,
        },
    })
}
