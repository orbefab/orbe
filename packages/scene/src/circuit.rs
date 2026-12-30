//! One tree of instances from the files, then pins joined into nets, and netlist v1.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, PathBuf};
use std::rc::Rc;

use serde_json::{Map, Value, json};

use orbe_engine::blob::{Blobs, Sha256};
use orbe_engine::world::Quantity;

use crate::diagnostic::{Code, Findings, Reported};
use crate::model::{Body, Comp, ParamDecl, ParamKind, Part, PinDef, Ref, Scene, passed};
use crate::name::{and_list, did_you_mean};
use crate::params::{Arg, Cover, blocked, convert, cover, dotted, set, within};
use crate::project::{Owner, Project, Store};
use crate::shape::NEWER_MAY_READ;
use crate::source::Span;
use crate::syntax::Node;
use crate::units::Unit;

use frame::Frame;

mod engine;
mod fit;
mod footprint;
mod frame;
mod layout;
mod lint;
pub(crate) use lint::NEED_FIRMWARE;
mod map;
mod mate;
mod mount;
mod part_files;
mod plug;
mod supply;
mod view;

pub(crate) use layout::LayoutFail;
pub use layout::{Layout, LayoutJoint, LayoutKeepout, LayoutMount, LayoutPart};
pub use map::{Amount, EnginePart, MapAccept, MapParam, MapPart, Reading, RefMap};
pub use mount::Pose;
pub use view::{
    Controls, Full, Hand, Instance, Joint, JointBy, Model, MountedOn, PartData, PinWhy, Placement,
    Press, Readings, View, Wire,
};

const ROOT: usize = 0;
const NAME_LIMIT: usize = 64;

/// The names a part file gives a supply pin, for a module with no chip to judge. The pins of one
/// group stand in for each other.
const MODULE_SUPPLIES: [&[&str]; 3] = [&["VCC", "VDD", "VIN", "5V", "3V3"], &["LV"], &["HV"]];
/// The names a part file gives a ground pin.
const MODULE_GROUNDS: [&str; 2] = ["GND", "VSS"];

/// A pin of `part` the scene can name as its ground: `GND`, else the pin its `ground` names.
fn ground_pin_of(part: &Part) -> Option<String> {
    if part.pin("GND").is_some() {
        return Some("GND".into());
    }
    let declared = part.comp.ground.as_ref()?.text.rsplit('.').next()?;
    part.pin(declared).is_some().then(|| declared.to_string())
}

/// A string of letters, such as `blue`. A number, a path or two words is not one.
fn plain_word(node: &Node) -> Option<&str> {
    let word = node.str()?;
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphabetic()) {
        Some(word)
    } else {
        None
    }
}

/// What to try when a part is given a param it does not declare. A plain word may name a
/// variant that is its own part. Any other value keeps the list of params the part does take.
fn unknown_param_hint(label: &str, key: &str, names: &[&str], value: &Node) -> String {
    let close = did_you_mean(key, names.iter().copied(), "");
    let known = if names.is_empty() {
        "it takes no params".to_string()
    } else {
        format!("its params: {}", names.join(", "))
    };
    let Some(word) = plain_word(value) else {
        return format!("{close}{known}; {NEWER_MAY_READ}");
    };
    let takes = if names.is_empty() {
        format!("{label} has no params")
    } else {
        known
    };
    format!(
        "{close}{takes}; a variant such as {word} may be its own part, so run orbe search {label} {word}"
    )
}

const GRID_PS: u64 = 1_000_000_000;

/// What `orbe check` says when a hole already holds a lead. `free` is every hole of that
/// strip that holds none, in strip order, written as the finding's file writes a ref.
pub(super) fn shared_hole_hint(free: &[String]) -> String {
    if free.is_empty() {
        "a hole holds one lead, and this strip has no free hole".to_string()
    } else {
        format!(
            "a hole holds one lead. free holes in this strip: {}",
            free.join(", ")
        )
    }
}

struct Inst {
    path: Vec<String>,
    /// `None` for the scene, and for an instance whose type did not resolve.
    part: Option<usize>,
    children: BTreeMap<String, usize>,
    args: BTreeMap<String, Arg>,
    /// Params that only pass a value on and get none, because a param above them is left
    /// unset at a null default: each with the `{ "param": ... }` where that unset param is
    /// passed down, and its name.
    unset: BTreeMap<String, (Span, String)>,
    /// Whether its `type` names a part file by path, one of the project's own.
    own: bool,
    /// Why this instance or one above it is left out.
    dropped: Option<String>,
    /// Set when the choice one of its params takes has no model, such as two open solder pads.
    /// The part is there and joins nothing, so it writes no engine part.
    open: Option<Open>,
    /// The name of the scene's instance this one sits in, for a finding about its flat name.
    top_span: Span,
    /// A board's holes, once [`Circuit::holes`] has read them.
    holes: OnceCell<Rc<[plug::Hole]>>,
}

impl Inst {
    fn flat(&self) -> String {
        self.path.join("__")
    }

    fn dotted(&self) -> String {
        self.path.join(".")
    }
}

struct Open {
    /// Such as "its `solder` is open".
    why: String,
    /// The setting that picks the choice, such as `board.in_out_jumper`, and its first choice that
    /// has a model, such as `closed`, when one has.
    closes: Option<(String, String)>,
}

struct PinInfo {
    inst: usize,
    name: String,
    label: bool,
    reason: Option<String>,
    engine: bool,
    /// A hole of a board, such as a breadboard's, which never names a net.
    hole: bool,
}

struct Circuit<'p> {
    project: &'p Project<'p>,
    out: &'p mut Findings,
    insts: Vec<Inst>,
    keys: BTreeMap<(usize, String), usize>,
    pins: Vec<PinInfo>,
    parent: Vec<usize>,
    /// The longest name past the limit at each span, and whether a `nets` entry wrote it.
    long: BTreeMap<Span, (String, bool)>,
    /// Each instance's model after its params are applied.
    built: BTreeMap<usize, (Value, SetBy)>,
    /// Instances with a finding about their own params or their part file, with its proof.
    /// Their engine findings may only repeat it, so they wait for the next run.
    failed: BTreeMap<usize, Reported>,
    /// Each pin whose net, before the scene's wires join, reaches no engine pin and has a
    /// reason, with the reason `orbe check` gives for a wire to it.
    unsimulated: BTreeMap<usize, String>,
    /// Each scene instance the scene plugs into a board, by its id.
    seated: BTreeMap<usize, plug::Seated>,
    /// Each scene instance the scene mates with another part's connector, by its id.
    mated: BTreeMap<usize, mate::Mated>,
    /// Each scene instance the scene mounts on another part's mount or joint, by its id.
    mounted: BTreeMap<usize, mount::Mounted>,
    /// The bytes each blob param read, under their SHA-256.
    blobs: Blobs,
    /// A firmware file that is missing leaves its chip out of the netlist instead of stopping
    /// it, for `orbe check`, which reads the wiring and needs no program.
    past_firmware: bool,
    /// The engine parts left out because their firmware is missing, by flat name.
    without_firmware: BTreeSet<String>,
    /// Each pin's net as the parts' own labels and wires join it, by its root pin, before a
    /// plug, a mate, a mount or a scene wire joins it to anything else. An `accept` entry on a
    /// pin covers that net, never what the scene wires to it.
    joined_inside: Vec<usize>,
}

/// What [`Circuit::args`] gives an instance, field by field of [`Inst`].
struct Taken {
    args: BTreeMap<String, Arg>,
    unset: BTreeMap<String, (Span, String)>,
}

/// The value that set a model field, by the field's JSON pointer.
type SetBy = BTreeMap<String, Setter>;

/// A voltage source the parts' own wires keep on two nets: its instance, its `p` and `n` pins,
/// and a name for each net.
struct HeldApart {
    inst: usize,
    p: usize,
    n: usize,
    names: [String; 2],
}

/// A wire end that names a breadboard hole some other lead already holds.
struct Doubled {
    key: usize,
    span: Span,
    /// The part whose file writes the wire, or the scene.
    owner: usize,
    lead: String,
    other: String,
}

struct HoleEnd<'a> {
    key: usize,
    span: Span,
    owner: usize,
    lead: &'a str,
}

#[derive(Clone)]
struct Setter {
    span: Span,
    /// The param the file sets, such as `btn1.bounce`.
    site: String,
    /// The value as written, such as `5ns`.
    shown: String,
    /// A number param's unit.
    unit: Option<Unit>,
    choice: bool,
    /// An instance set it, or a choice an instance picked, and not a default.
    explicit: bool,
}

impl Setter {
    fn new(decl: &ParamDecl, arg: &Arg) -> Setter {
        Setter {
            span: arg.node.span,
            site: arg.site.clone(),
            shown: shown(&arg.node),
            unit: match decl.kind {
                ParamKind::Number { unit, .. } => Some(unit),
                _ => None,
            },
            choice: matches!(decl.kind, ParamKind::Choice(_)),
            explicit: arg.explicit,
        }
    }
}

/// The deepest setter of `pointer` or of an object around it.
fn setter_of<'s>(set_by: &'s SetBy, pointer: &str) -> Option<&'s Setter> {
    set_by
        .iter()
        .filter(|(p, _)| within(pointer, p))
        .max_by_key(|(p, _)| p.len())
        .map(|(_, s)| s)
}

/// An engine part as the reader writes it: its instance, its name in a model map, its params,
/// and its fields.
struct Written {
    inst: usize,
    body: Option<String>,
    name: String,
    set_by: SetBy,
    fields: Value,
}

impl Written {
    fn states_power(&self) -> bool {
        let kind = self.fields["kind"].as_str();
        kind.is_some_and(orbe_engine::netlist::states_power)
    }

    fn nets(&self) -> impl Iterator<Item = &str> {
        let pins = self.fields["pins"].as_object();
        pins.into_iter()
            .flat_map(Map::values)
            .filter_map(Value::as_str)
    }
}

/// The ground of a circuit that shares nothing with the scene's ground, such as a second board's
/// on its own cable. The netlist holds both on one net, which changes no reading, since one joint
/// between two circuits carries no current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnGround {
    /// The net's name in the scene, such as `lamp_b__GND`.
    pub name: String,
    /// Its pins, such as `lamp_b.GND`.
    pins: BTreeSet<String>,
    /// The nets of its circuit, by name, this one too.
    nets: BTreeSet<String>,
}

impl OwnGround {
    /// Whether `pin`, such as `lamp_b.GND`, is on it.
    pub fn holds(&self, pin: &str) -> bool {
        self.pins.contains(pin)
    }
}

/// What the reader made of a scene that reads.
pub struct Netlist {
    /// Netlist v1, pretty-printed.
    pub json: String,
    /// The number of engine parts.
    pub parts: usize,
    /// Net names, ground first, then by name.
    pub nets: Vec<String>,
    pub ground: String,
    /// The ground of each circuit apart from it, which `nets` leaves out.
    pub own_grounds: Vec<OwnGround>,
    pub refs: RefMap,
    pub view: View,
    /// The bytes of each blob the netlist names, read from the blob params' files.
    pub blobs: Blobs,
    /// The warnings every read of a scene gives, such as `scene.no_supply`, without the lint's,
    /// sorted as [`crate::read`] sorts findings.
    pub warnings: Vec<crate::Diagnostic>,
    /// The `scene.unconnected` warnings the lint alone gives about a supply or a ground, as
    /// the wiring does not settle them. A test states each as a fact.
    pub doubts: Vec<crate::Diagnostic>,
    /// The `scene.unconnected` warnings the lint alone gives about an I2C part with one line open.
    /// A test states each as a fact.
    pub open_lines: Vec<crate::Diagnostic>,
    /// The `scene.two_supplies` errors, which stop a run and nothing else.
    pub(crate) two_supplies: Vec<crate::Diagnostic>,
    /// Each world quantity a part's model reads that the scene does not set, in table order.
    /// The netlist holds the table's default for it.
    pub made_up: Vec<MadeUp>,
    /// Each leg the scene seats in a board's hole, for the build sheet.
    pub(crate) seats: Vec<Seat>,
    /// Each file the reader read, the scene first, by its path from the project folder,
    /// with its text.
    pub sources: Vec<(String, String)>,
}

/// One leg in one hole of a board, such as a breadboard's.
#[derive(Clone, Debug)]
pub(crate) struct Seat {
    /// The pin as the seated part names it, such as `nano.D1`.
    pub(crate) pin: String,
    /// The board, by its path from the scene, such as `bb`.
    pub(crate) board: String,
    /// The hole, such as `h11`.
    pub(crate) hole: String,
}

/// A world quantity the scene leaves unset while a part reads it, so the part reads the
/// table's default.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MadeUp {
    pub quantity: Quantity,
    /// The scene's own parts that read it, in scene order.
    pub parts: Vec<String>,
}

impl Netlist {
    /// The net `pin` of `part` is on, by its name in the scene. The netlist and `refs` name an
    /// [`OwnGround`] as the scene's ground.
    pub fn net_of(&self, part: &str, pin: &str) -> Option<&str> {
        let net = self.refs.parts.get(part)?.pins.get(pin)?.as_deref()?;
        let own = (self.own_grounds.iter())
            .filter(|_| net == self.ground)
            .find(|own| own.holds(&format!("{part}.{pin}")));
        Some(own.map_or(net, |own| &own.name))
    }

    /// The ground the net `name` reads against, by its name in the scene.
    pub fn ground_of(&self, name: &str) -> &str {
        let own = self.own_grounds.iter().find(|own| own.nets.contains(name));
        own.map_or(&self.ground, |own| &own.name)
    }

