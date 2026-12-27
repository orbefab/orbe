//! The facts of a build sheet, read from a scene: the parts to buy, where each part sits and
//! each wire it runs, the supplies, what to check on the bench, and the files to flash.
//! `orbe sheet` prints them. Every fact comes from the scene and the part files it reads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::circuit::{self, Instance, Netlist, PartData};
use crate::diagnostic::{Code, Diagnostic, Findings};
use crate::facts::{Bands, PinMark, Shop, bands, value_words};
use crate::files::Files;
use crate::listed::WrittenValue;
use crate::project::{self, Project};
use crate::syntax::{self, Node};

/// What [`sheet`] reads from a scene.
#[derive(Clone, Debug)]
pub struct Sheet {
    /// Each part the scene places, once per part, in the scene's order.
    pub parts: Vec<SheetPart>,
    /// Where each scene part sits, in the scene's order.
    pub placed: Vec<Placed>,
    /// Each wire the scene writes, in the scene's order. [`Sheet::split_wires`] tells those a
    /// hand runs.
    pub wires: Vec<SheetWire>,
    /// Each part that supplies the build.
    pub supplies: Vec<Supply>,
    /// The ground net.
    pub ground: String,
    /// The ground net of each circuit that shares nothing with it.
    pub own_grounds: Vec<String>,
    /// What orbe did not simulate, part by part, for a check on the real build.
    pub bench: Vec<BenchPart>,
    /// The warnings `orbe check` gives the scene.
    pub warnings: Vec<Diagnostic>,
    /// Each file a scene part takes, such as the firmware a board runs.
    pub files: Vec<SheetFile>,
    /// The `firmware_missing` errors of a scene whose firmware is not built yet. The rest of
    /// the sheet still reads.
    pub unbuilt: Vec<Diagnostic>,
    /// The scene has a `network`, so a board joins one. The image flashed then carries the
    /// maker's Wi-Fi settings, not the scene's.
    pub network: bool,
    /// Each fix part a card's `margin` names that the build places, the part that keeps
    /// another in spec.
    pub keeps: Vec<Keeps>,
    /// The wires a hand runs, counted by the ends they take.
    pub jumpers: Vec<Jumpers>,
}

/// Wires a hand runs that take the same two ends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Jumpers {
    pub qty: usize,
    /// `pin` or `socket` for each end, in that order. Absent for wires that start at a part's
    /// own lead or terminal, such as a battery's, which may need no jumper.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<[&'static str; 2]>,
}

/// Wires, each with its place in the scene's `wires`.
type Numbered<'a> = Vec<(usize, &'a SheetWire)>;

impl Sheet {
    /// The wires a hand runs, and those that stand for pins that touch or copper that joins
    /// them.
    pub fn split_wires(&self) -> (Numbered<'_>, Numbered<'_>) {
        (self.wires.iter().enumerate()).partition(|(_, wire)| wire.jumper)
    }
}

/// A fix part the build places, and the parts whose card names it as the fix for a margin
/// warning.
#[derive(Clone, Debug, Serialize)]
pub struct Keeps {
    /// The fix part's catalog id, such as `ahct125-dip14`.
    pub part: String,
    /// The scene parts that are or hold it.
    pub refs: Vec<String>,
    /// The scene parts whose card names it, that are or hold that card's part, each with the
    /// pins whose signal the fix part carries.
    pub keeps: Vec<Kept>,
    /// The warning it keeps away, such as `chip.input_level`.
    pub warning: String,
    /// The card's fix, in a sentence.
    pub fix: String,
}

/// One name as the list every `refs` is.
fn listed<S: serde::Serializer>(name: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq([name])
}

/// A scene part a fix part keeps in spec, and the pins whose signal it carries, such as
/// `matrix` with `DIN` and `CLK`.
#[derive(Clone, Debug, Serialize)]
pub struct Kept {
    #[serde(rename = "refs", serialize_with = "listed")]
    pub r#ref: String,
    /// Its own pins, by name.
    pub pins: Vec<String>,
}

