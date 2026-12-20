//! The `hc_sr501` PIR motion sensor module. [`model`] is the device: the warm-up, the output's
//! delay, the two trigger modes and the block time. This file is its netlist struct, its JSON
//! wire type, its row in the device table, and the electrical side.
//!
//! The module's BISS0001 runs from an HT7133-1 regulator's 3.3 V rail, and its output reaches
//! `OUT` through R14, 1 kohm (the product description's schematic, page 2). So `OUT` drives
//! `output_high` over `GND`, not a drop below `VCC`, behind `output_resistance` either way: its
//! output stage sits over `GND` alone. Its current comes from `GND` here, and from `VCC` through
//! the regulator on the board. `VCC` draws the module's quiescent current while it runs.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::mna::Node;
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{
    ParseCtx, PinMap, WireValue, resolve_limit, resolve_pins, resolve_value,
};
use crate::netlist::{NetId, PartId, Value};
use crate::ratings::{PinRatings, SupplyMax, SupplyMin};
use crate::watch::{Signal, Watch};

const VCC: usize = 0;
const OUT: usize = 1;
const GND: usize = 2;

/// Margin inside the supply thresholds so a rail exactly at one reads as at it, and 1-ULP solver
/// rounding does not move it across. The supply gate's own.
const BOUND_INSIDE_V: f64 = 1e-6;

/// `OUT` drives to `GND` low and from its own level high. Its high side is over `GND` too.
pub(crate) const DC_PATHS: [(usize, usize); 1] = [(OUT, GND)];

/// `motion`: true while the sensor sees a body move.
pub(crate) const MOTION: InputSpec = InputSpec {
    name: "motion",
    initial_field: "motion.initial",
    events_field: "motion.events",
    unit: "1",
    kind: InputKind::Bool,
};

pub(crate) const INPUTS: [InputSpec; 1] = [MOTION];

/// No events. `motion` is a live input.
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::HcSr501::INPUTS);

