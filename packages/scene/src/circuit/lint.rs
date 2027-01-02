//! The lint rules: what a scene that checks is likely to have wrong or left unclear. Each rule
//! reads the checked circuit and pushes warnings. None of them blocks.

use orbe_engine::netlist::{Conduction, Model, NetId, Netlist};
use orbe_engine::{Gap, Lack, OpenPower};

use std::collections::{BTreeMap, BTreeSet};

use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::name::Ref;

use serde_json::Value;

use super::fit;
use super::footprint::{Aabb, BoxCache, Mat4, three};
use super::frame::Frame;
use super::plug::{Hole, Join};
use super::view::{Placement, placement};
use super::{Circuit, ROOT};
use crate::diagnostic::{Code, Findings, Lint};
use crate::model::{Instance, MateAs, Part, TypeRef, Wire};
use crate::name::and_list;
use crate::source::{FileId, Span};
use crate::syntax::{self, Node};

const RULES: [fn(&Scope, &mut Findings); 9] = [
    |s, out| s.circuit.part_files(out),
    unplaced,
    covered_hole,
    idle_wire,
    overlap,
    through_board,
    mesh_fit,
    moving_wire,
    unconnected,
];

/// The rules that read the chips' models, run after [`RULES`]. A chip left out for its missing
/// firmware leaves its nets with no load and its pins driving nothing, so these wait for it.
const CHIP_RULES: [fn(&Scope, &mut Findings); 1] = [floating];

/// The rules whose warnings a test judges, a build problem or an orbe limit, which every read
/// of a scene runs, so `orbe test` sees them as `orbe check` does. They read no layout.
const JUDGED_RULES: [fn(&Scope, &mut Findings); 3] = [shorted, no_model, unpowered];

/// [`JUDGED_RULES`] that read the chips' models, which wait for a missing firmware as
/// [`CHIP_RULES`] do.
const JUDGED_CHIP_RULES: [fn(&Scope, &mut Findings); 1] = [led_no_resistor];

/// The codes of the rules a lint skips while a chip's firmware is missing, as it names them.
/// These are [`CHIP_RULES`]' codes, and `scene.no_supply`, which a scene with any error skips.
pub(crate) const NEED_FIRMWARE: [&str; 3] =
    ["net.floating", "scene.led_no_resistor", "scene.no_supply"];

/// A top-level scene part with a known position (`on` or `at`) and its body boxes, computed once.
struct Placed<'p> {
    instance: &'p Instance,
    id: usize,
    part: &'p Part,
    placement: Placement,
    /// The board this part is seated on via `on`, or the part it is mated with or mounted on.
    board: Option<usize>,
    /// Body boxes in this part's own frame (mm, +Z up).
    local_boxes: Vec<Aabb>,
    /// Body boxes in the scene's world frame (mm, +Z up).
    world_boxes: Vec<Aabb>,
}

struct Scope<'c, 'p> {
    circuit: &'c Circuit<'p>,
    /// Each pin's net, as its root pin.
    root: Vec<usize>,
    /// Each net's name, by its root pin.
    nets: &'c BTreeMap<usize, String>,
    /// The nets a scene wire or the scene's `ground` reaches, by root pin.
    wired: BTreeSet<usize>,
    /// The scene's own instances, in its order, with their ids and parts.
    tops: Vec<(&'p Instance, usize, &'p Part)>,
    /// Placed top-level instances, in scene order, with their body footprints computed once.
    placed: Vec<Placed<'p>>,
    scene: Node,
    engine: &'c Netlist,
    /// `nets` and `engine` with each circuit's own ground on a net of its own, which tells two
    /// circuits apart.
    apart: (&'c BTreeMap<usize, String>, &'c Netlist),
    /// A part drawn in a board's hole while it is not seated: the board, the hole, the pin,
    /// and how to join that pin without claiming a hole something already holds.
    hovering: BTreeMap<String, (String, String, String, Join)>,
    /// The engine parts left out because their firmware is missing, by flat name.
    without_firmware: &'c BTreeSet<String>,
}

impl Scope<'_, '_> {
    fn pin_root(&self, inst: usize, pin: &str) -> usize {
        self.root[self.circuit.keys[&(inst, pin.to_string())]]
    }

    /// Whether `root` is the root pin of the engine's net `net`.
    fn on_net(&self, root: usize, net: NetId) -> bool {
        let name = self.nets.get(&root);
        name.is_some_and(|name| self.engine.net_name(net).as_str() == name)
    }

    /// The refs of a warning about `pin` of `inst`: the pin itself, as an `accept` entry on it
    /// covers it.
    fn pin_refs(&self, inst: usize, pin: &str) -> Vec<String> {
        vec![format!("#{}.pin.{pin}", self.circuit.insts[inst].flat())]
    }

    fn net_root(&self, name: &str) -> Option<usize> {
        self.nets
            .iter()
            .find(|(_, net)| *net == name)
            .map(|(root, _)| *root)
    }

    /// Whether `inst` or a part inside it is simulated.
    fn simulates(&self, inst: usize) -> bool {
        self.circuit.simulates_inst(inst)
    }

    /// Whether a wire of the scene, or a contact with another part, reaches a pin of `inst`.
    fn is_wired(&self, inst: usize, part: &Part) -> bool {
        (part.pins.iter()).any(|pin| self.wired.contains(&self.pin_root(inst, &pin.name)))
    }

    /// Whether the net of a pin of `inst` holds a pin of a part that neither holds `inst` nor
    /// sits in it.
    fn joins_another(&self, inst: usize, part: &Part) -> bool {
        let path = &self.circuit.insts[inst].path;
        let roots: BTreeSet<usize> = (part.pins.iter())
            .map(|pin| self.pin_root(inst, &pin.name))
            .collect();
        (self.circuit.pins.iter().enumerate()).any(|(key, pin)| {
            let other = &self.circuit.insts[pin.inst].path;
            roots.contains(&self.root[key]) && !path.starts_with(other) && !other.starts_with(path)
        })
    }

    /// A board holds its own supply and a chip, so it runs with nothing wired to it. A chip
    /// left out for its missing firmware is still the board's.
    fn runs_alone(&self, instance: &Instance) -> bool {
        let holds = |kind: fn(&Model) -> bool| {
            self.engine.parts().any(|(_, p)| {
                kind(&p.model) && self.top_named(p.name.as_str()).name == instance.name
            })
        };
        let unbuilt = self
            .without_firmware
            .iter()
            .any(|flat| self.top_named(flat).name == instance.name);
        holds(|m| matches!(m, Model::VoltageSource(_)))
            && (unbuilt || holds(|m| matches!(m, Model::Chip(_))))
    }

    /// The scene instance an engine part sits in, by the first segment of its flat name.
    fn top_named(&self, flat: &str) -> &Instance {
        let top = flat.split("__").next().unwrap_or(flat);
        self.tops
            .iter()
            .map(|(i, _, _)| *i)
            .find(|i| i.name == top)
            .expect("an engine part sits in a scene part")
    }
}

impl<'p> Circuit<'p> {
    pub(super) fn simulates_inst(&self, inst: usize) -> bool {
        let at = &self.insts[inst];
        at.dropped.is_none()
            && (self.part(inst).is_some_and(|p| p.model.is_some())
                || at.children.values().any(|&c| self.simulates_inst(c)))
    }

    /// Engine net names touched by an unmodeled top-level part (other than a holed board) or an
    /// unsimulated pin.
    pub(super) fn unmodeled_nets(
        &self,
        root: &[usize],
        nets: &BTreeMap<usize, String>,
    ) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for inst in (1..self.insts.len()).filter(|&i| self.insts[i].path.len() == 1) {
            let Some(file) = self.part(inst) else {
                continue;
            };
            let bare = !self.simulates_inst(inst) && (self.insts[inst].own || !file.joins_only);
            for pin in &file.pins {
                let key = self.keys[&(inst, pin.name.clone())];
                if bare || self.unsimulated.contains_key(&key) {
                    out.extend(nets.get(&root[key]).cloned());
                }
            }
        }
        out
    }

    /// Each pin's net as its root pin, the nets a scene wire, the scene's ground or a seated or
    /// mated contact reaches, and the scene's own instances with their ids and parts.
    #[allow(clippy::type_complexity)]
    pub(super) fn lint_base(
        &mut self,
    ) -> (
        Vec<usize>,
        BTreeSet<usize>,
        Vec<(&'p Instance, usize, &'p Part)>,
    ) {
        let root: Vec<usize> = (0..self.pins.len()).map(|k| self.find(k)).collect();
        let project = self.project;
        let scene = &project.scene;
        let reached = scene.comp.wires.iter().flat_map(|w| &w.ends);
        let ends: Vec<_> = reached.chain(&scene.comp.ground).collect();
        let contacts: Vec<usize> = self
            .seated
            .values()
            .flat_map(|s| &s.contacts)
            .flat_map(|c| [c.pin_key, c.hole_key])
            .chain(
                self.mated
                    .values()
                    .flat_map(|m| &m.contacts)
                    .flat_map(|c| [c.pin_key, c.other_key]),
            )
            .collect();
        // A seated or mated contact reaches its net only when a pin of another scene part is on
        // it. A lead alone in an empty strip joins nothing, as a pin with no wire does.
        let contacts: Vec<usize> = {
            let mut tops_on: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
            for (key, pin) in self.pins.iter().enumerate() {
                let inst = &self.insts[pin.inst];
                if let (false, None, Some(top)) = (pin.hole, &inst.dropped, inst.path.first()) {
                    tops_on.entry(root[key]).or_default().insert(top.as_str());
                }
            }
            contacts
                .into_iter()
                .filter(|key| tops_on.get(&root[*key]).is_some_and(|tops| tops.len() > 1))
                .collect()
        };
        let wired = ends
            .into_iter()
            .filter_map(|r| self.resolve(ROOT, r))
            .chain(contacts)
            .map(|key| root[key])
            .collect();
        let tops: Vec<_> = scene
            .comp
            .parts
            .iter()
            .map(|i| {
                let id = self.insts[ROOT].children[&i.name];
                (
                    i,
                    id,
                    self.part(id).expect("every part resolved when it checked"),
                )
            })
            .collect();
        (root, wired, tops)
    }

    /// [`JUDGED_RULES`], and [`JUDGED_CHIP_RULES`] unless a chip waits for its firmware. What
    /// [`doubtful_power`] finds goes to `doubts`, and what [`half_wired_i2c`] finds to `open_lines`.
    pub(super) fn judged_lint(
        &mut self,
        nets: &BTreeMap<usize, String>,
        engine: &Netlist,
        apart: Option<(&BTreeMap<usize, String>, &Netlist)>,
        out: &mut Findings,
        [doubts, open_lines]: [&mut Findings; 2],
    ) {
        let (root, wired, tops) = self.lint_base();
        let scope = Scope {
            circuit: &*self,
            root,
            nets,
            wired,
            tops,
            placed: Vec::new(),
            scene: Node {
                span: Span::start_of(self.project.scene.file),
                json: syntax::Json::Null,
            },
            engine,
            apart: apart.unwrap_or((nets, engine)),
            hovering: BTreeMap::new(),
            without_firmware: &self.without_firmware,
        };
        for rule in JUDGED_RULES {
            rule(&scope, out);
        }
        doubtful_power(&scope, doubts);
        half_wired_i2c(&scope, open_lines);
        if scope.without_firmware.is_empty() {
            for rule in JUDGED_CHIP_RULES {
                rule(&scope, out);
            }
        }
    }

    pub(super) fn lint(
        &mut self,
        nets: &BTreeMap<usize, String>,
        engine: &Netlist,
        out: &mut Findings,
    ) {
        let (root, wired, tops) = self.lint_base();
        let project = self.project;
        let scene = &project.scene;
        let tree = syntax::parse(&project.sources, scene.file, &mut Findings::default())
            .expect("the scene parsed when it checked");
        let hovering = self.hovering(&root);
        let mut trees = BTreeMap::new();
        let scene_val = tree.to_value();
        trees.insert(scene.file, scene_val.clone());
        let mut box_cache = BoxCache::default();
        let placed = tops
            .iter()
            .filter_map(|&(instance, id, part)| {
                let (place, board) = match self.seated.get(&id) {
                    Some(seated) => (
                        seated.placement,
                        seated.contacts.first().map(|contact| contact.board),
                    ),
                    None => match (self.mated.get(&id), self.mounted.get(&id)) {
                        (Some(mated), _) => (mated.placement, Some(mated.top)),
                        (None, Some(mounted)) => (mounted.placement, Some(mounted.top)),
                        (None, None) => (placement(&scene_val["layout"][&instance.name])?, None),
                    },
                };
                let local_boxes =
                    self.instance_boxes(id, &Mat4::IDENTITY, &mut trees, &mut box_cache);
                let to_world = Mat4::from_placement(place);
                let world_boxes = local_boxes.iter().map(|b| b.transform(&to_world)).collect();
                Some(Placed {
                    instance,
                    id,
                    part,
                    placement: place,
                    board,
                    local_boxes,
                    world_boxes,
                })
            })
            .collect();
        let scope = Scope {
            circuit: &*self,
            root,
            nets,
            wired,
            tops,
            placed,
            scene: tree,
            engine,
            apart: (nets, engine),
            hovering,
            without_firmware: &self.without_firmware,
        };
        for rule in RULES {
            rule(&scope, out);
        }
        if scope.without_firmware.is_empty() {
            for rule in CHIP_RULES {
                rule(&scope, out);
            }
        }
    }

    /// Net names `net.floating` leaves out, which the netlist's `open` lists. A part lists
    /// those pins in `open`. The net of one
    /// stays out while no scene wire reaches it and every other pin on it, other than a hole,
    /// belongs to that part or a part inside it. A hole that only seats that pin, with nothing
    /// else in its strip, does not reach the net. A scene wire, another part's pin, or a wire
    /// to a hole on the net still warns. The ground ref does not reach a net.
    pub(super) fn quiet_floating(&mut self, nets: &BTreeMap<usize, String>) -> BTreeSet<String> {
        let keys: Vec<usize> = self
            .project
            .scene
            .comp
            .wires
            .iter()
            .flat_map(|wire| &wire.ends)
            .filter_map(|end| self.lookup(ROOT, end).ok().flatten())
            .collect();
        let root_of: Vec<usize> = (0..self.pins.len()).map(|key| self.find(key)).collect();
        let reached: BTreeSet<usize> = keys.into_iter().map(|key| root_of[key]).collect();
        let mut quiet = BTreeSet::new();
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let open = match self.part(inst) {
                Some(part) if !part.open.is_empty() => part.open.clone(),
                _ => continue,
            };
            for pin_name in open {
                let Some(&key) = self.keys.get(&(inst, pin_name)) else {
                    continue;
                };
                let root = root_of[key];
                if reached.contains(&root) {
                    continue;
                }
                let contained = (0..self.pins.len()).all(|other| {
                    if root_of[other] != root {
                        return true;
                    }
                    let pin = &self.pins[other];
                    pin.hole
                        || self.insts[pin.inst].dropped.is_some()
                        || inside(self, pin.inst, inst)
                });
                if contained && let Some(name) = nets.get(&root) {
                    quiet.insert(name.clone());
                }
            }
        }
        quiet
    }
}

