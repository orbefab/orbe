//! Tests of the scene build.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::path::Path;
use std::sync::Arc;

use orbe_scene::{
    Controls, Full, Hand, Instance, Joint, JointBy, Model as Bytes, MountedOn, PartData, PinWhy,
    Placement, Readings, View, Wire,
};
use serde_json::{Value, json};

use super::diffuse::{self, Led};
use super::glb::{self, Model};
use super::math::{Aabb, M4, V3};
use super::refs::{LeadAt, lead_ref, leads_of};
use super::wire::{routes, routes_within};
use super::{
    Built, BuiltLead, BuiltTurn, GlowDrive, Hang, LAYOUT_GAP_MM, WireEnd, build, four_bands,
};
use crate::live::{Channels, LiveParam};

/// A node of a test model, as its name, its place in the part frame and the size of the box it
/// draws there, both in mm.
type Shape<'a> = (&'a str, V3, V3);

/// A GLB as the catalog writes one, with a root that carries glTF's turn and, with `root_mesh`,
/// a mesh of its own, and under it one node per shape, each a box.
fn glb_of(shapes: &[Shape], root_mesh: bool) -> Vec<u8> {
    glb_turned(shapes, root_mesh, [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2])
}

/// As `glb_of`, with `turn` on the root.
fn glb_turned(shapes: &[Shape], root_mesh: bool, turn: [f64; 4]) -> Vec<u8> {
    let positions: Vec<u8> = [0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut root = json!({
        "rotation": turn,
        "children": (1..=shapes.len()).collect::<Vec<_>>(),
    });
    if root_mesh {
        root["mesh"] = json!(0);
    }
    let mut nodes = vec![root];
    let mut meshes = Vec::new();
    let mut accessors = Vec::new();
    for (k, (name, at, size)) in shapes.iter().enumerate() {
        // The root's children are in the part frame, in m.
        let m = |v: V3| v.map(|x| x / 1000.0);
        let half = m(size.map(|s| s / 2.0));
        nodes.push(json!({ "name": name, "translation": m(*at), "mesh": k }));
        meshes.push(json!({ "primitives": [{ "attributes": { "POSITION": k } }] }));
        accessors.push(json!({
            "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
            "min": half.map(|h| -h), "max": half,
        }));
    }
    let json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": [{ "buffer": 0, "byteLength": positions.len() }],
        "buffers": [{ "byteLength": positions.len() }],
    });
    glb_from(&json, &positions)
}

/// The bytes of a GLB of `json` and the data `positions`.
fn glb_from(json: &Value, positions: &[u8]) -> Vec<u8> {
    let mut text = json.to_string().into_bytes();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let length = 12 + 8 + text.len() + 8 + positions.len();
    let mut file = Vec::with_capacity(length);
    file.extend(b"glTF");
    file.extend(2u32.to_le_bytes());
    file.extend((length as u32).to_le_bytes());
    file.extend((text.len() as u32).to_le_bytes());
    file.extend(0x4e4f_534au32.to_le_bytes());
    file.extend(&text);
    file.extend((positions.len() as u32).to_le_bytes());
    file.extend(0x004e_4942u32.to_le_bytes());
    file.extend(positions);
    file
}

/// A GLB whose one node, `body`, draws a mesh with no bounds, so the build reads its three
/// positions, with `view` and `accessor` laid over its buffer view and accessor.
fn unbounded(view: Value, accessor: Value) -> Vec<u8> {
    let positions: Vec<u8> = [0f32, 0.0, 0.0, 0.001, 0.0, 0.0, 0.0, 0.002, 0.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let mut json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "rotation": [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2], "children": [1] },
            { "name": "body", "mesh": 0 },
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
        "bufferViews": [{ "buffer": 0, "byteLength": positions.len() }],
        "buffers": [{ "byteLength": positions.len() }],
    });
    for (over, with) in [("bufferViews", view), ("accessors", accessor)] {
        if let (Some(slot), Some(with)) = (json[over][0].as_object_mut(), with.as_object()) {
            slot.extend(with.clone());
        }
    }
    glb_from(&json, &positions)
}

/// A model of 1 mm boxes at the origin, one per name.
fn body(names: &[&str]) -> Vec<u8> {
    let shapes: Vec<Shape> = names.iter().map(|n| (*n, [0.0; 3], [1.0; 3])).collect();
    glb_of(&shapes, false)
}

fn part(model: &str) -> PartData {
    PartData {
        model: Some(model.into()),
        anchors: Vec::new(),
        leads: BTreeMap::new(),
        labels: BTreeMap::new(),
        view: json!({}),
        joints: BTreeMap::new(),
        controls: Controls::default(),
        readings: Readings::default(),
        tints: BTreeMap::new(),
        not_simulated: Vec::new(),
        strips: Vec::new(),
        fit: None,
        key_labels: BTreeMap::new(),
    }
}

fn turn(node: &str, axis: V3, range: f64, param: &str, min: f64, max: f64) -> Joint {
    Joint {
        node: node.into(),
        slide: None,
        turn: Some(axis),
        range,
        by: Some(JointBy {
            param: param.into(),
            min,
            max,
        }),
        continuous: false,
        spring: false,
        hand: None,
    }
}

fn continuous(joint: Joint) -> Joint {
    Joint {
        continuous: true,
        ..joint
    }
}

const AT: Placement = Placement {
    at: [0.0; 3],
    rotate: [0.0; 3],
};

fn at(at: V3, rotate: V3) -> Placement {
    Placement { at, rotate }
}

fn inst(name: &str, part: &str, params: Value) -> Instance {
    Instance {
        name: name.into(),
        part: part.into(),
        params: serde_json::from_value(params).expect("params are an object"),
        children: Vec::new(),
        not_simulated: None,
        placement: Some(AT),
        mount: None,
    }
}

fn placed(instance: Instance, placement: Placement) -> Instance {
    Instance {
        placement: Some(placement),
        ..instance
    }
}

fn mounted(instance: Instance, on: &str, joint: Option<&str>, frame: Placement) -> Instance {
    Instance {
        mount: Some(MountedOn {
            on: on.into(),
            joint: joint.map(String::from),
            frame,
        }),
        ..instance
    }
}

const BANDS: [&str; 4] = ["band1", "band2", "band3", "band4"];

/// The parts and models most tests draw.
fn parts() -> (BTreeMap<String, PartData>, BTreeMap<String, Vec<u8>>) {
    let mut resistor = part("resistor.glb");
    resistor.view =
        json!({ "recolour": [{ "nodes": BANDS, "by": "resistance", "rule": "iec60062-4-band" }] });
    let mut lamp = part("lamp.glb");
    lamp.view = json!({ "glow": [{ "node": "lens", "by": "brightness" }] });
    lamp.readings.brightness = Some(Full { full: 0.01 });
    let mut pixel = part("pixel.glb");
    pixel.view = json!({ "glow": [{ "node": "lens", "by": "color" }] });
    let mut oled = part("oled.glb");
    oled.view = json!({ "screen": [{ "node": "glass", "by": "screen" }] });
    let mut pot = part("pot.glb");
    pot.joints.insert(
        "knob".into(),
        turn("shaft", [0.0, 0.0, -1.0], 300.0, "position", 0.0, 1.0),
    );
    let parts = BTreeMap::from([
        ("resistor".to_string(), resistor),
        ("lamp".to_string(), lamp),
        ("pixel".to_string(), pixel),
        ("oled".to_string(), oled),
        ("board".to_string(), part("board.glb")),
        ("pot".to_string(), pot),
    ]);
    let models = BTreeMap::from([
        ("resistor.glb".to_string(), body(&BANDS)),
        ("lamp.glb".to_string(), body(&["body"])),
        ("pixel.glb".to_string(), body(&["body", "lens"])),
        ("oled.glb".to_string(), body(&["pcb", "glass"])),
        ("board.glb".to_string(), body(&["pcb"])),
        ("pot.glb".to_string(), body(&["shaft"])),
    ]);
    (parts, models)
}

/// A scene of `instances` and what it draws them with.
struct Scene {
    view: View,
    channels: Channels,
    params: Vec<LiveParam>,
}

impl Scene {
    fn new(instances: Vec<Instance>) -> Scene {
        let (parts, models) = parts();
        Scene {
            view: View {
                scene_hash: "test".into(),
                circuit_hash: None,
                instances,
                parts,
                wires: Vec::new(),
                not_simulated: Vec::new(),
                models: models
                    .into_iter()
                    .map(|(url, bytes)| (url, Bytes(Arc::from(bytes))))
                    .collect(),
            },
            channels: Channels::default(),
            params: Vec::new(),
        }
    }

    fn part(mut self, id: &str, part: PartData) -> Scene {
        self.view.parts.insert(id.into(), part);
        self
    }

    fn model(mut self, url: &str, bytes: Vec<u8>) -> Scene {
        self.view.models.insert(url.into(), Bytes(Arc::from(bytes)));
        self
    }