pub(crate) fn chip(part: PartId, dev: &HcSr501) -> Chip {
    let pins = dev.pins;
    let resistance = dev.output_resistance.si.get();
    let supply = |offset| Signal {
        terms: vec![(Node::from(pins[VCC]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset,
    };
    let params = [
        ("warmup_ps", FieldValue::Int(dev.warmup_ps)),
        ("delay_ps", FieldValue::Int(dev.delay_ps)),
        ("retrigger", FieldValue::Bool(dev.retrigger)),
    ];
    let device = model::HcSr501::new(&Fields::new(&params)).expect("parse bounds the times");
    Chip {
        part: Some(part),
        outputs: vec![Output {
            pin: pins[OUT],
            vcc: pins[GND],
            gnd: pins[GND],
            high: Stage {
                drop: -dev.output_high.si.get(),
                resistance,
            },
            low: Stage {
                drop: 0.0,
                resistance,
            },
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }],
        watches: vec![Watch {
            rise: supply(model::MIN_SUPPLY_V - BOUND_INSIDE_V),
            fall: supply(model::RELEASE_SUPPLY_V - BOUND_INSIDE_V),
            gate: None,
            guaranteed: None,
        }],
        signals: Vec::new(),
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

/// The module's supply range on `VCC` over `GND`, each `None` when unrated.
pub(crate) fn pin_ratings(dev: &HcSr501) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let supply_mins = ratings
        .supply_min
        .as_ref()
        .map(|min| SupplyMin {
            pin: HcSr501::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            min: min.si.get(),
            clock_hz: None,
        })
        .into_iter()
        .collect();
    let supply_max = ratings.supply_max.as_ref().map(|max| SupplyMax {
        pin: HcSr501::PINS[VCC],
        net: dev.pins[VCC],
        gnd: dev.pins[GND],
        max: max.si.get(),
        abs_max: None,
    });
    Some(PinRatings {
        outputs: vec![HcSr501::PINS[OUT]],
        pin_current: None,
        supply_current: None,
        vcc: (HcSr501::PINS[VCC], dev.pins[VCC]),
        gnd: (HcSr501::PINS[GND], dev.pins[GND]),
        windows: Vec::new(),
        supply_mins,
        supply_max,
    })
}

/// An HC-SR501 PIR motion sensor module (`VCC`, `OUT`, `GND`), an active chip with no clock of
/// its own. `OUT` drives `output_high` over `GND` while high and `GND` while low, behind
/// `output_resistance` both ways. `warmup` and `delay` are in picoseconds. `inputs` holds the
/// `motion` schedule.
#[derive(Clone, Debug, PartialEq)]
pub struct HcSr501 {
    pub pins: [NetId; 3],
    /// Volt over `GND`.
    pub output_high: Value,
    /// Ohm.
    pub output_resistance: Value,
    /// Picoseconds from power-up until the module takes motion.
    pub warmup_ps: i64,
    /// Picoseconds `OUT` stays high after a trigger, or after the motion ends when retriggerable.
    pub delay_ps: i64,
    /// Whether motion while `OUT` is high restarts the delay, the jumper's `H`.
    pub retrigger: bool,
    pub inputs: LiveInputs,
    /// Optional supply ratings. `None` leaves the module unrated.
    pub ratings: Option<HcSr501Ratings>,
}

/// An HC-SR501's supply range.
#[derive(Clone, Debug, PartialEq)]
pub struct HcSr501Ratings {
    /// Volt. The least operating `VCC` over `GND`.
    pub supply_min: Option<Value>,
    /// Volt. The most operating `VCC` over `GND`.
    pub supply_max: Option<Value>,
}

impl HcSr501 {
    pub const PINS: [&'static str; 3] = ["VCC", "OUT", "GND"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireHcSr501 {
    pub(crate) name: String,
    pins: PinMap,
    output_high: WireValue,
    output_resistance: WireValue,
    warmup: WireValue,
    delay: WireValue,
    retrigger: bool,
    motion: WirePosition,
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

/// A time field in picoseconds: a whole number from `min` to `max`, else rule `range`.
fn resolve_ps(
    ctx: &mut ParseCtx<'_>,
    field: &'static str,
    wire: WireValue,
    (min, max): (u64, u64),
) -> Option<i64> {
    let number = wire.value.get();
    let value = resolve_value(ctx.part, field, "ps", false, wire, ctx.out)?;
    let ps = value.si.get();
    if ps.fract() != 0.0 || ps < min as f64 || ps > max as f64 {
        ctx.out.push(Diagnostic::NetlistValue {
            part: ctx.part.clone(),
            field: field.into(),
            value: number,
            rule: ValueRule::Range(Bounds::Time {
                min_ps: min,
                max_ps: max,
            }),
        });
        return None;
    }
    Some(ps as i64)
}

pub(crate) fn resolve_hc_sr501(mut ctx: ParseCtx<'_>, wire: WireHcSr501) -> Option<HcSr501> {
    let pins = resolve_pins(ctx.name, HcSr501::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let output_high = resolve_value(
        ctx.part,
        "output_high",
        "V",
        true,
        wire.output_high,
        ctx.out,
    );
    let output_resistance = resolve_value(
        ctx.part,
        "output_resistance",
        "ohm",
        true,
        wire.output_resistance,
        ctx.out,
    );
    let warmup = resolve_ps(&mut ctx, "warmup", wire.warmup, (0, model::WARMUP_MAX_PS));
    let delay = resolve_ps(
        &mut ctx,
        "delay",
        wire.delay,
        (model::DELAY_MIN_PS, model::DELAY_MAX_PS),
    );
    let motion = super::resolve_live_input(ctx.part, &MOTION, wire.motion, ctx.out);
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => {
            let supply_min = resolve_limit(
                ctx.part,
                "ratings.supply_min",
                "V",
                wire.supply_min,
                ctx.out,
            );
            let supply_max = resolve_limit(
                ctx.part,
                "ratings.supply_max",
                "V",
                wire.supply_max,
                ctx.out,
            );
            Some(Some(HcSr501Ratings {
                supply_min: supply_min?,
                supply_max: supply_max?,
            }))
        }
    };
    Some(HcSr501 {
        pins: pins?,
        output_high: output_high?,
        output_resistance: output_resistance?,
        warmup_ps: warmup?,
        delay_ps: delay?,
        retrigger: wire.retrigger,
        inputs: LiveInputs::new(vec![motion?]),
        ratings: ratings?,
    })
}
