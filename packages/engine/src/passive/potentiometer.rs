use crate::netlist::Rating;
use serde::Deserialize;

use orbe_model::Time;

use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, Update};
use crate::mna::{Probe, Stamp, Unknowns};
use crate::name::{Quantity, Ref};
use crate::netlist::NetId;
use crate::netlist::Schedule;
use crate::netlist::Value;
use crate::netlist::broken_fraction;
use crate::netlist::broken_positive;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::waveform::{WirePosition, WireSteps};
use crate::netlist::json::{
    FRACTION_UNIT, PinMap, WireValue, bounded, resolve_limit, resolve_pins, resolve_value,
};
use crate::netlist::{Conduction, Kind, LevelField};
use crate::newton::Side;

/// `a` to `wiper` is `position * resistance`. `wiper` to `b` is the rest. With a `span` the part
/// is a sensing element under a fixed feed instead, as [`legs`] says.
#[derive(Clone, Debug, PartialEq)]
pub struct Potentiometer {
    /// Nets of pins `a`, `wiper`, `b`.
    pub pins: [NetId; 3],
    /// Ohm, greater than 0.
    pub resistance: Value,
    /// Fraction of `resistance` from `a` to the wiper, in `(0, 1)`. With a `span`, how far the
    /// element has gone from open, in `[0, 1]`.
    pub position: Schedule<Value>,
    /// How far position 1 takes an unloaded wiper from `a` toward `b`, in `(0, 1)`.
    pub span: Option<Value>,
    /// Maximum DC voltage across `a` and `b`, in volt. `|V(b) - V(a)|` above this warns
    /// `rating.voltage` on every sample. `None` when not rated.
    pub max_voltage: Option<Value>,
}

