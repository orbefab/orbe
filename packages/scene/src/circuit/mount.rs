//! A scene's `mount` sets a part on a mount or a joint of another part, such as an arm on a
//! servo's horn. Its frame takes the place of that frame, and the layout entry's own `at` and
//! `rotate` shift it inside. A mount's frame is the part file's. A joint's frame is its node's
//! in the part's GLB, turned or slid by the joint's value as the viewer poses it. A mount joins
//! no pins.

use std::collections::BTreeMap;

use serde_json::Value;

use super::footprint::glb_nodes;
use super::frame::{Frame, about};
use super::plug::compose;
use super::view::{Joint, MountedOn, Placement, joints, placement};
use super::{Circuit, ROOT};
use crate::diagnostic::Code;
use crate::mechanics::Mount;
use crate::name::{and_list, did_you_mean};
use crate::source::FileId;

/// What poses each joint. A value given by hand comes first, then what a run read, then the
/// joint's rest. A joint rests where the viewer draws it with no session, at its instance's
/// param, else at the middle of its range, or at 0 for a continuous joint.
#[derive(Clone, Debug, Default)]
pub struct Pose {
    /// A joint's value, by the joint's ref, such as `servo.horn`, in the unit of what it
    /// follows, such as degrees for a servo's angle.
    pub joints: BTreeMap<String, f64>,
    /// Each servo's shaft angle in degrees, by its horn channel, such as `@servo`.
    pub horns: BTreeMap<String, f64>,
    /// Each live param's value, by its ref, such as `@pot1.position`.
    pub params: BTreeMap<String, f64>,
    /// Each switch's contact by its channel, such as `@btn1`, true when closed.
    pub switches: BTreeMap<String, bool>,
}

/// A part the scene mounts, and what it hangs from.
pub(super) struct Mounted {
    /// Where it sits with every joint at rest.
    pub(super) placement: Placement,
    /// The scene part it hangs from, such as `servo` for `servo.horn`.
    pub(super) top: usize,
    /// The part whose mount or joint it sits on, `top` or a part inside it.
    target: usize,
    /// `target`'s frame in `top`'s, through each layout on the way down.
    inside: Frame,
    seat: Seat,
    /// The layout entry's own `at` and `rotate`.
    offset: Frame,
}

enum Seat {
    /// A mount, in the target's frame.
    Mount(Frame),
    /// A joint of the target, by its name.
    Joint(String),
}

impl Mounted {
    /// The joint this part sits on, when it hangs from a joint rather than a fixed mount.
    pub(super) fn on_joint(&self) -> Option<&str> {
        match &self.seat {
            Seat::Joint(name) => Some(name),
            Seat::Mount(_) => None,
        }
    }
}

/// The part files and GLB nodes read so far.
#[derive(Default)]
pub(super) struct Cache {
    pub(super) trees: BTreeMap<FileId, Value>,
    nodes: BTreeMap<FileId, Option<BTreeMap<String, Frame>>>,
}

const AT_ORIGIN: Placement = Placement {
    at: [0.0; 3],
    rotate: [0.0; 3],
};

