//! A board parts are soldered to: a hole board or a printed circuit board. A part meets it by a
//! hole, as a breadboard, or by a footprint's pads. What the maker adds under the board is a
//! wire of kind `under`, between any two joints, or `bridge`, over neighbouring pads.
//!
//! The two boards differ only in where the copper comes from. A hole board's strips are the
//! board's own, less the scene's `cuts`. A printed board's are its nets, one strip each.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

use super::plug::{Contact, Leg, Seated, compose, rotation, round, turn};
use super::view::{Placement, placement};
use super::{Circuit, ROOT, mount};
use crate::diagnostic::Code;
use crate::model::{Pads, Plug, Scene, Wire};
use crate::source::FileId;
use crate::wiring::wire_allowance;

/// A leg further than this from its pad, once the part is centred on its footprint, does not fit.
const OFF_PAD_MM: f64 = 1.0;
/// Legs this long below their body bend.
const LIMP_MM: f64 = 3.0;
/// A leg no name puts on a pad goes into the pad it is over, within half the 2.54 mm pitch.
const REACH_MM: f64 = 1.27;
/// How far a trimmed leg stands out below the board.
const STUB_MM: f64 = 1.5;

/// What a viewer draws of the soldering, in the scene's frame, in mm.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Solder {
    /// `wire`, `bridge`, `cut` or `joint`.
    pub kind: &'static str,
    pub points: Vec<[f64; 3]>,
    /// The holes it is at, such as `hb.c4`, one per point.
    pub holes: Vec<String>,
    /// The scene's own names for a wire's ends, or the pin at a joint.
    pub ends: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// Names a design and a part give one terminal.
const SAME: [&[&str]; 10] = [
    &["k", "cathode", "neg"],
    &["a", "anode", "pos"],
    &["e", "emitter"],
    &["b", "base"],
    &["c", "collector"],
    &["g", "gate"],
    &["d", "drain"],
    &["s", "source"],
    &["vi", "vin", "in"],
    &["vo", "vout", "out"],
];

fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
    a == b
        || (SAME.iter()).any(|names| names.contains(&a.as_str()) && names.contains(&b.as_str()))
        // A chip's symbol lists each job of a pin, as `XTAL1/PB6`.
        || a.split('/').any(|job| job == b)
}

/// Each lead's place turned and moved onto the pads' places: the turn in degrees and the shift
/// that leave the least square distance.
fn pose(leads: &[[f64; 2]], pads: &[[f64; 2]], given: f64) -> (f64, [f64; 2]) {
    let n = leads.len() as f64;
    let mean = |v: &[[f64; 2]]| [0, 1].map(|k| v.iter().map(|p| p[k]).sum::<f64>() / n);
    let (from, to) = (mean(leads), mean(pads));
    let (mut dot, mut cross) = (0.0, 0.0);
    for (p, q) in leads.iter().zip(pads) {
        let (px, py) = (p[0] - from[0], p[1] - from[1]);
        let (qx, qy) = (q[0] - to[0], q[1] - to[1]);
        dot += px * qx + py * qy;
        cross += px * qy - py * qx;
    }
    let angle = if libm::hypot(dot, cross) < 1e-6 {
        given.to_radians()
    } else {
        libm::atan2(cross, dot)
    };
    let (s, c) = libm::sincos(angle);
    let shift = [
        to[0] - (from[0] * c - from[1] * s),
        to[1] - (from[0] * s + from[1] * c),
    ];
    (angle.to_degrees(), shift)
}

struct Pad {
    name: String,
    at: [f64; 3],
    under: bool,
}

