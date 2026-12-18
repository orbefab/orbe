//! Where each part of a scene that reads sits, with its mounts, keepouts and joints, posed as a
//! [`Pose`] says, all in the scene's frame. A case script builds around this.

use std::collections::BTreeMap;

use serde::Serialize;

use super::frame::Frame;
use super::mount::{Cache, Pose};
use super::plug::round;
use super::view::{Placement, placement};
use super::{Circuit, ROOT};
use crate::name::did_you_mean;

/// Lengths are in mm. Each axis is a unit vector in the scene's frame.
#[derive(Clone, Debug, Serialize)]
pub struct Layout {
    pub units: &'static str,
    /// Each scene part with a position, and each part inside one that has mounts, keepouts or
    /// joints, by its path, such as `board` or `board.j2`.
    pub parts: BTreeMap<String, LayoutPart>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LayoutPart {
    /// The part's origin.
    pub at: [f64; 3],
    /// The part's X, Y and Z axes.
    pub axes: [[f64; 3]; 3],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mounts: BTreeMap<String, LayoutMount>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keepouts: BTreeMap<String, LayoutKeepout>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub joints: BTreeMap<String, LayoutJoint>,
}

/// A mount's origin and axes. Its +Z points out of the face a standoff or another part touches.
#[derive(Clone, Debug, Serialize)]
pub struct LayoutMount {
    pub at: [f64; 3],
    pub axes: [[f64; 3]; 3],
    /// The drill diameter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hole: Option<f64>,
}

/// A keepout box, as its centre, its axes, and half its size along each of them.
#[derive(Clone, Debug, Serialize)]
pub struct LayoutKeepout {
    pub centre: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub half: [f64; 3],
}

#[derive(Clone, Debug, Serialize)]
pub struct LayoutJoint {
    /// The value the joint is posed at, in the unit of what it follows, such as degrees for a
    /// servo's angle. Absent for a joint nothing poses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The origin of the node the joint moves, posed, when the part's model holds the node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axes: Option<[[f64; 3]; 3]>,
}

const AT_ORIGIN: Placement = Placement {
    at: [0.0; 3],
    rotate: [0.0; 3],
};

/// Why [`Circuit::layout`] refuses a scene that otherwise reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LayoutFail {
    /// A joint the pose names that the scene does not have, or a value that is not a number.
    Pose { message: String, hint: String },
    /// A computed place is not a finite length, so the report cannot write it.
    Place { message: String, hint: String },
}