/// One part to buy, at one value. A part the scene writes at several values, such as
/// resistors of several resistances, takes a row for each value.
#[derive(Clone, Debug, Serialize)]
pub struct SheetPart {
    /// The catalog id, or the path the scene names the part by.
    pub part: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The values the part is bought by, as the scene writes them: each value of a param the
    /// part requires, such as a resistance. Empty for a part with none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<WrittenValue>,
    /// The scene's names for it.
    pub refs: Vec<String>,
    /// The colour bands of its value, on a part that shows it in bands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bands: Option<Bands>,
    pub buy: Vec<Shop>,
    /// The words to search for, on a part with no link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// The links show the part at one value, as an example, so a maker orders the value in
    /// `values` instead. True on a row with values and a link, unless the link shows those values.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub buy_example: bool,
}

/// Where one scene part sits.
#[derive(Clone, Debug, Serialize)]
pub struct Placed {
    #[serde(rename = "refs", serialize_with = "listed")]
    pub r#ref: String,
    #[serde(flatten)]
    pub at: Place,
    /// What tells its pins apart by eye, as its file lists it, on a part in no board.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<PinMark>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum Place {
    /// Its legs in a board's holes, one pin named: `pin` in `hole`, turned `turn` degrees.
    On {
        pin: String,
        hole: String,
        turn: f64,
    },
    /// Its connector in another part's connector.
    Mate { into: String },
    /// On another part's mount or joint.
    Mount { on: String },
    /// Placed on its own, such as a breadboard.
    Free,
}

/// One wire the scene writes, with the scene pins each end reaches.
#[derive(Clone, Debug, Serialize)]
pub struct SheetWire {
    /// A hand runs it, so it is no contact and no trace.
    #[serde(skip)]
    pub jumper: bool,
    pub from: String,
    pub to: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The scene pins seated in the strip of `from`, or `from` itself when it is a pin.
    pub from_pins: Vec<String>,
    /// The same for `to`.
    pub to_pins: Vec<String>,
    /// The net the wire is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
}

/// A scene part that supplies the build, such as a USB cable or a battery.
#[derive(Clone, Debug, Serialize)]
pub struct Supply {
    #[serde(rename = "refs", serialize_with = "listed")]
    pub r#ref: String,
    pub part: String,
    /// In volts. `None` for a source whose voltage changes over the run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volts: Option<f64>,
    /// The most current it delivers, in amperes, when the part rates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rated_amps: Option<f64>,
    /// Each of its own pins its source feeds, with the other scene pins on that pin's net.
    pub feeds: Vec<Feed>,
    /// The ref a session reads its current at, such as `@usb.i`.
    pub current: String,
}

/// One supply pin and what it feeds.
#[derive(Clone, Debug, Serialize)]
pub struct Feed {
    pub pin: String,
    pub net: String,
    /// The ground the net reads against, in a scene with separate grounds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ground: Option<String>,
    pub pins: Vec<String>,
    /// The socket the supply plugs into, when the pin feeds only pins inside that part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
}

