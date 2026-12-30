//! Built-in devices. A device on the `orbe-model` contract is a folder: `model.rs` is the device,
//! written against `orbe-model` and `std` alone, and `mod.rs` holds its netlist struct, its JSON
//! wire type and its [`Row`], which `Model::device` maps its parts to. The `hd44780_i2c`
//! backpack has no `model.rs` of its own: its device sits beside the HD44780U controller it
//! shares with `hd44780`, in `hd44780/backpack.rs`, which `hd44780/model.rs` includes.
//! So does the `cst9217`, whose device is `cst816/cst9217.rs`, and the `qmi8658`, whose device is
//! `mpu6050/qmi8658.rs`.

pub(crate) mod ahct125;
pub(crate) mod axp2101;
pub(crate) mod bmp280;
pub(crate) mod cst816;
pub(crate) mod cst9217;
pub(crate) mod detent_knob;
pub(crate) mod dht22;
pub(crate) mod ds18b20;
pub(crate) mod ds3231;
pub(crate) mod glass;
pub(crate) mod hc595;
pub(crate) mod hc_sr04;
pub(crate) mod hc_sr501;
pub mod hd44780;
pub mod hd44780_i2c;
pub(crate) mod hx711;
pub(crate) mod ir_receiver;
pub(crate) mod ir_remote;
pub mod max7219;
pub(crate) mod mpu6050;
pub(crate) mod neo6m;
pub(crate) mod pulses_replay;
pub(crate) mod qmi8658;
pub mod qspi_panel;
pub(crate) mod quadrature_encoder;
pub mod sd_card;
pub(crate) mod sg90;
pub(crate) mod spi_replay;
pub mod ssd1306;
#[cfg(any(test, feature = "test-live"))]
pub(crate) mod test_live;
pub mod tft;
pub(crate) mod ws2812;

pub use ahct125::Ahct125;
pub use axp2101::Axp2101;
pub use bmp280::Bmp280;
pub use cst816::Cst816;
pub use detent_knob::DetentKnob;
pub use dht22::Dht22;
pub use ds18b20::Ds18b20;
pub use ds3231::Ds3231;
pub use hc_sr04::HcSr04;
pub use hc_sr501::HcSr501;
pub use hc595::Hc595;
pub use hd44780::Hd44780;
pub use hd44780_i2c::Hd44780I2c;
pub use hx711::Hx711;
pub use ir_receiver::IrReceiver;
pub use ir_remote::IrRemote;
pub use max7219::Max7219;
pub use mpu6050::Mpu6050;
pub use neo6m::Neo6m;
pub use pulses_replay::{PulseTrain, PulsesReplay};
pub use qmi8658::Qmi8658;
pub use qspi_panel::{Co5300, St77916};
pub use quadrature_encoder::QuadratureEncoder;
pub use sd_card::SdCard;
pub use sg90::Sg90;
pub use spi_replay::{SpiEvent, SpiReplay};
pub use ssd1306::Ssd1306;
pub use tft::St7789;
pub use ws2812::Ws2812;

use std::borrow::Cow;

use orbe_model::{Device, Event as ModelEvent, Fields, Inputs, Quantity, Time, Value};

use crate::diagnostic::{Bounds, Diagnostic, ScheduleRule, ValueRule};
use crate::name::Ref;
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{WireValue, resolve_schedule, resolve_value};
use crate::netlist::{Event, MIN_GAP_PS, Schedule, Value as NetValue};

/// The world quantities a part of the device kind `kind` reads, by its netlist name. A scene
/// declares each one for every such part. None for a kind that is no device, or reads none.
pub fn reads(kind: &str) -> &'static [Quantity] {
    match kind {
        "bmp280" => bmp280::model::Bmp280::WORLD,
        "bme280" => bmp280::model::Bme280::WORLD,
        "dht22" => dht22::model::Dht22::WORLD,
        "ds18b20" => ds18b20::model::Ds18b20::WORLD,
        "ds3231" => ds3231::model::Ds3231::WORLD,
        "mpu6050" => mpu6050::model::Mpu6050::WORLD,
        "qmi8658" => mpu6050::model::qmi8658::Qmi8658::WORLD,
        "axp2101" => axp2101::model::Axp2101::WORLD,
        _ => &[],
    }
}

