//! How the scene's dotted names reach the engine's flat ones, for a live session to resolve a
//! ref such as `@nano.D13` without guessing at names.

use std::collections::{BTreeMap, BTreeSet};

use orbe_engine::diagnostic::Subject;

use super::{Circuit, ROOT};

/// The quantities an `accept` entry may name after a part, such as `backlight.i`.
const QUANTITIES: &[&str] = &["i", "ib", "ic", "id", "iin", "iout", "v", "p"];

/// The codes of the warnings a rating watches each engine quantity for, by the quantity's ref,
/// such as `#led1.i`, from [`orbe_engine::rated_quantities`].
pub(super) type Rated = BTreeMap<String, Vec<&'static str>>;
use crate::diagnostic::Findings;
use crate::model::ParamKind;
use crate::syntax;

/// Every instance the reader built, by its dotted path.
#[derive(Clone, Debug, Default)]
pub struct RefMap {
    pub parts: BTreeMap<String, MapPart>,
    /// The scene's own instances, in the scene's order.
    pub top: Vec<String>,
    /// Each warning a composite part accepts about its own design, then each the scene
    /// accepts as a build choice, in the order they are written.
    pub accepts: Vec<MapAccept>,
    /// The scene's `network`, when it has one.
    pub network: Option<crate::network::NetworkMap>,
    /// Engine net names reached by a scene wire, `ground`, or seated/mated contact.
    pub wired_nets: BTreeSet<String>,
    /// Engine net names touched by an unmodeled top-level part or unsimulated pin.
    pub unmodeled_nets: BTreeSet<String>,
}

