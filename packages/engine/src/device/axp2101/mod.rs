//! The `axp2101` power chip part. [`model`] is the device: the registers, the power key, the ADC
//! and the charger. This file is its netlist struct, its JSON wire type, its live input and the
//! electrical side. `VBUS` or `BAT` feeds `VSYS` through a switch, `VSYS` feeds `DCDC1` and `ALDO1`
//! through one each, and a linear regulator behind each of those sets the rail's voltage. The
//! charger's current runs from `VBUS` into `BAT`.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::{InputKind, InputSpec, LiveInputs, Row, resolve_live_input};
use crate::active::i2c::{Bus, Engine};
use crate::active::native::Native;
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, ValueRule, WorldRule};
use crate::mna::Node;
use crate::name::Ref;
use crate::netlist::json::temperature::{WireTemperatureRange, resolve_temperature_range};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::json::{
    ParseCtx, PinMap, WireValue, resolve_limit, resolve_pins, resolve_value,
};
use crate::netlist::{NetId, PartId, TemperatureRange, Value};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMax};
use crate::watch::{Signal, Watch};
use model::RAILS;

pub(crate) const VBUS: usize = 0;
pub(crate) const BAT: usize = 1;
pub(crate) const VSYS: usize = 2;
const GND: usize = 3;
pub(crate) const DCDC1: usize = 4;
pub(crate) const ALDO1: usize = 5;
const SCK: usize = 6;
const SDA: usize = 7;
const IRQ: usize = 8;
const PWROK: usize = 9;
const PWRON: usize = 10;

/// Ohm, of the switch into a rail's regulator, and to `GND` while the rail is off. Estimates.
const RAIL_OHM: f64 = 0.01;
/// Ohm, of that switch while the rail comes on softly. An estimate.
const RAIL_SOFT_OHM: f64 = 10.0;
const RAIL_OFF_OHM: f64 = 100.0;
/// Ohm, from `PWRON` to `VSYS`. The Sheet's Table 4-1 has it to `VINT`, which has no pin.
const PWRON_OHM: f64 = 100_000.0;

/// Ohm, from `VSYS` to `GND`: the 40 uA the chip takes from a 4 V battery with its rails off (Table
/// 5-5). The Sheet does not give what it takes with them on.
const OWN_OHM: f64 = 100_000.0;

const BUS: Bus = Bus {
    address: model::ADDRESS,
    scl: model::WATCH_SCL,
    sda: model::WATCH_SDA,
    reset: None,
    address_high: None,
    power: &[model::WATCH_VSYS],
};

pub(crate) const DC_PATHS: [(usize, usize); 11] = [
    (VSYS, GND),
    (VSYS, VBUS),
    (VSYS, BAT),
    (DCDC1, VSYS),
    (DCDC1, GND),
    (ALDO1, VSYS),
    (ALDO1, GND),
    (SDA, GND),
    (IRQ, GND),
    (PWROK, GND),
    (PWRON, VSYS),
];

/// The pins a supply's current leaves and enters the chip at, on its way to a rail.
pub(crate) const FEEDS: [(usize, usize); 4] =
    [(VSYS, VBUS), (VSYS, BAT), (DCDC1, VSYS), (ALDO1, VSYS)];

/// `battery_charge`: how full the battery is.
const BATTERY_CHARGE: InputSpec = InputSpec {
    name: "battery_charge",
    initial_field: "battery_charge.initial",
    events_field: "battery_charge.events",
    unit: "1",
    kind: InputKind::Range {
        min: Some(0.0),
        max: Some(1.0),
    },
};

const INPUTS: [InputSpec; 1] = [BATTERY_CHARGE];

/// No events. One live input, and the world's temperature.
pub(crate) const ROW: Row = Row::with_inputs(&[], &INPUTS);

const _: () = ROW.check_inputs(model::Axp2101::INPUTS);