/// One built-in device kind on the contract: what the engine reads of it for every part.
#[derive(Debug, PartialEq)]
pub(crate) struct Row {
    /// The events a part of this kind takes, from its netlist and from a session.
    pub(crate) events: &'static [EventSpec],
    /// The live inputs a part of this kind takes, in [`orbe_model::Device::INPUTS`] order.
    pub(crate) inputs: &'static [InputSpec],
}

impl Row {
    /// A row with no live inputs whose events each have their own name and netlist field, and
    /// whose fields each have their own name other than `t_ps`. A row that breaks this does not
    /// compile.
    pub(crate) const fn new(events: &'static [EventSpec]) -> Row {
        Row::with_inputs(events, &[])
    }

    /// A row with both events and live inputs. Live-input names are unique, distinct from every
    /// event field and from `t_ps`, and at most [`Inputs::MAX`]. A row that breaks this does not
    /// compile.
    pub(crate) const fn with_inputs(
        events: &'static [EventSpec],
        inputs: &'static [InputSpec],
    ) -> Row {
        assert!(
            inputs.len() <= Inputs::MAX,
            "a device declares at most 8 live inputs"
        );
        let mut k = 0;
        while k < events.len() {
            let event = &events[k];
            let mut j = 0;
            while j < k {
                assert!(
                    !same(events[j].name, event.name) && !same(events[j].field, event.field),
                    "each event has its own name and field"
                );
                j += 1;
            }
            let mut f = 0;
            while f < event.fields.len() {
                let name = event.fields[f].0;
                assert!(!same(name, "t_ps"), "t_ps is the event's time");
                let mut g = 0;
                while g < f {
                    assert!(
                        !same(event.fields[g].0, name),
                        "each field has its own name"
                    );
                    g += 1;
                }
                f += 1;
            }
            k += 1;
        }
        let mut i = 0;
        while i < inputs.len() {
            let name = inputs[i].name;
            assert!(!same(name, "t_ps"), "t_ps is reserved");
            let mut j = 0;
            while j < i {
                assert!(
                    !same(inputs[j].name, name),
                    "each live input has its own name"
                );
                j += 1;
            }
            let mut e = 0;
            while e < events.len() {
                assert!(
                    !same(events[e].field, name),
                    "a live input shares no field with an event"
                );
                e += 1;
            }
            if let InputKind::Range {
                min: Some(min),
                max: Some(max),
            } = inputs[i].kind
            {
                assert!(min <= max, "a live input range has min <= max");
            }
            i += 1;
        }
        Row { events, inputs }
    }

    /// Asserts at compile time that this row's live inputs match a device's `Device::INPUTS` in
    /// order.
    pub(crate) const fn check_inputs(&self, declared: &'static [&'static str]) {
        assert!(
            self.inputs.len() == declared.len(),
            "Row::inputs length must match Device::INPUTS"
        );
        let mut k = 0;
        while k < declared.len() {
            assert!(
                same(self.inputs[k].name, declared[k]),
                "Row::inputs names must match Device::INPUTS in order"
            );
            k += 1;
        }
    }
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut k = 0;
    while k < a.len() {
        if a[k] != b[k] {
            return false;
        }
        k += 1;
    }
    true
}

/// An event a device declares: the name it sees, the netlist field that schedules it, and its
/// fields in the order it reads them.
#[derive(Debug, PartialEq)]
pub(crate) struct EventSpec {
    pub(crate) name: &'static str,
    pub(crate) field: &'static str,
    pub(crate) fields: &'static [(&'static str, FieldSpec)],
}

/// What one field of an event holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldSpec {
    /// An integer from 0 to `max`. One past it breaks rule `span`.
    Int {
        max: i64,
    },
    Bool,
}

