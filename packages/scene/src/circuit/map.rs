//! How the scene's dotted names reach the engine's flat ones, for a live session to resolve a
//! ref such as `@nano.D13` without guessing at names.

use std::collections::{BTreeMap, BTreeSet};

use super::Circuit;
use crate::diagnostic::Findings;
use crate::model::ParamKind;
use crate::syntax;

/// Every instance the reader built, by its dotted path.
#[derive(Clone, Debug, Default)]
pub struct RefMap {
    pub parts: BTreeMap<String, MapPart>,
    /// The scene's own instances, in the scene's order.
    pub top: Vec<String>,
    /// Nets `net.floating` leaves out of lint and of a live session. The engine still reports
    /// them. A part lists those pins in `open`, and the net stays out while no scene wire
    /// reaches it and every other pin on it, other than a hole, belongs to that part or a part
    /// inside it. A hole that only seats that pin, with nothing else in its strip, does not
    /// reach the net. A scene wire, another part's pin, or a wire to a hole on the net still
    /// warns.
    pub quiet_floating: BTreeSet<String>,
    /// `(code, engine_pin_ref)` pairs a composite part accepts by design through
    /// `accepted_warnings`, such as `("rating.supply_low", "#board__led.pin.VCC")`.
    pub quiet_warnings: BTreeSet<(String, String)>,
    /// The scene's `network`, when it has one.
    pub network: Option<crate::network::NetworkMap>,
}

#[derive(Clone, Debug, Default)]
pub struct MapPart {
    /// The catalog id, or the path the file names it by.
    pub ty: String,
    pub children: Vec<String>,
    /// Each pin with the engine net it sits on. `None` for a pin on no simulated net.
    pub pins: BTreeMap<String, Option<String>>,
    /// The engine parts this instance's own model writes.
    pub engine: Vec<EnginePart>,
    /// The part file's `readings`, such as an LED's `lit`.
    pub readings: BTreeMap<String, Reading>,
    /// Hole pin names, when this part is a board other parts plug into.
    pub holes: Vec<String>,
    /// Each param its part file declares, by name. A part with children hands its own params
    /// to them, so it lists none.
    pub params: BTreeMap<String, MapParam>,
}

/// A param as a live session sees it: whether `set` changes it while the session runs, and
/// the range a value must fall in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapParam {
    /// A number param's unit, as the part file writes it, such as `1` or `ohm`. Empty for a
    /// choice, bool or a file.
    pub unit: String,
    /// The declaring part's `format`, which gates format-specific prefixes such as `c` (format 8).
    pub format: u32,
    /// A boolean param (`"bool": true`).
    pub is_bool: bool,
    /// The value is at least this, from `min`.
    pub min: Option<f64>,
    /// The value is at most this, from `max`.
    pub max: Option<f64>,
    /// The value is above this, from `min_exclusive`.
    pub above: Option<f64>,
    /// The value is below this, from `max_exclusive`.
    pub below: Option<f64>,
    /// Allowed increment from the lower bound (or 0 when unbounded below), from `step`.
    pub step: Option<f64>,
    /// `"live": true`: `set` changes it while the session runs, as a person turns a knob.
    pub live: bool,
    /// The flat engine part name this live param targets (such as `pot1` or `us__u1`), when
    /// live and simulated.
    pub engine: Option<String>,
    /// The engine part field `sets` targets (without its leading `/` or body prefix), when
    /// present.
    pub field: Option<String>,
    /// This field's index in `orbe_engine::netlist::live_fields` (`Device::INPUTS` order),
    /// when live.
    pub input_index: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct EnginePart {
    /// The flat name, such as `nano__mcu`.
    pub name: String,
    pub kind: String,
    pub pins: BTreeMap<String, String>,
}

/// A reading a part states, such as `lit` while `i` is above 2 mA.
#[derive(Clone, Debug)]
pub struct Reading {
    /// The engine quantity it reads, such as `i`.
    pub of: String,
    pub above: Option<Amount>,
}

#[derive(Clone, Debug)]
pub struct Amount {
    pub value: f64,
    pub unit: String,
}

