//! The `mpu6050` motion sensor part. [`model`] is the device: the register file and the
//! scaling. This file is its netlist struct, its JSON wire type, its live inputs and the
//! electrical side. `SDA` is open drain. `SCL` and `AD0` are inputs. The host's I2C engine runs
//! the bus. `AD0` low is address 0x68 and `AD0` high is 0x69.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields};

use super::{InputKind, InputSpec, LiveInputs, Row, resolve_live_input};
use crate::active::i2c::{Bus, Engine};
use crate::active::native::Native;
use crate::active::{Chip, Core, Output, Stage};
use crate::diagnostic::{Diagnostic, WorldRule};
use crate::finite::Finite;
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::temperature::{WireTemperatureRange, resolve_temperature_range};
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins, resolve_value};
use crate::netlist::{NetId, PartId, Schedule, TemperatureRange, Threshold, Value};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const VDD: usize = 0;
const VLOGIC: usize = 1;
const GND: usize = 2;
const SCL: usize = 3;
const SDA: usize = 4;
const AD0: usize = 5;

/// `AD0` selects the address bit. A supply below its minimum holds the bus as in reset, so the
/// part releases SDA the moment it loses power.
const BUS: Bus = Bus {
    address: model::ADDRESS,
    scl: model::WATCH_SCL,
    sda: model::WATCH_SDA,
    reset: None,
    address_high: Some(model::WATCH_AD0),
    power: &[model::WATCH_VDD_MIN, model::WATCH_VLOGIC_MIN],
};

/// `SDA` can pull to `GND`.
pub(crate) const DC_PATHS: [(usize, usize); 1] = [(SDA, GND)];

/// One accelerometer axis in g, over the widest full-scale range, ±16 g (PS-MPU-6000A-00 Rev 3.4
/// §6.2).
const fn accel(name: &'static str, initial: &'static str, events: &'static str) -> InputSpec {
    InputSpec {
        name,
        initial_field: initial,
        events_field: events,
        unit: "g",
        kind: InputKind::Range {
            min: Some(-16.0),
            max: Some(16.0),
        },
    }
}

/// One gyroscope axis in degrees per second, over the widest full-scale range, ±2000 °/s
/// (PS-MPU-6000A-00 Rev 3.4 §6.1).
const fn gyro(name: &'static str, initial: &'static str, events: &'static str) -> InputSpec {
    InputSpec {
        name,
        initial_field: initial,
        events_field: events,
        unit: "deg/s",
        kind: InputKind::Range {
            min: Some(-2000.0),
            max: Some(2000.0),
        },
    }
}

pub(crate) const INPUTS: [InputSpec; 6] = [
    accel("accel_x", "accel_x.initial", "accel_x.events"),
    accel("accel_y", "accel_y.initial", "accel_y.events"),
    accel("accel_z", "accel_z.initial", "accel_z.events"),
    gyro("gyro_x", "gyro_x.initial", "gyro_x.events"),
    gyro("gyro_y", "gyro_y.initial", "gyro_y.events"),
    gyro("gyro_z", "gyro_z.initial", "gyro_z.events"),
];

/// Each input's value when the netlist gives none: level and still, 1 g up the Z axis.
const DEFAULTS: [f64; 6] = [0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// No events. Six live inputs, and the world's temperature.
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::Mpu6050::INPUTS);

pub(crate) fn chip(part: PartId, dev: &Mpu6050) -> Chip {
    let pins = dev.pins;
    let low = Stage {
        drop: 0.0,
        resistance: dev.low_resistance.si.get(),
    };
    let against = |pin: usize, fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[pin]), 1.0),
            (Node::from(pins[VLOGIC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let watch = |pin: usize| Watch {
        rise: against(pin, dev.input_threshold.rise()),
        fall: against(pin, dev.input_threshold.fall()),
        gate: None,
        guaranteed: Guaranteed::of(&dev.input_threshold, pins[pin], |low, high| {
            (against(pin, high), against(pin, low))
        }),
    };
    let mut signals = [
        (Mpu6050::PINS[SCL], model::WATCH_SCL),
        (Mpu6050::PINS[SDA], model::WATCH_SDA),
        (Mpu6050::PINS[AD0], model::WATCH_AD0),
    ];
    signals.sort_unstable();
    // At or above `limit` over GND, the minimum included by a microvolt. The comparator is true
    // strictly above 0.
    let above = |pin: usize, limit: f64| {
        Watch::comparator(Signal {
            terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[GND]), -1.0)],
            offset: limit - 1e-6,
        })
    };
    let watches = vec![
        watch(SCL),
        watch(SDA),
        watch(AD0),
        above(VDD, model::VDD_MIN_V),
        above(VLOGIC, model::VLOGIC_MIN_V),
    ];
    Chip {
        part: Some(part),
        outputs: vec![Output {
            pin: pins[SDA],
            vcc: pins[VLOGIC],
            gnd: pins[GND],
            high: low,
            low,
            pull_up: None,
            pull_down: None,
            strong_pull_up: None,
            leakage: None,
        }],
        watches,
        signals: signals.to_vec(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VDD], pins[GND])),
        takes: crate::active::Takes::default(),
        core: Core::Device(Box::new(Native::new(
            model::Mpu6050::new(&Fields::NONE).expect("an mpu6050 takes no params"),
            Engine::new(BUS),
            model::OUTPUTS,
        ))),
    }
}