impl Circuit<'_> {
    /// The layout at `pose`. `Err` is a joint `pose` names that the scene does not have, a value
    /// that is not a number, or a place that is not a finite length.
    pub(super) fn layout(&self, pose: &Pose) -> Result<Layout, LayoutFail> {
        let mut cache = Cache::default();
        let mut refs = Vec::new();
        for inst in 1..self.insts.len() {
            let dotted = self.insts[inst].dotted();
            for name in self.joints_of(inst, &mut cache).into_keys() {
                refs.push(format!("{dotted}.{name}"));
            }
        }
        for (written, value) in &pose.joints {
            if !refs.contains(written) {
                let hint = match refs.as_slice() {
                    [] => "the scene has no joints".to_string(),
                    _ => format!(
                        "{}its joints: {}",
                        did_you_mean(written, refs.iter().map(String::as_str), ""),
                        refs.join(", ")
                    ),
                };
                return Err(LayoutFail::Pose {
                    message: format!("the scene has no joint `{written}`"),
                    hint,
                });
            }
            if !value.is_finite() {
                return Err(LayoutFail::Pose {
                    message: format!("`{written}` takes a number, not {value}"),
                    hint: "write the joint's value in the unit of what it follows, such as degrees"
                        .into(),
                });
            }
        }
        let mut parts = BTreeMap::new();
        let tops: Vec<usize> = self.insts[ROOT].children.values().copied().collect();
        for top in tops {
            if let Some(frame) = self.scene_frame(top, pose, &mut cache) {
                self.lay_out(top, frame, true, pose, &mut cache, &mut parts)?;
            }
        }
        Ok(Layout { units: "mm", parts })
    }

    /// Adds `inst` at `frame`, when it is a scene part or has its own mechanics, and then each
    /// part inside it, placed by its layout.
    fn lay_out(
        &self,
        inst: usize,
        frame: Frame,
        top: bool,
        pose: &Pose,
        cache: &mut Cache,
        parts: &mut BTreeMap<String, LayoutPart>,
    ) -> Result<(), LayoutFail> {
        let Some(part) = self.part(inst) else {
            return Ok(());
        };
        // Rounding to a micrometre multiplies by 1e6, so a huge finite length becomes infinite
        // and the report would not hold a number. Refuse that place instead.
        let part_name = self.insts[inst].dotted();
        let origin = frame.at.map(round);
        let part_axes = axes(&frame);
        finite_ok(
            &part_name,
            origin.into_iter().chain(part_axes.into_iter().flatten()),
        )?;
        let joints: BTreeMap<String, LayoutJoint> = self
            .joints_of(inst, cache)
            .iter()
            .map(|(name, joint)| {
                let node = self.posed_node(inst, name, pose, cache);
                let node = node.map(|node| frame.then(&node));
                let laid = LayoutJoint {
                    value: self.joint_value(inst, name, joint, pose, cache),
                    at: node.map(|n| n.at.map(round)),
                    axes: node.map(|n| axes(&n)),
                };
                (name.clone(), laid)
            })
            .collect();
        for joint in joints.values() {
            finite_ok(&part_name, joint_numbers(joint))?;
        }
        let mech = &part.mech;
        if top || !mech.mounts.is_empty() || !mech.keepouts.is_empty() || !joints.is_empty() {
            let mut mounts = BTreeMap::new();
            for m in &mech.mounts {
                let at = frame.then(&Frame::of(m.at, m.rotate));
                let laid = LayoutMount {
                    at: at.at.map(round),
                    axes: axes(&at),
                    hole: m.hole,
                };
                finite_ok(
                    &part_name,
                    laid.at
                        .into_iter()
                        .chain(laid.axes.into_iter().flatten())
                        .chain(laid.hole),
                )?;
                mounts.insert(m.name.clone(), laid);
            }
            let mut keepouts = BTreeMap::new();
            for k in &mech.keepouts {
                let middle = [0, 1, 2].map(|i| (k.min[i] + k.max[i]) / 2.0);
                let laid = LayoutKeepout {
                    centre: frame.point(middle).map(round),
                    axes: part_axes,
                    half: [0, 1, 2].map(|i| round((k.max[i] - k.min[i]) / 2.0)),
                };
                finite_ok(
                    &part_name,
                    laid.centre
                        .into_iter()
                        .chain(laid.axes.into_iter().flatten())
                        .chain(laid.half),
                )?;
                keepouts.insert(k.name.clone(), laid);
            }
            parts.insert(
                part_name,
                LayoutPart {
                    at: origin,
                    axes: part_axes,
                    mounts,
                    keepouts,
                    joints,
                },
            );
        }
        let tree = self.tree(&mut cache.trees, part.file);
        for (name, &child) in &self.insts[inst].children {
            let at = placement(&tree["layout"][name.as_str()]).unwrap_or(AT_ORIGIN);
            let inner = frame.then(&Frame::placed(at));
            self.lay_out(child, inner, false, pose, cache, parts)?;
        }
        Ok(())
    }
}

/// The numbers a joint writes into the report.
fn joint_numbers(joint: &LayoutJoint) -> impl Iterator<Item = f64> {
    joint
        .value
        .into_iter()
        .chain(joint.at.into_iter().flatten())
        .chain(joint.axes.into_iter().flatten().flatten())
}

fn finite_ok(part: &str, values: impl IntoIterator<Item = f64>) -> Result<(), LayoutFail> {
    if values.into_iter().all(f64::is_finite) {
        Ok(())
    } else {
        Err(LayoutFail::Place {
            message: format!("`{part}` has no finite position"),
            hint: "its place ran past what a length in mm can hold".into(),
        })
    }
}

/// A frame's axes, each rounded to 1e-9 so a quarter turn reads as whole numbers.
fn axes(frame: &Frame) -> [[f64; 3]; 3] {
    frame.axes().map(|axis| {
        axis.map(|v| {
            let r = (v * 1e9).round() / 1e9;
            if r == 0.0 { 0.0 } else { r }
        })
    })
}