/// What orbe did not simulate in one part the scene places.
#[derive(Clone, Debug, Serialize)]
pub struct BenchPart {
    pub part: String,
    /// The scene's names for it.
    pub refs: Vec<String>,
    /// The scene's own `not_simulated` on these parts: orbe draws them and simulates none of
    /// them, for this reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_simulated: Option<String>,
    /// The part's own notes, whole.
    pub notes: Vec<BenchNote>,
    /// The parts inside it that list notes of their own, each once. `orbe part <id> --notes`
    /// prints them.
    pub inside: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BenchNote {
    pub what: String,
    pub why: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
}

/// A file a scene part takes, as the scene writes its path.
#[derive(Clone, Debug, Serialize)]
pub struct SheetFile {
    #[serde(rename = "refs", serialize_with = "listed")]
    pub r#ref: String,
    pub param: String,
    pub path: String,
}

/// The engine kinds a supply may hold. A part that holds any other kind, such as a board with
/// its chips and regulators, is fed rather than a supply.
const SUPPLY_KINDS: [&str; 10] = [
    "voltage_source",
    "current_source",
    "resistor",
    "capacitor",
    "inductor",
    "switch",
    "changeover_switch",
    "diode",
    "led",
    "zener",
];

/// The build sheet's facts for `scene`. A scene whose only errors are firmware not built yet
/// still gives them, with those errors in [`Sheet::unbuilt`]. Any other error is the `Err`.
pub fn sheet(files: &Files, scene: &Path) -> Result<Sheet, Vec<Diagnostic>> {
    sheet_with(files, scene, |_, _, _| ()).map(|(sheet, ())| sheet)
}

/// The sheet, and what `then` reads from the same netlist and part files.
pub(crate) fn sheet_with<T>(
    files: &Files,
    scene: &Path,
    then: impl FnOnce(&Netlist, &BTreeMap<String, Node>, &Sheet) -> T,
) -> Result<(Sheet, T), Vec<Diagnostic>> {
    let mut findings = Findings::default();
    let project = match project::load(files, scene, &mut findings) {
        Ok(project) => project,
        Err(sources) => return Err(findings.into_diagnostics(&sources)),
    };
    if !findings.is_empty() {
        return Err(findings.into_diagnostics(&project.sources));
    }
    let mut warnings = Findings::default();
    let mut lints = Findings::default();
    let netlist = circuit::compile(
        &project,
        &mut findings,
        &mut warnings,
        Some(&mut lints),
        None,
        true,
    );
    let unbuilt_only = findings.only(Code::FirmwareMissing);
    let Some(netlist) = netlist.filter(|_| findings.is_empty() || unbuilt_only) else {
        return Err(findings.into_diagnostics(&project.sources));
    };
    lints.extend_from(&warnings.copied_since(0));
    let unbuilt = findings.into_diagnostics(&project.sources);
    let warnings = lints.into_diagnostics(&project.sources);
    let trees = trees(&project);
    let values = crate::listed::bought_by(&project);
    let files = crate::listed::scene_parts(files, scene)
        .map(|parts| {
            parts
                .into_iter()
                .flat_map(|part| {
                    let name = part.r#ref.clone();
                    part.values.into_iter().filter_map(move |value| {
                        Some(SheetFile {
                            r#ref: name.clone(),
                            param: value.name,
                            path: value.file?,
                        })
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut sheet = Sheet {
        parts: parts_list(&netlist, &trees, &values),
        placed: placed(&project, &netlist, &trees),
        wires: wires(&netlist, &trees),
        supplies: supplies(&project, &netlist),
        ground: netlist.ground.clone(),
        own_grounds: (netlist.own_grounds.iter())
            .map(|own| own.name.clone())
            .collect(),
        bench: bench(&netlist, &trees),
        warnings,
        files,
        unbuilt,
        network: netlist.refs.network.is_some(),
        keeps: keeps(&netlist),
        jumpers: Vec::new(),
    };
    sheet.jumpers = crate::facts::jumpers(&netlist, &trees, &sheet);
    let more = then(&netlist, &trees, &sheet);
    Ok((sheet, more))
}

/// Each fix part a card's `margin` names that some scene part is or holds, by fix part and
/// warning, in the order the cards name them. A fix part keeps a pin only when the pin is one
/// the warning watches, a typical part's input, and the pin's net holds one of the outputs the
/// fix part drives, such as a buffer's `Y1`. Its supply, ground and enable pins carry no
/// signal. A buffer placed off the signal's path, or one that carries only some pins, keeps no
/// more than it carries.
fn keeps(netlist: &crate::Netlist) -> Vec<Keeps> {
    let top = |path: &str| path.split('.').next().unwrap_or(path).to_string();
    let Ok(engine) = orbe_engine::netlist::parse_with(netlist.json.as_bytes(), &netlist.blobs)
    else {
        return Vec::new();
    };
    let banded: BTreeSet<(String, &str)> = orbe_engine::banded_pins(&engine).into_iter().collect();
    let is_banded = |part: &str, pin: &str| banded.contains(&(part.to_string(), pin));
    let outputs: BTreeSet<(String, &str)> = orbe_engine::output_pins(&engine).into_iter().collect();
    let is_output = |part: &str, pin: &str| outputs.contains(&(part.to_string(), pin));
    let mut found: Vec<Keeps> = Vec::new();
    for (path, mapped) in &netlist.refs.parts {
        let watched: BTreeSet<&String> = mapped
            .engine
            .iter()
            .flat_map(|part| {
                part.pins
                    .iter()
                    .filter(|(pin, _)| is_banded(&part.name, pin))
                    .map(|(_, net)| net)
            })
            .collect();
        for margin in &mapped.margin {
            let Some(fix) = &margin.part else {
                continue;
            };
            let fixes: Vec<(&String, &crate::circuit::MapPart)> = netlist
                .refs
                .parts
                .iter()
                .filter(|(_, other)| other.ty == *fix)
                .collect();
            let carried: BTreeSet<&String> = fixes
                .iter()
                .flat_map(|(_, other)| &other.engine)
                .flat_map(|part| {
                    part.pins
                        .iter()
                        .filter(|(pin, _)| is_output(&part.name, pin))
                        .map(|(_, net)| net)
                })
                .filter(|net| watched.contains(net))
                .collect();
            let owner = top(path);
            let Some(scene_part) = netlist.refs.parts.get(&owner) else {
                continue;
            };
            let pins: Vec<String> = scene_part
                .pins
                .iter()
                .filter(|(_, net)| net.as_ref().is_some_and(|net| carried.contains(net)))
                .map(|(pin, _)| pin.clone())
                .collect();
            if pins.is_empty() {
                continue;
            }
            let mut refs: Vec<String> = fixes
                .iter()
                .filter(|(_, other)| {
                    other.engine.iter().any(|part| {
                        part.pins
                            .iter()
                            .any(|(pin, net)| is_output(&part.name, pin) && carried.contains(net))
                    })
                })
                .map(|(other, _)| top(other))
                .collect();
            refs.dedup();
            match found
                .iter_mut()
                .find(|k| k.part == *fix && k.warning == margin.warning)
            {
                Some(entry) => {
                    for r in refs {
                        if !entry.refs.contains(&r) {
                            entry.refs.push(r);
                        }
                    }
                    match entry.keeps.iter_mut().find(|kept| kept.r#ref == owner) {
                        Some(kept) => {
                            for pin in pins {
                                if !kept.pins.contains(&pin) {
                                    kept.pins.push(pin);
                                }
                            }
                        }
                        None => entry.keeps.push(Kept { r#ref: owner, pins }),
                    }
                }
                None => found.push(Keeps {
                    part: fix.clone(),
                    refs,
                    keeps: vec![Kept { r#ref: owner, pins }],
                    warning: margin.warning.clone(),
                    fix: margin.fix.clone(),
                }),
            }
        }
    }
    found
}

/// Each part file's tree, by the label a scene or a part names it by.
fn trees(project: &Project<'_>) -> BTreeMap<String, Node> {
    let mut trees = BTreeMap::new();
    let tree = |file| syntax::parse(&project.sources, file, &mut Findings::default());
    for part in &project.parts {
        if trees.contains_key(&part.label) {
            continue;
        }
        if let Some(node) = tree(part.file) {
            trees.insert(part.label.clone(), node);
        }
    }
    if let Some(node) = tree(project.scene.file) {
        trees.insert(String::new(), node);
    }
    trees
}

pub(crate) fn text(node: &Node, key: &str) -> Option<String> {
    node.get(key).and_then(Node::str).map(str::to_string)
}

/// The shop links of a part at `values`, and whether they are only an example of it. A param's
/// `example` is the value its links show.
fn shops(node: &Node, values: &[WrittenValue]) -> (Vec<Shop>, bool) {
    let example = |value: &WrittenValue| -> Option<WrittenValue> {
        let example = node.get("params")?.get(&value.name)?.get("example")?;
        Some(WrittenValue {
            amount: value.amount.and_then(|_| example.number()),
            text: (value.text.as_ref()).and_then(|_| example.str().map(str::to_string)),
            ..value.clone()
        })
    };
    let same = |a: &WrittenValue, b: &WrittenValue| {
        let near = match (a.amount, b.amount) {
            (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()),
            (a, b) => a.is_none() && b.is_none(),
        };
        near && a.text == b.text
    };
    let shown: Vec<WrittenValue> = values.iter().filter_map(example).collect();
    let known = shown.len() == values.len();
    let differs = known && shown.iter().zip(values).any(|(a, b)| !same(a, b));
    let words: Vec<String> = shown.iter().filter_map(value_words).collect();
    let links: Vec<Shop> = node
        .get("buy")
        .and_then(Node::items)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some(Shop {
                seller: text(item, "seller")?,
                url: text(item, "url")?,
                checked: text(item, "checked")?,
                shows: differs.then(|| words.join(", ")),
            })
        })
        .collect();
    let example = !links.is_empty() && (differs || !known);
    (links, example)
}

/// The words a shop's search finds a part by: its maker and part number, or else its title.
fn search_words(node: &Node) -> Option<String> {
    let real = node.get("real");
    let real = |key: &str| real.and_then(|real| text(real, key));
    match (real("maker"), real("number")) {
        (Some(maker), Some(number)) => Some(format!("{maker} {number}")),
        _ => text(node, "title"),
    }
}

/// The colour bands of a part whose view paints a resistance in them.
fn value_bands(data: &PartData, values: &[WrittenValue]) -> Option<Bands> {
    (data.view["recolour"].as_array()?.iter())
        .any(|entry| entry["rule"] == "iec60062-4-band")
        .then_some(())?;
    let ohms = (values.iter())
        .find(|value| value.unit.as_deref() == Some("ohm"))
        .and_then(|value| value.amount)?;
    Some(Bands {
        four: bands(ohms, 2),
        five: bands(ohms, 3),
    })
}

/// The scene's own parts, once per part and value, with every name the scene gives each. The
/// rows of one part stay together, in the order the scene first names each.
fn parts_list(
    netlist: &Netlist,
    trees: &BTreeMap<String, Node>,
    values: &BTreeMap<String, Vec<WrittenValue>>,
) -> Vec<SheetPart> {
    let mut list: Vec<SheetPart> = Vec::new();
    // Two parts at the same values share a row, in whatever order the scene writes them.
    let sorted = |values: &[WrittenValue]| {
        let mut values = values.to_vec();
        values.sort_by(|a, b| a.name.cmp(&b.name));
        values
    };
    for instance in &netlist.view.instances {
        let written = values.get(&instance.name).cloned().unwrap_or_default();
        if let Some(row) = list
            .iter_mut()
            .find(|row| row.part == instance.part && sorted(&row.values) == sorted(&written))
        {
            row.refs.push(instance.name.clone());
            continue;
        }
        let tree = trees.get(&instance.part);
        let (buy, buy_example) = tree.map(|t| shops(t, &written)).unwrap_or_default();
        let at = list
            .iter()
            .rposition(|row| row.part == instance.part)
            .map_or(list.len(), |last| last + 1);
        list.insert(
            at,
            SheetPart {
                part: instance.part.clone(),
                title: tree.and_then(|t| text(t, "title")),
                version: tree.and_then(|t| text(t, "version")),
                buy_example,
                bands: (netlist.view.parts.get(&instance.part))
                    .and_then(|data| value_bands(data, &written)),
                search: tree.filter(|_| buy.is_empty()).and_then(search_words),
                values: written,
                refs: vec![instance.name.clone()],
                buy,
            },
        );
    }
    list
}

/// Where each scene part sits, from the scene's `layout`.
fn placed(project: &Project<'_>, netlist: &Netlist, trees: &BTreeMap<String, Node>) -> Vec<Placed> {
    let scene = &project.scene;
    netlist
        .view
        .instances
        .iter()
        .map(|instance| {
            let name = instance.name.as_str();
            let at = if let Some(plug) = scene.plugs.iter().find(|plug| plug.name == name) {
                Place::On {
                    pin: plug.pin.clone(),
                    hole: plug.hole.text.clone(),
                    turn: plug.turn,
                }
            } else if let Some(mate) = scene.mates.iter().find(|mate| mate.name == name) {
                Place::Mate {
                    into: mate.target.text.clone(),
                }
            } else if let Some(mount) = scene.mounts.iter().find(|mount| mount.name == name) {
                Place::Mount {
                    on: mount.target.text.clone(),
                }
            } else {
                Place::Free
            };
            let marks = (trees.get(&instance.part))
                .filter(|_| matches!(at, Place::Free))
                .and_then(|tree| tree.get("marks")?.items());
            Placed {
                r#ref: instance.name.clone(),
                at,
                marks: (marks.into_iter().flatten())
                    .filter_map(|mark| {
                        Some(PinMark {
                            pin: text(mark, "pin")?,
                            mark: text(mark, "what")?,
                        })
                    })
                    .collect(),
            }
        })
        .collect()
}

/// The scene pins seated in the strip of the board hole `end`, such as `bb.j11`, or `end`
/// itself when it is a pin.
fn reaches(netlist: &Netlist, end: &str) -> Vec<String> {
    let Some((board, hole)) = end.split_once('.') else {
        return vec![end.to_string()];
    };
    // The board's strips, as the holes one clip joins.
    let Some(board_strips) = netlist
        .view
        .instances
        .iter()
        .rev()
        .filter(|instance| instance.name == board)
        .find_map(|instance| {
            netlist
                .view
                .parts
                .get(&instance.part)
                .map(|data| &data.strips)
                .filter(|strips| !strips.is_empty())
        })
    else {
        return vec![end.to_string()];
    };
    let strip: BTreeSet<&str> = board_strips
        .iter()
        .find(|strip| strip.iter().any(|h| h == hole))
        .map(|strip| strip.iter().map(String::as_str).collect())
        .unwrap_or_else(|| BTreeSet::from([hole]));
    netlist
        .seats
        .iter()
        .filter(|seat| seat.board == board && strip.contains(seat.hole.as_str()))
        .map(|seat| seat.pin.clone())
        .collect()
}

impl Netlist {
    /// The scene pins each end of each wire the scene and its parts write reaches, as the
    /// build sheet lists them for the scene's own wires, by the end's name with no `@`.
    pub fn wire_pins(&self) -> BTreeMap<String, Vec<String>> {
        self.view
            .wires
            .iter()
            .filter(|wire| wire.kind != "contact")
            .flat_map(|wire| &wire.ends)
            .map(|end| {
                let end = end.trim_start_matches('@');
                (end.to_string(), reaches(self, end))
            })
            .collect()
    }
}

/// Each wire the scene file writes, with what each end reaches.
fn wires(netlist: &Netlist, trees: &BTreeMap<String, Node>) -> Vec<SheetWire> {
    let Some(scene) = trees.get("") else {
        return Vec::new();
    };
    let net_of = |end: &str| -> Option<String> {
        let (part, pin) = end.rsplit_once('.')?;
        Some(netlist.net_of(part, pin)?.to_string())
    };
    scene
        .get("wires")
        .and_then(Node::items)
        .into_iter()
        .flatten()
        .zip(&netlist.view.wires)
        .filter_map(|(wire, view)| {
            let items = wire.items()?;
            let from = items.first()?.str()?.trim_start_matches('@').to_string();
            let to = items.get(1)?.str()?.trim_start_matches('@').to_string();
            let color = items.get(2).and_then(|style| text(style, "color"));
            Some(SheetWire {
                jumper: view.kind == "jumper",
                from_pins: reaches(netlist, &from),
                to_pins: reaches(netlist, &to),
                net: net_of(&from).or_else(|| net_of(&to)),
                from,
                to,
                color,
            })
        })
        .collect()
}

/// Each scene part that supplies the build: one that holds a source and nothing but sources
/// and passives.
fn supplies(project: &Project<'_>, netlist: &Netlist) -> Vec<Supply> {
    let engine: Value = serde_json::from_str(&netlist.json).unwrap_or(Value::Null);
    let engine_part = |name: &str| -> Option<&Value> {
        engine["parts"]
            .as_array()?
            .iter()
            .find(|part| part["name"] == name)
    };
    let mut found = Vec::new();
    for top in &netlist.refs.top {
        let below = format!("{top}.");
        let inside: Vec<(&String, &circuit::EnginePart)> = netlist
            .refs
            .parts
            .iter()
            .filter(|(path, _)| *path == top || path.starts_with(&below))
            .flat_map(|(path, part)| part.engine.iter().map(move |e| (path, e)))
            .collect();
        let source = inside
            .iter()
            .find(|(_, e)| e.kind == "voltage_source" || e.kind == "current_source");
        let Some((source_path, source)) = source else {
            continue;
        };
        if inside
            .iter()
            .any(|(_, e)| !SUPPLY_KINDS.contains(&e.kind.as_str()))
        {
            continue;
        }
        let fields = engine_part(&source.name);
        let volts = fields.and_then(|f| f["voltage"]["value"].as_f64());
        let rated_amps = fields.and_then(|f| f["ratings"]["current"]["value"].as_f64());
        let Some(own) = netlist.refs.parts.get(top) else {
            continue;
        };
        // A source feeds its `p` net, and through the passives inside the supply, such as a
        // battery's internal resistance, the nets they reach. Never its `n` net or ground.
        let Some(p) = source.pins.get("p") else {
            continue;
        };
        let stop: BTreeSet<&str> = [
            Some(netlist.ground.as_str()),
            source.pins.get("n").map(String::as_str),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut fed: BTreeSet<&str> = BTreeSet::new();
        if !stop.contains(p.as_str()) {
            fed.insert(p.as_str());
        }
        loop {
            let before = fed.len();
            for (_, part) in &inside {
                if part.name == source.name || !part.pins.values().any(|n| fed.contains(n.as_str()))
                {
                    continue;
                }
                for net in part.pins.values() {
                    if !stop.contains(net.as_str()) {
                        fed.insert(net.as_str());
                    }
                }
            }
            if fed.len() == before {
                break;
            }
        }
        let mated = project
            .scene
            .mates
            .iter()
            .find(|mate| mate.name == *top)
            .map(|mate| mate.target.text.clone());
        let mut feeds = Vec::new();
        for (pin, net) in &own.pins {
            let Some(net) = net else { continue };
            if !fed.contains(net.as_str()) {
                continue;
            }
            let mut pins: Vec<String> = Vec::new();
            for other in &netlist.refs.top {
                if other == top {
                    continue;
                }
                let Some(part) = netlist.refs.parts.get(other) else {
                    continue;
                };
                let holes: BTreeSet<&String> = part.holes.iter().collect();
                for (name, on) in &part.pins {
                    if on.as_deref() == Some(net.as_str()) && !holes.contains(name) {
                        pins.push(format!("{other}.{name}"));
                    }
                }
            }
            feeds.push(Feed {
                pin: format!("{top}.{pin}"),
                net: net.clone(),
                ground: (!netlist.own_grounds.is_empty())
                    .then(|| netlist.ground_of(net).to_string()),
                // The pins it feeds are inside the part it plugs into.
                into: mated.clone().filter(|_| pins.is_empty()),
                pins,
            });
        }
        // A part whose model holds several entries reads one by its entry name.
        let entries = netlist
            .refs
            .parts
            .get(*source_path)
            .map_or(0, |p| p.engine.len());
        let entry = source
            .name
            .strip_prefix(&format!("{}__", source_path.replace('.', "__")))
            .filter(|_| entries > 1);
        let current = match entry {
            _ if inside.len() == 1 => format!("@{top}.i"),
            Some(entry) => format!("@{source_path}.{entry}.i"),
            None => format!("@{source_path}.i"),
        };
        let part = netlist
            .view
            .instances
            .iter()
            .find(|i| &i.name == top)
            .map(|i| i.part.clone())
            .unwrap_or_default();
        found.push(Supply {
            r#ref: top.clone(),
            part,
            volts: if source.kind == "voltage_source" {
                volts
            } else {
                None
            },
            rated_amps,
            feeds,
            current,
        });
    }
    found
}

/// What each part the scene places, and each part inside it, leaves out, once per part and
/// per reason the scene gives for not simulating it.
fn bench(netlist: &Netlist, trees: &BTreeMap<String, Node>) -> Vec<BenchPart> {
    let notes = |part: &str| -> Vec<BenchNote> {
        trees
            .get(part)
            .and_then(|tree| tree.get("not_simulated"))
            .and_then(Node::items)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some(BenchNote {
                    what: text(item, "what")?,
                    why: text(item, "why").unwrap_or_default(),
                    pins: item
                        .get("pins")
                        .and_then(Node::items)
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.str().map(str::to_string))
                        .collect(),
                })
            })
            .collect()
    };
    let mut list: Vec<BenchPart> = Vec::new();
    for instance in &netlist.view.instances {
        if let Some(row) = list
            .iter_mut()
            .find(|row| row.part == instance.part && row.not_simulated == instance.not_simulated)
        {
            row.refs.push(instance.name.clone());
            continue;
        }
        let mut inside = Vec::new();
        let mut seen = BTreeSet::from([instance.part.clone()]);
        inner_notes(&instance.children, &notes, &mut seen, &mut inside);
        let own = notes(&instance.part);
        if own.is_empty() && inside.is_empty() && instance.not_simulated.is_none() {
            continue;
        }
        list.push(BenchPart {
            part: instance.part.clone(),
            refs: vec![instance.name.clone()],
            not_simulated: instance.not_simulated.clone(),
            notes: own,
            inside,
        });
    }
    list
}

/// The parts inside that list notes of their own, each part once.
fn inner_notes(
    children: &[Instance],
    notes: &dyn Fn(&str) -> Vec<BenchNote>,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<String>,
) {
    for child in children {
        if seen.insert(child.part.clone()) && !notes(&child.part).is_empty() {
            out.push(child.part.clone());
        }
        inner_notes(&child.children, notes, seen, out);
    }
}
