//! A scene's `mate`: a part's connector goes into the connector of another part, such as a
//! cable's plug into a board's socket. Each part file declares its connector's `mate` frame,
//! whose +Z points out of the mating face. The mated part moves so its frame sits on the
//! other's, facing it: the origins meet, the Z axes point at each other and the Y axes agree.
//! Each pin then joins the pin of the same name on the other part, as a `contact` wire would.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use super::plug::{compose, rotation, round, turn};
use super::view::{Placement, placement};
use super::{Circuit, ROOT};
use crate::diagnostic::Code;
use crate::model::{Body, Mate, MateAs, MateDecl, Part, is_id};
use crate::name::did_you_mean;
use crate::project::{Store, add_writing, chmod_path, quote_path};
use crate::source::FileId;

type Matrix = [[f64; 3]; 3];

/// A rotation and a shift: a point `p` in the frame lands at `turn * p + at`.
#[derive(Clone, Copy)]
struct Frame {
    turn: Matrix,
    at: [f64; 3],
}

impl Frame {
    fn of(at: [f64; 3], rotate: [f64; 3]) -> Frame {
        Frame {
            turn: rotation(rotate),
            at,
        }
    }

    /// `inner` placed in this frame.
    fn then(&self, inner: &Frame) -> Frame {
        let moved = turn(&self.turn, inner.at);
        Frame {
            turn: compose(&self.turn, &inner.turn),
            at: [0, 1, 2].map(|k| self.at[k] + moved[k]),
        }
    }

    fn inverse(&self) -> Frame {
        let back = [0, 1, 2].map(|r| [0, 1, 2].map(|c| self.turn[c][r]));
        let at = turn(&back, self.at).map(|v| -v);
        Frame { turn: back, at }
    }

    /// As a layout writes it: `at`, and `rotate` about fixed X, then Y, then Z.
    fn placement(&self) -> Placement {
        let m = &self.turn;
        let ry = libm::asin((-m[2][0]).clamp(-1.0, 1.0));
        let (rx, rz) = if libm::cos(ry).abs() > 1e-9 {
            (libm::atan2(m[2][1], m[2][2]), libm::atan2(m[1][0], m[0][0]))
        } else {
            (libm::atan2(-m[1][2], m[1][1]), 0.0)
        };
        Placement {
            at: self.at.map(round),
            rotate: [rx, ry, rz].map(|a| round(a.to_degrees())),
        }
    }
}

/// A half turn about Y: Z and X reverse, Y stays. One mate frame faces the other through it.
const FACING: Matrix = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]];

/// A part the scene mates, where it sits, and the pins its connector joins.
pub(super) struct Mated {
    pub(super) placement: Placement,
    /// The scene part that holds the other connector, such as `nano` for `nano.usb`.
    pub(super) top: usize,
    /// The other connector itself, such as `nano.usb`.
    pub(super) target: usize,
    pub(super) contacts: Vec<Touch>,
}

/// One pin of the mated part on the pin of the same name of the other connector.
pub(super) struct Touch {
    pub(super) pin_key: usize,
    pub(super) other_key: usize,
    /// Both pins as scene refs, the mated part's first, such as `usb.VBUS` and `nano.usb.VBUS`.
    pub(super) ends: [String; 2],
}