impl Circuit<'_> {
    /// Places every part the scene mounts, with each joint at rest.
    pub(super) fn mount(&mut self) {
        let project = self.project;
        let mut cache = Cache::default();
        for mount in &project.scene.mounts {
            if let Some((inst, mounted)) = self.link(mount, &mut cache) {
                self.mounted.insert(inst, mounted);
            }
        }
        // A part whose chain runs through a mount that failed has no frame, and that mount's
        // own finding says why.
        let rest = Pose::default();
        let frames: BTreeMap<usize, Option<Frame>> = self
            .mounted
            .keys()
            .map(|&inst| (inst, self.scene_frame(inst, &rest, &mut cache)))
            .collect();
        for (inst, frame) in frames {
            match frame {
                Some(frame) => {
                    if let Some(mounted) = self.mounted.get_mut(&inst) {
                        mounted.placement = frame.placement();
                    }
                }
                None => {
                    self.mounted.remove(&inst);
                }
            }
        }
    }

    /// Refuses a part checked by its mesh that has no GLB.
    pub(super) fn check_fit(&mut self) {
        let project = self.project;
        for part in &project.parts {
            if let Some(span) = part.mech.fit
                && self.glb_bytes(part).is_none()
            {
                self.out.push(
                    Code::Layout,
                    span,
                    format!(
                        "`{}` is checked by its mesh, and `{}.glb` is not beside its part file",
                        part.label,
                        part.model_id().0
                    ),
                    "write the part's model there, or remove `fit`".into(),
                );
            }
        }
    }

    /// Checks one `mount` and finds what it hangs from.
    fn link(&mut self, mount: &Mount, cache: &mut Cache) -> Option<(usize, Mounted)> {
        let project = self.project;
        let span = mount.target.span;
        let name = &mount.name;
        let inst = *self.insts[ROOT].children.get(name)?;
        let (part_segs, last) = mount.target.segs.split_at(mount.target.segs.len() - 1);
        let seat_name = &last[0];
        let part_text = part_segs.join(".");
        let mut path = vec![ROOT];
        for (depth, seg) in part_segs.iter().enumerate() {
            let here = *path.last().expect("the path starts at the scene");
            match self.insts[here].children.get(seg) {
                Some(&child) => path.push(child),
                // A part that did not load names no parts inside it, and its own finding says why.
                None if here != ROOT && self.part(here).is_none() => return None,
                None => {
                    let names = self.insts[here].children.keys().map(String::as_str);
                    let shown = part_segs[..=depth].join(".");
                    let prefix = match depth {
                        0 => String::new(),
                        _ => format!("{}.", part_segs[..depth].join(".")),
                    };
                    let hint = did_you_mean(seg, names, &prefix);
                    self.out.push(
                        Code::Layout,
                        span,
                        format!("no part named `{shown}` to mount `{name}` on"),
                        format!("{hint}name a part in \"parts\" and its mount or joint, such as \"servo.horn\""),
                    );
                    return None;
                }
            }
        }
        let target = *path.last().expect("a mount names a part");
        let top = path[1];
        if top == inst {
            self.out.push(
                Code::Layout,
                span,
                format!("`{name}` cannot mount on itself or a part inside it"),
                "name the part it sits on".into(),
            );
            return None;
        }
        let top_name = &part_segs[0];
        if let Some(cycle) = cycle(&project.scene.mounts, name) {
            let names: Vec<String> = cycle.iter().map(|n| format!("`{n}`")).collect();
            let names = and_list(&names.iter().map(String::as_str).collect::<Vec<_>>());
            let message = if cycle.len() == 2 {
                format!("{names} mount on each other, so neither has a position")
            } else {
                format!("{names} mount on one another in a loop, so none has a position")
            };
            self.out.push(
                Code::Layout,
                span,
                message,
                "place one of them with \"at\"".into(),
            );
            return None;
        }
        if project.scene.mates.iter().any(|m| &m.name == top_name) {
            self.out.push(
                Code::Layout,
                span,
                format!("`{top_name}` is mated, so nothing mounts on it"),
                "mount it on a part placed with \"at\", \"on\" or \"mount\"".into(),
            );
            return None;
        }
        let scene_tree = self.tree(&mut cache.trees, project.scene.file);
        // A part whose `on` or `mount` failed has that finding already.
        let has_position = project.scene.plugs.iter().any(|p| &p.name == top_name)
            || project.scene.mounts.iter().any(|m| &m.name == top_name)
            || placement(&scene_tree["layout"][top_name.as_str()]).is_some();
        if !has_position {
            self.out.push(
                Code::Layout,
                span,
                format!("`{top_name}` has no position, so `{name}` has nowhere to sit"),
                format!("place `{top_name}` first, as \"{top_name}\": {{ \"at\": [0, 0, 0] }}"),
            );
            return None;
        }
        let target_part = self.part(target)?;
        let mut inside = Frame::placed(AT_ORIGIN);
        for pair in path[1..].windows(2) {
            let (parent, child) = (pair[0], pair[1]);
            let tree = self.tree(&mut cache.trees, self.part(parent)?.file);
            let child_name = self.insts[child].path.last()?;
            let at = placement(&tree["layout"][child_name.as_str()]).unwrap_or(AT_ORIGIN);
            inside = inside.then(&Frame::placed(at));
        }
        let mech = &target_part.mech;
        let seat = if let Some(decl) = mech.mounts.iter().find(|m| &m.name == seat_name) {
            Seat::Mount(Frame::of(decl.at, decl.rotate))
        } else {
            let rig = self.joints_of(target, cache);
            let Some(joint) = rig.get(seat_name) else {
                let mounts: Vec<&str> = mech.mounts.iter().map(|m| m.name.as_str()).collect();
                let joints: Vec<&str> = rig.keys().map(String::as_str).collect();
                let close = did_you_mean(seat_name, mounts.iter().chain(&joints).copied(), "");
                let list = |what: &str, names: &[&str]| match names {
                    [] => format!("it has no {what}"),
                    _ => format!("its {what}: {}", names.join(", ")),
                };
                self.out.push(
                    Code::Layout,
                    span,
                    format!(
                        "`{part_text}` is a {} with no mount or joint `{seat_name}`",
                        target_part.label
                    ),
                    format!(
                        "{close}{}; {}",
                        list("mounts", &mounts),
                        list("joints", &joints)
                    ),
                );
                return None;
            };
            if self.node_frame(target, &joint.node, cache).is_none() {
                let model = format!("{}.glb", target_part.model_id().0);
                let message = if joint.node.contains('/') || self.glb_bytes(target_part).is_some() {
                    format!(
                        "`{part_text}`'s joint `{seat_name}` moves the node `{}`, which its model does not hold, so `{name}` has nowhere to sit",
                        joint.node
                    )
                } else {
                    format!(
                        "`{part_text}`'s joint `{seat_name}` moves a node of `{model}`, which is missing, so `{name}` has nowhere to sit"
                    )
                };
                self.out.push(
                    Code::Layout,
                    span,
                    message,
                    format!(
                        "build `{}`'s model with a node named `{}`, or mount `{name}` on a mount",
                        target_part.label, joint.node
                    ),
                );
                return None;
            }
            Seat::Joint(seat_name.clone())
        };
        Some((
            inst,
            Mounted {
                placement: AT_ORIGIN,
                top,
                target,
                inside,
                seat,
                offset: Frame::of(mount.at, mount.rotate),
            },
        ))
    }

    /// What `inst` sits on when the scene mounts it, for a viewer that hangs it there. Its frame
    /// is in that part's frame with the joint's node where the model draws it, so a viewer that
    /// hangs it under the node moves it as the node moves.
    pub(super) fn mounted_on(&self, inst: usize) -> Option<MountedOn> {
        let mounted = self.mounted.get(&inst)?;
        let mut cache = Cache::default();
        let (joint, seat) = match &mounted.seat {
            Seat::Mount(frame) => (None, *frame),
            Seat::Joint(name) => {
                let node = self
                    .joints_of(mounted.target, &mut cache)
                    .remove(name)?
                    .node;
                let frame = self.node_frame(mounted.target, &node, &mut cache)?;
                (Some(name.clone()), frame)
            }
        };
        Some(MountedOn {
            on: self.insts[mounted.target].dotted(),
            joint,
            frame: seat.then(&mounted.offset).placement(),
        })
    }

    /// A scene part's frame in the scene, with each joint at its value in `pose`. `None` for a
    /// part with no position.
    pub(super) fn scene_frame(&self, inst: usize, pose: &Pose, cache: &mut Cache) -> Option<Frame> {
        if let Some(seated) = self.seated.get(&inst) {
            return Some(Frame::placed(seated.placement));
        }
        if let Some(mated) = self.mated.get(&inst) {
            return Some(Frame::placed(mated.placement));
        }
        if let Some(mounted) = self.mounted.get(&inst) {
            let top = self.scene_frame(mounted.top, pose, cache)?;
            let seat = match &mounted.seat {
                Seat::Mount(frame) => *frame,
                Seat::Joint(joint) => self.posed_node(mounted.target, joint, pose, cache)?,
            };
            return Some(top.then(&mounted.inside).then(&seat).then(&mounted.offset));
        }
        let name = self.insts[inst].path.last()?;
        let tree = self.tree(&mut cache.trees, self.project.scene.file);
        placement(&tree["layout"][name.as_str()]).map(Frame::placed)
    }

    /// Each joint of `inst`'s part as the viewer reads it.
    pub(super) fn joints_of(&self, inst: usize, cache: &mut Cache) -> BTreeMap<String, Joint> {
        let Some(part) = self.part(inst) else {
            return BTreeMap::new();
        };
        let tree = self.tree(&mut cache.trees, part.file);
        if tree["joints"].is_null() {
            return BTreeMap::new();
        }
        let children: BTreeMap<String, Value> = self.insts[inst]
            .children
            .iter()
            .filter_map(|(name, &child)| {
                let file = self.part(child)?.file;
                Some((
                    name.clone(),
                    self.tree(&mut cache.trees, file)["params"].clone(),
                ))
            })
            .collect();
        joints(&tree, &|child| children.get(child))
    }

    /// The frame at rest of `node` in `inst`'s frame. The node is in the part's own GLB, or in
    /// a child's as `"<child>/<node>"`, placed by the part's layout.
    pub(super) fn node_frame(&self, inst: usize, node: &str, cache: &mut Cache) -> Option<Frame> {
        let part = self.part(inst)?;
        if let Some((child, node)) = node.split_once('/') {
            let child_inst = *self.insts[inst].children.get(child)?;
            let tree = self.tree(&mut cache.trees, part.file);
            let at = placement(&tree["layout"][child]).unwrap_or(AT_ORIGIN);
            return Some(Frame::placed(at).then(&self.node_frame(child_inst, node, cache)?));
        }
        cache
            .nodes
            .entry(part.file)
            .or_insert_with(|| self.glb_bytes(part).map(|bytes| glb_nodes(&bytes)))
            .as_ref()?
            .get(node)
            .copied()
    }

    /// The frame of joint `name`'s node in `inst`'s frame, moved by every joint on that node
    /// at its value in `pose`, in name order as the viewer moves them.
    pub(super) fn posed_node(
        &self,
        inst: usize,
        name: &str,
        pose: &Pose,
        cache: &mut Cache,
    ) -> Option<Frame> {
        let joints = self.joints_of(inst, cache);
        let node = &joints.get(name)?.node;
        let mut frame = self.node_frame(inst, node, cache)?;
        for (other, joint) in joints.iter().filter(|(_, j)| &j.node == node) {
            if let Some(value) = self.joint_value(inst, other, joint, pose, cache) {
                frame = moved(frame, joint, value);
            }
        }
        Some(frame)
    }

    /// The value joint `name` of `inst` is posed at, or `None` for a joint nothing poses, such
    /// as a turn with no `by`.
    pub(super) fn joint_value(
        &self,
        inst: usize,
        name: &str,
        joint: &Joint,
        pose: &Pose,
        cache: &mut Cache,
    ) -> Option<f64> {
        let dotted = self.insts[inst].dotted();
        if let Some(&value) = pose.joints.get(&format!("{dotted}.{name}")) {
            return Some(value);
        }
        let channel = format!("@{dotted}");
        let tree = self.tree(&mut cache.trees, self.part(inst)?.file);
        let Some(by) = &joint.by else {
            // A press slides its joint while its switch is closed.
            let pressed = tree["controls"]["press"]["joint"].as_str() == Some(name);
            return pressed
                .then(|| f64::from(u8::from(pose.switches.get(&channel) == Some(&true))));
        };
        if let Some(&value) = pose.params.get(&format!("{channel}.{}", by.param)) {
            return Some(value);
        }
        if tree["readings"][&by.param]["of"].as_str() == Some("angle")
            && let Some(&value) = pose.horns.get(&channel)
        {
            return Some(value);
        }
        Some(match (self.own_number(inst, &by.param), joint.continuous) {
            (Some(value), _) => value,
            (None, true) => 0.0,
            (None, false) => (by.min + by.max) / 2.0,
        })
    }

    /// The number `inst` gives its param `name`, or a child's as `"<child>.<param>"`.
    fn own_number(&self, inst: usize, name: &str) -> Option<f64> {
        match name.split_once('.') {
            Some((child, rest)) => self.own_number(*self.insts[inst].children.get(child)?, rest),
            None => self.param_value(inst, name)?.as_f64(),
        }
    }
}

