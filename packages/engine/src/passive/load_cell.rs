//! A load cell with four wires: a full bridge of strain gauges on a bar that bends under a weight.

use serde::Deserialize;

use orbe_model::Time;

use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, Update};
use crate::mna::{Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{
    FRACTION_UNIT, ParseCtx, PinMap, WireValue, resolve_limit, resolve_pins, resolve_schedule,
    resolve_value,
};
use crate::netlist::{Conduction, Kind, LevelField, NetId, Rating, Schedule, Value};
use crate::newton::Side;

/// The kilogram, the unit of `weight` and `capacity`.
pub(crate) const KILOGRAM: &str = "kg";

/// The most an arm changes, as a share of its resistance. A real one changes by about a
/// thousandth. This only keeps each arm a resistor.
const MOST_STRAIN: f64 = 0.5;

/// Four arms of `resistance`, two from `e_plus` and two to `e_minus`. A weight bends the bar, so
/// two arms across from each other grow by a share and the other two shrink by it. That share is
/// what the open bridge gives between `a_plus` and `a_minus` for each volt between `e_plus` and
/// `e_minus`: `zero_balance + rated_output * weight / capacity`.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadCell {
    /// Nets of pins `e_plus`, `e_minus`, `a_plus`, `a_minus`.
    pub pins: [NetId; 4],
    /// Ohm, greater than 0: each arm at rest, and so the bridge from either pair of pins.
    pub resistance: Value,
    /// Volt per volt at `capacity`, greater than 0.
    pub rated_output: Value,
    /// Volt per volt with nothing on the bar.
    pub zero_balance: Value,
    /// Kilogram, greater than 0.
    pub capacity: Value,
    /// Kilogram on the bar. Below 0 pulls it up.
    pub weight: Schedule<Value>,
    /// Volt. `|V(e_plus) - V(e_minus)|` above this warns `rating.voltage`. `None` when not rated.
    pub max_voltage: Option<Value>,
}

impl LoadCell {
    pub const PINS: [&'static str; 4] = ["e_plus", "e_minus", "a_plus", "a_minus"];
    /// The document field an input moves while a session runs.
    pub const LEVEL: &'static str = "weight";

    /// The rule a weight of `level` breaks on this part.
    pub fn level_rule(&self, level: f64) -> Option<ValueRule> {
        let [zero, rated, capacity] =
            [&self.zero_balance, &self.rated_output, &self.capacity].map(|value| value.si.get());
        broken_weight(level, zero, rated, capacity)
    }

    fn strain(&self, weight: f64) -> f64 {
        self.zero_balance.si.get() + self.rated_output.si.get() * (weight / self.capacity.si.get())
    }
}

/// A weight that takes an arm past [`MOST_STRAIN`].
fn broken_weight(weight: f64, zero: f64, rated: f64, capacity: f64) -> Option<ValueRule> {
    let [min, max] = [-MOST_STRAIN, MOST_STRAIN].map(|strain| (strain - zero) / rated * capacity);
    (!(min..=max).contains(&weight)).then_some(ValueRule::Range(Bounds::Span {
        unit: KILOGRAM,
        min: Some(min),
        max: Some(max),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireLoadCellRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    voltage: Option<WireValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireLoadCell {
    pub(crate) name: String,
    pins: PinMap,
    resistance: WireValue,
    rated_output: WireValue,
    zero_balance: WireValue,
    capacity: WireValue,
    weight: WirePosition,
    #[serde(default)]
    ratings: Option<WireLoadCellRatings>,
}

pub(crate) fn resolve_load_cell(ctx: ParseCtx<'_>, wire: WireLoadCell) -> Option<LoadCell> {
    let (part, out) = (ctx.part, ctx.out);
    let pins = resolve_pins(ctx.name, LoadCell::PINS, &wire.pins.0, ctx.nets, out);
    let mut value =
        |field, unit, positive, wire| resolve_value(part, field, unit, positive, wire, out);
    let resistance = value("resistance", "ohm", true, wire.resistance);
    let rated_output = value("rated_output", FRACTION_UNIT, true, wire.rated_output);
    let zero_balance = value("zero_balance", FRACTION_UNIT, false, wire.zero_balance);
    let capacity = value("capacity", KILOGRAM, true, wire.capacity);
    let max_voltage = match wire.ratings {
        None => Some(None),
        Some(ratings) => resolve_limit(part, "ratings.voltage", "V", ratings.voltage, out),
    };
    let (rated_output, zero_balance, capacity) = (rated_output?, zero_balance?, capacity?);
    let [zero, rated, full] = [&zero_balance, &rated_output, &capacity].map(|value| value.si.get());
    let level = |field: std::borrow::Cow<'static, str>, wire: WireValue, out: &mut Vec<_>| {
        let si = wire.value;
        let resolved = resolve_value(part, field.clone(), KILOGRAM, false, wire, out);
        let rule = broken_weight(si.get(), zero, rated, full);
        let ok = resolved.is_some() && rule.is_none();
        out.extend(rule.map(|rule| Diagnostic::NetlistValue {
            part: part.clone(),
            field,
            value: si.get(),
            rule,
        }));
        (ok, resolved.unwrap_or(Value { si }))
    };
    let weight = match wire.weight {
        WirePosition::Value(value) => {
            let (ok, initial) = level("weight".into(), value, out);
            ok.then_some(Schedule {
                initial,
                events: Vec::new(),
            })
        }
        WirePosition::Steps(steps) => resolve_schedule(
            part,
            "weight.events",
            "weight.initial",
            steps.initial,
            steps.events,
            level,
            out,
        )
        .map(|(initial, events)| Schedule { initial, events }),
    };
    Some(LoadCell {
        pins: pins?,
        resistance: resistance?,
        rated_output,
        zero_balance,
        capacity,
        weight: weight?,
        max_voltage: max_voltage?,
    })
}

impl Kind for LoadCell {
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
        let weight = stamp
            .conditions
            .side()
            .read(&self.weight, stamp.conditions.at);
        let strain = self.strain(weight.si.get());
        let ohms = self.resistance.si.get();
        let [grown, shrunk] = [1.0 + strain, 1.0 - strain].map(|share| 1.0 / (ohms * share));
        let [e_plus, e_minus, a_plus, a_minus] = self.pins;
        stamp.conductance(e_plus, a_plus, shrunk);
        stamp.conductance(a_plus, e_minus, grown);
        stamp.conductance(e_plus, a_minus, grown);
        stamp.conductance(a_minus, e_minus, shrunk);
    }
    fn reads_iterate(&self) -> bool {
        false
    }
    fn initial(&self, _out: &mut [f64]) {}
    fn update(&self, _probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        Update::default()
    }
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[(0, 2), (2, 1), (0, 3), (3, 1)]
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
        self.weight.next_change_after(at)
    }
    fn level(&self, field: &str) -> Option<LevelField<'_>> {
        (field == Self::LEVEL).then_some(LevelField {
            schedule: &self.weight,
            field: Self::LEVEL,
            unit: KILOGRAM,
        })
    }
    fn level_mut(&mut self, field: &str) -> Option<&mut Schedule<Value>> {
        (field == Self::LEVEL).then_some(&mut self.weight)
    }
    fn has_level(&self) -> bool {
        true
    }
}