/// Why a setting's fields are not an event's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mismatch {
    /// A field is missing, unknown, repeated, or of the wrong kind.
    Shape,
    /// An integer is outside its span, 0 to `max`.
    Span { max: i64 },
}

impl EventSpec {
    /// `fields`, each a name and a value, as this event, with its fields in declaration order.
    pub(crate) fn declared(
        &'static self,
        fields: &[(String, Value)],
    ) -> Result<Declared, Mismatch> {
        if fields.len() != self.fields.len() {
            return Err(Mismatch::Shape);
        }
        let mut values = Vec::with_capacity(self.fields.len());
        for &(name, spec) in self.fields {
            let mut given = fields.iter().filter(|(field, _)| field == name);
            let (Some((_, value)), None) = (given.next(), given.next()) else {
                return Err(Mismatch::Shape);
            };
            match (spec, *value) {
                (FieldSpec::Int { max }, Value::Int(int)) if !(0..=max).contains(&int) => {
                    return Err(Mismatch::Span { max });
                }
                (FieldSpec::Int { .. }, Value::Int(_)) | (FieldSpec::Bool, Value::Bool(_)) => {}
                _ => return Err(Mismatch::Shape),
            }
            values.push((name, *value));
        }
        Ok(Declared {
            spec: self,
            fields: values,
        })
    }
}

/// One event a device declares, with a value for each of its fields in declaration order.
#[derive(Clone, Debug, PartialEq)]
pub struct Declared {
    spec: &'static EventSpec,
    fields: Vec<(&'static str, Value)>,
}

impl Declared {
    pub fn fields(&self) -> Fields<'_> {
        Fields::new(&self.fields)
    }

    pub(crate) fn event(&self) -> ModelEvent<'_> {
        ModelEvent::Declared {
            name: self.spec.name,
            fields: self.fields(),
        }
    }
}

/// No events, for a device kind whose row is empty.
pub(crate) static NO_EVENTS: Events = Events::EMPTY;

/// No live inputs, for a device kind whose row declares none.
pub(crate) static NO_INPUTS: LiveInputs = LiveInputs::EMPTY;

/// A live input a device declares: the name in `Device::INPUTS` and the netlist field that
/// schedules it, its unit, and the rule its values must satisfy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InputSpec {
    pub(crate) name: &'static str,
    pub(crate) initial_field: &'static str,
    pub(crate) events_field: &'static str,
    pub(crate) unit: &'static str,
    pub(crate) kind: InputKind,
}

/// What values one live input accepts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InputKind {
    /// Any finite number in `[min, max]`, inclusive. `None` leaves an end open.
    Range { min: Option<f64>, max: Option<f64> },
    /// A boolean stored as `0.0` (false) or `1.0` (true).
    Bool,
}

impl InputSpec {
    /// Whether `value` satisfies this input's rule.
    pub(crate) fn holds(&self, value: f64) -> bool {
        match self.kind {
            InputKind::Range { min, max } => {
                min.is_none_or(|min| value >= min) && max.is_none_or(|max| value <= max)
            }
            InputKind::Bool => value == 0.0 || value == 1.0,
        }
    }

    /// What [`InputSpec::holds`] accepts, as a range refusal names it.
    pub(crate) fn bounds(&self) -> Bounds {
        match self.kind {
            InputKind::Range { min, max } => Bounds::Span {
                unit: self.unit,
                min,
                max,
            },
            InputKind::Bool => Bounds::Bool,
        }
    }
}

/// A device part's live-input schedules, in [`orbe_model::Device::INPUTS`] order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveInputs(Vec<Schedule<NetValue>>);

impl LiveInputs {
    pub(crate) const EMPTY: LiveInputs = LiveInputs(Vec::new());

    pub(crate) fn new(schedules: Vec<Schedule<NetValue>>) -> LiveInputs {
        assert!(
            schedules.len() <= Inputs::MAX,
            "a device declares at most 8 live inputs"
        );
        LiveInputs(schedules)
    }

    pub(crate) fn schedules(&self) -> &[Schedule<NetValue>] {
        &self.0
    }

