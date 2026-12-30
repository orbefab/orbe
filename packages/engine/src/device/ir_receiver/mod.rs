//! The `ir_receiver` 38 kHz infrared receiver IC (`OUT`, `GND`, `VCC`).

pub(crate) mod model;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::Row;
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::netlist::json::{
    ParseCtx, PinMap, WireRating, WireValue, resolve_limit, resolve_pins, resolve_rating,
    resolve_value,
};
use crate::netlist::{NetId, PartId, Rating, Value};
use crate::ratings::{Ceiling, PinCurrent, PinRatings, PinWindow, SupplyMax, SupplyMin};

const OUT: usize = 0;
const GND: usize = 1;
const VCC: usize = 2;

pub(crate) const DC_PATHS: [(usize, usize); 2] = [(OUT, VCC), (OUT, GND)];
pub(crate) const ROW: Row = Row::new(&[]);

const MAX_TIMING_S: f64 = 0.01;

fn resolve_timing_ps(
    ctx: &mut ParseCtx<'_>,
    field: &'static str,
    wire: WireValue,
    positive: bool,
) -> Option<i64> {
    let number = wire.value.get();
    let s = resolve_value(ctx.part, field, "s", positive, wire, ctx.out)?
        .si
        .get();
    if s > MAX_TIMING_S {
        ctx.out.push(Diagnostic::NetlistValue {
            part: ctx.part.clone(),
            field: field.into(),
            value: number,
            rule: ValueRule::Range(Bounds::Time {
                min_ps: u64::from(positive),
                max_ps: 10_000_000_000,
            }),
        });
        return None;
    }
    Some((s * 1e12).round() as i64)
}

pub(crate) fn chip(part: PartId, dev: &IrReceiver) -> Chip {
    let pins = dev.pins;
    let params = [
        ("delay_ps", FieldValue::Int(dev.delay_ps)),
        ("stretch_ps", FieldValue::Int(dev.pulse_stretch_ps)),
        (
            "quiescent_na",
            FieldValue::Int((dev.quiescent_current.si.get() * 1e9).round() as i64),
        ),
    ];
    let device = model::IrReceiver::new(&Fields::new(&params)).expect("parse bounds the params");
    let low = Stage {
        drop: 0.0,
        resistance: dev.output_resistance.si.get(),
    };
    Chip {
        part: Some(part),
        outputs: vec![Output {
            pin: pins[OUT],
            vcc: pins[VCC],
            gnd: pins[GND],
            high: low,
            low,
            pull_up: Some(dev.pull_up_resistance.si.get()),
            strong_pull_up: None,
            pull_down: None,
            leakage: None,
        }],
        watches: Vec::new(),
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: Some((pins[VCC], pins[GND])),
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Quiet, 1))),
    }
}

pub(crate) fn pin_ratings(dev: &IrReceiver) -> Option<PinRatings> {
    let r = dev.ratings.as_ref()?;
    let si = |v: &Option<Value>| v.as_ref().map(|x| x.si.get());
    let (abs_max, margin) = (si(&r.supply_voltage), si(&r.pin_margin));
    let mut windows = Vec::new();
    if margin.is_some() || abs_max.is_some() {
        windows.push(PinWindow {
            pin: IrReceiver::PINS[VCC],
            net: dev.pins[VCC],
            below: margin,
            above: abs_max.map(Ceiling::Fixed),
        });
    }
    if margin.is_some() {
        windows.push(PinWindow {
            pin: IrReceiver::PINS[OUT],
            net: dev.pins[OUT],
            below: margin,
            above: margin.map(Ceiling::OverSupply),
        });
    }
    Some(PinRatings {
        outputs: vec![IrReceiver::PINS[OUT]],
        pin_current: r.pin_current.clone().map(PinCurrent::Each),
        supply_current: None,
        vcc: (IrReceiver::PINS[VCC], dev.pins[VCC]),
        gnd: (IrReceiver::PINS[GND], dev.pins[GND]),
        windows,
        supply_mins: si(&r.supply_min)
            .map(|min| SupplyMin {
                pin: IrReceiver::PINS[VCC],
                net: dev.pins[VCC],
                gnd: dev.pins[GND],
                min,
                clock_hz: None,
            })
            .into_iter()
            .collect(),
        supply_max: si(&r.supply_max).map(|max| SupplyMax {
            pin: IrReceiver::PINS[VCC],
            net: dev.pins[VCC],
            gnd: dev.pins[GND],
            max,
            abs_max,
        }),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrReceiver {
    pub pins: [NetId; 3],
    pub pull_up_resistance: Value,
    pub output_resistance: Value,
    pub quiescent_current: Value,
    pub delay_ps: i64,
    pub pulse_stretch_ps: i64,
    pub ratings: Option<IrReceiverRatings>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrReceiverRatings {
    pub supply_min: Option<Value>,
    pub supply_max: Option<Value>,
    pub supply_voltage: Option<Value>,
    pub pin_margin: Option<Value>,
    pub pin_current: Option<Rating>,
}

impl IrReceiver {
    pub const PINS: [&'static str; 3] = ["OUT", "GND", "VCC"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireIrReceiver {
    pub(crate) name: String,
    pins: PinMap,
    pull_up_resistance: WireValue,
    output_resistance: WireValue,
    quiescent_current: WireValue,
    delay: WireValue,
    pulse_stretch: WireValue,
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
    pin_current: Option<WireRating>,
}

pub(crate) fn resolve_ir_receiver(
    mut ctx: ParseCtx<'_>,
    wire: WireIrReceiver,
) -> Option<IrReceiver> {
    let pins = resolve_pins(ctx.name, IrReceiver::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let pull_up_resistance = resolve_value(
        ctx.part,
        "pull_up_resistance",
        "ohm",
        true,
        wire.pull_up_resistance,
        ctx.out,
    );
    let output_resistance = resolve_value(
        ctx.part,
        "output_resistance",
        "ohm",
        true,
        wire.output_resistance,
        ctx.out,
    );
    let quiescent_current = resolve_value(
        ctx.part,
        "quiescent_current",
        "A",
        false,
        wire.quiescent_current,
        ctx.out,
    );
    let delay_ps = resolve_timing_ps(&mut ctx, "delay", wire.delay, true);
    let pulse_stretch_ps = resolve_timing_ps(&mut ctx, "pulse_stretch", wire.pulse_stretch, false);
    let ratings = match wire.ratings {
        None => Some(None),
        Some(w) => Some(Some(IrReceiverRatings {
            supply_min: resolve_limit(ctx.part, "ratings.supply_min", "V", w.supply_min, ctx.out)?,
            supply_max: resolve_limit(ctx.part, "ratings.supply_max", "V", w.supply_max, ctx.out)?,
            supply_voltage: resolve_limit(
                ctx.part,
                "ratings.supply_voltage",
                "V",
                w.supply_voltage,
                ctx.out,
            )?,
            pin_margin: resolve_limit(ctx.part, "ratings.pin_margin", "V", w.pin_margin, ctx.out)?,
            pin_current: resolve_rating(
                ctx.part,
                "ratings.pin_current",
                "A",
                w.pin_current,
                ctx.out,
            )?,
        })),
    };
    Some(IrReceiver {
        pins: pins?,
        pull_up_resistance: pull_up_resistance?,
        output_resistance: output_resistance?,
        quiescent_current: quiescent_current?,
        delay_ps: delay_ps?,
        pulse_stretch_ps: pulse_stretch_ps?,
        ratings: ratings?,
    })
}
