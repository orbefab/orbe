//! The `hc_sr04` ultrasonic distance sensor part. [`model`] is the device: `TRIG` pulse
//! detection, 8-cycle 40 kHz burst timing, `ECHO` pulse duration from the `distance` live input,
//! blanking/timeout behaviour, and quiescent/working supply draw. This file is its netlist struct,
//! its JSON wire type, its row in the device table, its electrical pin stages, and its datasheet
//! ratings.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields};

use super::{InputKind, InputSpec, LiveInputs, Row, resolve_live_input};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, ValueRule};
use crate::mna::Node;
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{
    ParseCtx, PinMap, WireValue, bounded, resolve_limit, resolve_pins, resolve_value,
};
use crate::netlist::{NetId, PartId, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage_at};
use crate::ratings::{PinRatings, SupplyMax, SupplyMin};
use crate::watch::{Signal, Watch};

/// Header pin order 1-2-3-4 (front view, left to right): `VCC`, `TRIG`, `ECHO`, `GND`
/// (ElecFreaks HC-SR04 datasheet p. 2; Cytron V1.0 §3.0 p. 5).
const VCC: usize = 0;
const TRIG: usize = 1;
const ECHO: usize = 2;
const GND: usize = 3;

/// Margin inside strict `> 0.0` comparators (`VIH`) so an exact boundary voltage reads high
/// without chattering on 1-ULP solver rounding.
const BOUND_INSIDE_V: f64 = 1e-6;

/// `ECHO` drives push-pull between `VCC` and `GND`, and the supply draw runs from `VCC` to `GND`.
pub(crate) const DC_PATHS: [(usize, usize); 3] = [(ECHO, VCC), (ECHO, GND), (VCC, GND)];

/// Live input specification for `distance` in meters (`>= 0`).
pub(crate) const DISTANCE: InputSpec = InputSpec {
    name: "distance",
    initial_field: "distance.initial",
    events_field: "distance.events",
    unit: "m",
    kind: InputKind::Range {
        min: Some(0.0),
        max: None,
    },
};

pub(crate) const INPUTS: [InputSpec; 1] = [DISTANCE];
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::HcSr04::INPUTS);

pub(crate) fn chip(part: PartId, dev: &HcSr04) -> Chip {
    let pins = dev.pins;
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let output = Output {
        pin: pins[ECHO],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: stage(&dev.output.high_drop, &dev.output.high_resistance),
        low: stage(&dev.output.low_drop, &dev.output.low_resistance),
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let above_gnd = |pin: usize, volts: f64| Signal {
        terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset: volts,
    };
    let high = dev.input_threshold.high.si.get();
    let low = dev.input_threshold.low.si.get();
    let rise_v = high - BOUND_INSIDE_V.min(0.25 * high);
    let fall_v = low.min(rise_v);
    let watches = vec![Watch {
        rise: above_gnd(TRIG, rise_v),
        fall: above_gnd(TRIG, fall_v),
        gate: None,
    }];
    let device = model::HcSr04::new(&Fields::NONE).expect("an hc_sr04 takes no params");
    Chip {
        part: Some(part),
        outputs: vec![output],
        watches,
        signals: vec![(HcSr04::PINS[TRIG], model::WATCH_TRIG)],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Quiet, 1))),
    }
}

