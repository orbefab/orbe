//! The `pulses_replay` part. [`model`] is the device, which holds `OUT` at `idle`. This file is
//! its netlist struct, its JSON wire type, its row in the device table, and its trains as the
//! records the host's replay engine sends.

use std::sync::Arc;

use serde::Deserialize;

use orbe_model::{Device, Fields, Pulses, Time, Value as FieldValue};

use crate::active::native::Native;
use crate::active::replay::Replay;
use crate::active::{Chip, Core, Output, Stage, Takes};
use crate::diagnostic::{Diagnostic, ScheduleRule, ValueRule};
use crate::link::{Record, RecordKind};
use crate::name::Ref;
use crate::netlist::NetId;
use crate::netlist::PartId;
use crate::netlist::Value;
use crate::netlist::json::ParseCtx;
use crate::netlist::json::waveform::{SerialWhen, report_serial_schedule};
use crate::netlist::json::{PinMap, resolve_pins};
use crate::output_stage::{OutputStage, WireOutputStage, resolve_output_stage};

const VCC: usize = 0;
const GND: usize = 1;
const OUT: usize = 2;

pub(crate) mod model;

/// No events. A replay's trains are its netlist's.
pub(crate) const ROW: crate::device::Row = crate::device::Row::new(&[]);

/// `OUT` to `VCC` and to `GND`. One of the two is always stamped.
pub(crate) const DC_PATHS: [(usize, usize); 2] = [(OUT, VCC), (OUT, GND)];

pub(crate) fn chip(part: PartId, replay: &PulsesReplay) -> Chip {
    let pins = replay.pins;
    let stage = |drop: &Value, resistance: &Value| Stage {
        drop: drop.si.get(),
        resistance: resistance.si.get(),
    };
    let output = Output {
        pin: pins[OUT],
        vcc: pins[VCC],
        gnd: pins[GND],
        high: stage(&replay.output.high_drop, &replay.output.high_resistance),
        low: stage(&replay.output.low_drop, &replay.output.low_resistance),
        pull_up: None,
        strong_pull_up: None,
        pull_down: None,
        leakage: None,
    };
    let mut records: Vec<Record> = Vec::new();
    for (start, end, pulses) in replay.events.iter().flat_map(|event| parts(replay, event)) {
        // A train that starts as the last one ends has no record of its first edge alone.
        if records.last().is_some_and(|last| last.end == end) {
            continue;
        }
        records.push(Record {
            seq: records.len() as u64,
            start,
            end,
            peripheral: "pulses_replay",
            pin: PulsesReplay::PINS[OUT],
            kind: RecordKind::Pulses {
                pulses,
                net: pins[OUT],
            },
        });
    }
    Chip {
        part: Some(part),
        outputs: vec![output],
        watches: Vec::new(),
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: true,
        supply: None,
        draw: None,
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(
            model::PulsesReplay::new(&Fields::new(&[("idle", FieldValue::Bool(replay.idle))]))
                .expect("a pulses_replay's idle is a bool"),
            Replay::new(records.into()),
            model::OUTPUTS,
        ))),
    }
}

/// `event` as its records, cut where [`Pulses::splits`] says, as a chip sends it: the start, the
/// end and the levels of each.
fn parts(replay: &PulsesReplay, event: &PulseTrain) -> Vec<(Time, Time, Pulses)> {
    let mut parts = Vec::new();
    let (mut start, mut now, mut first) = (event.at, event.at, 0);
    let (mut level, mut since) = (replay.idle, event.at);
    let long = |ps: u64| ps >= Pulses::LONG_PS;
    let mut part = |start, end, idle, pulses: &[(bool, u64)]| {
        let pulses = pulses.into();
        parts.push((start, end, Pulses { idle, pulses }));
    };
    for (k, &(next, ps)) in event.pulses.iter().enumerate() {
        if next != level {
            let same = event.pulses[k..].iter().take_while(|pulse| pulse.0 == next);
            let lasts = || long(same.map(|pulse| pulse.1).sum());
            let held = long(now.as_ps() - since.as_ps());
            if Pulses::splits(replay.idle, held, next, lasts) {
                part(start, now, next, &event.pulses[first..k]);
                (start, first) = (now, k);
            }
            (level, since) = (next, now);
        }
        now = Time::from_ps(now.as_ps() + ps);
    }
    part(start, now, replay.idle, &event.pulses[first..]);
    parts
}