/// `inst` is `parent`, or a part inside it. The paths are segments, so `nano` does not
/// contain `nano2`.
fn inside(circuit: &Circuit, inst: usize, parent: usize) -> bool {
    let child = circuit.insts[inst].path.as_slice();
    let of = circuit.insts[parent].path.as_slice();
    child.len() >= of.len() && child[..of.len()] == of[..]
}

fn unplaced(s: &Scope, out: &mut Findings) {
    let layout = s.scene.get("layout");
    let unplaced: Vec<&Instance> = s
        .tops
        .iter()
        .filter(|(_, id, _)| {
            !s.circuit.seated.contains_key(id)
                && !s.circuit.mated.contains_key(id)
                && !s.circuit.mounted.contains_key(id)
        })
        .map(|(instance, _, _)| *instance)
        .filter(|i| layout.and_then(|l| l.get(&i.name)?.get("at")).is_none())
        .collect();
    if let Some(first) = unplaced.first() {
        let names: Vec<String> = unplaced.iter().map(|i| format!("`{}`", i.name)).collect();
        let names = and_list(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let message = if unplaced.len() == 1 {
            format!("{names} has no position, so the 3D page places it in a row for drawing only")
        } else {
            format!(
                "{names} have no position, so the 3D page places them in a row for drawing only"
            )
        };
        out.push(
            Code::Lint(Lint::Unplaced),
            first.name_span,
            message,
            format!(
                "place a part whose place matters in the scene's \"layout\", as \"{}\": {{ \"at\": [x, y, z] }} in mm",
                first.name
            ),
        );
    }
    for &(instance, _, _) in &s.tops {
        let Some((board, hole, pin, join)) = s.hovering.get(&instance.name) else {
            continue;
        };
        let turn = layout
            .and_then(|node| node.get(&instance.name))
            .and_then(|place| place.get("rotate"))
            .and_then(turned);
        let leg = format!("{}.{pin}", instance.name);
        let seat = match &turn {
            Some(turn) => format!(
                "\"{}\": {{ \"on\": {{ \"{pin}\": \"{board}.{hole}\" }}, \"rotate\": {turn} }}",
                instance.name
            ),
            None => format!(
                "\"{}\": {{ \"on\": {{ \"{pin}\": \"{board}.{hole}\" }} }}",
                instance.name
            ),
        };
        let hint = match join {
            Join::Seat => format!("seat it with \"on\", as {seat}"),
            Join::Contact(target) => format!(
                "join it with a contact wire, as [\"{leg}\", \"{target}\", {{ \"kind\": \"contact\" }}]"
            ),
            Join::Full => super::shared_hole_hint(&[]),
        };
        out.push(
            Code::Lint(Lint::Unplaced),
            instance.name_span,
            format!("`{leg}` is drawn in `{board}.{hole}` and joins nothing there"),
            hint,
        );
    }
}

/// `rotate` as written, when it is three numbers and not all zero.
fn turned(node: &Node) -> Option<String> {
    let items = node.items()?;
    if items.len() != 3 {
        return None;
    }
    let numbers: Vec<&str> = items.iter().filter_map(Node::raw_number).collect();
    if numbers.len() != 3 {
        return None;
    }
    let zero = items.iter().all(|item| item.number() == Some(0.0));
    if zero {
        return None;
    }
    Some(format!("[{}, {}, {}]", numbers[0], numbers[1], numbers[2]))
}

/// Two pins of one plugged part in one strip: the strip joins them, as a part plugged in along
/// a column instead of across it.
fn shorted(s: &Scope, out: &mut Findings) {
    for &(instance, id, _) in &s.tops {
        let Some(seated) = s.circuit.seated.get(&id) else {
            continue;
        };
        let mut strips: BTreeMap<(usize, usize), Vec<&super::plug::Contact>> = BTreeMap::new();
        for contact in &seated.contacts {
            if let Some(strip) = contact.strip {
                strips
                    .entry((contact.board, strip))
                    .or_default()
                    .push(contact);
            }
        }
        for ((board, strip), contacts) in strips {
            let mut pins: Vec<&str> = contacts.iter().map(|c| c.shown.as_str()).collect();
            pins.dedup();
            if pins.len() < 2 {
                continue;
            }
            let board = s.circuit.insts[board].dotted();
            let holes = s
                .circuit
                .part(s.circuit.insts[ROOT].children[&board])
                .and_then(|p| p.holes.as_ref())
                .map(|h| &h.strips[strip]);
            let span = holes.map_or_else(
                || board.clone(),
                |h| crate::holes::strip_text(h, &format!("{board}.")),
            );
            let shown: Vec<String> = pins.iter().map(|p| format!("`{p}`")).collect();
            // A part with nothing simulated inside, such as a pin header, is named by itself.
            let mut refs = BTreeSet::new();
            s.circuit.engine_parts_under(id, &mut refs);
            if refs.is_empty() {
                refs.insert(format!("#{}", s.circuit.insts[id].flat()));
            }
            out.push_about(
                Code::Lint(Lint::Shorted),
                instance.name_span,
                format!(
                    "{} sit in one strip, {span}, so the strip shorts them",
                    and_list(&shown.iter().map(String::as_str).collect::<Vec<_>>())
                ),
                seated.parted.clone().unwrap_or_default(),
                refs.into_iter().collect(),
            );
        }
    }
}

/// How far a hole's centre may sit inside the XY footprint of a circuit board, and of any other
/// body, before the body covers it. This is for a lead, which bends past an edge.
const LEAD_TOL_MM: [f64; 2] = [0.5, 0.5];
/// For a jumper, which a circuit board's edge stops at any hole centre it reaches, as the
/// ESP32-S3-DevKitC-1's antenna does over row g. Any other body may be round, and then it fills
/// only part of its box.
const JUMPER_TOL_MM: [f64; 2] = [0.0, 0.5];
/// For a hole a hint offers, which has to be clear of every body for sure.
const OFFER_TOL_MM: [f64; 2] = [0.0, 0.0];
/// A box this thin on a part that joins its own parts by traces is a circuit board.
const CIRCUIT_BOARD_MM: f64 = 2.0;
/// Height a jumper housing stands above the board (`HOUSING_MM - INSERT_MM` in
/// `packages/session/src/built/wire.rs`). A body raised past this on long leads (an LED at
/// 19.4 mm, an LDR at 23.9 mm) leaves room underneath and does not cover the hole.
const HOLE_HEADROOM_MM: f64 = 11.5;
/// Two bodies overlap when they intersect by more than this on all three axes, so parts sitting
/// flush against each other (or on a board's silkscreen) do not warn.
const OVERLAP_TOL_MM: f64 = 0.5;
/// How far a jumper's housing slides over a lead's tip (`INSERT_MM` in
/// `packages/session/src/built/wire.rs`).
const INSERT_MM: f64 = 2.5;

/// A breadboard hole a jumper or lead could not enter on a real bench: one used by a scene wire
/// end or a seated part's lead that another part's body covers, or one a leg fills while a scene
/// wire names that leg.
fn covered_hole(s: &Scope, out: &mut Findings) {
    let boards: Vec<&Placed> = s.placed.iter().filter(|p| p.part.holes.is_some()).collect();
    if boards.is_empty() {
        return;
    }
    let held = s.circuit.held_holes();
    let wire_nodes = s.scene.get("wires").and_then(Node::items);
    let scene_wires = &s.circuit.project.scene.comp.wires;

    for board in boards {
        let board_name = &board.instance.name;
        let holes = s.circuit.holes(board.id, board.part);
        if holes.is_empty() {
            continue;
        }
        let by_key: BTreeMap<usize, usize> = holes
            .iter()
            .enumerate()
            .map(|(idx, hole)| (hole.key, idx))
            .collect();
        let inv_board = Mat4::inverse_placement(board.placement);
        let others: Vec<(usize, &str, bool, Vec<Aabb>)> = s
            .placed
            .iter()
            .filter(|p| p.id != board.id)
            .map(|p| {
                let rel = inv_board.mul(&Mat4::from_placement(p.placement));
                let boxes = p.local_boxes.iter().map(|b| b.transform(&rel)).collect();
                let traces = p.part.comp.wires.iter().any(|wire| wire.kind == "trace");
                (p.id, p.instance.name.as_str(), traces, boxes)
            })
            .collect();

        let covering = |at: [f64; 3], skip: Option<usize>, tol: [f64; 2]| -> Option<&str> {
            for &(other_id, other_name, traces, ref boxes) in &others {
                if Some(other_id) == skip {
                    continue;
                }
                if boxes.iter().any(|b| {
                    let circuit_board = traces && b.max[2] - b.min[2] <= CIRCUIT_BOARD_MM;
                    let tol = tol[usize::from(!circuit_board)];
                    b.min[2] < at[2] + HOLE_HEADROOM_MM
                        && b.max[2] > at[2] - 0.1
                        && (0..2).all(|k| at[k] > b.min[k] + tol && at[k] < b.max[k] - tol)
                }) {
                    return Some(other_name);
                }
            }
            None
        };

        let clear_in_strip = |hole_key: usize| -> Vec<String> {
            let Some(strip) = s.circuit.strip_of(hole_key) else {
                return Vec::new();
            };
            strip
                .into_iter()
                .filter_map(|name| {
                    let &key = s.circuit.keys.get(&(board.id, name.clone()))?;
                    if held.contains(&key) {
                        return None;
                    }
                    let hole = &holes[*by_key.get(&key)?];
                    covering(hole.at, None, OFFER_TOL_MM)
                        .is_none()
                        .then(|| format!("{board_name}.{name}"))
                })
                .collect()
        };

        // Wire ends that land in a covered hole.
        for (wire_idx, wire) in scene_wires.iter().enumerate() {
            taken_hole(s, board.id, wire, &clear_in_strip, out);
            let is_contact = wire_nodes
                .and_then(|items| items.get(wire_idx))
                .and_then(Node::items)
                .and_then(|parts| parts.get(2))
                .and_then(|hint| hint.get("kind"))
                .and_then(Node::str)
                == Some("contact");
            for (end_idx, end) in wire.ends.iter().enumerate() {
                let Some(key) = s.circuit.lookup(ROOT, end).ok().flatten() else {
                    continue;
                };
                let Some(&hole_idx) = by_key.get(&key) else {
                    continue;
                };
                let skip = if is_contact {
                    wire.ends[1 - end_idx]
                        .segs
                        .first()
                        .and_then(|name| s.circuit.insts[ROOT].children.get(name).copied())
                } else {
                    None
                };
                let hole = &holes[hole_idx];
                let Some(coverer) = covering(hole.at, skip, JUMPER_TOL_MM) else {
                    continue;
                };
                let full = format!("{board_name}.{}", hole.name);
                let clear = clear_in_strip(hole.key);
                let hint = if clear.is_empty() {
                    format!(
                        "move the wire end off `{full}`, or move `{coverer}` so it does not cover `{full}`"
                    )
                } else {
                    format!(
                        "move the wire end from `{full}` to a clear hole in the same strip: {}",
                        clear.join(", ")
                    )
                };
                out.push(
                    Code::Lint(Lint::CoveredHole),
                    end.span,
                    format!(
                        "wire end `{full}` sits under `{coverer}`'s body, so a jumper cannot reach that hole"
                    ),
                    hint,
                );
            }
        }

        // Seated parts' leads that land in a hole another part's body covers.
        for &(instance, id, _) in &s.tops {
            let Some(seated) = s.circuit.seated.get(&id) else {
                continue;
            };
            let mut reported: BTreeSet<&str> = BTreeSet::new();
            for contact in &seated.contacts {
                if contact.board != board.id {
                    continue;
                }
                let Some(&hole_idx) = by_key.get(&contact.hole_key) else {
                    continue;
                };
                let hole = &holes[hole_idx];
                let Some(coverer) = covering(hole.at, Some(id), LEAD_TOL_MM) else {
                    continue;
                };
                if !reported.insert(coverer) {
                    continue;
                }
                let full = format!("{board_name}.{}", hole.name);
                // The same shift of every leg along its own strip leaves the circuit as it is.
                let seat = |key: usize, shift: [f64; 2]| {
                    let from = &holes[*by_key.get(&key)?];
                    holes.iter().find(|to| {
                        from.strip.is_some()
                            && to.strip == from.strip
                            && (0..2).all(|k| (to.at[k] - from.at[k] - shift[k]).abs() < 0.1)
                            && (!held.contains(&to.key)
                                || seated.contacts.iter().any(|own| own.hole_key == to.key))
                            && covering(to.at, Some(id), OFFER_TOL_MM).is_none()
                    })
                };
                let far = |to: &Hole| libm::hypot(to.at[0] - hole.at[0], to.at[1] - hole.at[1]);
                let clear = (holes.iter())
                    .filter(|to| to.strip == hole.strip)
                    .filter(|to| {
                        let shift = [to.at[0] - hole.at[0], to.at[1] - hole.at[1]];
                        (seated.contacts.iter()).all(|own| seat(own.hole_key, shift).is_some())
                    })
                    .min_by(|a, b| far(a).total_cmp(&far(b)));
                let name = &instance.name;
                let hint = match clear {
                    Some(to) => format!(
                        "move `{name}` so `{}` sits in `{board_name}.{}`, a clear hole in the same strip, or move `{coverer}` so it does not cover `{full}`",
                        contact.shown, to.name
                    ),
                    None => format!(
                        "move `{name}` or `{coverer}` so `{coverer}` does not cover `{full}`"
                    ),
                };
                out.push(
                    Code::Lint(Lint::CoveredHole),
                    instance.name_span,
                    format!(
                        "`{}` sits in `{full}`, which `{coverer}`'s body covers",
                        contact.shown
                    ),
                    hint,
                );
            }
        }
    }
}

/// Each end of `wire` on a part's leg that fills a hole of `board`. A person can run it only to
/// another hole of that strip. An end on a pin with a place outside a board, such as a screw
/// terminal, is free. So is one on a seated part that only joins wires, such as a pin header,
/// whose pins take a plug on top. A connector with a `mate` takes its plug there instead.
fn taken_hole(
    s: &Scope,
    board: usize,
    wire: &Wire,
    clear_in_strip: &dyn Fn(usize) -> Vec<String>,
    out: &mut Findings,
) {
    if wire.kind != "jumper" || s.circuit.idle(wire) {
        return;
    }
    for end in &wire.ends {
        let Some(key) = s.circuit.lookup(ROOT, end).ok().flatten() else {
            continue;
        };
        let inst = s.circuit.pins[key].inst;
        let header = |part: &Part| part.joins_only && part.mate.is_none();
        if s.circuit.seated.contains_key(&inst) && s.circuit.part(inst).is_some_and(header) {
            continue;
        }
        let filled = s.circuit.filled_by(key);
        let clear = |hole: &usize| clear_in_strip(*hole);
        let Some(hole) = (filled.iter().find(|hole| !clear(hole).is_empty()))
            .or(filled.first())
            .filter(|hole| s.circuit.pins[**hole].inst == board)
        else {
            continue;
        };
        out.push(
            Code::Lint(Lint::CoveredHole),
            end.span,
            format!(
                "{} ends in {}, which `{}` already holds",
                s.circuit.wire_lead(ROOT, &wire.ends),
                s.circuit.hole_label(*hole),
                end.text
            ),
            super::shared_hole_hint(&clear(hole)),
        );
    }
}

/// The wires that do nothing, in one warning, as a scene that writes one often writes many.
fn idle_wire(s: &Scope, out: &mut Findings) {
    let wires = &s.circuit.project.scene.comp.wires;
    let idle: Vec<&Wire> = wires.iter().filter(|wire| s.circuit.idle(wire)).collect();
    let Some(first) = idle.first() else {
        return;
    };
    let named: Vec<String> = (idle.iter().take(3))
        .map(|wire| s.circuit.wire_lead(ROOT, &wire.ends))
        .collect();
    let (message, hint) = if idle.len() == 1 {
        let message = format!("{} joins what the breadboard already joins", named[0]);
        (message, "leave it out")
    } else {
        let these = if idle.len() > 3 { ", such as " } else { ": " };
        let message = format!(
            "{} wires join what the breadboard already joins{these}{}",
            idle.len(),
            and_list(&named.iter().map(String::as_str).collect::<Vec<_>>())
        );
        (message, "leave them out")
    };
    out.push(Code::Lint(Lint::IdleWire), first.span, message, hint.into());
}

/// Two placed top-level parts whose bodies intersect in 3D space (excluding a part and the board
/// it is seated on or the part it is mated with, and a `fit: "mesh"` part, which `mesh_fit`
/// checks by its mesh).
fn overlap(s: &Scope, out: &mut Findings) {
    for (i, a) in s.placed.iter().enumerate() {
        for b in &s.placed[i + 1..] {
            if a.board == Some(b.id) || b.board == Some(a.id) {
                continue;
            }
            // A printed part's boxes wrap the hollow it holds parts in, so its mesh checks it.
            if a.part.mech.fit.is_some() || b.part.mech.fit.is_some() {
                continue;
            }
            let hits = a.world_boxes.iter().any(|ba| {
                b.world_boxes.iter().any(|bb| {
                    let o = ba.overlap(bb);
                    o[0] > OVERLAP_TOL_MM && o[1] > OVERLAP_TOL_MM && o[2] > OVERLAP_TOL_MM
                })
            });
            if !hits {
                continue;
            }
            let (Some(ua), Some(ub)) = (
                Aabb::union_all(&a.world_boxes),
                Aabb::union_all(&b.world_boxes),
            ) else {
                continue;
            };
            let o = ua.overlap(&ub);
            let (sep, axis) = if o[0] <= o[1] {
                (o[0].max(0.1), "X")
            } else {
                (o[1].max(0.1), "Y")
            };
            let sep = (sep * 10.0).ceil() / 10.0;
            let span: Span = b.instance.name_span;
            out.push(
                Code::Lint(Lint::Overlap),
                span,
                format!(
                    "`{}` and `{}` overlap in space",
                    a.instance.name, b.instance.name
                ),
                format!(
                    "move `{}` or `{}` in \"layout\" by at least {sep:.1} mm along {axis} so their bodies do not overlap",
                    a.instance.name, b.instance.name
                ),
            );
        }
    }
}

/// What is drawn through a breadboard, which nothing on a bench can do: the body of a part seated
/// on it, a pair [`overlap`] leaves out, and a jumper whose plug points down into it. Leads and
/// wire ends in its holes belong there. A plug that comes from the side is left out, as a person
/// slides that part away a little.
fn through_board(s: &Scope, out: &mut Findings) {
    let mut trees = BTreeMap::new();
    let mut boxes = BoxCache::default();
    let mut leads = BTreeMap::new();
    for board in s.placed.iter().filter(|p| p.part.holes.is_some()) {
        let to_board = Mat4::inverse_placement(board.placement);
        // Every placed part and each part inside it, with its frame in the board's.
        let mut frames: BTreeMap<usize, (&Placed, Mat4)> = BTreeMap::new();
        for top in &s.placed {
            let world = to_board.mul(&Mat4::from_placement(top.placement));
            let under = s.circuit.instance_frames(top.id, &world, &mut trees);
            if s.circuit.seated.contains_key(&top.id) && top.board == Some(board.id) {
                body_through(s, board, top, &under, &mut boxes, out);
            }
            frames.extend(under.into_iter().map(|(inst, frame)| (inst, (top, frame))));
        }
        wires_through(s, board, &frames, &mut leads, out);
    }
}

/// Of `top`, seated on `board`, and the parts inside it, the one whose body reaches deepest into
/// the board.
fn body_through(
    s: &Scope,
    board: &Placed,
    top: &Placed,
    under: &[(usize, Mat4)],
    cache: &mut BoxCache,
    out: &mut Findings,
) {
    let mut deepest: Option<(f64, usize)> = None;
    for (inst, frame) in under {
        let Some(part) = s.circuit.part(*inst) else {
            continue;
        };
        for body in s.circuit.part_body_boxes(part, cache) {
            let placed = body.transform(frame);
            let deep = (board.local_boxes.iter())
                .filter(|solid| placed.overlap(solid).iter().all(|&mm| mm > OVERLAP_TOL_MM))
                .map(|solid| solid.max[2] - placed.min[2])
                .fold(0.0, f64::max);
            if deep <= deepest.map_or(0.0, |(most, _)| most) {
                continue;
            }
            // A model that names no node for its legs has them in a box that holds their tips.
            let legs = s.circuit.anchors_of(part).iter().any(|anchor| {
                let tip = three(&anchor["at"]).filter(|_| anchor["kind"] == "leg");
                tip.is_some_and(|tip| {
                    (0..3).all(|k| {
                        tip[k] > body.min[k] - OVERLAP_TOL_MM
                            && tip[k] < body.max[k] + OVERLAP_TOL_MM
                    })
                })
            });
            if !legs {
                deepest = Some((deep, *inst));
            }
        }
    }
    let Some((deep, inst)) = deepest else {
        return;
    };
    let up = (deep * 10.0).ceil() / 10.0;
    let at = &s.circuit.insts[inst];
    let owner = s.circuit.parents()[inst];
    let inner = (s.circuit.part(owner))
        .and_then(|part| (part.comp.parts.iter()).find(|i| Some(&i.name) == at.path.last()));
    let hint = match inner {
        Some(inner) => format!(
            "raise `{}` by at least {up:.1} mm in the \"layout\" of `{}`",
            inner.name,
            s.circuit.insts[owner].dotted()
        ),
        None => {
            format!("raise the body in its model by at least {up:.1} mm over the tips of its legs")
        }
    };
    out.push(
        Code::Lint(Lint::Overlap),
        inner.map_or(top.instance.name_span, |inner| inner.name_span),
        format!(
            "`{}` goes through the breadboard `{}`",
            at.dotted(),
            board.instance.name
        ),
        hint,
    );
}

/// The jumpers of the scene, and of each part, whose plug points down into `board`, in one
/// warning for each file's wires. The viewer draws a wire between the two nearest leads of its
/// ends.
fn wires_through(
    s: &Scope,
    board: &Placed,
    frames: &BTreeMap<usize, (&Placed, Mat4)>,
    leads: &mut BTreeMap<FileId, Leads>,
    out: &mut Findings,
) {
    let scene = (ROOT, &s.circuit.project.scene.comp.wires);
    let inner = frames
        .keys()
        .filter_map(|&inst| Some((inst, &s.circuit.part(inst)?.comp.wires)));
    for (owner, wires) in std::iter::once(scene).chain(inner) {
        let mut through: Vec<(&Wire, &str)> = Vec::new();
        for wire in wires.iter().filter(|wire| wire.kind == "jumper") {
            let [from, to] = (wire.ends.each_ref()).map(|end| plugs(s, owner, end, frames, leads));
            let far = |a: &Plug, b: &Plug| -> f64 {
                let apart = [0, 1, 2].map(|k| a.at[k] - b.at[k]);
                apart.iter().map(|mm| mm * mm).sum()
            };
            let pairs = from.iter().flat_map(|a| to.iter().map(move |b| [a, b]));
            let Some(ends) = pairs.min_by(|a, b| far(a[0], a[1]).total_cmp(&far(b[0], b[1])))
            else {
                continue;
            };
            let sunk = ends.into_iter().find(|plug| {
                // `covered_hole` and `unplaced` speak of a scene wire on a leg in a hole.
                let told = owner == ROOT
                    && (s.circuit.seated.contains_key(&plug.top.id)
                        || s.hovering.contains_key(&plug.top.instance.name));
                !told && plug.sinks_into(&board.local_boxes)
            });
            if let Some(plug) = sunk {
                through.push((wire, &plug.top.instance.name));
            }
        }
        let Some(&(first, top)) = through.first() else {
            continue;
        };
        let lead = s.circuit.wire_lead(owner, &first.ends);
        let name = &board.instance.name;
        let message = match through.len() {
            1 => format!("{lead} goes through the breadboard `{name}`"),
            n => format!("{n} wires go through the breadboard `{name}`, such as {lead}"),
        };
        let [a, b] = &first.ends;
        let hint = if owner == ROOT {
            format!("seat `{top}` with \"on\", or place it clear of `{name}`")
        } else {
            format!(
                "a wire inside a part is a trace on its circuit board, so give {} its kind, as [\"{}\", \"{}\", {{ \"kind\": \"trace\" }}]",
                if through.len() == 1 { "it" } else { "each" },
                a.text,
                b.text
            )
        };
        out.push(Code::Lint(Lint::Overlap), first.span, message, hint);
    }
}

/// A lead a jumper's plug slides over, in a breadboard's frame.
struct Plug<'a> {
    top: &'a Placed<'a>,
    /// The lead's tip.
    at: [f64; 3],
    /// Out of the part along the lead, a unit vector.
    axis: [f64; 3],
}