impl Potentiometer {
    pub const PINS: [&'static str; 3] = ["a", "wiper", "b"];
    /// The document field an input moves while a session runs.
    pub const LEVEL: &'static str = "position";

    /// The rule a position of `level` breaks on this part.
    pub fn level_rule(&self, level: f64) -> Option<ValueRule> {
        match checked_legs(level, self.resistance.si.get(), self.span()) {
            Ok(legs) => legs.into_iter().find_map(|(_, rule)| rule),
            Err(rule) => Some(rule),
        }
    }

    fn span(&self) -> Option<f64> {
        self.span.as_ref().map(|span| span.si.get())
    }
}

/// The ohms from `a` to `wiper` and from `wiper` to `b`.
///
/// With a `span`, `a` to `wiper` is always `resistance`, and `wiper` to `b` is the value that puts
/// an unloaded wiper `position * span` of the way from `a` to `b`. It is infinite at position 0.
fn legs(position: f64, resistance: f64, span: Option<f64>) -> [f64; 2] {
    match span {
        None => [position * resistance, (1.0 - position) * resistance],
        Some(span) => [resistance, resistance * (1.0 / (position * span) - 1.0)],
    }
}

/// A position outside `(0, 1)`, or outside `[0, 1]` with a `span`.
fn broken_position(position: f64, spanned: bool) -> Option<ValueRule> {
    if spanned {
        (!(0.0..=1.0).contains(&position)).then_some(ValueRule::Range(Bounds::Span {
            unit: FRACTION_UNIT,
            min: Some(0.0),
            max: Some(1.0),
        }))
    } else {
        broken_fraction(position)
    }
}

/// Each of [`legs`] in ohms, with the rule it breaks: [`ValueRule::Positive`], or
/// [`ValueRule::FiniteReciprocal`]. The position's own rule when that breaks, because the legs are
/// not checked then.
fn checked_legs(
    position: f64,
    resistance: f64,
    span: Option<f64>,
) -> Result<[(f64, Option<ValueRule>); 2], ValueRule> {
    match broken_position(position, span.is_some()) {
        Some(rule) => Err(rule),
        None => Ok(legs(position, resistance, span).map(|ohms| (ohms, broken_positive(ohms)))),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePotentiometerRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    voltage: Option<WireValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WirePotentiometer {
    pub(crate) name: String,
    pins: PinMap,
    resistance: WireValue,
    position: WirePosition,
    /// Absent on a potentiometer whose two legs share `resistance`.
    #[serde(default)]
    span: Option<WireValue>,
    /// Absent on a potentiometer that rates no voltage.
    #[serde(default)]
    ratings: Option<WirePotentiometerRatings>,
}

pub(crate) fn resolve_potentiometer(
    ctx: ParseCtx<'_>,
    wire: WirePotentiometer,
) -> Option<Potentiometer> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let WirePotentiometer {
        pins,
        resistance,
        position,
        span,
        ratings,
        ..
    } = wire;
    let pins = resolve_pins(name, Potentiometer::PINS, &pins.0, nets, out);
    let resistance = resolve_value(part_ref, "resistance", "ohm", true, resistance, out);
    let span = match span {
        None => Some(None),
        Some(span) => {
            bounded(part_ref, "span", FRACTION_UNIT, span, broken_fraction, out).map(Some)
        }
    };
    // A broken span is reported once, above, and leaves the position no range to be judged by.
    let position = span.as_ref().and_then(|span| {
        let track = Track {
            resistance: resistance.as_ref().map(|value| value.si.get()),
            span: span.as_ref().map(|value| value.si.get()),
        };
        resolve_position(part_ref, track, position, out)
    });
    let max_voltage = match ratings {
        None => Some(None),
        Some(ratings) => resolve_limit(part_ref, "ratings.voltage", "V", ratings.voltage, out),
    };
    match (pins, resistance, position, span, max_voltage) {
        (Some(pins), Some(resistance), Some(position), Some(span), Some(max_voltage)) => {
            Some(Potentiometer {
                pins,
                resistance,
                position,
                span,
                max_voltage,
            })
        }
        _ => None,
    }
}

/// What a position is checked against. `resistance` is `None` when it broke its own rule.
#[derive(Clone, Copy)]
struct Track {
    resistance: Option<f64>,
    span: Option<f64>,
}

fn resolve_position(
    part: &Ref,
    track: Track,
    position: WirePosition,
    out: &mut Vec<Diagnostic>,
) -> Option<Schedule<Value>> {
    match position {
        WirePosition::Value(value) => {
            let (ok, position) = level_with_legs(part, "position", value, track, out);
            ok.then_some(Schedule {
                initial: position,
                events: Vec::new(),
            })
        }
        WirePosition::Steps(steps) => resolve_steps(part, track, steps, out),
    }
}

fn resolve_steps(
    part: &Ref,
    track: Track,
    steps: WireSteps,
    out: &mut Vec<Diagnostic>,
) -> Option<Schedule<Value>> {
    crate::netlist::json::resolve_schedule(
        part,
        "position.events",
        "position.initial",
        steps.initial,
        steps.events,
        |field, wire, out| level_with_legs(part, field, wire, track, out),
        out,
    )
    .map(|(initial, events)| Schedule { initial, events })
}

fn level_with_legs(
    part: &Ref,
    field: impl Into<std::borrow::Cow<'static, str>>,
    wire: WireValue,
    track: Track,
    out: &mut Vec<Diagnostic>,
) -> (bool, Value) {
    let si = wire.value;
    let number = si.get();
    let field = field.into();
    let resolved = resolve_value(part, field.clone(), FRACTION_UNIT, false, wire, out);
    let mut ok = resolved.is_some();
    let value = resolved.unwrap_or(Value { si });
    if let Some(resistance) = track.resistance {
        let legs = match checked_legs(number, resistance, track.span) {
            Ok(legs) => legs,
            Err(rule) => {
                refuse_position(part, field, number, rule, out);
                return (false, value);
            }
        };
        if !ok {
            return (false, value);
        }
        for (ohms, rule) in legs {
            let Some(rule) = rule else {
                continue;
            };
            ok = false;
            out.push(Diagnostic::NetlistValue {
                part: part.clone(),
                field: "resistance".into(),
                value: ohms,
                rule,
            });
        }
    } else if let Some(rule) = broken_position(number, track.span.is_some()) {
        refuse_position(part, field, number, rule, out);
        return (false, value);
    }
    (ok, value)
}

fn refuse_position(
    part: &Ref,
    field: std::borrow::Cow<'static, str>,
    number: f64,
    rule: ValueRule,
    out: &mut Vec<Diagnostic>,
) {
    out.push(Diagnostic::NetlistValue {
        part: part.clone(),
        field,
        value: number,
        rule,
    });
}

impl Kind for Potentiometer {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    fn unknowns(&self) -> Unknowns {
        Unknowns::default()
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        Vec::new()
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        Vec::new()
    }
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        let ohms = self.resistance.si.get();
        let position = stamp
            .conditions
            .side()
            .read(&self.position, stamp.conditions.at)
            .si
            .get();
        let [a, wiper, b] = self.pins;
        let [upper, lower] = legs(position, ohms, self.span());
        stamp.conductance(a, wiper, 1.0 / upper);
        stamp.conductance(wiper, b, 1.0 / lower);
    }
    fn reads_iterate(&self) -> bool {
        false
    }
    fn initial(&self, _out: &mut [f64]) {}
    fn update(&self, _probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        Update::default()
    }
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[(0, 1), (1, 2)]
    }
    fn quantities(&self) -> &'static [Quantity] {
        &[]
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (None, None)
    }
    fn observe(&self, _probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
        None
    }
    fn conduction(&self) -> Conduction {
        Conduction::Limits
    }
    fn next_change_after(&self, at: Time) -> Option<Time> {
        self.position.next_change_after(at)
    }
    fn level(&self, field: &str) -> Option<LevelField<'_>> {
        (field == Self::LEVEL).then_some(LevelField {
            schedule: &self.position,
            field: Self::LEVEL,
            unit: FRACTION_UNIT,
        })
    }
    fn level_mut(&mut self, field: &str) -> Option<&mut Schedule<Value>> {
        (field == Self::LEVEL).then_some(&mut self.position)
    }
    fn has_level(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod max_voltage {
    fn circuit(volts: f64, ratings: &str) -> String {
        format!(
            r#"{{
              "version": 1,
              "seed": 0,
              "analysis": {{ "op": {{}} }},
              "ground": "gnd",
              "nets": ["gnd", "vcc", "w"],
              "parts": [
                {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
                  "voltage": {{ "value": {volts}, "unit": "V" }} }},
                {{ "name": "rv1", "kind": "potentiometer",
                  "pins": {{ "a": "gnd", "wiper": "w", "b": "vcc" }},
                  "resistance": {{ "value": 10000.0, "unit": "ohm" }},
                  "position": {{ "value": 0.5, "unit": "1" }}{ratings} }}
              ]
            }}"#
        )
    }

    fn warnings(json: &str) -> String {
        crate::simulate(&crate::netlist::parse(json.as_bytes()).unwrap())
            .diagnostics()
            .iter()
            .map(|d| serde_json::to_string(d).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_max_voltage_warns_past_either_polarity_and_stays_quiet_at_the_limit() {
        let rated = r#", "ratings": { "voltage": { "value": 5.0, "unit": "V" } }"#;
        assert!(!warnings(&circuit(5.0, rated)).contains("rating.voltage"));
        assert!(!warnings(&circuit(-5.0, rated)).contains("rating.voltage"));
        assert!(!warnings(&circuit(9.0, "")).contains("rating.voltage"));
        assert!(
            !warnings(&circuit(9.0, r#", "ratings": { "voltage": null }"#))
                .contains("rating.voltage")
        );
        let high = warnings(&circuit(9.0, rated));
        assert!(high.contains("rating.voltage"), "{high}");
        assert!(
            high.contains("#rv1.v reaches 9 V, outside its -5 V to 5 V rating"),
            "{high}"
        );
        assert!(!high.contains("chip's ground"), "{high}");
        let low = warnings(&circuit(-9.0, rated));
        assert!(low.contains("rating.voltage"), "{low}");
        assert!(
            low.contains("#rv1.v reaches -9 V, outside its -5 V to 5 V rating"),
            "{low}"
        );
    }
}