pub(crate) fn chip(part: PartId, dev: &Axp2101) -> Chip {
    let pins = dev.pins;
    let on = (dev.rails.iter().enumerate()).fold(0, |on, (k, rail)| on | i64::from(rail.on) << k);
    let mut params = vec![("on", FieldValue::Int(on))];
    params.extend(
        (RAILS.iter().zip(&dev.rails))
            .map(|(rail, start)| (rail.name, FieldValue::Int(start.millivolts))),
    );
    let device = model::Axp2101::new(&Fields::new(&params)).expect("parse checks the rails");
    let ohm = |value: &Value| value.si.get();
    let output = |pin: usize, vcc: usize, high: f64, low: f64| {
        let stage = |resistance| Stage {
            drop: 0.0,
            resistance,
        };
        Output {
            pin: pins[pin],
            vcc: pins[vcc],
            gnd: pins[GND],
            high: stage(high),
            low: stage(low),
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }
    };
    let low = ohm(&dev.low_resistance);
    let open_drain = |pin| output(pin, VSYS, low, low);
    let feed = |from, resistance: &Value| output(VSYS, from, ohm(resistance), ohm(resistance));
    let rail = |pin| Output {
        pull_up: Some(RAIL_SOFT_OHM),
        ..output(pin, VSYS, RAIL_OHM, RAIL_OFF_OHM)
    };
    let volts = |pin: usize| Signal {
        terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset: 0.0,
    };
    let over = |pin: usize, [rise, fall]: [f64; 2]| {
        let at = |level: f64| Signal {
            offset: level,
            ..volts(pin)
        };
        Watch {
            rise: at(rise),
            fall: at(fall),
            gate: None,
            guaranteed: None,
        }
    };
    Chip {
        part: Some(part),
        // `SDA`, then the device's outputs in their order.
        outputs: vec![
            open_drain(SDA),
            feed(VBUS, &dev.vbus_resistance),
            feed(BAT, &dev.battery_resistance),
            rail(DCDC1),
            rail(ALDO1),
            Output {
                pull_up: Some(PWRON_OHM),
                ..open_drain(PWRON)
            },
            open_drain(IRQ),
            open_drain(PWROK),
            output(VSYS, VSYS, OWN_OHM, OWN_OHM),
        ],
        watches: vec![
            over(SCK, model::LOGIC_V),
            over(SDA, model::LOGIC_V),
            over(VSYS, model::VSYS_V),
            over(VBUS, model::VBUS_V),
            over(BAT, model::BAT_V),
            over(PWRON, model::LOGIC_V),
        ],
        signals: vec![
            ("PWRON", model::WATCH_PWRON),
            ("SCK", model::WATCH_SCL),
            ("SDA", model::WATCH_SDA),
        ],
        samples: [BAT, VBUS, VSYS].map(volts).to_vec(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VBUS], pins[BAT])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(
            device,
            Engine::new(BUS),
            model::OUTPUTS,
        ))),
    }
}

/// Every pin but `GND` over `GND`.
pub(crate) fn pin_ratings(dev: &Axp2101) -> Option<PinRatings> {
    let pins = dev.pins;
    let names = &Axp2101::PINS;
    let ratings = &dev.ratings;
    let window = |pin: usize| PinWindow {
        pin: names[pin],
        net: pins[pin],
        below: Some(ratings.below_ground.si.get()),
        above: Some(Ceiling::Fixed(if pin == VBUS {
            ratings.vbus_voltage.si.get()
        } else {
            ratings.pin_voltage.si.get()
        })),
    };
    Some(PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc: (names[VBUS], pins[VBUS]),
        gnd: (names[GND], pins[GND]),
        windows: (0..names.len())
            .filter(|&pin| pin != GND)
            .map(window)
            .collect(),
        supply_mins: Vec::new(),
        supply_max: ratings.vbus_max.as_ref().map(|max| SupplyMax {
            pin: names[VBUS],
            net: pins[VBUS],
            gnd: pins[GND],
            max: max.si.get(),
            abs_max: Some(ratings.vbus_voltage.si.get()),
        }),
    })
}

/// An X-Powers AXP2101 power chip, an I2C target at 0x34. `VBUS`, or `BAT` with no supply on
/// `VBUS`, feeds `VSYS`. `DCDC1` and `ALDO1` are `VSYS` while their rail is on, each for a linear
/// regulator of the board that sets the rail's voltage. `PWRON` is the power key's, `IRQ` and
/// `PWROK` are open drain. It charges the battery on `BAT` from `VBUS`.
#[derive(Clone, Debug, PartialEq)]
pub struct Axp2101 {
    pub pins: [NetId; 11],
    /// Each rail as the chip starts, in the order of the chip's registers.
    pub rails: [RailStart; 14],
    /// Ohm, of the low side of `SDA`, `IRQ` and `PWROK`.
    pub low_resistance: Value,
    /// Ohm, from `VBUS` to `VSYS`.
    pub vbus_resistance: Value,
    /// Ohm, from `BAT` to `VSYS`.
    pub battery_resistance: Value,
    pub inputs: LiveInputs,
    pub ratings: Axp2101Ratings,
}

/// What a rail does as the chip starts, which its maker burns in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RailStart {
    pub millivolts: i64,
    pub on: bool,
}

/// The absolute maximums and the operating range of `VBUS`.
#[derive(Clone, Debug, PartialEq)]
pub struct Axp2101Ratings {
    /// Volt, the most on `VBUS` over `GND`.
    pub vbus_voltage: Value,
    /// Volt, the most on every other pin over `GND`.
    pub pin_voltage: Value,
    /// Volt, the most any pin sits below `GND`.
    pub below_ground: Value,
    /// Volt, the most operating `VBUS`.
    pub vbus_max: Option<Value>,
    pub temperature: Option<TemperatureRange>,
}

impl Axp2101 {
    pub const PINS: [&'static str; 11] = [
        "VBUS", "BAT", "VSYS", "GND", "DCDC1", "ALDO1", "SCK", "SDA", "IRQ", "PWROK", "PWRON",
    ];