    fn param(mut self, r#ref: &str, start: f64, step: Option<f64>) -> Scene {
        self.params.push(LiveParam {
            r#ref: r#ref.into(),
            inner: vec![],
            unit: "1".into(),
            is_bool: false,
            min: None,
            max: None,
            above: None,
            below: None,
            step,
            start,
        });
        self
    }

    fn build(&self) -> Built {
        build(&self.view, &self.channels, &self.params)
    }

    /// The model each part draws, read as the build reads it.
    fn models(&self) -> BTreeMap<String, Model> {
        self.view
            .models
            .iter()
            .map(|(url, bytes)| (url.clone(), glb::read(url, &bytes.0).expect("it reads")))
            .collect()
    }
}

fn index(built: &Built, path: &str) -> usize {
    built
        .instances
        .iter()
        .position(|i| i.path == path)
        .unwrap_or_else(|| panic!("no instance {path}"))
}

fn colour(built: &Built, path: &str, node: &str) -> Option<String> {
    let instance = &built.instances[index(built, path)];
    instance
        .colours
        .iter()
        .find(|c| c.node == node)
        .map(|c| c.colour.clone())
}

fn degrees(radians: f64) -> f64 {
    radians * 180.0 / PI
}

fn close(got: V3, want: V3, within: f64) {
    for k in 0..3 {
        assert!(
            (got[k] - want[k]).abs() < within,
            "{got:?} is not {want:?} within {within}"
        );
    }
}

fn translation(at: V3) -> M4 {
    M4::compose(at, [0.0, 0.0, 0.0, 1.0], [1.0; 3])
}

/// The frame of instance `k` in the scene's part frame as a viewer poses it, with each turn
/// of `angles`, by its index in `built.turns`, turned by that many radians.
fn posed(built: &Built, scene: &Scene, k: usize, angles: &BTreeMap<usize, f64>) -> M4 {
    let instance = &built.instances[k];
    let own = M4(instance.matrix);
    let Some(Hang { instance: on, node }) = &instance.on else {
        return own;
    };
    let above = posed(built, scene, *on, angles);
    let Some(node) = node else {
        return above.mul(&own);
    };
    let holder = &built.instances[*on];
    let url = scene.view.parts[&holder.part]
        .model
        .clone()
        .expect("it has a model");
    let models = scene.models();
    let found = models[&url].node(node).expect("the node is there");
    let local = found.parent.invert().mul(&found.frame);
    let mut node_local = local;
    for (t, angle) in angles {
        let BuiltTurn {
            instance,
            node: name,
            axis,
            ..
        } = &built.turns[*t];
        if instance != on || name != node {
            continue;
        }
        let (s, c) = (libm::sin(angle / 2.0), libm::cos(angle / 2.0));
        let turned = M4::compose(
            [0.0; 3],
            [axis[0] * s, axis[1] * s, axis[2] * s, c],
            [1.0; 3],
        );
        let p = [node_local.0[12], node_local.0[13], node_local.0[14]];
        node_local = translation(p)
            .mul(&turned)
            .mul(&translation(p.map(|v| -v)))
            .mul(&node_local);
    }
    above.mul(&found.parent).mul(&node_local).mul(&own)
}

#[test]
fn a_resistor_drawn_with_no_resistance_is_an_error_on_that_part() {
    let built = Scene::new(vec![inst("r1", "resistor", json!({}))]).build();
    assert_eq!(built.errors, ["@r1: param \"resistance\" is not a number"]);
    assert_eq!(
        built.instances[0].error.as_deref(),
        Some("param \"resistance\" is not a number")
    );
}

#[test]
fn a_resistance_with_no_4_band_code_keeps_the_model_s_band_colours_and_warns_once() {
    let built = Scene::new(vec![
        inst("shunt", "resistor", json!({ "resistance": 0.01 })),
        inst("r1", "resistor", json!({ "resistance": 220 })),
    ])
    .build();
    assert!(built.errors.is_empty());
    assert!(built.instances[0].colours.is_empty());
    assert_eq!(colour(&built, "r1", "band1").as_deref(), Some("#d12b2b"));
    assert_eq!(
        built.warnings,
        ["@shunt: no 4-band code for 0.01 ohm, so its bands keep the model's colours"]
    );
}

#[test]
fn one_part_the_viewer_cannot_draw_is_an_error_on_that_part_and_the_rest_still_draws() {
    let mut scene = Scene::new(vec![
        inst("led1", "lamp", json!({})),
        inst("nano", "board", json!({})),
    ]);
    scene.channels.leds = vec!["@led1".into()];
    let built = scene.build();
    assert_eq!(built.errors, ["@led1: lamp: the GLB has no node \"lens\""]);
    assert_eq!(
        built.instances[0].error.as_deref(),
        Some("lamp: the GLB has no node \"lens\"")
    );
    assert!(built.instances[0].glows.is_empty());
    assert_eq!(built.instances[1].error, None);
    // Each still has its box.
    assert_eq!(built.boxes.len(), 2);
}

#[test]
fn a_model_that_does_not_read_is_an_error_on_each_instance_that_uses_it() {
    let built = Scene::new(vec![
        inst("nano", "board", json!({})),
        inst("r1", "resistor", json!({ "resistance": 220 })),
    ])
    .model("board.glb", body(&["pcb"])[..20].to_vec())
    .build();
    assert_eq!(built.errors, ["@nano: board.glb: the GLB ends in its JSON"]);
    assert_eq!(colour(&built, "r1", "band1").as_deref(), Some("#d12b2b"));
}

#[test]
fn a_child_with_no_placement_is_an_error_that_names_its_ref() {
    let mut loose = inst("r_l", "resistor", json!({ "resistance": 1000 }));
    loose.placement = None;
    let mut nano = inst("nano", "board", json!({}));
    nano.children.push(loose);
    let built = Scene::new(vec![nano]).build();
    assert_eq!(
        built.errors,
        ["@nano.r_l: the scene message gives this child no placement"]
    );
    let paths: Vec<&str> = built.instances.iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, ["nano"]);
}

#[test]
fn an_addressable_led_s_lens_glows_by_its_channel_on_the_scene_s_pixels() {
    let mut scene = Scene::new(vec![
        inst("pixel0", "pixel", json!({})),
        inst("pixel1", "pixel", json!({})),
    ]);
    scene.channels.pixels = vec!["@pixel1".into(), "@pixel0".into()];
    let built = scene.build();
    assert!(built.errors.is_empty());
    let glows: Vec<(&str, &GlowDrive)> = built
        .instances
        .iter()
        .flat_map(|i| i.glows.iter().map(|g| (g.node.as_str(), &g.by)))
        .collect();
    assert_eq!(
        glows,
        [
            ("lens", &GlowDrive::Pixel { channel: 1 }),
            ("lens", &GlowDrive::Pixel { channel: 0 })
        ]
    );
}

#[test]
fn an_addressable_led_the_scene_sends_no_colour_for_does_not_glow() {
    let built = Scene::new(vec![inst("pixel0", "pixel", json!({}))]).build();
    assert!(built.errors.is_empty());
    assert!(built.instances[0].glows.is_empty());
}

/// A GLB whose one node, `shade`, is a flat square of side `side` mm at height `z`.
fn sheet(side: f32, z: f32) -> Vec<u8> {
    let (half, z) = (side / 2000.0, z / 1000.0);
    let corners = [[-half, -half], [half, -half], [half, half], [-half, half]];
    let positions: Vec<u8> = [0, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|&k: &usize| [corners[k][0], corners[k][1], z])
        .flat_map(f32::to_le_bytes)
        .collect();
    let json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "rotation": [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2], "children": [1] },
            { "name": "shade", "mesh": 0 },
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 6, "type": "VEC3",
            "min": [-half, -half, z], "max": [half, half, z] }],
        "bufferViews": [{ "buffer": 0, "byteLength": positions.len() }],
        "buffers": [{ "byteLength": positions.len() }],
    });
    glb_from(&json, &positions)
}

#[test]
fn a_milky_cover_takes_the_leds_of_another_part_that_shine_into_it_and_none_beside_it() {
    let mut cover = part("cover.glb");
    cover.view = json!({ "diffuse": [{ "node": "shade", "spread": 3.0 }] });
    let far = [200.0, 0.0, 0.0];
    let mut scene = Scene::new(vec![
        placed(inst("under", "pixel", json!({})), at(far, [0.0; 3])),
        placed(
            inst("beside", "pixel", json!({})),
            at([218.0, 0.0, 0.0], [0.0; 3]),
        ),
        placed(inst("away", "pixel", json!({})), at(far, [180.0, 0.0, 0.0])),
        // A cover turned about its own z still sees the LED under its middle at its own origin.
        placed(inst("cover", "cover", json!({})), at(far, [0.0, 0.0, 90.0])),
    ])
    .part("cover", cover)
    .model("cover.glb", sheet(30.0, 4.0));
    scene.channels.pixels = vec!["@under".into(), "@beside".into(), "@away".into()];
    let built = scene.build();
    assert_eq!(built.errors, Vec::<String>::new());
    let [body] = &built.diffuse[..] else {
        panic!("{:?}", built.diffuse);
    };
    assert_eq!((body.instance, body.node.as_str()), (3, "shade"));
    let [lamp] = &body.lamps[..] else {
        panic!("{:?}", body.lamps);
    };
    assert_eq!((lamp.instance, lamp.node.as_str()), (0, "lens"));
    // Half of the light goes over 45 degrees off the way the LED faces, so lands 1.4 times as far.
    close(lamp.at, [0.0, 0.0, 5.5], 0.4);
    close(lamp.way, [0.0, 0.0, 1.0], 0.1);
    assert!((lamp.reach - 6.3).abs() < 0.4, "{}", lamp.reach);
}

