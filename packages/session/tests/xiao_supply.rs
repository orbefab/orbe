//! What a XIAO ESP32S3 with no USB cable says of each supply on its 3V3 pin.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbe_session::{Files, test};
use serde_json::json;

/// A test that asks for no warning of the board running a sketch from `volts` on 3V3,
/// with nothing else on it.
fn fed(volts: f64) -> test::Report {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let repo = repo.canonicalize().unwrap();
    let fixture = |name: &str| repo.join("packages/scene/tests/fixtures").join(name);
    let supply = json!({
        "format": 5,
        "pins": { "pos": [1], "neg": [2] },
        "model": {
            "kind": "voltage_source",
            "voltage": { "value": volts, "unit": "V", "source": "user" },
            "ratings": { "current": null },
            "pins": { "p": "pos", "n": "neg" },
        },
    });
    let parts = json!({
        "x": { "type": "xiao-esp32s3", "app": "app.bin", "partitions": "partitions.bin" },
        "s": { "type": "./supply.jsonc" },
    });
    let wires = [["s.pos", "x.3V3"], ["s.neg", "x.GND"]];
    let scene = json!({ "format": 4, "parts": parts, "wires": wires, "ground": "x.GND" });
    // A folder with a `block.jsonc` reads the repo's own `parts/`.
    let dir = repo.join("blocks/xiao-supply");
    let files: Vec<(PathBuf, Arc<[u8]>)> = [
        ("block.jsonc", b"{}".to_vec()),
        ("supply.jsonc", supply.to_string().into_bytes()),
        ("scene.jsonc", scene.to_string().into_bytes()),
        (
            "app.bin",
            orbe_scratch::program(&fixture("esp32s3-pin48/app.bin")),
        ),
        (
            "partitions.bin",
            fs::read(fixture("esp32s3-stock-blink/partitions.bin")).unwrap(),
        ),
    ]
    .into_iter()
    .map(|(name, bytes)| (dir.join(name), bytes.into()))
    .collect();
    let commands = "open\nstep 100ms\nget @x.3V3\nget @x.VUSB\nexpect no diagnostics";
    test::run(
        Files::over_disk(files),
        &dir.join("tests/x.test"),
        commands,
        &dir,
    )
}

#[test]
fn a_xiao_runs_from_3_3_v_or_the_3_v_of_two_aa_cells_with_no_warning() {
    for volts in [3.3, 3.0] {
        let report = fed(volts);
        assert!(report.passed(), "{volts} V: {report:#?}");
    }
}

#[test]
fn a_xiao_with_5_v_on_3v3_fails() {
    let report = format!("{:#?}", fed(5.0));
    let named = "x.3V3 reaches 5 V over the chip's ground, outside its -0.3 V to 3.6 V rating";
    assert!(report.contains(named), "{report}");
}
