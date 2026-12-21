//! The `max7219` 8×8 LED matrix driver part. [`model`] is the device: the 16-bit shift register,
//! `DOUT` chaining, digit/control registers, Code B decoder, intensity/scan-limit PWM, and `ISET`
//! Table 11 current scaling. [`glass`] draws the 8×8 LED matrix. This file is its netlist struct,
//! JSON wire type, device table row, electrical pin stages, and datasheet ratings.
//!
//! A part takes the clocks on its pins, and also an ATmega328P's SPI records once the build
//! arms its bus to send them, as `crate::mcu::atmega328p::hold_spi` says. It shifts on every
//! `CLK` edge whatever `LOAD` reads, so it takes every record on its `CLK` line, and `LOAD`
//! stays a pin whose rise latches. A part chained behind another takes the same record, as
//! [`model::Max7219::take_bits`] says.

mod glass;
pub(crate) mod model;
#[cfg(test)]
mod tests;

use serde::Deserialize;

use orbe_model::{Device, Drive, Fields, Time, Value as FieldValue};

use super::Row;
use crate::active::native::{Env, Hosting, Native, Port};
use crate::active::{Chip, Core, Floor, InputLevels, Output, SpiTarget, Stage, Takes};
use crate::diagnostic::{Diagnostic, ValueRule};
use crate::link::{Answers, LinkRow, RecordKind};
use crate::mna::Node;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::threshold::{WireVoltageThreshold, resolve_voltage_threshold};
use crate::netlist::json::{
    PinMap, WireRating, WireValue, bounded, resolve_limit, resolve_pins, resolve_rating,
    resolve_value,
};
use crate::netlist::{Model, NetId, Netlist, PartId, Rating, Threshold, Value};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage_at};
use crate::ratings::{Ceiling, PinRatings, PinWindow, SupplyMin};
use crate::watch::{Guaranteed, Signal, Watch};

pub use glass::{dot_brightness, glass};
pub use model::{HEIGHT, ISEG_HOLD, WIDTH, iseg};

const VCC: usize = 0;
const GND: usize = 1;
const DIN: usize = 2;
const CLK: usize = 3;
const LOAD: usize = 4;
const DOUT: usize = 5;
const ISET: usize = 6;

/// `DOUT` drives both rails, `ISET` clamps to `GND`, and the supply draw runs from `VCC` to `GND`.
pub(crate) const DC_PATHS: [(usize, usize); 4] =
    [(DOUT, VCC), (DOUT, GND), (ISET, GND), (VCC, GND)];

/// Margin inside strict `> 0.0` comparators (the 2.0 V retention supply floor and `VIH` input
/// threshold) so an exact boundary voltage reads high without chattering on 1-ULP solver rounding.
const BOUND_INSIDE_V: f64 = 1e-6;

/// The rising and falling switch points, in volts over `GND`, of an input that reads high above
/// `high` and low at or below `low`: `high` held just inside, and `low` never above it.
fn switch_volts(low: f64, high: f64) -> (f64, f64) {
    let rise = high - BOUND_INSIDE_V.min(0.25 * high);
    (rise, low.min(rise))
}

/// No events. All inputs arrive on pins.
pub(crate) const ROW: Row = Row::new(&[]);

/// A port with no pins. The device reads its watches directly, and takes each `Spi` record
/// routed to it. Routing hands it only the records of a bus the build armed.
#[derive(Clone, Copy, Debug)]
struct Shift {
    /// The part's own `DIN` net.
    din: NetId,
    /// Whether it is the chain's head, whose `DIN` a record's data lane must reach.
    head: bool,
}

impl Port<model::Max7219> for Shift {
    const PINS: usize = 0;

    fn drive(&self, _image: &mut [Drive]) {}

    fn due_at(&self) -> Option<Time> {
        None
    }

    fn take_due(&mut self, _dev: &mut Hosting<model::Max7219>, _env: Env<'_>, _at: Time) -> bool {
        false
    }