impl Plug<'_> {
    /// Whether the plug points down and its middle line runs through one of `solids`.
    fn sinks_into(&self, solids: &[Aabb]) -> bool {
        const STEPS: u32 = 28;
        let on = |step: u32| {
            let along = f64::from(step) / f64::from(STEPS) * (INSERT_MM + HOLE_HEADROOM_MM);
            [0, 1, 2].map(|k| self.at[k] + self.axis[k] * (along - INSERT_MM))
        };
        self.axis[2] < -0.7
            && (0..=STEPS).map(on).any(|p| {
                solids.iter().any(|solid| {
                    (0..3).all(|k| {
                        p[k] > solid.min[k] + OVERLAP_TOL_MM && p[k] < solid.max[k] - OVERLAP_TOL_MM
                    })
                })
            })
    }
}

/// Each pin of a part with its leads, by tip and by the way out along the lead.
type Leads = BTreeMap<String, Vec<[[f64; 3]; 2]>>;

fn leads_of(circuit: &Circuit, part: &Part) -> Leads {
    let anchors = circuit.anchors_of(part);
    let tree = circuit.part_tree(part);
    let on = |numbers: &Value| {
        let numbers = numbers.as_array().into_iter().flatten();
        let anchors = numbers.filter_map(|lead| anchors.iter().find(|a| a["lead"] == *lead));
        (anchors.filter_map(|a| Some([three(&a["at"])?, three(&a["axis"])?]))).collect()
    };
    (tree["pins"].as_object().into_iter().flatten())
        .map(|(pin, numbers)| (pin.clone(), on(numbers)))
        .collect()
}

