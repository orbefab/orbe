//! Two solder pads of a board join nothing while they are open, whatever the pins beside them do.
//! GPIO48 of the N16R8 board reaches its RGB LED through the pads marked RGB. The sketch is
//! `packages/engine/tests/firmware/esp32s3/arduino/stock/pin48`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbe_session::{Files, test};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    repo.canonicalize().unwrap()
}

/// `files` in memory beside a `block.jsonc`, since such a folder reads the repo's own `parts/`.
fn block(files: Vec<(&str, Vec<u8>)>) -> (PathBuf, Files) {
    let dir = repo().join("blocks/pads");
    let files: Vec<(PathBuf, Arc<[u8]>)> = (files.into_iter())
        .chain([("block.jsonc", b"{}".to_vec())])
        .map(|(name, bytes)| (dir.join(name), bytes.into()))
        .collect();
    (dir, Files::over_disk(files))
}

/// The N16R8 board with `set` on it, and `more` parts and wires, as a scene in memory.
fn scene(set: Value, more: &[(&str, &str)], wires: &[[&str; 2]]) -> (PathBuf, Files) {
    scene_in("board.com", set, more, wires)
}

/// [`scene`] with the USB cable in `socket`, or with no cable when it is empty.
fn scene_in(
    socket: &str,
    set: Value,
    more: &[(&str, &str)],
    wires: &[[&str; 2]],
) -> (PathBuf, Files) {
    let fixture = |name: &str| repo().join("packages/scene/tests/fixtures").join(name);
    let mut board = set;
    board["type"] = "esp32s3-n16r8-board".into();
    board["app"] = "app.bin".into();
    board["partitions"] = "partitions.bin".into();
    let mut parts = json!({ "board": board });
    let mut layout = json!({ "board": { "at": [0, 0, 0] } });
    if !socket.is_empty() {
        parts["usb"] = json!({ "type": "usb-cable-c" });
        layout["usb"] = json!({ "mate": socket });
    }
    for (name, part) in more {
        parts[*name] = serde_json::from_str::<Value>(part).unwrap();
    }
    let scene = json!({
        "format": 4, "parts": parts, "wires": wires, "ground": "board.GND",
        "layout": layout,
    });
    let app = orbe_scratch::program(&fixture("esp32s3-pin48/app.bin"));
    let table = fs::read(fixture("esp32s3-stock-blink/partitions.bin")).unwrap();
    block(vec![
        ("scene.jsonc", scene.to_string().into_bytes()),
        ("app.bin", app),
        ("partitions.bin", table),
    ])
}

/// One test's `commands` after `open`, with the board's RGB pads `open` or `closed`.
fn run(pads: &str, more: &[(&str, &str)], wires: &[[&str; 2]], commands: &str) -> test::Report {
    let (dir, files) = scene(json!({ "rgb_jumper": pads }), more, wires);
    let text = format!("open\n{commands}");
    test::run(files, &dir.join("tests/x.test"), &text, &dir)
}

const COLOUR: [&str; 2] = ["board.GPIO15", "board.GND"];

