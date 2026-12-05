//! Connectors mated with `mate`: a cable's plug placed on a socket's mate frame, facing it, and
//! each pin joined to the socket's pin of the same name, with each refusal.

mod common;

use std::fs;
use std::path::Path;

use orbe_scene::{Code, Diagnostic, Files, Lint, Netlist, Placement};
use serde_json::Value;

const SCENE_HEAD: &str = r#"  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "btn1": { "type": "tactile-switch-6mm" },
    "r2": { "type": "resistor-axial", "resistance": "10k" },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" },
"#;

const SCENE_WIRES: &str = r#"  "wires": [
    ["nano.D2", "btn1.a"],
    ["btn1.b", "nano.5V"],
    ["nano.D2", "r2.a"],
    ["r2.b", "nano.GND"],
    ["nano.D13", "r1.a"],
    ["r1.b", "led1.anode"],
    ["led1.cathode", "nano.GND"],
  ],
"#;

fn fixture(name: &str) -> String {
    fs::read_to_string(common::fixture("mate").join(name)).unwrap()
}

/// Writes `text` to every copy of part `id` in the project, the board's nested copy included.
fn replace_part(dir: &Path, id: &str, text: &str) {
    let mut stack = vec![dir.join("parts")];
    while let Some(folder) = stack.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if !path.is_dir() {
                continue;
            }
            if path.file_name().unwrap() == id {
                fs::write(path.join("part.jsonc"), text).unwrap();
            }
            stack.push(path.join("parts"));
        }
    }
}

fn add_part(dir: &Path, id: &str, text: &str) {
    fs::create_dir_all(dir.join("parts").join(id)).unwrap();
    fs::write(dir.join("parts").join(id).join("part.jsonc"), text).unwrap();
}

/// The Nano project with `parts` added to its scene and `layout` as its layout. With
/// `swap`, the board's USB socket is the fixture socket, which declares `mate` and holds no
/// supply, and the fixture cable is in `parts/test-usb-cable`.
fn project(format: u32, parts: &str, layout: &str, swap: bool) -> tempfile::TempDir {
    let dir = common::project("nano-button");
    if swap {
        replace_part(dir.path(), "usb-mini-b", &fixture("socket.jsonc"));
    }
    add_part(dir.path(), "test-usb-cable", &fixture("cable.jsonc"));
    let text = format!(
        "{{\n  \"format\": {format},\n{SCENE_HEAD}{parts}\n  }},\n{SCENE_WIRES}  \"layout\": {{ {layout} }},\n}}\n"
    );
    fs::write(dir.path().join("scene.jsonc"), text).unwrap();
    dir
}

fn read(dir: &Path) -> Netlist {
    orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc")).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn refused(dir: &Path) -> Vec<Diagnostic> {
    match orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc")) {
        Ok(_) => panic!("the scene checked"),
        Err(found) => found,
    }
}

/// The one finding a scene gives.
fn one(dir: &Path) -> Diagnostic {
    let mut found = refused(dir);
    assert_eq!(found.len(), 1, "{found:#?}");
    found.remove(0)
}

fn placed(netlist: &Netlist, name: &str) -> Placement {
    netlist
        .view
        .instances
        .iter()
        .find(|i| i.name == name)
        .and_then(|i| i.placement)
        .unwrap_or_else(|| panic!("`{name}` has no placement"))
}