/// Each lead the wire end `end`, written in `owner`'s file, reaches.
fn plugs<'a>(
    s: &Scope,
    owner: usize,
    end: &crate::model::Ref,
    frames: &BTreeMap<usize, (&'a Placed<'a>, Mat4)>,
    leads: &mut BTreeMap<FileId, Leads>,
) -> Vec<Plug<'a>> {
    let key = s.circuit.lookup(owner, end).ok().flatten();
    let mut out = Vec::new();
    for key in key.into_iter().flat_map(|key| s.circuit.part_pins(key)) {
        let pin = &s.circuit.pins[key];
        let (Some(part), Some((top, frame))) = (s.circuit.part(pin.inst), frames.get(&pin.inst))
        else {
            continue;
        };
        let leads = (leads.entry(part.file)).or_insert_with(|| leads_of(s.circuit, part));
        let zero = frame.apply([0.0; 3]);
        for &[at, axis] in leads.get(&pin.name).into_iter().flatten() {
            let turned = frame.apply(axis);
            out.push(Plug {
                top,
                at: frame.apply(at),
                axis: [0, 1, 2].map(|k| turned[k] - zero[k]),
            });
        }
    }
    out
}

fn keepouts_under(
    circuit: &Circuit,
    inst: usize,
    world: &Frame,
    trees: &mut BTreeMap<FileId, Value>,
    out: &mut Vec<(String, String, fit::Obb)>,
) {
    let (part_idx, owner, children) = {
        let inst_at = &circuit.insts[inst];
        let owner = if inst_at.path.is_empty() {
            String::new()
        } else {
            inst_at.path.join(".")
        };
        let children: Vec<(String, usize)> = inst_at
            .children
            .iter()
            .map(|(name, &child)| (name.clone(), child))
            .collect();
        (inst_at.part, owner, children)
    };
    let Some(part_idx) = part_idx else {
        return;
    };
    let part = &circuit.project.parts[part_idx];
    let file = part.file;
    let owner = if owner.is_empty() {
        part.label.clone()
    } else {
        owner
    };
    let boxes: Vec<(String, [f64; 3], [f64; 3])> = part
        .mech
        .keepouts
        .iter()
        .map(|keep| (keep.name.clone(), keep.min, keep.max))
        .collect();
    for (name, min, max) in boxes {
        out.push((owner.clone(), name, fit::obb_of(min, max, world)));
    }
    if children.is_empty() {
        return;
    }
    let tree = circuit.tree(trees, file);
    for (name, child) in children {
        let place = placement(&tree["layout"][&name]).unwrap_or(Placement {
            at: [0.0; 3],
            rotate: [0.0; 3],
        });
        let next = world.then(&Frame::placed(place));
        keepouts_under(circuit, child, &next, trees, out);
    }
}

/// The cable of each mated pair: the side whose own connector is a plug. A real cable bends where
/// its model does not, so its body is left out of the fit, and its keepout still cuts the opening.
fn cables(s: &Scope) -> BTreeSet<usize> {
    let plug = |id: usize| {
        s.circuit
            .part(id)
            .and_then(|part| part.mate.as_ref())
            .is_some_and(|mate| mate.as_ == MateAs::Plug)
    };
    s.circuit
        .mated
        .iter()
        .filter_map(|(&mated, with)| {
            if plug(mated) {
                Some(mated)
            } else if with.target == with.top && plug(with.top) {
                Some(with.top)
            } else {
                None
            }
        })
        .collect()
}

/// Why a `fit: "mesh"` part's GLB gives nothing to check, as a warning's words.
fn unread(name: &str, why: fit::Unread) -> String {
    match why {
        fit::Unread::NotGlb => {
            format!("`{name}`'s GLB does not read as binary glTF, so its fit is not checked")
        }
        fit::Unread::Roots(count) => {
            format!("`{name}`'s GLB has {count} root nodes, not one, so its fit is not checked")
        }
        fit::Unread::RootTurn => format!(
            "`{name}`'s GLB root carries more than glTF's turn to +Y up, so its fit is not checked"
        ),
        fit::Unread::RootMesh => {
            format!("`{name}`'s GLB root node holds a mesh, so its fit is not checked")
        }
        fit::Unread::TooMany => format!(
            "`{name}`'s GLB places more than {} triangles, or reads more than {} corners and indices to place them, so its fit is not checked",
            fit::MOST_TRIANGLES,
            fit::MOST_READ
        ),
    }
}

/// What a `fit: "mesh"` part's GLB holds that the reader leaves out, as a warning's words.
fn left_out(name: &str, why: fit::Left) -> String {
    match why {
        fit::Left::Drawn => format!(
            "`{name}`'s GLB draws a mesh as neither triangles, strips, fans, points nor lines, so that mesh's fit is not checked"
        ),
        fit::Left::Unreadable => format!(
            "`{name}`'s GLB has a node or mesh this reader cannot follow, such as a compressed one, so its fit is not all checked"
        ),
        fit::Left::NotFinite => format!(
            "`{name}`'s GLB has triangles whose corners are not finite numbers, so they are not checked"
        ),
    }
}