    /// The `accept` entry that covers `warning`, one the reader gives before a run: an entry
    /// with its code that names one of the refs it is about.
    pub fn accept_of(&self, warning: &crate::Diagnostic) -> Option<&map::MapAccept> {
        self.refs.accepts.iter().find(|accept| {
            accept.warning == warning.code.as_str()
                && warning.refs.iter().any(|r| accept.refs.contains(r))
        })
    }

    /// Nets `net.floating` warns about: no DC path to ground, except a net a part's design
    /// leaves open, such as an open AREF with nothing wired to it, which the netlist's `open`
    /// lists.
    pub fn floating(&self) -> BTreeSet<String> {
        let engine = orbe_engine::netlist::parse_with(self.json.as_bytes(), &self.blobs)
            .expect("a netlist the reader wrote parses");
        orbe_engine::floating_nets(&engine)
            .into_iter()
            .filter_map(|found| match found {
                orbe_engine::diagnostic::Diagnostic::NetFloating {
                    net: orbe_engine::name::Ref::Net(name),
                } => Some(name.as_str().to_string()),
                _ => None,
            })
            .collect()
    }
}

/// The warnings of a circuit that checks, such as `scene.no_supply`, go to `warnings`. With
/// `lint`, the lint rules' warnings go there. With `paths`, each path a file param takes goes
/// there.
/// With `past_firmware`, a scene whose only errors are missing firmware files still gives its
/// netlist, with each such chip left out, and lints without the rules that read a chip.
pub(crate) fn compile(
    project: &Project,
    out: &mut Findings,
    warnings: &mut Findings,
    lint: Option<&mut Findings>,
    paths: Option<&mut Vec<FilePath>>,
    past_firmware: bool,
) -> Option<Netlist> {
    let scene = &project.scene;
    let mut circuit = Circuit::new(project, out);
    circuit.past_firmware = past_firmware;
    circuit.instantiate(ROOT, Owner::Scene);
    if let Some(paths) = paths {
        *paths = circuit.file_paths();
    }
    circuit.make_pins();
    circuit.join_inside();
    circuit.plug();
    circuit.mount();
    circuit.mate();
    circuit.check_scene_wires(scene);
    circuit.apply_models();
    let mut nets = circuit.name_nets(scene);
    circuit.check_flat_names();
    circuit.report_long();
    let ground = circuit.ground(scene, &mut nets);
    let named = nets.clone();
    let own_grounds = circuit.own_grounds(ground.as_deref(), &mut nets);
    let apart = (!own_grounds.is_empty()).then_some(&named);
    let (mut netlist, apart) = circuit.write(scene, &nets, ground, apart)?;
    netlist.own_grounds = own_grounds;
    // Only a scene with no other finding, since a part or a wire that failed may be its supply.
    let supply = circuit.out.is_empty();
    if supply || lint.is_some() {
        // The supply check and the lint rules read one parse of the netlist.
        let engine = orbe_engine::netlist::parse_with(netlist.json.as_bytes(), &netlist.blobs)
            .expect("the engine read this netlist when it checked");
        if supply {
            circuit.check_supply(&nets, &engine, warnings);
        }
        let [mut doubts, mut open_lines] = [Findings::default(), Findings::default()];
        let apart = apart.as_ref().map(|engine| (&named, engine));
        circuit.judged_lint(
            &nets,
            &engine,
            apart,
            warnings,
            [&mut doubts, &mut open_lines],
        );
        if let Some(lint) = lint {
            circuit.lint(&nets, &engine, lint);
            lint.extend_from(&doubts.copied_since(0));
            lint.extend_from(&open_lines.copied_since(0));
        }
        netlist.doubts = doubts.into_diagnostics(&project.sources);
        netlist.open_lines = open_lines.into_diagnostics(&project.sources);
    }
    Some(netlist)
}

/// A path a file param takes in a scene or a part file it reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePath {
    /// The file that writes the path, from the project root.
    pub file: String,
    pub line: usize,
    pub column: usize,
    /// The param, such as `mcu.firmware`.
    pub site: String,
    /// The path as written, relative to the folder of `file` unless it is absolute.
    pub path: String,
}

impl Circuit<'_> {
    /// Each path a file param of a simulated instance takes: the value the instance gets, or
    /// else its part's default. These are the paths [`compile`] reads.
    fn file_paths(&self) -> Vec<FilePath> {
        let project = self.project;
        let mut paths = Vec::new();
        for inst in &self.insts[1..] {
            if inst.dropped.is_some() || inst.open.is_some() {
                continue;
            }
            let Some(part) = inst.part.map(|p| &project.parts[p]) else {
                continue;
            };
            for decl in &part.params {
                if !matches!(decl.kind, ParamKind::File(_)) {
                    continue;
                }
                let (node, site) = match (inst.args.get(&decl.name), &decl.default) {
                    (Some(arg), _) => (&arg.node, arg.site.clone()),
                    (None, Some(default)) => (default, format!("{}.{}", inst.dotted(), decl.name)),
                    (None, None) => continue,
                };
                let Some(path) = node.str() else {
                    continue;
                };
                let (line, column) = project.sources.line_col(node.span);
                paths.push(FilePath {
                    file: project.sources.file(node.span.file).display.clone(),
                    line,
                    column,
                    site,
                    path: path.to_string(),
                });
            }
        }
        paths.sort_by(|a, b| (&a.file, a.line, a.column).cmp(&(&b.file, b.line, b.column)));
        paths.dedup();
        paths
    }
}

/// What a viewer draws of the scene, read only as far as its instances, their params, its
/// layout and the pins no simulated pin reaches. It checks no param, firmware or ground and
/// writes no netlist, so its findings are left out.
pub(crate) fn view_only(project: &Project) -> View {
    let mut out = Findings::default();
    read_far(project, &mut out).view(None)
}

/// The layout of a scene that checks, at `pose`. `None` when the scene has a finding, which
/// goes to `out`, and `Some(Err)` when a joint `pose` names is missing or a place is not finite.
pub(crate) fn layout(
    project: &Project,
    out: &mut Findings,
    pose: &Pose,
) -> Option<Result<Layout, LayoutFail>> {
    compile(project, out, &mut Findings::default(), None, None, false)?;
    if !out.is_empty() {
        return None;
    }
    Some(read_far(project, &mut Findings::default()).layout(pose))
}

/// Instances, their pins, the joins inside each part, plugs, mounts, mates, and which pins no
/// simulated pin reaches. [`view_only`] and a board's facts both stop here.
fn read_far<'p>(project: &'p Project<'p>, out: &'p mut Findings) -> Circuit<'p> {
    let mut circuit = Circuit::new(project, out);
    circuit.instantiate(ROOT, Owner::Scene);
    circuit.make_pins();
    circuit.join_inside();
    circuit.plug();
    circuit.mount();
    circuit.mate();
    circuit.check_scene_wires(&project.scene);
    circuit
}

/// The catalog id when `part` is the copy a Block reads, at `parts/<id>/part.jsonc`.
/// That copy is not on disk: a default file is in the catalog. A project copy, and a part a
/// file names by path, are read from the folder of the file that wrote the path.
fn catalog_id(project: &Project, part: &Part) -> Option<String> {
    if project.store != Store::Catalog {
        return None;
    }
    let path = &project.sources.file(part.file).path;
    let rel = path.strip_prefix(project.sources.root()).ok()?;
    let names: Vec<_> = rel.components().collect();
    let [
        Component::Normal(folder),
        Component::Normal(id),
        Component::Normal(file),
    ] = names.as_slice()
    else {
        return None;
    };
    if *folder == "parts" && *file == "part.jsonc" {
        id.to_str().map(str::to_string)
    } else {
        None
    }
}

/// Whether a null at param `name` of part `part` turns something off, there or in the part it
/// passes on to.
fn takes_null(project: &Project<'_>, part: usize, name: &str) -> bool {
    let Some(decl) = project.parts[part].param(name) else {
        return false;
    };
    if !matches!(decl.kind, ParamKind::Through) {
        return decl.turns_off.is_some();
    }
    let owner = Owner::Part(part);
    let inner = project.comp(owner).parts.iter().enumerate();
    inner
        .flat_map(|(k, child)| {
            let to = project.types.get(&(owner, k)).copied();
            (child.params.iter())
                .filter(|prop| passed(&prop.value) == Some(name))
                .filter_map(move |prop| Some((to?, prop.key.as_str())))
        })
        .any(|(to, key)| takes_null(project, to, key))
}

/// [`Inst::open`] of `inst`, an instance of `part`.
fn open(part: &Part, inst: &Inst) -> Option<Open> {
    part.params.iter().find_map(|decl| {
        let arg = inst.args.get(&decl.name);
        let choice = (arg.map(|arg| &arg.node).or(decl.default.as_ref()))?.str()?;
        let ParamKind::Choice(choices) = &decl.kind else {
            return None;
        };
        let open = |name: &str| decl.no_model.iter().any(|open| open == name);
        let site = arg.map_or_else(
            || format!("{}.{}", inst.dotted(), decl.name),
            |arg| arg.site.clone(),
        );
        open(choice).then(|| Open {
            why: format!("its `{}` is {choice}", decl.name),
            closes: (choices.iter())
                .find(|(name, _)| !open(name))
                .map(|(name, _)| (site, name.clone())),
        })
    })
}

impl<'p> Circuit<'p> {
    fn new(project: &'p Project<'p>, out: &'p mut Findings) -> Circuit<'p> {
        let root = Inst {
            path: Vec::new(),
            part: None,
            children: BTreeMap::new(),
            args: BTreeMap::new(),
            unset: BTreeMap::new(),
            own: false,
            dropped: None,
            open: None,
            top_span: Span::start_of(project.scene.file),
            holes: OnceCell::new(),
        };
        Circuit {
            project,
            out,
            insts: vec![root],
            keys: BTreeMap::new(),
            pins: Vec::new(),
            parent: Vec::new(),
            long: BTreeMap::new(),
            built: BTreeMap::new(),
            failed: BTreeMap::new(),
            unsimulated: BTreeMap::new(),
            seated: BTreeMap::new(),
            mated: BTreeMap::new(),
            mounted: BTreeMap::new(),
            blobs: Blobs::new(),
            past_firmware: false,
            without_firmware: BTreeSet::new(),
            joined_inside: Vec::new(),
        }
    }

    fn part(&self, inst: usize) -> Option<&'p Part> {
        let project: &'p Project<'p> = self.project;
        self.insts[inst].part.map(|p| &project.parts[p])
    }

    /// The folder of `part`, which `inst` is, by its path in the project. For a Block that reads
    /// the catalog's flat `parts/`, it is the folder `orbe add` writes, so both give one netlist.
    fn part_folder(&self, inst: usize, part: &Part) -> String {
        if self.project.store == Store::Copies || self.insts[inst].own {
            let file = &self.project.sources.file(part.file).display;
            return file.trim_end_matches("/part.jsonc").to_string();
        }
        let mut at = 0;
        let mut folders = Vec::new();
        for name in &self.insts[inst].path {
            at = self.insts[at].children[name];
            folders.extend(self.part(at).map(|part| format!("parts/{}", part.label)));
        }
        folders.join("/")
    }

