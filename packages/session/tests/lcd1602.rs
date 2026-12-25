//! The parallel 16x2 LCD (`lcd1602`) on a Nano: LiquidCrystal's eight-pin bus, and V0 left open.

use std::path::{Path, PathBuf};

use orbe_engine::diagnostic::Group;
use orbe_session::{Command, Files, Live, Show};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            if path.is_dir() {
                walk(&path, &format!("{prefix}{name}/"), out);
            } else {
                out.push((format!("{prefix}{name}"), std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    walk(&repo().join("parts"), "", &mut files);
    files
}

/// The `lcd1602`'s supply on a Nano: VSS on ground and VDD on 5V.
const SUPPLY: [[&str; 2]; 2] = [["lcd.VSS", "nano.GND"], ["lcd.VDD", "nano.5V"]];

/// `D4` to `D7` on `D5` to `D2`, the HelloWorld's 4-bit bus.
const BUS4: [[&str; 2]; 4] = [
    ["lcd.D4", "nano.D5"],
    ["lcd.D5", "nano.D4"],
    ["lcd.D6", "nano.D3"],
    ["lcd.D7", "nano.D2"],
];

/// A Nano and an `lcd1602` with R/W, VSS and K on ground, VDD on 5V, A on 5V through 220 ohm
/// and RS and E on D12 and D11, plus `wires`. `contrast` puts a 10 kohm trimmer's wiper on V0
/// near 0.9 V.
fn open(hex: &str, wires: &[[&str; 2]], contrast: bool) -> Live {
    open_with(hex, wires, contrast, &SUPPLY, json!({}))
}

/// [`open`] with `supply` for the module's VSS and VDD wires and `extra` parts.
fn open_with(
    hex: &str,
    wires: &[[&str; 2]],
    contrast: bool,
    supply: &[[&str; 2]],
    extra: Value,
) -> Live {
    open_files(hex, wires, contrast, supply, extra, Vec::new())
}

/// [`open_with`] and `files` beside the scene. An `extra` part of `null` takes that part out.
fn open_files(
    hex: &str,
    wires: &[[&str; 2]],
    contrast: bool,
    supply: &[[&str; 2]],
    extra: Value,
    files: Vec<(String, Vec<u8>)>,
) -> Live {
    let mut parts = json!({
        "nano": { "type": "nano-board", "firmware": "build/lcd.hex" },
        "usb": { "type": "usb-cable-mini-b" },
        "lcd": { "type": "lcd1602" },
        "r1": { "type": "resistor-axial", "resistance": "220" },
    });
    for (name, part) in extra.as_object().unwrap() {
        parts[name] = part.clone();
    }
    let mut all = vec![
        ["lcd.RW", "nano.GND"],
        ["lcd.K", "nano.GND"],
        ["r1.a", "nano.5V"],
        ["r1.b", "lcd.A"],
        ["lcd.RS", "nano.D12"],
        ["lcd.E", "nano.D11"],
    ];
    all.extend_from_slice(supply);
    if contrast {
        parts["trim"] = json!({ "type": "trimmer-3362p", "resistance": "10k", "position": 0.1 });
        all.extend([
            ["trim.a", "nano.GND"],
            ["trim.b", "nano.5V"],
            ["trim.wiper", "lcd.V0"],
        ]);
    }
    all.extend_from_slice(wires);
    let mut layout = json!({ "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } });
    parts
        .as_object_mut()
        .unwrap()
        .retain(|_, part| !part.is_null());
    layout
        .as_object_mut()
        .unwrap()
        .retain(|name, _| parts.get(name).is_some());
    let scene = json!({ "format": 4, "parts": parts, "layout": layout, "wires": all });
    let block = json!({
        "format": 1,
        "block": "test",
        "version": "0.0.0",
        "title": "test",
        "board": "nano-board",
        "license": "MIT OR Apache-2.0"
    });
    let hex = std::fs::read(repo().join(hex)).unwrap();
    let mut files = files;
    files.extend([
        ("block.jsonc".to_string(), block.to_string().into_bytes()),
        ("build/lcd.hex".to_string(), hex),
        ("scene.jsonc".to_string(), scene.to_string().into_bytes()),
    ]);
    let files = Files::memory(files).with_catalog(catalog());
    let mut live = Live::new("t", files);
    let reply = live.run(&Command::Open(PathBuf::from("scene.jsonc")));
    assert!(reply.ok(), "{}", reply.text());
    live
}

const HELLO: &str = "blocks/nano-lcd1602/build/hello.ino.hex";
const BLINK: &str = "packages/engine/tests/firmware/sketch/liquidcrystal_blink.hex";

fn ok(live: &mut Live, line: &str) -> String {
    let reply = live.run(&Command::parse(line, Path::new("")).unwrap().unwrap());
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply.text()
}

/// The JSON of `orbe get <target>`.
fn get(live: &mut Live, target: &str) -> Value {
    let reply = live.run(
        &Command::parse(&format!("get {target}"), Path::new(""))
            .unwrap()
            .unwrap(),
    );
    assert!(reply.ok(), "get {target}: {}", reply.text());
    reply.json()["data"].clone()
}

/// The rows of the glass as `orbe get @lcd.display.screen` prints them.
fn screen(live: &mut Live) -> Vec<String> {
    let reply = live.run(
        &Command::parse("get @lcd.display.screen", Path::new(""))
            .unwrap()
            .unwrap(),
    );
    assert!(reply.ok(), "{}", reply.text());
    // `--art` carries the rows.
    let data = reply.json_with(&Show {
        edges: None,
        art: true,
    })["data"]
        .clone();
    let rows = data["value"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{data}"));
    rows.iter()
        .map(|row| row.as_str().unwrap().to_string())
        .collect()
}

/// The volts `orbe get @lcd.<pin>` prints.
fn volts(live: &mut Live, pin: &str) -> f64 {
    let text = ok(live, &format!("get @lcd.{pin}"));
    let words: Vec<&str> = text.split_whitespace().collect();
    words[words.len() - 2].parse().unwrap()
}

/// The diagnostics' messages.
fn messages(live: &mut Live) -> Vec<String> {
    let reply = live.run(&Command::parse("snapshot", Path::new("")).unwrap().unwrap());
    let diagnostics = reply.json()["data"]["diagnostics"].clone();
    diagnostics
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["message"].as_str().unwrap().to_string())
        .collect()
}

/// The rule each diagnostic names, in the order the snapshot lists them.
fn rules(live: &mut Live) -> Vec<String> {
    let reply = live.run(&Command::parse("snapshot", Path::new("")).unwrap().unwrap());
    let diagnostics = reply.json()["data"]["diagnostics"].clone();
    diagnostics
        .as_array()
        .unwrap()
        .iter()
        .map(|d: &Value| {
            let message = d["message"].as_str().unwrap();
            let rule = message.split("breaking rule ").nth(1).unwrap_or(message);
            format!(
                "{} {}",
                d["code"].as_str().unwrap(),
                rule.split_whitespace().next().unwrap()
            )
        })
        .collect()
}

#[test]
fn eight_bit_constructor_prints_hello_world() {
    let bus = [
        ["lcd.D0", "nano.D9"],
        ["lcd.D1", "nano.D8"],
        ["lcd.D2", "nano.D7"],
        ["lcd.D3", "nano.D6"],
        ["lcd.D4", "nano.D5"],
        ["lcd.D5", "nano.D4"],
        ["lcd.D6", "nano.D3"],
        ["lcd.D7", "nano.D2"],
    ];
    let mut live = open(
        "packages/engine/tests/firmware/sketch/liquidcrystal_8bit.hex",
        &bus,
        true,
    );
    ok(&mut live, "step 1500ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
    ok(&mut live, "expect @lcd.text line 1 \"1\"");
    ok(&mut live, "step 1000ms");
    ok(&mut live, "expect @lcd.text line 1 \"2\"");
    // The Nano starts the sketch about 66 ms after power-on, after the LCD's 15 ms wait, so the
    // constructor's own begin breaks no rule, as in the 4-bit Block.
    assert_eq!(rules(&mut live), [] as [&str; 0]);
}

#[test]
fn an_open_v0_leaves_the_glass_blank_and_warns_contrast() {
    let mut live = open("blocks/nano-lcd1602/build/hello.ino.hex", &BUS4, false);
    ok(&mut live, "step 1500ms");
    let (v0, vdd) = (volts(&mut live, "V0"), volts(&mut live, "VDD"));
    assert!(
        vdd - v0 < 0.01,
        "the bias ladder holds an open V0 at VDD, {v0} of {vdd} V"
    );
    ok(&mut live, "expect @lcd.backlight lit");
    ok(&mut live, "expect @lcd.text line 0 \"\"");
    ok(&mut live, "expect @lcd.text line 1 \"\"");
    assert_eq!(rules(&mut live), ["chip.protocol contrast"]);
}

/// A knob turned to its blank end is a setting, not a fault of the build. The line still says why
/// the glass is blank, and the text is back when the knob is.
#[test]
fn a_contrast_knob_at_its_end_is_a_line_to_check_and_no_problem() {
    let mut live = open(HELLO, &BUS4, true);
    ok(&mut live, "step 1500ms");
    ok(&mut live, "set @trim.position 0.9");
    let step = live.run(
        &Command::parse("step 100ms", Path::new(""))
            .unwrap()
            .unwrap(),
    );
    let groups: Vec<_> = step.warnings().iter().map(|d| d.group()).collect();
    assert_eq!(groups, [Some(Group::Margin)], "{}", step.text());
    ok(&mut live, "expect @lcd.text line 0 \"\"");
    assert_eq!(rules(&mut live), ["chip.protocol contrast_knob"]);
    let reply = live.run(&Command::parse("snapshot", Path::new("")).unwrap().unwrap());
    let found = reply.json()["data"]["diagnostics"][0].clone();
    assert!(
        found["margin"]["fix"]
            .as_str()
            .is_some_and(|fix| fix.contains("contrast knob")),
        "{found}"
    );
    ok(&mut live, "set @trim.position 0.1");
    ok(&mut live, "step 100ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
}

/// A trimmer whose track never reaches VSS blanks the glass at every turn, so it is the wiring.
#[test]
fn a_contrast_knob_with_no_way_to_ground_is_a_problem() {
    let mut wires = BUS4.to_vec();
    wires.extend([
        ["trim.a", "nano.5V"],
        ["trim.b", "nano.5V"],
        ["trim.wiper", "lcd.V0"],
    ]);
    let extra = json!({ "trim": { "type": "trimmer-3362p", "resistance": "10k" } });
    let mut live = open_with(HELLO, &wires, false, &SUPPLY, extra);
    ok(&mut live, "step 1500ms");
    ok(&mut live, "expect @lcd.text line 0 \"\"");
    assert_eq!(rules(&mut live), ["chip.protocol contrast"]);
}

/// Only a knob that sets `V0` by itself can bring the text back. `V0` shorted to a rail stays
/// blank at every turn, and so does one a small resistor pulls to `VDD`.
#[test]
fn a_contrast_knob_that_cannot_move_v0_is_a_problem() {
    let shorted = |wires: &[[&'static str; 2]], extra: Value| {
        let mut all = BUS4.to_vec();
        all.extend_from_slice(wires);
        let mut live = open_with(HELLO, &all, true, &SUPPLY, extra);
        ok(&mut live, "step 200ms");
        ok(&mut live, "expect @lcd.text line 0 \"\"");
        let mut rules = rules(&mut live);
        rules.retain(|rule| rule.starts_with("chip.protocol"));
        rules
    };
    let resistor = |ohms: &str| json!({ "r2": { "type": "resistor-axial", "resistance": ohms } });
    let pulled = [["r2.a", "nano.5V"], ["r2.b", "lcd.V0"]];
    for (wires, extra) in [
        (&[["lcd.V0", "nano.5V"]][..], json!({})),
        (&[["lcd.V0", "nano.3V3"]][..], json!({})),
        (&pulled[..], resistor("10")),
    ] {
        assert_eq!(
            shorted(wires, extra),
            ["chip.protocol contrast"],
            "{wires:?}"
        );
    }
}

/// A resistor or a capacitor beside the knob leaves it in charge of `V0`.
#[test]
fn a_contrast_knob_with_a_resistor_and_a_capacitor_on_v0_is_still_a_knob() {
    let mut wires = BUS4.to_vec();
    wires.extend([
        ["r2.a", "nano.5V"],
        ["r2.b", "lcd.V0"],
        ["c1.a", "lcd.V0"],
        ["c1.b", "nano.GND"],
    ]);
    let extra = json!({
        "r2": { "type": "resistor-axial", "resistance": "4.7k" },
        "c1": { "type": "capacitor-ceramic-disc", "capacitance": "100n" },
    });
    let mut live = open_with(HELLO, &wires, true, &SUPPLY, extra);
    ok(&mut live, "set @trim.position 0.9");
    ok(&mut live, "step 200ms");
    ok(&mut live, "expect @lcd.text line 0 \"\"");
    assert_eq!(rules(&mut live), ["chip.protocol contrast_knob"]);
    ok(&mut live, "set @trim.position 0.01");
    ok(&mut live, "step 100ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
}

/// So does a resistor between the wiper and `V0`.
#[test]
fn a_contrast_knob_behind_a_resistor_is_still_a_knob() {
    let mut wires = BUS4.to_vec();
    wires.extend([
        ["trim.a", "nano.GND"],
        ["trim.b", "nano.5V"],
        ["trim.wiper", "r2.a"],
        ["r2.b", "lcd.V0"],
    ]);
    let extra = json!({
        "trim": { "type": "trimmer-3362p", "resistance": "10k", "position": 0.9 },
        "r2": { "type": "resistor-axial", "resistance": "1k" },
    });
    let mut live = open_with(HELLO, &wires, false, &SUPPLY, extra);
    ok(&mut live, "step 200ms");
    ok(&mut live, "expect @lcd.text line 0 \"\"");
    assert_eq!(rules(&mut live), ["chip.protocol contrast_knob"]);
    ok(&mut live, "set @trim.position 0.01");
    ok(&mut live, "step 100ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
}

/// A Nano on USB, and the display and its `knob` at the blank end on a supply of `volts`, with
/// `wires` and `extra` parts beside them.
fn on_supply(volts: Value, knob: &str, wires: &[[&str; 2]], extra: Value) -> Live {
    let supply = json!({
        "format": 4,
        "part": "test-supply",
        "version": "0.1.0",
        "title": "Test supply",
        "license": "MIT OR Apache-2.0",
        "pins": { "pos": [1], "neg": [2] },
        "model": {
            "kind": "voltage_source",
            "voltage": volts,
            "pins": { "p": "pos", "n": "neg" },
        },
    });
    let mut parts = json!({
        "src": { "type": "./supply.jsonc" },
        "trim": { "type": "trimmer-3362p", "resistance": knob, "position": 0.9 },
    });
    for (name, part) in extra.as_object().unwrap() {
        parts[name] = part.clone();
    }
    let mut all = BUS4.to_vec();
    all.extend([
        ["src.neg", "nano.GND"],
        ["trim.a", "nano.GND"],
        ["trim.b", "src.pos"],
        ["trim.wiper", "lcd.V0"],
    ]);
    all.extend_from_slice(wires);
    open_files(
        HELLO,
        &all,
        false,
        &[["lcd.VSS", "nano.GND"], ["lcd.VDD", "src.pos"]],
        parts,
        vec![("supply.jsonc".into(), supply.to_string().into_bytes())],
    )
}

fn at_volts(volts: f64) -> Value {
    json!({ "value": volts, "unit": "V", "source": "user" })
}

/// A supply that climbs from 0 V to 5 V over `ms`, one step a millisecond.
fn climbing(ms: u64) -> Value {
    let events: Vec<Value> = (1..=ms)
        .map(|at| {
            json!({
                "t_ps": at * 1_000_000_000,
                "level": at_volts(5.0 * at as f64 / ms as f64),
            })
        })
        .collect();
    json!({ "kind": "steps", "initial": at_volts(0.0), "events": events })
}

/// The `chip.protocol` rules of [`rules`] that name the contrast.
fn contrast_rules(live: &mut Live) -> Vec<String> {
    let mut rules = rules(live);
    rules.retain(|rule| rule.starts_with("chip.protocol contrast"));
    rules
}

/// The display's `VDD` when it first reads on, in steps of 10 ms, `steps` at most.
fn display_on_at(live: &mut Live, steps: usize) -> f64 {
    for _ in 0..steps {
        ok(live, "step 10ms");
        if get(live, "@lcd.display.screen")["value"]["on"] == true {
            return volts(live, "VDD");
        }
    }
    panic!("the display never turned on");
}

/// `VDD - V0` cannot pass `VDD`, so under the glass's 3.0 V no turn of the knob shows text.
#[test]
fn a_contrast_knob_on_a_supply_too_low_for_the_glass_is_a_problem() {
    let mut live = on_supply(at_volts(2.8), "10k", &[], json!({}));
    ok(&mut live, "step 200ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast"]);
    for position in ["0.01", "0.0001"] {
        ok(&mut live, &format!("set @trim.position {position}"));
        ok(&mut live, "step 50ms");
        ok(&mut live, "expect @lcd.text line 0 \"\"");
    }
}

/// At 3.3 V the knob alone still takes `V0` low enough. With 470 ohm from the supply to `V0`,
/// which 5 V has the room for, its end does not.
#[test]
fn a_contrast_knob_at_3v3_is_judged_with_what_pulls_on_v0() {
    let mut live = on_supply(at_volts(3.3), "10k", &[], json!({}));
    ok(&mut live, "step 200ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast_knob"]);
    ok(&mut live, "set @trim.position 0.01");
    ok(&mut live, "step 50ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");

    let pulled = [["r2.a", "src.pos"], ["r2.b", "lcd.V0"]];
    let resistor = json!({ "r2": { "type": "resistor-axial", "resistance": "470" } });
    let mut live = on_supply(at_volts(3.3), "10k", &pulled, resistor.clone());
    ok(&mut live, "step 200ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast"]);
    ok(&mut live, "set @trim.position 0.01");
    ok(&mut live, "step 50ms");
    ok(&mut live, "expect @lcd.text line 0 \"\"");

    let mut live = on_supply(at_volts(5.0), "10k", &pulled, resistor);
    ok(&mut live, "step 200ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast_knob"]);
}

/// The whole build on a supply that climbs to 5 V. The Nano starts at its brown-out level and
/// turns the display on while the supply is still under what the glass needs.
#[test]
fn a_contrast_knob_on_a_supply_still_climbing_to_5v_is_a_knob() {
    let mut live = on_supply(
        climbing(3000),
        "10k",
        &[["src.pos", "nano.5V"]],
        json!({ "usb": null }),
    );
    let on_at = display_on_at(&mut live, 250);
    assert!((2.7..3.0).contains(&on_at), "it turned on at {on_at} V");
    ok(&mut live, "step 1500ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast_knob"]);
    ok(&mut live, "set @trim.position 0.1");
    ok(&mut live, "step 100ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
}

/// A reset starts the sketch again, so its display-on can land while the display's supply
/// climbs. On a steady 5 V a press changes nothing.
#[test]
fn a_reset_press_leaves_a_contrast_knob_a_knob() {
    let mut live = on_supply(climbing(3000), "10k", &[], json!({}));
    ok(&mut live, "step 160ms");
    ok(&mut live, "press @nano.sw_reset");
    ok(&mut live, "step 5ms");
    ok(&mut live, "release @nano.sw_reset");
    // The bootloader waits about 1.5 s for an upload before it starts the sketch.
    let on_at = display_on_at(&mut live, 300);
    assert!((2.7..3.0).contains(&on_at), "it turned on at {on_at} V");
    ok(&mut live, "step 1500ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast_knob"]);

    let mut live = on_supply(at_volts(5.0), "10k", &[], json!({}));
    ok(&mut live, "step 200ms");
    ok(&mut live, "press @nano.sw_reset");
    ok(&mut live, "step 50ms");
    ok(&mut live, "release @nano.sw_reset");
    ok(&mut live, "step 1800ms");
    assert_eq!(contrast_rules(&mut live), ["chip.protocol contrast_knob"]);
}

/// A reset lets go of the whole bus. The LCD's pull-ups raise RS and the data while E stays
/// where it was, which is no bus cycle, so the reset button breaks no timing at any moment.
#[test]
fn the_reset_button_breaks_no_bus_timing() {
    let mut live = open(HELLO, &BUS4, true);
    ok(&mut live, "step 251ms");
    for _ in 0..12 {
        ok(&mut live, "press @nano.sw_reset");
        ok(&mut live, "step 7300us");
        let e = volts(&mut live, "E");
        assert!((1.0..3.5).contains(&e), "E floats in reset, at {e} V");
        ok(&mut live, "release @nano.sw_reset");
        ok(&mut live, "step 97100us");
    }
    assert_eq!(rules(&mut live), [] as [&str; 0]);
    ok(&mut live, "step 2000ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
    assert_eq!(rules(&mut live), [] as [&str; 0]);
}

/// The glass's pixel origin of the character cell at `row` and `col`, and its dot pitch: 2 by 2
/// pixel dots on a 3 px pitch, 14 by 23 px cells 4 px apart across and 6 px apart down, from an
/// 18 px and 8 px margin.
fn cell(row: usize, col: usize) -> (usize, usize) {
    (18 + col * 18, 8 + row * 29)
}

/// Whether the screen art shows dot `dot_row`, `dot_col` of the cell at `row`, `col`.
fn dot(rows: &[String], row: usize, col: usize, dot_row: usize, dot_col: usize) -> bool {
    let (x, y) = cell(row, col);
    rows[y + dot_row * 3].as_bytes()[x + dot_col * 3] == b'#'
}

#[test]
fn the_screen_reading_shows_the_glyphs_on_the_lit_glass() {
    let mut live = open(HELLO, &BUS4, true);
    ok(&mut live, "step 1500ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
    let rows = screen(&mut live);
    // The A00 ROM's `h` (Table 4, p. 17), five dots a row, top row first.
    let h = [
        0b10000, 0b10000, 0b10110, 0b11001, 0b10001, 0b10001, 0b10001, 0b00000,
    ];
    for (dot_row, bits) in h.iter().enumerate() {
        for dot_col in 0..5 {
            let on = bits >> (4 - dot_col) & 1 != 0;
            assert_eq!(
                dot(&rows, 0, 0, dot_row, dot_col),
                on,
                "dot {dot_row},{dot_col} of h:\n{}",
                rows.join("\n")
            );
        }
    }
    // A space shows no dot, and neither does the glass between the cells.
    assert!((0..8).all(|r| (0..5).all(|c| !dot(&rows, 0, 15, r, c))));
    assert_eq!(rows[0].as_bytes()[0], b'.');
}

#[test]
fn stock_blink_alternates_the_cursor_cell_at_the_sheet_rate() {
    let mut live = open(BLINK, &BUS4, true);
    // The loop runs noBlink(), waits 3 s, runs blink() and waits 3 s, so B = 1 from about 3 s to
    // 6 s. The cursor sits after "hello, world!", on row 0, column 13.
    ok(&mut live, "step 4000ms");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
    let mut glasses = vec![screen(&mut live)];
    for step in [120, 130, 130] {
        ok(&mut live, &format!("step {step}ms"));
        glasses.push(screen(&mut live));
    }
    assert!(
        glasses.windows(2).any(|pair| pair[0] != pair[1]),
        "the glass is the same at 4.0, 4.12, 4.25 and 4.38 s"
    );
    // Sampled every 10 ms from 4.5 s to 5.9 s, the cell switches between all dots and its
    // character, a space, every 409.6 ms x 250 / 270 = 379.3 ms (p. 26).
    ok(&mut live, "step 120ms");
    let mut switches = Vec::new();
    let mut last = None;
    for k in 0..140 {
        let rows = screen(&mut live);
        let block = (0..8).all(|r| (0..5).all(|c| dot(&rows, 0, 13, r, c)));
        let blank = (0..8).all(|r| (0..5).all(|c| !dot(&rows, 0, 13, r, c)));
        assert!(block || blank, "the cell shows a block or a space");
        if last.is_some_and(|was| was != block) {
            switches.push(4500 + k * 10);
        }
        last = Some(block);
        ok(&mut live, "step 10ms");
    }
    assert!(switches.len() >= 3, "{switches:?}");
    for pair in switches.windows(2) {
        let gap = pair[1] - pair[0];
        assert!((370..=390).contains(&gap), "{switches:?}");
    }
    // Once blink() is undone, at about 6 s, the cell holds its space.
    ok(&mut live, "step 700ms");
    let rows = screen(&mut live);
    assert!((0..8).all(|r| (0..5).all(|c| !dot(&rows, 0, 13, r, c))));
}

#[test]
fn the_backlight_reads_lit_from_its_led_with_vdd_open_or_reversed() {
    let open_vdd: &[[&str; 2]] = &[["lcd.VSS", "nano.GND"]];
    let reversed: &[[&str; 2]] = &[["lcd.VSS", "nano.5V"], ["lcd.VDD", "nano.GND"]];
    for supply in [open_vdd, reversed] {
        let mut live = open_with(HELLO, &BUS4, true, supply, json!({}));
        ok(&mut live, "step 1500ms");
        let amps = get(&mut live, "@r1.i");
        let amps = amps["value"].as_f64().unwrap_or_else(|| panic!("{amps}"));
        assert!(amps > 2e-3, "{supply:?}: the LED path carries {amps} A");
        ok(&mut live, "expect @lcd.backlight lit");
        ok(&mut live, "expect @lcd.text line 0 \"\"");
    }
}

#[test]
fn a_supply_under_the_module_minimum_still_runs_and_warns_low_supply() {
    // 220 ohm in VDD drops the 5V rail to about 4.65 V: past the controller's 4.5 V, under the
    // module's 4.7 V minimum (Vishay LCD-016N002B p. 1).
    let supply: &[[&str; 2]] = &[
        ["lcd.VSS", "nano.GND"],
        ["r2.a", "nano.5V"],
        ["r2.b", "lcd.VDD"],
    ];
    let extra = json!({ "r2": { "type": "resistor-axial", "resistance": "220" } });
    let mut live = open_with(HELLO, &BUS4, true, supply, extra);
    ok(&mut live, "step 1500ms");
    let vdd = volts(&mut live, "VDD") - volts(&mut live, "VSS");
    assert!((4.5..4.7).contains(&vdd), "VDD is {vdd} V");
    ok(&mut live, "expect @lcd.text line 0 \"hello, world!\"");
    let rules = rules(&mut live);
    assert!(
        rules
            .iter()
            .any(|rule| rule == "chip.supply_low lcd.display"),
        "{rules:?}"
    );
}

#[test]
fn the_init_warnings_say_which_writes_ran_and_which_were_dropped() {
    // VDD comes up through a button pressed at 60 ms, about 6 ms before the Nano starts the
    // sketch. The constructor's first writes land inside the LCD's 10 ms reset busy time and are
    // dropped, and the ones after 10 ms run before its 15 ms wait is over.
    let supply = [
        ["lcd.VSS", "nano.GND"],
        ["sw.a", "nano.5V"],
        ["sw.b", "lcd.VDD"],
    ];
    let extra = json!({ "sw": { "type": "tactile-switch-6mm" } });
    let mut live = open_with(HELLO, &BUS4, true, &supply, extra);
    ok(&mut live, "step 60ms");
    ok(&mut live, "press @sw");
    ok(&mut live, "step 1440ms");
    let messages = messages(&mut live);
    let busy = messages
        .iter()
        .find(|m| m.contains("breaking rule init_busy"))
        .unwrap_or_else(|| panic!("{messages:?}"));
    assert!(busy.contains("dropped"), "{busy}");
    let wait = messages
        .iter()
        .find(|m| m.contains("breaking rule init_wait"))
        .unwrap_or_else(|| panic!("{messages:?}"));
    assert!(!wait.contains("dropped") && wait.contains("ran"), "{wait}");
}
