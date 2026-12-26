//! A MAX7219 matrix outside its sheet's guarantee. 3.3 V logic on its 5 V inputs runs as a
//! typical part would and warns each pin once with the card's fix, odds and first sign. A
//! supply just over its minimum runs clean and shows `near`. The build sheet lists both on the
//! bench with their fix, and names a buffer the build places as the part that keeps it in spec.

use crate::live;

use std::fs;
use std::path::Path;

use live::{common, orbe};
use serde_json::{Value, json};

fn volts(value: f64) -> Value {
    json!({ "value": value, "unit": "V", "source": "user" })
}

/// A local source part `name` whose voltage is `voltage`, by its path in a scene.
fn source(root: &Path, name: &str, voltage: Value) -> String {
    let doc = json!({
        "format": 4,
        "part": name,
        "version": "0.0.1",
        "title": name,
        "summary": "Ideal source with a fixed waveform.",
        "tags": ["test"],
        "license": "MIT OR Apache-2.0",
        "docs": {},
        "real": { "generic": true, "maker": null, "number": null, "datasheet": "test" },
        "pins": { "pos": [1], "neg": [2] },
        "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" }, "voltage": voltage }
    });
    let dir = root.join("_parts").join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("part.jsonc"),
        serde_json::to_string_pretty(&doc).unwrap(),
    )
    .unwrap();
    format!("./_parts/{name}")
}

/// A 3.3 V logic line that flips every `period_us`, from low, ten times.
fn logic(root: &Path, name: &str, period_us: u64) -> String {
    let events: Vec<Value> = (1..=10)
        .map(|i| json!({ "t_ps": i * period_us * 1_000_000, "level": volts(if i % 2 == 1 { 3.3 } else { 0.0 }) }))
        .collect();
    source(
        root,
        name,
        json!({ "kind": "steps", "initial": volts(0.0), "events": events }),
    )
}