impl Circuit<'_> {
    pub(super) fn solders(&self, inst: usize) -> bool {
        let holes = self.part(inst).and_then(|part| part.holes.as_ref());
        holes.is_some_and(|holes| holes.solder)
    }

    /// The copper of board `inst`, less what the scene cuts.
    pub(super) fn strips(&self, inst: usize) -> &[Vec<String>] {
        if let Some(cut) = self.cut_strips.get(&inst) {
            return cut;
        }
        let holes = self.part(inst).and_then(|part| part.holes.as_ref());
        holes.map_or(&[], |holes| &holes.strips)
    }

    /// Reads each scene part's `cuts`, before anything joins.
    pub(super) fn cut_copper(&mut self) {
        let project = self.project;
        for instance in &project.scene.comp.parts {
            let Some(first) = instance.cuts.first() else {
                continue;
            };
            let Some(&inst) = self.insts[ROOT].children.get(&instance.name) else {
                continue;
            };
            let Some(part) = self.part(inst) else {
                continue;
            };
            if !self.solders(inst) {
                self.out.push(
                    Code::Layout,
                    first.1,
                    format!("`{}` has no copper strips to cut", instance.name),
                    "`cuts` belongs on a hole board with strips, such as stripboard".into(),
                );
                continue;
            }
            for (hole, span) in &instance.cuts {
                if part.pin(hole).is_none() {
                    self.out.push(
                        Code::UnknownPin,
                        *span,
                        format!("`{}` has no hole `{hole}` to cut", instance.name),
                        "name a hole of the board, as row then column".into(),
                    );
                }
            }
            let strips = self.strips(inst).to_vec();
            self.cut_strips
                .insert(inst, crate::solder::cut(&strips, &instance.cuts));
        }
    }

    /// `scene.layout` for each leg or wire end in a hole whose copper is cut away.
    fn check_cut_holes(&mut self, scene: &Scene) {
        let mut at: Vec<(usize, String, crate::source::Span)> = Vec::new();
        for (inst, seated) in &self.seated {
            let name = self.insts[*inst].dotted();
            let part = scene.comp.parts.iter().find(|part| part.name == name);
            let Some(span) = part.map(|part| part.name_span) else {
                continue;
            };
            let legs = seated.contacts.iter();
            at.extend(legs.map(|leg| (leg.hole_key, format!("`{}`", leg.shown), span)));
        }
        for wire in &scene.comp.wires {
            for end in &wire.ends {
                if let Ok(Some(key)) = self.lookup(ROOT, end) {
                    at.push((key, self.wire_lead(ROOT, &wire.ends), end.span));
                }
            }
        }
        for (key, who, span) in at {
            let pin = &self.pins[key];
            let name = &self.insts[pin.inst].dotted();
            let board = (scene.comp.parts.iter()).find(|part| &part.name == name);
            if board.is_some_and(|b| b.cuts.iter().any(|(hole, _)| hole == &pin.name)) {
                let hole = self.hole_label(key);
                self.out.push(
                    Code::Layout,
                    span,
                    format!("{who} is in {hole}, where the copper is cut away"),
                    "cut the strip at a hole nothing is soldered in".into(),
                );
            }
        }
    }

    /// Checks what the scene cuts and solders under a board. The scene's wires then join it.
    pub(super) fn join_solder(&mut self, scene: &Scene) {
        self.check_cut_holes(scene);
        for wire in &scene.comp.wires {
            if !matches!(wire.kind, "under" | "bridge") {
                continue;
            }
            let keys = wire
                .ends
                .each_ref()
                .map(|r| self.lookup(ROOT, r).ok().flatten());
            let [Some(a), Some(b)] = keys else { continue };
            let on = [a, b].map(|key| self.joint(key));
            if let Some(k) = on.iter().position(Option::is_none) {
                self.out.push(
                    Code::Wires,
                    wire.ends[k].span,
                    format!("`{}` is no joint under a solder board", wire.ends[k].text),
                    format!("a wire of kind \"{}\" joins two holes, or two pins soldered into holes, of a hole board or a circuit board; leave the kind out for a jumper", wire.kind),
                );
                continue;
            }
            if wire.kind == "under" {
                continue;
            }
            if self.bridged(a, b).is_none() {
                self.out.push(
                    Code::Wires,
                    wire.span,
                    format!("a bridge from `{}` to `{}` does not run along one row or one column of one board", wire.ends[0].text, wire.ends[1].text),
                    "write one bridge per straight run, or use { \"kind\": \"under\" } for an insulated wire".into(),
                );
            }
        }
    }

    /// The solder board hole `key` is, or that the leg of pin `key` is soldered into.
    fn joint(&self, key: usize) -> Option<usize> {
        if self.pins[key].hole {
            return self.solders(self.pins[key].inst).then_some(key);
        }
        let filled = self.filled_by(key);
        filled
            .into_iter()
            .find(|&hole| self.solders(self.pins[hole].inst))
    }

    /// Every pad a bridge from `a` to `b` covers.
    pub(super) fn bridged(&self, a: usize, b: usize) -> Option<Vec<usize>> {
        let (a, b) = (self.joint(a)?, self.joint(b)?);
        let inst = self.pins[a].inst;
        if inst != self.pins[b].inst {
            return None;
        }
        let run = crate::solder::run(&self.pins[a].name, &self.pins[b].name)?;
        (run.into_iter())
            .map(|hole| self.keys.get(&(inst, hole)).copied())
            .collect()
    }

    /// Seats a part on a footprint. Its pose is the one that brings its named leads nearest their
    /// pads, and every other leg goes into the pad under it.
    pub(super) fn seat_pads(
        &mut self,
        plug: &Plug,
        pads: &Pads,
        trees: &mut BTreeMap<FileId, Value>,
        taken: &mut BTreeMap<usize, String>,
    ) -> Option<Seated> {
        let inst = *self.insts[ROOT].children.get(&plug.name)?;
        self.part(inst)?;
        let board_name = &plug.hole.segs[0];
        let board = self.insts[ROOT].children.get(board_name).copied();
        let place = |tree: &Value| placement(&tree["layout"][board_name.as_str()]);
        let board_at = place(&self.tree(trees, self.project.scene.file));
        // A breadboard's part names one pin and its hole.
        let holes = board.and_then(|b| self.part(b)?.holes.as_ref());
        if holes.is_some_and(|holes| !holes.solder) {
            self.out.push(
                Code::Layout,
                plug.span,
                "`on` names one pin and the hole its leg goes into".to_string(),
                "write \"on\": { \"<pin>\": \"<board>.<hole>\" }".to_string(),
            );
            return None;
        }
        let (Some(board), Some(board_at)) = (board.filter(|&b| self.solders(b)), board_at) else {
            self.out.push(
                Code::Layout,
                plug.hole.span,
                format!("`{board_name}` is no placed board with pads"),
                "a footprint is on a circuit board that `parts` names and `layout` places with \"at\"".into(),
            );
            return None;
        };
        let all = self.pads(board);
        // Each named lead with the pads it may go to.
        let leads = self.leads(inst, trees, true);
        let mut wanted: Vec<(usize, String)> = Vec::new();
        let mut footprints: BTreeSet<&str> = BTreeSet::new();
        match pads {
            Pads::Numbers => {
                let print = plug.hole.segs[1].as_str();
                footprints.insert(print);
                for (k, lead) in leads.iter().enumerate() {
                    let pad = format!("{print}_{}", lead.lead);
                    let own = self.pins[lead.pin_key].inst == inst;
                    if own && all.iter().any(|p| p.name == pad) {
                        wanted.push((k, pad));
                    }
                }
            }
            Pads::Named(named) => {
                for (pin, span, hole) in named {
                    let shown = format!("{}.{pin}", plug.name);
                    let pad = &hole.segs[1];
                    footprints.insert(pad.rsplit_once('_').map_or(pad, |(print, _)| print));
                    let before = wanted.len();
                    let found = all.iter().any(|p| &p.name == pad);
                    let mine = leads.iter().enumerate().filter(|(_, l)| l.shown == shown);
                    wanted.extend(mine.filter(|_| found).map(|(k, _)| (k, pad.clone())));
                    if wanted.len() == before {
                        self.out.push(
                            Code::UnknownPin,
                            *span,
                            format!("no lead `{shown}` meets a pad `{board_name}.{pad}`"),
                            "name a pin of the part and a pad of the board, as \"anode\": \"pcb.D1_2\"".into(),
                        );
                        return None;
                    }
                }
            }
        }
        if wanted.is_empty() {
            let print = &plug.hole.segs[1];
            self.out.push(
                Code::Layout,
                plug.span,
                format!("no lead of `{}` has the number of a pad of `{print}`", plug.name),
                format!("name its pins, as \"{}\": {{ \"on\": {{ \"<pin>\": \"{board_name}.{print}_1\", \"<pin>\": \"{board_name}.{print}_2\" }} }}", plug.name),
            );
            return None;
        }
        let of = |name: &str| -> Vec<&Pad> { all.iter().filter(|pad| pad.name == name).collect() };
        let under = of(&wanted[0].1).iter().all(|pad| pad.under);
        let flip = if under { -1.0 } else { 1.0 };
        let flat = |lead: &Leg| [lead.tip[0], lead.tip[1] * flip];
        let middle = |of: Vec<[f64; 2]>| {
            let n = of.len() as f64;
            [0, 1].map(|k| of.iter().map(|p| p[k]).sum::<f64>() / n)
        };
        // First each pad's middle, then each lead on the nearest place of its own pad.
        let names: BTreeSet<&String> = wanted.iter().map(|(_, pad)| pad).collect();
        let (from, to): (Vec<_>, Vec<_>) = (names.iter())
            .map(|name| {
                let on = wanted.iter().filter(|(_, pad)| pad == *name);
                let leads = on.map(|(k, _)| flat(&leads[*k])).collect();
                let pads = of(name).iter().map(|pad| [pad.at[0], pad.at[1]]).collect();
                (middle(leads), middle(pads))
            })
            .unzip();
        let (mut angle, mut shift) = pose(&from, &to, plug.turn);
        let put = |lead: &Leg, angle: f64, shift: [f64; 2]| {
            let (s, c) = libm::sincos(angle.to_radians());
            let [x, y] = flat(lead);
            [x * c - y * s + shift[0], x * s + y * c + shift[1]]
        };
        let far = |pad: &Pad, at: [f64; 2]| libm::hypot(pad.at[0] - at[0], pad.at[1] - at[1]);
        let nearest = |name: &str, at: [f64; 2]| {
            (of(name)
                .into_iter()
                .min_by(|a, b| far(a, at).total_cmp(&far(b, at))))
            .expect("a pad found above")
        };
        for _ in 0..3 {
            let (from, to): (Vec<_>, Vec<_>) = (wanted.iter())
                .map(|(k, name)| {
                    let pad = nearest(name, put(&leads[*k], angle, shift));
                    (flat(&leads[*k]), [pad.at[0], pad.at[1]])
                })
                .unzip();
            (angle, shift) = pose(&from, &to, plug.turn);
        }
        let mut worst = (0.0, String::new());
        for (k, name) in &wanted {
            let at = put(&leads[*k], angle, shift);
            let off = far(nearest(name, at), at);
            if off > worst.0 {
                worst = (off, leads[*k].shown.clone());
            }
        }
        // The legs no name placed, in the pad each is over.
        for (k, lead) in leads.iter().enumerate() {
            if wanted.iter().any(|(w, _)| *w == k) || !lead.down {
                continue;
            }
            let at = put(lead, angle, shift);
            let near = (all.iter()).min_by(|a, b| far(a, at).total_cmp(&far(b, at)));
            if let Some(pad) = near.filter(|pad| far(pad, at) <= REACH_MM) {
                wanted.push((k, pad.name.clone()));
            }
        }
        let strips = self.strips(board).to_vec();
        let part = self.part(board)?;
        let functions = part.holes.as_ref().map(|h| h.functions.clone())?;
        let mut doubts = Vec::new();
        // Long wire legs bend to their pads, as a resistor's do.
        let bends = leads.len() <= 3 && leads.iter().all(|leg| leg.tip[2] < -LIMP_MM);
        if worst.0 > OFF_PAD_MM && !bends {
            doubts.push((
                format!("`{}` ends {:.1} mm from its pad on `{board_name}`, so `{}` does not fit that footprint as it is", worst.1, worst.0, plug.name),
                "bend its legs, or check that this is the part the board was drawn for".to_string(),
            ));
        }
        let mine: BTreeSet<String> = leads.iter().map(|l| l.shown.clone()).collect();
        let bare = |shown: &str| shown.rsplit('.').next().unwrap_or(shown).to_string();
        let mut contacts = Vec::new();
        let mut told = BTreeSet::new();
        for (k, name) in &wanted {
            let lead = &leads[*k];
            let key = self.keys[&(board, name.clone())];
            if let Some(what) = functions.get(name)
                && !same_name(what, &bare(&lead.shown))
                && let Some(other) = mine.iter().find(|pin| same_name(what, &bare(pin)))
                && told.insert(name)
            {
                doubts.push((
                    format!("the board's design calls pad `{name}` {what}, and `{}` puts its {} there, not its {}", plug.name, bare(&lead.shown), bare(other)),
                    "turn the part, or name each pin's pad in `on`".to_string(),
                ));
            }
            if let Some(holder) = taken.get(&key).filter(|h| **h != plug.name) {
                self.out.push(
                    Code::Layout,
                    plug.span,
                    format!(
                        "`{}` meets pad {board_name}.{name}, which `{holder}` already holds",
                        lead.shown
                    ),
                    "a footprint takes one part".into(),
                );
                return None;
            }
            taken.insert(key, plug.name.clone());
            contacts.push(Contact {
                board,
                hole: name.clone(),
                hole_key: key,
                pin_key: lead.pin_key,
                leaf: lead.leaf.clone(),
                shown: lead.shown.clone(),
                strip: strips.iter().position(|strip| strip.contains(name)),
            });
        }
        // A pad with copper on it and no lead, on a footprint this part fills.
        let empty: Vec<&str> = (all.iter())
            .filter(|pad| {
                let print = pad.name.rsplit_once('_').map_or("", |(print, _)| print);
                footprints.contains(print)
                    && !wanted.iter().any(|(_, name)| *name == pad.name)
                    && strips
                        .iter()
                        .any(|strip| strip.len() > 1 && strip.contains(&pad.name))
            })
            .map(|pad| pad.name.as_str())
            .collect();
        if !empty.is_empty() {
            doubts.push((
                format!("`{}` leaves pad {} of its footprint empty, and the board joins it to other parts", plug.name, empty.join(", ")),
                "check that this is the part the board was drawn for".to_string(),
            ));
        }
        let z = if under {
            0.0
        } else {
            nearest(&wanted[0].1, [0.0; 2]).at[2]
        };
        let turned = rotation([0.0, 0.0, board_at.rotate[2]]);
        let moved = turn(&turned, [shift[0], shift[1], z]);
        let whole = compose(&turned, &rotation([0.0, 0.0, angle]));
        let degrees = libm::atan2(whole[1][0], whole[0][0]).to_degrees();
        Some(Seated {
            placement: Placement {
                at: [0, 1, 2].map(|k| round(board_at.at[k] + moved[k])),
                rotate: [if under { 180.0 } else { 0.0 }, 0.0, round(degrees)],
            },
            parted: None,
            contacts,
            doubts,
        })
    }

    /// Board `inst` is a printed one, whose copper joins what its design means to join.
    pub(super) fn printed(&self, inst: usize) -> bool {
        self.solders(inst)
            && (self.part(inst)).is_some_and(|p| {
                p.pins
                    .iter()
                    .all(|p| crate::facts::row_column(&p.name).is_none())
            })
    }

    /// Every place of every pad of board `inst`, in its frame.
    fn pads(&self, inst: usize) -> Vec<Pad> {
        let Some(part) = self.part(inst) else {
            return Vec::new();
        };
        let tree = self.part_tree(part);
        let mut by_lead: BTreeMap<u64, &str> = BTreeMap::new();
        for pin in &part.pins {
            let leads = tree["pins"][&pin.name].as_array();
            let leads = leads.into_iter().flatten().filter_map(Value::as_u64);
            by_lead.extend(leads.map(|lead| (lead, pin.name.as_str())));
        }
        (self.anchors_of(part).iter())
            .filter_map(|anchor| {
                Some(Pad {
                    name: (*by_lead.get(&anchor["lead"].as_u64()?)?).to_string(),
                    at: super::footprint::three(&anchor["at"])?,
                    under: anchor["axis"][2].as_f64()? < 0.0,
                })
            })
            .collect()
    }

    /// Where a seated part's own legs are trimmed, in its frame, on a board they go through.
    pub(super) fn trim(&self, inst: usize) -> Option<f64> {
        let contact = self.seated.get(&inst)?.contacts.first()?;
        let part = self
            .part(contact.board)
            .filter(|_| self.solders(contact.board))?;
        let top = self
            .holes(contact.board, part)
            .first()
            .map(|hole| hole.at[2])?;
        Some(-(top + STUB_MM))
    }

    /// The soldering as a viewer draws it: each joint, wire, bridge and cut, below its board.
    pub(super) fn soldering(&self) -> Vec<Solder> {
        let scene = &self.project.scene;
        let mut cache = mount::Cache::default();
        let mut out = Vec::new();
        let mut below = |key: usize| -> Option<[f64; 3]> {
            let mouth = self.placed_at(key, &mut cache).first().copied()?;
            let inst = self.pins[key].inst;
            let part = self.part(inst)?;
            let top = self
                .holes(inst, part)
                .iter()
                .map(|h| h.at[2])
                .fold(0.0, f64::max);
            Some([
                mouth[0],
                mouth[1],
                if mouth[2] < top {
                    mouth[2]
                } else {
                    mouth[2] - top
                },
            ])
        };
        for instance in &scene.comp.parts {
            let Some(&inst) = self.insts[ROOT].children.get(&instance.name) else {
                continue;
            };
            for (hole, _) in &instance.cuts {
                let key = self.keys.get(&(inst, hole.clone())).copied();
                if let Some((key, at)) = key.and_then(|key| Some((key, below(key)?))) {
                    out.push(Solder {
                        kind: "cut",
                        points: vec![at],
                        holes: vec![self.hole_label(key)],
                        ends: Vec::new(),
                        color: None,
                    });
                }
            }
        }
        let mut seen = BTreeSet::new();
        for contact in self.seated.values().flat_map(|s| &s.contacts) {
            // A printed board's own pads show its joints.
            let hole = crate::facts::row_column(&contact.hole).is_some();
            if self.solders(contact.board)
                && hole
                && seen.insert(contact.hole_key)
                && let Some(at) = below(contact.hole_key)
            {
                out.push(Solder {
                    kind: "joint",
                    points: vec![at],
                    holes: vec![self.hole_label(contact.hole_key)],
                    ends: vec![contact.shown.clone()],
                    color: None,
                });
            }
        }
        let mut mouths = mount::Cache::default();
        for plug in scene.plugs.iter().filter(|plug| plug.sockets) {
            let inst = self.insts[ROOT].children.get(&plug.name);
            for contact in inst
                .and_then(|i| self.seated.get(i))
                .into_iter()
                .flat_map(|s| &s.contacts)
            {
                out.push(Solder {
                    kind: "socket",
                    points: self
                        .placed_at(contact.hole_key, &mut mouths)
                        .first()
                        .copied()
                        .into_iter()
                        .collect(),
                    holes: vec![self.hole_label(contact.hole_key)],
                    ends: vec![plug.name.clone()],
                    color: None,
                });
            }
        }
        let tree = self.tree(&mut BTreeMap::new(), scene.file);
        for wire in &scene.comp.wires {
            let color = (tree["wires"].as_array().into_iter().flatten())
                .find(|w| w[0] == wire.ends[0].text && w[1] == wire.ends[1].text)
                .and_then(|w| w[2]["color"].as_str().map(str::to_string));
            let keys = self.solder_ends(wire, &mut below);
            if keys.is_empty() {
                continue;
            }
            out.push(Solder {
                kind: if wire.kind == "under" {
                    "wire"
                } else {
                    "bridge"
                },
                points: keys.iter().filter_map(|&key| below(key)).collect(),
                holes: keys.iter().map(|&key| self.hole_label(key)).collect(),
                ends: wire.ends.iter().map(|end| end.text.clone()).collect(),
                color,
            });
        }
        out
    }

    /// The holes a wire under the board runs between: the nearest two when a pin has several
    /// legs, or every pad of a bridge.
    fn solder_ends(
        &self,
        wire: &Wire,
        below: &mut dyn FnMut(usize) -> Option<[f64; 3]>,
    ) -> Vec<usize> {
        if !matches!(wire.kind, "under" | "bridge") {
            return Vec::new();
        }
        let keys = wire
            .ends
            .each_ref()
            .map(|r| self.lookup(ROOT, r).ok().flatten());
        let [Some(a), Some(b)] = keys else {
            return Vec::new();
        };
        if wire.kind == "bridge" {
            return self.bridged(a, b).unwrap_or_default();
        }
        let [a, b] = [a, b].map(|key| {
            let holes = if self.pins[key].hole {
                vec![key]
            } else {
                self.filled_by(key)
            };
            let places = holes
                .into_iter()
                .filter_map(|hole| Some((hole, below(hole)?)));
            places.collect::<Vec<_>>()
        });
        let apart = |p: [f64; 3], q: [f64; 3]| libm::hypot(p[0] - q[0], p[1] - q[1]);
        let pairs = a.iter().flat_map(|a| b.iter().map(move |b| (a, b)));
        let near = pairs.min_by(|x, y| apart(x.0.1, x.1.1).total_cmp(&apart(y.0.1, y.1.1)));
        near.map_or(Vec::new(), |(a, b)| vec![a.0, b.0])
    }
}

