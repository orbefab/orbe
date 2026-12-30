//! The `hx711` load cell converter part. [`model`] is the device: the conversions, the read-out and
//! the power-down. This file is its netlist struct, its JSON wire type and the electrical side.
//!
//! The chip makes the cell's supply with a transistor and two resistors of its board. Here `BASE`
//! is a switch from `VSUP`, and a linear regulator behind it stands for those three parts. The
//! device reads the volts of its inputs and of `AVDD` off the circuit.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::Row;
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, ValueRule};
use crate::mna::Node;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{ParseCtx, PinMap, WireValue, resolve_limit, resolve_pins};
use crate::netlist::{NetId, PartId, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage_at};
use crate::ratings::{PinRatings, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const VSUP: usize = 0;
const BASE: usize = 1;
const AVDD: usize = 2;
const AGND: usize = 3;
const INNA: usize = 4;
const INPA: usize = 5;
const INNB: usize = 6;
const INPB: usize = 7;
const PD_SCK: usize = 8;
const DOUT: usize = 9;
const DVDD: usize = 10;

/// Ohm, of the switch into the regulator, and to `AGND` while it is off. Estimates.
const BASE_OHM: f64 = 0.01;
const BASE_OFF_OHM: f64 = 100_000.0;

/// The pin pairs the chip joins at DC, for `net.floating`. An unused analog channel is no fault
/// until a conversion reads it, which `net.undriven` names; `Drivers` ignores an active chip's
/// paths, so those inputs still count as undriven unless the circuit holds them.
pub(crate) const DC_PATHS: [(usize, usize); 8] = [
    (DOUT, DVDD),
    (DOUT, AGND),
    (BASE, VSUP),
    (BASE, AGND),
    (INPA, AGND),
    (INNA, AGND),
    (INPB, AGND),
    (INNB, AGND),
];

/// The pin a supply's current leaves the chip at on its way to the cell, and the one it enters.
pub(crate) const FEEDS: (usize, usize) = (BASE, VSUP);

/// No events and no live inputs. The chip reads the circuit.
pub(crate) const ROW: Row = Row::new(&[]);

pub(crate) fn chip(part: PartId, dev: &Hx711) -> Chip {
    let pins = dev.pins;
    let over_ground = |pin: usize| Signal {
        terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[AGND]), -1.0)],
        offset: 0.0,
    };
    let against = |fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[PD_SCK]), 1.0),
            (Node::from(pins[DVDD]), -fraction),
            (Node::from(pins[AGND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let output = |pin: usize, vcc: usize, high: Stage, low: Stage| Output {
        pin: pins[pin],
        vcc: pins[vcc],
        gnd: pins[AGND],
        high,
        low,
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let ohms = |resistance| Stage {
        drop: 0.0,
        resistance,
    };
    let params = [("fast", FieldValue::Bool(dev.fast))];
    let device = model::Hx711::new(&Fields::new(&params)).expect("an hx711 takes any rate");
    let out = &dev.output;
    Chip {
        part: Some(part),
        outputs: vec![
            output(
                DOUT,
                DVDD,
                stage(&out.high_drop, &out.high_resistance),
                stage(&out.low_drop, &out.low_resistance),
            ),
            output(BASE, VSUP, ohms(BASE_OHM), ohms(BASE_OFF_OHM)),
        ],
        watches: vec![
            Watch {
                rise: against(dev.input_threshold.rise()),
                fall: against(dev.input_threshold.fall()),
                gate: None,
                guaranteed: Guaranteed::of(&dev.input_threshold, pins[PD_SCK], |low, high| {
                    (against(high), against(low))
                }),
            },
            Watch::supply(
                pins[DVDD],
                pins[AGND],
                model::MIN_SUPPLY_V,
                model::RELEASE_SUPPLY_V,
            ),
        ],
        signals: vec![(Hx711::PINS[PD_SCK], model::WATCH_SCK)],
        // In the order of the model's `INPA` to `AVDD`.
        samples: [INPA, INNA, INPB, INNB, AVDD].map(over_ground).to_vec(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[DVDD], pins[AGND])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Quiet, 2))),
    }
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Hx711) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [PD_SCK].map(|pin| (Hx711::PINS[pin], dev.pins[pin])),
        dev.pins[DVDD],
        dev.pins[AGND],
        &dev.input_threshold,
        false,
    )
}