/// `fit: "mesh"` parts: no mesh surface in another part's keepout, and no other part's body
/// inside the mesh. A part mounted on the mesh part, or that the mesh part hangs from, is checked
/// too: it touches only at the mount, and a touch is a fit. Left out: the cable of a mated pair,
/// and the body of another `fit: "mesh"` part, since boxes are no measure of a printed shape.
/// Every keepout is still checked.
fn mesh_fit(s: &Scope, out: &mut Findings) {
    let meshes: Vec<usize> = s
        .placed
        .iter()
        .enumerate()
        .filter(|(_, placed)| placed.part.mech.fit.is_some())
        .map(|(index, _)| index)
        .collect();
    if meshes.is_empty() {
        return;
    }
    let cables = cables(s);
    let mut glbs: BTreeMap<FileId, Option<Result<fit::Shape, fit::Unread>>> = BTreeMap::new();
    let mut checked: BTreeMap<FileId, Result<fit::Solids, fit::Flaw>> = BTreeMap::new();
    let mut trees = BTreeMap::new();
    let mut boxes = BoxCache::default();
    let shape_hint = "export the printed shape as closed solids under one root node that holds only glTF's -90 degree turn about X";
    for mesh_i in meshes {
        let mesh = &s.placed[mesh_i];
        let mesh_name = mesh.instance.name.as_str();
        let mesh_span = mesh.instance.name_span;
        let read = glbs.entry(mesh.part.file).or_insert_with(|| {
            s.circuit
                .glb_bytes(mesh.part)
                .map(|bytes| fit::mesh_triangles(&bytes))
        });
        if let Some(Ok(shape)) = read {
            for &why in &shape.left {
                out.push(
                    Code::Lint(Lint::FitUnchecked),
                    mesh_span,
                    left_out(mesh_name, why),
                    "export the printed shape as plain triangles with float corners, uncompressed"
                        .into(),
                );
            }
        }
        let problem = match read {
            None => Some(format!(
                "`{mesh_name}` is checked by its mesh, and has no GLB beside its part file"
            )),
            Some(Err(why)) => Some(unread(mesh_name, *why)),
            Some(Ok(shape)) if shape.tris.is_empty() => Some(format!(
                "`{mesh_name}`'s GLB has no triangles, so its fit is not checked"
            )),
            Some(Ok(_)) => None,
        };
        if let Some(problem) = problem {
            let hint = if matches!(read, Some(Err(fit::Unread::TooMany))) {
                "export the printed shape with fewer triangles, at a coarser tolerance"
            } else {
                shape_hint
            };
            out.push(
                Code::Lint(Lint::FitUnchecked),
                mesh_span,
                problem,
                hint.into(),
            );
            continue;
        }
        let Some(Ok(fit::Shape { tris: local, .. })) = read else {
            continue;
        };
        let solids = match checked
            .entry(mesh.part.file)
            .or_insert_with(|| fit::solids(local))
        {
            Ok(solids) => solids,
            Err(flaw) => {
                let (message, hint) = flawed(mesh_name, *flaw);
                out.push(Code::Lint(Lint::FitUnchecked), mesh_span, message, hint);
                continue;
            }
        };
        let case = fit::placed_case(solids, &Frame::placed(mesh.placement));
        for other in &s.placed {
            if other.id == mesh.id {
                continue;
            }
            if other.part.mech.fit.is_none() && !cables.contains(&other.id) {
                let placed = s.circuit.instance_node_boxes(
                    other.id,
                    Frame::placed(other.placement),
                    &mut trees,
                    &mut boxes,
                );
                let bodies: Vec<(usize, fit::Obb, Option<fit::Reach>)> = placed
                    .into_iter()
                    .filter_map(|(inst, frame, node)| {
                        let body = fit::obb_of_node(&node)?.placed(&frame);
                        Some((inst, body, fit::reach(&body, &case, true)))
                    })
                    .collect();
                if let Some(message) = body_clash(s, other.id, mesh_name, &bodies, &case) {
                    out.push(
                        Code::Lint(Lint::Fit),
                        other.instance.name_span,
                        message,
                        format!(
                            "rebuild the case from `orbe layout --json`, or move `{}`",
                            other.instance.name
                        ),
                    );
                }
            }
            let mut keepouts = Vec::new();
            keepouts_under(
                s.circuit,
                other.id,
                &Frame::placed(other.placement),
                &mut trees,
                &mut keepouts,
            );
            for (owner, name, solid) in keepouts {
                let (message, hint) = match fit::reach(&solid, &case, false) {
                    None => continue,
                    Some(fit::Reach::Depth(depth)) => {
                        let shown = fit::shown(depth);
                        let (faces, count) = face_names(fit::faces(&solid, &case, depth));
                        let those = if count == 1 {
                            "that face"
                        } else {
                            "those faces"
                        };
                        (
                            format!(
                                "`{mesh_name}` reaches {shown:.1} mm in from the {faces} of `{owner}`'s keepout `{name}`"
                            ),
                            format!(
                                "cut `{mesh_name}` back so none of it is in the keepout within {shown:.1} mm of {those}, rebuild the case from `orbe layout --json`, or move `{owner}`"
                            ),
                        )
                    }
                    Some(fit::Reach::Inside) => (
                        format!("`{mesh_name}` fills `{owner}`'s keepout `{name}`"),
                        format!("rebuild the case from `orbe layout --json`, or move `{owner}`"),
                    ),
                };
                out.push(Code::Lint(Lint::Keepout), mesh_span, message, hint);
            }
        }
    }
}

/// Why a `fit: "mesh"` part's triangles are not checked, and what to do, as a warning's words.
fn flawed(name: &str, flaw: fit::Flaw) -> (String, String) {
    let merge = "fuse the solids that touch or overlap into one solid before export, as a boolean union does";
    let (why, hint) = match flaw {
        fit::Flaw::Empty => (
            format!("`{name}`'s mesh has no face with area"),
            "export the printed shape as closed solids",
        ),
        fit::Flaw::Open(count) => (
            format!("`{name}`'s mesh is open at {}", edges(count)),
            "export the printed shape as closed solids",
        ),
        fit::Flaw::Turned(count) => (
            format!(
                "`{name}`'s mesh has {} where two faces turn opposite ways, as when a face is turned over",
                edges(count)
            ),
            "turn every face of each solid outward before export",
        ),
        fit::Flaw::Shared(count) => (
            format!(
                "`{name}`'s mesh has {} that more than two faces run along, as where two solids share an edge or a face, or a face is drawn twice",
                edges(count)
            ),
            "fuse solids that share an edge or a face into one solid before export, and draw each face once",
        ),
        fit::Flaw::Flat => (
            format!("`{name}`'s mesh has a shell that encloses no volume"),
            "export the printed shape as solids, not bare faces",
        ),
        fit::Flaw::Meet => (format!("`{name}`'s solids touch or overlap"), merge),
        fit::Flaw::Crosses => (
            format!("`{name}`'s mesh has a solid whose surface crosses or touches itself"),
            "repair that solid so its faces meet only along their shared edges, as a boolean union leaves them",
        ),
        fit::Flaw::Inward => (
            format!("`{name}`'s mesh has a shell that faces inward and is no hollow in a solid"),
            "turn every face of each solid outward before export",
        ),
        fit::Flaw::Within => (format!("`{name}` has a solid inside another solid"), merge),
    };
    (format!("{why}, so its fit is not checked"), hint.into())
}

fn edges(count: usize) -> String {
    if count == 1 {
        "1 edge".into()
    } else {
        format!("{count} edges")
    }
}

/// The line for a part whose body boxes, each with how far the case reaches into it, meet a
/// printed case. The part is inside the case's solid when each of its boxes is. Otherwise it
/// cuts as deep as its deepest box, where a box the case holds counts as deep as it must slide
/// to come out.
fn body_clash(
    s: &Scope,
    part: usize,
    mesh_name: &str,
    bodies: &[(usize, fit::Obb, Option<fit::Reach>)],
    case: &fit::Case,
) -> Option<String> {
    if !bodies.is_empty()
        && bodies
            .iter()
            .all(|(_, _, reach)| *reach == Some(fit::Reach::Inside))
    {
        let who = s.circuit.insts[part].path.join(".");
        return Some(format!("`{who}` is inside `{mesh_name}`'s solid"));
    }
    let (inst, mm) = bodies
        .iter()
        .filter_map(|(inst, body, reach)| match reach {
            None => None,
            Some(fit::Reach::Depth(depth)) => Some((*inst, *depth)),
            Some(fit::Reach::Inside) => Some((*inst, fit::depth(body, case))),
        })
        .reduce(|worst, next| if next.1 > worst.1 { next } else { worst })?;
    let who = s.circuit.insts[inst].path.join(".");
    Some(format!(
        "`{who}` cuts {:.1} mm into `{mesh_name}`",
        fit::shown(mm)
    ))
}

/// The faces [`fit::faces`] marks, in the keepout's own frame, as "-Z face" or "-X and -Z
/// faces", and how many there are.
fn face_names(faces: [[bool; 2]; 3]) -> (String, usize) {
    const NAMES: [[&str; 2]; 3] = [["-X", "+X"], ["-Y", "+Y"], ["-Z", "+Z"]];
    let names: Vec<&str> = (0..3)
        .flat_map(|k| {
            (0..2)
                .filter(move |&side| faces[k][side])
                .map(move |side| NAMES[k][side])
        })
        .collect();
    let noun = if names.len() == 1 { "face" } else { "faces" };
    (format!("{} {noun}", and_list(&names)), names.len())
}

fn scene_top(s: &Scope, inst: usize) -> Option<usize> {
    let name = s.circuit.insts[inst].path.first()?;
    s.tops
        .iter()
        .find(|(placed, _, _)| &placed.name == name)
        .map(|(_, id, _)| *id)
}

fn part_name<'a>(s: &'a Scope, id: usize) -> Option<&'a str> {
    s.tops
        .iter()
        .find(|(_, placed, _)| *placed == id)
        .map(|(inst, _, _)| inst.name.as_str())
}

/// The joint a part moves with, walking from a part up the mounts it hangs from.
fn moving_joint(s: &Scope, mut at: usize) -> Option<String> {
    for _ in 0..8 {
        let mounted = s.circuit.mounted.get(&at)?;
        if let Some(joint) = mounted.on_joint() {
            let owner = part_name(s, mounted.top)?;
            return Some(format!("{owner}.{joint}"));
        }
        at = mounted.top;
    }
    None
}

/// A wire to a part on a moving joint stays where it was drawn.
fn moving_wire(s: &Scope, out: &mut Findings) {
    if s.circuit.mounted.is_empty() {
        return;
    }
    for wire in &s.circuit.project.scene.comp.wires {
        let [a, b] = &wire.ends;
        let moving = [a, b].into_iter().find_map(|end| {
            let key = s.circuit.lookup(ROOT, end).ok().flatten()?;
            let top = scene_top(s, s.circuit.pins[key].inst)?;
            let joint = moving_joint(s, top)?;
            let who = part_name(s, top)?;
            Some((who.to_string(), joint))
        });
        let Some((who, joint)) = moving else {
            continue;
        };
        out.push(
            Code::Lint(Lint::MovingWire),
            wire.span,
            format!(
                "`{}` to `{}` is drawn at rest while `{who}` moves with `{joint}`",
                a.text, b.text
            ),
            format!(
                "`{joint}` turns after the wire is drawn, so the wire stays where it was routed"
            ),
        );
    }
}

/// A part with at most this many nets, such as a resistor, an LED or a transistor, uses each of
/// them, so an open one is likely a mistake. A board leaves most of its pins open, so on one
/// with more nets only its supply and ground pins count, [`unpowered`] and [`doubtful_power`].
const FEW_NETS: usize = 3;