impl Circuit<'_> {
    /// Mates every part the scene mates, then joins each pair of touching pins.
    pub(super) fn mate(&mut self) {
        let project = self.project;
        let mut trees: BTreeMap<FileId, Value> = BTreeMap::new();
        let mut taken: BTreeMap<usize, String> = BTreeMap::new();
        for mate in &project.scene.mates {
            let Some(mated) = self.mate_one(mate, &mut trees, &mut taken) else {
                continue;
            };
            let inst = self.insts[ROOT].children[&mate.name];
            self.mated.insert(inst, mated);
        }
        let joins: Vec<(usize, usize)> = self
            .mated
            .values()
            .flat_map(|m| m.contacts.iter().map(|c| (c.pin_key, c.other_key)))
            .collect();
        for (a, b) in joins {
            self.union(a, b);
        }
    }

    /// Whether a USB host sits on an `esp32s3` body's console, its GPIO19 (D-) and GPIO20
    /// (D+). When those pins reach the `DM` and `DP` of a USB socket, such as a DevKitC-1's
    /// J4, the host is there only while a plug that holds a `usb-host-5v`, such as a USB
    /// cable's, is mated with that socket, whichever of the two the layout mates. A chip whose
    /// pins reach no USB socket keeps the host its console has always had, since no part shows
    /// where its cable would go. D- and D+ on one net carry no USB, so they have no host.
    pub(super) fn usb_host(&mut self, inst: usize, body: &Body) -> bool {
        let pad = |circuit: &mut Self, engine_pin: &str| {
            let (_, part_pin) = body.pins.iter().find(|(pin, _)| *pin == engine_pin)?;
            let key = *circuit.keys.get(&(inst, part_pin.clone()))?;
            Some(circuit.find(key))
        };
        let (Some(dm), Some(dp)) = (pad(self, "GPIO19"), pad(self, "GPIO20")) else {
            return true;
        };
        if dm == dp {
            return false;
        }
        let mut sockets = Vec::new();
        for socket in 1..self.insts.len() {
            let usb = self
                .part(socket)
                .and_then(|part| part.mate.as_ref())
                .is_some_and(|mate| {
                    matches!(mate.as_, MateAs::Socket) && mate.kind.starts_with("usb-")
                });
            let pins = (
                self.keys.get(&(socket, "DM".to_string())).copied(),
                self.keys.get(&(socket, "DP".to_string())).copied(),
            );
            if let (true, (Some(socket_dm), Some(socket_dp))) = (usb, pins)
                && self.find(socket_dm) == dm
                && self.find(socket_dp) == dp
            {
                sockets.push(socket);
            }
        }
        if sockets.is_empty() {
            return true;
        }
        self.mated.iter().any(|(&mated, m)| {
            let plug = if sockets.contains(&m.target) {
                mated
            } else if sockets.contains(&mated) {
                m.target
            } else {
                return false;
            };
            self.holds_usb_host(plug)
        })
    }

    /// Whether `inst` or a part inside it is a `usb-host-5v`, the host port at a cable's far end.
    fn holds_usb_host(&self, inst: usize) -> bool {
        let mut stack = vec![inst];
        while let Some(here) = stack.pop() {
            if self
                .part(here)
                .is_some_and(|part| part.label == "usb-host-5v")
            {
                return true;
            }
            stack.extend(self.insts[here].children.values().copied());
        }
        false
    }

    fn mate_one(
        &mut self,
        mate: &Mate,
        trees: &mut BTreeMap<FileId, Value>,
        taken: &mut BTreeMap<usize, String>,
    ) -> Option<Mated> {
        let project = self.project;
        let span = mate.target.span;
        let name = &mate.name;
        let target_text = &mate.target.text;
        let inst = *self.insts[ROOT].children.get(name)?;
        let part = self.part(inst)?;
        let mut path = vec![ROOT];
        for (depth, seg) in mate.target.segs.iter().enumerate() {
            let here = *path.last().expect("the path starts at the scene");
            match self.insts[here].children.get(seg) {
                Some(&child) => path.push(child),
                // A part that did not load names no parts inside it, and its own finding says why.
                None if here != ROOT && self.part(here).is_none() => return None,
                None => {
                    let names = self.insts[here].children.keys().map(String::as_str);
                    let shown = mate.target.segs[..=depth].join(".");
                    let prefix = match depth {
                        0 => String::new(),
                        _ => format!("{}.", mate.target.segs[..depth].join(".")),
                    };
                    let hint = did_you_mean(seg, names, &prefix);
                    self.out.push(
                        Code::UnknownRef,
                        span,
                        format!("no part named `{shown}` to mate `{name}` with"),
                        format!("{hint}name a part in \"parts\", or a board's part, such as \"nano.usb\""),
                    );
                    return None;
                }
            }
        }
        let target = *path.last().expect("a ref has a segment");
        let top = path[1];
        if top == inst {
            self.out.push(
                Code::Layout,
                span,
                format!("`{name}` cannot mate with itself or a part inside it"),
                "name the part whose connector it goes into".into(),
            );
            return None;
        }
        // From the mates the layout declares, not the ones placed so far, so a chain or a
        // cycle reads the same whatever order its keys are in.
        let top_name = &mate.target.segs[0];
        if project.scene.mates.iter().any(|m| &m.name == top_name) {
            self.out.push(
                Code::Layout,
                span,
                format!("`{top_name}` is itself mated, so nothing mates with it"),
                format!("place `{top_name}` with \"at\""),
            );
            return None;
        }
        let target_part = self.part(target)?;
        let Some(own) = &part.mate else {
            let hint = match target_part.mate.as_ref().and_then(|m| m.plug.as_deref()) {
                Some(plug) => {
                    format!("mate a `{plug}` with `{target_text}`, or place `{name}` with \"at\"")
                }
                None => format!(
                    "mate a part whose part file declares `mate`, or place `{name}` with \"at\""
                ),
            };
            self.out.push(
                Code::Layout,
                span,
                format!(
                    "`{name}` is a {} with no `mate`, so it mates nothing",
                    part.label
                ),
                hint,
            );
            return None;
        };
        let Some(other) = &target_part.mate else {
            let (message, hint) = self.no_mate(name, target_text, target_part, top, trees);
            self.out.push(Code::Layout, span, message, hint);
            return None;
        };
        if own.kind != other.kind || own.as_ == other.as_ {
            let (message, hint) = mismatch(name, own, target_text, other);
            self.out.push(Code::Layout, span, message, hint);
            return None;
        }
        if let Some(held) = taken.get(&target) {
            self.out.push(
                Code::Layout,
                span,
                format!("`{target_text}` already holds `{held}`"),
                format!(
                    "a {} holds one {}; remove one of them",
                    other.as_.word(),
                    own.as_.word()
                ),
            );
            return None;
        }
        let scene_tree = self.tree(trees, project.scene.file);
        let top_at = self
            .seated
            .get(&top)
            .map(|s| s.placement)
            .or_else(|| placement(&scene_tree["layout"][top_name.as_str()]));
        let Some(top_at) = top_at else {
            self.out.push(
                Code::Layout,
                span,
                format!("`{top_name}` has no position, so `{name}` has nowhere to mate"),
                format!("place `{top_name}` first, as \"{top_name}\": {{ \"at\": [0, 0, 0] }}"),
            );
            return None;
        };
        let mut world = Frame::of(top_at.at, top_at.rotate);
        for pair in path[1..].windows(2) {
            let (parent, child) = (pair[0], pair[1]);
            let tree = self.tree(trees, self.part(parent)?.file);
            let child_name = self.insts[child].path.last()?;
            let at = placement(&tree["layout"][child_name.as_str()]).unwrap_or(Placement {
                at: [0.0; 3],
                rotate: [0.0; 3],
            });
            world = world.then(&Frame::of(at.at, at.rotate));
        }
        let facing = Frame {
            turn: FACING,
            at: [0.0; 3],
        };
        let placed = world
            .then(&Frame::of(other.at, other.rotate))
            .then(&facing)
            .then(&Frame::of(own.at, own.rotate).inverse());
        let target_dotted = self.insts[target].dotted();
        let contacts: Vec<Touch> = part
            .pins
            .iter()
            .filter_map(|pin| {
                Some(Touch {
                    pin_key: *self.keys.get(&(inst, pin.name.clone()))?,
                    other_key: *self.keys.get(&(target, pin.name.clone()))?,
                    ends: [
                        format!("{name}.{}", pin.name),
                        format!("{target_dotted}.{}", pin.name),
                    ],
                })
            })
            .collect();
        if contacts.is_empty() {
            self.out.push(
                Code::Layout,
                span,
                format!(
                    "`{name}` and `{target_text}` share no pin name, so the mate joins nothing"
                ),
                format!(
                    "`{name}`'s pins: {}. `{target_text}`'s pins: {}",
                    part.pin_list(),
                    target_part.pin_list()
                ),
            );
            return None;
        }
        taken.insert(target, name.clone());
        Some(Mated {
            placement: placed.placement(),
            top,
            target,
            contacts,
        })
    }

    /// A target with no `mate`. A catalog copy from before its connector declared one is
    /// named with its version, and the hint says how to replace it.
    fn no_mate(
        &self,
        name: &str,
        target: &str,
        part: &Part,
        top: usize,
        trees: &mut BTreeMap<FileId, Value>,
    ) -> (String, String) {
        let project = self.project;
        let tree = self.tree(trees, part.file);
        let what = match tree["version"].as_str() {
            Some(version) => format!("{} {version}", part.label),
            None => part.label.clone(),
        };
        let mut message = format!("`{target}` is {what} with no `mate`");
        if let Some(supply) = own_supply(part, &tree) {
            message.push_str(&format!("; it supplies its own {supply}"));
        }
        let owner = self.part(top).unwrap_or(part);
        let whom = if std::ptr::eq(owner, part) {
            "it"
        } else {
            "the board"
        };
        let hint = match add_writing(&project.add, std::slice::from_ref(&owner.label)) {
            Some(add) if project.store == Store::Copies && is_id(&owner.label) => {
                let folder = chmod_path(
                    project.hint_at.as_deref(),
                    &Path::new("parts").join(&owner.label),
                );
                format!(
                    "remove `{name}`, or update {whom}: rm -r {} && {add}",
                    quote_path(&folder)
                )
            }
            _ => format!("remove `{name}`, or give `{target}`'s part file a `mate`"),
        };
        (message, hint)
    }
}

