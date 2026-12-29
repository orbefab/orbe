//! JSON for a shared input threshold. Several kinds read one.

use crate::netlist::{Threshold, Typical, Value};

use serde::Deserialize;

use super::{WireValue, bounded, resolve_fraction, resolve_value};
use crate::diagnostic::{Diagnostic, ValueRule};
use crate::name::Ref;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireThreshold {
    low: WireLimit,
    high: WireLimit,
}

/// A threshold's `low` or `high`, with where a typical part switches when the value is the
/// sheet's guaranteed limit.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireLimit {
    value: crate::finite::Finite,
    unit: String,
    typical: Option<WireValue>,
}

impl WireLimit {
    fn split(self) -> (WireValue, Option<WireValue>) {
        (
            WireValue {
                value: self.value,
                unit: self.unit,
            },
            self.typical,
        )
    }
}

/// The typical switch points of `low` and `high`, each read by `read` and named `<field>.typical`.
/// Both give one or neither does. Each sits between `low` and `high`, and `fall` is at most
/// `rise`.
fn typical(
    part: &Ref,
    [low_field, high_field]: [&'static str; 2],
    (low, high): (&Value, &Value),
    (fall, rise): (Option<WireValue>, Option<WireValue>),
    mut read: impl FnMut(String, WireValue, &mut Vec<Diagnostic>) -> Option<Value>,
    out: &mut Vec<Diagnostic>,
) -> Result<Option<Typical>, ()> {
    let broken = |field: String, value: f64, out: &mut Vec<Diagnostic>| {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: field.into(),
            value,
            rule: ValueRule::Typical,
        });
        Err(())
    };
    match (fall, rise) {
        (None, None) => Ok(None),
        (Some(fall), None) => broken(format!("{low_field}.typical"), fall.value.get(), out),
        (None, Some(rise)) => broken(format!("{high_field}.typical"), rise.value.get(), out),
        (Some(fall), Some(rise)) => {
            let fall = read(format!("{low_field}.typical"), fall, out);
            let rise = read(format!("{high_field}.typical"), rise, out);
            let (Some(fall), Some(rise)) = (fall, rise) else {
                return Err(());
            };
            let (l, h) = (low.si.get(), high.si.get());
            let (f, r) = (fall.si.get(), rise.si.get());
            if !(l..=h).contains(&f) {
                return broken(format!("{low_field}.typical"), f, out);
            }
            if !(l..=h).contains(&r) || r < f {
                return broken(format!("{high_field}.typical"), r, out);
            }
            Ok(Some(Typical { fall, rise }))
        }
    }
}

pub(crate) fn resolve_threshold(
    part: &Ref,
    [low_field, high_field]: [&'static str; 2],
    wire: WireThreshold,
    out: &mut Vec<Diagnostic>,
) -> Option<Threshold> {
    let (low, fall) = wire.low.split();
    let (high, rise) = wire.high.split();
    let low = resolve_fraction(part, low_field, low, out);
    let high = resolve_fraction(part, high_field, high, out);
    let (low, high) = (low?, high?);
    if low.si.get() > high.si.get() {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: low_field.into(),
            value: low.si.get(),
            rule: ValueRule::AboveHigh,
        });
        return None;
    }
    let typical = typical(
        part,
        [low_field, high_field],
        (&low, &high),
        (fall, rise),
        |field, value, out| resolve_fraction(part, field, value, out),
        out,
    )
    .ok()?;
    Some(Threshold { low, high, typical })
}

/// A threshold in volts over ground when `low` has the unit `V`, and in fractions of the supply
/// otherwise, with whether it is in volts.
pub(crate) fn resolve_any_threshold(
    part: &Ref,
    fields: [&'static str; 2],
    wire: WireThreshold,
    out: &mut Vec<Diagnostic>,
) -> Option<(Threshold, bool)> {
    if wire.low.unit != "V" {
        return resolve_threshold(part, fields, wire, out).map(|threshold| (threshold, false));
    }
    let WireThreshold { low, high } = wire;
    let wire = WireVoltageThreshold { low, high };
    resolve_voltage_threshold(part, fields, wire, out).map(|threshold| (threshold, true))
}

/// An input threshold in volts over ground, not a fraction of the supply.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireVoltageThreshold {
    low: WireLimit,
    high: WireLimit,
}

/// `low` is volts, at least 0. `high` is required volts. `low` above `high` is
/// [`ValueRule::AboveHigh`] on `low_field`.
pub(crate) fn resolve_voltage_threshold(
    part: &Ref,
    [low_field, high_field]: [&'static str; 2],
    wire: WireVoltageThreshold,
    out: &mut Vec<Diagnostic>,
) -> Option<Threshold> {
    let (low, fall) = wire.low.split();
    let (high, rise) = wire.high.split();
    let low = bounded(
        part,
        low_field,
        "V",
        low,
        |v| (v < 0.0).then_some(ValueRule::NonNegative),
        out,
    );
    let high = resolve_value(part, high_field, "V", true, high, out);
    let (low, high) = (low?, high?);
    if low.si.get() > high.si.get() {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: low_field.into(),
            value: low.si.get(),
            rule: ValueRule::AboveHigh,
        });
        return None;
    }
    let typical = typical(
        part,
        [low_field, high_field],
        (&low, &high),
        (fall, rise),
        |field, value, out| resolve_value(part, field, "V", true, value, out),
        out,
    )
    .ok()?;
    Some(Threshold { low, high, typical })
}