fn rotation([rx, ry, rz]: [f64; 3]) -> [[f64; 3]; 3] {
    let (sx, cx) = libm::sincos(rx.to_radians());
    let (sy, cy) = libm::sincos(ry.to_radians());
    let (sz, cz) = libm::sincos(rz.to_radians());
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

fn apply(p: Placement, v: [f64; 3]) -> [f64; 3] {
    let m = rotation(p.rotate);
    [0, 1, 2].map(|r| p.at[r] + m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn axis(p: Placement, v: [f64; 3]) -> [f64; 3] {
    let m = rotation(p.rotate);
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn near(a: [f64; 3], b: [f64; 3]) {
    assert!(
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-6),
        "{a:?} against {b:?}"
    );
}

/// The fixture socket's mate frame in the Nano's frame: the socket sits at (-19.4, 0, 4.14),
/// its frame 4.6 mm further along -X and 2 mm up, with +Z out of the mouth along -X.
const SOCKET_AT: [f64; 3] = [-24.0, 0.0, 6.14];
const SOCKET_OUT: [f64; 3] = [-1.0, 0.0, 0.0];
const SOCKET_UP: [f64; 3] = [0.0, 1.0, 0.0];

/// The cable's frame sits on the socket's, its +Z into the mouth and its +Y along the
/// socket's, wherever the board is and however it turns.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_plug_sits_on_its_socket_facing_it() {
    for (at, rotate) in [
        ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ([10.0, 20.0, 3.0], [0.0, 0.0, 90.0]),
        ([-5.0, 7.5, 12.0], [30.0, -20.0, 135.0]),
    ] {
        let dir = project(
            3,
            r#"    "usb": { "type": "test-usb-cable" },"#,
            &format!(
                r#""nano": {{ "at": {at:?}, "rotate": {rotate:?} }}, "usb": {{ "mate": "nano.usb" }}"#
            ),
            true,
        );
        let netlist = read(dir.path());
        let nano = placed(&netlist, "nano");
        let usb = placed(&netlist, "usb");
        near(apply(usb, [0.0; 3]), apply(nano, SOCKET_AT));
        near(
            axis(usb, [0.0, 0.0, 1.0]),
            axis(nano, SOCKET_OUT).map(|v| -v),
        );
        near(axis(usb, [0.0, 1.0, 0.0]), axis(nano, SOCKET_UP));
    }
}

/// On an unturned board the placement reads as written: the cable turns a quarter about Y to
/// point +X into the socket.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_plug_on_an_unturned_board_reads_as_a_layout_writes_it() {
    let dir = project(
        3,
        r#"    "usb": { "type": "test-usb-cable" },"#,
        r#""nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }"#,
        true,
    );
    let usb = placed(&read(dir.path()), "usb");
    near(usb.at, SOCKET_AT);
    near(usb.rotate, [0.0, 90.0, 0.0]);
}

/// A board plugged into a breadboard with `on` takes its cable with it.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_plug_follows_a_board_seated_on_a_breadboard() {
    let dir = project(
        3,
        r#"    "bb": { "type": "breadboard-830" },
    "usb": { "type": "test-usb-cable" },"#,
        r#""bb": { "at": [10, 20, 0], "rotate": [0, 0, 90] }, "nano": { "on": { "D13": "bb.d1" } }, "usb": { "mate": "nano.usb" }"#,
        true,
    );
    let netlist = read(dir.path());
    let nano = placed(&netlist, "nano");
    let usb = placed(&netlist, "usb");
    near(apply(usb, [0.0; 3]), apply(nano, SOCKET_AT));
    near(
        axis(usb, [0.0, 0.0, 1.0]),
        axis(nano, SOCKET_OUT).map(|v| -v),
    );
}

/// A socket that is a scene part of its own mates too, and each pin joins the socket's pin
/// of the same name as a drawn `contact` wire.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_mate_joins_each_pin_to_the_pin_of_the_same_name() {
    let dir = project(
        3,
        r#"    "sock": { "type": "usb-mini-b" },
    "usb": { "type": "test-usb-cable" },"#,
        r#""sock": { "at": [50, 0, 0] }, "usb": { "mate": "sock" }"#,
        true,
    );
    let netlist = read(dir.path());
    let net = |part: &str, pin: &str| netlist.refs.parts[part].pins[pin].clone();
    for pin in ["VBUS", "GND"] {
        assert!(net("usb", pin).is_some(), "{pin}");
        assert_eq!(net("usb", pin), net("sock", pin), "{pin}");
    }
    assert_ne!(net("usb", "VBUS"), net("usb", "GND"));
    for pin in ["VBUS", "DM", "DP", "ID", "GND"] {
        let ends = [format!("usb.{pin}"), format!("sock.{pin}")];
        assert!(
            netlist
                .view
                .wires
                .iter()
                .any(|w| w.kind == "contact" && w.ends == ends),
            "{pin}"
        );
    }
    near(placed(&netlist, "usb").at, [45.4, 0.0, 2.0]);
}