/// A replay of pulse trains, an active chip with no clock of its own. It drives `OUT` at
/// `idle` through `output` from `VCC` and into `GND` for the whole run, and sends each of
/// `events` as `Pulses` records, cut as [`parts`] says, each at its end. Only parse builds one,
/// so the events start in order and none starts before the one before it ends.
#[derive(Clone, Debug, PartialEq)]
pub struct PulsesReplay {
    pub pins: [NetId; 3],
    pub idle: bool,
    pub output: OutputStage,
    pub events: Vec<PulseTrain>,
}

/// One train of a `pulses_replay`, from `at` to `end`. `end` is `at` plus the pulse durations.
#[derive(Clone, Debug, PartialEq)]
pub struct PulseTrain {
    pub at: Time,
    pub end: Time,
    pub pulses: Arc<[(bool, u64)]>,
}

impl PulsesReplay {
    pub const PINS: [&'static str; 3] = ["VCC", "GND", "OUT"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WirePulsesReplay {
    pub(crate) name: String,
    pins: PinMap,
    idle: bool,
    output: WireOutputStage,
    events: Vec<WireEvent>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireEvent {
    t_ps: u64,
    pulses: Vec<WirePulse>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePulse {
    level: bool,
    ps: u64,
}

pub(crate) fn resolve_pulses_replay(
    ctx: ParseCtx<'_>,
    wire: WirePulsesReplay,
) -> Option<PulsesReplay> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, PulsesReplay::PINS, &wire.pins.0, nets, out);
    let output = resolve_output_stage(part_ref, wire.output, out);
    let events = resolve_events(part_ref, wire.events, out);
    Some(PulsesReplay {
        pins: pins?,
        idle: wire.idle,
        output: output?,
        events: events?,
    })
}

fn resolve_events(
    part: &Ref,
    wire: Vec<WireEvent>,
    out: &mut Vec<Diagnostic>,
) -> Option<Vec<PulseTrain>> {
    let mut ok = true;
    let mut events = Vec::with_capacity(wire.len());
    let mut previous_start = None;
    let mut previous_end = None;
    for (index, event) in wire.into_iter().enumerate() {
        let at = event.t_ps;
        let mut pulses = Vec::with_capacity(event.pulses.len());
        for (pulse, wire) in event.pulses.into_iter().enumerate() {
            if wire.ps == 0 {
                ok = false;
                out.push(Diagnostic::NetlistValue {
                    part: part.clone(),
                    field: format!("events[{index}].pulses[{pulse}].ps").into(),
                    value: 0.0,
                    rule: ValueRule::Positive,
                });
                continue;
            }
            pulses.push((wire.level, wire.ps));
        }
        let end = end_of(at, &pulses);
        let rule = report_serial_schedule(
            part,
            "events",
            index,
            SerialWhen {
                at,
                empty: pulses.is_empty(),
                previous_start,
                previous_end,
                end,
            },
            out,
        );
        if let Some(rule) = rule {
            ok = false;
            if rule == ScheduleRule::Overflow {
                break;
            }
        }
        if let Some(end) = end
            && !pulses.is_empty()
        {
            events.push(PulseTrain {
                at: Time::from_ps(at),
                end: Time::from_ps(end),
                pulses: Arc::from(pulses),
            });
        }
        previous_start = Some(at);
        previous_end = end;
    }
    ok.then_some(events)
}

fn end_of(at: u64, pulses: &[(bool, u64)]) -> Option<u64> {
    let mut t = at;
    for &(_, ps) in pulses {
        t = t.checked_add(ps)?;
    }
    Some(t)
}