/// An MPU-6050 six-axis motion sensor, an active chip with no clock of its own. It is an I2C
/// target at 0x68 when `AD0` is low and at 0x69 when `AD0` is high. `SDA` is open drain into
/// `GND` through `low_resistance`. `SCL`, `SDA` and `AD0` read through `input_threshold`,
/// fractions of `VLOGIC`. It answers while `VDD` and `VLOGIC` are at or above their minimums,
/// and below them it is off and draws nothing. It reads the netlist's `temperature` and its six
/// live inputs, `accel_x`, `accel_y` and `accel_z` in g and `gyro_x`, `gyro_y` and `gyro_z` in
/// degrees per second. `VDD` draws the typical current of its mode.
#[derive(Clone, Debug, PartialEq)]
pub struct Mpu6050 {
    pub pins: [NetId; 6],
    /// Ohm.
    pub low_resistance: Value,
    pub input_threshold: Threshold,
    pub inputs: LiveInputs,
    pub ratings: Mpu6050Ratings,
}

impl Mpu6050 {
    pub const PINS: [&'static str; 6] = ["VDD", "VLOGIC", "GND", "SCL", "SDA", "AD0"];

    /// The supply pins that power the part, `VDD` and `VLOGIC`, each with its ground.
    pub(crate) fn supplies(&self) -> Vec<(NetId, NetId)> {
        vec![
            (self.pins[VDD], self.pins[GND]),
            (self.pins[VLOGIC], self.pins[GND]),
        ]
    }
}

/// The product specification's absolute maximums and operating ranges. `supply_voltage` is the
/// ceiling on `VDD` over `GND`. `pin_margin` is how far a pin may sit below `GND`, and `VLOGIC`,
/// `SCL`, `SDA` and `AD0` above `VDD`. `supply_min` and `io_supply_min` are the operating
/// minimums on `VDD` and `VLOGIC`, and `supply_max` the operating maximum on `VDD`.
#[derive(Clone, Debug, PartialEq)]
pub struct Mpu6050Ratings {
    /// Volt, greater than 0.
    pub supply_voltage: Value,
    /// Volt, greater than 0.
    pub pin_margin: Value,
    /// Volt, greater than 0.
    pub supply_min: Option<Value>,
    /// Volt, greater than 0.
    pub io_supply_min: Option<Value>,
    /// Volt, greater than 0.
    pub supply_max: Option<Value>,
    /// The operating temperature range the world's temperature is checked against.
    pub temperature: Option<TemperatureRange>,
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Mpu6050) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [SCL, SDA, AD0].map(|pin| (Mpu6050::PINS[pin], dev.pins[pin])),
        dev.pins[VLOGIC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    )
}