#[test]
fn an_led_against_a_tall_milky_wall_is_beside_it_until_it_faces_it() {
    let (near, tall) = (0.1, 1e4);
    let wall = [
        [near, -tall, -tall],
        [near, tall, -tall],
        [near, tall, tall],
        [near, -tall, tall],
    ];
    let wall = [[wall[0], wall[1], wall[2]], [wall[0], wall[2], wall[3]]];
    let led = |axes| Led {
        instance: 0,
        node: "lens".into(),
        at: [0.0; 3],
        axes,
    };
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let taken = |axes| diffuse::body(1, "wall".into(), 2.0, &wall, [led(axes)].into_iter());
    assert_eq!(taken([x, y, z]), None);
    assert!(taken([y, z, x]).is_some());
}

#[test]
fn an_led_glows_by_its_current_with_its_full_brightness() {
    let mut scene = Scene::new(vec![inst("led1", "lamp", json!({}))])
        .model("lamp.glb", body(&["body", "lens"]));
    scene.channels.leds = vec!["@other".into(), "@led1".into()];
    let built = scene.build();
    assert!(built.errors.is_empty());
    assert_eq!(
        built.instances[0].glows[0].by,
        GlowDrive::Current {
            full: 0.01,
            channel: 1
        }
    );
}

#[test]
fn a_screen_s_glass_shows_its_channel_and_takes_touches_when_the_channel_names_a_controller() {
    let mut scene = Scene::new(vec![inst("oled", "oled", json!({}))]);
    assert!(scene.build().instances[0].screens.is_empty());
    scene.channels.screens = vec!["@oled".into()];
    let built = scene.build();
    assert!(built.errors.is_empty());
    let screen = &built.instances[0].screens[0];
    assert_eq!((screen.node.as_str(), screen.channel), ("glass", 0));
    assert_eq!(screen.touch, None);
    scene.channels.touch = vec![Some("@tp".into())];
    assert_eq!(
        scene.build().instances[0].screens[0].touch.as_deref(),
        Some("@tp")
    );
    scene.channels.touch = vec![None];
    assert_eq!(scene.build().instances[0].screens[0].touch, None);
}

#[test]
fn an_instance_carries_its_not_simulated_reason_for_hover() {
    let mut r_tx = inst("r_tx", "resistor", json!({ "resistance": 1000 }));
    r_tx.not_simulated = Some("It feeds the TX LED.".into());
    let mut nano = inst("nano", "board", json!({}));
    nano.children.push(r_tx);
    let built = Scene::new(vec![nano]).build();
    assert_eq!(built.instances[1].path, "nano.r_tx");
    assert_eq!(
        built.instances[1].on,
        Some(Hang {
            instance: 0,
            node: None
        })
    );
    assert_eq!(
        built.instances[1].why.as_deref(),
        Some("It feeds the TX LED.")
    );
}

#[test]
fn a_lead_of_a_part_that_is_not_simulated_takes_a_reason_only_from_the_scene_s_pin_list() {
    let mut led = part("lamp.glb");
    led.anchors = vec![
        json!({ "lead": 1, "node": "body", "also": [], "at": [0, 0, 0], "axis": [0, 0, -1], "kind": "pad" }),
    ];
    led.leads.insert("a".into(), vec![1]);
    let mut instance = inst("led", "led", json!({}));
    instance.not_simulated = Some("No fit yet.".into());
    let mut scene = Scene::new(vec![instance]).part("led", led);
    let lead = |scene: &Scene| scene.build().instances[0].leads.clone();
    assert_eq!(
        lead(&scene),
        [BuiltLead {
            nodes: vec!["body".into()],
            r#ref: "@led.a".into(),
            why: None,
            at: None
        }]
    );
    scene.view.not_simulated = vec![PinWhy {
        r#ref: "@led.a".into(),
        why: "Its net reaches no simulated pin.".into(),
    }];
    assert_eq!(
        lead(&scene)[0].why.as_deref(),
        Some("Its net reaches no simulated pin.")
    );
}