/// `DVDD`'s operating range. The sheet has no absolute maximum.
pub(crate) fn pin_ratings(dev: &Hx711) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let (pin, net, gnd) = (Hx711::PINS[DVDD], dev.pins[DVDD], dev.pins[AGND]);
    Some(PinRatings {
        outputs: vec![Hx711::PINS[DOUT]],
        pin_current: None,
        supply_current: None,
        vcc: (pin, net),
        gnd: (Hx711::PINS[AGND], gnd),
        windows: Vec::new(),
        supply_mins: (ratings.supply_min.iter())
            .map(|min| SupplyMin {
                pin,
                net,
                gnd,
                min: min.si.get(),
                clock_hz: None,
            })
            .collect(),
        supply_max: ratings.supply_max.as_ref().map(|max| SupplyMax {
            pin,
            net,
            gnd,
            max: max.si.get(),
            abs_max: None,
        }),
    })
}

/// An Avia HX711, a 24-bit converter for load cells. It reads the volts between `INPA` and `INNA`,
/// or `INPB` and `INNB`, against `AVDD`. `DOUT` is push-pull through `output`, and `PD_SCK` reads
/// through `input_threshold`, fractions of `DVDD`. `BASE` feeds the regulator of the cell's supply
/// from `VSUP` while the chip runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Hx711 {
    pub pins: [NetId; 11],
    pub output: OutputStage,
    pub input_threshold: Threshold,
    /// 80 readings a second and not 10: the `RATE` pin high.
    pub fast: bool,
    pub ratings: Option<Hx711Ratings>,
}

/// An HX711's supply range.
#[derive(Clone, Debug, PartialEq)]
pub struct Hx711Ratings {
    /// Volt. The least operating `DVDD` over `AGND`.
    pub supply_min: Option<Value>,
    /// Volt. The most operating `DVDD` over `AGND`.
    pub supply_max: Option<Value>,
}

impl Hx711 {
    /// The sheet's pins, page 2, without `VFB`, `VBG`, `XI`, `XO` and `RATE`.
    pub const PINS: [&'static str; 11] = [
        "VSUP", "BASE", "AVDD", "AGND", "INNA", "INPA", "INNB", "INPB", "PD_SCK", "DOUT", "DVDD",
    ];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireHx711 {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    input_threshold: WireThreshold,
    fast: bool,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
}

pub(crate) fn resolve_hx711(ctx: ParseCtx<'_>, wire: WireHx711) -> Option<Hx711> {
    let (part, out) = (ctx.part, ctx.out);
    let pins = resolve_pins(ctx.name, Hx711::PINS, &wire.pins.0, ctx.nets, out);
    let output = resolve_output_stage_at(part, "output", wire.output, out);
    let input_threshold = resolve_threshold(
        part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let ratings = match wire.ratings {
        None => None,
        Some(wire) => {
            let min = resolve_limit(part, "ratings.supply_min", "V", wire.supply_min, out);
            let max = resolve_limit(part, "ratings.supply_max", "V", wire.supply_max, out);
            let (supply_min, supply_max) = (min?, max?);
            if let (Some(min), Some(max)) = (&supply_min, &supply_max)
                && min.si.get() >= max.si.get()
            {
                out.push(Diagnostic::NetlistValue {
                    part: part.clone(),
                    field: Cow::Borrowed("ratings.supply_min"),
                    value: min.si.get(),
                    rule: ValueRule::AboveHigh,
                });
                return None;
            }
            Some(Hx711Ratings {
                supply_min,
                supply_max,
            })
        }
    };
    Some(Hx711 {
        pins: pins?,
        output: output?,
        input_threshold: input_threshold?,
        fast: wire.fast,
        ratings,
    })
}