/// A project with `parts` and `wires` beside a 5 V or `supply` V source `psu` and a MAX7219
/// matrix `matrix`, and `test` as its one test.
fn project(supply: f64, parts: Value, wires: Value, test: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let psu = source(
        dir.path(),
        "psu",
        json!({ "kind": "step", "initial": volts(supply), "final": volts(supply), "at_ps": 1 }),
    );
    let mut all = json!({ "psu": { "type": psu }, "matrix": { "type": "max7219-matrix-8x8" } });
    for (name, part) in parts.as_object().unwrap() {
        all[name] = part.clone();
    }
    let mut every = vec![
        json!(["psu.pos", "matrix.VCC"]),
        json!(["psu.neg", "matrix.GND"]),
    ];
    every.extend(wires.as_array().unwrap().iter().cloned());
    let scene = json!({ "format": 1, "parts": all, "wires": every, "ground": "matrix.GND" });
    fs::write(
        dir.path().join("scene.jsonc"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    // The project file lets `orbe test` keep the record the build sheet reads.
    fs::write(
        dir.path().join("orbe.jsonc"),
        r#"{ "format": 1, "parts": {} }"#,
    )
    .unwrap();
    let tests = dir.path().join("tests");
    fs::create_dir_all(&tests).unwrap();
    fs::write(tests.join("run.test"), test).unwrap();
    dir
}

/// Three 3.3 V lines `din`, `clk` and `cs`, by their sources' paths.
fn lines(root: &Path) -> Value {
    json!({
        "din": { "type": logic(root, "din", 200) },
        "clk": { "type": logic(root, "clk", 100) },
        "cs": { "type": logic(root, "cs", 300) },
    })
}

#[test]
fn three_volt_logic_runs_typical_and_warns_each_pin_once_with_the_cards_fix() {
    let dir = tempfile::tempdir().unwrap();
    let parts = lines(dir.path());
    let wires = json!([
        ["din.pos", "matrix.DIN"],
        ["din.neg", "matrix.GND"],
        ["clk.pos", "matrix.CLK"],
        ["clk.neg", "matrix.GND"],
        ["cs.pos", "matrix.CS"],
        ["cs.neg", "matrix.GND"],
    ]);
    let test = "open\nstep 4ms\nexpect warning chip.input_level @matrix.DIN\n\
expect warning chip.input_level @matrix.CLK\nexpect warning chip.input_level @matrix.CS\n";
    let project = project(5.0, parts, wires, test);
    for part in ["din", "clk", "cs"] {
        fs::rename(
            dir.path().join("_parts").join(part),
            project.path().join("_parts").join(part),
        )
        .unwrap();
    }

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    // The step lists the three pins' warnings as one, each with its own time, and the card's fix
    // and odds once.
    let step = run.stdout.split("tests/run.test:3>").next().unwrap();
    assert!(
        step.contains("warning[chip.input_level] matrix.CLK, and likewise matrix.DIN (0.4ms) and matrix.CS (0.6ms), held 3.3 V at 0.2ms"),
        "{}",
        run.stdout
    );
    assert!(
        step.contains("orbe runs a typical part, which reads it as high, switching near 2.65 V rising and 1.65 V falling"),
        "{}",
        run.stdout
    );
    let fix = "fix: (small) Drive DIN, CLK and LOAD through a 74AHCT125 on the matrix's 5 V supply";
    assert_eq!(step.matches(fix).count(), 1, "{}", run.stdout);
    assert!(
        step.contains("odds: orbe has no data on how often this fails"),
        "{}",
        run.stdout
    );
    let verdict = run.stdout.split("Build scene.jsonc").nth(1).unwrap();
    for pin in ["matrix.DIN", "matrix.CLK", "matrix.CS"] {
        let warned = format!("warning[chip.input_level] {pin} held 3.3 V");
        assert_eq!(
            verdict.matches(&warned).count(),
            1,
            "{warned}\n{}",
            run.stdout
        );
    }

    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert_eq!(
        sheet
            .stdout
            .matches("- warning[chip.input_level] matrix.")
            .count(),
        3,
        "{}",
        sheet.stdout
    );
    assert!(
        sheet
            .stdout
            .contains("  - First sign: Stray, missing or shifted dots"),
        "{}",
        sheet.stdout
    );
    assert!(
        !sheet.stdout.contains("keep the build in spec"),
        "{}",
        sheet.stdout
    );
}

#[test]
fn a_supply_just_over_its_minimum_runs_clean_and_the_bench_lists_it_near() {
    let wires = json!([
        ["matrix.DIN", "matrix.GND"],
        ["matrix.CLK", "matrix.GND"],
        ["matrix.CS", "matrix.GND"],
    ]);
    let test = "open\nstep 5ms\nexpect @matrix.VCC > 4V\nexpect no diagnostics\n";
    let project = project(4.2, json!({}), wires, test);

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(
            "near matrix.VCC held 4.2 V, within 5% of the limit, over its minimum of 4 V"
        ),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("1 passed, 0 failed"), "{}", run.stdout);
    let tested = orbe(project.path(), &["test", "--json", "-v"]).json();
    let near: Vec<&Value> = tested["data"]["tests"][0]["replies"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["reply"]["data"]["near"].as_array())
        .flatten()
        .collect();
    assert_eq!(near.len(), 1, "{tested}");
    assert_eq!(near[0]["refs"][0], "matrix.VCC", "{tested}");
    assert_eq!(near[0]["limit"], "supply_min", "{tested}");
    assert_eq!(near[0]["inside"], false, "{tested}");

    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains(
            "- near matrix.VCC held 4.2 V, within 5% of the limit, over its minimum of 4 V\n  - Fix: It runs in spec. Check on the bench that the supply stays over 4 V under load. If it sags, feed the part from a stiffer supply or with shorter wires. Past it, the fix is: (free) Power V+ from the 5 V supply."
        ),
        "{}",
        sheet.stdout
    );
    // The test's own one-sided threshold, 4 V, sits 5% under the reading too.
    assert!(
        sheet.stdout.contains(
            "- near matrix.VCC read 4.2 V, within 5% of the test's threshold, `expect @matrix.VCC > 4V` on tests/run.test:3\n  - Fix: It passes. Check the reading on the bench"
        ),
        "{}",
        sheet.stdout
    );
    let data = orbe(project.path(), &["sheet", "--only", "bench", "--json"]).json();
    let near = &data["data"]["bench"]["near"][0];
    assert_eq!(near["code"], "rating.supply_low", "{data}");
    assert_eq!(near["limit"], "supply_min", "{data}");
    assert_eq!(near["refs"][0], "matrix.VCC", "{data}");
    let test = &data["data"]["bench"]["near"][1];
    assert_eq!(test["code"], "expect", "{data}");
    assert_eq!(test["limit"], "test", "{data}");
    assert_eq!(test["line"], 3, "{data}");
}

