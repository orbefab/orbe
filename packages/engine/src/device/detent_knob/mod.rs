//! The `detent_knob`, a knob whose two contacts each close for one detent, one contact a
//! direction. [`model`] is the knob and its timing. This file is its netlist struct, its JSON
//! wire type, its row in the device table, and the electrical side: `A` and `B` each close to
//! `C` through `on_resistance` and open to nothing, so the lines rise on the circuit's own
//! pull-ups. The part needs no supply, as the mechanical contacts need none.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use orbe_model::{Device, Fields, Value as FieldValue};
use serde::Deserialize;

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{
    ParseCtx, PinMap, WireInt, WireRating, WireValue, resolve_int, resolve_limit, resolve_pins,
    resolve_rating, resolve_value,
};
use crate::netlist::{IntValue, NetId, PartId, Rating, Value};
use crate::ratings::{Ceiling, PinCurrent, PinRatings, PinWindow};

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;

/// The knob's live input: detents turned from the zero one, clockwise positive. Any finite
/// number. The knob rounds it to the nearest detent.
pub(crate) const DETENTS: InputSpec = InputSpec {
    name: "detents",
    initial_field: "detents.initial",
    events_field: "detents.events",
    unit: "1",
    kind: InputKind::Range {
        min: None,
        max: None,
    },
};

pub(crate) const INPUTS: [InputSpec; 1] = [DETENTS];

/// No events. The knob follows its live input.
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::DetentKnob::INPUTS);

/// The pin pairs it joins at DC, for `net.floating`: each contact can close to `C`.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(A, C), (B, C)];

pub(crate) fn chip(part: PartId, dev: &DetentKnob) -> Chip {
    let pins = dev.pins;
    let contact = Stage {
        drop: 0.0,
        resistance: dev.on_resistance.si.get(),
    };
    let output = |pin: usize| Output {
        pin: pins[pin],
        vcc: pins[C],
        gnd: pins[C],
        high: contact,
        low: contact,
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let device = model::DetentKnob::new(&Fields::new(&dev.params()))
        .expect("parse checks the low time and the detent time");
    Chip {
        part: Some(part),
        outputs: vec![output(A), output(B)],
        watches: Vec::new(),
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Quiet, 2))),
    }
}

/// The contacts' ratings: the current through each closed contact, and the voltage across
/// each open one, `A` and `B` over `C`.
pub(crate) fn pin_ratings(dev: &DetentKnob) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let voltage = ratings.voltage.as_ref().map(|v| v.si.get());
    let windows = voltage
        .map(|max| {
            [A, B]
                .map(|pin| PinWindow {
                    pin: DetentKnob::PINS[pin],
                    net: dev.pins[pin],
                    below: None,
                    above: Some(Ceiling::Fixed(max)),
                })
                .into()
        })
        .unwrap_or_default();
    Some(PinRatings {
        outputs: vec![DetentKnob::PINS[A], DetentKnob::PINS[B]],
        pin_current: ratings.current.clone().map(PinCurrent::Each),
        supply_current: None,
        vcc: (DetentKnob::PINS[C], dev.pins[C]),
        gnd: (DetentKnob::PINS[C], dev.pins[C]),
        windows,
        supply_mins: Vec::new(),
        supply_max: None,
    })
}

/// A detent knob: contacts `A`, closed by a detent clockwise, and `B`, closed by a detent
/// counterclockwise, to common `C`. `detents` is the live input the knob turns toward,
/// `low_time` how long a detent holds its contact closed, and `detent_time` how long the knob
/// takes to turn one detent, above `low_time`.
#[derive(Clone, Debug, PartialEq)]
pub struct DetentKnob {
    pub pins: [NetId; 3],
    pub inputs: LiveInputs,
    /// Picoseconds.
    pub low_time: IntValue,
    /// Picoseconds.
    pub detent_time: IntValue,
    /// Ohm, each closed contact.
    pub on_resistance: Value,
    pub ratings: Option<DetentKnobRatings>,
}