    fn input(
        &mut self,
        _dev: &mut Hosting<model::Max7219>,
        _env: Env<'_>,
        _at: Time,
        _levels: &[bool],
    ) {
    }

    fn take_records(
        &mut self,
        dev: &mut Hosting<model::Max7219>,
        env: Env<'_>,
        at: Time,
        records: &[LinkRow],
        _answers: &mut Answers,
    ) {
        for row in records {
            let RecordKind::Spi {
                spi, nets, bang, ..
            } = &row.record.kind
            else {
                continue;
            };
            if self.head && nets.data[0] != Some(self.din) {
                continue;
            }
            let shown_rise = bang.is_some_and(|bang| bang.shown_rise);
            dev.call(env, at, |device, _cx| {
                device.take_bits(at, crate::active::spi::wire_bits(spi));
                if shown_rise {
                    device.hold_rise();
                }
            });
        }
    }
}

/// Where `part` sits in its chain of MAX7219s, each one's `DOUT` alone on the next one's `DIN`:
/// how many parts sit before it, and the head's `DIN` net. `None` past [`model::MAX_CHAIN`]
/// parts, or round a loop.
pub(crate) fn chain_place(netlist: &Netlist, part: PartId) -> Option<(u8, NetId)> {
    let pins_of = |id: PartId| max7219(netlist, id).map(|dev| dev.pins);
    let mut pins = pins_of(part)?;
    let mut depth = 0u8;
    loop {
        // The net holds the `DIN` and one part's `DOUT`, a MAX7219's, and nothing else.
        let on: Vec<(PartId, usize)> = netlist
            .parts()
            .flat_map(|(id, p)| {
                (p.model.pins().iter().enumerate())
                    .filter(move |&(_, &net)| net == pins[DIN])
                    .map(move |(k, _)| (id, k))
            })
            .collect();
        let before = match on.as_slice() {
            [a, b] => [a, b]
                .into_iter()
                .find(|&&(id, k)| k == DOUT && pins_of(id).is_some())
                .map(|&(id, _)| id),
            _ => None,
        };
        let Some(before) = before else {
            return Some((depth, pins[DIN]));
        };
        depth += 1;
        if depth >= model::MAX_CHAIN {
            return None;
        }
        pins = pins_of(before)?;
    }
}

/// The Max7219 of netlist part `id`, if it is one.
fn max7219(netlist: &Netlist, id: PartId) -> Option<&Max7219> {
    match &netlist.part(id).model {
        Model::Chip(crate::netlist::Chip::Max7219(dev)) => Some(dev),
        _ => None,
    }
}

/// Whether the chain links of `part` keep a record's answer on a bus whose shift registers are
/// those `on_bus` names. Its `DOUT` net holds nothing but its `DOUT` and, past the chain's
/// last part, the next part's `DIN`, a part on the bus, and so does the net of its own `DIN`
/// behind the head. `settles` says whether a link, driven through the `DOUT` stage's ohms,
/// settles as the edge check asks.
pub(crate) fn chain_holds(
    netlist: &Netlist,
    part: PartId,
    on_bus: &dyn Fn(PartId) -> bool,
    settles: &dyn Fn(NetId, f64) -> bool,
) -> bool {
    let Some(dev) = max7219(netlist, part) else {
        return false;
    };
    let on = |net: NetId| -> Vec<(PartId, usize)> {
        netlist
            .parts()
            .flat_map(|(id, p)| {
                (p.model.pins().iter().enumerate())
                    .filter(move |&(_, &pin)| pin == net)
                    .map(move |(k, _)| (id, k))
            })
            .collect()
    };
    let drive = (dev.dout.high_resistance.si.get()).max(dev.dout.low_resistance.si.get());
    let others: Vec<(PartId, usize)> = on(dev.pins[DOUT])
        .into_iter()
        .filter(|&pin| pin != (part, DOUT))
        .collect();
    let next_holds = match others.as_slice() {
        [] => true,
        &[(next, k)] => {
            k == DIN
                && max7219(netlist, next).is_some()
                && on_bus(next)
                && settles(dev.pins[DOUT], drive)
        }
        _ => false,
    };
    let before_holds = match chain_place(netlist, part) {
        Some((0, _)) => true,
        Some(_) => on(dev.pins[DIN])
            .into_iter()
            .all(|(id, k)| id == part || (k == DOUT && on_bus(id))),
        None => false,
    };
    next_holds && before_holds
}