    pub(crate) fn schedule(&self, index: usize) -> &Schedule<NetValue> {
        &self.0[index]
    }

    pub(crate) fn schedule_mut(&mut self, index: usize) -> &mut Schedule<NetValue> {
        &mut self.0[index]
    }

    /// The earliest change across all live-input schedules strictly after `at`.
    pub(crate) fn next_after(&self, at: Time) -> Option<Time> {
        self.0
            .iter()
            .filter_map(|schedule| schedule.next_change_after(at))
            .min()
    }

    /// Whether any live-input schedule changes at `at`.
    pub(crate) fn changes_at(&self, at: Time) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let Some(just_before) = at.as_ps().checked_sub(1) else {
            return false;
        };
        let just_before = Time::from_ps(just_before);
        self.0
            .iter()
            .any(|schedule| schedule.next_change_after(just_before) == Some(at))
    }

    /// Reads every schedule with `Side::Before` at `at` into stack [`Inputs`].
    pub(crate) fn before(&self, at: Time) -> Inputs {
        if self.0.is_empty() {
            return Inputs::NONE;
        }
        let mut out = Inputs::NONE;
        for (k, schedule) in self.0.iter().enumerate() {
            out = out.with(k, schedule.before(at).si.get());
        }
        out
    }
}

/// Resolves one live input's wire value (a value object or a `steps` waveform, the same wire
/// format as `Potentiometer::position`) against `spec`.
pub(crate) fn resolve_live_input(
    part: &Ref,
    spec: &InputSpec,
    wire: WirePosition,
    out: &mut Vec<Diagnostic>,
) -> Option<Schedule<NetValue>> {
    match wire {
        WirePosition::Value(value) => {
            let (ok, value) = check_live_value(part, Cow::Borrowed(spec.name), spec, value, out);
            ok.then_some(Schedule {
                initial: value,
                events: Vec::new(),
            })
        }
        WirePosition::Steps(steps) => resolve_schedule(
            part,
            spec.events_field,
            spec.initial_field,
            steps.initial,
            steps.events,
            |field, wire, out| check_live_value(part, field, spec, wire, out),
            out,
        )
        .map(|(initial, events)| Schedule { initial, events }),
    }
}

fn check_live_value(
    part: &Ref,
    field: Cow<'static, str>,
    spec: &InputSpec,
    wire: WireValue,
    out: &mut Vec<Diagnostic>,
) -> (bool, NetValue) {
    let si = wire.value;
    let number = si.get();
    let resolved = resolve_value(part, field.clone(), spec.unit, false, wire, out);
    let mut ok = resolved.is_some();
    let value = resolved.unwrap_or(NetValue { si });
    if !spec.holds(number) {
        ok = false;
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field,
            value: number,
            rule: ValueRule::Range(spec.bounds()),
        });
    }
    (ok, value)
}

/// A device part's events in time order. Only parse and `Netlist::append` build one, so each is
/// after t = 0 and at least [`MIN_GAP_PS`] after the one before.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Events(Vec<Event<Declared>>);

impl Events {
    /// A part that takes no events.
    pub(crate) const EMPTY: Events = Events(Vec::new());

    pub fn all(&self) -> &[Event<Declared>] {
        &self.0
    }

    /// The event at `at`.
    pub(crate) fn at(&self, at: Time) -> Option<&Declared> {
        let k = self.0.partition_point(|event| event.at < at);
        self.0
            .get(k)
            .filter(|event| event.at == at)
            .map(|event| &event.to)
    }

    /// The next event strictly after `at`.
    pub(crate) fn next_after(&self, at: Time) -> Option<Time> {
        let k = self.0.partition_point(|event| event.at <= at);
        self.0.get(k).map(|event| event.at)
    }

    /// The first time at or after `from` that one more event passes the schedule rules. With no
    /// event that is 1 ps. After one it is that event plus [`MIN_GAP_PS`].
    pub(crate) fn earliest(&self, from: Time) -> Option<Time> {
        let first = match self.0.last() {
            None => 1,
            Some(last) => last.at.as_ps().checked_add(MIN_GAP_PS)?,
        };
        Some(Time::from_ps(from.as_ps().max(first)))
    }

