//! What a viewer draws of a scene that reads: each instance with its placement and params, the
//! 3D fields of each part file, every wire, and the pins whose nets reach no simulated pin. The
//! field names are those of `packages/viewer/src/protocol.ts`.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{Circuit, ROOT};
use crate::diagnostic::Findings;
use crate::model::{ParamKind, PinDef};
use crate::params::number;
use crate::project::Owner;
use crate::project::{hash_files, hex};
use crate::source::{FileId, display};
use crate::syntax;

#[derive(Clone, Debug, Serialize)]
pub struct View {
    /// Over every file the reader read.
    pub scene_hash: String,
    /// Over the netlist the engine opens. Absent on a view read without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub circuit_hash: Option<String>,
    pub instances: Vec<Instance>,
    /// Keyed by the part's id, or the path a file names it by.
    pub parts: BTreeMap<String, PartData>,
    pub wires: Vec<Wire>,
    pub not_simulated: Vec<PinWhy>,
    /// Each part model's bytes, by the URL `PartData::model` gives, for the scene build. A model
    /// whose file could not be read is absent.
    #[serde(skip)]
    pub models: BTreeMap<String, Model>,
}

/// The bytes of one GLB.
#[derive(Clone)]
pub struct Model(pub Arc<[u8]>);

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Model({} bytes)", self.0.len())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Instance {
    pub name: String,
    pub part: String,
    /// Each number param as a number in its SI unit, and each choice as its name.
    pub params: BTreeMap<String, Value>,
    pub children: Vec<Instance>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_simulated: Option<String>,
    /// `None` only for a scene instance the scene's `layout` leaves out.
    pub placement: Option<Placement>,
    /// What a part the scene mounts sits on, so it moves with that part's joint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mount: Option<MountedOn>,
}

/// The part a scene's `mount` sets a part on, and where on it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MountedOn {
    /// That part, by its path from the scene, such as `servo` or `base.servo`.
    pub on: String,
    /// The joint of `on` it sits on, whose node carries it. Absent on a mount.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joint: Option<String>,
    /// Its frame in `on`'s frame, with each joint of `on` where the model draws it.
    pub frame: Placement,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Placement {
    pub at: [f64; 3],
    pub rotate: [f64; 3],
}

#[derive(Clone, Debug, Serialize)]
pub struct PartData {
    /// The GLB as a URL path from the project folder, such as `/parts/led-5mm/led-5mm.glb`.
    pub model: Option<String>,
    /// `<id>.anchors.json`'s `anchors`, unchanged.
    pub anchors: Vec<Value>,
    pub leads: BTreeMap<String, Vec<u64>>,
    pub labels: BTreeMap<String, Vec<String>>,
    pub view: Value,
    pub joints: BTreeMap<String, Joint>,
    pub controls: Controls,
    pub readings: Readings,
    pub tints: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_simulated: Vec<Value>,
    /// A board's strips, each the holes one clip joins, by hole pin.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strips: Vec<Vec<String>>,
    /// `"mesh"` on a printed part, such as a case, that other parts sit inside.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<&'static str>,
    /// Child key name to printed label for an infrared remote.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_labels: BTreeMap<String, String>,
}

/// A node of the part's model that moves: it slides along `slide` or turns about `turn`.
#[derive(Clone, Debug, Serialize)]
pub struct Joint {
    /// A node of the part's own model, or of a child's as `"<child>/<node>"`.
    pub node: String,
    /// A unit vector in the part frame the node slides along, by `range` mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slide: Option<[f64; 3]>,
    /// A unit vector in the part frame the node turns about, right-handed, through the node's
    /// own origin, by `range` degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<[f64; 3]>,
    /// In mm for a slide, in degrees for a turn.
    pub range: f64,
    /// The param that poses the joint. Absent on a joint a control drives, such as a press.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<JointBy>,
    /// The node turns `range` degrees for each unit of `by`, with no ends, such as an encoder
    /// shaft that follows its angle in degrees.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub continuous: bool,
    /// The node goes back to the middle of its range when a hand lets go, as a thumbstick does.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub spring: bool,
    /// What a hand on the node turns, when the joint shows an encoder's angle.
    #[serde(skip)]
    pub hand: Option<Hand>,
}