#[test]
fn a_bracket_pair_has_no_threshold_to_come_near() {
    let wires = json!([
        ["matrix.DIN", "matrix.GND"],
        ["matrix.CLK", "matrix.GND"],
        ["matrix.CS", "matrix.GND"],
    ]);
    let test = "open\nstep 5ms\nexpect @matrix.VCC > 4.9V\nexpect @matrix.VCC < 5.1V\n";
    let project = project(5.0, json!({}), wires, test);

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    // The step reply agrees with the verdict: neither end is near.
    assert!(!run.stdout.contains("near its threshold"), "{}", run.stdout);
    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        !sheet.stdout.contains("test's threshold"),
        "{}",
        sheet.stdout
    );
}

/// A test that holds a 3.3 V line high, then low, checks `> 3.1V` and then `< 1V`. The two make
/// no range, so the first is a one-sided threshold and stays near, as it does in a test that
/// checks it alone.
#[test]
fn a_check_one_way_then_the_other_keeps_its_near() {
    let dir = tempfile::tempdir().unwrap();
    let parts = json!({ "lvl": { "type": logic(dir.path(), "lvl", 2000) } });
    let wires = json!([
        ["lvl.neg", "matrix.GND"],
        ["matrix.DIN", "matrix.GND"],
        ["matrix.CLK", "matrix.GND"],
        ["matrix.CS", "matrix.GND"]
    ]);
    let test = "open\nstep 3ms\nexpect @lvl.pos > 3.1V\nstep 2ms\nexpect @lvl.pos < 1V\n";
    let project = project(5.0, parts, wires, test);
    fs::rename(
        dir.path().join("_parts/lvl"),
        project.path().join("_parts/lvl"),
    )
    .unwrap();
    fs::write(
        project.path().join("tests/alone.test"),
        "open\nstep 3ms\nexpect @lvl.pos > 3.1V\n",
    )
    .unwrap();

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let verdict = run.stdout.split("Build scene.jsonc").nth(1).unwrap();
    for file in ["tests/run.test:3", "tests/alone.test:3"] {
        let near = format!(
            "near         lvl.pos read 3.3 V, within 6.45% of the test's threshold, `expect @lvl.pos > 3.1V` on {file}"
        );
        assert!(verdict.contains(&near), "{near}\n{}", run.stdout);
    }
    assert!(
        !verdict.contains("`expect @lvl.pos < 1V`"),
        "{}",
        run.stdout
    );
}

