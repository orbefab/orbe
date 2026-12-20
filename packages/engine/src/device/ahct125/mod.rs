//! The `ahct125` quad buffer with 3-state outputs and TTL inputs. [`model`] is the device: four
//! buffers, each with its own output enable. This file is its netlist struct, its JSON wire type,
//! its row in the device table, and the electrical side. `Y1` to `Y4` are push-pull from `VCC`
//! and into `GND`, and the inputs switch at fixed volts over `GND`.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::Row;
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage};
use crate::diagnostic::Diagnostic;
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireVoltageThreshold, resolve_voltage_threshold};
use crate::netlist::json::{
    PinMap, WireInt, WireRating, WireValue, resolve_int, resolve_limit, resolve_pins,
    resolve_rating,
};
use crate::netlist::{IntValue, NetId, PartId, Rating, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage_at};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const OE1: usize = 0;
const A1: usize = 1;
const Y1: usize = 2;
const OE2: usize = 3;
const A2: usize = 4;
const Y2: usize = 5;
const GND: usize = 6;
const Y3: usize = 7;
const A3: usize = 8;
const OE3: usize = 9;
const Y4: usize = 10;
const A4: usize = 11;
const OE4: usize = 12;
const VCC: usize = 13;

/// `Y1` to `Y4`, the order [`model::Ahct125`] drives.
const OUTPUT_PINS: [usize; model::OUTPUTS] = [Y1, Y2, Y3, Y4];
/// `A1` to `A4`, then `OE1` to `OE4`, the order of [`model::WATCH_A`] and [`model::WATCH_OE`].
const WATCHED: [usize; 8] = [A1, A2, A3, A4, OE1, OE2, OE3, OE4];

/// Each output can drive either rail.
pub(crate) const DC_PATHS: [(usize, usize); 8] = [
    (Y1, VCC),
    (Y1, GND),
    (Y2, VCC),
    (Y2, GND),
    (Y3, VCC),
    (Y3, GND),
    (Y4, VCC),
    (Y4, GND),
];

/// Margin inside a threshold so a level exactly at it reads as at it, and 1-ULP solver rounding
/// does not move it across.
const BOUND_INSIDE_V: f64 = 1e-6;

/// The rising and falling switch points, in volts over `GND`, of an input that reads high above
/// `high` and low at or below `low`: `high` held just inside, and `low` never above it.
fn switch_volts(low: f64, high: f64) -> (f64, f64) {
    let rise = high - BOUND_INSIDE_V.min(0.25 * high);
    (rise, low.min(rise))
}

/// No events. The pins are the inputs.
pub(crate) const ROW: Row = Row::new(&[]);

