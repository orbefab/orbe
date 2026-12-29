//! Where each part of a scene sits once a fresh session has run it for a while. Each servo's
//! horn, live param and switch poses the joints that follow it, as the viewer poses them.

use std::collections::BTreeMap;
use std::path::Path;

use orbe_scene::{Layout, LayoutError, Pose};

use crate::{Command, Duration, Files, Live, Reply, Step};

/// What [`layout_at`] refuses.
#[derive(Clone, Debug)]
pub enum LayoutAtError {
    /// The session did not open or run the scene, as its reply says.
    Run(Box<Reply>),
    Layout(LayoutError),
}

/// The layout of `scene` once a fresh session has run it for `at`. A joint `joints` names keeps
/// the value given there, by the joint's ref, such as `servo.horn`.
pub fn layout_at(
    files: Files,
    scene: &Path,
    at: Duration,
    joints: BTreeMap<String, f64>,
) -> Result<Layout, LayoutAtError> {
    let mut live = Live::new("layout", files.clone());
    for command in [
        Command::Open(scene.to_path_buf()),
        Command::Step(Step::For(at), false),
    ] {
        let reply = live.run(&command);
        if !reply.ok() {
            return Err(LayoutAtError::Run(Box::new(reply)));
        }
    }
    let (Some(message), Some(sample)) = (live.scene(), live.sample()) else {
        unreachable!("an open that succeeded leaves the scene open");
    };
    let names = |key: &str| -> Vec<String> {
        message["channels"][key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect()
    };
    let params = message["params"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|param| param["ref"].as_str().map(str::to_string));
    let pose = Pose {
        joints,
        horns: names("horns").into_iter().zip(sample.horns).collect(),
        params: params.zip(sample.params).collect(),
        switches: names("switches")
            .into_iter()
            .zip(sample.switches.iter().map(|&closed| closed == 1))
            .collect(),
    };
    orbe_scene::layout(&files, scene, &pose).map_err(LayoutAtError::Layout)
}
