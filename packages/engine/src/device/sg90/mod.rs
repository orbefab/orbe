//! The `sg90` micro servo. [`model`] is the shaft and the supply current. `SIGNAL` is a
//! high-impedance input the host's pulse engine times. The draw runs from `VCC` to `GND`.

pub(crate) mod model;

use orbe_model::{Device, Fields};

use crate::active::native::Native;
use crate::active::pulse::Pulse;
use crate::active::{Chip, Core, Floor, InputLevels, Takes};
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireThreshold, resolve_threshold};
use crate::netlist::json::{PinMap, WireValue, resolve_limit, resolve_pins};
use crate::netlist::{NetId, PartId, Threshold, Value};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMax, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

const VCC: usize = 0;
const GND: usize = 1;
const SIGNAL: usize = 2;

/// The pin pair it joins at DC: the supply draw from `VCC` to `GND`. `SIGNAL` draws nothing.
pub(crate) const DC_PATHS: [(usize, usize); 1] = [(VCC, GND)];

/// No events. The shaft follows the pulses on `SIGNAL`.
pub(crate) const ROW: crate::device::Row = crate::device::Row::new(&[]);

pub(crate) fn chip(part: PartId, dev: &Sg90) -> Chip {
    let pins = dev.pins;
    let against = |fraction: f64| Signal {
        terms: vec![
            (Node::from(pins[SIGNAL]), 1.0),
            (Node::from(pins[VCC]), -fraction),
            (Node::from(pins[GND]), fraction - 1.0),
        ],
        offset: 0.0,
    };
    let device = model::Sg90::new(&Fields::NONE).expect("an sg90 takes no params");
    Chip {
        part: Some(part),
        outputs: Vec::new(),
        watches: vec![Watch {
            rise: against(dev.input_threshold.rise()),
            fall: against(dev.input_threshold.fall()),
            gate: None,
            guaranteed: Guaranteed::of(&dev.input_threshold, pins[SIGNAL], |low, high| {
                (against(high), against(low))
            }),
        }],
        signals: vec![(Sg90::PINS[SIGNAL], 0)],
        samples: vec![Signal {
            terms: vec![(Node::from(pins[VCC]), 1.0), (Node::from(pins[GND]), -1.0)],
            offset: 0.0,
        }],
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: Takes {
            spi: None,
            i2c: None,
            duty: None,
            duty_pin: None,
            pulses: Some(pins[SIGNAL]),
            pulses_pin: Some(SIGNAL),
            levels: Some(InputLevels {
                vcc: pins[VCC],
                gnd: pins[GND],
                low: dev.input_threshold.fall(),
                high: dev.input_threshold.rise(),
                band: dev.input_threshold.guaranteed(),
                volts: false,
                below: None,
                above: None,
                // The model samples its supply at every landing, before it takes the landing's
                // pulses, and follows none under its floor.
                floor: Floor::Volts(model::FLOOR_V),
            }),
        },
        core: Core::Device(Box::new(Native::new(device, Pulse::new(), 0))),
    }
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Sg90) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [SIGNAL].map(|pin| (Sg90::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        false,
    )
}

/// The part's operating supply range and its absolute maximum on `VCC` over `GND`, `None` when
/// unrated.
pub(crate) fn pin_ratings(dev: &Sg90) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|v| v.si.get());
    let (pin, net, gnd) = (Sg90::PINS[VCC], dev.pins[VCC], dev.pins[GND]);
    let abs_max = si(&ratings.supply_voltage);
    let windows = abs_max.map(|volts| PinWindow {
        pin,
        net,
        below: None,
        above: Some(Ceiling::Fixed(volts)),
    });
    let supply_min = si(&ratings.supply_min).map(|min| SupplyMin {
        pin,
        net,
        gnd,
        min,
        clock_hz: None,
    });
    Some(PinRatings {
        outputs: Vec::new(),
        pin_current: None,
        supply_current: None,
        vcc: (pin, net),
        gnd: (Sg90::PINS[GND], gnd),
        windows: windows.into_iter().collect(),
        supply_mins: supply_min.into_iter().collect(),
        supply_max: si(&ratings.supply_max).map(|max| SupplyMax {
            pin,
            net,
            gnd,
            max,
            abs_max,
        }),
    })
}

/// An SG90 micro servo. `SIGNAL` is read through `input_threshold`, fractions of the supply.
/// The shaft angle, the speed and the supply current are the device's.
#[derive(Clone, Debug, PartialEq)]
pub struct Sg90 {
    pub pins: [NetId; 3],
    pub input_threshold: Threshold,
    pub ratings: Option<Sg90Ratings>,
}

/// An SG90's ratings.
#[derive(Clone, Debug, PartialEq)]
pub struct Sg90Ratings {
    /// Volt. The least operating `VCC` may sit above `GND`.
    pub supply_min: Option<Value>,
    /// Volt. The most operating `VCC` over `GND`.
    pub supply_max: Option<Value>,
    /// Volt. The absolute maximum of `VCC` over `GND`.
    pub supply_voltage: Option<Value>,
}

impl Sg90 {
    pub const PINS: [&'static str; 3] = ["VCC", "GND", "SIGNAL"];
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireSg90 {
    pub(crate) name: String,
    pins: PinMap,
    input_threshold: WireThreshold,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    supply_max: Option<WireValue>,
    #[serde(default)]
    supply_voltage: Option<WireValue>,
}

pub(crate) fn resolve_sg90(ctx: ParseCtx<'_>, wire: WireSg90) -> Option<Sg90> {
    let pins = resolve_pins(ctx.name, Sg90::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let input_threshold = resolve_threshold(
        ctx.part,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        ctx.out,
    );
    let ratings = match wire.ratings {
        None => Some(None),
        Some(wire) => {
            let mut limit = |field, value| resolve_limit(ctx.part, field, "V", value, ctx.out);
            let supply_min = limit("ratings.supply_min", wire.supply_min);
            let supply_max = limit("ratings.supply_max", wire.supply_max);
            let supply_voltage = limit("ratings.supply_voltage", wire.supply_voltage);
            match (supply_min, supply_max, supply_voltage) {
                (Some(supply_min), Some(supply_max), Some(supply_voltage)) => {
                    Some(Some(Sg90Ratings {
                        supply_min,
                        supply_max,
                        supply_voltage,
                    }))
                }
                _ => None,
            }
        }
    };
    Some(Sg90 {
        pins: pins?,
        input_threshold: input_threshold?,
        ratings: ratings?,
    })
}
