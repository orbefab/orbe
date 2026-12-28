//! The `dht22` temperature and humidity sensor part. [`model`] is the device: the measurement
//! and the reply. This file is its netlist struct, its JSON wire type, its row in the device
//! table, and the electrical side: `DATA` is an open drain the host's pulse engine pulls low
//! for each low of a reply, and the line rises on the circuit's own pull-up between them.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::borrow::Cow;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::Row;
use crate::active::native::Native;
use crate::active::pulse::Pulse;
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, WorldRule};
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::temperature::{WireTemperatureRange, resolve_temperature_range};
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins, resolve_value};
use crate::netlist::{NetId, PartId, TemperatureRange, Threshold, Value};
use crate::ratings::{PinRatings, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const VCC: usize = 0;
const DATA: usize = 1;
const GND: usize = 2;

/// The pin pairs it joins at DC, for `net.floating`: `DATA` can pull to `GND`.
pub(crate) const DC_PATHS: [(usize, usize); 1] = [(DATA, GND)];

/// No events. The sensor reads the world.
pub(crate) const ROW: Row = Row::new(&[]);

pub(crate) fn chip(part: PartId, dev: &Dht22) -> Chip {
    let pins = dev.pins;
    let drain = Stage {
        drop: 0.0,
        resistance: dev.low_resistance.si.get(),
    };
    let against = |fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[DATA]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    Chip {
        part: Some(part),
        outputs: vec![Output {
            pin: pins[DATA],
            vcc: pins[VCC],
            gnd: pins[GND],
            high: drain,
            low: drain,
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }],
        watches: vec![
            Watch {
                rise: against(dev.input_threshold.rise()),
                fall: against(dev.input_threshold.fall()),
                gate: None,
                guaranteed: Guaranteed::of(&dev.input_threshold, pins[DATA], |low, high| {
                    (against(high), against(low))
                }),
            },
            Watch::supply(
                pins[VCC],
                pins[GND],
                model::START_SUPPLY_V,
                model::RELEASE_SUPPLY_V,
            ),
        ],
        signals: vec![(Dht22::PINS[DATA], model::WATCH_DATA)],
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(
            model::Dht22::new(&Fields::new(&[(
                "dht11",
                FieldValue::Bool(dev.sensor == Sensor::Dht11),
            )]))
            .expect("a dht22 takes any params"),
            Pulse::new().with_supply(model::WATCH_SUPPLY),
            0,
        ))),
    }
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Dht22) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [DATA].map(|pin| (Dht22::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    )
}

/// The part's minimum operating supply voltage on `VCC` over `GND`, `None` when unrated.
pub(crate) fn pin_ratings(dev: &Dht22) -> Option<PinRatings> {
    let min = dev.ratings.as_ref()?.supply_min.as_ref()?.si.get();
    Some(PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc: (Dht22::PINS[VCC], dev.pins[VCC]),
        gnd: (Dht22::PINS[GND], dev.pins[GND]),
        windows: Vec::new(),
        supply_mins: vec![SupplyMin {
            pin: Dht22::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            min,
            clock_hz: None,
        }],
        supply_max: None,
    })
}

/// A DHT22 (AM2302) temperature and humidity sensor, an active chip with no clock of its own.
/// `DATA` is open drain into `GND` through `low_resistance`, and the part reads it through
/// `input_threshold`, fractions of its supply. It reads the netlist's `temperature` and
/// `humidity`, which the netlist's `world` must declare.
#[derive(Clone, Debug, PartialEq)]
pub struct Dht22 {
    pub pins: [NetId; 3],
    pub sensor: Sensor,
    /// Ohm.
    pub low_resistance: Value,
    pub input_threshold: Threshold,
    /// Optional supply and temperature ratings. `None` leaves the sensor unrated.
    pub ratings: Option<Dht22Ratings>,
}

/// Which sensor of the family the part is. A DHT11 has its own times, bytes, range and currents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensor {
    #[default]
    Dht22,
    Dht11,
}

/// A DHT22's ratings.
#[derive(Clone, Debug, PartialEq)]
pub struct Dht22Ratings {
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
    /// The operating temperature range the world's temperature is checked against.
    pub temperature: Option<TemperatureRange>,
}

impl Dht22 {
    pub const PINS: [&'static str; 3] = ["VCC", "DATA", "GND"];

    /// The operating temperature range, `None` when unrated.
    pub(crate) fn temperature(&self) -> Option<&TemperatureRange> {
        self.ratings.as_ref()?.temperature.as_ref()
    }

    /// The supply pin that powers the part, with its ground.
    pub(crate) fn supplies(&self) -> Vec<(NetId, NetId)> {
        vec![(self.pins[VCC], self.pins[GND])]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireDht22 {
    pub(crate) name: String,
    pins: PinMap,
    #[serde(default)]
    sensor: Sensor,
    low_resistance: WireValue,
    input_threshold: WireThreshold,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    temperature: Option<WireTemperatureRange>,
}

pub(crate) fn resolve_dht22(ctx: ParseCtx<'_>, wire: WireDht22) -> Option<Dht22> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        world,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Dht22::PINS, &wire.pins.0, nets, out);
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
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => {
            let supply_min =
                resolve_limit(part_ref, "ratings.supply_min", "V", wire.supply_min, out);
            let temperature = resolve_temperature_range(part_ref, wire.temperature, out);
            Some(Some(Dht22Ratings {
                supply_min: supply_min?,
                temperature: temperature?,
            }))
        }
    };
    let mut declared = true;
    for &quantity in model::Dht22::WORLD {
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
    let dht22 = Dht22 {
        pins: pins?,
        sensor: wire.sensor,
        low_resistance: low_resistance?,
        input_threshold: input_threshold?,
        ratings: ratings?,
    };
    declared.then_some(dht22)
}