    /// The engine parts `inst` writes: none when orbe leaves it out or it is [`Inst::open`].
    fn bodies(&self, inst: usize) -> &'p [Body] {
        let at = &self.insts[inst];
        match self.part(inst) {
            Some(part) if at.dropped.is_none() && at.open.is_none() => &part.bodies,
            _ => &[],
        }
    }

    fn instantiate(&mut self, parent: usize, owner: Owner) {
        let project = self.project;
        let comp: &Comp = project.comp(owner);
        let dir = project
            .sources
            .file(project.file(owner))
            .path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_default();
        for (index, instance) in comp.parts.iter().enumerate() {
            let part = project.types.get(&(owner, index)).copied();
            let mut path = self.insts[parent].path.clone();
            path.push(instance.name.clone());
            let dropped = instance
                .not_simulated
                .clone()
                .or_else(|| self.insts[parent].dropped.clone());
            let top_span = if parent == ROOT {
                instance.name_span
            } else {
                self.insts[parent].top_span
            };
            let mut inst = Inst {
                path,
                part,
                children: BTreeMap::new(),
                args: BTreeMap::new(),
                unset: BTreeMap::new(),
                own: matches!(instance.ty, Some((crate::model::TypeRef::Path(_), _))),
                dropped,
                open: None,
                top_span,
                holes: OnceCell::new(),
            };
            let before = self.out.len();
            if let Some(part) = part {
                let taken = self.args(parent, owner, &dir, &inst, instance, &project.parts[part]);
                (inst.args, inst.unset) = (taken.args, taken.unset);
                if inst.dropped.is_none() {
                    inst.open = open(&project.parts[part], &inst);
                }
            }
            self.insts.push(inst);
            let id = self.insts.len() - 1;
            let part_reported = part.and_then(|p| project.parts[p].reported);
            // A required param the parent never got is a finding there, so what this part lacks
            // for it is no finding of its own.
            let never_got = instance.params.iter().any(|prop| {
                passed(&prop.value).is_some_and(|name| {
                    let parent = &self.insts[parent];
                    let declared = parent.part.and_then(|p| project.parts[p].param(name));
                    declared.is_some_and(|decl| decl.default.is_none())
                        && !parent.args.contains_key(name)
                        && !parent.unset.contains_key(name)
                })
            });
            let parent_reported = self.failed.get(&parent).copied().filter(|_| never_got);
            if let Some(reported) = self.out.since(before).or(part_reported).or(parent_reported) {
                self.failed.insert(id, reported);
            }
            self.insts[parent]
                .children
                .insert(instance.name.clone(), id);
            if let Some(part) = part {
                self.instantiate(id, Owner::Part(part));
            }
        }
    }

    /// The values an instance's params take, each passed-through value replaced by the one
    /// its parent got. A parent's default is passed on as a default, and a parent param left
    /// unset with a null default leaves the child's param unset too, through any number of
    /// params that only pass it on. Returns the values and the params left unset that way.
    fn args(
        &mut self,
        parent: usize,
        owner: Owner,
        dir: &std::path::Path,
        inst: &Inst,
        instance: &crate::model::Instance,
        part: &Part,
    ) -> Taken {
        let project = self.project;
        let mut args = BTreeMap::new();
        let mut unset = BTreeMap::new();
        for prop in &instance.params {
            if part.param(&prop.key).is_none() {
                let names: Vec<&str> = part.params.iter().map(|p| p.name.as_str()).collect();
                let hint = unknown_param_hint(&part.label, &prop.key, &names, &prop.value);
                self.out.push(
                    Code::Param,
                    prop.key_span,
                    format!(
                        "`{}` is a {} and has no param `{}`",
                        inst.dotted(),
                        part.label,
                        prop.key
                    ),
                    hint,
                );
                continue;
            }
            let Some(name) = passed(&prop.value) else {
                let site = format!("{}.{}", inst.dotted(), prop.key);
                args.insert(
                    prop.key.clone(),
                    Arg {
                        node: prop.value.clone(),
                        site,
                        dir: dir.to_path_buf(),
                        catalog: None,
                        explicit: true,
                    },
                );
                continue;
            };
            let Owner::Part(owner_part) = owner else {
                self.out.push(Code::Param, prop.value.span, "a scene sets a value; only a part passes its own param through with { \"param\": ... }", "set the value here, such as \"220\" or \"1ms\"".into());
                continue;
            };
            let owner_part = &project.parts[owner_part];
            let Some(decl) = owner_part.param(name) else {
                self.out.push(
                    Code::Param,
                    prop.value.span,
                    format!(
                        "`{}` declares no param `{name}` to pass through",
                        owner_part.label
                    ),
                    "pass a param this part declares, or set the value directly".into(),
                );
                continue;
            };
            let left_unset =
                self.insts[parent].unset.get(name).cloned().or_else(|| {
                    (decl.off_by_default()).then(|| (prop.value.span, name.to_string()))
                });
            // A null set where the default is null is that default, so it passes on as unset,
            // but where it reaches a param that a null turns off.
            let turns_off = || inst.part.is_some_and(|p| takes_null(project, p, &prop.key));
            let passed = self.insts[parent]
                .args
                .get(name)
                .filter(|arg| !(decl.off_by_default() && arg.node.is_null()) || turns_off());
            if let Some(arg) = passed {
                args.insert(prop.key.clone(), arg.clone());
            } else if let Some((span, origin)) = left_unset {
                let child = part
                    .param(&prop.key)
                    .expect("an unknown param is skipped above");
                match (&child.default, &child.kind) {
                    (Some(_), _) => {}
                    (None, ParamKind::Through) => {
                        unset.insert(prop.key.clone(), (span, origin));
                    }
                    (None, _) => self.out.push(
                        Code::Param,
                        span,
                        format!(
                            "`{}` needs param `{}`, and `{origin}` passes nothing while it is unset",
                            inst.dotted(),
                            prop.key
                        ),
                        format!(
                            "give `{origin}` a default other than null, or set `{origin}` where this part is used"
                        ),
                    ),
                }
            } else if let Some(default) = &decl.default {
                let site = format!("{}.{name}", self.insts[parent].dotted());
                let dir = project
                    .sources
                    .file(owner_part.file)
                    .path
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_default();
                args.insert(
                    prop.key.clone(),
                    Arg {
                        node: default.clone(),
                        site,
                        dir,
                        catalog: catalog_id(project, owner_part),
                        explicit: false,
                    },
                );
            }
        }
        for decl in part.params.iter().filter(|d| d.default.is_none()) {
            if !instance.params.iter().any(|p| p.key == decl.name) {
                let names: Vec<&str> = part.params.iter().map(|p| p.name.as_str()).collect();
                self.out.push(
                    Code::Param,
                    instance.name_span,
                    format!("`{}` needs param `{}`", inst.dotted(), decl.name),
                    format!("{} takes {}", part.label, names.join(", ")),
                );
            }
        }
        Taken { args, unset }
    }

    fn make_pins(&mut self) {
        for inst in 0..self.insts.len() {
            let Some(part) = self.part(inst) else {
                continue;
            };
            // A part whose engine model was refused has that finding, so its pins add none.
            let refused = part.model.is_some() && part.bodies.is_empty();
            let mut found = Vec::new();
            for pin in &part.pins {
                let listed = part
                    .not_simulated
                    .iter()
                    .find(|(_, pins)| !refused && pins.contains(&pin.name))
                    .map(|(why, _)| why.clone());
                let reason = self.insts[inst].dropped.clone().or(listed);
                found.push(PinInfo {
                    inst,
                    name: pin.name.clone(),
                    label: matches!(pin.def, PinDef::Label(_)),
                    reason,
                    engine: false,
                    hole: part.holes.is_some(),
                });
            }
            for body in self.bodies(inst) {
                for (_, part_pin) in &body.pins {
                    if let Some(info) = found.iter_mut().find(|p| &p.name == part_pin) {
                        info.engine = true;
                    }
                }
            }
            for info in found {
                self.keys.insert((inst, info.name.clone()), self.pins.len());
                self.parent.push(self.pins.len());
                self.pins.push(info);
            }
        }
    }

    fn find(&mut self, key: usize) -> usize {
        let mut root = key;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut at = key;
        while self.parent[at] != root {
            let next = self.parent[at];
            self.parent[at] = root;
            at = next;
        }
        root
    }

    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[a.max(b)] = a.min(b);
        }
    }

    /// The pin a ref names from `inst`, walking one child per segment.
    fn resolve(&mut self, inst: usize, r: &Ref) -> Option<usize> {
        match self.lookup(inst, r) {
            Ok(key) => key,
            Err((code, message, hint)) => {
                self.out.push(code, r.span, message, hint);
                None
            }
        }
    }

    /// [`resolve`] without a finding. A part wire was already resolved while the part was
    /// joined, so claiming it later must not report that miss again.
    fn lookup(&self, inst: usize, r: &Ref) -> Result<Option<usize>, (Code, String, String)> {
        let mut at = inst;
        for (i, seg) in r.segs.iter().enumerate() {
            if at != ROOT && self.insts[at].part.is_none() {
                return Ok(None);
            }
            let prefix = r.segs[..i].join(".");
            let last = i + 1 == r.segs.len();
            if last && let Some(&key) = self.keys.get(&(at, seg.clone())) {
                return Ok(Some(key));
            }
            if !last && let Some(&child) = self.insts[at].children.get(seg) {
                at = child;
                continue;
            }
            return Err(self.unresolved(at, seg, &prefix, last));
        }
        Ok(None)
    }

    fn unresolved(&self, at: usize, seg: &str, prefix: &str, last: bool) -> (Code, String, String) {
        let children: Vec<&str> = self.insts[at].children.keys().map(String::as_str).collect();
        if last && let Some(&child) = self.insts[at].children.get(seg) {
            let pins = self.part(child).map(Part::pin_list).unwrap_or_default();
            let full = if prefix.is_empty() {
                seg.to_string()
            } else {
                format!("{prefix}.{seg}")
            };
            return (
                Code::UnknownPin,
                format!("`{full}` is a part, not a pin"),
                format!("name one of its pins; its pins: {pins}"),
            );
        }
        if at == ROOT {
            let hint = did_you_mean(seg, children.iter().copied(), "");
            return (
                Code::UnknownRef,
                format!("no part named `{seg}`"),
                format!("{hint}parts: {}", children.join(", ")),
            );
        }
        let part = self.part(at).expect("a resolved instance");
        let owner = if prefix.is_empty() {
            part.label.clone()
        } else {
            format!("`{prefix}`")
        };
        if last {
            let dotted = if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}.")
            };
            if part.holes.is_some() {
                let hint = crate::holes::near_hole_hint(
                    seg,
                    part.pins.iter().map(|p| p.name.as_str()),
                    &dotted,
                );
                return (
                    Code::UnknownPin,
                    format!("{owner} has no hole `{seg}`"),
                    format!(
                        "{hint}a {}'s holes are named row then column: {}",
                        part.label,
                        crate::holes::holes_text(part.pins.iter().map(|p| p.name.as_str()))
                    ),
                );
            }
            let hint = did_you_mean(seg, part.pins.iter().map(|p| p.name.as_str()), &dotted);
            let name = if prefix.is_empty() {
                "it".to_string()
            } else {
                prefix.to_string()
            };
            return (
                Code::UnknownPin,
                format!("{owner} has no pin `{seg}`"),
                format!(
                    "{hint}{name} is a {}; its pins: {}",
                    part.label,
                    part.pin_list()
                ),
            );
        }
        let hint = did_you_mean(seg, children.iter().copied(), "");
        (
            Code::UnknownRef,
            format!("{owner} has no part `{seg}`"),
            format!("{hint}its parts: {}", children.join(", ")),
        )
    }

    /// Joins labels to their child pins and every part's own wires. A part marked
    /// `not_simulated` contributes neither: its parent's wires still reach its pins.
    fn join_inside(&mut self) {
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let Some(part) = self.part(inst) else {
                continue;
            };
            let labels: Vec<(String, Vec<Ref>)> = part
                .pins
                .iter()
                .filter_map(|p| match &p.def {
                    PinDef::Label(refs) => Some((p.name.clone(), refs.clone())),
                    PinDef::Leads => None,
                })
                .collect();
            let wires: Vec<[Ref; 2]> = part.comp.wires.iter().map(|w| w.ends.clone()).collect();
            for (label, refs) in labels {
                let key = self.keys[&(inst, label)];
                for r in &refs {
                    if let Some(target) = self.resolve(inst, r) {
                        self.union(key, target);
                    }
                }
            }
            for [a, b] in wires {
                if let (Some(a), Some(b)) = (self.resolve(inst, &a), self.resolve(inst, &b)) {
                    self.union(a, b);
                }
            }
            for strip in part.holes.iter().flat_map(|h| &h.strips) {
                let keys: Vec<usize> = strip
                    .iter()
                    .filter_map(|hole| self.keys.get(&(inst, hole.clone())).copied())
                    .collect();
                for pair in keys.windows(2) {
                    self.union(pair[0], pair[1]);
                }
            }
        }
        self.joined_inside = (0..self.pins.len()).map(|key| self.find(key)).collect();
    }

    /// The wiring allowance on each net the maker wires, in farads, by net name: each scene wire
    /// on it by its kind and its length, or the distance between its ends in the layout when it
    /// gives none, and each breadboard strip it reaches through a seated lead or a scene wire's
    /// end, by its board's allowance. A net the maker wires joins the pins of
    /// two of the scene's own parts, a board with holes aside, so a net inside one part's design,
    /// such as a board's own LED line, is left out and the edge check leaves it to that part.
    fn wiring(&mut self, scene: &Scene, nets: &BTreeMap<usize, String>) -> BTreeMap<String, f64> {
        let mut farads: BTreeMap<String, f64> = BTreeMap::new();
        let mut cache = mount::Cache::default();
        let mut holes: Vec<usize> = self
            .seated
            .values()
            .flat_map(|seated| &seated.contacts)
            .map(|contact| contact.hole_key)
            .collect();
        for wire in &scene.comp.wires {
            let keys: Vec<usize> = (wire.ends.iter())
                .filter_map(|r| self.lookup(ROOT, r).ok().flatten())
                .collect();
            let Some(&key) = keys.first() else {
                continue;
            };
            holes.extend(&keys);
            let apart = match keys[..] {
                [a, b] if wire.length.is_none() => self.apart(a, b, &mut cache),
                _ => None,
            };
            let root = self.find(key);
            if let Some(net) = nets.get(&root) {
                *farads.entry(net.clone()).or_default() +=
                    crate::wiring::wire_farads(wire.kind, wire.length, apart);
            }
        }
        let mut strips: BTreeSet<(usize, usize)> = BTreeSet::new();
        for key in holes {
            let inst = self.pins[key].inst;
            let Some(board) = self.part(inst).and_then(|part| part.holes.as_ref()) else {
                continue;
            };
            let name = &self.pins[key].name;
            let Some(strip) = (board.strips.iter()).position(|strip| strip.contains(name)) else {
                continue;
            };
            if board.wiring <= 0.0 || !strips.insert((inst, strip)) {
                continue;
            }
            let root = self.find(key);
            if let Some(net) = nets.get(&root) {
                *farads.entry(net.clone()).or_default() += board.wiring;
            }
        }
        // Each net that joins two of the scene's own parts, by the parts it joins.
        let own: Vec<(usize, usize)> = (self.pins.iter().enumerate())
            .filter(|(_, pin)| {
                self.insts[pin.inst].path.len() == 1
                    && self.part(pin.inst).is_none_or(|part| part.holes.is_none())
            })
            .map(|(key, pin)| (key, pin.inst))
            .collect();
        let mut owners: BTreeMap<&String, BTreeSet<usize>> = BTreeMap::new();
        for (key, inst) in own {
            if let Some(net) = nets.get(&self.find(key)) {
                owners.entry(net).or_default().insert(inst);
            }
        }
        let wired: BTreeSet<String> = (owners.into_iter())
            .filter(|(_, parts)| parts.len() > 1)
            .map(|(net, _)| net.clone())
            .collect();
        farads.retain(|net, _| wired.contains(net));
        for net in wired {
            farads.entry(net).or_insert(0.0);
        }
        // To the femtofarad, so a sum of wires writes the same short number every time.
        for farads in farads.values_mut() {
            *farads = (*farads * 1e15).round() / 1e15;
        }
        farads
    }

    /// Meter between pins `a` and `b` in the layout, when both have a place, from the nearest
    /// two of their places, as a viewer draws a wire between them.
    fn apart(&self, a: usize, b: usize, cache: &mut mount::Cache) -> Option<f64> {
        let (a, b) = (self.placed_at(a, cache), self.placed_at(b, cache));
        let squared = (a.iter())
            .flat_map(|a| {
                b.iter()
                    .map(move |b| (0..3).map(|k| (a[k] - b[k]) * (a[k] - b[k])).sum())
            })
            .min_by(f64::total_cmp)?;
        Some(f64::sqrt(squared) / 1000.0)
    }

    /// Each place pin `key` has in the scene's frame, in mm, where a wire to it may end: a hole's
    /// mouth on a scene board the layout places, the hole a seated part's leg on that pin goes
    /// into, or else each lead tip of the pin on a part the layout places, the anchors a viewer
    /// draws a wire to. Empty when it has none.
    fn placed_at(&self, key: usize, cache: &mut mount::Cache) -> Vec<[f64; 3]> {
        let inst = self.pins[key].inst;
        let Some(part) = self.part(inst) else {
            return Vec::new();
        };
        if part.holes.is_some() {
            if self.insts[inst].path.len() != 1 {
                return Vec::new();
            }
            let Some(frame) = self.scene_frame(inst, &mount::Pose::default(), cache) else {
                return Vec::new();
            };
            return (self.holes(inst, part).iter())
                .filter(|hole| hole.key == key)
                .map(|hole| frame.point(hole.at))
                .collect();
        }
        let inside = self.joined_inside[key];
        let seated = (self.seated.values())
            .flat_map(|seated| &seated.contacts)
            .find(|contact| self.joined_inside[contact.pin_key] == inside);
        if let Some(contact) = seated {
            return self.placed_at(contact.hole_key, cache);
        }
        // The part's frame in the scene, through each parent's layout up to the scene's part.
        let parents = self.parents();
        let mut path = Vec::new();
        let mut at = inst;
        while self.insts[at].path.len() > 1 {
            let parent = parents[at];
            let Some(owner) = self.part(parent) else {
                return Vec::new();
            };
            let tree = self.tree(&mut cache.trees, owner.file);
            let name = self.insts[at].path.last().map_or("", String::as_str);
            path.push(
                view::placement(&tree["layout"][name])
                    .map_or(Frame::of([0.0; 3], [0.0; 3]), Frame::placed),
            );
            at = parent;
        }
        let Some(mut frame) = self.scene_frame(at, &mount::Pose::default(), cache) else {
            return Vec::new();
        };
        for inner in path.iter().rev() {
            frame = frame.then(inner);
        }
        let mut tips = Vec::new();
        self.lead_tips(inst, &self.pins[key].name, &frame, cache, &mut tips);
        tips
    }

    /// Each anchor tip of pin `pin` of `inst`, whose frame in the scene is `frame`, into `tips`:
    /// its own leads' anchors, or a label's child pins' at each child's place in the part's
    /// layout.
    fn lead_tips(
        &self,
        inst: usize,
        pin: &str,
        frame: &Frame,
        cache: &mut mount::Cache,
        tips: &mut Vec<[f64; 3]>,
    ) {
        let Some(part) = self.part(inst) else {
            return;
        };
        let Some(def) = part.pins.iter().find(|p| p.name == pin).map(|p| &p.def) else {
            return;
        };
        let tree = self.tree(&mut cache.trees, part.file);
        match def {
            PinDef::Leads => {
                let leads: Vec<u64> = (tree["pins"][pin].as_array().into_iter().flatten())
                    .filter_map(Value::as_u64)
                    .collect();
                for anchor in self.anchors_of(part) {
                    let lead = anchor["lead"].as_u64();
                    if lead.is_some_and(|lead| leads.contains(&lead))
                        && let Some(tip) = footprint::three(&anchor["at"])
                    {
                        tips.push(frame.point(tip));
                    }
                }
            }
            PinDef::Label(refs) => {
                for r in refs {
                    let Some((inner, owners)) = r.segs.split_last() else {
                        continue;
                    };
                    let (mut at, mut placed, mut owner_tree) = (inst, *frame, tree.clone());
                    let mut found = true;
                    for seg in owners {
                        let Some(&child) = self.insts[at].children.get(seg) else {
                            found = false;
                            break;
                        };
                        let place = view::placement(&owner_tree["layout"][seg.as_str()]);
                        placed = placed
                            .then(&place.map_or(Frame::of([0.0; 3], [0.0; 3]), Frame::placed));
                        at = child;
                        owner_tree = match self.part(at) {
                            Some(part) => self.tree(&mut cache.trees, part.file),
                            None => Value::Null,
                        };
                    }
                    if found {
                        self.lead_tips(at, inner, &placed, cache, tips);
                    }
                }
            }
        }
    }

    /// The holes of the strip `key` sits in, when `key` is a hole of a board.
    fn strip_of(&self, key: usize) -> Option<Vec<String>> {
        let inst = self.pins[key].inst;
        let name = self.pins[key].name.clone();
        let holes = self.part(inst)?.holes.as_ref()?;
        holes
            .strips
            .iter()
            .find(|strip| strip.iter().any(|hole| hole == &name))
            .cloned()
    }

    /// `board.hole` for the hole pin `key`.
    fn hole_label(&self, key: usize) -> String {
        let pin = &self.pins[key];
        format!("{}.{}", self.insts[pin.inst].dotted(), pin.name)
    }

    /// The nearest hole of `key`'s strip that no lead holds, as `board.hole`.
    ///
    /// `held` is the leads that are really there. A hole named here stays free for a later
    /// lead to conflict with.
    fn free_hole(&self, key: usize, held: &BTreeMap<usize, String>) -> Option<String> {
        let strip = self.strip_of(key)?;
        let inst = self.pins[key].inst;
        let at = strip.iter().position(|hole| hole == &self.pins[key].name)?;
        let board = self.insts[inst].dotted();
        let mut best: Option<(usize, usize)> = None;
        for (index, hole) in strip.iter().enumerate() {
            let Some(&hole_key) = self.keys.get(&(inst, hole.clone())) else {
                continue;
            };
            if held.contains_key(&hole_key) {
                continue;
            }
            let distance = index.abs_diff(at);
            if best.is_none_or(|(nearest, chosen)| {
                distance < nearest
                    || (distance == nearest && hole.as_str() < strip[chosen].as_str())
            }) {
                best = Some((distance, index));
            }
        }
        let (_, index) = best?;
        Some(format!("{board}.{}", strip[index]))
    }

    /// Free holes of `key`'s strip, in strip order, written as `owner`'s file writes a ref.
    fn free_holes(&self, key: usize, held: &BTreeMap<usize, String>, owner: usize) -> Vec<String> {
        self.open_holes(key, held)
            .into_iter()
            .map(|hole_key| self.as_written(owner, &self.hole_label(hole_key)))
            .collect()
    }

    /// Holes of `key`'s strip that no lead holds yet.
    fn open_holes(&self, key: usize, held: &BTreeMap<usize, String>) -> Vec<usize> {
        let Some(strip) = self.strip_of(key) else {
            return Vec::new();
        };
        let inst = self.pins[key].inst;
        strip
            .iter()
            .filter_map(|hole| self.keys.get(&(inst, hole.clone())).copied())
            .filter(|hole_key| !held.contains_key(hole_key))
            .collect()
    }

    /// `full`, a `board.hole` from the scene, written the way `owner`'s file writes a ref.
    /// A part's own wire says `bb.b1`. A scene wire to that same hole says `kit.bb.b1`.
    fn as_written(&self, owner: usize, full: &str) -> String {
        if owner == ROOT {
            return full.to_string();
        }
        let prefix = format!("{}.", self.insts[owner].dotted());
        full.strip_prefix(&prefix).unwrap_or(full).to_string()
    }

    /// How a finding names a wire. A part's refs are relative to that part, so the lead says
    /// which part they belong to.
    fn wire_lead(&self, owner: usize, ends: &[Ref; 2]) -> String {
        let end = |r: &Ref| {
            if owner == ROOT {
                format!("`{}`", r.text)
            } else {
                format!("`{}.{}`", self.insts[owner].dotted(), r.text)
            }
        };
        format!("the wire from {} to {}", end(&ends[0]), end(&ends[1]))
    }

    /// A breadboard hole holds one lead. Records a wire end that names a hole, or keeps the
    /// conflict when a plugged leg or an earlier end already names it. The hint is written
    /// once every lead is recorded, so it lists the holes that still hold none. Two pins of
    /// one part in one strip is a different fault, reported later as `scene.shorted`.
    fn note_end(
        &self,
        end: HoleEnd<'_>,
        held: &mut BTreeMap<usize, String>,
        doubled: &mut Vec<Doubled>,
    ) {
        if self.strip_of(end.key).is_none() {
            return;
        }
        let Some(other) = held.get(&end.key).cloned() else {
            held.insert(end.key, end.lead.to_string());
            return;
        };
        doubled.push(Doubled {
            key: end.key,
            span: end.span,
            owner: end.owner,
            lead: end.lead.to_string(),
            other,
        });
    }

    /// Each part's own wires, after the legs are seated. A pin that is not a hole, such as a
    /// header pin, is not a breadboard hole and can still take more than one wire.
    fn note_part_wires(&self, held: &mut BTreeMap<usize, String>, doubled: &mut Vec<Doubled>) {
        let mut wires = Vec::new();
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let Some(part) = self.part(inst) else {
                continue;
            };
            for wire in &part.comp.wires {
                wires.push((inst, wire.ends.clone()));
            }
        }
        for (inst, ends) in wires {
            let keys: Vec<Option<usize>> = ends
                .iter()
                .map(|r| self.lookup(inst, r).ok().flatten())
                .collect();
            let lead = self.wire_lead(inst, &ends);
            for (i, end) in ends.iter().enumerate() {
                let Some(key) = keys[i] else { continue };
                self.note_end(
                    HoleEnd {
                        key,
                        span: end.span,
                        owner: inst,
                        lead: &lead,
                    },
                    held,
                    doubled,
                );
            }
        }
    }

    fn report_doubled(&mut self, held: &BTreeMap<usize, String>, doubled: Vec<Doubled>) {
        for hole in doubled {
            let hint = shared_hole_hint(&self.free_holes(hole.key, held, hole.owner));
            let name = self.hole_label(hole.key);
            self.out.push(
                Code::Layout,
                hole.span,
                format!(
                    "{} names {name}, which {} already holds",
                    hole.lead, hole.other
                ),
                hint,
            );
        }
    }

    /// Each scene wire end is checked against the net it reaches inside its part, before the
    /// scene's own wires join anything. Then the scene's wires join.
    fn check_scene_wires(&mut self, scene: &Scene) {
        let mut sets: BTreeMap<usize, (bool, Option<String>)> = BTreeMap::new();
        let mut members: Vec<(String, usize)> = (0..self.pins.len())
            .map(|k| (self.flat_pin(k), k))
            .collect();
        members.sort();
        for (_, key) in members {
            let root = self.find(key);
            let entry = sets.entry(root).or_insert((false, None));
            entry.0 |= self.pins[key].engine;
            if entry.1.is_none() {
                entry.1 = self.pins[key].reason.clone();
            }
        }
        for key in 0..self.pins.len() {
            if let Some((false, Some(reason))) = sets.get(&self.find(key)) {
                self.unsimulated.insert(key, reason.clone());
            }
        }
        let mut held: BTreeMap<usize, String> = BTreeMap::new();
        for seated in self.seated.values() {
            for contact in &seated.contacts {
                held.insert(contact.hole_key, format!("`{}`", contact.shown));
            }
        }
        let mut doubled = Vec::new();
        self.note_part_wires(&mut held, &mut doubled);
        let mut joins = Vec::new();
        for wire in &scene.comp.wires {
            let ends: Vec<Option<usize>> =
                wire.ends.iter().map(|r| self.resolve(ROOT, r)).collect();
            for (r, key) in wire.ends.iter().zip(&ends) {
                let Some(key) = key else { continue };
                let root = self.find(*key);
                if let Some((false, Some(reason))) = sets.get(&root) {
                    self.out.push(
                        Code::NotSimulated,
                        r.span,
                        format!("{}: {reason}", r.text),
                        "wire to a pin the engine simulates".into(),
                    );
                }
            }
            let lead = self.wire_lead(ROOT, &wire.ends);
            for (r, key) in wire.ends.iter().zip(&ends) {
                let Some(key) = *key else { continue };
                self.note_end(
                    HoleEnd {
                        key,
                        span: r.span,
                        owner: ROOT,
                        lead: &lead,
                    },
                    &mut held,
                    &mut doubled,
                );
            }
            if let [Some(a), Some(b)] = ends[..] {
                joins.push((a, b, wire));
            }
        }
        self.report_doubled(&held, doubled);
        let mut supplies = self.held_apart();
        for (a, b, wire) in joins {
            self.union(a, b);
            let shorted: Vec<HeldApart> = supplies
                .extract_if(.., |supply| self.find(supply.p) == self.find(supply.n))
                .collect();
            for supply in &shorted {
                self.short(supply, wire);
            }
        }
    }

    /// Each voltage source whose two pins the parts' own wires keep on two nets, with a name
    /// for each of those nets. A scene wire that joins them is a short: no solve can hold two
    /// pins of one net apart. A net a diode feeds from the source's `p` net, such as the Nano's
    /// 5V rail behind its USB Schottky, is held apart from `n` the same way, since a wire from it
    /// to `n` puts the source across the diode alone.
    fn held_apart(&mut self) -> Vec<HeldApart> {
        let mut sources = Vec::new();
        let mut diodes = Vec::new();
        for inst in 1..self.insts.len() {
            for body in self.bodies(inst) {
                let pin = |name: &str| {
                    body.pins
                        .iter()
                        .find(|(engine, _)| *engine == name)
                        .map(|(_, pin)| self.keys[&(inst, pin.clone())])
                };
                match body.kind.as_str() {
                    "voltage_source" => {
                        if let (Some(p), Some(n)) = (pin("p"), pin("n")) {
                            sources.push((inst, p, n));
                        }
                    }
                    "diode" => {
                        if let (Some(anode), Some(cathode)) = (pin("anode"), pin("cathode")) {
                            diodes.push((anode, cathode));
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        for (inst, p, n) in sources {
            if self.find(p) == self.find(n) {
                continue;
            }
            let mut held = vec![p];
            let mut more = true;
            while more {
                more = false;
                for &(anode, cathode) in &diodes {
                    let fed = held.iter().any(|&net| self.find(net) == self.find(anode));
                    let known = held.iter().any(|&net| self.find(net) == self.find(cathode));
                    if fed && !known && self.find(cathode) != self.find(n) {
                        held.push(cathode);
                        more = true;
                    }
                }
            }
            for p in held {
                out.push(HeldApart {
                    inst,
                    p,
                    n,
                    names: [self.side_name(p, &[]), self.side_name(n, &[])],
                });
            }
        }
        out
    }

    /// A name for the net `key` is on before the scene's wires join anything: the smallest pin
    /// of a scene part on it, such as `nano.5V`, else `key` itself. A pin of a scene part in
    /// `last` names it only when no other does.
    fn side_name(&mut self, key: usize, last: &[&str]) -> String {
        let root = self.find(key);
        let mut top = Vec::new();
        for k in 0..self.pins.len() {
            let inst = &self.insts[self.pins[k].inst];
            if inst.path.len() != 1 || self.pins[k].hole || inst.dropped.is_some() {
                continue;
            }
            let name = format!("{}.{}", inst.dotted(), self.pins[k].name);
            let named = (last.contains(&inst.path[0].as_str()), name);
            if self.find(k) == root {
                top.push(named);
            }
        }
        top.into_iter().min().map_or_else(
            || {
                format!(
                    "{}.{}",
                    self.insts[self.pins[key].inst].dotted(),
                    self.pins[key].name
                )
            },
            |(_, name)| name,
        )
    }

    /// An error for each voltage source with no series resistance that holds the two nets another
    /// one does, such as a second USB cable's.
    fn two_supplies(&mut self, parts: &[Written]) -> Findings {
        let mut out = Findings::default();
        let mut first: BTreeMap<(&str, &str), &Written> = BTreeMap::new();
        for part in parts {
            let fields = &part.fields;
            if fields["kind"] != "voltage_source" || !fields["series_resistance"].is_null() {
                continue;
            }
            let (Some(p), Some(n)) = (fields["pins"]["p"].as_str(), fields["pins"]["n"].as_str())
            else {
                continue;
            };
            let Some(&other) = first.get(&(p, n)) else {
                first.insert((p, n), part);
                continue;
            };
            let paths = [other, part].map(|of| (&self.insts[of.inst].path, &of.body));
            // The scene's own parts, or the path of each inside the one part that holds both.
            let one = paths[0].0[0] == paths[1].0[0];
            let [a, b] = paths.map(|(path, body)| match body {
                Some(body) if one => format!("{}.{body}", path.join(".")),
                _ if one => path.join("."),
                _ => path[0].clone(),
            });
            let body = (self.part(part.inst).into_iter().flat_map(|of| &of.bodies))
                .find(|body| body.name == part.body);
            let pin = body.and_then(|body| body.pins.iter().find(|(engine, _)| *engine == "p"));
            let Some((_, pin)) = pin else { continue };
            let net = self.side_name(self.keys[&(part.inst, pin.clone())], &[&a, &b]);
            out.push(
                Code::TwoSupplies,
                self.insts[part.inst].top_span,
                format!("`{a}` and `{b}` both power `{net}`"),
                "orbe runs with one of them, so remove the other".into(),
            );
        }
        out
    }

    fn short(&mut self, supply: &HeldApart, wire: &crate::model::Wire) {
        let [p, n] = &supply.names;
        let source = self.insts[supply.inst].dotted();
        let [a, b] = &wire.ends;
        let ends = [a.text.as_str(), b.text.as_str()];
        let message = if ends == [p.as_str(), n.as_str()] || ends == [n.as_str(), p.as_str()] {
            format!(
                "the wire from `{}` to `{}` shorts the supply `{source}`, which holds the two apart",
                a.text, b.text
            )
        } else {
            format!(
                "the wire from `{}` to `{}` joins `{p}` to `{n}`, which the supply `{source}` holds apart, so it shorts that supply",
                a.text, b.text
            )
        };
        self.out.push(
            Code::Engine("net.short"),
            a.span,
            message,
            format!(
                "remove the wire; a load from `{p}` to `{n}` needs a part that limits its current, such as a resistor"
            ),
        );
    }

    fn flat_pin(&self, key: usize) -> String {
        // The engine name is a letter then letters, digits and `_`. A sheet pin `+` or `-`
        // stays that in the scene and becomes `plus` or `minus` on the net.
        let pin = match self.pins[key].name.as_str() {
            "+" => "plus",
            "-" => "minus",
            name => name,
        };
        format!("{}__{pin}", self.insts[self.pins[key].inst].flat())
    }

    fn kept(&self, key: usize) -> bool {
        self.insts[self.pins[key].inst].dropped.is_none()
    }

    /// Each net with an engine pin, by its root, with its name: a `nets` name, else the
    /// smallest label, else the smallest member pin, each flattened. A hole never names a net,
    /// so a circuit on a breadboard has the names it has wired directly. [`ground`] then names
    /// the ground net `GND` when the scene's `nets` leaves that name free.
    fn name_nets(&mut self, scene: &Scene) -> BTreeMap<usize, String> {
        let mut named: BTreeMap<usize, String> = BTreeMap::new();
        let mut from_scene = BTreeSet::new();
        let mut engine: BTreeMap<usize, bool> = BTreeMap::new();
        for key in 0..self.pins.len() {
            let root = self.find(key);
            *engine.entry(root).or_default() |= self.pins[key].engine;
        }
        for (name, span, r) in &scene.nets {
            self.note_long(*span, name, true);
            let Some(key) = self.resolve(ROOT, r) else {
                continue;
            };
            let root = self.find(key);
            if !engine.get(&root).copied().unwrap_or_default() {
                self.out.push(
                    Code::NotSimulated,
                    r.span,
                    format!(
                        "net `{name}` names `{}`, whose net has no simulated pin",
                        r.text
                    ),
                    "name a pin the engine simulates".into(),
                );
            } else if let Some(other) = named.get(&root) {
                self.out.push(
                    Code::Duplicate,
                    *span,
                    format!("`{name}` names the net `{other}` already names"),
                    "give a net one name".into(),
                );
            } else {
                named.insert(root, name.clone());
                from_scene.insert(root);
            }
        }
        let mut labels: BTreeMap<usize, String> = BTreeMap::new();
        let mut members: BTreeMap<usize, String> = BTreeMap::new();
        for key in 0..self.pins.len() {
            if !self.kept(key) || self.pins[key].hole {
                continue;
            }
            let root = self.find(key);
            if !engine[&root] {
                continue;
            }
            let flat = self.flat_pin(key);
            let pool = if self.pins[key].label {
                &mut labels
            } else {
                &mut members
            };
            let slot = pool.entry(root).or_insert_with(|| flat.clone());
            if flat < *slot {
                *slot = flat;
            }
        }
        for (root, name) in labels.into_iter().chain(members) {
            named.entry(root).or_insert(name);
        }
        for (root, name) in &named {
            if from_scene.contains(root) {
                continue;
            }
            let span = self.insts[self.pins[*root].inst].top_span;
            self.note_long(span, name, false);
        }
        named
    }

    /// A ground the scene can name. A top part's `GND` pin, or the pin its `ground` names,
    /// and `nano` when that part is there. With no such pin, a placeholder, never a board
    /// the scene does not have.
    fn ground_hint(&self) -> String {
        format!(
            "name one in the scene, as \"ground\": \"{}\"",
            self.ground_example()
        )
    }

    fn ground_example(&self) -> String {
        let mut found = Vec::new();
        for inst in 1..self.insts.len() {
            if self.insts[inst].path.len() != 1 || self.insts[inst].dropped.is_some() {
                continue;
            }
            let Some(part) = self.part(inst) else {
                continue;
            };
            let Some(pin) = ground_pin_of(part) else {
                continue;
            };
            found.push((self.insts[inst].path[0].as_str(), pin));
        }
        if let Some((id, pin)) = found.iter().find(|(id, _)| *id == "nano") {
            return format!("{id}.{pin}");
        }
        found.sort_by_key(|(id, _)| *id);
        match found.first() {
            Some((id, pin)) => format!("{id}.{pin}"),
            None => "<part>.<pin>".into(),
        }
    }

    /// The ground the scene names, or else the first one a part names. A scene part with two
    /// grounds inside it on two nets is refused, and a second part's may be its circuit's own, as
    /// [`own_grounds`](Self::own_grounds) says.
    /// That net is named `GND` when the scene's `nets` does not give `GND` to a net, unless the
    /// scene already named this net.
    fn ground(&mut self, scene: &Scene, nets: &mut BTreeMap<usize, String>) -> Option<String> {
        let mut grounds: Vec<(Option<usize>, String)> = Vec::new();
        let mut inside: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(r) = &scene.comp.ground {
            let key = self.resolve(ROOT, r)?;
            grounds.push((Some(key), r.text.clone()));
        } else {
            for inst in 1..self.insts.len() {
                if self.insts[inst].dropped.is_some() {
                    continue;
                }
                let Some(r) = self.part(inst).and_then(|p| p.comp.ground.clone()) else {
                    continue;
                };
                let key = self.resolve(inst, &r);
                let text = format!("{}.{}", self.insts[inst].dotted(), r.text);
                let top = self.insts[inst].path[0].clone();
                let first = *inside.entry(top.clone()).or_insert(grounds.len());
                if let Some((Some(other), other_text)) = grounds.get(first)
                    && let (Some(key), other) = (key, *other)
                    && self.find(key) != self.find(other)
                {
                    self.out.push(
                        Code::Ground,
                        scene.span,
                        format!("the grounds `{other_text}` and `{text}` sit on different nets"),
                        format!("join them inside `{top}`, since a part has one ground"),
                    );
                    return None;
                }
                grounds.push((key, text));
            }
        }
        let span = scene.span;
        let hint = self.ground_hint();
        let resolved: Vec<(Option<usize>, &String)> = grounds
            .iter()
            .map(|(key, text)| (key.map(|key| self.find(key)), text))
            .collect();
        let Some((first_root, first_text)) = resolved.first().copied() else {
            if self.insts[1..].iter().all(|i| i.part.is_some()) {
                self.out.push(
                    Code::Ground,
                    span,
                    "nothing in the scene names a ground",
                    hint,
                );
            }
            return None;
        };
        let named = |root: Option<usize>| root.and_then(|root| nets.get(&root).map(String::as_str));
        let Some(first) = named(first_root) else {
            self.out.push(
                Code::Ground,
                span,
                format!("the ground `{first_text}` is on no simulated net"),
                hint,
            );
            return None;
        };
        let Some(root) = first_root else {
            return Some(first.to_string());
        };
        let kept = scene.nets.iter().any(|(name, _, _)| name == first);
        let gnd_taken = scene.nets.iter().any(|(name, _, _)| name == "GND")
            || nets
                .iter()
                .any(|(other, name)| *other != root && name == "GND");
        if kept || gnd_taken {
            return Some(first.to_string());
        }
        nets.insert(root, "GND".to_string());
        Some("GND".to_string())
    }

    /// Gives each circuit that shares nothing with the one on `ground` a ground of its own, by
    /// naming that net `ground` in `nets` too. It is the first ground a part in the circuit names,
    /// or else the minus side of its lowest source, such as a motor's battery behind a relay.
    fn own_grounds(
        &mut self,
        ground: Option<&str>,
        nets: &mut BTreeMap<usize, String>,
    ) -> Vec<OwnGround> {
        let Some(ground) = ground else {
            return Vec::new();
        };
        let root: Vec<usize> = (0..self.pins.len()).map(|key| self.find(key)).collect();
        let mut linked = root.clone();
        let mut named: Vec<usize> = Vec::new();
        // Each source's part, plus and minus nets, and what joins two nets inside a part.
        let mut sources: Vec<(&str, [usize; 2])> = Vec::new();
        let mut passives: Vec<(&str, [usize; 2])> = Vec::new();
        // The nets each side of an engine part sits on, but for a source's.
        let mut sides: Vec<Vec<usize>> = Vec::new();
        for (id, inst) in self.insts.iter().enumerate().skip(1) {
            let Some(part) = self.part(id) else {
                continue;
            };
            let top = inst.path[0].as_str();
            let on = |pin: &str| root[self.keys[&(id, pin.to_string())]];
            if inst.dropped.is_some() {
                // What orbe leaves out may join anything it touches.
                let own: Vec<usize> = part.pins.iter().map(|pin| on(&pin.name)).collect();
                (own.windows(2)).for_each(|pair| lint::unite(&mut linked, pair[0], pair[1]));
                continue;
            }
            for body in self.bodies(id) {
                // A relay's coil passes nothing to its contacts.
                let (coil, rest): (Vec<_>, Vec<_>) = (body.pins.iter())
                    .partition(|(pin, _)| body.kind == "relay" && pin.starts_with("coil"));
                for side in [coil, rest] {
                    let side: Vec<usize> = side.iter().map(|(_, pin)| on(pin)).collect();
                    (side.windows(2)).for_each(|pair| lint::unite(&mut linked, pair[0], pair[1]));
                    if let ([a, b], true) = (&side[..], body.kind != "voltage_source") {
                        passives.push((top, [*a, *b]));
                    }
                    if body.kind != "voltage_source" {
                        sides.push(side);
                    }
                }
                let end = |name: &str| body.pins.iter().find(|(pin, _)| *pin == name);
                if let ("voltage_source", Some((_, p)), Some((_, n))) =
                    (body.kind.as_str(), end("p"), end("n"))
                {
                    sources.push((top, [on(p), on(n)]));
                }
            }
            if let Some(Ok(Some(key))) = part.comp.ground.as_ref().map(|r| self.lookup(id, r)) {
                named.push(root[key]);
            }
        }
        let mut tops_on: BTreeMap<usize, BTreeSet<&str>> = BTreeMap::new();
        for (pin, &root) in self.pins.iter().zip(&root) {
            if let (false, Some(top)) = (pin.hole, self.insts[pin.inst].path.first()) {
                tops_on.entry(root).or_default().insert(top);
            }
        }
        // A battery with one lead loose has no circuit to be the ground of, unless its own part
        // closes one.
        let mut closed = root.clone();
        for pair in sides.iter().flat_map(|side| side.windows(2)) {
            lint::unite(&mut closed, pair[0], pair[1]);
        }
        let all = sources.clone();
        sources.retain(|(top, ends)| {
            let wired = |on: &&BTreeSet<&str>| on.len() > 1 && on.contains(top);
            tops_on.values().filter(wired).count() > 1 || {
                let mut closed = closed.clone();
                for (_, [p, n]) in all.iter().filter(|(_, other)| other != ends) {
                    lint::unite(&mut closed, *p, *n);
                }
                lint::find(&mut closed, ends[0]) == lint::find(&mut closed, ends[1])
            }
        });
        // The nets each source holds up, through what is inside its part, such as a cell's own
        // resistance. The minus side of a battery stacked on another is one of them.
        let mut held: BTreeSet<usize> = BTreeSet::new();
        for (top, [p, n]) in &sources {
            let mut up = BTreeSet::from([*p]);
            while let Some(next) = (passives.iter().filter(|(of, _)| of == top))
                .flat_map(|&(_, [a, b])| [(a, b), (b, a)])
                .find(|(a, b)| up.contains(a) && b != n && !up.contains(b))
            {
                up.insert(next.1);
            }
            held.extend(up);
        }
        let minus: Vec<usize> = sources.iter().map(|&(_, [_, n])| n).collect();
        let (stacked, lowest): (Vec<usize>, Vec<usize>) =
            minus.into_iter().partition(|n| held.contains(n));
        let mut done: BTreeSet<usize> = (nets.iter())
            .filter(|(_, name)| *name == ground)
            .map(|(&root, _)| lint::find(&mut linked, root))
            .collect();
        let mut own = Vec::new();
        for net in named.into_iter().chain(lowest).chain(stacked) {
            if !done.insert(lint::find(&mut linked, net)) {
                continue;
            }
            let Some(name) = nets.get(&net).cloned() else {
                continue;
            };
            let circuit = lint::find(&mut linked, net);
            let of = (nets.iter())
                .filter(|&(&root, _)| lint::find(&mut linked, root) == circuit)
                .map(|(_, name)| name.clone())
                .collect();
            nets.insert(net, ground.to_string());
            let pins = (self.pins.iter().zip(&root))
                .filter(|&(_, &on)| on == net)
                .map(|(pin, _)| format!("{}.{}", self.insts[pin.inst].dotted(), pin.name))
                .collect();
            own.push(OwnGround {
                name,
                pins,
                nets: of,
            });
        }
        own
    }

    /// Each net a pin of one of the scene's own parts is on, though its name is of a pin inside a
    /// part, with more than one `__`. A net takes the smallest name on it, so a part of the user's
    /// own that wraps a module as `BMP` names the 3.3 V it is wired to `hub__BMP__VCC`.
    fn scene_pins(&mut self, nets: &BTreeMap<usize, String>) -> BTreeSet<String> {
        let mut on = BTreeSet::new();
        for key in 0..self.pins.len() {
            if self.insts[self.pins[key].inst].path.len() != 1 || !self.kept(key) {
                continue;
            }
            let root = self.find(key);
            let name = nets.get(&root);
            on.extend(name.filter(|name| name.matches("__").nth(1).is_some()));
        }
        on.into_iter().cloned().collect()
    }

    /// The supply and ground pins of each scene part made of engine parts that have none, such as
    /// a relay module, by the names its part file gives them. The engine judges such a part by
    /// them. A pin no engine part of its sits on is left out.
    fn modules(&mut self, nets: &BTreeMap<usize, String>, parts: &[Written]) -> Map<String, Value> {
        let mut out = Map::new();
        let tops: Vec<(String, usize)> = self.insts[ROOT]
            .children
            .iter()
            .map(|(name, &inst)| (name.clone(), inst))
            .collect();
        for (name, inst) in tops {
            let inside = format!("{name}__");
            let mut own = parts
                .iter()
                .filter(|part| part.name == name || part.name.starts_with(&inside))
                .peekable();
            if own.peek().is_none() || own.clone().any(|part| part.states_power()) {
                continue;
            }
            let on: BTreeSet<&str> = own.flat_map(Written::nets).collect();
            let pin = |this: &mut Self, pin: &str| {
                let net = this.pin_net(inst, pin, nets)?;
                on.contains(net.as_str()).then_some(net)
            };
            let mut supplies = Vec::new();
            for group in MODULE_SUPPLIES {
                let group: Map<String, Value> = group
                    .iter()
                    .filter_map(|name| Some(((*name).to_string(), pin(self, name)?.into())))
                    .collect();
                if !group.is_empty() {
                    supplies.push(Value::Object(group));
                }
            }
            if supplies.is_empty() {
                continue;
            }
            let ground = MODULE_GROUNDS.iter().find_map(|name| pin(self, name));
            let mut module = json!({ "supplies": supplies });
            if let Some(ground) = ground {
                module["ground"] = ground.into();
            }
            out.insert(name, module);
        }
        out
    }

    /// Writes netlist v1 and has the engine check it, even when the reader has findings, so
    /// one run reports both. A part the engine's schema refuses is left out with the finding
    /// that says why, and the rest are checked again. With `apart`, the engine also reads the
    /// netlist by the net names it gives.
    fn write(
        &mut self,
        scene: &Scene,
        nets: &BTreeMap<usize, String>,
        ground: Option<String>,
        apart: Option<&BTreeMap<usize, String>>,
    ) -> Option<(Netlist, Option<orbe_engine::netlist::Netlist>)> {
        let mut parts = Vec::new();
        let mut pin_capacitance: BTreeMap<String, f64> = BTreeMap::new();
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() {
                continue;
            }
            let Some(part) = self.part(inst) else {
                continue;
            };
            // The model is written once, so it moves out rather than copying a large text,
            // such as firmware, it may hold.
            let Some((model, set_by)) = self
                .built
                .get_mut(&inst)
                .map(|(model, set_by)| (std::mem::take(model), set_by.clone()))
            else {
                continue;
            };
            for body in &part.bodies {
                let mut flat = self.insts[inst].flat();
                let fields;
                let mut set_here = SetBy::new();
                if let Some(name) = &body.name {
                    flat = format!("{flat}__{name}");
                    fields = model.get(name).cloned().unwrap_or(Value::Null);
                    let prefix = format!("/{name}");
                    set_here = set_by
                        .iter()
                        .filter(|(p, _)| within(p, &prefix))
                        .map(|(p, s)| (p[prefix.len()..].to_string(), s.clone()))
                        .collect();
                } else {
                    fields = model.clone();
                    set_here.clone_from(&set_by);
                }
                let pins = self.body_pins(inst, body, nets);
                let mut object = match fields {
                    Value::Object(map) => map,
                    _ => Map::new(),
                };
                object.remove("pins");
                // The edge check reads a chip pin's capacitance from the netlist's own map, so
                // the engine kind never sees it.
                if let Some(farads) = object
                    .remove("pin_capacitance")
                    .and_then(|field| field["value"].as_f64())
                {
                    pin_capacitance.insert(flat.clone(), farads);
                }
                // A warning names the file of a glass's settings by its path in the project.
                if let Some(Value::String(file)) =
                    (object.get_mut("glass_settings")).and_then(|glass| glass.get_mut("file"))
                {
                    *file = format!("{}/{file}", self.part_folder(inst, part));
                }
                object.insert("name".into(), Value::String(flat.clone()));
                object.insert("kind".into(), Value::String(body.kind.clone()));
                object.insert("pins".into(), Value::Object(pins));
                if body.kind == "esp32s3" && !self.usb_host(inst, body) {
                    object.insert("usb_host".into(), Value::Bool(false));
                }
                if matches!(body.kind.as_str(), "esp32" | "esp32s3") {
                    let mut path = self.insts[inst].dotted();
                    if let Some(name) = &body.name {
                        path = format!("{path}.{name}");
                    }
                    let mac = crate::params::mac_text(crate::params::derived_mac(&path));
                    object.insert("mac".into(), Value::String(mac));
                }
                // A file orbe carries, such as the ROM, where the part sets none. Without its
                // bytes the engine names the missing blob.
                if let Some(entry) = crate::built_in::for_chip(&body.kind, &object) {
                    if let Some(bytes) = crate::built_in::bytes(entry) {
                        self.blobs.add(bytes);
                    }
                    object.insert(
                        entry.field.into(),
                        serde_json::json!({ "sha256": entry.sha256, "bytes": entry.bytes }),
                    );
                }
                let mut object = Value::Object(object);
                whole_numbers(&mut object);
                drop_sources(&mut object);
                if body.kind == "esp32"
                    && let Some(Value::Array(flash)) = object.pointer_mut("/firmware/flash")
                {
                    crate::boot_record::add(flash, &mut self.blobs);
                }
                parts.push(Written {
                    inst,
                    body: body.name.clone(),
                    name: flat,
                    set_by: set_here,
                    fields: object,
                });
            }
        }
        let mut names: Vec<String> = nets.values().cloned().collect();
        names.sort();
        names.dedup();
        let ground_name = ground
            .clone()
            .or_else(|| names.first().cloned())
            .unwrap_or_default();
        names.retain(|n| *n != ground_name);
        names.insert(0, ground_name.clone());
        let mut head = json!({
            "version": 1,
            "seed": scene.seed,
            "analysis": { "transient": { "stop_ps": Scene::STOP_PS, "max_step_ps": scene.max_step_ps, "grid_ps": GRID_PS } },
            "ground": ground_name,
            "nets": names,
        });
        let open = self.quiet_floating(nets);
        if !open.is_empty() {
            head["open"] = json!(open);
        }
        let scene_pins = self.scene_pins(nets);
        if !scene_pins.is_empty() {
            head["scene_pins"] = json!(scene_pins);
        }
        let modules = self.modules(nets, &parts);
        if !modules.is_empty() {
            head["modules"] = Value::Object(modules);
        }
        head["wiring"] = json!(self.wiring(scene, nets));
        if !pin_capacitance.is_empty() {
            head["pin_capacitance"] = json!(pin_capacitance);
        }
        if let Some(world) = world(scene, parts.iter().map(|part| &part.fields)) {
            head["world"] = world;
        }
        let made_up = self.made_up(scene, &parts);
        let two_supplies = self.two_supplies(&parts);
        if let Some(network) = &scene.network {
            head["network"] = network.netlist();
        }
        let head = Head(head);
        let alone = head.alone();
        let clean = self.out.is_empty();
        let mut left_out: BTreeMap<usize, Reported> = BTreeMap::new();
        let mut read_alone = false;
        let (text, engine) = loop {
            let kept: Vec<usize> = (0..parts.len())
                .filter(|i| !left_out.contains_key(i))
                .collect();
            let fields: Vec<&Value> = kept.iter().map(|&i| &parts[i].fields).collect();
            let text = if left_out.is_empty() {
                head.text(&fields, true)
            } else {
                head.keeping(&fields).text(&fields, true)
            };
            let diagnostics = match orbe_engine::netlist::parse_with(text.as_bytes(), &self.blobs) {
                Ok(engine) => break (text, Some(engine)),
                Err(diagnostics) => diagnostics,
            };
            // Kept only while no part is refused, so it is not held while each part is read
            // again on its own.
            let mut text = Some(text);
            let quiet = !clean || !left_out.is_empty();
            let mut refused = false;
            for diagnostic in &diagnostics {
                let value = serde_json::to_value(diagnostic).unwrap_or_default();
                let index = value["data"]["path"]
                    .as_str()
                    .and_then(|p| p.strip_prefix("parts["))
                    .and_then(|p| p.split(']').next())
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| kept.get(i).copied());
                if diagnostic.code() == "netlist.syntax"
                    && let Some(i) = index
                {
                    text = None;
                    let reported = match self.failed.get(&parts[i].inst) {
                        Some(reported) => *reported,
                        None => self.schema_finding(&parts[i], &alone, &value),
                    };
                    left_out.insert(i, reported);
                    refused = true;
                    // The engine stops at the first part it refuses. Reading the whole
                    // netlist again for each refused part takes time in the square of the
                    // parts, so every other part is read on its own, once.
                    if !read_alone {
                        read_alone = true;
                        for &j in &kept {
                            if left_out.contains_key(&j) {
                                continue;
                            }
                            let Some(value) =
                                engine::refused(&alone, &parts[j].fields, &self.blobs)
                            else {
                                continue;
                            };
                            let reported = match self.failed.get(&parts[j].inst) {
                                Some(reported) => *reported,
                                None => self.schema_finding(&parts[j], &alone, &value),
                            };
                            left_out.insert(j, reported);
                        }
                    }
                    continue;
                }
                let origin = index.or_else(|| {
                    value["refs"]
                        .as_array()
                        .and_then(|r| r.first())
                        .and_then(Value::as_str)
                        .and_then(|r| r.strip_prefix('#'))
                        .map(|r| r.split('.').next().unwrap_or(r))
                        .and_then(|name| parts.iter().position(|w| w.name == name))
                });
                self.engine_finding(diagnostic, &value, origin.map(|i| &parts[i]), quiet);
            }
            if let (false, Some(text)) = (refused, text) {
                break (text, None);
            }
        };
        // A netlist the engine refused has findings already, and no ratings to read.
        let rated = engine.map(|engine| {
            let mut rated = map::Rated::new();
            for (code, quantity) in orbe_engine::rated_quantities(&engine) {
                rated.entry(quantity.to_string()).or_default().push(code);
            }
            rated
        });
        let accepts = self.accepts(nets, rated.as_ref());
        let only_firmware = self.past_firmware && self.out.only(Code::FirmwareMissing);
        if (!self.out.is_empty() && !only_firmware) || ground.is_none() {
            return None;
        }
        if only_firmware {
            self.without_firmware = left_out.keys().map(|&i| parts[i].name.clone()).collect();
        }
        let view = self.view(Some(&text));
        let seats = self
            .seated
            .values()
            .flat_map(|seated| &seated.contacts)
            .map(|contact| Seat {
                pin: contact.shown.clone(),
                board: self.insts[contact.board].dotted(),
                hole: contact.hole.clone(),
            })
            .collect();
        let count = parts.len() - left_out.len();
        // The same netlist with each circuit's own ground on a net of its own, by `apart`.
        let apart = apart.map(|nets| {
            let mut head = head.0;
            let mut all: BTreeSet<&String> = nets.values().collect();
            all.remove(&ground_name);
            head["nets"] = std::iter::once(&ground_name).chain(all).cloned().collect();
            for part in &mut parts {
                let bodies = &self.part(part.inst).expect("a written part").bodies;
                let body = bodies.iter().find(|body| body.name == part.body);
                let body = body.expect("a written body");
                part.fields["pins"] = Value::Object(self.body_pins(part.inst, body, nets));
            }
            head["scene_pins"] = json!(self.scene_pins(nets));
            head["modules"] = Value::Object(self.modules(nets, &parts));
            let kept = (0..parts.len()).filter(|i| !left_out.contains_key(i));
            let fields: Vec<&Value> = kept.map(|i| &parts[i].fields).collect();
            let text = Head(head).keeping(&fields).text(&fields, false);
            orbe_engine::netlist::parse_with(text.as_bytes(), &self.blobs)
                .expect("the engine read it with these grounds on one net")
        });
        let mut refs = self.map(nets);
        refs.accepts = accepts;
        refs.network = scene.network.as_ref().map(crate::network::Network::map);
        let netlist = Netlist {
            json: text,
            parts: count,
            nets: names,
            ground: ground_name,
            own_grounds: Vec::new(),
            refs,
            view,
            blobs: std::mem::take(&mut self.blobs),
            warnings: Vec::new(),
            doubts: Vec::new(),
            open_lines: Vec::new(),
            two_supplies: two_supplies.into_diagnostics(&self.project.sources),
            made_up,
            seats,
            sources: {
                // The reader opens `orbe.jsonc` before the scene.
                let sources = &self.project.sources;
                let scene = sources.file(self.project.scene.file);
                let rest = (sources.files().iter()).filter(|file| !std::ptr::eq(*file, scene));
                (std::iter::once(scene).chain(rest))
                    .map(|file| (file.display.clone(), file.text.clone()))
                    .collect()
            },
        };
        Some((netlist, apart))
    }

    /// The net in `nets` that each engine pin of `body` in `inst` sits on.
    fn body_pins(
        &mut self,
        inst: usize,
        body: &Body,
        nets: &BTreeMap<usize, String>,
    ) -> Map<String, Value> {
        let mut pins = Map::new();
        for (engine_pin, part_pin) in &body.pins {
            let key = self.keys.get(&(inst, part_pin.clone())).copied();
            if let Some(net) = key.map(|k| self.find(k)).and_then(|root| nets.get(&root)) {
                pins.insert(engine_pin.to_string(), Value::String(net.clone()));
            }
        }
        pins
    }

    /// Each quantity the scene does not set that a written part reads, with the scene's own
    /// parts that hold a reader.
    fn made_up(&self, scene: &Scene, parts: &[Written]) -> Vec<MadeUp> {
        let mut out: Vec<MadeUp> = Vec::new();
        for quantity in Quantity::ALL {
            if scene
                .world
                .iter()
                .any(|ambient| ambient.quantity == quantity)
            {
                continue;
            }
            let mut names: Vec<String> = Vec::new();
            for part in parts {
                let mut read = BTreeSet::new();
                reads(&part.fields, &mut read);
                if !read.contains(&quantity) {
                    continue;
                }
                let top = &self.insts[part.inst].path[0];
                if !names.contains(top) {
                    names.push(top.clone());
                }
            }
            if !names.is_empty() {
                out.push(MadeUp {
                    quantity,
                    parts: names,
                });
            }
        }
        out
    }

    /// Params are converted even when a wire is wrong, so one run reports both.
    fn apply_models(&mut self) {
        for inst in 1..self.insts.len() {
            if self.insts[inst].dropped.is_some() || self.insts[inst].open.is_some() {
                continue;
            }
            let Some(part) = self.part(inst) else {
                continue;
            };
            let Some(model_node) = part.model.clone() else {
                continue;
            };
            let before = self.out.len();
            let (model, set_by) = self.model(inst, part, &model_node);
            if let Some(reported) = self.out.since(before) {
                self.failed.entry(inst).or_insert(reported);
            }
            self.built.insert(inst, (model, set_by));
        }
    }

    /// Flat part names are checked even when a wire is wrong.
    fn check_flat_names(&mut self) {
        for inst in 1..self.insts.len() {
            for body in self.bodies(inst) {
                let mut flat = self.insts[inst].flat();
                if let Some(name) = &body.name {
                    flat = format!("{flat}__{name}");
                }
                self.note_long(self.insts[inst].top_span, &flat, false);
            }
        }
    }

    /// Keeps the longest name past the limit at `span`. `from_nets` is a `nets` entry.
    fn note_long(&mut self, span: Span, name: &str, from_nets: bool) {
        if name.len() > NAME_LIMIT
            && self
                .long
                .get(&span)
                .is_none_or(|(kept, _)| kept.len() < name.len())
        {
            self.long.insert(span, (name.to_string(), from_nets));
        }
    }

    fn report_long(&mut self) {
        for (span, (name, from_nets)) in std::mem::take(&mut self.long) {
            let (message, hint) = if from_nets {
                (
                    format!(
                        "net name `{name}` is {} bytes, past the engine's {NAME_LIMIT}",
                        name.len()
                    ),
                    "shorten this name; a net name is at most 64 bytes",
                )
            } else {
                (
                    format!(
                        "the flat engine name `{name}` is {} bytes, past the engine's {NAME_LIMIT}",
                        name.len()
                    ),
                    "shorten this part's name; names inside it join onto it with __",
                )
            };
            self.out.push(Code::NameTooLong, span, message, hint.into());
        }
    }

    /// An error for the app and bootloader files built for another chip than the part's, one for
    /// each chip they name. A chip runs only an image of its own.
    fn other_chips(&mut self, inst: usize, model: &Value, writes: &[Write]) {
        let kind = model["kind"].as_str().unwrap_or_default();
        let mut found: BTreeMap<&str, (&str, Vec<&Setter>)> = BTreeMap::new();
        for write in writes {
            let image = (write.value["sha256"].as_str())
                .and_then(Sha256::parse)
                .and_then(|sha256| self.blobs.get(&sha256));
            let Some((built_for, has)) = image.and_then(|i| orbe_engine::mcu::other_chip(kind, i))
            else {
                continue;
            };
            let (_, files) = found.entry(built_for).or_insert((has, Vec::new()));
            files.push(&write.setter);
        }
        if found.is_empty() {
            return;
        }
        // The board is the nearest part around the chip that says how to build for it.
        let path = &self.insts[inst].path;
        let board = (self.insts.iter())
            .filter(|i| path.starts_with(&i.path))
            .filter_map(|i| {
                let fqbn = self.project.parts[i.part?].fqbn.as_deref()?;
                Some((i.path.len(), i.dotted(), fqbn))
            })
            .max();
        for (built_for, (has, files)) in found {
            let names: Vec<String> = files
                .iter()
                .map(|file| format!("`{}` ({})", file.site, file.shown))
                .collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let is = if names.len() == 1 { "is" } else { "are" };
            let (holder, hint) = match &board {
                Some((_, board, fqbn)) => (
                    board.clone(),
                    format!(
                        "build the sketch again with `--fqbn {fqbn}`, and use the files of that build"
                    ),
                ),
                None => (
                    self.insts[inst].dotted(),
                    format!(
                        "build the sketch again for the {has}, and use the files of that build"
                    ),
                ),
            };
            // The app comes last on the flash, and it is the file a maker knows.
            let span = files.last().expect("a chip has a file").span;
            self.out.push(
                Code::Param,
                span,
                format!(
                    "{} {is} built for the {built_for}, and `{holder}` has the {has}",
                    and_list(&names)
                ),
                hint,
            );
        }
    }

    /// The part's model with every param set. Nothing here depends on the order params are
    /// declared or applied: each write is kept or dropped by what the other writes declare,
    /// the objects that end up on follow from the kept writes, and then each kept write goes
    /// in once, shallowest first.
    ///
    /// A param left unset at a null default only fills a field the model leaves out. A value
    /// an instance set beats any default, and a default that fills a required param beats any
    /// other default. Of two defaults, one that writes an object keeps what it wrote, and a
    /// deeper one fills only what it left out. Of two set values, or two defaults that fill
    /// required params, the deeper wins, unless the object around it is set off. A param whose
    /// default is null, or that sets a field inside an object the model writes null, turns on the
    /// objects its value passes through, unless a write that wins over it turns one off. Then a
    /// value an instance set that did not land is a finding at that value.
    fn model(&mut self, inst: usize, part: &Part, model_node: &Node) -> (Value, SetBy) {
        let mut model = model_node.to_value();
        let dir = self
            .project
            .sources
            .file(part.file)
            .path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut writes: Vec<Write> = Vec::new();
        for decl in &part.params {
            if matches!(decl.kind, ParamKind::Through) {
                continue;
            }
            let arg = match (self.insts[inst].args.get(&decl.name), &decl.default) {
                (Some(arg), _) => arg.clone(),
                (None, Some(default)) => {
                    if decl.default_refused {
                        continue;
                    }
                    Arg {
                        node: default.clone(),
                        site: format!("{}.{}", self.insts[inst].dotted(), decl.name),
                        dir: dir.clone(),
                        catalog: catalog_id(self.project, part),
                        explicit: false,
                    }
                }
                (None, None) => continue,
            };
            // `convert` takes null for a param whose default is null, where a null set by an
            // instance is that default and ranks as unset, and for one a null turns off.
            let unset = arg.node.is_null() && decl.turns_off.is_none();
            let rank = match (unset, arg.explicit, decl.default.is_none()) {
                (true, _, _) => Rank::Unset,
                (false, true, _) => Rank::Set,
                (false, false, true) => Rank::Required,
                (false, false, false) => Rank::Default,
            };
            let home = self.project.home(&arg.dir);
            let blocks = model_node.get("blocks").and_then(Node::number);
            let card = blocks.map(|blocks| blocks as u32);
            match convert(self.project.files, decl, &arg, &home, card, &mut self.blobs) {
                Ok(sets) => {
                    let setter = Setter::new(decl, &arg);
                    let opens = decl.opens() && !arg.node.is_null();
                    writes.extend(sets.into_iter().map(|(pointer, value)| Write {
                        pointer,
                        value,
                        opens,
                        rank,
                        checked: !decl.sets_refused,
                        param: decl.name.clone(),
                        setter: setter.clone(),
                    }));
                }
                Err((code, message, hint)) => self.out.push(
                    code,
                    arg.node.span,
                    format!("`{}`: {message}", arg.site),
                    hint,
                ),
            }
        }
        self.other_chips(inst, &model, &writes);
        let mut kept: Vec<(&Write, bool)> = writes
            .iter()
            .filter_map(|w| match fate(w, &writes) {
                Fate::Dropped => None,
                Fate::Lands { opens } => Some((w, opens)),
            })
            .collect();
        kept.sort_by_key(|(w, _)| w.pointer.matches('/').count());
        // The objects that end up on, decided before any write goes in, so a write whose way
        // a deeper write turns on lands whatever order they come in.
        let on: BTreeSet<String> = kept
            .iter()
            .filter(|(_, opens)| *opens)
            .flat_map(|(w, _)| around(&w.pointer))
            .collect();
        for (w, _) in &kept {
            if w.rank == Rank::Unset && model.pointer(&w.pointer).is_some() {
                continue;
            }
            let open = around(&w.pointer).iter().all(|at| {
                on.contains(at)
                    || model
                        .pointer(at)
                        .is_some_and(|v| v.is_object() || v.is_array())
            });
            set(&mut model, &w.pointer, w.value.clone(), open);
        }
        let mut set_by = SetBy::new();
        let mut closed: Vec<(&str, &Setter)> = Vec::new();
        for (w, _) in &kept {
            let Some(landed) = model.pointer(&w.pointer) else {
                continue;
            };
            if landed.is_null() != w.value.is_null() {
                continue;
            }
            set_by.insert(w.pointer.clone(), w.setter.clone());
            if w.value.is_null() && w.rank != Rank::Unset {
                closed.push((&w.pointer, &w.setter));
            }
        }
        let mut told = BTreeSet::new();
        for w in writes
            .iter()
            .filter(|w| w.rank == Rank::Set && w.checked && !w.value.is_null())
        {
            let Some((at, found)) = blocked(&model, &w.pointer) else {
                continue;
            };
            if !told.insert(w.setter.span) {
                continue;
            }
            let site = &w.setter.site;
            let field = dotted(&at);
            let closer = closed.iter().find(|(c, _)| within(&at, c));
            let (message, hint) = match (found, closer) {
                (Some(value), _) => {
                    let by = setter_of(&set_by, &at)
                        .map(|s| format!("; `{}` writes it as {}", s.site, s.shown))
                        .unwrap_or_default();
                    (
                        format!("`{site}` has no effect: `{field}` is {value}, not an object{by}"),
                        format!("make `{field}` an object, or remove this value"),
                    )
                }
                (None, Some((_, closer))) => (
                    format!(
                        "`{site}` has no effect while `{}` is {}, which turns `{field}` off",
                        closer.site, closer.shown
                    ),
                    format!(
                        "remove this value, or give `{}` a value that keeps `{field}` on",
                        closer.site
                    ),
                ),
                (None, None) => match part.opener(&at).filter(|o| o.name != w.param) {
                    Some(opener) => {
                        let example = match &opener.kind {
                            ParamKind::Number { unit, .. } => {
                                format!(", such as {}", unit.example())
                            }
                            _ => String::new(),
                        };
                        let set_null = self.insts[inst]
                            .args
                            .get(&opener.name)
                            .filter(|a| a.explicit && a.node.is_null());
                        match set_null {
                            Some(off) => (
                                format!(
                                    "`{site}` has no effect while `{}` is null, which leaves `{field}` off",
                                    off.site
                                ),
                                format!(
                                    "give `{}` a value{example}, or remove this value",
                                    off.site
                                ),
                            ),
                            None => (
                                format!(
                                    "`{site}` has no effect while `{field}` is off; set `{}` too",
                                    opener.name
                                ),
                                format!("set `{}`{example}, or remove this value", opener.name),
                            ),
                        }
                    }
                    None => (
                        format!("`{site}` has no effect while `{field}` is off"),
                        "remove this value".into(),
                    ),
                },
            };
            self.out.push(Code::Param, w.setter.span, message, hint);
        }
        (model, set_by)
    }
}

/// Where a param's value comes from, weakest first. Each beats the ones before it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// Left unset at a null default, or set to that null: it fills a field the model leaves
    /// out, and turns nothing off.
    Unset,
    /// A declaration's default, or a parent's default passed down into a param that has one.
    Default,
    /// A parent's default passed down into a param that has none.
    Required,
    /// Set by an instance, or passed down from a value an instance set.
    Set,
}

/// One value a param writes into a model.
struct Write {
    pointer: String,
    value: Value,
    /// It turns on the objects on its way.
    opens: bool,
    rank: Rank,
    /// The part file's check passed its pointers. A refused one has its own finding.
    checked: bool,
    param: String,
    setter: Setter,
}

enum Fate {
    Dropped,
    /// It goes in; `opens` when it may turn on the objects on its way.
    Lands {
        opens: bool,
    },
}

/// What another param's write around `w` decides for it. A write that holds `w`'s field drops
/// `w` unless `w` ranks higher, or both rank alike above a default, where the deeper wins. A
/// write that turns `w`'s object off drops `w` when both rank alike above a default, and keeps
/// `w` from turning it on unless `w` ranks higher.
fn fate(w: &Write, writes: &[Write]) -> Fate {
    let mut opens = w.opens;
    for around in writes.iter().filter(|a| {
        a.param != w.param
            && a.rank != Rank::Unset
            && a.pointer != w.pointer
            && within(&w.pointer, &a.pointer)
    }) {
        let deeper_wins = w.rank == around.rank && w.rank > Rank::Default;
        match cover(&around.value, &w.pointer[around.pointer.len()..]) {
            Cover::Gap => {}
            Cover::Value if w.rank > around.rank || deeper_wins => {}
            Cover::Value => return Fate::Dropped,
            Cover::Off if deeper_wins => return Fate::Dropped,
            Cover::Off if w.rank > around.rank => {}
            Cover::Off => opens = false,
        }
    }
    Fate::Lands { opens }
}

/// The pointers of the objects `pointer` passes through, outermost first: `/a` and `/a/b` for
/// `/a/b/c`.
fn around(pointer: &str) -> Vec<String> {
    pointer
        .match_indices('/')
        .skip(1)
        .map(|(i, _)| pointer[..i].to_string())
        .collect()
}

/// Netlist v1 without its parts.
pub(super) struct Head(Value);

impl Head {
    /// This head with only the ground net, to read one part on its own. The engine's schema
    /// reads a part without the nets, so a part it refuses here it refuses in the whole
    /// netlist, and the text stays the size of the part however many nets the scene has.
    pub(super) fn alone(&self) -> Head {
        let mut head = self.0.clone();
        head["nets"] = Value::Array(vec![head["ground"].clone()]);
        if let Some(map) = head.as_object_mut() {
            map.remove("pin_capacitance");
        }
        Head(head)
    }

    /// This head with the pin capacitance of only these parts, for a netlist that leaves a
    /// refused part out, since the engine refuses a capacitance for a part it does not hold.
    fn keeping(&self, parts: &[&Value]) -> Head {
        let mut head = self.0.clone();
        if let Some(Value::Object(map)) = head.get_mut("pin_capacitance") {
            map.retain(|name, _| parts.iter().any(|p| p["name"].as_str() == Some(name)));
            if map.is_empty() {
                head.as_object_mut().map(|h| h.remove("pin_capacitance"));
            }
        }
        Head(head)
    }

    /// The netlist with these parts, as JSON text, pretty or compact. The parts are written
    /// where they are, not copied, and the text is written once into room of its exact size,
    /// so a part's large text, such as firmware, is held once more as its JSON and no more.
    pub(super) fn text(&self, parts: &[&Value], pretty: bool) -> String {
        let document = Document {
            head: &self.0,
            parts,
        };
        let mut size = Size(0);
        document.write(&mut size, pretty);
        let mut bytes = Vec::with_capacity(size.0);
        document.write(&mut bytes, pretty);
        String::from_utf8(bytes).expect("JSON is UTF-8")
    }
}

/// A netlist's head with its `parts`, written as one object, as the head with a `parts` field
/// would be.
struct Document<'a> {
    head: &'a Value,
    parts: &'a [&'a Value],
}