pub(crate) fn chip(part: PartId, dev: &Ahct125) -> Chip {
    let pins = dev.pins;
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let outputs = OUTPUT_PINS
        .iter()
        .map(|&index| Output {
            pin: pins[index],
            vcc: pins[VCC],
            gnd: pins[GND],
            high: stage(&dev.output.high_drop, &dev.output.high_resistance),
            low: stage(&dev.output.low_drop, &dev.output.low_resistance),
            pull_up: None,
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        })
        .collect();
    let above_gnd = |pin: usize, volts: f64| Signal {
        terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset: volts,
    };
    let threshold = &dev.input_threshold;
    let (rise_v, fall_v) = switch_volts(threshold.fall(), threshold.rise());
    let mut watches: Vec<Watch> = WATCHED
        .into_iter()
        .map(|pin| Watch {
            rise: above_gnd(pin, rise_v),
            fall: above_gnd(pin, fall_v),
            gate: None,
            guaranteed: Guaranteed::of(threshold, pins[pin], |low, high| {
                let (rise, fall) = switch_volts(low, high);
                (above_gnd(pin, rise), above_gnd(pin, fall))
            }),
        })
        .collect();
    // High once the supply rises to the level the part drives from, low once it falls below the
    // release supply: the band in which the host keeps the outputs on.
    watches.push(Watch {
        rise: above_gnd(VCC, model::MIN_VCC_V - BOUND_INSIDE_V),
        fall: above_gnd(VCC, model::RELEASE_VCC_V - BOUND_INSIDE_V),
        gate: None,
        guaranteed: None,
    });
    let mut signals: Vec<(&'static str, usize)> = WATCHED
        .into_iter()
        .enumerate()
        .map(|(index, pin)| (Ahct125::PINS[pin], index))
        .collect();
    signals.sort_unstable();
    Chip {
        part: Some(part),
        outputs,
        watches,
        signals,
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: crate::active::Takes::default(),
        core: Core::Device(Box::new(Native::new(device(dev), Quiet, model::OUTPUTS))),
    }
}

fn device(dev: &Ahct125) -> model::Ahct125 {
    let ps = |value: &IntValue| {
        FieldValue::Int(i64::try_from(value.value).expect("parse bounds each delay"))
    };
    let fields = [
        ("delay_ps", ps(&dev.delay)),
        ("enable_ps", ps(&dev.enable_delay)),
        ("disable_ps", ps(&dev.disable_delay)),
    ];
    model::Ahct125::new(&Fields::new(&fields)).expect("parse bounds ahct125 params")
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Ahct125) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        WATCHED.map(|pin| (Ahct125::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        true,
    )
}

/// The part's current ratings on `Y1` to `Y4`, `VCC` and `GND`, the voltage window on every pin,
/// and the supply's operating range.
pub(crate) fn pin_ratings(dev: &Ahct125) -> Option<PinRatings> {
    let ratings = &dev.ratings;
    let si = |value: &Option<Value>| value.as_ref().map(|v| v.si.get());
    let margin = si(&ratings.rail_margin);
    let supply = si(&ratings.supply_voltage);
    let input = si(&ratings.input_voltage);
    let mut windows = Vec::new();
    let mut window = |pin: usize, above: Option<Ceiling>| {
        if margin.is_some() || above.is_some() {
            windows.push(PinWindow {
                pin: Ahct125::PINS[pin],
                net: dev.pins[pin],
                below: margin,
                above,
            });
        }
    };
    window(VCC, supply.map(Ceiling::Fixed));
    for pin in WATCHED {
        window(pin, input.map(Ceiling::Fixed));
    }
    for pin in OUTPUT_PINS {
        window(pin, margin.map(Ceiling::OverSupply));
    }
    let supply_mins = si(&ratings.supply_min)
        .map(|min| SupplyMin {
            pin: Ahct125::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    let supply_max = si(&ratings.supply_max).map(|max| SupplyMax {
        pin: Ahct125::PINS[VCC],
        net: dev.pins[VCC],
        gnd: dev.pins[GND],
        max,
        abs_max: supply,
    });
    Some(PinRatings {
        outputs: OUTPUT_PINS.iter().map(|&pin| Ahct125::PINS[pin]).collect(),
        pin_current: ratings.pin_current.clone(),
        supply_current: ratings.supply_current.clone(),
        vcc: (Ahct125::PINS[VCC], dev.pins[VCC]),
        gnd: (Ahct125::PINS[GND], dev.pins[GND]),
        windows,
        supply_mins,
        supply_max,
    })
}

/// A 74AHCT125 quad buffer. Each `Yn` drives `An` through `output` while `OEn` is low, and is
/// off while it is high. The inputs switch at `input_threshold`, volts over `GND`. `delay`,
/// `enable_delay` and `disable_delay` are how long a change takes to reach the output. `ratings`
/// bounds each output's current, the current through `VCC` and `GND`, and each pin's voltage.
#[derive(Clone, Debug, PartialEq)]
pub struct Ahct125 {
    pub pins: [NetId; 14],
    pub output: OutputStage,
    pub input_threshold: Threshold,
    /// Picoseconds, `An` to `Yn`.
    pub delay: IntValue,
    /// Picoseconds, `OEn` falling to `Yn` driven.
    pub enable_delay: IntValue,
    /// Picoseconds, `OEn` rising to `Yn` off.
    pub disable_delay: IntValue,
    pub ratings: Ahct125Ratings,
}

/// Each is `None` when the part leaves it unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct Ahct125Ratings {
    /// Ampere. The current through any one of `Y1` to `Y4`.
    pub pin_current: Option<Rating>,
    /// Ampere. The current through `VCC`, and the current through `GND`.
    pub supply_current: Option<Rating>,
    /// Volt. How far any pin may sit below `GND`, and an output above `VCC`.
    pub rail_margin: Option<Value>,
    /// Volt. The most `VCC` may sit above `GND`.
    pub supply_voltage: Option<Value>,
    /// Volt. The most an `An` or `OEn` may sit above `GND`, whatever `VCC` is.
    pub input_voltage: Option<Value>,
    /// Volt. The least operating `VCC` over `GND`.
    pub supply_min: Option<Value>,
    /// Volt. The most operating `VCC` over `GND`.
    pub supply_max: Option<Value>,
}

impl Ahct125 {
    /// DIP-14 order, SCLS264R table 4-1. `A1` is the sheet's 1A, `OE1` its 1OE, and so on.
    pub const PINS: [&'static str; 14] = [
        "OE1", "A1", "Y1", "OE2", "A2", "Y2", "GND", "Y3", "A3", "OE3", "Y4", "A4", "OE4", "VCC",
    ];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireAhct125 {
    pub(crate) name: String,
    pins: PinMap,
    output: WireOutputStage,
    input_threshold: WireVoltageThreshold,
    delay: WireInt<u64>,
    enable_delay: WireInt<u64>,
    disable_delay: WireInt<u64>,
    ratings: WireRatings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    pin_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_voltage: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    input_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
}

pub(crate) fn resolve_ahct125(ctx: ParseCtx<'_>, wire: WireAhct125) -> Option<Ahct125> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Ahct125::PINS, &wire.pins.0, nets, out);
    let output = resolve_output_stage_at(part_ref, "output", wire.output, out);
    let input_threshold = resolve_voltage_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let delay = resolve_int(part_ref, "delay", "ps", wire.delay, out);
    let enable_delay = resolve_int(part_ref, "enable_delay", "ps", wire.enable_delay, out);
    let disable_delay = resolve_int(part_ref, "disable_delay", "ps", wire.disable_delay, out);
    let ratings = resolve_ratings(part_ref, wire.ratings, out);
    Some(Ahct125 {
        pins: pins?,
        output: output?,
        input_threshold: input_threshold?,
        delay: delay?,
        enable_delay: enable_delay?,
        disable_delay: disable_delay?,
        ratings: ratings?,
    })
}

fn resolve_ratings(
    part: &crate::name::Ref,
    wire: WireRatings,
    out: &mut Vec<Diagnostic>,
) -> Option<Ahct125Ratings> {
    let pin_current = resolve_rating(part, "ratings.pin_current", "A", wire.pin_current, out);
    let supply_current = resolve_rating(
        part,
        "ratings.supply_current",
        "A",
        wire.supply_current,
        out,
    );
    let rail_margin = resolve_limit(part, "ratings.rail_margin", "V", wire.rail_margin, out);
    let supply_voltage = resolve_limit(
        part,
        "ratings.supply_voltage",
        "V",
        wire.supply_voltage,
        out,
    );
    let input_voltage = resolve_limit(part, "ratings.input_voltage", "V", wire.input_voltage, out);
    let supply_min = resolve_limit(part, "ratings.supply_min", "V", wire.supply_min, out);
    let supply_max = resolve_limit(part, "ratings.supply_max", "V", wire.supply_max, out);
    Some(Ahct125Ratings {
        pin_current: pin_current?,
        supply_current: supply_current?,
        rail_margin: rail_margin?,
        supply_voltage: supply_voltage?,
        input_voltage: input_voltage?,
        supply_min: supply_min?,
        supply_max: supply_max?,
    })
}