/// A warning a part accepts about its own design, or the scene accepts on one of its parts.
#[derive(Clone, Debug, PartialEq)]
pub struct MapAccept {
    pub warning: String,
    /// The rule of the warning it accepts, such as `config_in_normal` for `chip.protocol`.
    /// `None` for a warning no rule splits.
    pub rule: Option<String>,
    /// The id or path of the part whose file holds it, for a part's own. `None` for the
    /// scene's.
    pub part: Option<String>,
    /// What it names, by its path from the scene, such as `board.led.VDD` or `lcd.VCC`.
    pub name: String,
    /// The engine refs it covers, such as `#board__led.pin.VDD` for a pin, `#mod__u` for a
    /// part or `#lcd__backlight.i` for a quantity.
    pub refs: BTreeSet<String>,
    pub why: String,
    /// The largest reading it accepts, in SI, with its text as written.
    pub up_to: Option<(f64, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct MapPart {
    /// The catalog id, or the path the file names it by.
    pub ty: String,
    /// Its `type` names a part file by path, one of the project's own.
    pub own: bool,
    pub children: Vec<String>,
    /// Each pin with the engine net it sits on. `None` for a pin on no simulated net.
    pub pins: BTreeMap<String, Option<String>>,
    /// The engine parts this instance's own model writes.
    pub engine: Vec<EnginePart>,
    /// The part file's `readings`, such as an LED's `lit`.
    pub readings: BTreeMap<String, Reading>,
    /// Hole pin names, when this part is a board other parts plug into.
    pub holes: Vec<String>,
    /// The engine nets a part that is not simulated is wired to, such as the resistor from a
    /// board's TX pin to its USB serial chip. Empty for a simulated part, whose `pins` say so,
    /// and for one that only joins what is wired to it, such as a header.
    pub left_out_on: BTreeSet<String>,
    /// What a maker does about each margin warning this part gives, from its file's `margin`.
    pub margin: Vec<crate::model::Margin>,
    /// Each param its part file declares, by name. A part with children hands its own params
    /// to them, so it lists none.
    pub params: BTreeMap<String, MapParam>,
    /// Why it joins nothing, such as "its `solder` is open".
    pub open: Option<String>,
    /// Its pins whose net has no engine part on it, as an unwired solder pad's, with a number for
    /// that net. Any other pin with no engine net leads to a part orbe leaves out.
    pub loose: BTreeMap<String, usize>,
    /// Key name to `(code, printed_label)` on an `ir_remote` part.
    pub keymap: BTreeMap<String, (u8, String)>,
}

/// A param as a live session sees it: whether `set` changes it while the session runs, and
/// the range a value must fall in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapParam {
    /// A number param's unit, as the part file writes it, such as `1` or `ohm`. Empty for a
    /// choice, bool or a file.
    pub unit: String,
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
    /// From `step`. With unit `1`, the increment the value takes from the lower bound, or from 0
    /// when unbounded below. With another unit, how far a page's slider moves.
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
    /// The instance's own pin each engine pin is.
    pub own_pins: BTreeMap<String, String>,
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
                own: self.insts[inst].own,
                open: self.insts[inst].open.as_ref().map(|open| open.why.clone()),
                children: self.insts[inst].children.keys().cloned().collect(),
                ..MapPart::default()
            };
            if let Some(file) = self.part(inst) {
                part.ty.clone_from(&file.label);
                part.readings = self.readings(file.file);
                part.margin.clone_from(&file.margin);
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
                        ParamKind::Choice(_) | ParamKind::File(_) => MapParam::default(),
                        ParamKind::Through => continue,
                    };
                    part.params.insert(decl.name.clone(), param);
                }
                for pin in &file.pins {
                    let net = self.pin_net(inst, &pin.name, nets);
                    let key = self.keys[&(inst, pin.name.clone())];
                    if net.is_none()
                        && self.insts[inst].dropped.is_none()
                        && !self.unsimulated.contains_key(&key)
                    {
                        part.loose.insert(pin.name.clone(), self.find(key));
                    }
                    part.pins.insert(pin.name.clone(), net);
                    if self.insts[inst].dropped.is_some()
                        && !file.joins_only
                        && let Some(&key) = self.keys.get(&(inst, pin.name.clone()))
                    {
                        let root = self.find(key);
                        part.left_out_on.extend(nets.get(&root).cloned());
                    }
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
                            own_pins: (body.pins.iter())
                                .map(|(engine, pin)| (engine.to_string(), pin.to_string()))
                                .collect(),
                        });
                    }
                    if let Some(props) = file
                        .model
                        .as_ref()
                        .and_then(|m| m.get("keymap"))
                        .and_then(syntax::Node::props)
                    {
                        for prop in props {
                            if let (Some(code), Some(label)) = (
                                prop.value.get("code").and_then(syntax::Node::number),
                                prop.value.get("label").and_then(syntax::Node::str),
                            ) && code.fract() == 0.0
                                && (0.0..=255.0).contains(&code)
                            {
                                part.keymap
                                    .insert(prop.key.clone(), (code as u8, label.to_string()));
                            }
                        }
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
                            child.readings.remove(crate::word::DIGIT);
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
        let (root, wired, _) = self.lint_base();
        map.wired_nets = wired
            .into_iter()
            .filter_map(|r| nets.get(&r).cloned())
            .collect();
        map.unmodeled_nets = self.unmodeled_nets(&root, nets);
        map
    }

    /// Resolves every `accept` entry to the engine refs it covers: each composite part's own,
    /// then each the scene writes on its parts. A child, pin or quantity the part lacks, or one
    /// its warning can never be about, is a finding, so `orbe check` refuses it.
    pub(super) fn accepts(
        &mut self,
        nets: &BTreeMap<usize, String>,
        rated: Option<&Rated>,
    ) -> Vec<MapAccept> {
        let mut found = Vec::new();
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let entries = match self.part(inst) {
                Some(part) if !part.accept.is_empty() => part.accept.clone(),
                _ => continue,
            };
            let label = self.part(inst).map(|part| part.label.clone());
            for entry in entries {
                if let Some(refs) = self.accepted_refs(inst, &entry, nets, rated) {
                    found.push(self.map_accept(inst, &entry, refs, label.clone()));
                }
            }
        }
        let scene: Vec<(String, Vec<crate::model::Accept>)> = self
            .project
            .scene
            .comp
            .parts
            .iter()
            .filter(|instance| !instance.accept.is_empty())
            .map(|instance| (instance.name.clone(), instance.accept.clone()))
            .collect();
        for (name, entries) in scene {
            let Some(&inst) = self.insts[ROOT].children.get(&name) else {
                continue;
            };
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            for entry in entries {
                if let Some(refs) = self.accepted_refs(inst, &entry, nets, rated) {
                    found.push(self.map_accept(inst, &entry, refs, None));
                }
            }
        }
        found
    }

    fn map_accept(
        &self,
        inst: usize,
        entry: &crate::model::Accept,
        refs: BTreeSet<String>,
        part: Option<String>,
    ) -> MapAccept {
        MapAccept {
            warning: entry.warning.clone(),
            rule: entry.rule.clone(),
            part,
            name: format!("{}.{}", self.insts[inst].dotted(), entry.pin.text),
            refs,
            why: entry.why.clone(),
            up_to: entry.up_to.clone(),
        }
    }

    /// The engine refs `entry` on `inst` covers, by what its warning can be about, as
    /// [`Subject::of`] lists it. A pin's warning covers each engine pin of the part the path ends
    /// on that sits on the pin's net as that part joins it, so a module's `VCC` covers its chip's
    /// supply pin, and never another pin the scene wires to it. A part's warning covers a child's
    /// engine parts, or the engine parts behind a pin, or for a check the reader makes, the part
    /// itself when nothing inside it is simulated. A net's warning covers the pin's net. A
    /// quantity's warning covers that quantity of the part, or of one entry of its model, as
    /// `rail.iout`, where `rated` says a rating watches it, or each one when the engine refused
    /// the netlist and `rated` is `None`. A code about a pin or a quantity
    /// takes either. `None`, with a finding, when the path names nothing such a warning can be
    /// about, or a quantity several entries of the model rate, which it must name the entry of.
    fn accepted_refs(
        &mut self,
        inst: usize,
        entry: &crate::model::Accept,
        nets: &BTreeMap<usize, String>,
        rated: Option<&Rated>,
    ) -> Option<BTreeSet<String>> {
        let kinds = Subject::of(&entry.warning);
        if kinds.is_empty() {
            return None;
        }
        let quantity = kinds.contains(&Subject::Quantity);
        let code = entry.warning.as_str();
        let text = entry.pin.text.as_str();
        let segs = &entry.pin.segs;
        let mut cur = inst;
        let mut body: Option<String> = None;
        for (at, seg) in segs[..segs.len() - 1].iter().enumerate() {
            if let Some(&child) = self.insts[cur].children.get(seg) {
                cur = child;
                continue;
            }
            let entry_name = self
                .part(cur)
                .is_some_and(|file| file.bodies.iter().any(|b| b.name.as_ref() == Some(seg)));
            if quantity && at == segs.len() - 2 && entry_name {
                body = Some(seg.clone());
                break;
            }
            self.out.push(
                crate::diagnostic::Code::UnknownRef,
                entry.span,
                format!(
                    "`accept` names `{text}`, but `{}` has no child `{seg}`",
                    self.insts[cur].dotted()
                ),
                "name a child part declared in `parts`".into(),
            );
            return None;
        }
        if self.insts[cur].dropped.is_some() || self.insts[cur].open.is_some() {
            return None;
        }
        let last = segs.last().expect("a ref has a segment").clone();
        let flat = self.insts[cur].flat();
        let mut refs = BTreeSet::new();
        let about = match kinds {
            [Subject::Pin, Subject::Quantity] => "a pin or a quantity",
            [Subject::Pin] => "a pin",
            [Subject::Part] => "a part",
            [Subject::Net] => "a net",
            _ => "a quantity",
        };
        let hint = match kinds {
            [Subject::Pin, Subject::Quantity] => {
                "name the pin it warns on, such as `VCC`, or a quantity, such as `i` or `v`, or `<entry>.i` for one entry of its model"
            }
            [Subject::Pin] => {
                "name the pin it warns on, such as `VCC`, or `<child>.<pin>` for a child part's"
            }
            [Subject::Part] => "name a child part, or a pin of the part it warns about",
            [Subject::Net] => "name a pin on the net",
            _ => "name a quantity, such as `i`, or `<entry>.i` for one entry of its model",
        };
        let wrong = |this: &mut Self, what: String| {
            this.out.push(
                crate::diagnostic::Code::UnknownRef,
                entry.span,
                format!("`{code}` is about {about}, and `accept` names `{text}`, {what}"),
                hint.to_string(),
            );
        };
        let has_pin = self.part(cur).is_some_and(|file| file.pin(&last).is_some());
        let pin_kind = kinds.iter().copied().find(|k| *k != Subject::Quantity);
        if quantity && (body.is_some() || pin_kind.is_none() || !has_pin) {
            if !QUANTITIES.contains(&last.as_str()) {
                if pin_kind.is_none() {
                    wrong(self, "which is no quantity".into());
                    return None;
                }
            } else {
                let bodies: Vec<Option<String>> = self
                    .part(cur)
                    .map(|file| file.bodies.iter().map(|b| b.name.clone()).collect())
                    .unwrap_or_default();
                let mut entries = Vec::new();
                for name in bodies {
                    let r = match (&name, &body) {
                        (Some(name), Some(wanted)) if name != wanted => continue,
                        (Some(name), _) => format!("#{flat}__{name}.{last}"),
                        (None, _) => format!("#{flat}.{last}"),
                    };
                    let watched = rated.is_none_or(|rated| {
                        rated.get(&r).is_some_and(|codes| codes.contains(&code))
                    });
                    if watched {
                        entries.extend(name);
                        refs.insert(r);
                    }
                }
                if refs.is_empty() {
                    wrong(self, format!("and nothing in it rates `{last}`"));
                    return None;
                }
                if body.is_none() && refs.len() > 1 {
                    let some: Vec<String> =
                        entries.iter().map(|e| format!("`{e}.{last}`")).collect();
                    self.out.push(
                        crate::diagnostic::Code::UnknownRef,
                        entry.span,
                        format!(
                            "`accept` names `{text}`, which {} entries of `{}`'s model rate",
                            refs.len(),
                            self.insts[cur].dotted()
                        ),
                        format!("name one entry's, such as {}", some.join(" or ")),
                    );
                    return None;
                }
                return Some(refs);
            }
        }
        let subject =
            pin_kind.expect("a code not about a quantity alone is about a pin, part or net");
        if subject == Subject::Part
            && let Some(&child) = self.insts[cur].children.get(&last)
        {
            self.engine_parts_under(child, &mut refs);
            if refs.is_empty() && code.starts_with("scene.") {
                refs.insert(format!("#{}", self.insts[child].flat()));
            }
        } else {
            let Some(&key) = self.keys.get(&(cur, last.clone())).filter(|_| has_pin) else {
                if self.insts[cur].children.contains_key(&last) {
                    wrong(self, "a part".into());
                    return None;
                }
                let pins = self
                    .part(cur)
                    .map(|file| file.pin_list())
                    .unwrap_or_default();
                self.out.push(
                    crate::diagnostic::Code::UnknownPin,
                    entry.span,
                    format!("`accept` names `{text}`, which has no pin `{last}`"),
                    format!("its pins: {pins}"),
                );
                return None;
            };
            match subject {
                Subject::Net => {
                    if let Some(net) = nets.get(&self.find(key)) {
                        refs.insert(format!("#net.{net}"));
                    }
                }
                _ => {
                    let inside = self.joined_inside[key];
                    let mut pins = Vec::new();
                    self.engine_pins_on(cur, inside, &mut pins);
                    // A module with no chip is judged by its own pins, and an open pin is the
                    // part's own.
                    if ["rating.supply_reversed", "scene.unconnected"].contains(&code) {
                        refs.insert(format!("#{flat}.pin.{last}"));
                    }
                    for (part, pin) in pins {
                        refs.insert(match subject {
                            Subject::Part => format!("#{part}"),
                            _ => format!("#{part}.pin.{pin}"),
                        });
                    }
                    if refs.is_empty() && subject == Subject::Part && code.starts_with("scene.") {
                        let mut under = BTreeSet::new();
                        self.engine_parts_under(cur, &mut under);
                        if under.is_empty() {
                            refs.insert(format!("#{flat}"));
                        }
                    }
                }
            }
        }
        if refs.is_empty() {
            wrong(self, "which reaches no simulated one".into());
            return None;
        }
        Some(refs)
    }

    /// Each engine pin, as its engine part and pin, on the net `inside` as the parts join it,
    /// that `inst` or a part inside it writes.
    pub(super) fn engine_pins_on(
        &self,
        inst: usize,
        inside: usize,
        out: &mut Vec<(String, String)>,
    ) {
        if self.insts[inst].dropped.is_some() {
            return;
        }
        let flat = self.insts[inst].flat();
        for body in self.bodies(inst) {
            let part_name = match &body.name {
                Some(name) => format!("{flat}__{name}"),
                None => flat.clone(),
            };
            for (engine, part_pin) in &body.pins {
                let on = self
                    .keys
                    .get(&(inst, part_pin.clone()))
                    .is_some_and(|&key| self.joined_inside[key] == inside);
                if on {
                    out.push((part_name.clone(), engine.to_string()));
                }
            }
        }
        for &child in self.insts[inst].children.values() {
            self.engine_pins_on(child, inside, out);
        }
    }

    /// `#<engine part>` for each engine part `inst` or a part inside it writes.
    pub(super) fn engine_parts_under(&self, inst: usize, out: &mut BTreeSet<String>) {
        if let Some(file) = self.part(inst) {
            let flat = self.insts[inst].flat();
            for body in &file.bodies {
                match &body.name {
                    Some(name) => out.insert(format!("#{flat}__{name}")),
                    None => out.insert(format!("#{flat}")),
                };
            }
        }
        let children: Vec<usize> = self.insts[inst].children.values().copied().collect();
        for child in children {
            self.engine_parts_under(child, out);
        }
    }

    pub(super) fn pin_net(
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