/// A detent knob's contact ratings.
#[derive(Clone, Debug, PartialEq)]
pub struct DetentKnobRatings {
    /// Ampere, through each closed contact.
    pub current: Option<Rating>,
    /// Volt, across each open contact.
    pub voltage: Option<Value>,
}

impl DetentKnob {
    pub const PINS: [&'static str; 3] = ["A", "B", "C"];

    /// The device's params, with the detent its knob starts on.
    fn params(&self) -> [(&'static str, FieldValue); 3] {
        let int = |n: u64| FieldValue::Int(i64::try_from(n).unwrap_or(i64::MAX));
        let detents = self.inputs.schedule(0).initial().si.get();
        [
            ("low_ps", int(self.low_time.value)),
            ("detent_ps", int(self.detent_time.value)),
            ("start", FieldValue::Int(detents.round() as i64)),
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireDetentKnob {
    pub(crate) name: String,
    pins: PinMap,
    #[serde(default)]
    detents: Option<WirePosition>,
    low_time: WireInt<u64>,
    detent_time: WireInt<u64>,
    on_resistance: WireValue,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default, deserialize_with = "Option::deserialize")]
    current: Option<WireRating>,
    #[serde(default, deserialize_with = "Option::deserialize")]
    voltage: Option<WireValue>,
}

/// The largest time a field may hold, so the device's `i64` params take it.
const MAX_PS: u64 = i64::MAX as u64;

pub(crate) fn resolve_detent_knob(ctx: ParseCtx<'_>, wire: WireDetentKnob) -> Option<DetentKnob> {
    let part = ctx.part;
    let pins = resolve_pins(ctx.name, DetentKnob::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let detents = match wire.detents {
        Some(wire) => super::resolve_live_input(part, &DETENTS, wire, ctx.out),
        None => Some(crate::netlist::Schedule {
            initial: Value {
                si: crate::finite::Finite::new(0.0).expect("zero is finite"),
            },
            events: Vec::new(),
        }),
    };
    let mut time = |field: &'static str, min_ps: u64, wire: WireInt<u64>| {
        let value = resolve_int(part, field, "ps", wire, ctx.out)?;
        if !(min_ps..=MAX_PS).contains(&value.value) {
            ctx.out.push(Diagnostic::NetlistValue {
                part: part.clone(),
                field: field.into(),
                value: value.value as f64,
                rule: ValueRule::Range(Bounds::Time {
                    min_ps,
                    max_ps: MAX_PS,
                }),
            });
            return None;
        }
        Some(value)
    };
    let low_time = time("low_time", 1, wire.low_time);
    let detent_time = time("detent_time", 1, wire.detent_time);
    // The contact opens between two detents, so a detent takes longer than its low time.
    let detent_time = match (&low_time, detent_time) {
        (Some(low), Some(detent)) if detent.value <= low.value => {
            ctx.out.push(Diagnostic::NetlistValue {
                part: part.clone(),
                field: "detent_time".into(),
                value: detent.value as f64,
                rule: ValueRule::Range(Bounds::Time {
                    min_ps: low.value + 1,
                    max_ps: MAX_PS,
                }),
            });
            None
        }
        (_, detent) => detent,
    };
    let on_resistance = resolve_value(
        part,
        "on_resistance",
        "ohm",
        true,
        wire.on_resistance,
        ctx.out,
    );
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => {
            let current = resolve_rating(part, "ratings.current", "A", wire.current, ctx.out);
            let voltage = resolve_limit(part, "ratings.voltage", "V", wire.voltage, ctx.out);
            current
                .zip(voltage)
                .map(|(current, voltage)| Some(DetentKnobRatings { current, voltage }))
        }
    };
    Some(DetentKnob {
        pins: pins?,
        inputs: LiveInputs::new(vec![detents?]),
        low_time: low_time?,
        detent_time: detent_time?,
        on_resistance: on_resistance?,
        ratings: ratings?,
    })
}