#[test]
fn an_led_blinks_on_the_pin_of_the_open_pads() {
    let more = [
        ("r1", r#"{ "type": "resistor-axial", "resistance": "330" }"#),
        ("led1", r#"{ "type": "led-5mm" }"#),
    ];
    let wires = [
        ["board.GPIO48", "r1.a"],
        ["r1.b", "led1.anode"],
        ["led1.cathode", "board.GND"],
    ];
    let blinks = "step --until @board.GPIO48 high --timeout 50ms\nstep 45ms\nexpect @led1 lit\n\
                  step 50ms\nexpect @led1 off\nexpect @board.led off\n";
    let open = run(
        "open",
        &more,
        &wires,
        &format!("{blinks}expect no diagnostics\n"),
    );
    assert!(open.passed(), "{open:#?}");
    // With the pads joined, each blink is also a pulse no pixel reads as a bit.
    let bit = "expect warning chip.protocol bit @board.led\n";
    let closed = run("closed", &more, &wires, &format!("{blinks}{bit}"));
    assert!(closed.passed(), "{closed:#?}");
}

#[test]
fn colours_sent_with_plain_pin_writes_stop_at_the_open_pads() {
    let sent = "step --until serial contains \"done\" --timeout 100ms\nstep 5ms\n";
    let open = format!("{sent}expect @board.led off\nexpect no diagnostics\n");
    let open = run("open", &[], &[COLOUR], &open);
    assert!(open.passed(), "{open:#?}");
    let closed = format!("{sent}expect @board.led rgb(32,16,8)\nexpect no diagnostics\n");
    let closed = run("closed", &[], &[COLOUR], &closed);
    assert!(closed.passed(), "{closed:#?}");
}

#[test]
fn spi_runs_on_the_pin_of_the_open_pads() {
    let more = [("m", r#"{ "type": "max7219-matrix-8x8" }"#)];
    let wires = [
        ["board.GPIO16", "board.GND"],
        ["board.GPIO48", "m.CLK"],
        ["board.GPIO47", "m.DIN"],
        ["board.GPIO10", "m.CS"],
        ["board.3V3", "m.VCC"],
        ["board.GND", "m.GND"],
    ];
    let sent = "step --until serial contains \"done\" --timeout 100ms\nstep 20ms\n";
    let open = run("open", &more, &wires, &format!("{sent}expect @m lit\n"));
    assert!(open.passed(), "{open:#?}");
    // orbe sends SPI as whole messages, which a pixel on the clock takes no part in.
    let closed = run("closed", &more, &wires, sent);
    let failure = format!("{:?}", closed.failure());
    assert!(failure.contains("chip.link_unsupported"), "{closed:#?}");
}

/// 5Vin gives the USB socket's 5 V only through the pads marked IN-OUT.
#[test]
fn a_servo_on_the_pin_of_the_open_pads_has_no_supply_and_the_hint_names_the_setting() {
    let more = [("m", r#"{ "type": "servo-sg90" }"#)];
    let wires = [
        ["board.GPIO4", "m.SIGNAL"],
        ["board.5Vin", "m.VCC"],
        ["board.GND", "m.GND"],
    ];
    let hints = |socket: &str, pads: &str| {
        let set = json!({ "in_out_jumper": pads });
        no_supply(&scene_in(socket, set, &more, &wires))
    };
    assert_eq!(
        hints("board.com", "open"),
        [
            "`m.VCC` is wired, and `board` passes no supply on to it | wire it, as [\"m.VCC\", \"<a supply's pin>\"], \
             or set `board.in_out_jumper` to \"closed\" if it is closed on your board"
        ]
    );
    assert_eq!(hints("board.com", "closed"), [""; 0]);
    // With no USB cable, closed pads give 5Vin nothing either.
    let bare = hints("", "open");
    assert_eq!(bare.len(), 1, "{bare:#?}");
    assert!(!bare[0].contains("in_out_jumper"), "{bare:#?}");
}

/// Each warning that `m.VCC` has no supply, with its hint.
fn no_supply((dir, files): &(PathBuf, Files)) -> Vec<String> {
    let found = orbe_scene::check(files, &dir.join("scene.jsonc")).unwrap();
    (found.warnings.into_iter())
        .filter(|found| found.message.contains("no supply") && found.message.contains("`m.VCC`"))
        .map(|found| format!("{} | {}", found.message, found.hint))
        .collect()
}

/// A scene of `parts` and `wires` beside a 5 V supply, with the part files `own` of its project.
fn small(parts: Value, wires: Value, own: &[(&str, Value)]) -> (PathBuf, Files) {
    let mut all = json!({ "v1": { "type": "usb-host-5v" } });
    for (name, part) in parts.as_object().unwrap() {
        all[name] = part.clone();
    }
    let scene = json!({ "format": 4, "parts": all, "wires": wires, "ground": "v1.GND" });
    let own = (own.iter()).map(|(name, part)| (*name, part.to_string().into_bytes()));
    let scene = ("scene.jsonc", scene.to_string().into_bytes());
    block(own.chain([scene]).collect())
}

fn passes((dir, files): (PathBuf, Files), commands: &str) {
    let text = format!("open\nstep 5ms\n{commands}");
    let report = test::run(files, &dir.join("tests/x.test"), &text, &dir);
    assert!(report.passed(), "{report:#?}");
}

/// Two pads whose setting `state` takes `choices`, `open` at first.
fn own_pads(choices: Value) -> Value {
    json!({
        "format": 14,
        "pins": { "a": [1], "b": [2] },
        "params": { "state": { "default": "open", "choices": choices } },
        "model": {
            "kind": "resistor",
            "resistance": { "value": 1, "unit": "ohm", "source": "user" },
            "ratings": { "power": null },
        },
    })
}

/// A board of the project's own whose pin `OUT` only pads reach, from its pin `from`, `VIN` or
/// `GND`.
fn pad_board(from: &str) -> Value {
    let (vin, gnd) = if from == "VIN" {
        ("jp.a", "r.b")
    } else {
        ("r.b", "jp.a")
    };
    json!({
        "format": 14,
        "params": { "jumper": { "default": "open" } },
        "parts": {
            "r": { "type": "resistor-0603", "resistance": { "value": 10000, "unit": "ohm", "source": "user" } },
            "jp": { "type": "solder-jumper", "solder": { "param": "jumper" } },
        },
        "wires": [["r.a", "jp.a", { "kind": "trace" }]],
        "pins": { "VIN": vin, "GND": gnd, "OUT": "jp.b" },
        "ground": gnd,
    })
}

/// A bare solder jumper, a part of the project's own and a board's pin behind its pads.
#[test]
fn a_wire_to_a_pin_only_open_pads_reach_is_a_net_of_its_own() {
    let r1 = json!({ "type": "resistor-axial", "resistance": "1k" });
    let own = [(
        "pads.jsonc",
        own_pads(json!({ "open": { "model": null }, "closed": { "sets": {} } })),
    )];
    let across = json!([["v1.VBUS", "pad.a"], ["pad.b", "r1.a"], ["r1.b", "v1.GND"]]);
    for (pad, own) in [
        (json!({ "type": "solder-jumper" }), &own[..0]),
        (json!({ "type": "./pads.jsonc" }), &own[..]),
    ] {
        let parts = json!({ "pad": pad, "r1": r1 });
        passes(
            small(parts, across.clone(), own),
            "expect @pad.a > 4.5V\nexpect @pad.b < 1mV\nexpect @r1.i < 1uA\nexpect no diagnostics\n",
        );
    }
    let board = [("board.jsonc", pad_board("VIN"))];
    let wires = json!([
        ["v1.VBUS", "b.VIN"],
        ["v1.GND", "b.GND"],
        ["b.OUT", "r1.a"],
        ["r1.b", "v1.GND"],
    ]);
    for (jumper, reads) in [
        (
            "open",
            "@b.OUT < 1mV\nexpect @b.jp.b < 1mV\nexpect @b.jp.a > 4.5V",
        ),
        ("closed", "@b.OUT > 4.5V"),
    ] {
        let parts = json!({ "b": { "type": "./board.jsonc", "jumper": jumper }, "r1": r1 });
        passes(
            small(parts, wires.clone(), &board),
            &format!("expect {reads}\nexpect no diagnostics\n"),
        );
    }
}

/// A pin with nothing on its net but open pads has no voltage, and says why.
#[test]
fn a_loose_pad_says_why_it_reads_nothing() {
    let r1 = json!({ "type": "resistor-axial", "resistance": "1k" });
    let parts = json!({ "pad": { "type": "solder-jumper" }, "r1": r1 });
    let wires = json!([
        ["v1.VBUS", "pad.a"],
        ["v1.VBUS", "r1.a"],
        ["r1.b", "v1.GND"]
    ]);
    for (reads, says) in [
        ("@pad.b < 1V", "`pad.b` has no voltage"),
        ("@pad.i < 1A", "its `solder` is open"),
    ] {
        let (dir, files) = small(parts.clone(), wires.clone(), &[]);
        let text = format!("open\nexpect {reads}\n");
        let report = test::run(files, &dir.join("tests/x.test"), &text, &dir);
        let failure = format!("{:?}", report.failure());
        assert!(failure.contains(says), "{failure}");
        assert!(!failure.contains("simulated"), "{failure}");
    }
}

/// The hint names the pads only when the supply is at their other side.
#[test]
fn pads_to_ground_are_no_way_to_a_supply() {
    let parts = json!({ "b": { "type": "./board.jsonc" }, "m": { "type": "servo-sg90" } });
    let wires = json!([
        ["v1.VBUS", "b.VIN"],
        ["v1.GND", "b.GND"],
        ["b.OUT", "m.VCC"],
        ["m.GND", "v1.GND"],
        ["m.SIGNAL", "v1.GND"],
    ]);
    let hints = |from: &str| {
        let own = [("board.jsonc", pad_board(from))];
        no_supply(&small(parts.clone(), wires.clone(), &own))
    };
    let to_supply = hints("VIN");
    assert_eq!(to_supply.len(), 1, "{to_supply:#?}");
    assert!(
        to_supply[0].contains("set `b.jumper` to \"closed\""),
        "{to_supply:#?}"
    );
    let to_ground = hints("GND");
    assert_eq!(to_ground.len(), 1, "{to_ground:#?}");
    assert!(!to_ground[0].contains("jumper"), "{to_ground:#?}");
}

/// The pads sit inside a board, between its own ground and a load the battery feeds.
#[test]
fn a_battery_past_open_pads_keeps_its_own_ground() {
    let ohm = json!({ "value": 1000, "unit": "ohm", "source": "user" });
    let load = json!({ "type": "resistor-0603", "resistance": ohm });
    let board = json!({
        "format": 14,
        "parts": { "r1": load, "r2": load, "jp": { "type": "solder-jumper" } },
        "wires": [
            ["r1.b", "jp.a", { "kind": "trace" }],
            ["jp.b", "r2.b", { "kind": "trace" }],
        ],
        "pins": { "VIN": "r1.a", "GND": "r1.b", "P": "r2.a", "N": "r2.b" },
        "ground": "r1.b",
    });
    let parts = json!({
        "b": { "type": "./board.jsonc" },
        "bat": { "type": "battery-aa-4x" },
    });
    let wires = json!([
        ["v1.VBUS", "b.VIN"],
        ["v1.GND", "b.GND"],
        ["bat.pos", "b.P"],
        ["bat.neg", "b.N"],
    ]);
    passes(
        small(parts, wires, &[("board.jsonc", board)]),
        "expect @bat.neg > -1mV\nexpect @bat.neg < 1mV\nexpect @bat.pos > 5.5V\n",
    );
}

#[test]
fn a_part_whose_every_choice_has_no_model_joins_nothing() {
    let own = [(
        "pads.jsonc",
        own_pads(json!({ "open": { "model": null }, "cut": { "model": null } })),
    )];
    let parts = json!({
        "pad": { "type": "./pads.jsonc" },
        "r1": { "type": "resistor-axial", "resistance": "1k" },
    });
    let wires = json!([["v1.VBUS", "pad.a"], ["pad.b", "r1.a"], ["r1.b", "v1.GND"]]);
    passes(
        small(parts, wires, &own),
        "expect @r1.i < 1uA\nexpect @pad.b < 1mV\nexpect no diagnostics\n",
    );
}

/// The viewer greys out a part the view gives a reason for.
#[test]
fn the_view_does_not_call_open_pads_left_out() {
    let parts = json!({ "pad": { "type": "solder-jumper" } });
    let (dir, files) = small(parts, json!([["v1.VBUS", "pad.a"]]), &[]);
    let view = orbe_scene::read(&files, &dir.join("scene.jsonc"))
        .unwrap()
        .view;
    assert!(view.not_simulated.is_empty(), "{:?}", view.not_simulated);
    let pad = view.instances.iter().find(|one| one.name == "pad").unwrap();
    assert_eq!(pad.not_simulated, None);
}