/// Holes named one by one as runs along a row or a column, such as `c8 to q8`.
fn runs(holes: &[&str]) -> Vec<String> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for &hole in holes {
        let next = |last: &str| crate::solder::run(last, hole).is_some_and(|run| run.len() == 2);
        match out.last_mut() {
            Some((from, last))
                if next(last) && (from == last || crate::solder::run(from, hole).is_some()) =>
            {
                *last = hole;
            }
            _ => out.push((hole, hole)),
        }
    }
    let show = |(a, b): (&str, &str)| {
        if a == b {
            a.into()
        } else {
            format!("{a} to {b}")
        }
    };
    out.into_iter().map(show).collect()
}

/// What a person cuts and solders, in the order they do it, from a scene's boards.
pub fn solder_list(netlist: &super::Netlist) -> String {
    use crate::facts::row_column;
    let view = &netlist.view;
    let of = |kind: &str| {
        view.solder
            .iter()
            .filter(|m| m.kind == kind)
            .collect::<Vec<_>>()
    };
    let mut out = String::new();
    let mut section = |title: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            out += &format!("{title}\n");
            lines.iter().for_each(|line| out += &format!("  {line}\n"));
        }
    };
    let boards: BTreeSet<&str> = netlist
        .seats
        .iter()
        .map(|seat| seat.board.as_str())
        .collect();
    let hole_board = |board: &str| {
        netlist
            .seats
            .iter()
            .any(|s| s.board == board && row_column(&s.hole).is_some())
    };
    section(
        "Hold the board",
        (boards.iter().filter(|b| hole_board(b)))
            .map(|b| format!("{b}: parts' side up, row a is at the bottom and column 1 on the left. Turn it over front to back to cut and solder: column 1 stays left and row a is at the top"))
            .collect(),
    );
    let cuts: Vec<&str> = of("cut").iter().map(|m| m.holes[0].as_str()).collect();
    let bare = |hole: &str| hole.rsplit('.').next().unwrap_or(hole).to_string();
    let cuts: Vec<String> = cuts.iter().map(|hole| bare(hole)).collect();
    section(
        "Cut the copper at these holes, before any part goes in",
        runs(&cuts.iter().map(String::as_str).collect::<Vec<_>>()),
    );
    let mut held: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for m in of("socket") {
        held.entry(&m.ends[0]).or_default().push(bare(&m.holes[0]));
    }
    section(
        "Solder female headers in these holes first, and push the part in last",
        (held.iter())
            .map(|(part, holes)| {
                let mut holes: Vec<&str> = holes.iter().map(String::as_str).collect();
                holes.sort_by_key(|h| row_column(h).map(|(r, c)| (r.to_string(), c)));
                format!("{part}: {}", runs(&holes).join(", "))
            })
            .collect(),
    );
    let mut parts = Vec::new();
    for instance in &view.instances {
        let mut legs: Vec<(&str, &str)> = (netlist.seats.iter())
            .filter_map(|s| {
                Some((
                    s.pin.strip_prefix(&instance.name)?.strip_prefix('.')?,
                    s.hole.as_str(),
                ))
            })
            .collect();
        if legs.is_empty() {
            continue;
        }
        let values: String = [("resistance", "ohm"), ("capacitance", "F")]
            .iter()
            .filter_map(|(key, unit)| Some((instance.params.get(*key)?.as_f64()?, unit)))
            .map(|(value, unit)| format!(", {}", crate::si_amount(value, unit)))
            .collect();
        // A part with many legs is placed by the ones at its corners.
        let all = legs.len();
        let place = |hole: &str| row_column(hole).map(|(row, column)| (row.to_string(), column));
        if all > 8
            && let Some(places) = legs.iter().map(|l| place(l.1)).collect::<Option<Vec<_>>>()
        {
            let rows = (
                places.iter().map(|p| &p.0).min(),
                places.iter().map(|p| &p.0).max(),
            );
            let columns = (
                places.iter().map(|p| p.1).min(),
                places.iter().map(|p| p.1).max(),
            );
            let corner = |p: &(String, u32)| {
                [rows.0, rows.1].contains(&Some(&p.0))
                    && [columns.0, columns.1].contains(&Some(p.1))
            };
            let keep: Vec<bool> = places.iter().map(corner).collect();
            let mut keep = keep.iter();
            legs.retain(|_| *keep.next().unwrap_or(&true));
        }
        let shown: Vec<String> = legs
            .iter()
            .map(|(pin, hole)| format!("{pin} {hole}"))
            .collect();
        let rest = if legs.len() < all {
            format!(", {all} legs in all")
        } else {
            String::new()
        };
        parts.push(format!(
            "{} ({}{values}): {}{rest}",
            instance.name,
            instance.part,
            shown.join(", ")
        ));
    }
    section("Put in and solder each part, by its legs' holes", parts);
    let line = |m: &&Solder| {
        format!(
            "{} to {}: {} to {}",
            bare(&m.holes[0]),
            bare(&m.holes[m.holes.len() - 1]),
            m.ends[0],
            m.ends[1]
        )
    };
    section(
        "Join neighbouring pads with solder or bare wire",
        of("bridge").iter().map(line).collect(),
    );
    let mm = |m: &Solder| {
        let (a, b) = (m.points[0], m.points[1]);
        libm::hypot(a[0] - b[0], a[1] - b[1]) * wire_allowance("under").slack
    };
    section(
        "Solder these insulated wires on the copper side",
        of("wire")
            .iter()
            .map(|m| format!("{}, about {:.0} mm", line(m), mm(m) + 10.0))
            .collect(),
    );
    section(
        "Put these wires through from the parts' side, and solder both ends below",
        (view.wires.iter())
            .filter(|w| w.kind == "jumper")
            .filter(|w| {
                boards
                    .iter()
                    .any(|b| w.ends.iter().any(|e| e.starts_with(&format!("{b}."))))
            })
            .map(|w| w.ends.join(" to "))
            .collect(),
    );
    out
}
