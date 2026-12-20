//! The `ds18b20` 1-Wire digital thermometer part. [`model`] is the device: the 64-bit ROM,
//! scratchpad, EEPROM, conversion timing, alarm flag and supply draw. This file is its netlist
//! struct, its JSON wire type, its row in the device table, its electrical pin stages, and its
//! datasheet ratings.
//!
//! `DQ` is an open drain into `GND` through `low_resistance` (`100 ohm` from `VOL = 0.4 V` at
//! `IL = 4 mA`, Maxim DS18B20 Rev 042208 p. 9 Fig. 10, p. 19). The host's 1-Wire engine runs
//! `DQ`, watching it against fixed thresholds over `GND` (`VIL = 0.8 V`, `VIH = 2.2 V`, p. 19).

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::Row;
use crate::active::native::Native;
use crate::active::onewire::{Bus, Engine};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, ValueRule, WorldRule};
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::temperature::{WireTemperatureRange, resolve_temperature_range};
use crate::netlist::json::threshold::{WireVoltageThreshold, resolve_voltage_threshold};
use crate::netlist::json::{
    PinMap, WireInt, WireValue, resolve_limit, resolve_pins, resolve_value,
};
use crate::netlist::{NetId, PartId, TemperatureRange, Threshold, Value};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SUPPLY_UNPOWERED_V, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

/// TO-92 bottom view pin order 1-2-3: `GND`, `DQ`, `VDD` (Maxim DS18B20 Rev 042208, p. 1).
const GND: usize = 0;
const DQ: usize = 1;
const VDD: usize = 2;

/// Margin inside strict `> 0.0` comparators (`VIH`) so an exact boundary voltage reads high
/// without chattering on 1-ULP solver rounding.
const BOUND_INSIDE_V: f64 = 1e-6;

/// The rising and falling switch points, in volts over `GND`, of an input that reads high above
/// `high` and low at or below `low`: `high` held just inside, and `low` never above it.
fn switch_volts(low: f64, high: f64) -> (f64, f64) {
    let rise = high - BOUND_INSIDE_V.min(0.25 * high);
    (rise, low.min(rise))
}

/// `DQ` can pull to `GND` through its open-drain MOSFET.
pub(crate) const DC_PATHS: [(usize, usize); 1] = [(DQ, GND)];

/// No events. The sensor reads `world.temperature`.
pub(crate) const ROW: Row = Row::new(&[]);

pub(crate) fn chip(part: PartId, dev: &Ds18b20) -> Chip {
    let pins = dev.pins;
    let drain = Stage {
        drop: 0.0,
        resistance: dev.low_resistance.si.get(),
    };
    let above_gnd = |pin: usize, volts: f64| Signal {
        terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset: volts,
    };
    let threshold = &dev.input_threshold;
    let (rise_v, fall_v) = switch_volts(threshold.fall(), threshold.rise());
    let watches = vec![
        Watch {
            rise: above_gnd(DQ, rise_v),
            fall: above_gnd(DQ, fall_v),
            gate: None,
            guaranteed: Guaranteed::of(threshold, pins[DQ], |low, high| {
                let (rise, fall) = switch_volts(low, high);
                (above_gnd(DQ, rise), above_gnd(DQ, fall))
            }),
        },
        Watch::comparator(above_gnd(VDD, SUPPLY_UNPOWERED_V)),
    ];
    let params = [(
        "serial",
        FieldValue::Int(i64::try_from(dev.serial).expect("48-bit serial fits in i64")),
    )];
    let device =
        model::Ds18b20::new(&Fields::new(&params)).expect("parse bounds the 48-bit serial");
    Chip {
        part: Some(part),
        outputs: vec![Output {
            pin: pins[DQ],
            vcc: pins[VDD],
            gnd: pins[GND],
            high: drain,
            low: drain,
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }],
        watches,
        signals: vec![(Ds18b20::PINS[DQ], model::WATCH_DQ)],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VDD], pins[GND])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(
            device,
            Engine::new(Bus {
                dq: model::WATCH_DQ,
            }),
            0,
        ))),
    }
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Ds18b20) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [DQ].map(|pin| (Ds18b20::PINS[pin], dev.pins[pin])),
        dev.pins[VDD],
        dev.pins[GND],
        &dev.input_threshold,
        true,
    )
}