/// The names in the loop that `name`'s mount closes, from `name`, when it closes one.
fn cycle<'m>(mounts: &'m [Mount], name: &'m str) -> Option<Vec<&'m str>> {
    let mut chain = vec![name];
    let mut next = name;
    while let Some(mount) = mounts.iter().find(|m| m.name == next) {
        next = &mount.target.segs[0];
        if next == name {
            return Some(chain);
        }
        // A loop further up the chain that `name` does not close is that loop's own finding.
        if chain.contains(&next) {
            return None;
        }
        chain.push(next);
    }
    None
}

/// `frame` moved by one joint at `value` as the viewer's pose moves a node, by a turn about the
/// joint's axis through the node's origin or a slide along the joint's direction.
fn moved(frame: Frame, joint: &Joint, value: f64) -> Frame {
    if let Some(axis) = joint.turn {
        let deg = match (&joint.by, joint.continuous) {
            (_, true) => value * joint.range,
            (Some(by), false) => ((value - by.min) / (by.max - by.min) - 0.5) * joint.range,
            (None, false) => return frame,
        };
        let length = libm::sqrt(axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]);
        let unit = axis.map(|v| v / length);
        return Frame {
            turn: compose(&about(unit, deg), &frame.turn),
            at: frame.at,
        };
    }
    match joint.slide {
        Some(slide) => Frame {
            turn: frame.turn,
            at: [0, 1, 2].map(|k| frame.at[k] + slide[k] * joint.range * value),
        },
        None => frame,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::diagnostic::{Diagnostic, Findings};
    use crate::files::Files;
    use crate::project;

    const SERVO: &[u8] =
        include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/part.jsonc");
    const SERVO_GLB: &[u8] =
        include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/test-servo.glb");
    const SERVO_ANCHORS: &[u8] =
        include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/test-servo.anchors.json");
    const ARM: &[u8] = include_bytes!("../../tests/fixtures/mechanics/parts/test-arm/part.jsonc");
    const LINK: &[u8] = include_bytes!("../../tests/fixtures/mechanics/parts/test-link/part.jsonc");
    const CHAIN: &str = include_str!("../../tests/fixtures/mechanics/chain.jsonc");
    const CASE: &str = include_str!("../../tests/fixtures/mechanics/parts/test-case/part.jsonc");
    const CASE_GLB: &[u8] =
        include_bytes!("../../tests/fixtures/mechanics/parts/test-case/test-case.glb");

    /// The chain's parts with `scene` as `proj/scene.jsonc`, from memory, so the test reads
    /// no file system and runs the same under WASI.
    fn files(scene: &str) -> Files {
        files_with(scene, &[])
    }

    /// [`files`], with each of `swaps` in place of the file at its path, or without that file
    /// when its bytes are empty.
    fn files_with(scene: &str, swaps: &[(&str, &[u8])]) -> Files {
        let mut all: BTreeMap<&str, Vec<u8>> = [
            ("proj/scene.jsonc", scene.as_bytes()),
            ("proj/parts/test-servo/part.jsonc", SERVO),
            ("proj/parts/test-servo/test-servo.glb", SERVO_GLB),
            (
                "proj/parts/test-servo/test-servo.anchors.json",
                SERVO_ANCHORS,
            ),
            ("proj/parts/test-arm/part.jsonc", ARM),
            ("proj/parts/test-link/part.jsonc", LINK),
        ]
        .into_iter()
        .map(|(path, bytes)| (path, bytes.to_vec()))
        .collect();
        for &(path, bytes) in swaps {
            if bytes.is_empty() {
                all.remove(path);
            } else {
                all.insert(path, bytes.to_vec());
            }
        }
        Files::memory(all)
    }

    /// `part`'s frame in the scene with the servo at `deg`, unrounded.
    fn frame(files: &Files, part: &str, deg: f64) -> Frame {
        let mut out = Findings::default();
        let project = project::load(files, Path::new("proj/scene.jsonc"), &mut out)
            .ok()
            .expect("the scene loads");
        let circuit = super::super::read_far(&project, &mut out);
        let pose = Pose {
            joints: BTreeMap::from([("servo.horn".to_string(), deg)]),
            ..Pose::default()
        };
        let inst = circuit.insts[ROOT].children[part];
        circuit
            .scene_frame(inst, &pose, &mut Cache::default())
            .expect("the part has a frame")
    }

    /// The link's tip, 1.5 mm into its 3 mm thickness, as hex bits.
    fn tip(deg: f64) -> [String; 3] {
        frame(&files(CHAIN), "link", deg)
            .point([0.0, 40.0, 1.5])
            .map(|v| format!("{:016x}", v.to_bits()))
    }

    #[test]
    fn the_chain_puts_the_link_tip_at_the_same_bits_on_every_target() {
        // Worked by hand through the same frames: (-117.268557, 66.352762, 35.5) mm at 0
        // degrees, (-46.317238, 176.598557, 35.5) at 90 and (63.928557, 105.647238, 35.5) at 180.
        assert_eq!(
            tip(0.0),
            ["c05d51300ade3421", "40509693a63ef907", "4041c00000000000"]
        );
        assert_eq!(
            tip(90.0),
            ["c047289b42de36e9", "4066132761980fd3", "4041c00000000000"]
        );
        assert_eq!(
            tip(180.0),
            ["404ff6daf7041657", "405a696c59c106fa", "4041c00000000000"]
        );
    }

    #[test]
    fn the_chain_follows_the_servo_between_its_ends() {
        for (deg, want) in [
            (6.157, [-118.853191, 76.183080, 35.5]),
            (62.715, [-85.663143, 157.511689, 35.5]),
            (173.178, [60.953315, 116.269906, 35.5]),
        ] {
            let got = frame(&files(CHAIN), "link", deg).point([0.0, 40.0, 1.5]);
            for k in 0..3 {
                assert!(
                    (got[k] - want[k]).abs() < 1e-6,
                    "at {deg} degrees the tip is at {got:?}, not {want:?}"
                );
            }
        }
    }

    #[test]
    fn a_mounted_part_rests_where_its_joint_rests() {
        let view = crate::view(&files(CHAIN), Path::new("proj/scene.jsonc")).expect("it reads");
        let placed = |name: &str| {
            view.instances
                .iter()
                .find(|i| i.name == name)
                .and_then(|i| i.placement)
                .expect("placed")
        };
        // The horn rests at 90 degrees, turned nowhere, so the arm sits on its top.
        assert_eq!(placed("arm").at, [-26.67, 86.0, 31.0]);
        assert_eq!(placed("arm").rotate, [0.0, 0.0, 30.0]);
        assert_eq!(placed("link").rotate, [0.0, 0.0, -15.0]);
        let lint = crate::lint(&files(CHAIN), Path::new("proj/scene.jsonc")).expect("it reads");
        assert!(
            !lint.iter().any(|d| d.message.contains("no position")),
            "a mounted part has a position: {lint:#?}"
        );
    }

    #[test]
    fn the_layout_poses_a_joint_given_by_hand() {
        let scene = Path::new("proj/scene.jsonc");
        let pose = Pose {
            joints: BTreeMap::from([("servo.horn".to_string(), 0.0)]),
            ..Pose::default()
        };
        let layout = crate::layout(&files(CHAIN), scene, &pose).expect("it reads");
        let link = frame(&files(CHAIN), "link", 0.0);
        assert_eq!(
            layout.parts["link"].at,
            link.at.map(super::super::plug::round)
        );
        let horn = &layout.parts["servo"].joints["horn"];
        assert_eq!(horn.value, Some(0.0));
        assert_eq!(horn.at, Some([-26.67, 86.0, 31.0]));
        // At 0 degrees the horn is a quarter turn back from its rest, so the arm, which runs
        // along the servo's +Y at 120 degrees round from the scene's +X, points at 210 degrees.
        let arm_y = layout.parts["arm"].axes[1];
        let (s, c) = libm::sincos(210f64.to_radians());
        assert!(
            (arm_y[0] - c).abs() < 1e-9 && (arm_y[1] - s).abs() < 1e-9,
            "{arm_y:?}"
        );
        let rest = crate::layout(&files(CHAIN), scene, &Pose::default()).expect("it reads");
        assert_eq!(rest.parts["servo"].joints["horn"].value, Some(90.0));
    }

    #[test]
    fn the_layout_reads_as_json() {
        let layout = crate::layout(
            &files(CHAIN),
            Path::new("proj/scene.jsonc"),
            &Pose::default(),
        )
        .expect("it reads");
        let json = serde_json::to_value(&layout).expect("a layout is JSON");
        let axes = serde_json::json!([
            [0.866025404, 0.5, 0.0],
            [-0.5, 0.866025404, 0.0],
            [0.0, 0.0, 1.0]
        ]);
        assert_eq!(json["units"], "mm");
        assert_eq!(
            json["parts"]["servo"],
            serde_json::json!({
                "at": [-26.67, 86.0, 0.0],
                "axes": axes,
                "joints": { "horn": { "value": 90.0, "at": [-26.67, 86.0, 31.0], "axes": axes } },
            })
        );
        assert_eq!(
            json["parts"]["arm"]["mounts"]["tip"],
            serde_json::json!({ "at": [-56.67, 137.961524, 34.0], "axes": axes })
        );
    }

    #[test]
    fn the_layout_refuses_a_joint_the_scene_does_not_have() {
        let pose = Pose {
            joints: BTreeMap::from([("servo.hron".to_string(), 0.0)]),
            ..Pose::default()
        };
        let refused = crate::layout(&files(CHAIN), Path::new("proj/scene.jsonc"), &pose);
        assert_eq!(
            refused.unwrap_err(),
            crate::LayoutError::Pose {
                message: "the scene has no joint `servo.hron`".into(),
                hint: "did you mean `servo.horn`? its joints: servo.horn".into(),
            }
        );
        let scene = chain(r#"{ "mount": "servo.hron" }"#, r#"{ "at": [0, 0, 0] }"#);
        let refused = crate::layout(
            &files(&scene),
            Path::new("proj/scene.jsonc"),
            &Pose::default(),
        );
        assert!(matches!(refused, Err(crate::LayoutError::Scene(found)) if found.len() == 1));
    }

    /// The findings `read` gives `scene`, each as its code and message.
    fn refused(files: &Files) -> Vec<(Code, String)> {
        let found: Vec<Diagnostic> = crate::read(files, Path::new("proj/scene.jsonc"))
            .err()
            .expect("the scene is refused");
        found.into_iter().map(|d| (d.code, d.message)).collect()
    }

    /// The chain scene with these placements for `arm` and `link`.
    fn chain(arm: &str, link: &str) -> String {
        CHAIN
            .replace(
                r#""arm": { "mount": "servo.horn" }"#,
                &format!(r#""arm": {arm}"#),
            )
            .replace(
                r#""link": { "mount": "arm.tip", "rotate": [0, 0, -45] }"#,
                &format!(r#""link": {link}"#),
            )
    }

    fn layout_refusal(message: &str) -> (Code, String) {
        (Code::Layout, message.to_string())
    }

    #[test]
    fn a_loop_of_mounts_is_refused() {
        let scene = chain(r#"{ "mount": "link.tip" }"#, r#"{ "mount": "arm.tip" }"#);
        assert_eq!(
            refused(&files(&scene)),
            [
                layout_refusal("`arm` and `link` mount on each other, so neither has a position"),
                layout_refusal("`link` and `arm` mount on each other, so neither has a position"),
            ]
        );
        let scene = chain(r#"{ "mount": "link.tip" }"#, r#"{ "mount": "servo.horn" }"#).replace(
            r#""servo": { "at": [-26.67, 86, 0], "rotate": [0, 0, 30] }"#,
            r#""servo": { "mount": "arm.tip" }"#,
        );
        let in_a_loop = "mount on one another in a loop, so none has a position";
        assert_eq!(
            refused(&files(&scene)),
            [
                layout_refusal(&format!("`servo`, `arm` and `link` {in_a_loop}")),
                layout_refusal(&format!("`arm`, `link` and `servo` {in_a_loop}")),
                layout_refusal(&format!("`link`, `servo` and `arm` {in_a_loop}")),
            ]
        );
        let scene = chain(r#"{ "mount": "arm.tip" }"#, r#"{ "mount": "arm.tip" }"#);
        assert_eq!(
            refused(&files(&scene)),
            [layout_refusal(
                "`arm` cannot mount on itself or a part inside it"
            )]
        );
    }

    #[test]
    fn a_part_with_two_parents_is_refused() {
        let scene = chain(
            r#"{ "mount": "servo.horn", "mate": "link" }"#,
            r#"{ "at": [0, 0, 0] }"#,
        );
        assert_eq!(
            refused(&files(&scene)),
            [layout_refusal(
                "`arm` has both `mate` and `mount`; a part is mated or mounted, not both"
            )]
        );
        let scene = chain(
            r#"{ "mount": "servo.horn", "on": { "x": "link.y" } }"#,
            r#"{ "at": [0, 0, 0] }"#,
        );
        assert_eq!(
            refused(&files(&scene)),
            [layout_refusal(
                "`arm` has both `on` and `mount`; a part is plugged into a board or mounted, not both"
            )]
        );
    }

    #[test]
    fn an_unknown_part_mount_or_joint_is_refused_with_what_there_is() {
        let scene = chain(r#"{ "mount": "sevro.horn" }"#, r#"{ "at": [0, 0, 0] }"#);
        let found = crate::read(&files(&scene), Path::new("proj/scene.jsonc"))
            .err()
            .expect("the scene is refused");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].message, "no part named `sevro` to mount `arm` on");
        assert!(
            found[0].hint.starts_with("did you mean `servo`?"),
            "{}",
            found[0].hint
        );
        let scene = chain(r#"{ "mount": "servo.hron" }"#, r#"{ "at": [0, 0, 0] }"#);
        let found = crate::read(&files(&scene), Path::new("proj/scene.jsonc"))
            .err()
            .expect("the scene is refused");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(
            found[0].message,
            "`servo` is a test-servo with no mount or joint `hron`"
        );
        assert_eq!(
            found[0].hint,
            "did you mean `horn`? it has no mounts; its joints: horn"
        );
        let scene = chain(r#"{ "mount": "servo.horn" }"#, r#"{ "mount": "arm.tips" }"#);
        let found = crate::read(&files(&scene), Path::new("proj/scene.jsonc"))
            .err()
            .expect("the scene is refused");
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(
            found[0].message,
            "`arm` is a test-arm with no mount or joint `tips`"
        );
        assert_eq!(
            found[0].hint,
            "did you mean `tip`? its mounts: tip; it has no joints"
        );
    }

    #[test]
    fn a_target_with_no_position_is_refused() {
        let scene = CHAIN.replace(
            r#""servo": { "at": [-26.67, 86, 0], "rotate": [0, 0, 30] },"#,
            "",
        );
        assert_eq!(
            refused(&files(&scene)),
            [layout_refusal(
                "`servo` has no position, so `arm` has nowhere to sit"
            )]
        );
        let renamed = String::from_utf8(SERVO.to_vec())
            .unwrap()
            .replace(r#""node": "horn""#, r#""node": "shaft""#);
        let swapped = files_with(
            CHAIN,
            &[("proj/parts/test-servo/part.jsonc", renamed.as_bytes())],
        );
        assert_eq!(
            refused(&swapped),
            [layout_refusal(
                "`servo`'s joint `horn` moves the node `shaft`, which its model does not hold, so `arm` has nowhere to sit"
            )]
        );
        let no_model = files_with(CHAIN, &[("proj/parts/test-servo/test-servo.glb", b"")]);
        assert_eq!(
            refused(&no_model),
            [layout_refusal(
                "`servo`'s joint `horn` moves a node of `test-servo.glb`, which is missing, so `arm` has nowhere to sit"
            )]
        );
    }

    #[test]
    fn nothing_mounts_on_a_mated_part() {
        let scene = CHAIN.replace(
            r#""servo": { "at": [-26.67, 86, 0], "rotate": [0, 0, 30] },"#,
            r#""servo": { "mate": "link" },"#,
        );
        assert!(
            refused(&files(&scene))
                .contains(&layout_refusal("`servo` is mated, so nothing mounts on it")),
        );
    }

    #[test]
    fn mount_needs_scene_format_5_and_a_mount_or_joint() {
        let scene = CHAIN.replace(r#""format": 5"#, r#""format": 4"#);
        assert_eq!(
            refused(&files(&scene)),
            [
                layout_refusal("`mount` needs scene format 5; this scene is format 4"),
                layout_refusal("`mount` needs scene format 5; this scene is format 4"),
            ]
        );
        let scene = chain(r#"{ "mount": "servo" }"#, r#"{ "at": [0, 0, 0] }"#);
        assert_eq!(
            refused(&files(&scene)),
            [layout_refusal(
                "`servo` does not name a part's mount or joint"
            )]
        );
        let scene = chain(r#"{ "mount": 3 }"#, r#"{ "at": [0, 0, 0] }"#);
        assert_eq!(
            refused(&files(&scene)),
            [(
                Code::Syntax,
                "expected a mount or joint such as \"servo.horn\", found a number".to_string()
            )]
        );
    }

    #[test]
    fn a_huge_mount_offset_and_turn_are_refused() {
        let scene = chain(
            r#"{ "mount": "servo.horn", "at": [1e308, 0, 0], "rotate": [1e308, 0, 0] }"#,
            r#"{ "at": [0, 0, 0] }"#,
        );
        let files = files(&scene);
        let found = crate::read(&files, Path::new("proj/scene.jsonc"))
            .err()
            .expect("the scene is refused");
        assert_eq!(
            found
                .iter()
                .map(|d| (d.code, d.message.as_str(), d.hint.as_str()))
                .collect::<Vec<_>>(),
            [
                (
                    Code::Layout,
                    "`at` is 1e308 mm, past 1e6 mm",
                    "1e6 mm is a kilometre, further than a build places a part",
                ),
                (
                    Code::Layout,
                    "`rotate` is 1e308 degrees, past 1e6 degrees",
                    "1e6 degrees is further than a placement turns",
                ),
            ]
        );
        let refused = crate::layout(&files, Path::new("proj/scene.jsonc"), &Pose::default());
        assert!(matches!(refused, Err(crate::LayoutError::Scene(got)) if got.len() == 2));
    }

    /// A GLB whose `horn` node sits at `x_m` metres.
    fn horn_glb(x_m: f64) -> Vec<u8> {
        let json = format!(
            r#"{{"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"children":[1]}},{{"name":"horn","translation":[{x_m:?},0,0.031]}}]}}"#
        );
        let mut chunk = json.into_bytes();
        while !chunk.len().is_multiple_of(4) {
            chunk.push(b' ');
        }
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(20 + chunk.len()).unwrap().to_le_bytes());
        out.extend(u32::try_from(chunk.len()).unwrap().to_le_bytes());
        out.extend(b"JSON");
        out.extend(chunk);
        out
    }

    #[test]
    fn a_computed_place_that_is_not_finite_is_refused() {
        // The horn's translation is finite in the model. In millimetres it is far enough that
        // rounding the arm's place to a micrometre overflows. The scene's own numbers stay in bound.
        let glb = horn_glb(1e305);
        let files = files_with(CHAIN, &[("proj/parts/test-servo/test-servo.glb", &glb)]);
        let err = crate::layout(&files, Path::new("proj/scene.jsonc"), &Pose::default());
        assert_eq!(
            err.expect_err("the place is refused"),
            crate::LayoutError::Place {
                message: "`arm` has no finite position".into(),
                hint: "its place ran past what a length in mm can hold".into(),
            }
        );
    }

    #[test]
    fn a_part_checked_by_its_mesh_has_a_model() {
        let arm = String::from_utf8(ARM.to_vec())
            .unwrap()
            .replace(r#""mounts""#, r#""fit": "mesh", "mounts""#);
        let swapped = files_with(CHAIN, &[("proj/parts/test-arm/part.jsonc", arm.as_bytes())]);
        assert_eq!(
            refused(&swapped),
            [layout_refusal(
                "`test-arm` is checked by its mesh, and `test-arm.glb` is not beside its part file"
            )]
        );
    }

    #[test]
    fn the_view_hangs_each_mounted_part_on_what_it_sits_on() {
        let view = crate::view(&files(CHAIN), Path::new("proj/scene.jsonc")).expect("it reads");
        let mount = |name: &str| {
            view.instances
                .iter()
                .find(|i| i.name == name)
                .expect("the scene has it")
                .mount
                .clone()
        };
        assert_eq!(mount("servo"), None);
        // The horn's node sits on the top of the horn, so the arm's frame is the node's.
        assert_eq!(
            mount("arm"),
            Some(MountedOn {
                on: "servo".into(),
                joint: Some("horn".into()),
                frame: Placement {
                    at: [0.0, 0.0, 31.0],
                    rotate: [0.0; 3],
                },
            })
        );
        assert_eq!(
            mount("link"),
            Some(MountedOn {
                on: "arm".into(),
                joint: None,
                frame: Placement {
                    at: [0.0, 60.0, 3.0],
                    rotate: [0.0, 0.0, -45.0],
                },
            })
        );
        let json = serde_json::to_value(&view).expect("a view is JSON");
        assert_eq!(
            json["instances"][1]["mount"],
            serde_json::json!({ "on": "servo", "joint": "horn", "frame": { "at": [0.0, 0.0, 31.0], "rotate": [0.0, 0.0, 0.0] } })
        );
        assert!(json["instances"][0].get("mount").is_none());
    }

    /// A scene that places the test case by its path, `./case`, with `part` as its part file.
    fn case_files(part: &str) -> Files {
        let scene = r#"{ "format": 4, "parts": { "case": { "type": "./case" } }, "layout": { "case": { "at": [0, 0, 0] } } }"#;
        Files::memory(BTreeMap::from([
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            ("proj/case/part.jsonc", part.as_bytes().to_vec()),
            ("proj/case/test-case.glb", CASE_GLB.to_vec()),
        ]))
    }

    /// The case's body box in the scene, its part data in the view, and each layout finding.
    fn case_read(
        files: &Files,
    ) -> (
        Option<super::super::footprint::Aabb>,
        crate::PartData,
        Vec<String>,
    ) {
        let mut out = Findings::default();
        let project = project::load(files, Path::new("proj/scene.jsonc"), &mut out)
            .ok()
            .expect("the scene loads");
        let (body, data) = {
            let circuit = super::super::read_far(&project, &mut out);
            let inst = circuit.insts[ROOT].children["case"];
            let boxes = circuit.instance_boxes(
                inst,
                &super::super::footprint::Mat4::IDENTITY,
                &mut BTreeMap::new(),
                &mut super::super::footprint::BoxCache::default(),
            );
            let mut view = circuit.view(None);
            let data = view
                .parts
                .remove("case/part.jsonc")
                .expect("the view has the case");
            (super::super::footprint::Aabb::union_all(&boxes), data)
        };
        (body, data, out.messages_since(0, Code::Layout))
    }

    #[test]
    fn a_case_named_by_path_reads_the_model_build123d_exports_at_its_true_size() {
        let (body, data, layout) = case_read(&case_files(CASE));
        assert_eq!(layout, Vec::<String>::new(), "the case's model is found");
        let body = body.expect("the case has a body");
        // model.py's block, 40 x 30 x 20 mm from (5, -10, 0).
        for (got, want) in body
            .min
            .iter()
            .chain(&body.max)
            .zip([5.0, -10.0, 0.0, 45.0, 20.0, 20.0])
        {
            assert!((got - want).abs() < 0.001, "the case reads as {body:?}");
        }
        assert_eq!(data.model.as_deref(), Some("/case/test-case.glb"));
        assert_eq!(data.fit, Some("mesh"));
    }

    #[test]
    fn a_part_named_by_path_below_format_13_reads_no_model() {
        let older = CASE
            .replace(r#""format": 13"#, r#""format": 12"#)
            .replace(r#""fit": "mesh","#, "");
        let (body, data, _) = case_read(&case_files(&older));
        assert!(body.is_none());
        assert_eq!(data.model, None);
        assert_eq!(data.fit, None);
    }
}
