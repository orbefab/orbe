//! The `quadrature_encoder`, an incremental rotary encoder's two contacts. [`model`] is the
//! shaft and its 2-bit Gray code. This file is its netlist struct, its JSON wire type, its row
//! in the device table, and the electrical side: `A` and `B` each close to `C` through
//! `on_resistance` and open to nothing, so the lines rise on the circuit's own pull-ups. The
//! part needs no supply, as the mechanical contacts need none.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use orbe_model::{Device, Fields, Value as FieldValue};
use serde::Deserialize;

use super::{InputKind, InputSpec, LiveInputs, Row};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, ValueRule};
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

/// The shaft's live input: detents turned from the zero one, clockwise positive. Any finite
/// number. The shaft rounds it to the nearest quarter step.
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

/// No events. The shaft follows its live input.
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::QuadratureEncoder::INPUTS);

/// The pin pairs it joins at DC, for `net.floating`: each contact can close to `C`.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(A, C), (B, C)];

pub(crate) fn chip(part: PartId, dev: &QuadratureEncoder) -> Chip {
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
    let device = model::QuadratureEncoder::new(&Fields::new(&dev.params()))
        .expect("parse checks the counts and the detent time");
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
pub(crate) fn pin_ratings(dev: &QuadratureEncoder) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let voltage = ratings.voltage.as_ref().map(|v| v.si.get());
    let windows = voltage
        .map(|max| {
            [A, B]
                .map(|pin| PinWindow {
                    pin: QuadratureEncoder::PINS[pin],
                    net: dev.pins[pin],
                    below: None,
                    above: Some(Ceiling::Fixed(max)),
                })
                .into()
        })
        .unwrap_or_default();
    Some(PinRatings {
        outputs: vec![QuadratureEncoder::PINS[A], QuadratureEncoder::PINS[B]],
        pin_current: ratings.current.clone().map(PinCurrent::Each),
        supply_current: None,
        vcc: (QuadratureEncoder::PINS[C], dev.pins[C]),
        gnd: (QuadratureEncoder::PINS[C], dev.pins[C]),
        windows,
        supply_mins: Vec::new(),
        supply_max: None,
    })
}

/// An incremental rotary encoder: contacts `A` and `B` to common `C`. `detents` is the live
/// input the shaft slews toward, `detents_per_turn` and `pulses_per_turn` the sheet's counts,
/// and `detent_time` how long the shaft takes to turn one detent.
#[derive(Clone, Debug, PartialEq)]
pub struct QuadratureEncoder {
    pub pins: [NetId; 3],
    pub inputs: LiveInputs,
    pub detents_per_turn: IntValue,
    pub pulses_per_turn: IntValue,
    /// Picoseconds.
    pub detent_time: IntValue,
    /// Ohm, each closed contact.
    pub on_resistance: Value,
    pub ratings: Option<QuadratureEncoderRatings>,
}

/// A quadrature encoder's contact ratings.
#[derive(Clone, Debug, PartialEq)]
pub struct QuadratureEncoderRatings {
    /// Ampere, through each closed contact.
    pub current: Option<Rating>,
    /// Volt, across each open contact.
    pub voltage: Option<Value>,
}

impl QuadratureEncoder {
    pub const PINS: [&'static str; 3] = ["A", "B", "C"];

    /// The device's params, with the quarter step its shaft starts on.
    fn params(&self) -> [(&'static str, FieldValue); 4] {
        let int = |n: u64| FieldValue::Int(i64::try_from(n).unwrap_or(i64::MAX));
        let quarters = 4 * self.pulses_per_turn.value / self.detents_per_turn.value;
        let detents = self.inputs.schedule(0).initial().si.get();
        let start = (detents * quarters as f64).round() as i64;
        [
            ("pulses_per_turn", int(self.pulses_per_turn.value)),
            ("detents_per_turn", int(self.detents_per_turn.value)),
            ("detent_ps", int(self.detent_time.value)),
            ("start", FieldValue::Int(start)),
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireQuadratureEncoder {
    pub(crate) name: String,
    pins: PinMap,
    #[serde(default)]
    detents: Option<WirePosition>,
    detents_per_turn: WireInt<u32>,
    pulses_per_turn: WireInt<u32>,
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

pub(crate) fn resolve_quadrature_encoder(
    ctx: ParseCtx<'_>,
    wire: WireQuadratureEncoder,
) -> Option<QuadratureEncoder> {
    let part = ctx.part;
    let pins = resolve_pins(
        ctx.name,
        QuadratureEncoder::PINS,
        &wire.pins.0,
        ctx.nets,
        ctx.out,
    );
    let detents = match wire.detents {
        Some(wire) => super::resolve_live_input(part, &DETENTS, wire, ctx.out),
        None => Some(crate::netlist::Schedule {
            initial: Value {
                si: crate::finite::Finite::new(0.0).expect("zero is finite"),
            },
            events: Vec::new(),
        }),
    };
    let detents_per_turn = resolve_int(
        part,
        "detents_per_turn",
        "1",
        wire.detents_per_turn,
        ctx.out,
    );
    let pulses_per_turn = resolve_int(part, "pulses_per_turn", "1", wire.pulses_per_turn, ctx.out);
    let counts = match (detents_per_turn, pulses_per_turn) {
        (Some(detents), Some(pulses)) if (4 * pulses.value) % detents.value != 0 => {
            ctx.out.push(Diagnostic::NetlistValue {
                part: part.clone(),
                field: "detents_per_turn".into(),
                value: detents.value as f64,
                rule: ValueRule::Detents,
            });
            None
        }
        (Some(detents), Some(pulses)) => Some((detents, pulses)),
        _ => None,
    };
    let detent_time = resolve_int(part, "detent_time", "ps", wire.detent_time, ctx.out);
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
                .map(|(current, voltage)| Some(QuadratureEncoderRatings { current, voltage }))
        }
    };
    let (detents_per_turn, pulses_per_turn) = counts?;
    Some(QuadratureEncoder {
        pins: pins?,
        inputs: LiveInputs::new(vec![detents?]),
        detents_per_turn,
        pulses_per_turn,
        detent_time: detent_time?,
        on_resistance: on_resistance?,
        ratings: ratings?,
    })
}