/// `VDD` uses `supply_voltage` over `GND`. `VLOGIC`, `SCL`, `SDA` and `AD0` use `pin_margin`
/// over `VDD`. Every pin but `GND` also uses `pin_margin` below `GND`.
pub(crate) fn pin_ratings(dev: &Mpu6050) -> Option<PinRatings> {
    let margin = dev.ratings.pin_margin.si.get();
    let supply = dev.ratings.supply_voltage.si.get();
    let window = |pin: usize, above: Ceiling| PinWindow {
        pin: Mpu6050::PINS[pin],
        net: dev.pins[pin],
        below: Some(margin),
        above: Some(above),
    };
    let mut windows = vec![window(VDD, Ceiling::Fixed(supply))];
    for pin in [VLOGIC, SCL, SDA, AD0] {
        windows.push(window(pin, Ceiling::OverSupply(margin)));
    }
    let mut supply_mins = Vec::new();
    for (pin, min) in [
        (VDD, &dev.ratings.supply_min),
        (VLOGIC, &dev.ratings.io_supply_min),
    ] {
        if let Some(min) = min {
            supply_mins.push(SupplyMin {
                pin: Mpu6050::PINS[pin],
                net: dev.pins[pin],
                gnd: dev.pins[GND],
                min: min.si.get(),
                clock_hz: None,
            });
        }
    }
    let supply_max = dev.ratings.supply_max.as_ref().map(|max| SupplyMax {
        pin: Mpu6050::PINS[VDD],
        net: dev.pins[VDD],
        gnd: dev.pins[GND],
        max: max.si.get(),
        abs_max: Some(supply),
    });
    Some(PinRatings {
        outputs: vec![Mpu6050::PINS[SDA]],
        pin_current: None,
        supply_current: None,
        vcc: (Mpu6050::PINS[VDD], dev.pins[VDD]),
        gnd: (Mpu6050::PINS[GND], dev.pins[GND]),
        windows,
        supply_mins,
        supply_max,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireMpu6050 {
    pub(crate) name: String,
    pins: PinMap,
    low_resistance: WireValue,
    input_threshold: WireThreshold,
    #[serde(default)]
    accel_x: Option<WirePosition>,
    #[serde(default)]
    accel_y: Option<WirePosition>,
    #[serde(default)]
    accel_z: Option<WirePosition>,
    #[serde(default)]
    gyro_x: Option<WirePosition>,
    #[serde(default)]
    gyro_y: Option<WirePosition>,
    #[serde(default)]
    gyro_z: Option<WirePosition>,
    ratings: WireRatings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    supply_voltage: WireValue,
    pin_margin: WireValue,
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    io_supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
    #[serde(default)]
    temperature: Option<WireTemperatureRange>,
}

pub(crate) fn resolve_mpu6050(ctx: ParseCtx<'_>, wire: WireMpu6050) -> Option<Mpu6050> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        world,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Mpu6050::PINS, &wire.pins.0, nets, out);
    let low_resistance = resolve_value(
        part_ref,
        "low_resistance",
        "ohm",
        true,
        wire.low_resistance,
        out,
    );
    let input_threshold = resolve_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let wires = [
        wire.accel_x,
        wire.accel_y,
        wire.accel_z,
        wire.gyro_x,
        wire.gyro_y,
        wire.gyro_z,
    ];
    let mut schedules = Vec::with_capacity(INPUTS.len());
    let mut inputs_ok = true;
    for ((spec, wire), default) in INPUTS.iter().zip(wires).zip(DEFAULTS) {
        let schedule = match wire {
            Some(wire) => resolve_live_input(part_ref, spec, wire, out),
            None => Some(Schedule {
                initial: Value {
                    si: Finite::new(default).expect("a finite default"),
                },
                events: Vec::new(),
            }),
        };
        match schedule {
            Some(schedule) => schedules.push(schedule),
            None => inputs_ok = false,
        }
    }
    let WireRatings {
        supply_voltage,
        pin_margin,
        supply_min,
        io_supply_min,
        supply_max,
        temperature,
    } = wire.ratings;
    let supply_voltage = resolve_value(
        part_ref,
        "ratings.supply_voltage",
        "V",
        true,
        supply_voltage,
        out,
    );
    let pin_margin = resolve_value(part_ref, "ratings.pin_margin", "V", true, pin_margin, out);
    let supply_min = resolve_limit(part_ref, "ratings.supply_min", "V", supply_min, out);
    let io_supply_min = resolve_limit(part_ref, "ratings.io_supply_min", "V", io_supply_min, out);
    let supply_max = resolve_limit(part_ref, "ratings.supply_max", "V", supply_max, out);
    let temperature = resolve_temperature_range(part_ref, temperature, out);
    let mut declared = true;
    for &quantity in model::Mpu6050::WORLD {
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
    let mpu6050 = Mpu6050 {
        pins: pins?,
        low_resistance: low_resistance?,
        input_threshold: input_threshold?,
        inputs: LiveInputs::new(schedules),
        ratings: Mpu6050Ratings {
            supply_voltage: supply_voltage?,
            pin_margin: pin_margin?,
            supply_min: supply_min?,
            io_supply_min: io_supply_min?,
            supply_max: supply_max?,
            temperature: temperature?,
        },
    };
    (declared && inputs_ok).then_some(mpu6050)
}