/// The nets of each chain link of a MAX7219 that takes records, its `DIN` and `DOUT`, whose
/// edges a record carries.
pub(crate) fn record_nets(netlist: &Netlist, actives: &[Chip]) -> Vec<NetId> {
    actives
        .iter()
        .filter(|chip| chip.takes.spi.is_some())
        .filter_map(|chip| max7219(netlist, chip.part?))
        .flat_map(|dev| [dev.pins[DIN], dev.pins[DOUT]])
        .collect()
}

/// Leaves `chip`, a MAX7219 on no bus that runs as records, on its pins alone. It takes no
/// record and watches no other part's `DIN`.
pub(crate) fn keep_edges(chip: &mut Chip) {
    chip.takes.spi = None;
    chip.takes.levels = None;
    chip.watches.truncate(model::WATCH_HEAD);
}

/// The part's chip. A part chained behind another watches the head's `DIN` too, and every part
/// in a chain of at most [`model::MAX_CHAIN`] offers to take SPI records, which the build drops
/// on a bus it does not arm.
pub(crate) fn chip(part: PartId, dev: &Max7219, netlist: &Netlist) -> Chip {
    let pins = dev.pins;
    let place = chain_place(netlist, part);
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let dout_output = Output {
        pin: pins[DOUT],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: stage(&dev.dout.high_drop, &dev.dout.high_resistance),
        low: stage(&dev.dout.low_drop, &dev.dout.low_resistance),
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let iset_stage = Stage {
        drop: model::ISET_DROP_V,
        resistance: model::ISET_RESISTANCE_OHM,
    };
    let iset_output = Output {
        pin: pins[ISET],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: iset_stage,
        low: iset_stage,
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let above_gnd = |pin: usize, volts: f64| Signal {
        terms: vec![(Node::from(pins[pin]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset: volts,
    };
    let threshold = &dev.input_threshold;
    let (rise_v, fall_v) = switch_volts(threshold.fall(), threshold.rise());
    let watch = |pin: usize| Watch {
        rise: above_gnd(pin, rise_v),
        fall: above_gnd(pin, fall_v),
        gate: None,
        guaranteed: Guaranteed::of(threshold, pins[pin], |low, high| {
            let (rise, fall) = switch_volts(low, high);
            (above_gnd(pin, rise), above_gnd(pin, fall))
        }),
    };
    let supply = |offset: f64| Signal {
        terms: vec![(Node::from(pins[VCC]), 1.0), (Node::from(pins[GND]), -1.0)],
        offset,
    };
    let watched = [DIN, CLK, LOAD];
    let mut watches: Vec<Watch> = watched.into_iter().map(watch).collect();
    watches.push(Watch {
        rise: supply(model::RETENTION_VCC_V - BOUND_INSIDE_V),
        fall: supply(model::RELEASE_VCC_V - BOUND_INSIDE_V),
        gate: None,
        guaranteed: None,
    });
    // The head's `DIN` against this part's own switch points, as the head reads it. The head's
    // own watch there checks its band.
    if let Some((_, head)) = place.filter(|&(chain, _)| chain > 0) {
        debug_assert_eq!(watches.len(), model::WATCH_HEAD);
        let on_head = |volts: f64| Signal {
            terms: vec![(Node::from(head), 1.0), (Node::from(pins[GND]), -1.0)],
            offset: volts,
        };
        watches.push(Watch {
            rise: on_head(rise_v),
            fall: on_head(fall_v),
            gate: None,
            guaranteed: None,
        });
    }
    let mut signals: Vec<(&'static str, usize)> = watched
        .into_iter()
        .enumerate()
        .map(|(index, pin)| (Max7219::PINS[pin], index))
        .collect();
    signals.sort_unstable();
    let samples = vec![
        Signal {
            terms: vec![(Node::from(pins[VCC]), 1.0), (Node::from(pins[GND]), -1.0)],
            offset: 0.0,
        },
        Signal {
            terms: vec![(Node::from(pins[ISET]), 1.0), (Node::from(pins[GND]), -1.0)],
            offset: 0.0,
        },
    ];
    Chip {
        part: Some(part),
        outputs: vec![dout_output, iset_output],
        watches,
        signals,
        samples,
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: dev.draw.as_ref().map(|_| (pins[VCC], pins[GND])),
        takes: Takes {
            spi: place.map(|(chain, _)| SpiTarget {
                cs: pins[LOAD],
                sclk: pins[CLK],
                pins: Some([LOAD, CLK, DIN, DIN, DIN, DIN]),
                shifts: Some(chain),
            }),
            levels: place.map(|_| InputLevels {
                vcc: pins[VCC],
                gnd: pins[GND],
                low: fall_v,
                high: rise_v,
                band: threshold.guaranteed(),
                volts: true,
                // DIN, CLK and LOAD take -0.3 V to a fixed 6 V (p. 2 Absolute Maximum Ratings),
                // as their pin windows do, not a margin past V+.
                below: dev
                    .ratings
                    .as_ref()
                    .and_then(|ratings| ratings.rail_margin.as_ref())
                    .map(|margin| margin.si.get()),
                above: dev
                    .ratings
                    .as_ref()
                    .and_then(|ratings| ratings.input_voltage.as_ref())
                    .map(|volts| crate::ratings::Ceiling::Fixed(volts.si.get())),
                floor: Floor::Watch(model::WATCH_SUPPLY),
            }),
            ..Takes::default()
        },
        core: Core::Device(Box::new(Native::new(
            device(dev, place.map_or(0, |(chain, _)| chain)),
            Shift {
                din: pins[DIN],
                head: place.is_none_or(|(chain, _)| chain == 0),
            },
            model::OUTPUTS,
        ))),
    }
}

fn device(dev: &Max7219, chain: u8) -> model::Max7219 {
    let whole =
        |value: &Value, scale: f64| FieldValue::Int((value.si.get() * scale).round() as i64);
    let mut fields = vec![
        ("vled_mv", whole(&dev.led_forward_voltage, 1e3)),
        ("chain", FieldValue::Int(i64::from(chain))),
    ];
    if let Some(draw) = &dev.draw {
        fields.push(("shutdown_na", whole(&draw.shutdown_current, 1e9)));
        fields.push(("logic_na", whole(&draw.logic_current, 1e9)));
        fields.push(("holds_above_mv", whole(&draw.holds_above, 1e3)));
    }
    model::Max7219::new(&Fields::new(&fields)).expect("parse bounds max7219 params")
}

/// Each logic input the band check reads: the pins the chip reads against `input_threshold`.
pub(crate) fn input_bands(dev: &Max7219) -> Vec<crate::inputs::Band> {
    crate::inputs::Band::of(
        [DIN, CLK, LOAD].map(|pin| (Max7219::PINS[pin], dev.pins[pin])),
        dev.pins[VCC],
        dev.pins[GND],
        &dev.input_threshold,
        true,
    )
}

/// Voltage ratings on all pins (MAX7219 p. 2 Absolute Maximum Ratings) and supply current rating.
pub(crate) fn pin_ratings(dev: &Max7219) -> Option<PinRatings> {
    let ratings = dev.ratings.as_ref()?;
    let si = |value: &Option<Value>| value.as_ref().map(|v| v.si.get());
    let margin = si(&ratings.rail_margin);
    let supply = si(&ratings.supply_voltage);
    let input = si(&ratings.input_voltage);
    let mut windows = Vec::new();
    if margin.is_some() || supply.is_some() {
        windows.push(PinWindow {
            pin: Max7219::PINS[VCC],
            net: dev.pins[VCC],
            below: margin,
            above: supply.map(Ceiling::Fixed),
        });
    }
    if margin.is_some() || input.is_some() {
        for pin in [DIN, CLK, LOAD] {
            windows.push(PinWindow {
                pin: Max7219::PINS[pin],
                net: dev.pins[pin],
                below: margin,
                above: input.map(Ceiling::Fixed),
            });
        }
    }
    if let Some(margin) = margin {
        for pin in [DOUT, ISET] {
            windows.push(PinWindow {
                pin: Max7219::PINS[pin],
                net: dev.pins[pin],
                below: Some(margin),
                above: Some(Ceiling::OverSupply(margin)),
            });
        }
    }
    let supply_mins = si(&ratings.supply_min)
        .map(|min| SupplyMin {
            pin: Max7219::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            min,
            clock_hz: None,
        })
        .into_iter()
        .collect();
    Some(PinRatings {
        outputs: vec![Max7219::PINS[DOUT], Max7219::PINS[ISET]],
        pin_current: None,
        supply_current: ratings.supply_current.clone(),
        vcc: (Max7219::PINS[VCC], dev.pins[VCC]),
        gnd: (Max7219::PINS[GND], dev.pins[GND]),
        windows,
        supply_mins,
        supply_max: None,
    })
}

/// A MAX7219 serially interfaced 8×8 LED matrix driver.
#[derive(Clone, Debug, PartialEq)]
pub struct Max7219 {
    pub pins: [NetId; 7],
    /// Fixed-volt input thresholds above `GND` (`VIL = 0.8 V`, `VIH = 3.5 V`, p. 3).
    pub input_threshold: Threshold,
    /// `DOUT` push-pull output stage (`VOH >= V+ - 1 V @ -1 mA`, `VOL <= 0.4 V @ 1.6 mA`, p. 3).
    pub dout: OutputStage,
    /// Matrix LED forward voltage `VLED` (volt), for Table 11 `RSET` to `ISEG` lookup.
    pub led_forward_voltage: Value,
    /// Supply draw parameters (`None` draws nothing).
    pub draw: Option<MatrixDraw>,
    /// Absolute maximum pin voltage and supply current ratings (`None` when unrated).
    pub ratings: Option<Max7219Ratings>,
}

/// MAX7219 supply draw parameters from Electrical Characteristics (p. 2).
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixDraw {
    /// Ampere, shutdown supply current (`150 µA` max).
    pub shutdown_current: Value,
    /// Ampere, operating supply current with `RSET` open (`8 mA` max).
    pub logic_current: Value,
    /// Volt, supply above which draw holds (`4.0 V`).
    pub holds_above: Value,
}

/// MAX7219 absolute maximum ratings (p. 2). Each is `None` when left unrated.
#[derive(Clone, Debug, PartialEq)]
pub struct Max7219Ratings {
    /// Volt, how far any pin may sit below `GND`, and `DOUT`/`ISET` above `VCC` (`0.3 V`).
    pub rail_margin: Option<Value>,
    /// Volt, maximum `VCC` over `GND` (`6 V`).
    pub supply_voltage: Option<Value>,
    /// Volt, maximum `DIN`, `CLK`, `LOAD` over `GND` (`6 V`).
    pub input_voltage: Option<Value>,
    /// Ampere, maximum `VCC`/`GND` current (`500 mA` `DIG0–DIG7` sink current).
    pub supply_current: Option<Rating>,
    /// Volt, the least operating `VCC` over `GND` (`4.0 V`, p. 2 Electrical Characteristics).
    pub supply_min: Option<Value>,
}

impl Max7219 {
    pub const PINS: [&'static str; 7] = ["VCC", "GND", "DIN", "CLK", "LOAD", "DOUT", "ISET"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireMax7219 {
    pub(crate) name: String,
    pins: PinMap,
    input_threshold: WireVoltageThreshold,
    dout: WireOutputStage,
    led_forward_voltage: WireValue,
    #[serde(default)]
    draw: Option<WireDraw>,
    #[serde(default)]
    ratings: Option<WireRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDraw {
    shutdown_current: WireValue,
    logic_current: WireValue,
    holds_above: WireValue,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    rail_margin: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_voltage: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    input_voltage: Option<WireValue>,
    #[serde(deserialize_with = "Option::deserialize")]
    supply_current: Option<WireRating>,
    #[serde(default)]
    supply_min: Option<WireValue>,
}

pub(crate) fn resolve_max7219(ctx: ParseCtx<'_>, wire: WireMax7219) -> Option<Max7219> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Max7219::PINS, &wire.pins.0, nets, out);
    let input_threshold = resolve_voltage_threshold(
        part_ref,
        ["input_threshold.low", "input_threshold.high"],
        wire.input_threshold,
        out,
    );
    let dout = resolve_output_stage_at(part_ref, "dout", wire.dout, out);
    let led_forward_voltage = resolve_value(
        part_ref,
        "led_forward_voltage",
        "V",
        true,
        wire.led_forward_voltage,
        out,
    );
    let draw = match wire.draw {
        None => Some(None),
        Some(draw) => resolve_draw(part_ref, draw, out).map(Some),
    };
    let ratings = match wire.ratings {
        None => Some(None),
        Some(ratings) => resolve_ratings(part_ref, ratings, out).map(Some),
    };
    Some(Max7219 {
        pins: pins?,
        input_threshold: input_threshold?,
        dout: dout?,
        led_forward_voltage: led_forward_voltage?,
        draw: draw?,
        ratings: ratings?,
    })
}

fn resolve_draw(
    part: &crate::name::Ref,
    wire: WireDraw,
    out: &mut Vec<Diagnostic>,
) -> Option<MatrixDraw> {
    let current = |field, value, out: &mut Vec<Diagnostic>| {
        bounded(
            part,
            field,
            "A",
            value,
            |v| (v < 0.0).then_some(ValueRule::NonNegative),
            out,
        )
    };
    let shutdown_current = current("draw.shutdown_current", wire.shutdown_current, out);
    let logic_current = current("draw.logic_current", wire.logic_current, out);
    let holds_above = resolve_value(part, "draw.holds_above", "V", true, wire.holds_above, out);
    Some(MatrixDraw {
        shutdown_current: shutdown_current?,
        logic_current: logic_current?,
        holds_above: holds_above?,
    })
}

fn resolve_ratings(
    part: &crate::name::Ref,
    wire: WireRatings,
    out: &mut Vec<Diagnostic>,
) -> Option<Max7219Ratings> {
    let rail_margin = resolve_limit(part, "ratings.rail_margin", "V", wire.rail_margin, out);
    let supply_voltage = resolve_limit(
        part,
        "ratings.supply_voltage",
        "V",
        wire.supply_voltage,
        out,
    );
    let input_voltage = resolve_limit(part, "ratings.input_voltage", "V", wire.input_voltage, out);
    let supply_current = resolve_rating(
        part,
        "ratings.supply_current",
        "A",
        wire.supply_current,
        out,
    );
    let supply_min = resolve_limit(part, "ratings.supply_min", "V", wire.supply_min, out);
    Some(Max7219Ratings {
        rail_margin: rail_margin?,
        supply_voltage: supply_voltage?,
        input_voltage: input_voltage?,
        supply_current: supply_current?,
        supply_min: supply_min?,
    })
}
