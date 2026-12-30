//! What a session shows when an HX711 module or bare HX711 chip converts a channel with a missing
//! input wire: the module names its own `A_PLUS` / `B_PLUS` pin (so `expect warning` and `accept`
//! work on it), channel B only stays silent over 2 s (and after a supply cut), and a bare chip
//! names its own `INPA` pin.

use std::path::{Path, PathBuf};

use orbe_session::{Files, test};

fn run_test(scene: &str, script: &str) -> test::Report {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let catalog: Vec<(String, Vec<u8>)> = (orbe_scene::folders_in(&root.join("parts")).into_iter())
        .flat_map(|(id, folder)| {
            (folder.into_iter()).map(move |(path, bytes)| (format!("{id}/{path}"), bytes))
        })
        .collect();
    let files = Files::memory([
        (
            PathBuf::from("proj/block.jsonc"),
            std::fs::read(root.join("blocks/nano-button-led/block.jsonc")).unwrap(),
        ),
        (PathBuf::from("proj/scene.jsonc"), scene.as_bytes().to_vec()),
    ])
    .with_catalog(catalog);
    test::run(
        files,
        Path::new("proj/tests/t.test"),
        script,
        Path::new("proj"),
    )
}

fn pulse_lines(count: usize) -> String {
    let mut out = String::new();
    for _ in 0..count {
        out.push_str("press @sck\nstep 10us\nrelease @sck\nstep 10us\n");
    }
    out
}

fn module_scene(wires: &[(&str, &str)], accept: &str) -> String {
    let mut all: Vec<(&str, &str)> = vec![
        ("v1.center", "amp.VCC"),
        ("v1.sleeve", "amp.GND"),
        ("v1.center", "sck.a"),
        ("sck.b", "amp.SCK"),
        ("sck.b", "rpd.a"),
        ("rpd.b", "v1.sleeve"),
        ("amp.E_PLUS", "bar.E_PLUS"),
        ("amp.E_MINUS", "bar.E_MINUS"),
    ];
    all.extend_from_slice(wires);
    let wires_json = all
        .iter()
        .map(|(a, b)| format!(r#"["{a}", "{b}"]"#))
        .collect::<Vec<_>>()
        .join(",\n    ");
    format!(
        r#"{{
  "format": 4,
  "parts": {{
    "v1": {{ "type": "barrel-jack-dc21", "voltage": 5 }},
    "sck": {{ "type": "tactile-switch-6mm", "bounce": null }},
    "rpd": {{ "type": "resistor-axial", "resistance": "10k" }},
    "amp": {{ "type": "hx711-module"{accept} }},
    "bar": {{ "type": "load-cell-5kg", "weight": "500g" }}
  }},
  "layout": {{
    "v1": {{ "at": [0, 0, 0] }},
    "sck": {{ "at": [40, 0, 0] }},
    "rpd": {{ "at": [65, 0, 0] }},
    "amp": {{ "at": [100, 0, 0] }},
    "bar": {{ "at": [170, 0, 0] }}
  }},
  "ground": "v1.sleeve",
  "wires": [
    {wires_json}
  ]
}}"#
    )
}