#[test]
fn a_buffer_the_build_places_keeps_the_matrix_in_spec() {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = lines(dir.path());
    parts["buf"] = json!({ "type": "ahct125-dip14" });
    let wires = json!([
        ["din.pos", "buf.A1"],
        ["buf.Y1", "matrix.DIN"],
        ["clk.pos", "buf.A2"],
        ["buf.Y2", "matrix.CLK"],
        ["cs.pos", "buf.A3"],
        ["buf.Y3", "matrix.CS"],
        ["din.neg", "matrix.GND"],
        ["clk.neg", "matrix.GND"],
        ["cs.neg", "matrix.GND"],
        ["buf.VCC", "matrix.VCC"],
        ["buf.GND", "matrix.GND"],
        ["buf.OE1", "matrix.GND"],
        ["buf.OE2", "matrix.GND"],
        ["buf.OE3", "matrix.GND"],
        ["buf.OE4", "matrix.GND"],
        ["buf.A4", "matrix.GND"],
    ]);
    let test = "open\nstep 4ms\nexpect no diagnostics\n";
    let project = project(5.0, parts, wires, test);
    for part in ["din", "clk", "cs"] {
        fs::rename(
            dir.path().join("_parts").join(part),
            project.path().join("_parts").join(part),
        )
        .unwrap();
    }

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("chip.input_level"), "{}", run.stdout);

    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains("These parts keep the build in spec:\n\n- `buf` (ahct125-dip14) keeps `matrix` CLK, CS and DIN in spec. Drive DIN, CLK and LOAD through a 74AHCT125"),
        "{}",
        sheet.stdout
    );
    assert!(
        sheet
            .stdout
            .contains("The shortcut leaves it out, and orbe then warns `chip.input_level`."),
        "{}",
        sheet.stdout
    );
}

/// The project of [`a_buffer_the_build_places_keeps_the_matrix_in_spec`] with `wires` in place
/// of its own, and `test` as its test. The buffer runs on the matrix's supply with its unused
/// inputs and enables grounded.
fn buffered(wires: Value, test: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let mut parts = lines(dir.path());
    parts["buf"] = json!({ "type": "ahct125-dip14" });
    let mut every = wires.as_array().unwrap().clone();
    every.extend(
        json!([
            ["din.neg", "matrix.GND"],
            ["clk.neg", "matrix.GND"],
            ["cs.neg", "matrix.GND"],
            ["buf.VCC", "matrix.VCC"],
            ["buf.GND", "matrix.GND"],
            ["buf.OE1", "matrix.GND"],
            ["buf.OE2", "matrix.GND"],
            ["buf.OE3", "matrix.GND"],
            ["buf.OE4", "matrix.GND"],
            ["buf.A4", "matrix.GND"],
        ])
        .as_array()
        .unwrap()
        .iter()
        .cloned(),
    );
    let project = project(5.0, parts, Value::Array(every), test);
    for part in ["din", "clk", "cs"] {
        fs::rename(
            dir.path().join("_parts").join(part),
            project.path().join("_parts").join(part),
        )
        .unwrap();
    }
    project
}

/// A buffer that carries nothing, with every input and enable grounded, beside a matrix whose
/// CLK and CS are tied to ground too. The buffer's supply and ground pins share nets with the
/// matrix's, but carry no signal, so the buffer keeps nothing in spec.
#[test]
fn a_buffers_supply_and_ground_pins_keep_nothing_in_spec() {
    let dir = tempfile::tempdir().unwrap();
    let parts = json!({
        "din": { "type": source(dir.path(), "din", json!({ "kind": "step", "initial": volts(3.3), "final": volts(3.3), "at_ps": 1 })) },
        "buf": { "type": "ahct125-dip14" },
    });
    let mut wires = vec![
        json!(["din.pos", "matrix.DIN"]),
        json!(["din.neg", "matrix.GND"]),
        json!(["matrix.CLK", "matrix.GND"]),
        json!(["matrix.CS", "matrix.GND"]),
        json!(["buf.VCC", "matrix.VCC"]),
        json!(["buf.GND", "matrix.GND"]),
    ];
    for pin in ["OE1", "OE2", "OE3", "OE4", "A1", "A2", "A3", "A4"] {
        wires.push(json!([format!("buf.{pin}"), "matrix.GND"]));
    }
    let test = "open\nstep 20ms\nexpect warning chip.input_level @matrix.DIN\n";
    let project = project(5.0, parts, Value::Array(wires), test);
    fs::rename(
        dir.path().join("_parts/din"),
        project.path().join("_parts/din"),
    )
    .unwrap();

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let data = orbe(project.path(), &["sheet", "--only", "bench", "--json"]).json();
    assert_eq!(data["data"]["bench"]["keeps"], json!([]), "{data}");
}