/// A cable in the board's socket supplies the 5 V that the old socket's own source did. The
/// netlists match but for that source's name, which is the cable's now.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_cable_in_the_socket_runs_the_netlist_of_the_socket_that_supplied_itself() {
    let old = project(1, "", r#""nano": { "at": [0, 0, 0] }"#, false);
    let new = project(
        3,
        r#"    "usb": { "type": "test-usb-cable" },"#,
        r#""nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }"#,
        true,
    );
    let sorted = |netlist: &Netlist, rename: (&str, &str)| -> Value {
        let mut value: Value = serde_json::from_str(&netlist.json).unwrap();
        let parts = value["parts"].as_array_mut().unwrap();
        for part in parts.iter_mut() {
            if part["name"] == rename.0 {
                part["name"] = rename.1.into();
            }
        }
        parts.sort_by_key(|p| p["name"].as_str().unwrap().to_string());
        value
    };
    let old_netlist = read(old.path());
    let new_netlist = read(new.path());
    assert_eq!(old_netlist.nets, new_netlist.nets);
    assert_eq!(
        sorted(&old_netlist, ("nano__usb__host", "usb__host")),
        sorted(&new_netlist, ("", ""))
    );
}

/// A mated part has a position, and its body inside the socket's is no overlap.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn lint_takes_a_mated_part_as_placed_and_inside_its_socket() {
    let dir = project(
        3,
        r#"    "usb": { "type": "test-usb-cable" },"#,
        r#""nano": { "at": [0, 0, 0] }, "btn1": { "at": [0, 40, 0] }, "r1": { "at": [20, 40, 0] }, "r2": { "at": [40, 40, 0] }, "led1": { "at": [60, 40, 0] }, "usb": { "mate": "nano.usb" }"#,
        true,
    );
    let found = orbe_scene::lint(&Files::disk(), &dir.path().join("scene.jsonc")).unwrap();
    let about_usb: Vec<&Diagnostic> = found
        .iter()
        .filter(|d| {
            matches!(
                d.code,
                Code::Lint(Lint::Unplaced)
                    | Code::Lint(Lint::Overlap)
                    | Code::Lint(Lint::Unconnected)
            ) && d.message.contains("`usb")
        })
        .collect();
    assert!(about_usb.is_empty(), "{about_usb:#?}");
}

/// A board copy from before its socket declared `mate` keeps its own supply. Mating a cable
/// with it would add a second, so it is refused with the version and the update.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_board_whose_socket_has_no_mate_is_refused_with_its_update() {
    let dir = project(
        3,
        r#"    "usb": { "type": "test-usb-cable" },"#,
        r#""nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }"#,
        false,
    );
    let found = one(dir.path());
    assert_eq!(found.code, Code::Layout);
    assert_eq!(
        found.message,
        "`nano.usb` is usb-mini-b 0.2.2 with no `mate`; it supplies its own 5 V"
    );
    let project = dir.path().display();
    assert_eq!(
        found.hint,
        format!(
            "remove `usb`, or update the board: rm -r {project}/parts/nano-board && orbe add -C {project} nano-board"
        )
    );
}