#[test]
fn leads_that_share_a_node_carry_where_they_are_and_name_no_node() {
    let mut header = part("lamp.glb");
    let pin = |lead: u64, x: f64| json!({ "lead": lead, "node": "body", "also": ["glass"], "at": [x, 0, 0], "axis": [0, 0, -1], "kind": "leg" });
    header.anchors = vec![pin(1, -1.27), pin(2, 1.27)];
    header.leads.insert("a".into(), vec![1]);
    header.leads.insert("b".into(), vec![2]);
    let built = Scene::new(vec![inst("j1", "header", json!({}))])
        .part("header", header)
        .build();
    let found: Vec<_> = built.instances[0]
        .leads
        .iter()
        .map(|lead| (lead.r#ref.as_str(), lead.nodes.len(), lead.at))
        .collect();
    assert_eq!(
        found,
        [
            ("@j1.a", 0, Some([-1.27, 0.0, 0.0])),
            ("@j1.b", 0, Some([1.27, 0.0, 0.0]))
        ]
    );
}

#[test]
fn a_joint_by_a_param_turns_its_node_half_its_range_each_way_from_the_middle_from_the_live_channel()
{
    let built = Scene::new(vec![
        inst("pot1", "pot", json!({ "position": 0.5 })),
        inst("pot2", "pot", json!({ "position": 0.75 })),
    ])
    .param("@pot2.position", 0.75, None)
    .build();
    assert!(built.errors.is_empty());
    let [first, second] = &built.turns[..] else {
        panic!("two turns")
    };
    assert_eq!(
        [
            first.channel as f64,
            first.value,
            second.channel as f64,
            second.value
        ],
        [-1.0, 0.5, 0.0, 0.75]
    );
    let angle = |value: f64| degrees(value * second.per + second.zero).round();
    assert_eq!([angle(0.0), angle(0.5), angle(1.0)], [-150.0, 0.0, 150.0]);
    close(second.axis, [0.0, 0.0, -1.0], 1e-12);
    assert_eq!((second.instance, second.node.as_str()), (1, "shaft"));
    assert_eq!((first.dial, second.dial), (None, None));
}

#[test]
fn a_bounded_joint_whose_range_is_empty_does_not_turn() {
    let mut pot = part("pot.glb");
    pot.joints.insert(
        "knob".into(),
        turn("shaft", [0.0, 0.0, 1.0], 300.0, "position", 1.0, 1.0),
    );
    let built = Scene::new(vec![inst("pot1", "flat", json!({ "position": 1 }))])
        .part("flat", pot)
        .build();
    assert_eq!((built.turns[0].per, built.turns[0].zero), (0.0, 0.0));
}

#[test]
fn a_continuous_joint_turns_its_range_per_unit_from_where_the_model_draws_it() {
    let mut encoder = part("encoder.glb");
    encoder.joints.insert(
        "knob".into(),
        continuous(turn(
            "shaft",
            [0.0, 0.0, -1.0],
            18.0,
            "detents",
            -1000.0,
            1000.0,
        )),
    );
    let built = Scene::new(vec![inst("enc1", "encoder", json!({ "detents": 3 }))])
        .part("encoder", encoder)
        .model("encoder.glb", body(&["shaft"]))
        .param("@enc1.detents", 0.0, Some(1.0))
        .build();
    assert!(built.errors.is_empty());
    let turn = &built.turns[0];
    assert_eq!((turn.channel, turn.value, turn.zero), (0, 3.0, 0.0));
    assert!((degrees(turn.per) - 18.0).abs() < 1e-12);
}

#[test]
fn a_continuous_joint_on_a_live_param_counted_in_steps_is_a_dial_and_a_bounded_or_shown_one_is_not()
{
    let mut knob = part("knob.glb");
    knob.joints.insert(
        "ring".into(),
        continuous(turn("ring", [0.0, 0.0, -1.0], 18.0, "detents", 0.0, 0.0)),
    );
    knob.joints.insert(
        "shaft".into(),
        turn("shaft", [0.0, 0.0, -1.0], 300.0, "position", 0.0, 1.0),
    );
    let scene = Scene::new(vec![inst("knob", "knob", json!({ "position": 0.5 }))])
        .part("knob", knob)
        .model("knob.glb", body(&["ring", "shaft"]))
        .param("@knob.position", 0.5, None)
        .param("@knob.detents", 0.0, Some(1.0));
    let built = scene.build();
    assert!(built.errors.is_empty());
    let dials: Vec<(&str, i64, f64)> = built
        .turns
        .iter()
        .filter_map(|t| Some((t.node.as_str(), t.channel, t.dial?)))
        .collect();
    assert_eq!(dials, [("ring", 1, 18f64.to_radians())]);
    // A param that is a fraction of a step, or a toggle, turns with no drag.
    let mut halves = scene.param("@knob.detents", 0.0, Some(0.5));
    halves.params.remove(1);
    assert!(halves.build().turns.iter().all(|t| t.dial.is_none()));
    let mut toggle = halves;
    toggle.params[1].step = None;
    toggle.params[1].is_bool = true;
    assert!(toggle.build().turns.iter().all(|t| t.dial.is_none()));
}

#[test]
fn a_continuous_joint_by_a_shown_angle_starts_at_0_and_turns_by_the_frame_s_degrees() {
    let mut ec11 = part("ec11.glb");
    ec11.joints.insert(
        "shaft".into(),
        continuous(turn("shaft", [0.0, 0.0, -1.0], 1.0, "angle", 0.0, 180.0)),
    );
    let mut scene = Scene::new(vec![inst("enc1", "ec11", json!({}))])
        .part("ec11", ec11)
        .model("ec11.glb", body(&["shaft"]));
    scene.channels.horns = vec!["@enc1".into()];
    let built = scene.build();
    assert!(built.errors.is_empty());
    let turn = &built.turns[0];
    assert_eq!(
        (turn.horn, turn.channel, turn.value, turn.dial),
        (true, 0, 0.0, None)
    );
    assert!((degrees(turn.per) - 1.0).abs() < 1e-12);
}

/// An encoder in a module that hands its count on, so the page sets the module's param while the
/// shaft follows the encoder's own angle.
#[test]
fn an_encoder_s_shaft_is_a_dial_that_sets_the_module_s_count() {
    let mut ec11 = part("ec11.glb");
    let mut shaft = continuous(turn("shaft", [0.0, 0.0, -1.0], 1.0, "angle", 0.0, 180.0));
    shaft.hand = Some(Hand {
        param: "detents".into(),
        degrees: 12.0,
    });
    ec11.joints.insert("shaft".into(), shaft);
    let mut module = inst("enc", "module", json!({}));
    module.children = vec![inst("encoder", "ec11", json!({}))];
    let mut scene = Scene::new(vec![module])
        .part("module", part("module.glb"))
        .part("ec11", ec11)
        .model("module.glb", body(&["board"]))
        .model("ec11.glb", body(&["shaft"]))
        .param("@enc.detents", 0.0, Some(1.0));
    scene.params[0].inner = vec!["@enc.encoder.detents".into()];
    scene.channels.horns = vec!["@enc.encoder".into()];
    let built = scene.build();
    assert!(built.errors.is_empty(), "{:?}", built.errors);
    let turn = &built.turns[0];
    assert_eq!((turn.horn, turn.channel, turn.sets), (true, 0, Some(0)));
    assert!((degrees(turn.dial.unwrap()) - 12.0).abs() < 1e-12);
}

/// A joystick module whose joints turn its `sw` child's `cap`, and whose switch draws `nodes`.
fn joystick(nodes: &[&str]) -> Scene {
    let mut stick = part("module.glb");
    stick.joints.insert(
        "tilt_x".into(),
        turn("sw/cap", [0.0, 1.0, 0.0], 60.0, "x.position", 0.0, 1.0),
    );
    stick.joints.insert(
        "tilt_y".into(),
        turn("sw/cap", [-1.0, 0.0, 0.0], 60.0, "y.position", 0.0, 1.0),
    );
    let mut joy = inst("joy", "stick", json!({}));
    joy.children = vec![
        inst("x", "pot", json!({ "position": 0.9 })),
        inst("y", "pot", json!({ "position": 0.5 })),
        placed(
            inst("sw", "switch", json!({})),
            at([2.0, 3.0, 4.0], [0.0, 0.0, 90.0]),
        ),
    ];
    Scene::new(vec![joy])
        .part("stick", stick)
        .part("switch", part("switch.glb"))
        .model("module.glb", body(&["pcb"]))
        .model("switch.glb", body(nodes))
        .param("@joy.x.position", 0.9, None)
        .param("@joy.y.position", 0.5, None)
}

#[test]
fn a_composite_part_s_joints_turn_a_child_s_node_by_its_children_s_params() {
    let built = joystick(&["cap"]).build();
    assert!(built.errors.is_empty());
    let sw = index(&built, "joy.sw");
    let cap: Vec<(usize, usize, i64, f64)> = built
        .turns
        .iter()
        .filter(|t| t.node == "cap")
        .map(|t| (t.owner, t.instance, t.channel, t.value))
        .collect();
    assert_eq!(cap, [(0, sw, 0, 0.9), (0, sw, 1, 0.5)]);
    // The axes are the module's, seen from the cap's parent in the switch turned 90 degrees.
    let axes: Vec<V3> = built
        .turns
        .iter()
        .filter(|t| t.node == "cap")
        .map(|t| t.axis)
        .collect();
    close(axes[0], [1.0, 0.0, 0.0], 1e-12);
    close(axes[1], [0.0, 1.0, 0.0], 1e-12);
}

#[test]
fn a_composite_part_s_joint_on_a_child_s_node_the_child_lacks_is_an_error_on_the_part() {
    let built = joystick(&["lid"]).build();
    assert_eq!(
        built.errors,
        [
            "@joy: the child joy.sw drew no node \"cap\" to turn",
            "@joy: the child joy.sw drew no node \"cap\" to turn"
        ]
    );
}

#[test]
fn a_press_slides_its_node_by_the_joint_s_range_while_its_switch_is_closed() {
    let mut button = part("button.glb");
    button.joints.insert(
        "press".into(),
        Joint {
            node: "plunger".into(),
            slide: Some([0.0, 0.0, -1.0]),
            turn: None,
            range: 0.5,
            by: None,
            continuous: false,
            spring: false,
            hand: None,
        },
    );
    button.controls.press = Some(orbe_scene::Press {
        joint: "press".into(),
    });
    let mut scene = Scene::new(vec![
        inst("btn", "button", json!({})),
        inst("other", "button", json!({})),
    ])
    .part("button", button)
    .model("button.glb", body(&["plunger"]));
    scene.channels.switches = vec!["@btn".into()];
    let built = scene.build();
    assert!(built.errors.is_empty());
    assert_eq!(built.slides.len(), 1);
    let slide = &built.slides[0];
    assert_eq!(
        (slide.instance, slide.node.as_str(), slide.channel),
        (0, "plunger", 0)
    );
    // In the body's frame, which is in m.
    close(slide.delta, [0.0, 0.0, -0.0005], 1e-12);
    assert!(built.instances[0].pressable);
}

#[test]
fn a_joint_that_slides_by_a_param_carries_its_whole_way_and_the_live_channel() {
    let slid = |min: f64, max: f64| {
        let mut switch = part("button.glb");
        switch.joints.insert(
            "knob".into(),
            Joint {
                slide: Some([1.0, 0.0, 0.0]),
                turn: None,
                ..turn("plunger", [0.0; 3], 2.0, "position", min, max)
            },
        );
        Scene::new(vec![
            inst("sw1", "sw", json!({ "position": 1 })),
            inst("sw2", "sw", json!({ "position": 3 })),
        ])
        .part("sw", switch)
        .model("button.glb", body(&["plunger"]))
        .param("@sw2.position", 3.0, None)
        .build()
    };
    let built = slid(1.0, 3.0);
    assert!(built.errors.is_empty(), "{:?}", built.errors);
    assert!(built.turns.is_empty() && built.slides.is_empty());
    let at: Vec<_> = (built.sliders.iter())
        .map(|s| {
            (
                s.instance,
                s.node.as_str(),
                s.channel,
                s.value,
                s.min,
                s.max,
            )
        })
        .collect();
    assert_eq!(
        at,
        [
            (0, "plunger", -1, 1.0, 1.0, 3.0),
            (1, "plunger", 0, 3.0, 1.0, 3.0)
        ]
    );
    // In the body's frame, which is in m.
    close(built.sliders[1].delta, [0.002, 0.0, 0.0], 1e-12);
    assert!(slid(1.0, 1.0).sliders.is_empty());
}

#[test]
fn a_press_on_a_joint_that_does_not_slide_is_an_error_on_that_part() {
    let mut pot = part("pot.glb");
    pot.joints.insert(
        "knob".into(),
        turn("shaft", [0.0, 0.0, -1.0], 300.0, "position", 0.0, 1.0),
    );
    pot.controls.press = Some(orbe_scene::Press {
        joint: "knob".into(),
    });
    let mut scene = Scene::new(vec![inst("p", "push", json!({}))]).part("push", pot);
    scene.channels.switches = vec!["@p".into()];
    let built = scene.build();
    assert_eq!(
        built.errors,
        ["@p: controls.press names joint \"knob\", which does not slide"]
    );
    assert!(!built.instances[0].pressable);
}

#[test]
fn a_tint_colours_its_node_by_the_param_s_value() {
    let mut led = part("lamp.glb");
    led.view = json!({ "tint": [{ "node": "body", "by": "color" }] });
    led.tints.insert(
        "color".into(),
        BTreeMap::from([("red".to_string(), "#ff0000".to_string())]),
    );
    let built = Scene::new(vec![
        inst("a", "led", json!({ "color": "red" })),
        inst("b", "led", json!({ "color": "blue" })),
    ])
    .part("led", led)
    .build();
    assert_eq!(colour(&built, "a", "body").as_deref(), Some("#ff0000"));
    assert_eq!(colour(&built, "b", "body"), None);
}

/// A flat link, 8 mm wide and 3 mm thick, from its pivot along +Y, as the scene's test arm and
/// link are drawn.
fn link(length: f64) -> Vec<u8> {
    glb_of(
        &[("bar", [0.0, length / 2.0, 1.5], [8.0, length + 8.0, 3.0])],
        false,
    )
}

const MECHANICS: &str = "../scene/tests/fixtures/mechanics/parts";

fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(MECHANICS)
            .join(path),
    )
    .expect("the fixture is there")
}