/// The live param of an encoder that a hand turns, and how far its shaft goes for each count.
#[derive(Clone, Debug, PartialEq)]
pub struct Hand {
    /// The part's own param, such as `detents`.
    pub param: String,
    /// Degrees the shaft turns for a count of 1.
    pub degrees: f64,
}

/// A param that poses a joint. At the middle of the param's range the node sits where the
/// model draws it, and it moves half of `range` toward each end, `+` toward `max`. A
/// continuous joint has no ends and reads neither bound.
#[derive(Clone, Debug, Serialize)]
pub struct JointBy {
    /// The part's own param, or a child's as `"<child>.<param>"`.
    pub param: String,
    /// The param's `min` or `min_exclusive`, 0 on a continuous joint's unbounded param.
    pub min: f64,
    /// The param's `max` or `max_exclusive`, 0 on a continuous joint's unbounded param.
    pub max: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Controls {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub press: Option<Press>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Press {
    pub joint: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Readings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brightness: Option<Full>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Full {
    /// In amperes.
    pub full: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Wire {
    pub ends: [String; 2],
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PinWhy {
    /// The ref hover shows for the pin: the outermost label that reaches it, else its own pin.
    pub r#ref: String,
    pub why: String,
}

impl Circuit<'_> {
    pub(super) fn view(&self, netlist: Option<&str>) -> View {
        let sources = &self.project.sources;
        let trees: BTreeMap<FileId, Value> = std::iter::once(self.project.scene.file)
            .chain(self.project.parts.iter().map(|p| p.file))
            .map(|file| {
                let tree = syntax::parse(sources, file, &mut Findings::default())
                    .map_or(Value::Null, |node| node.to_value());
                (file, tree)
            })
            .collect();
        let parents = self.parents();
        let mut parts = BTreeMap::new();
        let mut models = BTreeMap::new();
        for inst in 1..self.insts.len() {
            if let Some(index) = self.insts[inst].part {
                let part = &self.project.parts[index];
                parts.entry(part.label.clone()).or_insert_with(|| {
                    let (data, bytes) = self.part_data(index, &trees);
                    if let (Some(url), Some(bytes)) = (&data.model, bytes) {
                        models.insert(url.clone(), Model(bytes.into()));
                    }
                    data
                });
            }
        }
        let mut wires = written_wires(&trees[&self.project.scene.file], "");
        for inst in 1..self.insts.len() {
            if let Some(part) = self.part(inst) {
                let prefix = format!("{}.", self.insts[inst].dotted());
                wires.extend(written_wires(&trees[&part.file], &prefix));
            }
        }
        for seated in self.seated.values() {
            wires.extend(seated.contacts.iter().map(|c| Wire {
                ends: [
                    c.leaf.clone(),
                    format!("{}.{}", self.insts[c.board].dotted(), c.hole),
                ],
                kind: "contact".into(),
                color: None,
            }));
        }
        for mated in self.mated.values() {
            wires.extend(mated.contacts.iter().map(|c| Wire {
                ends: c.ends.clone(),
                kind: "contact".into(),
                color: None,
            }));
        }
        let mut idle: BTreeMap<String, String> = BTreeMap::new();
        for (&key, why) in &self.unsimulated {
            if !self.pins[key].label {
                let shown = self.hover(&parents, self.pins[key].inst, &self.pins[key].name);
                idle.entry(shown).or_insert_with(|| why.clone());
            }
        }
        View {
            scene_hash: hash_files(
                sources
                    .files()
                    .iter()
                    .map(|f| (f.display.as_str(), f.text.as_bytes())),
            ),
            circuit_hash: netlist
                .map(|text| format!("sha256:{}", hex(&Sha256::digest(text.as_bytes())))),
            instances: self.instances(ROOT, &trees),
            parts,
            wires,
            not_simulated: idle
                .into_iter()
                .map(|(r#ref, why)| PinWhy { r#ref, why })
                .collect(),
            models,
        }
    }

    pub(super) fn parents(&self) -> Vec<usize> {
        let mut parents = vec![ROOT; self.insts.len()];
        for (id, inst) in self.insts.iter().enumerate() {
            for &child in inst.children.values() {
                parents[child] = id;
            }
        }
        parents
    }

    /// The children of `parent` in the order their file lists them.
    fn instances(&self, parent: usize, trees: &BTreeMap<FileId, Value>) -> Vec<Instance> {
        let owner = match self.part(parent) {
            Some(part) => &trees[&part.file],
            None => &trees[&self.project.scene.file],
        };
        let mut ids: Vec<usize> = self.insts[parent].children.values().copied().collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| {
                let inst = &self.insts[id];
                let part = self.part(id)?;
                let name = inst.path.last().cloned().unwrap_or_default();
                let seated = self
                    .seated
                    .get(&id)
                    .map(|s| s.placement)
                    .or_else(|| self.mated.get(&id).map(|m| m.placement))
                    .or_else(|| self.mounted.get(&id).map(|m| m.placement));
                let placement = match (
                    seated.or_else(|| placement(&owner["layout"][&name])),
                    parent,
                ) {
                    (None, ROOT) => None,
                    (placed, _) => Some(placed.unwrap_or(Placement {
                        at: [0.0; 3],
                        rotate: [0.0; 3],
                    })),
                };
                let params = inst
                    .args
                    .keys()
                    .filter_map(|key| Some((key.clone(), self.param_value(id, key)?)))
                    .collect();
                Some(Instance {
                    name,
                    part: part.label.clone(),
                    params,
                    children: self.instances(id, trees),
                    not_simulated: inst.dropped.clone(),
                    placement,
                    mount: self.mounted_on(id),
                })
            })
            .collect()
    }

    /// The value `inst` gives its param `key`, as a viewer reads it. A number param is a number
    /// in its SI unit, and a choice is its name. `None` when the instance leaves it out.
    pub(super) fn param_value(&self, inst: usize, key: &str) -> Option<Value> {
        let arg = self.insts[inst].args.get(key)?;
        let decl = self.part(inst)?.param(key)?;
        Some(match &decl.kind {
            ParamKind::Number { unit, range } => {
                si(&number(*unit, *range, &arg.node).ok()?)?.into()
            }
            ParamKind::Bool => Value::Bool(arg.node.bool()?),
            ParamKind::Choice(_) => Value::String(arg.node.str()?.to_string()),
            ParamKind::File(_) | ParamKind::Through => return None,
        })
    }

    /// `index` is the part's in the project, and `trees` holds every file the reader read. With
    /// the data come the bytes of its model, when it has one and the file reads.
    fn part_data(
        &self,
        index: usize,
        trees: &BTreeMap<FileId, Value>,
    ) -> (PartData, Option<Vec<u8>>) {
        let part = &self.project.parts[index];
        let tree = &trees[&part.file];
        // A child's own params, by its name in this part's `parts`.
        let child_params = |child: &str| -> Option<&Value> {
            let at = part.comp.parts.iter().position(|i| i.name == child)?;
            let child = *self.project.types.get(&(Owner::Part(index), at))?;
            Some(&trees[&self.project.parts[child].file]["params"])
        };
        let (model, bytes) = self.model_of(part).unzip();
        let bytes = bytes.flatten();
        let anchors = self.anchors_of(part);
        let mut leads = BTreeMap::new();
        let mut labels = BTreeMap::new();
        for pin in &part.pins {
            let written = &tree["pins"][&pin.name];
            match &pin.def {
                PinDef::Leads => {
                    let numbers = written.as_array().into_iter().flatten();
                    leads.insert(
                        pin.name.clone(),
                        numbers.filter_map(Value::as_u64).collect(),
                    );
                }
                PinDef::Label(refs) => {
                    labels.insert(
                        pin.name.clone(),
                        refs.iter().map(|r| r.text.clone()).collect(),
                    );
                }
            }
        }
        let joints = joints(tree, &child_params);
        let tints = tree["params"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(param, decl)| {
                let tints: BTreeMap<String, String> = decl["choices"]
                    .as_object()?
                    .iter()
                    .filter_map(|(choice, set)| {
                        Some((choice.clone(), set["tint"].as_str()?.into()))
                    })
                    .collect();
                (!tints.is_empty()).then(|| (param.clone(), tints))
            })
            .collect();
        let data = PartData {
            model,
            anchors,
            leads,
            labels,
            view: match &tree["view"] {
                Value::Null => Value::Object(serde_json::Map::new()),
                view => view.clone(),
            },
            joints,
            controls: Controls {
                press: tree["controls"]["press"]["joint"]
                    .as_str()
                    .map(|joint| Press {
                        joint: joint.to_string(),
                    }),
            },
            readings: Readings {
                brightness: tree["readings"]["brightness"]["full"]["value"]
                    .as_f64()
                    .map(|full| Full { full }),
            },
            tints,
            not_simulated: tree["not_simulated"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            strips: part
                .holes
                .as_ref()
                .map(|h| h.strips.clone())
                .unwrap_or_default(),
            fit: part.mech.fit.map(|_| "mesh"),
            key_labels: tree["model"]["keymap"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(name, def)| Some((name.clone(), def["label"].as_str()?.to_string())))
                .collect(),
        };
        (data, bytes)
    }

    /// The GLB a viewer fetches, with its bytes when they read. A file inside the project is its
    /// path from the project root. A Block's part, and a part handed in with the files, is
    /// `/parts/<id>/<id>.glb`.
    fn model_of(&self, part: &crate::model::Part) -> Option<(String, Option<Vec<u8>>)> {
        let root = self.project.sources.root();
        let (id, beside) = part.model_id();
        let rel = format!("{id}.glb");
        let file = &self.project.sources.file(part.file).path;
        if let Some(folder) = file.parent() {
            let glb = folder.join(&rel);
            if self.project.files.kind_inside(&glb, root) == Some(crate::files::Kind::File) {
                let bytes = self.project.files.read_inside(&glb, root).ok().flatten();
                return Some((format!("/{}", display(root, &glb)), bytes));
            }
        }
        if beside {
            return None;
        }
        let (files, store) = (self.project.files, self.project.store);
        store.has(files, root, id, &rel).then(|| {
            let bytes = store.read(files, root, id, &rel);
            (format!("/parts/{id}/{rel}"), bytes)
        })
    }

    pub(super) fn anchors_of(&self, part: &crate::model::Part) -> Vec<Value> {
        anchors(self.model_file(part, "anchors.json"))
    }

    /// The ref hover shows for pin `pin` of `inst`: up through each parent's label that lists
    /// it, as far as one goes.
    pub(super) fn hover(&self, parents: &[usize], inst: usize, pin: &str) -> String {
        let (mut at, mut name) = (inst, pin.to_string());
        while parents[at] != ROOT {
            let parent = parents[at];
            let inner = format!(
                "{}.{name}",
                self.insts[at].path.last().map_or("", String::as_str)
            );
            let label = self.part(parent).and_then(|part| {
                part.pins.iter().find(|p| {
                    matches!(&p.def, PinDef::Label(refs) if refs.iter().any(|r| r.text == inner))
                })
            });
            let Some(label) = label else { break };
            at = parent;
            name.clone_from(&label.name);
        }
        format!("@{}.{name}", self.insts[at].dotted())
    }
}

/// A number param's value in its SI unit. The reader writes a duration in picoseconds.
fn si(written: &Value) -> Option<f64> {
    let value = written["value"].as_f64()?;
    Some(match written["unit"].as_str() {
        Some("ps") => value / 1e12,
        _ => value,
    })
}

pub(super) fn placement(written: &Value) -> Option<Placement> {
    let three = |value: &Value| -> Option<[f64; 3]> {
        let numbers: Vec<f64> = value
            .as_array()?
            .iter()
            .map(Value::as_f64)
            .collect::<Option<_>>()?;
        match numbers[..] {
            [x, y] => Some([x, y, 0.0]),
            [x, y, z] => Some([x, y, z]),
            _ => None,
        }
    };
    let at = three(&written["at"])?;
    let rotate = match &written["rotate"] {
        Value::Null => [0.0; 3],
        rotate => three(rotate)?,
    };
    Some(Placement { at, rotate })
}

/// Each joint of the part file `tree` that a viewer can pose. `child_params` gives a child's
/// params by its name in the file's `parts`.
pub(super) fn joints<'v>(
    tree: &'v Value,
    child_params: &dyn Fn(&str) -> Option<&'v Value>,
) -> BTreeMap<String, Joint> {
    tree["joints"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, written)| {
            let mut joint = joint(written, &tree["params"], &tree["readings"], child_params)?;
            joint.hand = hand(written, tree);
            Some((name.clone(), joint))
        })
        .collect()
}

/// A joint as the viewer reads it. `params` is the part file's, for the bounds of the param a
/// joint follows, and `child_params` gives a child's, for a joint that follows a child's param
/// as `"x.position"`.
fn joint<'v>(
    written: &Value,
    params: &'v Value,
    readings: &Value,
    child_params: &dyn Fn(&str) -> Option<&'v Value>,
) -> Option<Joint> {
    let axis = |key: &str| -> Option<Option<[f64; 3]>> {
        let Some(list) = written.get(key) else {
            return Some(None);
        };
        let numbers: Vec<f64> = list
            .as_array()?
            .iter()
            .map(Value::as_f64)
            .collect::<Option<_>>()?;
        Some(Some(numbers.try_into().ok()?))
    };
    let (slide, turn) = (axis("slide")?, axis("turn")?);
    let value = written["range"]["value"].as_f64()?;
    let range = match (written["range"]["unit"].as_str()?, slide, turn) {
        ("mm", Some(_), None) => value,
        ("m", Some(_), None) => value * 1000.0,
        ("deg", None, Some(_)) => value,
        _ => return None,
    };
    let continuous = written["continuous"].as_bool() == Some(true);
    let by = match written.get("by") {
        None => None,
        Some(by) => {
            let param = by.as_str()?;
            let (params, own) = match param.split_once('.') {
                Some((child, name)) => (child_params(child)?, name),
                None => (params, param),
            };
            let bound = |inclusive: &str, exclusive: &str| {
                let bound = params[own][inclusive]
                    .as_f64()
                    .or_else(|| params[own][exclusive].as_f64());
                if continuous {
                    Some(bound.unwrap_or(0.0))
                } else {
                    bound
                }
            };
            let (min, max) = if params.get(own).is_some() {
                (
                    bound("min", "min_exclusive")?,
                    bound("max", "max_exclusive")?,
                )
            } else if readings[param]["of"].as_str() == Some("angle") {
                (0.0, 180.0)
            } else {
                return None;
            };
            Some(JointBy {
                param: param.to_string(),
                min,
                max,
            })
        }
    };
    Some(Joint {
        node: written["node"].as_str()?.to_string(),
        slide,
        turn,
        range,
        by,
        continuous,
        spring: written["spring"].as_bool() == Some(true),
        hand: None,
    })
}

/// What a hand turns on a joint that shows the angle of the encoder `tree` holds: the live param
/// that sets the encoder's `detents`.
fn hand(written: &Value, tree: &Value) -> Option<Hand> {
    let model = &tree["model"];
    let shown = written["by"].as_str()?;
    if model["kind"].as_str() != Some("quadrature_encoder")
        || tree["readings"][shown]["of"].as_str() != Some("angle")
    {
        return None;
    }
    let per_turn = model["detents_per_turn"]["value"].as_f64()?;
    let (param, _) = tree["params"].as_object()?.iter().find(|(_, decl)| {
        decl["sets"].as_str() == Some("/detents") && decl["live"].as_bool() == Some(true)
    })?;
    Some(Hand {
        param: param.clone(),
        degrees: 360.0 / per_turn,
    })
}

fn anchors(file: Option<Vec<u8>>) -> Vec<Value> {
    file.and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|file| file["anchors"].as_array().cloned())
        .unwrap_or_default()
}

/// A file's `wires`, each end prefixed with the path to the part that holds them.
fn written_wires(tree: &Value, prefix: &str) -> Vec<Wire> {
    tree["wires"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|wire| {
            let end = |k: usize| Some(format!("{prefix}{}", wire.get(k)?.as_str()?));
            let hint = wire.get(2);
            Some(Wire {
                ends: [end(0)?, end(1)?],
                kind: hint
                    .and_then(|h| h["kind"].as_str())
                    .unwrap_or("jumper")
                    .to_string(),
                color: hint.and_then(|h| h["color"].as_str()).map(String::from),
            })
        })
        .collect()
}