/// The scene parts with a supply or a ground no wire feeds, from the netlist. A chip left out for
/// its missing firmware may feed or ground anything, so its part and the nets it is on count as
/// wired. With them, the nets a part with no engine model sits on, which may do the same, by root
/// pin.
fn open_power(s: &Scope) -> (Vec<OpenPower>, BTreeSet<usize>) {
    let unbuilt = |name: &str| {
        s.without_firmware
            .iter()
            .any(|flat| s.top_named(flat).name == name)
    };
    let mut pins: BTreeMap<String, BTreeSet<NetId>> = BTreeMap::new();
    let mut unknown: BTreeSet<usize> = BTreeSet::new();
    for &(instance, id, part) in &s.tops {
        if part.holes.is_some() || part.joins_only {
            continue;
        }
        let nets = part.pins.iter().filter_map(|pin| {
            let key = s.circuit.keys.get(&(id, pin.name.clone()))?;
            Some(s.root[*key])
        });
        if s.simulates(id) && !unbuilt(&instance.name) {
            let nets = net_ids(s.nets, s.engine, nets);
            pins.entry(instance.name.clone()).or_default().extend(nets);
        } else {
            unknown.extend(nets);
        }
    }
    let on_unknown = net_ids(s.nets, s.engine, unknown.iter().copied());
    let gaps: Vec<Gap> = gaps(s).into_iter().map(|(gap, _)| gap).collect();
    let mut open = orbe_engine::open_power(s.engine, &pins, &on_unknown, &gaps);
    open.retain(|part| !unbuilt(&part.part));
    (open, unknown)
}

/// The engine's nets with these root pins.
fn net_ids(
    nets: &BTreeMap<usize, String>,
    engine: &Netlist,
    roots: impl Iterator<Item = usize>,
) -> BTreeSet<NetId> {
    let ids: BTreeMap<&str, NetId> = (engine.nets())
        .map(|(id, name)| (name.as_str(), id))
        .collect();
    roots
        .filter_map(|root| ids.get(nets.get(&root)?.as_str()).copied())
        .collect()
}

/// The nets of a part's own simulated pins, each by its root pin and the first pin on it.
fn own_nets<'p>(s: &Scope<'_, 'p>, id: usize, part: &'p Part) -> Vec<(usize, &'p str)> {
    let mut nets: Vec<(usize, &str)> = Vec::new();
    for pin in &part.pins {
        let key = s.circuit.keys[&(id, pin.name.clone())];
        let root = s.root[key];
        if !s.circuit.unsimulated.contains_key(&key) && nets.iter().all(|(r, _)| *r != root) {
            nets.push((root, &pin.name));
        }
    }
    nets
}

/// The pins of `id` to name, those on a net whose root pin `on` holds for, and whether a wire
/// reaches them. A wired pin comes before a bare one. A pin that is the part's own supply or
/// ground, which `power` lists by engine ref, comes before a signal pin a wire puts on the same
/// net.
fn pins_on<'p>(
    s: &Scope<'_, 'p>,
    (id, part): (usize, &'p Part),
    on: impl Fn(usize) -> bool,
    power: &BTreeSet<String>,
) -> Option<(bool, Vec<&'p str>)> {
    let pins = part.pins.iter().filter_map(|pin| {
        let key = s.circuit.keys[&(id, pin.name.clone())];
        let on = on(s.root[key]);
        let mut inside = vec![(s.circuit.insts[id].flat(), pin.name.clone())];
        if on {
            let joined = s.circuit.joined_inside[key];
            s.circuit.engine_pins_on(id, joined, &mut inside);
        }
        let own = (inside.iter()).any(|(part, pin)| power.contains(&format!("#{part}.pin.{pin}")));
        let rank = (!s.wired.contains(&s.root[key]), !own);
        (on && !s.circuit.unsimulated.contains_key(&key)).then_some((rank, pin.name.as_str()))
    });
    let pins: Vec<((bool, bool), &str)> = pins.collect();
    let best = pins.iter().map(|&(rank, _)| rank).min()?;
    let named = pins.into_iter().filter(|&(rank, _)| rank == best);
    Some((!best.0, named.map(|(_, pin)| pin).collect()))
}

/// Each open resistor, such as two solder pads, whose setting can close it, with that setting and
/// the choice that does.
fn gaps<'c>(s: &Scope<'c, '_>) -> Vec<(Gap, &'c (String, String))> {
    let ids: BTreeMap<&str, NetId> = (s.engine.nets())
        .map(|(id, name)| (name.as_str(), id))
        .collect();
    let mut gaps = Vec::new();
    for (id, inst) in s.circuit.insts.iter().enumerate() {
        let closes = inst.open.as_ref().and_then(|open| open.closes.as_ref());
        let (Some(closes), Some(part)) = (closes, s.circuit.part(id)) else {
            continue;
        };
        for body in part.bodies.iter().filter(|body| body.kind == "resistor") {
            let model = part.model.as_ref().and_then(|model| match &body.name {
                Some(name) => model.get(name),
                None => Some(model),
            });
            let ohm = model.and_then(|model| model.get("resistance")?.get("value")?.number());
            let ends: Vec<NetId> = (body.pins.iter())
                .filter_map(|(_, pin)| {
                    let name = s.nets.get(&s.pin_root(id, pin))?;
                    ids.get(name.as_str()).copied()
                })
                .collect();
            if let (Some(ohm), &[a, b]) = (ohm, &ends[..]) {
                gaps.push((Gap { ends: [a, b], ohm }, closes));
            }
        }
    }
    gaps
}

/// A part with a supply or a ground pin that nothing outside the part joins, or with no source of
/// any kind on the way, which does nothing on a bench, and a lone signal between two circuits with
/// no ground wire, which cannot arrive.
fn unpowered(s: &Scope, out: &mut Findings) {
    power_wires(s, true, out);
}

/// A supply or ground pin orbe finds no way from, though one may be there, a battery with one
/// lead loose, and two circuits that share signals and no ground orbe finds. None fails a test.
fn doubtful_power(s: &Scope, out: &mut Findings) {
    power_wires(s, false, out);
}

/// A part with one line of its I2C bus wired to a board's pin (or another circuit) while the
/// other is open or wired straight to a supply or ground.
fn half_wired_i2c(s: &Scope, out: &mut Findings) {
    use orbe_engine::I2cLineOn;
    let unmodeled = s.circuit.unmodeled_nets(&s.root, s.nets);
    for open in orbe_engine::half_wired_i2c(s.engine, &unmodeled) {
        let name = open.part;
        let of = s.tops.iter().find(|(instance, ..)| instance.name == name);
        let &(instance, id, part) = of.expect("an engine part sits in a scene part");
        let on = |root| s.on_net(root, open.net);
        let target = BTreeSet::from([open.pin]);
        let Some((wired, pins)) = pins_on(s, (id, part), on, &target) else {
            continue;
        };
        let pin = pins[0];
        let wire = format!(
            "wire it, as [\"{name}.{pin}\", \"<board>.<pin>\"], to the pin the sketch uses"
        );
        let (found, off) = match open.on {
            I2cLineOn::Open if wired => (
                format!("`{name}.{pin}` is wired, and that wire reaches no board"),
                None,
            ),
            I2cLineOn::Open => (format!("`{name}` has no wire on {pin}"), None),
            I2cLineOn::Ground => (format!("`{name}.{pin}` is wired to ground"), Some("ground")),
            I2cLineOn::Supply => (
                format!("`{name}.{pin}` is wired to a supply"),
                Some("the supply"),
            ),
        };
        let hint = off.map_or(wire.clone(), |what| {
            format!("take `{name}.{pin}` off {what} and {wire}")
        });
        out.push_about(
            Code::Lint(Lint::Unconnected),
            instance.name_span,
            format!("{found}, so `{name}` never answers on I2C"),
            hint,
            s.pin_refs(id, pin),
        );
    }
}

fn power_wires(s: &Scope, certain: bool, out: &mut Findings) {
    let (open, unknown) = open_power(s);
    let gaps = gaps(s);
    let [supplies, grounds] = orbe_engine::power_refs(s.engine);
    let code = Code::Lint(Lint::Unconnected);
    let top = |name: &str| {
        let mut tops = s.tops.iter().filter(|(instance, ..)| instance.name == name);
        *tops.next().expect("an engine part sits in a scene part")
    };
    let mut said = BTreeSet::new();
    let mut shared_grounds: BTreeMap<usize, Vec<(usize, &Instance, usize, &str)>> = BTreeMap::new();
    for open in open.iter().filter(|open| open.certain == certain) {
        let (instance, id, part) = top(&open.part);
        let name = &instance.name;
        let nets = own_nets(s, id, part);
        let bare = nets.iter().all(|(root, _)| !s.wired.contains(root));
        if bare && s.runs_alone(instance) {
            continue;
        }
        let power = match open.lack {
            Lack::Supply => &supplies,
            Lack::Ground | Lack::Lead { .. } => &grounds,
        };
        let on = |root| open.nets.iter().any(|&net| s.on_net(root, net));
        let Some((wired, pins)) = pins_on(s, (id, part), on, power) else {
            continue;
        };
        let pin = pins[0];
        if !bare && wired && certain && open.lack == Lack::Ground && !open.on_supply {
            let o = s.tops.iter().position(|(_, t, _)| *t == id).unwrap_or(0);
            shared_grounds
                .entry(s.pin_root(id, pin))
                .or_default()
                .push((o, instance, id, pin));
            continue;
        }
        let (what, to) = match open.lack {
            Lack::Supply => ("supply", "<a supply's pin>"),
            Lack::Ground | Lack::Lead { plus: false } => ("ground", "<part>.GND"),
            Lack::Lead { plus: true } => ("supply", "<part>.VCC"),
        };
        let at = format!("[\"{name}.{pin}\", \"{to}\"]");
        let (message, hint) = if bare {
            // One line says it for every pin.
            if !said.insert(name) {
                continue;
            }
            (
                format!("nothing is wired to `{name}`"),
                format!(
                    "wire it, as [\"{name}.{pin}\", \"<part>.<pin>\"], or remove it from \"parts\""
                ),
            )
        } else if wired && !certain && !matches!(open.lack, Lack::Lead { .. }) {
            (
                format!("orbe finds no {what} within 1 kohm of `{name}.{pin}`"),
                match open.on_supply {
                    true => {
                        format!("take `{name}.{pin}` off the supply it is on, and wire it, as {at}")
                    }
                    false => format!("wire it, as {at}"),
                },
            )
        } else if wired && certain {
            (
                match (open.lack, &open.stopped_by) {
                    (Lack::Supply, Some(by)) => {
                        format!("`{name}.{pin}` is wired, and `{by}` passes no supply on to it")
                    }
                    (Lack::Supply, None) => {
                        format!("`{name}.{pin}` is wired, and no supply reaches that wire")
                    }
                    _ => format!("`{name}.{pin}` is wired, and that wire does not reach ground"),
                },
                format!("wire it, as {at}"),
            )
        } else {
            (
                format!("`{name}` has no wire on {}", pins.join(" or ")),
                match open.lack {
                    Lack::Lead { plus: true } => format!("wire it to what it powers, as {at}"),
                    _ => format!("wire it, as {at}"),
                },
            )
        };
        // On the maker's own board the pads may be closed.
        let hint = match open.closes.first() {
            Some(&gap) => {
                let (setting, closed) = gaps[gap].1;
                format!(
                    "{hint}, or set `{setting}` to \"{closed}\" if it is {closed} on your board"
                )
            }
            None => hint,
        };
        out.push_about(code, instance.name_span, message, hint, s.pin_refs(id, pin));
    }
    for mut g in shared_grounds.into_values() {
        g.sort_by_key(|&(o, ..)| o);
        let &(_, first, _, fp) = &g[0];
        let at = format!("[\"{}.{fp}\", \"<part>.GND\"]", first.name);
        let names: Vec<_> = g
            .iter()
            .map(|&(_, i, _, p)| format!("`{}.{p}`", i.name))
            .collect();
        let (msg, hint) = if g.len() == 1 {
            (
                format!("{} is wired, and that wire does not reach ground", names[0]),
                format!("wire it, as {at}"),
            )
        } else {
            let listed: Vec<&str> = names.iter().map(String::as_str).collect();
            (
                format!(
                    "{} share a wire, and that wire does not reach ground",
                    and_list(&listed)
                ),
                format!("wire one of them to ground, as {at}"),
            )
        };
        let refs = g
            .iter()
            .flat_map(|&(_, _, id, p)| s.pin_refs(id, p))
            .collect();
        out.push_about(code, first.name_span, msg, hint, refs);
    }
    let (nets, engine) = s.apart;
    let on = |net: NetId| {
        move |root| (nets.get(&root)).is_some_and(|name| engine.net_name(net).as_str() == name)
    };
    let unknown = net_ids(nets, engine, unknown.into_iter());
    let splits = orbe_engine::split_grounds(engine, &unknown);
    for split in splits.iter().filter(|split| split.certain == certain) {
        // One missing wire says one thing.
        if (open.iter()).any(|open| [&split.part, &split.source].contains(&&open.part)) {
            continue;
        }
        let pin = |name: &str, net: NetId, power: &BTreeSet<String>| {
            let (_, id, part) = top(name);
            pins_on(s, (id, part), on(net), power).map(|(_, pins)| pins[0])
        };
        let (name, source) = (&split.part, &split.source);
        let (instance, id, _) = top(name);
        let Some(ground) = pin(name, split.ground, &grounds) else {
            continue;
        };
        let signal = pin(name, split.signal, &BTreeSet::new())
            .map_or_else(|| format!("`{name}`"), |pin| format!("`{name}.{pin}`"));
        let there = split.to.as_ref().unwrap_or(source);
        let back = [there, source]
            .into_iter()
            .find_map(|part| Some(format!("{part}.{}", pin(part, split.back, &grounds)?)))
            .unwrap_or_else(|| "<part>.GND".to_string());
        // Two cables may be in one computer or in two, which a scene cannot show.
        let cable = |net: NetId| {
            s.tops.iter().find_map(|&(cable, id, part)| {
                let mate = part.mate.as_ref()?;
                let usb = mate.kind.starts_with("usb-") && matches!(mate.as_, MateAs::Plug);
                let (_, pins) = pins_on(s, (id, part), on(net), &grounds)?;
                usb.then(|| format!("{}.{}", cable.name, pins[0]))
            })
        };
        let mut hint = format!("join their grounds, as [\"{name}.{ground}\", \"{back}\"]");
        if let (Some(one), Some(other)) = (cable(split.ground), cable(split.back)) {
            hint += &format!(
                ", or, if both USB cables are in one computer, join the cables, as [\"{one}\", \"{other}\", {{ \"kind\": \"contact\" }}]"
            );
        }
        let message = match (certain, &split.to) {
            (true, to) => {
                let to = match to {
                    Some(to) => format!("`{to}`, which has its own power"),
                    None => format!("a circuit that `{source}` powers"),
                };
                format!(
                    "{signal} goes to {to}, and no wire joins their grounds, so the signal cannot arrive"
                )
            }
            (false, _) => format!(
                "{signal} is wired to a circuit that `{source}` powers, and orbe finds no wire that joins their grounds"
            ),
        };
        out.push_about(
            code,
            instance.name_span,
            message,
            hint,
            s.pin_refs(id, ground),
        );
    }
}

