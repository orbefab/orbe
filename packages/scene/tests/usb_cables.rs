//! A USB cable with its plug's real model mated into the socket of a Nano (mini-B), a
//! DevKitC-1 (micro-B) and an Uno (B), each turned and not: the plug sits in the socket's
//! mouth, and lint takes the plug inside its socket as no overlap while it still reports
//! the cable running through another part.

mod common;

use std::fs;
use std::path::Path;

use orbe_scene::{Code, Diagnostic, Files, Lint, Netlist, Placement};
use serde_json::Value;

/// A board, the socket its layout places, and the cable that mates with it.
struct Board {
    /// The fixture project the board's firmware comes from.
    fixture: &'static str,
    /// The board's entry in the scene's `parts`.
    entry: &'static str,
    /// The board's socket, as a layout `mate` names it.
    socket: &'static str,
    /// The socket's part id.
    socket_part: &'static str,
    /// The socket's placement in the board's frame, as the board's layout writes it.
    socket_at: Placement,
    /// The centre of the socket's mouth in its own frame, from its model.py.
    mouth: [f64; 3],
    /// The cable's plug kind, and the height of its mate frame in its own frame.
    cable: &'static str,
    plug_height: f64,
    /// The board's height on the table in the scenes here, and the parts it is seated on.
    z: f64,
    under: &'static str,
}

const NANO: Board = Board {
    fixture: "nano-button",
    entry: r#""nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },"#,
    socket: "nano.usb",
    socket_part: "usb-mini-b",
    socket_at: Placement {
        at: [-19.4, 0.0, 4.14],
        rotate: [0.0, 0.0, 0.0],
    },
    mouth: [-4.0, 0.0, 2.2],
    cable: "mini-b",
    plug_height: 14.84,
    z: 0.0,
    under: r#""bb": { "type": "breadboard-830" },"#,
};

const DEVKITC: Board = Board {
    fixture: "esp32s3-devkitc",
    entry: r#""board": { "type": "esp32s3-devkitc-1", "app": "app.bin", "partitions": "partitions.bin" },"#,
    socket: "board.j2",
    socket_part: "usb-micro-b",
    socket_at: Placement {
        at: [-6.7, -27.7702, 1.6],
        rotate: [0.0, 0.0, 90.0],
    },
    mouth: [-2.8, 0.0, 1.55],
    cable: "micro-b",
    plug_height: 9.55,
    // Standing on its header pins, which reach 6.4 mm under the PCB.
    z: 6.4,
    under: "",
};

const UNO: Board = Board {
    fixture: "nano-button",
    entry: r#""uno": { "type": "uno-board", "firmware": "build/button.ino.hex" },"#,
    socket: "uno.usb",
    socket_part: "usb-b-socket",
    socket_at: Placement {
        at: [-32.77, 11.43, 1.6],
        rotate: [0.0, 0.0, 0.0],
    },
    mouth: [-7.875, 0.0, 5.45],
    cable: "b",
    plug_height: 7.05,
    z: 0.0,
    under: "",
};

const BOARDS: [&Board; 3] = [&NANO, &DEVKITC, &UNO];

/// Turns about Z the scenes here try each board at.
const TURNS: [f64; 3] = [0.0, 90.0, -150.0];

impl Board {
    fn name(&self) -> &str {
        self.socket.split('.').next().unwrap()
    }

    fn cable_id(&self) -> String {
        format!("test-usb-cable-{}", self.cable)
    }