#[test]
fn forgotten_a_plus_and_b_plus_name_module_pins_for_expect_and_accept() {
    // A+ forgotten on hx711-module (A- wired): after the first 25-pulse read chooses channel A,
    // the second conversion warns on `amp.A_PLUS` (not `amp.u1.INPA` or `amp.c1.a`).
    let a_script = format!(
        "open\nstep 410ms\n{}step 200ms\nexpect warning net.undriven analog_input @amp.A_PLUS\n",
        pulse_lines(25)
    );
    let scene = module_scene(&[("amp.A_MINUS", "bar.A_MINUS")], "");
    let report = run_test(&scene, &a_script);
    assert!(
        report.passed(),
        "A+ expect: {:?} {:?}",
        report.failure(),
        report.warnings()
    );
    let warnings = report.warnings().join("\n");
    assert!(warnings.contains("amp.A_PLUS"), "{warnings}");
    assert!(!warnings.contains("amp.u1.INPA"), "{warnings}");
    assert!(!warnings.contains("amp.c1.a"), "{warnings}");

    // Accepting `net.undriven` `analog_input` on `A_PLUS` silences it.
    let a_accept = r#", "accept": [{ "warning": "net.undriven", "rule": "analog_input", "pin": "A_PLUS", "why": "intentional open input in test" }]"#;
    let scene_acc = module_scene(&[("amp.A_MINUS", "bar.A_MINUS")], a_accept);
    let clean_script = format!(
        "open\nstep 410ms\n{}step 200ms\nexpect no diagnostics\n",
        pulse_lines(25)
    );
    let report = run_test(&scene_acc, &clean_script);
    assert!(
        report.passed(),
        "A+ accept: {:?} {:?}",
        report.failure(),
        report.warnings()
    );

    // B+ forgotten on hx711-module (B- wired): after 26 pulses choose channel B, the next
    // conversion warns on `amp.B_PLUS` (not `amp.u1.INPB` or `amp.c2.a`).
    let b_script = format!(
        "open\nstep 410ms\n{}step 450ms\nexpect warning net.undriven analog_input @amp.B_PLUS\n",
        pulse_lines(26)
    );
    let scene_b = module_scene(
        &[
            ("amp.A_PLUS", "bar.A_PLUS"),
            ("amp.A_MINUS", "bar.A_MINUS"),
            ("amp.B_MINUS", "bar.A_MINUS"),
        ],
        "",
    );
    let report = run_test(&scene_b, &b_script);
    assert!(
        report.passed(),
        "B+ expect: {:?} {:?}",
        report.failure(),
        report.warnings()
    );
    let warnings = report.warnings().join("\n");
    assert!(warnings.contains("amp.B_PLUS"), "{warnings}");
    assert!(!warnings.contains("amp.u1.INPB"), "{warnings}");
    assert!(!warnings.contains("amp.c2.a"), "{warnings}");

    // Accepting `net.undriven` `analog_input` on `B_PLUS` silences it.
    let b_accept = r#", "accept": [{ "warning": "net.undriven", "rule": "analog_input", "pin": "B_PLUS", "why": "intentional open input in test" }]"#;
    let scene_b_acc = module_scene(
        &[
            ("amp.A_PLUS", "bar.A_PLUS"),
            ("amp.A_MINUS", "bar.A_MINUS"),
            ("amp.B_MINUS", "bar.A_MINUS"),
        ],
        b_accept,
    );
    let clean_b = format!(
        "open\nstep 410ms\n{}step 450ms\nexpect no diagnostics\n",
        pulse_lines(26)
    );
    let report = run_test(&scene_b_acc, &clean_b);
    assert!(
        report.passed(),
        "B+ accept: {:?} {:?}",
        report.failure(),
        report.warnings()
    );
}