/// The part's operating supply ratings on `VCC` over `GND` (Cytron V1.0, §4.0 p. 6:
/// 4.50 V to 5.5 V). `None` when unrated.
pub(crate) fn pin_ratings(dev: &HcSr04) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|v| v.si.get());
    let supply_mins = si(&ratings.supply_min)
        .map(|min| SupplyMin {
            pin: HcSr04::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    let supply_max = si(&ratings.supply_max).map(|max| SupplyMax {
        pin: HcSr04::PINS[VCC],
        net: dev.pins[VCC],
        gnd: dev.pins[GND],
        max,
        abs_max: None,
    });
    Some(PinRatings {
        outputs: vec![HcSr04::PINS[ECHO]],
        pin_current: None,
        supply_current: None,
        vcc: (HcSr04::PINS[VCC], dev.pins[VCC]),
        gnd: (HcSr04::PINS[GND], dev.pins[GND]),
        windows: Vec::new(),
        supply_mins,
        supply_max,
    })
}

/// An HC-SR04 ultrasonic distance sensor (`VCC`, `TRIG`, `ECHO`, `GND`). `TRIG` is read against
/// fixed `input_threshold` voltages over `GND`, and `ECHO` drives push-pull through `output`.
/// Its live input is `distance` in meters.
#[derive(Clone, Debug, PartialEq)]
pub struct HcSr04 {
    pub pins: [NetId; 4],
    pub output: OutputStage,
    /// Fixed volts over `GND`.
    pub input_threshold: Threshold,
    /// Live input schedule for `distance` (meters).
    pub inputs: LiveInputs,
    /// Optional operating supply ratings. `None` leaves the sensor unrated.
    pub ratings: Option<HcSr04Ratings>,
}

/// An HC-SR04's datasheet operating supply ratings (Cytron V1.0, §4.0 p. 6).
#[derive(Clone, Debug, PartialEq)]
pub struct HcSr04Ratings {
    /// Volt. Operating minimum `VCC` over `GND` (`4.5 V`).
    pub supply_min: Option<Value>,
    /// Volt. Operating maximum `VCC` over `GND` (`5.5 V`).
    pub supply_max: Option<Value>,
}

impl HcSr04 {
    pub const PINS: [&'static str; 4] = ["VCC", "TRIG", "ECHO", "GND"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireHcSr04 {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    input_threshold: WireVoltageThreshold,
    distance: WirePosition,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireVoltageThreshold {
    low: WireValue,
    high: WireValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
}

pub(crate) fn resolve_hc_sr04(ctx: ParseCtx<'_>, wire: WireHcSr04) -> Option<HcSr04> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, HcSr04::PINS, &wire.pins.0, nets, out);
    let output = resolve_output_stage_at(part_ref, "output", wire.output, out);
    let input_threshold = resolve_voltage_threshold(part_ref, wire.input_threshold, out);
    let distance = resolve_live_input(part_ref, &DISTANCE, wire.distance, out);
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => resolve_ratings(part_ref, wire, out).map(Some),
    };
    Some(HcSr04 {
        pins: pins?,
        output: output?,
        input_threshold: input_threshold?,
        inputs: LiveInputs::new(vec![distance?]),
        ratings: ratings?,
    })
}

fn resolve_voltage_threshold(
    part: &crate::name::Ref,
    wire: WireVoltageThreshold,
    out: &mut Vec<Diagnostic>,
) -> Option<Threshold> {
    let low = bounded(
        part,
        "input_threshold.low",
        "V",
        wire.low,
        |v| (v < 0.0).then_some(ValueRule::NonNegative),
        out,
    );
    let high = resolve_value(part, "input_threshold.high", "V", true, wire.high, out);
    let (low, high) = (low?, high?);
    if low.si.get() > high.si.get() {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: "input_threshold.low".into(),
            value: low.si.get(),
            rule: ValueRule::AboveHigh,
        });
        return None;
    }
    Some(Threshold { low, high })
}

fn resolve_ratings(
    part: &crate::name::Ref,
    wire: WireRatings,
    out: &mut Vec<Diagnostic>,
) -> Option<HcSr04Ratings> {
    let mut supply_min = resolve_limit(part, "ratings.supply_min", "V", wire.supply_min, out);
    let supply_max = resolve_limit(part, "ratings.supply_max", "V", wire.supply_max, out);
    if let (Some(Some(min)), Some(Some(max))) = (&supply_min, &supply_max)
        && min.si.get() >= max.si.get()
    {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: Cow::Borrowed("ratings.supply_min"),
            value: min.si.get(),
            rule: ValueRule::AboveHigh,
        });
        supply_min = None;
    }
    Some(HcSr04Ratings {
        supply_min: supply_min?,
        supply_max: supply_max?,
    })
}