    pub(crate) fn supplies(&self) -> Vec<(NetId, NetId)> {
        vec![(self.pins[VSYS], self.pins[GND])]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireAxp2101 {
    pub(crate) name: String,
    pins: PinMap,
    rails: WireRails,
    battery_charge: WirePosition,
    low_resistance: WireValue,
    vbus_resistance: WireValue,
    battery_resistance: WireValue,
    ratings: WireRatings,
}

/// The two rails with a pin are required. A rail left out is off, at its lowest voltage.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "UPPERCASE")]
struct WireRails {
    dcdc1: WireRail,
    #[serde(default)]
    dcdc2: Option<WireRail>,
    #[serde(default)]
    dcdc3: Option<WireRail>,
    #[serde(default)]
    dcdc4: Option<WireRail>,
    #[serde(default)]
    dcdc5: Option<WireRail>,
    aldo1: WireRail,
    #[serde(default)]
    aldo2: Option<WireRail>,
    #[serde(default)]
    aldo3: Option<WireRail>,
    #[serde(default)]
    aldo4: Option<WireRail>,
    #[serde(default)]
    bldo1: Option<WireRail>,
    #[serde(default)]
    bldo2: Option<WireRail>,
    #[serde(default)]
    cpusldo: Option<WireRail>,
    #[serde(default)]
    dldo1: Option<WireRail>,
    #[serde(default)]
    dldo2: Option<WireRail>,
}

impl WireRails {
    /// In the order of [`RAILS`].
    fn in_order(self) -> [Option<WireRail>; 14] {
        [
            Some(self.dcdc1),
            self.dcdc2,
            self.dcdc3,
            self.dcdc4,
            self.dcdc5,
            Some(self.aldo1),
            self.aldo2,
            self.aldo3,
            self.aldo4,
            self.bldo1,
            self.bldo2,
            self.cpusldo,
            self.dldo1,
            self.dldo2,
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRail {
    voltage: WireValue,
    on: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    vbus_voltage: WireValue,
    pin_voltage: WireValue,
    below_ground: WireValue,
    #[serde(default)]
    vbus_max: Option<WireValue>,
    #[serde(default)]
    temperature: Option<WireTemperatureRange>,
}

/// A rail's start, or `None` once `out` says why its voltage is none of `rail`'s.
fn resolve_rail(
    part: &Ref,
    rail: &model::Rail,
    wire: Option<WireRail>,
    out: &mut Vec<Diagnostic>,
) -> Option<RailStart> {
    let Some(wire) = wire else {
        return Some(RailStart {
            millivolts: rail.lowest(),
            on: false,
        });
    };
    let field = format!("rails.{}.voltage", rail.name);
    let value = wire.voltage.value;
    let volts = resolve_value(part, field.clone(), "V", true, wire.voltage, out)?;
    let millivolts = (volts.si.get() * 1000.0).round();
    let exact = (volts.si.get() * 1000.0 - millivolts).abs() < 1e-6;
    if !exact || rail.code(millivolts as i64).is_none() {
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: field.into(),
            value: value.get(),
            rule: ValueRule::Step,
        });
        return None;
    }
    Some(RailStart {
        millivolts: millivolts as i64,
        on: wire.on,
    })
}

pub(crate) fn resolve_axp2101(ctx: ParseCtx<'_>, wire: WireAxp2101) -> Option<Axp2101> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        world,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Axp2101::PINS, &wire.pins.0, nets, out);
    let mut rails = [None; 14];
    for ((start, wire), rail) in rails.iter_mut().zip(wire.rails.in_order()).zip(&RAILS) {
        *start = resolve_rail(part_ref, rail, wire, out);
    }
    let battery_charge = resolve_live_input(part_ref, &BATTERY_CHARGE, wire.battery_charge, out);
    let mut positive =
        |field: &'static str, unit, value| resolve_value(part_ref, field, unit, true, value, out);
    let low_resistance = positive("low_resistance", "ohm", wire.low_resistance);
    let vbus_resistance = positive("vbus_resistance", "ohm", wire.vbus_resistance);
    let battery_resistance = positive("battery_resistance", "ohm", wire.battery_resistance);
    let ratings = wire.ratings;
    let vbus_voltage = positive("ratings.vbus_voltage", "V", ratings.vbus_voltage);
    let pin_voltage = positive("ratings.pin_voltage", "V", ratings.pin_voltage);
    let below_ground = positive("ratings.below_ground", "V", ratings.below_ground);
    let vbus_max = resolve_limit(part_ref, "ratings.vbus_max", "V", ratings.vbus_max, out);
    let temperature = resolve_temperature_range(part_ref, ratings.temperature, out);
    let mut declared = true;
    for &quantity in model::Axp2101::WORLD {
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
    let rails = rails.into_iter().collect::<Option<Vec<_>>>();
    let dev = Axp2101 {
        pins: pins?,
        rails: rails?.try_into().expect("a start for each rail"),
        low_resistance: low_resistance?,
        vbus_resistance: vbus_resistance?,
        battery_resistance: battery_resistance?,
        inputs: LiveInputs::new(vec![battery_charge?]),
        ratings: Axp2101Ratings {
            vbus_voltage: vbus_voltage?,
            pin_voltage: pin_voltage?,
            below_ground: below_ground?,
            vbus_max: vbus_max?,
            temperature: temperature?,
        },
    };
    declared.then_some(dev)
}