#[test]
fn channel_b_only_stays_silent_over_two_seconds_and_after_supply_cut() {
    // Only channel B wired (A+ and A- left open): 26 pulses choose B after power-on, then run
    // over 2 s with zero warnings.
    let scene = module_scene(
        &[("amp.B_PLUS", "bar.A_PLUS"), ("amp.B_MINUS", "bar.A_MINUS")],
        "",
    );
    let script = format!(
        "open\nstep 410ms\n{}step 1700ms\nexpect no diagnostics\n",
        pulse_lines(26)
    );
    let report = run_test(&scene, &script);
    assert!(
        report.passed(),
        "B-only 2 s: {:?} {:?}",
        report.failure(),
        report.warnings()
    );

    // Cutting the supply resets the chip back to its power-on state so the default channel-A
    // conversion on power-up stays silent again until 26 pulses pick channel B.
    let cut_scene = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "rin": { "type": "resistor-axial", "resistance": "22" },
    "rdis": { "type": "resistor-axial", "resistance": "22" },
    "pwr": { "type": "slide-switch-ss12d00", "bounce": null },
    "sck": { "type": "tactile-switch-6mm", "bounce": null },
    "rpd": { "type": "resistor-axial", "resistance": "10k" },
    "amp": { "type": "hx711-module" },
    "bar": { "type": "load-cell-5kg", "weight": "500g" }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "rin": { "at": [25, 0, 0] },
    "rdis": { "at": [25, 20, 0] },
    "pwr": { "at": [50, 0, 0] },
    "sck": { "at": [75, 0, 0] },
    "rpd": { "at": [100, 0, 0] },
    "amp": { "at": [135, 0, 0] },
    "bar": { "at": [205, 0, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "rin.a"],
    ["rin.b", "pwr.1"],
    ["pwr.2", "amp.VCC"],
    ["pwr.3", "rdis.a"],
    ["rdis.b", "v1.sleeve"],
    ["v1.sleeve", "amp.GND"],
    ["v1.center", "sck.a"],
    ["sck.b", "amp.SCK"],
    ["sck.b", "rpd.a"],
    ["rpd.b", "v1.sleeve"],
    ["amp.E_PLUS", "bar.E_PLUS"],
    ["amp.E_MINUS", "bar.E_MINUS"],
    ["amp.B_PLUS", "bar.A_PLUS"],
    ["amp.B_MINUS", "bar.A_MINUS"]
  ]
}"#;
    let cut_script = format!(
        "open\nstep 410ms\n{p26}step 500ms\nset @pwr.position 3\nstep 20ms\nset @pwr.position 1\nstep 410ms\n{p26}step 500ms\nexpect no diagnostics\n",
        p26 = pulse_lines(26)
    );
    let report = run_test(cut_scene, &cut_script);
    assert!(
        report.passed(),
        "B-only supply cut: {:?} {:?}",
        report.failure(),
        report.warnings()
    );
}

#[test]
fn bare_hx711_with_open_input_still_names_its_own_pin() {
    let scene = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "vav": { "type": "barrel-jack-dc21", "voltage": 4.3 },
    "sck": { "type": "tactile-switch-6mm", "bounce": null },
    "rpd": { "type": "resistor-axial", "resistance": "10k" },
    "u1": { "type": "hx711" },
    "bar": { "type": "load-cell-5kg", "weight": "500g" }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "vav": { "at": [0, 30, 0] },
    "sck": { "at": [40, 0, 0] },
    "rpd": { "at": [65, 0, 0] },
    "u1": { "at": [100, 0, 0] },
    "bar": { "at": [160, 0, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.sleeve", "vav.sleeve"],
    ["v1.center", "u1.DVDD"],
    ["v1.center", "u1.VSUP"],
    ["vav.center", "u1.AVDD"],
    ["v1.sleeve", "u1.AGND"],
    ["v1.center", "sck.a"],
    ["sck.b", "u1.PD_SCK"],
    ["sck.b", "rpd.a"],
    ["rpd.b", "v1.sleeve"],
    ["vav.center", "bar.E_PLUS"],
    ["v1.sleeve", "bar.E_MINUS"],
    ["u1.INNA", "bar.A_MINUS"]
  ]
}"#;
    let script = format!(
        "open\nstep 410ms\n{}step 200ms\nexpect warning net.undriven analog_input @u1.INPA\nexpect warning chip.protocol common_mode @u1\n",
        pulse_lines(25)
    );
    let report = run_test(scene, &script);
    assert!(
        report.passed(),
        "bare hx711: {:?} {:?}",
        report.failure(),
        report.warnings()
    );
    let warnings = report.warnings().join("\n");
    assert!(warnings.contains("u1.INPA"), "{warnings}");
}