// These tests read the mechanics keys, which only the preview gate opens.
#[cfg(all(test, feature = "preview"))]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use super::*;
    use crate::files::Files;

    /// The matrix's mounts and keepouts, and the DevKitC-1's keepouts, in each part's frame.
    const MATRIX: &str = r#""format": 13,
      "mounts": {
        "h1": { "at": [-66.0, -13.0, 4.14], "hole": 3.0 },
        "h2": { "at": [-66.0, 13.0, 4.14], "hole": 3.0 },
        "h3": { "at": [66.0, -13.0, 4.14], "hole": 3.0 },
        "h4": { "at": [66.0, 13.0, 4.14], "hole": 3.0 },
      },
      "keepouts": {
        "pcb": { "box": [[-69.0, -16.0, 2.54], [69.0, 16.0, 4.14]] },
        "leds": { "box": [[-64.0, -16.0, 4.14], [64.0, 16.0, 12.14]] },
        "hdr_in": { "box": [[64.77, -6.35, 1.14], [67.31, 6.35, 14.68]] },
        "hdr_out": { "box": [[-67.31, -6.35, 1.14], [-64.77, 6.35, 14.68]] },
        "back": { "box": [[-53.6, -2.9, 0.905], [52.8, 3.3, 2.54]] },
        "hdr_in_plug": { "box": [[64.77, -6.35, 6.68], [67.31, 6.35, 24.68]] },
        "hdr_out_plug": { "box": [[-67.31, -6.35, 6.68], [-64.77, 6.35, 24.68]] },
      },"#;
    const BOARD: &str = r#""format": 13,
      "keepouts": {
        "pcb": { "box": [[-12.7, -31.4325, 0.0], [12.7, 31.4325, 1.6]] },
        "top": { "box": [[-12.7, -31.4325, 1.6], [12.7, 31.4325, 4.4]] },
        "module": { "box": [[-9.45, 11.71, 1.6], [9.55, 37.7075, 4.7]] },
        "j1": { "box": [[-12.7, -24.7425, -6.4], [-10.16, 31.1375, 7.14]] },
        "j3": { "box": [[10.16, -24.7425, -6.4], [12.7, 31.1375, 7.14]] },
        "j1_plug": { "box": [[-12.7, -24.7425, -18.0], [-10.16, 31.1375, 0.0]] },
        "j3_plug": { "box": [[10.16, -24.7425, -18.0], [12.7, 31.1375, 0.0]] },
        "antenna": { "box": [[-9.45, 31.4325, -10.0], [9.55, 37.7075, 15.0]] },
      },"#;
    /// The clock case's layout, with the matrix and the DevKitC-1 both face down.
    const SCENE: &str = r#"{
      "format": 4,
      "parts": {
        "matrix": { "type": "max7219-matrix-4in1" },
        "board": {
          "type": "esp32s3-devkitc-1",
          "app": "build/clock.ino.bin",
          "partitions": "build/clock.ino.partitions.bin",
        },
        "usb": { "type": "usb-cable-micro-b" },
      },
      "layout": {
        "matrix": { "at": [0, 0, 27.0], "rotate": [180, 0, 0] },
        "board": { "at": [-37.5675, 0, 35.4], "rotate": [180, 0, 90] },
        "usb": { "mate": "board.j2" },
      },
      "nets": { "GND": "board.GND" },
    }"#;

    /// Where build123d's `Location` products put each mount's origin and each keepout's world
    /// box for the same layout and fields.
    const MOUNTS: [(&str, &str, [f64; 3]); 4] = [
        ("matrix", "h1", [-66.0, 13.0, 22.86]),
        ("matrix", "h2", [-66.0, -13.0, 22.86]),
        ("matrix", "h3", [66.0, 13.0, 22.86]),
        ("matrix", "h4", [66.0, -13.0, 22.86]),
    ];
    const KEEPOUTS: [(&str, &str, [[f64; 3]; 2]); 15] = [
        (
            "matrix",
            "pcb",
            [[-69.0, -16.0, 22.86], [69.0, 16.0, 24.46]],
        ),
        (
            "matrix",
            "leds",
            [[-64.0, -16.0, 14.86], [64.0, 16.0, 22.86]],
        ),
        (
            "matrix",
            "hdr_in",
            [[64.77, -6.35, 12.32], [67.31, 6.35, 25.86]],
        ),
        (
            "matrix",
            "hdr_out",
            [[-67.31, -6.35, 12.32], [-64.77, 6.35, 25.86]],
        ),
        (
            "matrix",
            "back",
            [[-53.6, -3.3, 24.46], [52.8, 2.9, 26.095]],
        ),
        (
            "matrix",
            "hdr_in_plug",
            [[64.77, -6.35, 2.32], [67.31, 6.35, 20.32]],
        ),
        (
            "matrix",
            "hdr_out_plug",
            [[-67.31, -6.35, 2.32], [-64.77, 6.35, 20.32]],
        ),
        ("board", "pcb", [[-69.0, -12.7, 33.8], [-6.135, 12.7, 35.4]]),
        ("board", "top", [[-69.0, -12.7, 31.0], [-6.135, 12.7, 33.8]]),
        (
            "board",
            "module",
            [[-25.8575, -9.45, 30.7], [0.14, 9.55, 33.8]],
        ),
        (
            "board",
            "j1",
            [[-62.31, -12.7, 28.26], [-6.43, -10.16, 41.8]],
        ),
        ("board", "j3", [[-62.31, 10.16, 28.26], [-6.43, 12.7, 41.8]]),
        (
            "board",
            "j1_plug",
            [[-62.31, -12.7, 35.4], [-6.43, -10.16, 53.4]],
        ),
        (
            "board",
            "j3_plug",
            [[-62.31, 10.16, 35.4], [-6.43, 12.7, 53.4]],
        ),
        (
            "board",
            "antenna",
            [[-6.135, -9.45, 20.4], [0.14, 9.55, 45.4]],
        ),
    ];

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the repo")
    }

    /// The catalog part `id` with its `format` line replaced by `fields`.
    fn with_fields(id: &str, fields: &str) -> (PathBuf, Arc<[u8]>) {
        let path = repo().join("parts").join(id).join("part.jsonc");
        let text = std::fs::read_to_string(&path).expect("the catalog part");
        assert_eq!(
            text.matches("\"format\": 7,").count(),
            1,
            "{id} is format 7"
        );
        let text = text.replacen("\"format\": 7,", fields, 1);
        (path, text.into_bytes().into())
    }

    #[test]
    fn the_layout_puts_mounts_and_keepouts_where_the_case_script_does() {
        let scene = repo().join("blocks/devkitc-wifi-ntp-clock/mechanics.jsonc");
        let files = Files::over_disk([
            (scene.clone(), SCENE.as_bytes().into()),
            with_fields("max7219-matrix-4in1", MATRIX),
            with_fields("esp32s3-devkitc-1", BOARD),
        ]);
        let layout = crate::layout(&files, &scene, &Pose::default()).expect("the scene reads");
        let near = |got: [f64; 3], want: [f64; 3]| (0..3).all(|k| (got[k] - want[k]).abs() < 0.01);
        for (part, mount, want) in MOUNTS {
            let got = &layout.parts[part].mounts[mount];
            assert!(near(got.at, want), "{part}.{mount} is at {:?}", got.at);
            assert_eq!(
                got.axes[2],
                [0.0, 0.0, -1.0],
                "{part}.{mount} faces the bed"
            );
            assert_eq!(got.hole, Some(3.0));
        }
        for (part, keepout, [lo, hi]) in KEEPOUTS {
            let got = &layout.parts[part].keepouts[keepout];
            let reach: [f64; 3] = [0, 1, 2].map(|i| {
                (0..3)
                    .map(|k| got.axes[k][i].abs() * got.half[k])
                    .sum::<f64>()
            });
            let min = [0, 1, 2].map(|i| got.centre[i] - reach[i]);
            let max = [0, 1, 2].map(|i| got.centre[i] + reach[i]);
            assert!(
                near(min, lo) && near(max, hi),
                "{part}.{keepout} runs from {min:?} to {max:?}"
            );
        }
        let usb = &layout.parts["usb"];
        assert!(usb.mounts.is_empty() && usb.keepouts.is_empty());
        assert_eq!(
            layout.parts["board"].axes,
            [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]]
        );
    }
}