/// A refusal case: its label, the scene's added parts and its layout, a part file to add as
/// its id and text, and the finding's message and hint.
struct Refusal(
    &'static str,
    String,
    String,
    Option<(&'static str, String)>,
    &'static str,
    &'static str,
);

#[test]
#[ignore = "mate is refused until USB cables launch"]
fn each_refusal_names_what_to_change() {
    let plug = r#"    "usb": { "type": "test-usb-cable" },"#;
    let nano = r#""nano": { "at": [0, 0, 0] }"#;
    let micro = fixture("cable.jsonc").replace(
        r#""kind": "usb-mini-b", "as": "plug""#,
        r#""kind": "usb-micro-b", "as": "plug""#,
    );
    let cases: Vec<Refusal> = vec![
        Refusal(
            "kind",
            r#"    "usb": { "type": "test-micro-cable" },"#.into(),
            format!(r#"{nano}, "usb": {{ "mate": "nano.usb" }}"#),
            Some(("test-micro-cable", micro)),
            "`usb` is a usb-micro-b plug and `nano.usb` is a usb-mini-b socket",
            "`nano.usb` takes a `test-usb-cable`",
        ),
        Refusal(
            "two plugs",
            format!("{plug}\n    \"usb2\": {{ \"type\": \"test-usb-cable\" }},"),
            r#""usb2": { "at": [0, 0, 0] }, "usb": { "mate": "usb2" }"#.into(),
            None,
            "`usb` is a usb-mini-b plug and `usb2` is a usb-mini-b plug",
            "a plug mates a socket; mate `usb` with a usb-mini-b socket",
        ),
        Refusal(
            "taken",
            format!("{plug}\n    \"usb2\": {{ \"type\": \"test-usb-cable\" }},"),
            format!(
                r#"{nano}, "usb": {{ "mate": "nano.usb" }}, "usb2": {{ "mate": "nano.usb" }}"#
            ),
            None,
            "`nano.usb` already holds `usb`",
            "a socket holds one plug; remove one of them",
        ),
        Refusal(
            "at",
            plug.into(),
            format!(r#"{nano}, "usb": {{ "at": [1, 2, 3], "mate": "nano.usb" }}"#),
            None,
            "`usb` has both `at` and `mate`; `mate` places it on the part it mates with",
            "remove `at`",
        ),
        Refusal(
            "rotate",
            plug.into(),
            format!(r#"{nano}, "usb": {{ "mate": "nano.usb", "rotate": [0, 0, 90] }}"#),
            None,
            "`usb` has both `rotate` and `mate`; `mate` turns it to face the part it mates with",
            "remove `rotate`",
        ),
        Refusal(
            "on",
            format!("{plug}\n    \"bb\": {{ \"type\": \"breadboard-830\" }},"),
            format!(
                r#"{nano}, "bb": {{ "at": [0, 60, 0] }}, "usb": {{ "on": {{ "VBUS": "bb.a1" }}, "mate": "nano.usb" }}"#
            ),
            None,
            "`usb` has both `on` and `mate`; a part is plugged into a board or mated, not both",
            "remove `on`",
        ),
        Refusal(
            "no mate on the part",
            String::new(),
            format!(r#"{nano}, "r1": {{ "mate": "nano.usb" }}"#),
            None,
            "`r1` is a resistor-axial with no `mate`, so it mates nothing",
            "mate a `test-usb-cable` with `nano.usb`, or place `r1` with \"at\"",
        ),
        Refusal(
            "unknown",
            plug.into(),
            format!(r#"{nano}, "usb": {{ "mate": "nano.usbb" }}"#),
            None,
            "no part named `nano.usbb` to mate `usb` with",
            "did you mean `nano.usb`? name a part in \"parts\", or a board's part, such as \"nano.usb\"",
        ),
        Refusal(
            "no shared pin",
            format!("{plug}\n    \"odd\": {{ \"type\": \"test-odd-socket\" }},"),
            r#""odd": { "at": [0, 0, 0] }, "usb": { "mate": "odd" }"#.into(),
            Some((
                "test-odd-socket",
                r#"{ "format": 9, "pins": { "A": [1], "B": [2] }, "mate": { "kind": "usb-mini-b", "as": "socket" } }"#.into(),
            )),
            "`usb` and `odd` share no pin name, so the mate joins nothing",
            "`usb`'s pins: VBUS, DM, DP, ID, GND. `odd`'s pins: A, B",
        ),
        Refusal(
            "itself",
            plug.into(),
            format!(r#"{nano}, "usb": {{ "mate": "usb" }}"#),
            None,
            "`usb` cannot mate with itself or a part inside it",
            "name the part whose connector it goes into",
        ),
        Refusal(
            "no position",
            plug.into(),
            r#""usb": { "mate": "nano.usb" }"#.into(),
            None,
            "`nano` has no position, so `usb` has nowhere to mate",
            "place `nano` first, as \"nano\": { \"at\": [0, 0, 0] }",
        ),
    ];
    for Refusal(label, parts, layout, extra, message, hint) in cases {
        let dir = project(3, &parts, &layout, true);
        if let Some((id, text)) = extra {
            add_part(dir.path(), id, &text);
        }
        let found = one(dir.path());
        let code = match label {
            "unknown" => Code::UnknownRef,
            _ => Code::Layout,
        };
        assert_eq!(
            (found.code, found.message.as_str(), found.hint.as_str()),
            (code, message, hint),
            "{label}"
        );
    }
}

#[test]
#[ignore = "mate is refused until USB cables launch"]
fn mate_needs_scene_format_3() {
    let dir = project(
        2,
        r#"    "usb": { "type": "test-usb-cable" },"#,
        r#""nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }"#,
        true,
    );
    let found = one(dir.path());
    assert_eq!(found.code, Code::Layout);
    assert_eq!(
        found.message,
        "`mate` needs scene format 3; this scene is format 2"
    );
    assert_eq!(found.hint, "set \"format\": 3 at the top of the scene");
}

fn part_findings(text: &str) -> Vec<Diagnostic> {
    let mut files = std::collections::BTreeMap::new();
    files.insert("part.jsonc".to_string(), text.as_bytes().to_vec());
    orbe_scene::part_findings("test-usb-cable", &files)
}

#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_part_declares_mate_from_part_format_9() {
    assert!(part_findings(&fixture("cable.jsonc")).is_empty());
    assert!(part_findings(&fixture("socket.jsonc")).is_empty());
    let older = fixture("cable.jsonc").replace("\"format\": 9", "\"format\": 8");
    let found = part_findings(&older);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(
        found[0].message,
        "`mate` needs part format 9; this file is format 8"
    );
    assert_eq!(found[0].hint, "set \"format\": 9 in this part file");
}

#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_part_mate_is_checked() {
    let cable = fixture("cable.jsonc");
    let decl =
        r#""mate": { "kind": "usb-mini-b", "as": "plug", "at": [0, 0, 0], "rotate": [0, 0, 0] }"#;
    assert!(cable.contains(decl));
    for (label, written, message) in [
        (
            "no kind",
            r#""mate": { "as": "plug" }"#,
            "`mate` has no `kind`",
        ),
        (
            "as",
            r#""mate": { "kind": "usb-mini-b", "as": "jack" }"#,
            "`jack` is not one of \"plug\" or \"socket\"",
        ),
        (
            "at",
            r#""mate": { "kind": "usb-mini-b", "as": "plug", "at": [0, 0] }"#,
            "`mate.at` is [x, y, z] in mm",
        ),
        (
            "plug on a plug",
            r#""mate": { "kind": "usb-mini-b", "as": "plug", "plug": "test-usb-cable" }"#,
            "only a socket names its `plug`",
        ),
        (
            "unknown key",
            r#""mate": { "kind": "usb-mini-b", "as": "plug", "pins": [] }"#,
            "`mate` has no key `pins`",
        ),
    ] {
        let found = part_findings(&cable.replace(decl, written));
        assert!(
            found.iter().any(|d| d.message == message),
            "{label}: {found:#?}"
        );
    }
}

/// Only a scene mates; a part places its children with `at`.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_part_layout_does_not_mate() {
    let board = r#"{
  "format": 9,
  "pins": { "VBUS": "usb.VBUS" },
  "parts": { "usb": { "type": "usb-mini-b" }, "plug": { "type": "test-usb-cable" } },
  "layout": { "plug": { "mate": "usb" } }
}"#;
    let found = part_findings(board);
    assert!(
        found
            .iter()
            .any(|d| d.message == "only a scene's layout mates a part with `mate`"),
        "{found:#?}"
    );
}

/// A viewer that reads only the layout places a mated part and draws its contact wires as the
/// full read does.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_view_places_a_mated_part_as_a_read_does() {
    let dir = project(
        3,
        r#"    "usb": { "type": "test-usb-cable" },"#,
        r#""nano": { "at": [10, 20, 0], "rotate": [0, 0, 90] }, "usb": { "mate": "nano.usb" }"#,
        true,
    );
    let view = orbe_scene::view(&Files::disk(), &dir.path().join("scene.jsonc"))
        .unwrap_or_else(|e| panic!("{e:#?}"));
    let netlist = read(dir.path());
    let usb = view.instances.iter().find(|i| i.name == "usb").unwrap();
    assert_eq!(usb.placement, Some(placed(&netlist, "usb")));
    let contacts = |wires: &[orbe_scene::Wire]| -> Vec<[String; 2]> {
        wires
            .iter()
            .filter(|w| w.kind == "contact")
            .map(|w| w.ends.clone())
            .collect()
    };
    assert_eq!(contacts(&view.wires).len(), 5);
    assert_eq!(contacts(&view.wires), contacts(&netlist.view.wires));
}

/// A part that is mated has no place of its own for another to mate with, whether the mates
/// form a chain or a cycle and whatever order the layout lists them in.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_mate_on_a_mated_part_is_refused_in_any_order() {
    let chain = [
        (r#""anchor": { "at": [0, 0, 0] }"#, "anchor"),
        (r#""mid": { "mate": "anchor" }"#, "mid"),
        (r#""leaf": { "mate": "mid" }"#, "leaf"),
    ];
    let parts = r#"    "anchor": { "type": "usb-mini-b" },
    "mid": { "type": "test-usb-cable" },
    "leaf": { "type": "test-usb-cable" },"#;
    for order in [[0, 1, 2], [0, 2, 1], [2, 1, 0], [1, 2, 0]] {
        let layout: Vec<&str> = order.iter().map(|&k| chain[k].0).collect();
        let dir = project(3, parts, &layout.join(", "), true);
        let found = one(dir.path());
        assert_eq!(
            (found.code, found.message.as_str(), found.hint.as_str()),
            (
                Code::Layout,
                "`mid` is itself mated, so nothing mates with it",
                "place `mid` with \"at\""
            ),
            "{order:?}"
        );
    }
    for layout in [
        r#""plug1": { "mate": "sock1" }, "sock1": { "mate": "plug1" }"#,
        r#""sock1": { "mate": "plug1" }, "plug1": { "mate": "sock1" }"#,
    ] {
        let dir = project(
            3,
            r#"    "sock1": { "type": "usb-mini-b" },
    "plug1": { "type": "test-usb-cable" },"#,
            layout,
            true,
        );
        let mut found: Vec<String> = refused(dir.path()).into_iter().map(|d| d.message).collect();
        found.sort();
        assert_eq!(
            found,
            [
                "`plug1` is itself mated, so nothing mates with it",
                "`sock1` is itself mated, so nothing mates with it",
            ],
            "{layout}"
        );
    }
}

/// A connector's `kind` is an id, as a socket's `plug` is.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_part_mate_kind_is_an_id() {
    let cable = fixture("cable.jsonc");
    let kind = r#""kind": "usb-mini-b""#;
    assert!(cable.contains(kind));
    for written in [r#""kind": """#, r#""kind": "  ""#, r#""kind": "USB Mini""#] {
        let found = part_findings(&cable.replace(kind, written));
        assert!(
            found
                .iter()
                .any(|d| d.message == "`kind` is the connector's id, such as \"usb-mini-b\""),
            "{written}: {found:#?}"
        );
    }
}

/// `mate` names a part, so a value that is not one says so.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn a_mate_value_that_is_not_a_part_names_a_part() {
    for (value, message, hint) in [
        (
            r#""""#,
            "`mate` names no part",
            "name a part in \"parts\", or a board's part, such as \"nano.usb\"",
        ),
        (
            r#""nano..usb""#,
            "`nano..usb` is not a part path",
            "name a part in \"parts\", or a board's part, such as \"nano.usb\"",
        ),
        (
            "123",
            "expected a part such as \"nano.usb\", found a number",
            "write a part such as \"nano.usb\"",
        ),
    ] {
        let dir = project(
            3,
            r#"    "usb": { "type": "test-usb-cable" },"#,
            &format!(r#""nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": {value} }}"#),
            true,
        );
        let found = one(dir.path());
        assert_eq!(
            (found.message.as_str(), found.hint.as_str()),
            (message, hint),
            "{value}"
        );
    }
}