/// The part's ratings on `VDD` and `DQ` over `GND` (Maxim DS18B20 Rev 042208, p. 19):
/// - `ratings.supply_min`: operating minimum `VDD` (`3.0 V`) -> `rating.supply_low`
/// - `ratings.supply_max`: operating maximum `VDD` (`5.5 V`) -> `rating.voltage` (operating)
/// - `ratings.supply_voltage`: absolute maximum on `VDD` and `DQ` over `GND` (`6.0 V`)
/// - `ratings.pin_margin`: absolute minimum on `VDD` and `DQ` below `GND` (`0.5 V`)
pub(crate) fn pin_ratings(dev: &Ds18b20) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|v| v.si.get());
    let margin = si(&ratings.pin_margin);
    let abs_max = si(&ratings.supply_voltage);
    let mut windows = Vec::new();
    if margin.is_some() || abs_max.is_some() {
        for pin in [VDD, DQ] {
            windows.push(PinWindow {
                pin: Ds18b20::PINS[pin],
                net: dev.pins[pin],
                below: margin,
                above: abs_max.map(Ceiling::Fixed),
            });
        }
    }
    let supply_mins = si(&ratings.supply_min)
        .map(|min| SupplyMin {
            pin: Ds18b20::PINS[VDD],
            net: dev.pins[VDD],
            gnd: dev.pins[GND],
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    let supply_max = si(&ratings.supply_max).map(|max| SupplyMax {
        pin: Ds18b20::PINS[VDD],
        net: dev.pins[VDD],
        gnd: dev.pins[GND],
        max,
        abs_max,
    });
    Some(PinRatings {
        outputs: vec![Ds18b20::PINS[DQ]],
        pin_current: None,
        supply_current: None,
        vcc: (Ds18b20::PINS[VDD], dev.pins[VDD]),
        gnd: (Ds18b20::PINS[GND], dev.pins[GND]),
        windows,
        supply_mins,
        supply_max,
    })
}

/// A DS18B20 1-Wire digital thermometer (`GND`, `DQ`, `VDD`). `DQ` is open drain into `GND`
/// through `low_resistance`, read against fixed `input_threshold` voltages over `GND`. It reads
/// the netlist's `world.temperature`, which `world` must declare. `serial` is the 48-bit ROM
/// serial number, derived deterministically from `Sha256(part_name)` when omitted.
#[derive(Clone, Debug, PartialEq)]
pub struct Ds18b20 {
    pub pins: [NetId; 3],
    /// Ohm.
    pub low_resistance: Value,
    /// Fixed volts over `GND`.
    pub input_threshold: Threshold,
    /// 48-bit ROM serial (`0..=2^48 - 1`).
    pub serial: u64,
    /// Optional supply, pin voltage and temperature ratings. `None` leaves the sensor unrated.
    pub ratings: Option<Ds18b20Ratings>,
}

/// A DS18B20's datasheet ratings (Maxim DS18B20 Rev 042208, p. 19).
#[derive(Clone, Debug, PartialEq)]
pub struct Ds18b20Ratings {
    /// Volt. Operating minimum `VDD` over `GND` (`3.0 V`).
    pub supply_min: Option<Value>,
    /// Volt. Operating maximum `VDD` over `GND` (`5.5 V`).
    pub supply_max: Option<Value>,
    /// Volt. Absolute maximum voltage on `VDD` and `DQ` over `GND` (`6.0 V`).
    pub supply_voltage: Option<Value>,
    /// Volt. Absolute minimum voltage on `VDD` and `DQ` below `GND` (`0.5 V`).
    pub pin_margin: Option<Value>,
    /// Operating temperature range the world's temperature is checked against.
    pub temperature: Option<TemperatureRange>,
}

impl Ds18b20 {
    pub const PINS: [&'static str; 3] = ["GND", "DQ", "VDD"];

    /// The operating temperature range, `None` when unrated.
    pub(crate) fn temperature(&self) -> Option<&TemperatureRange> {
        self.ratings.as_ref()?.temperature.as_ref()
    }

    /// The supply pin that powers the part, with its ground.
    pub(crate) fn supplies(&self) -> Vec<(NetId, NetId)> {
        vec![(self.pins[VDD], self.pins[GND])]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireDs18b20 {
    pub(crate) name: String,
    pins: PinMap,
    low_resistance: WireValue,
    input_threshold: WireVoltageThreshold,
    #[serde(default)]
    serial: Option<WireInt<u64>>,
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
    #[serde(default)]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    pin_margin: Option<WireValue>,
    #[serde(default)]
    temperature: Option<WireTemperatureRange>,
}

pub(crate) fn resolve_ds18b20(ctx: ParseCtx<'_>, wire: WireDs18b20) -> Option<Ds18b20> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        world,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Ds18b20::PINS, &wire.pins.0, nets, out);
    let low_resistance = resolve_value(
        part_ref,
        "low_resistance",
        "ohm",
        true,
        wire.low_resistance,
        out,
    );
    let input_threshold = resolve_voltage_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let serial = match wire.serial {
        None => Some(model::serial_from_name(name.as_str())),
        Some(value) => resolve_serial(part_ref, value, out),
    };
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => resolve_ratings(part_ref, wire, out).map(Some),
    };
    let mut declared = true;
    for &quantity in model::Ds18b20::WORLD {
        if world.schedule(quantity).is_none() {
            declared = false;
            out.push(Diagnostic::NetlistWorld {
                part: Some(part_ref.clone()),
                field: Cow::Borrowed("kind"),
                name: quantity.name().into(),
                rule: WorldRule::Undeclared,
            });
        }
    }
    let ds18b20 = Ds18b20 {
        pins: pins?,
        low_resistance: low_resistance?,
        input_threshold: input_threshold?,
        serial: serial?,
        ratings: ratings?,
    };
    declared.then_some(ds18b20)
}

fn resolve_serial(
    part: &crate::name::Ref,
    wire: WireInt<u64>,
    out: &mut Vec<Diagnostic>,
) -> Option<u64> {
    let mut ok = true;
    if wire.unit != "1" {
        out.push(Diagnostic::NetlistUnit {
            part: part.clone(),
            field: Cow::Borrowed("serial"),
            expected: "1",
            found: wire.unit,
        });
        ok = false;
    }
    if wire.value > model::SERIAL_MAX {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: Cow::Borrowed("serial"),
            value: wire.value as f64,
            rule: ValueRule::Serial,
        });
        ok = false;
    }
    ok.then_some(wire.value)
}

fn resolve_ratings(
    part: &crate::name::Ref,
    wire: WireRatings,
    out: &mut Vec<Diagnostic>,
) -> Option<Ds18b20Ratings> {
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
    let supply_voltage = resolve_limit(
        part,
        "ratings.supply_voltage",
        "V",
        wire.supply_voltage,
        out,
    );
    let pin_margin = resolve_limit(part, "ratings.pin_margin", "V", wire.pin_margin, out);
    let temperature = resolve_temperature_range(part, wire.temperature, out);
    Some(Ds18b20Ratings {
        supply_min: supply_min?,
        supply_max: supply_max?,
        supply_voltage: supply_voltage?,
        pin_margin: pin_margin?,
        temperature: temperature?,
    })
}