#[test]
fn an_arm_on_a_servo_s_horn_and_a_link_on_the_arm_s_tip_follow_the_horn_to_orbe_s_tip() {
    let mut servo = part("servo.glb");
    servo.joints.insert(
        "horn".into(),
        turn("horn", [0.0, 0.0, -1.0], 180.0, "angle", 0.0, 180.0),
    );
    // The scene of packages/scene/tests/fixtures/mechanics/chain.jsonc as orbe sends it.
    let mut scene = Scene::new(vec![
        placed(
            inst("servo", "test-servo", json!({})),
            at([-26.67, 86.0, 0.0], [0.0, 0.0, 30.0]),
        ),
        mounted(
            placed(
                inst("arm", "test-arm", json!({})),
                at([-26.67, 86.0, 31.0], [0.0, 0.0, 30.0]),
            ),
            "servo",
            Some("horn"),
            at([0.0, 0.0, 31.0], [0.0; 3]),
        ),
        mounted(
            placed(
                inst("link", "test-link", json!({})),
                at([-56.67, 137.961524, 34.0], [0.0, 0.0, -15.0]),
            ),
            "arm",
            None,
            at([0.0, 60.0, 3.0], [0.0, 0.0, -45.0]),
        ),
    ])
    .part("test-servo", servo)
    .part("test-arm", part("arm.glb"))
    .part("test-link", part("link.glb"))
    .model("servo.glb", fixture("test-servo/test-servo.glb"))
    .model("arm.glb", link(60.0))
    .model("link.glb", link(40.0));
    scene.channels.horns = vec!["@servo".into()];
    let built = scene.build();
    assert!(built.errors.is_empty(), "{:?}", built.errors);
    assert_eq!(
        built.instances[1].on,
        Some(Hang {
            instance: 0,
            node: Some("horn".into())
        })
    );
    assert_eq!(
        built.instances[2].on,
        Some(Hang {
            instance: 1,
            node: None
        })
    );
    let turn = &built.turns[0];
    assert_eq!((turn.horn, turn.channel, turn.value), (true, 0, 90.0));
    // The link's tip, 1.5 mm into its 3 mm thickness, as mount.rs's chain tests place it.
    let rust: [(f64, V3); 6] = [
        (0.0, [-117.26855727862905, 66.35276180410084, 35.5]),
        (6.157, [-118.85319056470155, 76.18307955582046, 35.5]),
        (62.715, [-85.66314267318712, 157.51168902519655, 35.5]),
        (90.0, [-46.31723819589917, 176.59855727862904, 35.5]),
        (173.178, [60.95331514346139, 116.269905731024, 35.5]),
        (180.0, [63.92855727862905, 105.64723819589918, 35.5]),
    ];
    for (deg, want) in rust {
        let angles = BTreeMap::from([(0, deg * turn.per + turn.zero)]);
        let tip = posed(&built, &scene, 2, &angles).point([0.0, 40.0, 1.5]);
        close(tip, want, 1e-9);
    }
    // At rest the horn is at 90 degrees, where the session placed each part.
    let rest = BTreeMap::from([(0, turn.value * turn.per + turn.zero)]);
    close(
        posed(&built, &scene, 2, &rest).point([0.0; 3]),
        [-56.67, 137.961524, 34.0],
        1e-5,
    );
}

#[test]
fn a_part_on_a_mount_hangs_under_the_part_it_sits_on_and_moves_with_it() {
    let scene = Scene::new(vec![
        placed(
            inst("base", "board", json!({})),
            at([10.0, 0.0, 0.0], [0.0; 3]),
        ),
        mounted(
            placed(
                inst("top", "board", json!({})),
                at([11.0, 2.0, 3.0], [0.0, 0.0, 90.0]),
            ),
            "base",
            None,
            at([1.0, 2.0, 3.0], [0.0, 0.0, 90.0]),
        ),
    ]);
    let mut built = scene.build();
    assert!(built.errors.is_empty());
    assert_eq!(
        built.instances[1].on,
        Some(Hang {
            instance: 0,
            node: None
        })
    );
    let none = BTreeMap::new();
    close(
        posed(&built, &scene, 1, &none).point([1.0, 0.0, 0.0]),
        [11.0, 3.0, 3.0],
        1e-9,
    );
    built.instances[0].matrix = translation([20.0, 0.0, 0.0]).0;
    close(
        posed(&built, &scene, 1, &none).point([0.0; 3]),
        [21.0, 2.0, 3.0],
        1e-9,
    );
    // A part hung on another keeps a box of its own.
    assert_eq!(built.boxes.len(), 2);
}

#[test]
fn a_mount_the_build_cannot_hang_is_an_error_on_that_part_which_stays_where_it_was_placed() {
    let here = at([5.0, 0.0, 0.0], [0.0; 3]);
    let built = Scene::new(vec![
        mounted(inst("a", "board", json!({})), "b", None, AT),
        mounted(inst("b", "board", json!({})), "a", None, AT),
        mounted(
            placed(inst("c", "board", json!({})), here),
            "nope",
            None,
            AT,
        ),
        mounted(
            placed(inst("d", "pot", json!({})), here),
            "a",
            Some("knob"),
            AT,
        ),
        mounted(
            placed(inst("e", "pot", json!({})), here),
            "d",
            Some("shaft"),
            AT,
        ),
    ])
    .build();
    assert_eq!(
        built.errors,
        [
            "@b: it sits on @a, which sits on it",
            "@c: the scene has no part @nope to mount it on",
            "@d: @a has no joint \"knob\"",
            "@e: @d has no joint \"shaft\""
        ]
    );
    assert_eq!(built.instances[2].on, None);
    assert_eq!(built.instances[2].matrix, translation([5.0, 0.0, 0.0]).0);
}

#[test]
fn a_mount_on_a_joint_whose_node_its_part_does_not_draw_is_an_error() {
    let mut pot = part("pot.glb");
    pot.joints.insert(
        "knob".into(),
        turn("missing", [0.0, 0.0, -1.0], 300.0, "position", 0.0, 1.0),
    );
    let built = Scene::new(vec![
        inst("p", "bare", json!({ "position": 0.5 })),
        mounted(inst("q", "board", json!({})), "p", Some("knob"), AT),
    ])
    .part("bare", pot)
    .build();
    assert_eq!(
        built.errors,
        [
            "@p: bare: the GLB has no node \"missing\"",
            "@q: @p drew no node \"missing\" for its joint \"knob\""
        ]
    );
}

#[test]
fn build123d_s_export_of_a_box_in_one_compound_reads_at_its_true_size_and_turn() {
    let model = glb::read("test-case.glb", &fixture("test-case/test-case.glb")).expect("it reads");
    let mut boxes = Vec::new();
    model.boxes(&M4::IDENTITY, &mut boxes);
    let mut area = Aabb::EMPTY;
    for each in &boxes {
        area.union(each);
    }
    // model.py's block, 40 x 30 x 20 mm from (5, -10, 0) in the part frame.
    close(area.min, [5.0, -10.0, 0.0], 1e-3);
    close(area.max, [45.0, 20.0, 20.0], 1e-3);
}

#[test]
fn a_glb_root_must_carry_only_the_turn() {
    let model = glb::read("ok.glb", &body(&["body"])).expect("it reads");
    assert!(model.node("body").is_some());
    let refused = glb::read(
        "root-mesh.glb",
        &glb_of(&[("body", [0.0; 3], [1.0; 3])], true),
    );
    assert_eq!(
        refused.err().as_deref(),
        Some(
            "root-mesh.glb: the GLB's root node has a mesh, and the viewer draws only the root's children"
        )
    );
    let flat = glb_turned(&[("body", [0.0; 3], [1.0; 3])], false, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        glb::read("flat.glb", &flat).err().as_deref(),
        Some("flat.glb: the GLB's root must carry exactly glTF's -90 degree turn about X")
    );
}