fn unconnected(s: &Scope, out: &mut Findings) {
    let mut open: BTreeMap<String, BTreeSet<NetId>> = BTreeMap::new();
    for found in open_power(s).0 {
        open.entry(found.part).or_default().extend(found.nets);
    }
    for &(instance, id, part) in &s.tops {
        if s.circuit.insts[id].dropped.is_some() {
            continue;
        }
        let nets = own_nets(s, id, part);
        let name = &instance.name;
        let few = nets.len() <= FEW_NETS;
        // [`unpowered`] and [`doubtful_power`] name these.
        let said = |root: usize| {
            open.get(name)
                .is_some_and(|ids| ids.iter().any(|&id| s.on_net(root, id)))
        };
        let alone: Vec<(usize, &str)> = nets
            .iter()
            .filter(|(root, _)| !s.wired.contains(root))
            .copied()
            .collect();
        let bare = alone.len() == nets.len();
        if bare && open.contains_key(name) {
            continue;
        }
        // A changeover switch that turns a supply on and off leaves one of its two ends free.
        if let ([body], [(_, pin)]) = (&part.bodies[..], &alone[..])
            && body.kind == "changeover_switch"
            && !body
                .pins
                .iter()
                .any(|(engine, on)| *engine == "com" && on == pin)
        {
            continue;
        }
        let alone: Vec<&str> = alone
            .into_iter()
            .filter(|&(root, _)| bare || (few && !said(root)))
            .map(|(_, pin)| pin)
            .collect();
        let Some(first) = alone.first() else {
            continue;
        };
        let (message, hint) = if bare {
            if s.runs_alone(instance) {
                continue;
            }
            (
                format!("nothing is wired to `{name}`"),
                format!(
                    "wire it, as [\"{name}.{first}\", \"<part>.<pin>\"], or remove it from \"parts\""
                ),
            )
        } else {
            (
                format!("`{name}` has no wire on {}", and_list(&alone)),
                format!(
                    "wire it, as [\"{name}.{first}\", \"<part>.<pin>\"], or leave it open if the circuit means it, as a pot's third pin when the pot is a variable resistor"
                ),
            )
        };
        out.push(
            Code::Lint(Lint::Unconnected),
            instance.name_span,
            message,
            hint,
        );
    }
}

/// A part in the circuit that nothing simulates. A part that only joins wires, such as a pin
/// header, says so with `joins_only` in its part file. A part whose card says why it is not
/// simulated still leaves the build unchecked once a wire reaches it, so it warns too, and one
/// no wire reaches stays quiet. A part inside another warns when it or the part around it is one
/// of the project's own, since a catalog board's card already says what the board leaves out.
fn no_model(s: &Scope, out: &mut Findings) {
    for &(instance, id, part) in &s.tops {
        if s.circuit.insts[id].dropped.is_some() {
            continue;
        }
        if s.simulates(id) {
            if s.is_wired(id, part) || s.runs_alone(instance) {
                own_parts_inside(s, id, instance, out);
            }
            continue;
        }
        // A printed case has no pins. A warning here would be noise beside the fit check.
        if part.joins_only || part.pins.is_empty() {
            continue;
        }
        let name = &instance.name;
        let wired = s.is_wired(id, part);
        let note = part.not_simulated.first().map(|(why, _)| why.as_str());
        if !wired && note.is_some() {
            continue;
        }
        let hint = match (wired, &instance.ty) {
            (false, _) => format!(
                "use a part with a model if `{name}` should act in the circuit, or add \"not_simulated\": \"<why>\" to `{name}` to keep it for drawing only"
            ),
            (true, Some((TypeRef::Path(path), _))) => format!(
                "use a part with a model if `{name}` should act in the circuit, or add \"joins_only\": true to its part file, {path}, if it only joins wires"
            ),
            (true, _) => format!("use a part with a model if `{name}` should act in the circuit"),
        };
        push_no_model(s, id, instance, (name, part), note, hint, out);
    }
}

/// [`no_model`] for each part inside `id` that `id` or the project itself placed there, and for
/// each wired pin of `id` that leads to nothing. `id` simulates another part of it.
fn own_parts_inside(s: &Scope, id: usize, top: &Instance, out: &mut Findings) {
    pins_to_nothing(s, id, top, out);
    for &child in s.circuit.insts[id].children.values() {
        if s.simulates(child) {
            own_parts_inside(s, child, top, out);
            continue;
        }
        let inst = &s.circuit.insts[child];
        let Some(part) = s.circuit.part(child) else {
            continue;
        };
        if !(inst.own || s.circuit.insts[id].own)
            || inst.dropped.is_some()
            || part.joins_only
            || part.pins.is_empty()
            || !(s.is_wired(child, part) || s.joins_another(child, part))
        {
            continue;
        }
        let name = inst.dotted();
        let note = part.not_simulated.first().map(|(why, _)| why.as_str());
        let joins = if inst.own {
            ", or add \"joins_only\": true to its part file if it only joins wires"
        } else {
            ""
        };
        let hint = format!("use a part with a model if `{name}` should act in the circuit{joins}");
        push_no_model(s, child, top, (&name, part), note, hint, out);
    }
}

/// The wired pins of `id`, one of the project's own parts, that reach no part inside it, as an
/// H-bridge board's `IN1` does when its file models only the power LED.
fn pins_to_nothing(s: &Scope, id: usize, top: &Instance, out: &mut Findings) {
    let inst = &s.circuit.insts[id];
    let Some(part) = s.circuit.part(id) else {
        return;
    };
    if !inst.own || part.joins_only || part.model.is_some() {
        return;
    }
    let pins: Vec<&str> = (part.pins.iter())
        .filter(|pin| {
            let key = s.circuit.keys[&(id, pin.name.clone())];
            let (root, inside) = (s.root[key], s.circuit.joined_inside[key]);
            // Pins the part files join to this one. Those of the part itself, and of a part in
            // it that only joins wires, are a way through when there are two.
            let mut ways = 0;
            let mut acts = false;
            let mut wired = s.wired.contains(&root);
            for (key, other) in s.circuit.pins.iter().enumerate() {
                let at = &s.circuit.insts[other.inst];
                if !at.path.starts_with(&inst.path) {
                    wired |= s.root[key] == root && !inst.path.starts_with(&at.path);
                    continue;
                }
                if s.circuit.joined_inside[key] != inside {
                    continue;
                }
                let joins = (s.circuit.part(other.inst)).is_some_and(|part| part.joins_only);
                if other.inst == id || joins {
                    ways += 1;
                } else {
                    acts = true;
                }
            }
            wired && ways < 2 && !acts
        })
        .map(|pin| pin.name.as_str())
        .collect();
    if pins.is_empty() {
        return;
    }
    let name = inst.dotted();
    let (nouns, reach) = if pins.len() == 1 {
        ("pin", "reaches")
    } else {
        ("pins", "reach")
    };
    let pins = and_list(&pins);
    out.push_about(
        Code::Lint(Lint::NoModel),
        top.name_span,
        format!(
            "{nouns} {pins} of `{name}` {reach} no part inside it, so the simulation runs nothing for the wires on {}{}",
            if nouns == "pin" { "it" } else { "them" },
            its_card(part.not_simulated.first().map(|(why, _)| why.as_str())),
        ),
        format!(
            "place a part with a model behind {pins} in the part file of `{name}`, or leave a pin that leads nowhere unwired"
        ),
        vec![format!("#{}", inst.flat())],
    );
}

/// What a part's card says of why it is not simulated, as the end of a message.
fn its_card(note: Option<&str>) -> String {
    note.map(|why| format!(". Its card says: {why}"))
        .unwrap_or_default()
}

fn push_no_model(
    s: &Scope,
    id: usize,
    top: &Instance,
    (name, part): (&str, &Part),
    note: Option<&str>,
    hint: String,
    out: &mut Findings,
) {
    out.push_about(
        Code::Lint(Lint::NoModel),
        top.name_span,
        format!(
            "`{name}` is a {}, which has no engine model, so the simulation runs nothing for it and its pins only join the wires that reach them{}",
            part.label,
            its_card(note)
        ),
        hint,
        vec![format!("#{}", s.circuit.insts[id].flat())],
    );
}