/// A 3.3 V level fed through a 1N4007 into the 5 V matrix's DIN, with nothing else on DIN, is
/// driven: the diode is its path to a rail. It warns alone, and it still warns beside a
/// DevKitC-1 that shares only the supply and ground, whose off pins sit on nets of their own.
#[test]
fn a_level_through_a_diode_warns_beside_a_board_off_its_net() {
    for board in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut parts = json!({
            "lvl": { "type": source(dir.path(), "lvl", json!({ "kind": "step", "initial": volts(0.0), "final": volts(3.3), "at_ps": 1_000_000_000u64 })) },
            "d1": { "type": "diode-1n4007" },
        });
        let mut wires = vec![
            json!(["lvl.pos", "d1.anode"]),
            json!(["d1.cathode", "matrix.DIN"]),
            json!(["lvl.neg", "matrix.GND"]),
            json!(["matrix.CLK", "matrix.GND"]),
            json!(["matrix.CS", "matrix.GND"]),
        ];
        if board {
            parts["board"] = json!({
                "type": "esp32s3-devkitc-1",
                "app": "build/bme280.ino.bin",
                "partitions": "build/bme280.ino.partitions.bin",
            });
            wires.push(json!(["psu.pos", "board.5V"]));
            wires.push(json!(["board.GND", "matrix.GND"]));
        }
        let test = "open\nstep 30ms\nexpect warning chip.input_level @matrix.DIN\n";
        let project = project(5.0, parts, Value::Array(wires), test);
        fs::rename(
            dir.path().join("_parts/lvl"),
            project.path().join("_parts/lvl"),
        )
        .unwrap();
        if board {
            common::copy_dir(
                &common::repo().join("blocks/devkitc-bme280/build"),
                &project.path().join("build"),
            );
        }

        let run = orbe(project.path(), &["test", "-v"]);
        assert_eq!(run.code, 0, "board {board}: {}{}", run.stdout, run.stderr);
        assert!(
            run.stdout
                .contains("warning[chip.input_level] matrix.DIN held 3.3 V"),
            "board {board}: {}",
            run.stdout
        );
    }
}

#[test]
fn a_buffer_on_some_pins_keeps_only_those_in_spec() {
    let wires = json!([
        ["din.pos", "buf.A1"],
        ["buf.Y1", "matrix.DIN"],
        ["clk.pos", "buf.A2"],
        ["buf.Y2", "matrix.CLK"],
        ["cs.pos", "matrix.CS"],
        ["buf.A3", "matrix.GND"],
    ]);
    let test = "open\nstep 4ms\nexpect warning chip.input_level @matrix.CS\n";
    let project = buffered(wires, test);

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet
            .stdout
            .contains("- warning[chip.input_level] matrix.CS held 3.3 V"),
        "{}",
        sheet.stdout
    );
    assert!(
        sheet
            .stdout
            .contains("- `buf` (ahct125-dip14) keeps `matrix` CLK and DIN in spec."),
        "{}",
        sheet.stdout
    );
    let data = orbe(project.path(), &["sheet", "--only", "bench", "--json"]).json();
    assert_eq!(
        data["data"]["bench"]["keeps"][0]["keeps"],
        json!([{ "refs": ["matrix"], "pins": ["CLK", "DIN"] }]),
        "{data}"
    );
}