/// The voltage a part's own `voltage_source` holds, such as `5 V`.
fn own_supply(part: &Part, tree: &Value) -> Option<String> {
    let body = part.bodies.iter().find(|b| b.kind == "voltage_source")?;
    let model = match &body.name {
        Some(name) => &tree["model"][name.as_str()],
        None => &tree["model"],
    };
    let voltage = &model["voltage"];
    Some(format!(
        "{} {}",
        voltage["value"].as_f64()?,
        voltage["unit"].as_str()?
    ))
}

fn mismatch(name: &str, own: &MateDecl, target: &str, other: &MateDecl) -> (String, String) {
    let message = format!(
        "`{name}` is a {} {} and `{target}` is a {} {}",
        own.kind,
        own.as_.word(),
        other.kind,
        other.as_.word()
    );
    let hint = if own.as_ == other.as_ {
        format!(
            "a plug mates a socket; mate `{name}` with a {} {}",
            own.kind,
            match own.as_ {
                MateAs::Plug => "socket",
                MateAs::Socket => "plug",
            }
        )
    } else {
        match &other.plug {
            Some(plug) => format!("`{target}` takes a `{plug}`"),
            None => format!(
                "a {} {} takes a {} {}",
                other.kind,
                other.as_.word(),
                other.kind,
                own.as_.word()
            ),
        }
    };
    (message, hint)
}