impl Document<'_> {
    fn write<W: std::io::Write>(&self, out: W, pretty: bool) {
        if pretty {
            serde_json::to_writer_pretty(out, self)
        } else {
            serde_json::to_writer(out, self)
        }
        .expect("a JSON value");
    }
}

impl serde::Serialize for Document<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let head = self.head.as_object().expect("a head is an object");
        // The fields in the order a `Map` holds them, `parts` among them.
        let mut keys: Map<String, Value> =
            head.keys().map(|key| (key.clone(), Value::Null)).collect();
        keys.insert("parts".into(), Value::Null);
        let mut map = serializer.serialize_map(Some(keys.len()))?;
        for key in keys.keys() {
            match head.get(key) {
                Some(value) if key != "parts" => map.serialize_entry(key, value)?,
                _ => map.serialize_entry(key, self.parts)?,
            }
        }
        map.end()
    }
}

/// A writer that counts the bytes written to it.
struct Size(usize);

impl std::io::Write for Size {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A param's value as the file wrote it, such as `5ns` or `220`.
fn shown(node: &Node) -> String {
    if let Some(text) = node.str().or(node.raw_number()) {
        return text.to_string();
    }
    if let Some(value) = node.bool() {
        return value.to_string();
    }
    match (
        node.get("value").and_then(Node::raw_number),
        node.get("unit").and_then(Node::str),
    ) {
        (Some(value), Some(unit)) => format!("{value} {unit}"),
        _ => node.what().to_string(),
    }
}

/// The netlist's `world`: each quantity the scene sets, and each one a part's model reads, at
/// its default unless the scene sets it, in table order. `None` when there is none, so a scene
/// with no world writes the netlist it wrote before there was one.
fn world<'a>(scene: &Scene, models: impl Iterator<Item = &'a Value>) -> Option<Value> {
    let mut read = BTreeSet::new();
    for model in models {
        reads(model, &mut read);
    }
    read.extend(scene.world.iter().map(|ambient| ambient.quantity));
    if read.is_empty() {
        return None;
    }
    let level = |quantity: Quantity, value: f64| json!({ "value": value, "unit": quantity.unit() });
    let mut world = Map::new();
    for quantity in read {
        let set = scene
            .world
            .iter()
            .find(|ambient| ambient.quantity == quantity);
        let field = match set {
            None => level(quantity, quantity.row().default),
            Some(ambient) if ambient.steps.is_empty() => level(quantity, ambient.initial),
            Some(ambient) => json!({
                "kind": "steps",
                "initial": level(quantity, ambient.initial),
                "events": ambient.steps.iter().map(|&(at, to)| json!({
                    "t_ps": at,
                    "level": level(quantity, to),
                })).collect::<Vec<_>>(),
            }),
        };
        world.insert(quantity.name().into(), field);
    }
    Some(Value::Object(world))
}