impl Circuit<'_> {
    pub(super) fn map(&mut self, nets: &BTreeMap<usize, String>) -> RefMap {
        let mut map = RefMap::default();
        for inst in 1..self.insts.len() {
            let path = self.insts[inst].dotted();
            if self.insts[inst].path.len() == 1 {
                map.top.push(path.clone());
            }
            let mut part = MapPart {
                children: self.insts[inst].children.keys().cloned().collect(),
                ..MapPart::default()
            };
            if let Some(file) = self.part(inst) {
                part.ty.clone_from(&file.label);
                part.readings = self.readings(file.file);
                if let Some(board) = &file.holes {
                    part.holes = board.strips.iter().flatten().cloned().collect();
                }
                let active = self.insts[inst].dropped.is_none() && self.built.contains_key(&inst);
                let flat = self.insts[inst].flat();
                let live_target =
                    |sets: Option<&str>| -> (Option<String>, Option<String>, Option<usize>) {
                        let Some(sets) = sets else {
                            return (None, None, None);
                        };
                        let Ok(segs) = crate::params::tokens(sets) else {
                            return (None, sets.strip_prefix('/').map(str::to_string), None);
                        };
                        match segs.as_slice() {
                            [field] => {
                                let body = file.bodies.iter().find(|b| b.name.is_none());
                                let engine = (active && body.is_some()).then(|| flat.clone());
                                let input_index = body.and_then(|b| {
                                    orbe_engine::netlist::live_fields(&b.kind)
                                        .iter()
                                        .position(|f| *f == *field)
                                });
                                (engine, Some((*field).to_string()), input_index)
                            }
                            [body_name, field] => {
                                let body = file
                                    .bodies
                                    .iter()
                                    .find(|b| b.name.as_deref() == Some(*body_name));
                                let engine = (active && body.is_some())
                                    .then(|| format!("{flat}__{body_name}"));
                                let input_index = body.and_then(|b| {
                                    orbe_engine::netlist::live_fields(&b.kind)
                                        .iter()
                                        .position(|f| *f == *field)
                                });
                                (engine, Some((*field).to_string()), input_index)
                            }
                            _ => (None, sets.strip_prefix('/').map(str::to_string), None),
                        }
                    };
                for decl in &file.params {
                    let is_live = decl.live.is_some();
                    let (engine, field, input_index) = if is_live {
                        live_target(decl.sets.as_deref())
                    } else {
                        (
                            None,
                            decl.sets
                                .as_deref()
                                .and_then(|sets| sets.strip_prefix('/'))
                                .map(str::to_string),
                            None,
                        )
                    };
                    let param = match &decl.kind {
                        ParamKind::Number { unit, range } => MapParam {
                            unit: unit.as_str().to_string(),
                            format: decl.format,
                            is_bool: false,
                            min: range.min,
                            max: range.max,
                            above: range.above,
                            below: range.below,
                            step: range.step,
                            live: is_live,
                            engine,
                            field,
                            input_index,
                        },
                        ParamKind::Bool => MapParam {
                            unit: String::new(),
                            format: decl.format,
                            is_bool: true,
                            min: None,
                            max: None,
                            above: None,
                            below: None,
                            step: None,
                            live: is_live,
                            engine,
                            field,
                            input_index,
                        },
                        ParamKind::Mac | ParamKind::Choice(_) | ParamKind::File(_) => {
                            MapParam::default()
                        }
                        ParamKind::Through => continue,
                    };
                    part.params.insert(decl.name.clone(), param);
                }
                for pin in &file.pins {
                    let net = self.pin_net(inst, &pin.name, nets);
                    part.pins.insert(pin.name.clone(), net);
                }
                if self.insts[inst].dropped.is_none() && self.built.contains_key(&inst) {
                    for body in &file.bodies {
                        let mut name = self.insts[inst].flat();
                        if let Some(body) = &body.name {
                            name = format!("{name}__{body}");
                        }
                        let pins = body
                            .pins
                            .iter()
                            .filter_map(|(engine, pin)| {
                                Some((engine.to_string(), self.pin_net(inst, pin, nets)?))
                            })
                            .collect();
                        part.engine.push(EnginePart {
                            name,
                            kind: body.kind.clone(),
                            pins,
                        });
                    }
                }
                // Each named LED of a multi-segment part is its own lamp, so `@disp.seg_a`
                // reads that segment the way `@led1` reads one LED. The part file's
                // readings apply to every segment.
                if part.readings.contains_key("lit") {
                    let flat = self.insts[inst].flat();
                    let prefix = format!("{flat}__");
                    let mut segments: Vec<EnginePart> = part
                        .engine
                        .iter()
                        .filter(|body| body.kind == "led")
                        .filter(|body| {
                            body.name
                                .strip_prefix(&prefix)
                                .is_some_and(|name| !name.is_empty() && !name.contains("__"))
                        })
                        .cloned()
                        .collect();
                    if segments.len() > 1 {
                        segments.sort_by(|a, b| a.name.cmp(&b.name));
                        for body in segments {
                            let name = body
                                .name
                                .strip_prefix(&prefix)
                                .expect("just filtered")
                                .to_string();
                            let mut child = MapPart {
                                ty: part.ty.clone(),
                                readings: part.readings.clone(),
                                engine: vec![body],
                                ..MapPart::default()
                            };
                            child.readings.remove("digit");
                            part.children.push(name.clone());
                            map.parts.insert(format!("{path}.{name}"), child);
                        }
                    }
                }
            }
            map.parts.insert(path, part);
        }
        // Pass 2: composite `Through` live forwarding, bottom-up so nested wrappers chain.
        // Skip a param whose name collides with a child, pin, or reading on the composite
        // (such as a joystick whose `x` and `y` params share names with its `x` and `y` pots).
        let mut order: Vec<usize> = (1..self.insts.len()).collect();
        order.sort_by_key(|&inst| std::cmp::Reverse(self.insts[inst].path.len()));
        for inst in order {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let Some(file) = self.part(inst) else {
                continue;
            };
            let parent_path = self.insts[inst].dotted();
            let mut forwarded: Vec<(String, MapParam)> = Vec::new();
            for decl in &file.params {
                if !matches!(decl.kind, ParamKind::Through) {
                    continue;
                }
                let collides = self.insts[inst].children.contains_key(&decl.name)
                    || file.pin(&decl.name).is_some()
                    || map
                        .parts
                        .get(&parent_path)
                        .is_some_and(|p| p.readings.contains_key(&decl.name));
                if collides {
                    continue;
                }
                let mut targets: Vec<MapParam> = Vec::new();
                for child_spec in &file.comp.parts {
                    let Some(&child_inst) = self.insts[inst].children.get(&child_spec.name) else {
                        continue;
                    };
                    if self.insts[child_inst].dropped.is_some() {
                        continue;
                    }
                    let child_path = self.insts[child_inst].dotted();
                    let Some(child_part) = map.parts.get(&child_path) else {
                        continue;
                    };
                    for prop in &child_spec.params {
                        if crate::model::passed(&prop.value) != Some(decl.name.as_str()) {
                            continue;
                        }
                        let Some(child_param) = child_part.params.get(&prop.key) else {
                            continue;
                        };
                        if child_param.live
                            && child_param.engine.is_some()
                            && child_param.field.is_some()
                        {
                            let dup = targets.iter().any(|existing| {
                                existing.engine == child_param.engine
                                    && existing.field == child_param.field
                            });
                            if !dup {
                                targets.push(child_param.clone());
                            }
                        }
                    }
                }
                if targets.len() == 1 {
                    forwarded.push((decl.name.clone(), targets.pop().expect("len is 1")));
                }
            }
            if !forwarded.is_empty()
                && let Some(parent) = map.parts.get_mut(&parent_path)
            {
                for (name, param) in forwarded {
                    parent.params.insert(name, param);
                }
            }
        }
        map
    }

    /// Resolves every composite part's `accepted_warnings` entries to exact
    /// `(code, "#<engine_part>.pin.<engine_pin>")` pairs. Invalid child parts or pins are
    /// reported as findings so `orbe check` refuses them.
    pub(super) fn quiet_warnings(&mut self) -> BTreeSet<(String, String)> {
        let mut quiet = BTreeSet::new();
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let accepted = match self.part(inst) {
                Some(part) if !part.accepted_warnings.is_empty() => part.accepted_warnings.clone(),
                _ => continue,
            };
            for entry in accepted {
                let mut cur = inst;
                let mut ok = true;
                for seg in &entry.pin.segs[..entry.pin.segs.len() - 1] {
                    if let Some(&child) = self.insts[cur].children.get(seg) {
                        cur = child;
                    } else {
                        self.out.push(
                            crate::diagnostic::Code::UnknownRef,
                            entry.span,
                            format!(
                                "`accepted_warnings` names `{}`, but `{}` has no child `{seg}`",
                                entry.pin.text,
                                self.insts[cur].dotted()
                            ),
                            "name a child part declared in `parts`".into(),
                        );
                        ok = false;
                        break;
                    }
                }
                if !ok || self.insts[cur].dropped.is_some() {
                    continue;
                }
                let pin_name = entry.pin.segs.last().expect("at least 2 segments");
                let mut engine_pins = Vec::new();
                self.collect_engine_pins(
                    cur,
                    pin_name,
                    entry.span,
                    &entry.pin.text,
                    &mut engine_pins,
                );
                for pin_ref in engine_pins {
                    quiet.insert((entry.code.clone(), pin_ref));
                }
            }
        }
        quiet
    }

    fn collect_engine_pins(
        &mut self,
        inst: usize,
        pin_name: &str,
        span: crate::source::Span,
        full_text: &str,
        out: &mut Vec<String>,
    ) {
        let Some(file) = self.part(inst) else {
            return;
        };
        let Some(pin) = file.pin(pin_name) else {
            let pins = file.pin_list();
            self.out.push(
                crate::diagnostic::Code::UnknownPin,
                span,
                format!("`accepted_warnings` names `{full_text}`, which has no pin `{pin_name}`"),
                format!("its pins: {pins}"),
            );
            return;
        };
        if !file.bodies.is_empty() {
            let flat = self.insts[inst].flat();
            for body in &file.bodies {
                let part_name = match &body.name {
                    Some(name) => format!("{flat}__{name}"),
                    None => flat.clone(),
                };
                for (engine_pin, part_pin) in &body.pins {
                    if part_pin == pin_name {
                        out.push(format!("#{part_name}.pin.{engine_pin}"));
                    }
                }
            }
            return;
        }
        if let crate::model::PinDef::Label(refs) = &pin.def {
            let refs = refs.clone();
            for r in refs {
                if r.segs.len() < 2 {
                    continue;
                }
                let mut cur = inst;
                let mut found = true;
                for seg in &r.segs[..r.segs.len() - 1] {
                    if let Some(&child) = self.insts[cur].children.get(seg) {
                        cur = child;
                    } else {
                        found = false;
                        break;
                    }
                }
                if found && self.insts[cur].dropped.is_none() {
                    let sub_pin = r.segs.last().expect("at least 2 segments");
                    self.collect_engine_pins(cur, sub_pin, span, full_text, out);
                }
            }
        }
    }

    fn pin_net(
        &mut self,
        inst: usize,
        pin: &str,
        nets: &BTreeMap<usize, String>,
    ) -> Option<String> {
        if self.insts[inst].dropped.is_some() {
            return None;
        }
        let key = *self.keys.get(&(inst, pin.to_string()))?;
        let root = self.find(key);
        nets.get(&root).cloned()
    }

    /// The part file's `readings`. The file already read once, so a second parse finds nothing
    /// new to report.
    fn readings(&self, file: crate::source::FileId) -> BTreeMap<String, Reading> {
        let mut quiet = Findings::default();
        let Some(tree) = syntax::parse(&self.project.sources, file, &mut quiet) else {
            return BTreeMap::new();
        };
        let Some(props) = tree.get("readings").and_then(|r| r.props()) else {
            return BTreeMap::new();
        };
        props
            .iter()
            .filter_map(|prop| {
                let of = prop.value.get("of")?.str()?.to_string();
                let above = prop.value.get("above").and_then(|a| {
                    Some(Amount {
                        value: a.get("value")?.number()?,
                        unit: a.get("unit")?.str()?.to_string(),
                    })
                });
                Some((prop.key.clone(), Reading { of, above }))
            })
            .collect()
    }
}