/// A Nano fed 5.2 V on its 5V pin, with no USB. The maker's wiring holds the board's USB-serial
/// chip 1.9% under the 5.3 V top of its supply range, so the reading is the maker's to check.
#[test]
fn a_board_rail_the_makers_wiring_drives_is_near() {
    let project = live::project("open\nstep 20ms\nexpect no diagnostics\n");
    let psu = source(
        project.path(),
        "psu",
        json!({ "kind": "step", "initial": volts(5.2), "final": volts(5.2), "at_ps": 1 }),
    );
    let scene = json!({
        "format": 4,
        "parts": {
            "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
            "psu": { "type": psu },
        },
        "nets": { "GND": "nano.GND" },
        "wires": [["psu.pos", "nano.5V"], ["psu.neg", "nano.GND"]],
    });
    fs::write(
        project.path().join("scene.jsonc"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    fs::write(
        project.path().join("orbe.jsonc"),
        r#"{ "format": 1, "parts": {} }"#,
    )
    .unwrap();

    let run = orbe(project.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let near =
        "near nano.5V held 5.2 V, within 1.89% of the limit, under its operating maximum of 5.3 V";
    assert!(run.stdout.contains(near), "{}", run.stdout);
    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains(&format!(
            "- {near}\n  - Fix: It runs in spec. Check on the bench that the supply at this board pin stays under 5.3 V. If it runs higher, feed the pin from a lower supply."
        )),
        "{}",
        sheet.stdout
    );
}

/// A board's 5V pin over the CH340G's 5.3 V operating range warns once and passes, up to the 6 V
/// absolute maximum it and the ATmega328P share. Four AA cells are over the ATmega328P's 5.5 V
/// range too, and the one warning gives the lower limit. At 6.1 V it fails.
#[test]
fn a_board_rail_over_a_chips_operating_range_warns_once_and_passes() {
    for (board, pin) in [("nano-board", "b.5V"), ("uno-board", "b.5V, b.IOREF")] {
        let project = live::project("open\nstep 20ms\nexpect @b.5V > 5V\n");
        let low = source(project.path(), "low", volts(5.4));
        let psu = source(project.path(), "psu", volts(6.1));
        fs::write(
            project.path().join("orbe.jsonc"),
            r#"{ "format": 1, "parts": {} }"#,
        )
        .unwrap();
        let test = |supply: &str| {
            let scene = json!({
                "format": 4,
                "parts": {
                    "b": { "type": board, "firmware": "build/button.ino.hex" },
                    "supply": { "type": supply },
                },
                "nets": { "GND": "b.GND" },
                "wires": [["supply.pos", "b.5V"], ["supply.neg", "b.GND"]],
            });
            fs::write(
                project.path().join("scene.jsonc"),
                serde_json::to_string_pretty(&scene).unwrap(),
            )
            .unwrap();
            orbe(project.path(), &["test", "-v"])
        };

        for (supply, volts) in [(low.as_str(), "5.4"), ("battery-aa-4x", "5.98")] {
            let run = test(supply);
            assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
            let bench = format!(
                "bench        warning[rating.voltage] {pin} reaches {volts} V over the chip's ground, above its 5.3 V maximum operating supply"
            );
            assert!(run.stdout.contains(&bench), "{}", run.stdout);
            // Once as it comes up and once in the verdict.
            assert_eq!(run.stdout.matches("warning[").count(), 2, "{}", run.stdout);
            assert!(!run.stdout.contains("5.5 V"), "{}", run.stdout);
            let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
            assert!(
                sheet
                    .stdout
                    .contains("Fix: Feed this pin from a supply that stays at or under 5.3 V"),
                "{}",
                sheet.stdout
            );
            assert!(!sheet.stdout.contains("runs in spec"), "{}", sheet.stdout);
        }

        let run = test(&psu);
        assert_eq!(run.code, 1, "{}{}", run.stdout, run.stderr);
        assert!(
            run.stdout
                .contains("reaches 6.1 V over the chip's ground, outside its -0.5 V to 6 V rating"),
            "{}",
            run.stdout
        );
    }
}
