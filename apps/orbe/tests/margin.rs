//! A MAX7219 matrix outside its sheet's guarantee. 3.3 V logic on its 5 V inputs runs as a
//! typical part would and warns each pin once with the card's fix, odds and first sign. A
//! supply just over its minimum runs clean and shows `near`. The build sheet lists both on the
//! bench with their fix, and names a buffer the build places as the part that keeps it in spec.

mod live;
#[path = "registry_env.rs"]
mod registry_env;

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
    // The step lists the three pins' warnings as one, with the card's fix and odds once.
    let step = run.stdout.split("tests/run.test:3>").next().unwrap();
    assert!(
        step.contains("warning[chip.input_level] matrix.CLK, and likewise matrix.DIN and matrix.CS, held 3.3 V"),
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
    assert_eq!(near[0]["ref"], "matrix.VCC", "{tested}");
    assert_eq!(near[0]["limit"], "supply_min", "{tested}");
    assert_eq!(near[0]["inside"], false, "{tested}");

    let sheet = orbe(project.path(), &["sheet", "--only", "bench"]);
    assert_eq!(sheet.code, 0, "{}{}", sheet.stdout, sheet.stderr);
    assert!(
        sheet.stdout.contains(
            "- near matrix.VCC held 4.2 V, within 5% of the limit, over its minimum of 4 V\n  - Fix: (free) Power V+ from the 5 V supply."
        ),
        "{}",
        sheet.stdout
    );
    let data = orbe(project.path(), &["sheet", "--only", "bench", "--json"]).json();
    let near = &data["data"]["bench"]["near"][0];
    assert_eq!(near["code"], "rating.supply_low", "{data}");
    assert_eq!(near["limit"], "supply_min", "{data}");
    assert_eq!(near["ref"], "matrix.VCC", "{data}");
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
        sheet.stdout.contains("These parts keep the build in spec:\n\n- `buf` (ahct125-dip14) keeps `matrix` in spec. Drive DIN, CLK and LOAD through a 74AHCT125"),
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