#[test]
fn a_glb_s_nodes_take_the_names_three_gives_them() {
    let shapes: [Shape; 7] = [
        ("a.b c", [0.0; 3], [1.0; 3]),
        ("lens", [0.0; 3], [1.0; 3]),
        ("lens", [0.0; 3], [1.0; 3]),
        // JavaScript's white space leaves out U+0085 and takes U+FEFF.
        ("a\u{85}b", [0.0; 3], [1.0; 3]),
        ("a\u{feff}b", [0.0; 3], [1.0; 3]),
        // three.js names these `constructor_NaN` and `toString_NaN`, since it looks a name up
        // with `in`, which finds them on every object. The build keeps the GLB's name.
        ("constructor", [0.0; 3], [1.0; 3]),
        ("toString", [0.0; 3], [1.0; 3]),
    ];
    let model = glb::read("names.glb", &glb_of(&shapes, false)).expect("it reads");
    let names: Vec<&str> = model
        .body
        .iter()
        .map(|&k| model.nodes[k].name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "ab_c",
            "lens",
            "lens_1",
            "a\u{85}b",
            "a_b",
            "constructor",
            "toString"
        ]
    );
}

#[test]
fn a_scene_named_like_a_node_takes_the_name_first_as_three_does() {
    let positions = [0u8; 36];
    let json = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "name": "body", "nodes": [0] }],
        "nodes": [
            { "rotation": [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2], "children": [1] },
            { "name": "body" },
        ],
    });
    let model = glb::read("scene.glb", &glb_from(&json, &positions)).expect("it reads");
    let names: Vec<&str> = model
        .body
        .iter()
        .map(|&k| model.nodes[k].name.as_str())
        .collect();
    assert_eq!(names, ["body_1"]);
    assert!(model.node("body").is_none());
}

#[test]
fn a_mesh_with_no_bounds_reads_its_box_from_its_positions() {
    let model = glb::read("plain.glb", &unbounded(json!({}), json!({}))).expect("it reads");
    let mut boxes = Vec::new();
    model.boxes(&M4::IDENTITY, &mut boxes);
    let [area] = &boxes[..] else {
        panic!("one box")
    };
    // The root's children are in the part frame, in m.
    close(area.min, [0.0; 3], 1e-6);
    close(area.max, [1.0, 2.0, 0.0], 1e-6);
}

#[test]
fn a_position_offset_that_overflows_is_an_error_in_the_build_not_a_panic() {
    let board = unbounded(
        json!({ "byteOffset": 100 }),
        json!({ "byteOffset": u64::MAX - 15 }),
    );
    let built = Scene::new(vec![inst("nano", "board", json!({}))])
        .model("board.glb", board)
        .build();
    assert_eq!(
        built.errors,
        ["@nano: board.glb: a mesh's positions run past the GLB's data"]
    );
}

#[test]
fn positions_closer_than_their_size_are_an_error_however_many_there_are() {
    for stride in [0, 4, 11] {
        let refused = glb::read(
            "stride.glb",
            &unbounded(
                json!({ "byteStride": stride }),
                json!({ "count": u64::MAX }),
            ),
        );
        assert_eq!(
            refused.err(),
            Some(format!(
                "stride.glb: a mesh's positions are {stride} bytes apart, and each takes 12"
            ))
        );
    }
    // A count past the data is refused before a position is read.
    for count in [4, 4_000_000_000, u64::MAX] {
        let refused = glb::read(
            "count.glb",
            &unbounded(json!({ "byteStride": 12 }), json!({ "count": count })),
        );
        assert_eq!(
            refused.err().as_deref(),
            Some("count.glb: a mesh's positions run past the GLB's data")
        );
    }
}

#[test]
fn a_chunk_length_near_the_largest_u32_is_an_error() {
    let file = unbounded(json!({}), json!({}));
    let json_length = u32::from_le_bytes([file[12], file[13], file[14], file[15]]) as usize;
    let bin_at = 20 + json_length;
    for length in [u32::MAX, u32::MAX - 7, u32::MAX - 19] {
        let mut long_json = file.clone();
        long_json[12..16].copy_from_slice(&length.to_le_bytes());
        assert_eq!(
            glb::read("json.glb", &long_json).err().as_deref(),
            Some("json.glb: the GLB ends in its JSON")
        );
        let mut long_data = file.clone();
        long_data[bin_at..bin_at + 4].copy_from_slice(&length.to_le_bytes());
        assert_eq!(
            glb::read("data.glb", &long_data).err().as_deref(),
            Some("data.glb: the GLB ends in its data")
        );
    }
}

#[test]
fn a_glb_nested_deeper_than_the_viewer_walks_is_an_error() {
    let chain = |levels: usize| {
        let mut nodes = vec![json!({
            "rotation": [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2],
            "children": [1],
        })];
        for k in 1..levels {
            let mut node = json!({ "name": format!("n{k}") });
            if k + 1 < levels {
                node["children"] = json!([k + 1]);
            }
            nodes.push(node);
        }
        let json =
            json!({ "asset": { "version": "2.0" }, "scenes": [{ "nodes": [0] }], "nodes": nodes });
        glb::read("deep.glb", &glb_from(&json, &[0; 4]))
    };
    assert!(chain(256).is_ok());
    assert_eq!(
        chain(257).err().as_deref(),
        Some("deep.glb: the GLB nests its nodes over 256 levels deep")
    );
    assert!(chain(100_000).is_err());
}

/// A GLB whose root has `nodes` children that each draw mesh 0, which has `primitives`
/// primitives. Primitive `k` spans from 0 to `k + 1` m on each axis.
fn shared_mesh(nodes: usize, primitives: usize) -> Vec<u8> {
    let json = json!({
        "asset": { "version": "2.0" },
        "scenes": [{ "nodes": [0] }],
        "nodes": std::iter::once(json!({
            "rotation": [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2],
            "children": (1..=nodes).collect::<Vec<_>>(),
        }))
        .chain((0..nodes).map(|_| json!({ "mesh": 0 })))
        .collect::<Vec<_>>(),
        "meshes": [{
            "primitives": (0..primitives)
                .map(|k| json!({ "attributes": { "POSITION": k } }))
                .collect::<Vec<_>>(),
        }],
        "accessors": (0..primitives)
            .map(|k| {
                let size = (k + 1) as f64;
                json!({
                    "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
                    "min": [0.0, 0.0, 0.0], "max": [size, size, size],
                })
            })
            .collect::<Vec<_>>(),
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "buffers": [{ "byteLength": 36 }],
    });
    glb_from(&json, &[0; 36])
}

#[test]
fn a_mesh_that_several_nodes_draw_gives_each_node_its_primitives_boxes() {
    let model = glb::read("shared.glb", &shared_mesh(3, 2)).expect("it reads");
    for &at in &model.body {
        let sizes: Vec<f64> = model.nodes[at]
            .children
            .iter()
            .map(|&k| {
                let [mesh] = &model.nodes[k].meshes[..] else {
                    panic!("one box")
                };
                mesh.max[0]
            })
            .collect();
        assert_eq!(sizes, [1.0, 2.0]);
    }
    let mut boxes = Vec::new();
    model.boxes(&M4::IDENTITY, &mut boxes);
    assert_eq!(boxes.len(), 6);
}

#[test]
fn a_small_glb_whose_nodes_share_a_large_mesh_is_an_error_before_it_is_built() {
    let file = shared_mesh(10_000, 10_000);
    assert!(file.len() < 2_000_000, "the GLB is {} bytes", file.len());
    // It is refused from the count of its nodes, before any is built. Built, it would hold
    // 100,000,000 meshes.
    assert_eq!(
        glb::read("shared.glb", &file).err().as_deref(),
        Some("shared.glb: the GLB draws over 100000 nodes and meshes")
    );
}

#[test]
fn primitives_that_share_a_long_run_of_positions_with_no_bounds_are_an_error() {
    let count = 20_000;
    let json = json!({
        "asset": { "version": "2.0" },
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "rotation": [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2], "children": [1] },
            { "name": "body", "mesh": 0 },
        ],
        "meshes": [{ "primitives": vec![json!({ "attributes": { "POSITION": 0 } }); 1_000] }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": count, "type": "VEC3" }],
        "bufferViews": [{ "buffer": 0, "byteLength": count * 12 }],
        "buffers": [{ "byteLength": count * 12 }],
    });
    // The reader stops once it has read 10,000,000 of the 20,000,000 positions.
    assert_eq!(
        glb::read("long.glb", &glb_from(&json, &vec![0; count * 12]))
            .err()
            .as_deref(),
        Some("long.glb: the GLB's meshes with no bounds hold over 10000000 positions")
    );
}