/// Each quantity a `{"kind": "world", "quantity": ...}` field inside `value` reads, and each
/// one a device kind inside it reads.
fn reads(value: &Value, out: &mut BTreeSet<Quantity>) {
    match value {
        Value::Object(map) => {
            let kind = map.get("kind").and_then(Value::as_str);
            if kind == Some("world")
                && let Some(quantity) = map
                    .get("quantity")
                    .and_then(Value::as_str)
                    .and_then(Quantity::parse)
            {
                out.insert(quantity);
            }
            if let Some(kind) = kind {
                out.extend(orbe_engine::device::reads(kind));
            }
            map.values().for_each(|inner| reads(inner, out));
        }
        Value::Array(items) => items.iter().for_each(|inner| reads(inner, out)),
        _ => {}
    }
}

/// A part file says where each model value came from, and the netlist does not carry it: each
/// object with a `value` and a `unit` loses its `source`. A limit's `typical` goes too, but on
/// a threshold's `low` and `high`, where the engine switches at it.
fn drop_sources(value: &mut Value) {
    drop_sources_under(value, None);
}

fn drop_sources_under(value: &mut Value, key: Option<&str>) {
    match value {
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| drop_sources_under(item, None)),
        Value::Object(map) => {
            if map.contains_key("value") && map.contains_key("unit") {
                map.remove("source");
            }
            for (inner, value) in map.iter_mut() {
                if key.is_some_and(|key| key.ends_with("_threshold"))
                    && matches!(inner.as_str(), "low" | "high")
                {
                    if let Some(typical) = value.get_mut("typical") {
                        drop_sources_under(typical, None);
                    }
                    if let Value::Object(limit) = value {
                        limit.remove("source");
                    }
                    continue;
                }
                drop_sources_under(value, Some(inner));
            }
            if map.contains_key("value") && map.contains_key("unit") {
                map.remove("typical");
            }
        }
        _ => {}
    }
}

/// A finite whole number goes in as a JSON integer and any other number as a float. A field the
/// engine reads as an integer then gets one, and a float field reads either.
fn whole_numbers(value: &mut Value) {
    match value {
        Value::Number(n) => {
            let Some(f) = n.as_f64().filter(|f| n.is_f64() && f.fract() == 0.0) else {
                return;
            };
            if (0.0..18_446_744_073_709_551_616.0).contains(&f) {
                *value = Value::from(f as u64);
            } else if (-9_223_372_036_854_775_808.0..0.0).contains(&f) {
                *value = Value::from(f as i64);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(whole_numbers),
        Value::Object(map) => map.values_mut().for_each(whole_numbers),
        _ => {}
    }
}