    pub(crate) fn push(&mut self, at: Time, event: Declared) {
        debug_assert_eq!(self.earliest(at), Some(at));
        self.0.push(Event { at, to: event });
    }
}

/// The events of `spec` a netlist schedules on `part`, each its time in picoseconds and its
/// fields. Each must be after t = 0 and at least [`MIN_GAP_PS`] after the one before, and each
/// integer field inside its span. Every break is a diagnostic, and then there are no events.
pub(crate) fn resolve_events(
    part: &Ref,
    spec: &'static EventSpec,
    wires: Vec<(u64, Vec<(String, Value)>)>,
    out: &mut Vec<Diagnostic>,
) -> Option<Events> {
    let mut ok = true;
    let mut previous: Option<u64> = None;
    let mut earliest = Some(0u64);
    let mut events = Events::default();
    for (index, (at, fields)) in wires.into_iter().enumerate() {
        let rule = if previous.is_some_and(|previous| at <= previous) {
            Some(ScheduleRule::NotIncreasing)
        } else if at == 0 {
            Some(ScheduleRule::AtZero)
        } else if earliest.is_none_or(|earliest| at < earliest) {
            Some(ScheduleRule::TooClose)
        } else {
            None
        };
        if let Some(rule) = rule {
            ok = false;
            out.push(Diagnostic::NetlistSchedule {
                part: part.clone(),
                field: spec.field,
                event: index,
                rule,
                end_ps: 0,
            });
        }
        for (name, value) in &fields {
            let Some((_, FieldSpec::Int { max })) = spec.fields.iter().find(|(f, _)| f == name)
            else {
                continue;
            };
            if let Value::Int(int) = *value
                && !(0..=*max).contains(&int)
            {
                ok = false;
                out.push(Diagnostic::NetlistValue {
                    part: part.clone(),
                    field: format!("{}[{index}].{name}", spec.field).into(),
                    value: int as f64,
                    rule: ValueRule::Span { max: *max },
                });
            }
        }
        previous = Some(at);
        earliest = at.checked_add(MIN_GAP_PS);
        if ok {
            let event = spec
                .declared(&fields)
                .expect("a wire type names each field of its event");
            events.0.push(Event {
                at: Time::from_ps(at),
                to: event,
            });
        }
    }
    ok.then_some(events)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINT: EventSpec = EventSpec {
        name: "point",
        field: "points",
        fields: &[("x", FieldSpec::Int { max: 9 }), ("on", FieldSpec::Bool)],
    };

    fn fields(x: i64, on: bool) -> Vec<(String, Value)> {
        vec![
            ("on".to_string(), Value::Bool(on)),
            ("x".to_string(), Value::Int(x)),
        ]
    }

    #[test]
    fn a_setting_is_an_event_only_with_each_field_once_in_its_span() {
        let event = POINT.declared(&fields(9, true)).unwrap();
        assert_eq!(event.fields().int("x"), Some(9));
        assert_eq!(event.fields().bool("on"), Some(true));
        assert_eq!(
            POINT.declared(&fields(10, true)),
            Err(Mismatch::Span { max: 9 })
        );
        assert_eq!(
            POINT.declared(&fields(-1, true)),
            Err(Mismatch::Span { max: 9 })
        );
        let mut extra = fields(1, true);
        extra.push(("y".to_string(), Value::Int(1)));
        assert_eq!(POINT.declared(&extra), Err(Mismatch::Shape));
        let twice = vec![
            ("x".to_string(), Value::Int(1)),
            ("x".to_string(), Value::Int(2)),
        ];
        assert_eq!(POINT.declared(&twice), Err(Mismatch::Shape));
        let swapped = vec![
            ("x".to_string(), Value::Bool(true)),
            ("on".to_string(), Value::Int(1)),
        ];
        assert_eq!(POINT.declared(&swapped), Err(Mismatch::Shape));
    }
}