/// The next number of a small fixed sequence, so a test's bytes are the same on each run.
fn next(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

#[test]
fn truncated_or_random_bytes_are_an_error_never_a_panic() {
    let file = unbounded(json!({}), json!({}));
    for length in 0..file.len() {
        assert!(
            glb::read("cut.glb", &file[..length]).is_err(),
            "{length} bytes read"
        );
    }
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    for round in 0..4000 {
        let length = (next(&mut seed) % 300) as usize;
        let mut bytes: Vec<u8> = (0..length).map(|_| next(&mut seed) as u8).collect();
        // Half start as a GLB does, so the reader goes past its first check.
        if round % 2 == 0 && bytes.len() >= 4 {
            bytes[..4].copy_from_slice(b"glTF");
        }
        assert!(
            glb::read("noise.glb", &bytes).is_err(),
            "round {round} read"
        );
    }
    // A GLB with one byte changed may read or not, and never panics.
    for at in 0..file.len() {
        for byte in [0x00, 0x7f, 0xff] {
            let mut changed = file.clone();
            changed[at] = byte;
            let _ = glb::read("changed.glb", &changed);
        }
    }
}

#[test]
fn extreme_numbers_in_a_glb_s_json_are_read_without_a_panic() {
    let extremes = [
        json!(0),
        json!(1),
        json!(-1),
        json!(1.5),
        json!(u32::MAX),
        json!(u64::from(u32::MAX) + 1),
        json!(u64::MAX - 15),
        json!(u64::MAX),
        json!(i64::MIN),
        json!("12"),
        json!(null),
    ];
    for value in &extremes {
        for (view, accessor) in [
            (json!({ "byteOffset": value }), json!({})),
            (json!({ "byteStride": value }), json!({})),
            (json!({}), json!({ "byteOffset": value })),
            (json!({}), json!({ "count": value })),
            (json!({}), json!({ "bufferView": value })),
            (json!({ "byteStride": value }), json!({ "count": value })),
        ] {
            let _ = glb::read("extreme.glb", &unbounded(view, accessor));
        }
        let file = unbounded(json!({}), json!({}));
        let json_length = u32::from_le_bytes([file[12], file[13], file[14], file[15]]) as usize;
        let json: Value = serde_json::from_slice(&file[20..20 + json_length]).expect("json");
        let bin = &file[20 + json_length + 8..];
        for field in [
            &["scene"][..],
            &["scenes", "0", "nodes", "0"],
            &["nodes", "0", "children", "0"],
            &["nodes", "1", "mesh"],
            &["meshes", "0", "primitives", "0", "attributes", "POSITION"],
        ] {
            let mut changed = json.clone();
            let mut slot = &mut changed;
            for key in field {
                slot = match key.parse::<usize>() {
                    Ok(k) => &mut slot[k],
                    Err(_) => &mut slot[*key],
                };
            }
            *slot = value.clone();
            let _ = glb::read("extreme.glb", &glb_from(&changed, bin));
        }
    }
}

#[test]
fn a_part_s_box_is_in_the_viewer_s_world_where_its_z_is_up() {
    let knob = glb_of(
        &[
            ("base", [0.0, 0.0, 2.0], [6.0, 6.0, 4.0]),
            ("ring", [0.0, 0.0, 5.0], [4.0, 4.0, 2.0]),
        ],
        false,
    );
    let built = Scene::new(vec![placed(
        inst("knob", "knob", json!({})),
        at([1.0, 2.0, 0.0], [0.0; 3]),
    )])
    .part("knob", part("knob.glb"))
    .model("knob.glb", knob)
    .build();
    let [area] = &built.boxes[..] else {
        panic!("one box")
    };
    close(area.min, [-2.0, 0.0, -5.0], 1e-9);
    close(area.max, [4.0, 6.0, 1.0], 1e-9);
}

#[test]
fn lays_unplaced_parts_in_a_row_right_of_the_placed_ones_without_overlap() {
    let pieces = [
        ("wide", [0.0, 0.0, 0.0], [40.0, 18.0, 1.0]),
        ("a", [0.0, 1.0, 0.0], [10.0, 4.0, 1.0]),
        ("b", [0.0, 0.0, 0.0], [6.0, 6.0, 1.0]),
    ];
    let mut scene = Scene::new(vec![
        inst("wide", "wide", json!({})),
        inst("a", "a", json!({})),
        inst("b", "b", json!({})),
    ]);
    for (name, centre, size) in pieces {
        let url = format!("{name}.glb");
        scene = scene
            .part(name, part(&url))
            .model(&url, glb_of(&[("body", centre, size)], false));
    }
    scene.view.instances[1].placement = None;
    scene.view.instances[2].placement = None;
    let built = scene.build();
    let place = |k: usize| [built.instances[k].matrix[12], built.instances[k].matrix[13]];
    assert_eq!(place(1), [20.0 + LAYOUT_GAP_MM + 5.0, -1.0]);
    assert_eq!(
        place(2),
        [20.0 + LAYOUT_GAP_MM + 10.0 + LAYOUT_GAP_MM + 3.0, 0.0]
    );
    // With nothing placed, the row starts at the origin.
    scene.view.instances.remove(0);
    let built = scene.build();
    assert_eq!(
        [built.instances[0].matrix[12], built.instances[0].matrix[13]],
        [5.0, -1.0]
    );
}

/// Two pins 40 mm apart joined by a jumper, inside a 100 x 60 x 50 mm case drawn as `fit`
/// says, or with no case when `case` is false.
fn cased(case: bool, fit: Option<&'static str>) -> Built {
    let mut pin = part("pin.glb");
    pin.anchors = vec![
        json!({ "lead": 1, "node": "pin", "also": [], "at": [0, 0, 1], "axis": [0, 0, 1], "kind": "leg" }),
    ];
    pin.leads.insert("a".into(), vec![1]);
    let mut shell = part("case.glb");
    shell.fit = fit;
    let mut instances = vec![
        placed(inst("p1", "pin", json!({})), at([0.0, 0.0, 5.0], [0.0; 3])),
        placed(inst("p2", "pin", json!({})), at([40.0, 0.0, 5.0], [0.0; 3])),
    ];
    if case {
        instances.push(inst("case", "case", json!({})));
    }
    let mut scene = Scene::new(instances)
        .part("pin", pin)
        .part("case", shell)
        .model("pin.glb", body(&["pin"]))
        .model(
            "case.glb",
            glb_of(&[("shell", [20.0, 0.0, 25.0], [100.0, 60.0, 50.0])], false),
        );
    scene.view.wires = vec![Wire {
        ends: ["p1.a".into(), "p2.a".into()],
        kind: "jumper".into(),
        color: None,
    }];
    scene.build()
}

#[test]
fn a_printed_part_draws_see_through_and_a_jumper_inside_it_routes_as_if_it_were_not_there() {
    let open = cased(false, None);
    let solid = cased(true, None);
    let printed = cased(true, Some("mesh"));
    for built in [&open, &solid, &printed] {
        assert!(built.errors.is_empty(), "{:?}", built.errors);
    }
    assert_ne!(solid.wires[0].points, open.wires[0].points);
    assert_eq!(printed.wires[0].points, open.wires[0].points);
    assert_eq!(
        printed
            .instances
            .iter()
            .map(|i| i.printed)
            .collect::<Vec<_>>(),
        [false, false, true]
    );
    assert!(solid.instances.iter().all(|i| !i.printed));
    // The case still frames the camera.
    assert_eq!(printed.boxes.len(), open.boxes.len() + 1);
    assert_eq!(printed.wires[0].colour, orbe_scene::jumper_colour(0));
}

#[test]
fn a_wire_to_a_pin_no_lead_reaches_is_an_error() {
    let mut scene = Scene::new(vec![inst("nano", "board", json!({}))]);
    scene.view.wires = vec![Wire {
        ends: ["nano.D2".into(), "nano.D3".into()],
        kind: "jumper".into(),
        color: Some("#ff0000".into()),
    }];
    let built = scene.build();
    assert_eq!(
        built.errors,
        ["wire nano.D2 - nano.D3: \"nano.D2\" reaches no lead"]
    );
    assert!(built.wires.is_empty());
}

const BLACK: &str = "#161616";
const BROWN: &str = "#6b3a1f";
const RED: &str = "#d12b2b";
const ORANGE: &str = "#ff8a1e";
const YELLOW: &str = "#f2d21b";
const GREEN: &str = "#2f9e44";
const VIOLET: &str = "#7b3ff0";
const WHITE: &str = "#f4f4f4";
const GOLD: &str = "#d4af37";
const SILVER: &str = "#c0c0c0";

#[test]
fn four_bands_show_a_resistance_in_two_digits_and_a_multiplier() {
    for (ohms, bands) in [
        (220.0, [RED, RED, BROWN, GOLD]),
        (10_000.0, [BROWN, BLACK, ORANGE, GOLD]),
        (1000.0, [BROWN, BLACK, RED, GOLD]),
        (10.0, [BROWN, BLACK, BLACK, GOLD]),
        (4.7, [YELLOW, VIOLET, GOLD, GOLD]),
        (0.47, [YELLOW, VIOLET, SILVER, GOLD]),
        (1_000_000.0, [BROWN, BLACK, GREEN, GOLD]),
        (99e9, [WHITE, WHITE, WHITE, GOLD]),
    ] {
        assert_eq!(four_bands(ohms), Some(bands), "{ohms} ohm");
    }
}

#[test]
fn four_bands_round_to_two_significant_digits_carrying_into_the_multiplier() {
    assert_eq!(four_bands(4750.0), four_bands(4800.0));
    assert_eq!(four_bands(996.0), Some([BROWN, BLACK, RED, GOLD]));
}

#[test]
fn four_bands_have_no_code_outside_their_range() {
    for ohms in [0.0, -1.0, f64::NAN, f64::INFINITY, 0.01, 0.05, 1e12] {
        assert_eq!(four_bands(ohms), None, "{ohms} ohm");
    }
}

const UP: V3 = [0.0, 1.0, 0.0];
const DOWN: V3 = [0.0, -1.0, 0.0];

/// A wire's two ends, whose leads both point along `axis`.
fn between(from: V3, to: V3, axis: V3) -> [WireEnd; 2] {
    [from, to].map(|at| WireEnd { at, axis })
}

fn board_box() -> Aabb {
    Aabb {
        min: [-20.0, -8.0, -9.0],
        max: [20.0, 4.0, 9.0],
    }
}

/// The points of `wire` between its plugs, which its first and last point are inside.
fn open_part(wire: &[V3]) -> &[V3] {
    &wire[1..wire.len() - 1]
}

fn gap(a: V3, b: V3) -> f64 {
    (0..3)
        .map(|k| (a[k] - b[k]) * (a[k] - b[k]))
        .sum::<f64>()
        .sqrt()
}

/// How near two wires come, by points every 0.02 mm or so along each of their pieces.
fn nearest(a: &[V3], b: &[V3]) -> f64 {
    let fine = |wire: &[V3]| -> Vec<V3> {
        open_part(wire)
            .windows(2)
            .flat_map(|p| {
                let (from, to) = (p[0], p[1]);
                (0..20).map(move |k| {
                    let t = f64::from(k) / 20.0;
                    [0, 1, 2].map(|axis| from[axis] + (to[axis] - from[axis]) * t)
                })
            })
            .collect()
    };
    let (a, b) = (fine(a), fine(b));
    a.iter()
        .flat_map(|p| b.iter().map(|q| gap(*p, *q)))
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn a_wire_with_nothing_in_its_way_is_one_plain_arch() {
    let ends = between([-15.0, 0.0, 0.0], [15.0, 0.0, 0.0], UP);
    let wire = &routes(&[ends], &[])[0];
    let arch = open_part(wire);
    // It rises to its middle and falls again, in the plane of its two leads.
    let top = arch.len() / 2;
    assert!(arch[..top].windows(2).all(|p| p[0][1] < p[1][1]));
    assert!(arch[top..].windows(2).all(|p| p[0][1] > p[1][1]));
    assert!(arch.iter().all(|p| p[2].abs() < 1e-9));
}

#[test]
fn a_wire_goes_around_a_box_in_its_way() {
    for (low, high) in [
        ([-4.0, 0.0, -4.0], [4.0, 30.0, 4.0]),
        ([-4.0, 0.0, -30.0], [4.0, 20.0, 30.0]),
    ] {
        let block = Aabb {
            min: low,
            max: high,
        };
        let ends = between([-15.0, 0.0, 0.0], [15.0, 0.0, 0.0], UP);
        let inside = |wire: &[V3]| {
            wire.iter()
                .any(|p| (0..3).all(|k| block.min[k] < p[k] && p[k] < block.max[k]))
        };
        assert!(inside(&routes(&[ends], &[])[0]), "the box is in the way");
        assert!(!inside(&routes(&[ends], &[block])[0]));
    }
}

#[test]
fn no_two_wires_run_through_each_other() {
    // Four that cross at one place, and a row of plugs side by side to a row in reverse.
    let crossed = [0.0_f64, 0.7, 1.4, 2.1].map(|k| {
        let (x, z) = (15.0 * (1.0 - k), 15.0 * (1.0 - (1.4 - k).abs()));
        between([x, 0.0, z], [-x, 0.0, -z], UP)
    });
    let reversed: Vec<[WireEnd; 2]> = (0..4)
        .map(|k| {
            let x = 2.54 * f64::from(k);
            between([x, 0.0, 0.0], [7.62 - x, 0.0, 30.0], UP)
        })
        .collect();
    for ends in [&crossed[..], &reversed] {
        let wires = routes(ends, &[]);
        for (k, a) in wires.iter().enumerate() {
            for b in &wires[..k] {
                // A wire is 1 mm thick.
                assert!(nearest(a, b) > 1.0, "{}", nearest(a, b));
            }
        }
    }
}

#[test]
fn a_search_that_has_run_out_gives_each_wire_the_plain_arch() {
    let over = between([-30.0, 0.0, 0.0], [30.0, 0.0, 0.0], UP);
    let across = between([0.0, 0.0, -30.0], [0.0, 0.0, 30.0], UP);
    let alone = |ends| routes(&[ends], &[]).remove(0);
    assert_eq!(
        routes_within(&[over, across], &[board_box()], 0),
        [alone(over), alone(across)]
    );
}

#[test]
fn a_wire_between_two_downward_leads_hangs_below_every_box_it_passes_under() {
    let ends = between([-15.0, -8.0, 7.0], [15.0, -8.0, -7.0], DOWN);
    let points = &routes(&[ends], &[board_box()])[0];
    let under: Vec<&V3> = points.iter().filter(|p| p[0].abs() < 12.0).collect();
    assert!(!under.is_empty());
    for point in under {
        assert!(point[1] < board_box().min[1], "{point:?}");
    }
    assert!(points[0][1] < -8.0);
}

/// A board with two headers and a resistor, and a switch, as refs reach them.
fn wired() -> View {
    let mut scene = Scene::new(Vec::new());
    let mut board = part("board.glb");
    board.labels = BTreeMap::from([
        ("D13".to_string(), vec!["j2.1".to_string()]),
        (
            "GND".to_string(),
            vec!["j1.4".to_string(), "j2.14".to_string()],
        ),
    ]);
    let mut header = part("header.glb");
    header.leads = BTreeMap::from([
        ("1".to_string(), vec![1]),
        ("4".to_string(), vec![4]),
        ("14".to_string(), vec![14]),
    ]);
    let mut resistor = part("resistor.glb");
    resistor.leads = BTreeMap::from([("a".to_string(), vec![1]), ("b".to_string(), vec![2])]);
    let mut switch = part("switch.glb");
    switch.leads = BTreeMap::from([("a".to_string(), vec![1, 2]), ("b".to_string(), vec![3, 4])]);
    let mut nano = inst("nano", "board", json!({}));
    nano.children = vec![
        inst("j1", "header", json!({})),
        inst("j2", "header", json!({})),
        inst("r_l", "resistor", json!({})),
    ];
    scene.view.instances = vec![nano, inst("btn1", "switch", json!({}))];
    scene.view.parts = BTreeMap::from([
        ("board".to_string(), board),
        ("header".to_string(), header),
        ("resistor".to_string(), resistor),
        ("switch".to_string(), switch),
    ]);
    scene.view
}

fn lead(path: &[&str], lead: u64) -> LeadAt {
    LeadAt {
        path: path.iter().map(|s| s.to_string()).collect(),
        lead,
    }
}

#[test]
fn a_pin_ref_follows_a_label_to_the_child_pin_behind_it() {
    let view = wired();
    assert_eq!(leads_of(&view, "nano.D13"), [lead(&["nano", "j2"], 1)]);
    assert_eq!(leads_of(&view, "nano.r_l.b"), [lead(&["nano", "r_l"], 2)]);
}

#[test]
fn a_pin_ref_reaches_every_lead_of_a_label_on_two_pins_and_of_a_pin_on_two_legs() {
    let view = wired();
    assert_eq!(
        leads_of(&view, "nano.GND"),
        [lead(&["nano", "j1"], 4), lead(&["nano", "j2"], 14)]
    );
    assert_eq!(
        leads_of(&view, "@btn1.a"),
        [lead(&["btn1"], 1), lead(&["btn1"], 2)]
    );
}

#[test]
fn a_pin_ref_to_an_unknown_pin_or_instance_reaches_nothing() {
    let view = wired();
    assert!(leads_of(&view, "nano.D99").is_empty());
    assert!(leads_of(&view, "led9.anode").is_empty());
}

#[test]
fn a_lead_is_named_by_the_board_label_on_it_else_by_its_own_pin() {
    let view = wired();
    assert_eq!(
        lead_ref(&view, &lead(&["nano", "j2"], 1)).as_deref(),
        Some("@nano.D13")
    );
    assert_eq!(
        lead_ref(&view, &lead(&["nano", "j2"], 14)).as_deref(),
        Some("@nano.GND")
    );
    assert_eq!(
        lead_ref(&view, &lead(&["nano", "r_l"], 1)).as_deref(),
        Some("@nano.r_l.a")
    );
    assert_eq!(
        lead_ref(&view, &lead(&["btn1"], 4)).as_deref(),
        Some("@btn1.b")
    );
}
