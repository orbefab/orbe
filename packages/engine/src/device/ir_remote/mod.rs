//! The `ir_remote` infrared remote transmitter (zero electrical pins).

pub(crate) mod model;

use std::collections::BTreeMap;

use serde::Deserialize;

use orbe_model::{Device, Fields, Value as FieldValue};

use super::{EventSpec, Events, FieldSpec, Row, resolve_events};
use crate::active::native::{Native, Quiet};
use crate::active::{Chip, Core, Takes};
use crate::netlist::json::{ParseCtx, PinMap, resolve_pins};
use crate::netlist::{NetId, PartId};

pub(crate) const DC_PATHS: [(usize, usize); 0] = [];

pub(crate) const KEY: EventSpec = EventSpec {
    name: "key",
    field: "keys",
    fields: &[
        ("code", FieldSpec::Int { max: 255 }),
        ("down", FieldSpec::Bool),
    ],
};

pub(crate) const ROW: Row = Row::new(&[KEY]);

pub(crate) fn chip(part: PartId, dev: &IrRemote) -> Chip {
    let params = [("address", FieldValue::Int(i64::from(dev.address)))];
    let device = model::IrRemote::new(&Fields::new(&params)).expect("u8 fits address");
    Chip {
        part: Some(part),
        outputs: Vec::new(),
        watches: Vec::new(),
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: Takes::default(),
        core: Core::Device(Box::new(Native::new(device, Quiet, 0))),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Nec,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyDef {
    pub code: u8,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IrRemote {
    pub pins: [NetId; 0],
    pub protocol: Protocol,
    pub address: u8,
    pub events: Events,
    pub keymap: BTreeMap<String, KeyDef>,
}

impl IrRemote {
    pub const PINS: [&'static str; 0] = [];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireIrRemote {
    pub(crate) name: String,
    #[serde(default)]
    pins: PinMap,
    protocol: Protocol,
    address: u8,
    #[serde(default)]
    keys: Vec<WireKey>,
    #[serde(default)]
    keymap: BTreeMap<String, KeyDef>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireKey {
    t_ps: u64,
    code: i64,
    down: bool,
}

pub(crate) fn resolve_ir_remote(ctx: ParseCtx<'_>, wire: WireIrRemote) -> Option<IrRemote> {
    let pins = resolve_pins(ctx.name, IrRemote::PINS, &wire.pins.0, ctx.nets, ctx.out);
    let wires = wire
        .keys
        .into_iter()
        .map(|k| {
            (
                k.t_ps,
                vec![
                    ("code".into(), FieldValue::Int(k.code)),
                    ("down".into(), FieldValue::Bool(k.down)),
                ],
            )
        })
        .collect();
    let events = resolve_events(ctx.part, &KEY, wires, ctx.out);
    Some(IrRemote {
        pins: pins?,
        protocol: wire.protocol,
        address: wire.address,
        events: events?,
        keymap: wire.keymap,
    })
}