    /// The board's layout entry at `at`, turned `turn` degrees about Z. A Nano is seated on a
    /// breadboard at `at`, as a Block seats it.
    fn layout(&self, at: [f64; 2], turn: f64) -> String {
        let name = self.name();
        let (x, y, z) = (at[0], at[1], self.z);
        if self.under.is_empty() {
            format!(r#""{name}": {{ "at": [{x}, {y}, {z}], "rotate": [0, 0, {turn}] }}"#)
        } else {
            format!(
                r#""bb": {{ "at": [{x}, {y}, {z}], "rotate": [0, 0, {turn}] }}, "{name}": {{ "on": {{ "D13": "bb.d1" }} }}"#
            )
        }
    }

    /// A project with this board, its socket swapped for the fixture socket that declares
    /// `mate`, the fixture cable, `parts` added to the scene and `layout` as its layout.
    fn project(&self, parts: &str, layout: &str) -> tempfile::TempDir {
        let dir = common::project(self.fixture);
        let socket = fixtures()
            .join("sockets")
            .join(format!("{}.jsonc", self.socket_part));
        replace_part(
            dir.path(),
            self.socket_part,
            &fs::read_to_string(socket).unwrap(),
        );
        let cable = self.cable_id();
        common::copy_dir(
            &fixtures().join(&cable),
            &dir.path().join("parts").join(&cable),
        );
        let text = format!(
            "{{\n  \"format\": 3,\n  \"parts\": {{\n    {}\n    {}\n    \"usb\": {{ \"type\": \"{cable}\" }},\n{parts}\n  }},\n  \"layout\": {{ {layout}, \"usb\": {{ \"mate\": \"{}\" }} }},\n}}\n",
            self.under, self.entry, self.socket
        );
        fs::write(dir.path().join("scene.jsonc"), text).unwrap();
        dir
    }
}

fn fixtures() -> std::path::PathBuf {
    common::fixture("usb-cables")
}

/// Writes `text` to every copy of part `id` in the project, a board's nested copy included.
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

fn read(dir: &Path) -> Netlist {
    orbe_scene::read(&Files::disk(), &dir.join("scene.jsonc")).unwrap_or_else(|e| panic!("{e:#?}"))
}

fn lint(dir: &Path) -> Vec<Diagnostic> {
    orbe_scene::lint(&Files::disk(), &dir.join("scene.jsonc")).unwrap_or_else(|e| panic!("{e:#?}"))
}

/// The findings that say a part's body is where another's is.
fn crowding(found: &[Diagnostic]) -> Vec<&Diagnostic> {
    found
        .iter()
        .filter(|d| matches!(d.code, Code::Lint(Lint::Overlap | Lint::CoveredHole)))
        .collect()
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

fn axis(p: Placement, v: [f64; 3]) -> [f64; 3] {
    let m = rotation(p.rotate);
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn apply(p: Placement, v: [f64; 3]) -> [f64; 3] {
    let turned = axis(p, v);
    [0, 1, 2].map(|k| p.at[k] + turned[k])
}

/// A world point in `p`'s frame.
fn local(p: Placement, v: [f64; 3]) -> [f64; 3] {
    let m = rotation(p.rotate);
    let d = [0, 1, 2].map(|k| v[k] - p.at[k]);
    [0, 1, 2].map(|c| m[0][c] * d[0] + m[1][c] * d[1] + m[2][c] * d[2])
}

fn near(a: [f64; 3], b: [f64; 3], what: &str) {
    assert!(
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-3),
        "{what}: {a:?} against {b:?}"
    );
}

fn three(value: &Value) -> [f64; 3] {
    [0, 1, 2].map(|k| value[k].as_f64().unwrap())
}

/// The cable's plug sits with its mate frame on the centre of the socket's mouth, pointing
/// into it, its wide side up as the socket's is, and each contact's tip inside the socket's
/// body, on each board however it is turned.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn each_plug_sits_in_its_sockets_mouth() {
    for board in BOARDS {
        let anchors: Value = serde_json::from_str(
            &fs::read_to_string(
                fixtures()
                    .join(board.cable_id())
                    .join(format!("{}.anchors.json", board.cable_id())),
            )
            .unwrap(),
        )
        .unwrap();
        let socket_box: Value = serde_json::from_str(
            &fs::read_to_string(
                common::repo()
                    .join("parts")
                    .join(board.socket_part)
                    .join("asset.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let (low, high) = (
            three(&socket_box["box"]["min"]),
            three(&socket_box["box"]["max"]),
        );
        for turn in TURNS {
            let what = format!("{} turned {turn}", board.socket);
            let dir = board.project("", &board.layout([30.0, -10.0], turn));
            let netlist = read(dir.path());
            let at = placed(&netlist, board.name());
            let usb = placed(&netlist, "usb");
            let socket = Placement {
                at: apply(at, board.socket_at.at),
                rotate: [0.0, 0.0, at.rotate[2] + board.socket_at.rotate[2]],
            };
            near(
                apply(usb, [0.0, 0.0, board.plug_height]),
                apply(socket, board.mouth),
                &what,
            );
            near(
                axis(usb, [1.0, 0.0, 0.0]),
                axis(socket, [1.0, 0.0, 0.0]),
                &what,
            );
            near(axis(usb, [0.0, 0.0, 1.0]), [0.0, 0.0, 1.0], &what);
            for anchor in anchors["anchors"].as_array().unwrap() {
                let tip = local(socket, apply(usb, three(&anchor["at"])));
                assert!(
                    (0..3).all(|k| tip[k] > low[k] && tip[k] < high[k]),
                    "{what}: contact {} at {tip:?} is outside the socket's {low:?} to {high:?}",
                    anchor["lead"]
                );
            }
        }
    }
}

/// A cable in its socket, on a board however it is turned, gives lint no overlap: the plug
/// inside the socket and the board around it are where a seated plug is.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn lint_finds_no_overlap_in_a_mated_scene() {
    for board in BOARDS {
        for turn in TURNS {
            let dir = board.project("", &board.layout([0.0, 0.0], turn));
            let found = lint(dir.path());
            let crowded = crowding(&found);
            assert!(
                crowded.is_empty(),
                "{} turned {turn}: {crowded:#?}",
                board.socket
            );
        }
    }
}

/// A part where the plug's boot is, or where the cable lies on the table, overlaps the cable.
#[test]
#[ignore = "mate is refused until USB cables launch"]
fn lint_reports_a_part_in_the_way_of_the_plug_or_the_cable() {
    // Out of the socket's mouth: over the boot, and 8 mm short of the far end of the cable's
    // model, where the cable lies on the table. In the board's frame.
    let spots = |board: &Board| {
        let asset: Value = serde_json::from_str(
            &fs::read_to_string(fixtures().join(board.cable_id()).join("asset.json")).unwrap(),
        )
        .unwrap();
        let reach = -asset["box"]["min"][0].as_f64().unwrap();
        [("boot", 12.0), ("cable", reach - 8.0)].map(|(spot, out)| {
            let [x, y, z] = board.mouth;
            (spot, apply(board.socket_at, [x - out, y, z]))
        })
    };
    for board in BOARDS {
        for turn in TURNS {
            for (spot, at) in spots(board) {
                let dir = board.project("", &board.layout([0.0, 0.0], turn));
                let netlist = read(dir.path());
                let world = apply(placed(&netlist, board.name()), at);
                let dir = board.project(
                    r#"    "box": { "type": "relay-srd-05vdc-sl-c" },"#,
                    &format!(
                        r#"{}, "box": {{ "at": [{}, {}, 0], "rotate": [0, 0, {turn}] }}"#,
                        board.layout([0.0, 0.0], turn),
                        world[0],
                        world[1]
                    ),
                );
                let found = lint(dir.path());
                let crowded = crowding(&found);
                assert!(
                    crowded.iter().any(|d| d.code == Code::Lint(Lint::Overlap)
                        && d.message == "`usb` and `box` overlap in space"),
                    "{} turned {turn}, a part on the {spot}: {crowded:#?}",
                    board.socket
                );
            }
        }
    }
}