fn floating(s: &Scope, out: &mut Findings) {
    for found in orbe_engine::floating_nets(s.engine) {
        let Diagnostic::NetFloating { net: Ref::Net(net) } = &found else {
            continue;
        };
        let net = net.as_str();
        let root = s.net_root(net).expect("the reader named every net");
        let first = (0..s.circuit.pins.len())
            .find(|&k| s.root[k] == root && !s.circuit.pins[k].hole)
            .unwrap_or(root);
        let span = s.circuit.insts[s.circuit.pins[first].inst].top_span;
        let value = serde_json::to_value(&found).unwrap_or_default();
        let pin = net.replace("__", ".");
        out.push_about(
            Code::Lint(Lint::Floating),
            span,
            value["message"].as_str().unwrap_or_default().to_string(),
            format!(
                "if a part reads `{pin}`, wire it to a source, or through a resistor to ground; a net nothing reads can stay as it is"
            ),
            vec![format!("#net.{net}")],
        );
    }
}

pub(super) fn find(parent: &mut [usize], mut net: usize) -> usize {
    let mut root = net;
    while parent[root] != root {
        root = parent[root];
    }
    while parent[net] != root {
        let next = parent[net];
        parent[net] = root;
        net = next;
    }
    root
}

pub(super) fn unite(parent: &mut [usize], a: usize, b: usize) {
    let a = find(parent, a);
    let b = find(parent, b);
    if a != b {
        parent[b] = a;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    Unvisited,
    /// Reached only by stepping across this relay; its other contacts stay closed from here.
    Blocked(usize),
    /// Reached directly or through two distinct relays; every contact may leave from here.
    Full,
}

#[derive(Clone, Copy)]
enum Target {
    Held(usize),
    Group(usize),
}

#[derive(Clone, Copy)]
struct Edge {
    to: Target,
    relay: Option<usize>,
}

enum Expand {
    All,
    Except(usize),
    Only(usize),
}

/// Group non-held nets joined by `Passes` parts other than `skip`, then build the edges leaving
/// each group through `Passes`, `Switches` and `Contacts`. Contracting `Passes` keeps a dangling
/// switch or diode on a relay's COM from bouncing a walk back to COM and out the other throw.
fn conduction_graph(
    engine: &Netlist,
    skip: usize,
    held: impl Fn(usize) -> bool,
) -> (Vec<usize>, Vec<Vec<Edge>>) {
    let n = engine.nets().len();
    let mut parent: Vec<usize> = (0..n).collect();
    for (id, part) in engine.parts() {
        if id.index() == skip || part.model.conduction() != Conduction::Passes {
            continue;
        }
        let mut first = None;
        for pin in part.model.pins() {
            let net = pin.index();
            if held(net) {
                continue;
            }
            match first {
                None => first = Some(net),
                Some(root) => unite(&mut parent, root, net),
            }
        }
    }
    let group: Vec<usize> = (0..n).map(|net| find(&mut parent, net)).collect();
    let target = |net: usize| {
        if held(net) {
            Target::Held(net)
        } else {
            Target::Group(group[net])
        }
    };
    let mut adj = vec![Vec::new(); n];
    for (id, part) in engine.parts() {
        if id.index() == skip {
            continue;
        }
        let pins = part.model.pins();
        match part.model.conduction() {
            Conduction::Passes => {
                for &pin in pins {
                    let u = pin.index();
                    if held(u) {
                        continue;
                    }
                    let from = group[u];
                    for &other in pins {
                        let v = other.index();
                        if held(v) {
                            adj[from].push(Edge {
                                to: Target::Held(v),
                                relay: None,
                            });
                        }
                    }
                }
            }
            Conduction::Switches(from_pin, to_pin) => {
                let u = pins[from_pin].index();
                let v = pins[to_pin].index();
                if !held(u) && held(v) {
                    adj[group[u]].push(Edge {
                        to: Target::Held(v),
                        relay: None,
                    });
                }
            }
            Conduction::Contacts(pairs) => {
                let relay = Some(id.index());
                for &(from_pin, to_pin) in pairs {
                    let u = pins[from_pin].index();
                    let v = pins[to_pin].index();
                    if !held(u) && !held(v) && group[u] == group[v] {
                        continue;
                    }
                    if !held(u) {
                        adj[group[u]].push(Edge {
                            to: target(v),
                            relay,
                        });
                    }
                    if !held(v) {
                        adj[group[v]].push(Edge {
                            to: target(u),
                            relay,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    (group, adj)
}

/// Held nets reachable from `start` without passing through a `held` net or crossing two throws
/// of the same relay. Each non-held group transitions at most twice (`Unvisited -> Blocked ->
/// Full`), so each outgoing edge is inspected at most once.
fn reach_held(
    start: usize,
    held: impl Fn(usize) -> bool,
    group: &[usize],
    adj: &[Vec<Edge>],
) -> BTreeSet<usize> {
    let mut reached = BTreeSet::new();
    if held(start) {
        reached.insert(start);
        return reached;
    }
    let mut state = vec![Visit::Unvisited; group.len()];
    let root = group[start];
    state[root] = Visit::Full;
    let mut stack = vec![(root, Expand::All)];
    while let Some((node, mode)) = stack.pop() {
        for &edge in &adj[node] {
            let allowed = match mode {
                Expand::All => true,
                Expand::Except(relay) => edge.relay != Some(relay),
                Expand::Only(relay) => edge.relay == Some(relay),
            };
            if !allowed {
                continue;
            }
            match edge.to {
                Target::Held(net) => {
                    reached.insert(net);
                }
                Target::Group(next) => match (state[next], edge.relay) {
                    (Visit::Unvisited, None) => {
                        state[next] = Visit::Full;
                        stack.push((next, Expand::All));
                    }
                    (Visit::Unvisited, Some(relay)) => {
                        state[next] = Visit::Blocked(relay);
                        stack.push((next, Expand::Except(relay)));
                    }
                    (Visit::Blocked(blocked), via) if via != Some(blocked) => {
                        state[next] = Visit::Full;
                        stack.push((next, Expand::Only(blocked)));
                    }
                    _ => {}
                },
            }
        }
    }
    reached
}

/// The nets current reaches when it leaves `start`, or with `back` the nets it comes to `start`
/// from, without `skip` and up to each `held` net. It crosses a diode or an LED from anode to
/// cathode only, so a shared leg does not lead back through the LED beside it.
fn conducts_to(
    engine: &Netlist,
    skip: usize,
    (start, back): (usize, bool),
    held: impl Fn(usize) -> bool,
) -> BTreeSet<usize> {
    let mut seen = BTreeSet::from([start]);
    let mut stack = vec![start];
    while let Some(net) = stack.pop() {
        if held(net) {
            continue;
        }
        for (id, part) in engine.parts() {
            if id.index() == skip {
                continue;
            }
            let pins = part.model.pins();
            let mut cross = |from: usize, to: usize| {
                let to = pins[to].index();
                if pins[from].index() == net && seen.insert(to) {
                    stack.push(to);
                }
            };
            match (&part.model, part.model.conduction()) {
                (Model::Diode(_) | Model::Led(_), _) if back => cross(1, 0),
                (Model::Diode(_) | Model::Led(_), _) => cross(0, 1),
                (_, Conduction::Passes) => {
                    cross(0, 1);
                    cross(1, 0);
                }
                (_, Conduction::Switches(from, to)) if held(pins[to].index()) => cross(from, to),
                (_, Conduction::Contacts(pairs)) => {
                    for &(a, b) in pairs {
                        cross(a, b);
                        cross(b, a);
                    }
                }
                _ => {}
            }
        }
    }
    seen
}

/// An LED whose path, through other junctions the way they conduct, switches, relay contacts and
/// transistors switched to a held net, joins two driven nets with no resistor in series. A
/// relay's `com` meets `no` or `nc`, one throw at a time, so a path never runs from `no` through
/// `com` to `nc`. A diode's cathode is driven when its
/// anode is a source's net. One side of the LED can reach a supply through a diode while the
/// other side reaches it only through a resistor. That resistor is in series. A resistor that
/// bridges two sides which each already reach a driver is in parallel and limits nothing. A
/// chip pin drives its net unless a resistor feeds that net from a held net off the path, since
/// then the pin more likely reads the net.
fn led_no_resistor(s: &Scope, out: &mut Findings) {
    let engine = s.engine;
    let mut fixed = vec![false; engine.nets().len()];
    let mut chip = vec![false; engine.nets().len()];
    let mut names = vec![""; engine.nets().len()];
    for (id, name) in engine.nets() {
        fixed[id.index()] = id.is_ground();
        names[id.index()] = name.as_str();
    }
    for (_, part) in engine.parts() {
        let marks = match part.model {
            Model::Chip(_) => &mut chip,
            ref model if model.conduction() == Conduction::Fixes => &mut fixed,
            _ => continue,
        };
        for net in part.model.pins() {
            marks[net.index()] = true;
        }
    }
    // A diode from a source's net holds its cathode about a drop under that source, as the
    // Nano's Schottky holds its 5V rail under USB. Ground holds nothing this way, since a diode
    // from ground is a clamp.
    let mut more = true;
    while more {
        more = false;
        for (_, part) in engine.parts() {
            if !matches!(part.model, Model::Diode(_)) {
                continue;
            }
            let [anode, cathode] = part.model.pins()[..] else {
                continue;
            };
            if fixed[anode.index()] && !anode.is_ground() && !fixed[cathode.index()] {
                fixed[cathode.index()] = true;
                more = true;
            }
        }
    }
    let held = |net: usize| fixed[net] || chip[net];
    for (led_id, led) in engine.parts() {
        if !matches!(led.model, Model::Led(_)) {
            continue;
        }
        let [a, b] = led.model.pins()[..] else {
            continue;
        };
        let (a, b) = (a.index(), b.index());
        let (held_a, held_b) = if held(a) && held(b) {
            (BTreeSet::from([a]), BTreeSet::from([b]))
        } else {
            let (group, adj) = conduction_graph(engine, led_id.index(), held);
            (
                reach_held(a, held, &group, &adj),
                reach_held(b, held, &group, &adj),
            )
        };
        let all_held: BTreeSet<usize> = held_a.union(&held_b).copied().collect();
        let fed = |net: usize| {
            engine.parts().any(|(_, part)| {
                let pins = part.model.pins();
                part.model.conduction() == Conduction::Limits
                    && pins.iter().any(|n| n.index() == net)
                    && pins
                        .iter()
                        .any(|n| !all_held.contains(&n.index()) && held(n.index()))
            })
        };
        let is_driver = |net: usize| fixed[net] || (chip[net] && !fed(net));
        let [held_a, held_b] = [(held_a, (a, true)), (held_b, (b, false))]
            .map(|(reached, from)| &reached & &conducts_to(engine, led_id.index(), from, held));
        if !held_a.iter().any(|&net| is_driver(net)) || !held_b.iter().any(|&net| is_driver(net)) {
            continue;
        }
        let ends: Vec<String> = (&held_a | &held_b)
            .iter()
            .copied()
            .filter(|&net| is_driver(net))
            .map(|net| format!("`{}`", names[net].replace("__", ".")))
            .collect();
        if ends.len() < 2 {
            continue;
        }
        let name = led.name.as_str();
        let top = s.top_named(name);
        let shown = name.replace("__", ".");
        out.push_about(
            Code::Lint(Lint::LedNoResistor),
            top.name_span,
            format!(
                "nothing limits the current through `{shown}`: it joins {} with no resistor in series, so it can draw far over its rating",
                and_list(&ends.iter().map(String::as_str).collect::<Vec<_>>())
            ),
            format!(
                "put a resistor in series with `{shown}`, such as 220 ohm between a 5 V pin and the LED"
            ),
            vec![format!("#{name}")],
        );
    }
}
