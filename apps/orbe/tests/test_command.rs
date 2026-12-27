//! `orbe test` on the first target: each live command's reply as text and as JSON, each error
//! code, and how a failing test reports.

use crate::live;

use std::fs;

use live::{common, failed, orbe, project, ps, replies, replies_in};

/// Every Block's tests pass in a folder like the repo, reading the `parts/` beside `blocks/`. The
/// Block there is a copy, so the picture of a changed screen that a failed or killed test leaves in
/// `.orbe/` never sits in the repo's `blocks/`, where no registry builds with it.
///
/// This checks verdicts, not speed, so a step gets longer than the default 120 s on a busy
/// machine. The CI profile kills a test at 300 s, so a step that hangs still ends as `orbe`'s own
/// timeout, with the line it stopped at.
fn block_passes(id: &str) {
    let block = format!("blocks/{id}");
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    common::copy_dir(&common::repo().join(&block), &dir.path().join(&block));
    let run = orbe(dir.path(), &["test", "--step-timeout", "200s", &block]);
    assert!(
        run.stdout.contains("1 passed, 0 failed\n"),
        "{id}: {}{}",
        run.stdout,
        run.stderr
    );
    assert_eq!(run.code, 0, "{id}: {}", run.stderr);
}

mod each_block_passes {
    include!(concat!(env!("OUT_DIR"), "/block_tests.rs"));

    #[test]
    fn covers_every_block() {
        assert_eq!(GENERATED_BLOCKS, super::common::block_ids().as_slice());
    }
}

/// `nano-max7219-matrix`, a sound circuit with the stock LedControl sketch, with its reset held
/// and then pressed. Optiboot blinks D13, the matrix's CLK, after each, and the sketch raises CS
/// before it sends a word. The picture comes back, and nothing warns.
#[test]
fn the_reset_of_a_sound_led_matrix_raises_no_diagnostic() {
    let dir = project(
        "open\nstep 200ms\npress @nano.sw_reset\nstep 1s\nrelease @nano.sw_reset\n\
         step 1700ms\nexpect @matrix shows tests/matrix.screen\n\
         press @nano.sw_reset\nstep 100ms\nrelease @nano.sw_reset\nstep 700ms\n\
         press @nano.sw_reset\nstep 100ms\nrelease @nano.sw_reset\nstep 1700ms\n\
         expect @matrix shows tests/matrix.screen\nexpect no diagnostics\n",
    );
    let block = common::repo().join("blocks/nano-max7219-matrix");
    for file in ["scene.jsonc", "build/matrix.ino.hex", "tests/matrix.screen"] {
        fs::copy(block.join(file), dir.path().join(file)).unwrap();
    }
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("net.undriven"), "{}", run.stdout);
}

/// `board` and its USB cable alone, with `wires`.
fn board_alone(board: &str, wires: &str, test: &str) -> tempfile::TempDir {
    let dir = project(test);
    let cable = match board {
        "uno-board" => "usb-cable-b",
        _ => "usb-cable-mini-b",
    };
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{ "format": 4, "parts": {{ "b": {{ "type": "{board}", "firmware": "build/button.ino.hex" }}, "usb": {{ "type": "{cable}" }} }}, "layout": {{ "b": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "b.usb" }} }}, "wires": [{wires}] }}"#
        ),
    )
    .unwrap();
    dir
}

/// Each board's fastest of three runs is compared, so a burst of load on the machine does not
/// decide it.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the clock compares the Uno's speed with the Nano's"
)]
fn an_uno_simulates_about_as_fast_as_a_nano() {
    let fastest = |board: &str| {
        let dir = board_alone(board, "", "open\nstep 50ms\nexpect @b.5V high\n");
        (0..3)
            .map(|_| {
                let started = std::time::Instant::now();
                let run = orbe(dir.path(), &["test"]);
                assert_eq!(run.code, 0, "{board}: {}", run.stdout);
                started.elapsed()
            })
            .min()
            .unwrap()
    };
    let nano = fastest("nano-board");
    let uno = fastest("uno-board");
    assert!(
        uno < nano * 5,
        "the Uno took {uno:?} where the Nano took {nano:?}"
    );
}

/// A button that puts a supply pin on a debounce capacitor pulls 5V down for under 2 us, which is
/// too short for a brown-out and for the USB port's limit. So the sketch runs on and lights D13.
#[test]
fn a_button_onto_a_debounce_capacitor_does_not_restart_a_board() {
    for (board, cable) in [("nano", "mini-b"), ("uno", "b")] {
        for rail in ["5V", "3V3"] {
            for farad in ["1n", "10n", "100n", "470n", "1u"] {
                let dir = project("open\nstep 100ms\npress @b1\nstep 30ms\nexpect @b.D13 high\n");
                fs::write(
                    dir.path().join("scene.jsonc"),
                    format!(
                        r#"{{ "format": 4,
  "parts": {{
    "b": {{ "type": "{board}-board", "firmware": "build/button.ino.hex" }}, "usb": {{ "type": "usb-cable-{cable}" }},
    "b1": {{ "type": "tactile-switch-6mm" }}, "r1": {{ "type": "resistor-axial", "resistance": "10k" }},
    "c1": {{ "type": "capacitor-ceramic-disc", "capacitance": "{farad}" }}
  }},
  "layout": {{ "b": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "b.usb" }} }},
  "wires": [
    ["b.{rail}", "b1.a"], ["b1.b", "b.D2"], ["b.D2", "r1.a"], ["r1.b", "b.GND"],
    ["b.D2", "c1.a"], ["c1.b", "b.GND"]
  ] }}"#
                    ),
                )
                .unwrap();
                let run = orbe(dir.path(), &["test", "-v"]);
                let passed = run.stdout.contains("  passed @b.D13 high");
                assert!(
                    passed,
                    "{board} {rail} {farad}: {}{}",
                    run.stdout, run.stderr
                );
            }
        }
    }
}

/// AREF tied to a rail is a common external reference.
#[test]
fn an_uno_with_aref_on_either_rail_raises_no_diagnostic() {
    for rail in ["5V", "3V3"] {
        let dir = board_alone(
            "uno-board",
            &format!(r#"["b.{rail}", "b.AREF"]"#),
            "open\nexpect @b.5V high\nstep 10ms\nexpect no diagnostics\n",
        );
        let run = orbe(dir.path(), &["test"]);
        assert_eq!(run.code, 0, "{rail}: {}", run.stdout);
    }
}

/// A 9 V adapter on VIN the wrong way warns, and heats the regulator: current goes from ground
/// through the ATmega to 5V, and on through the regulator's diode to VIN. A series 1N4007 keeps the
/// adapter out, and VIN sits a diode drop under 5V, which feeds it back through the regulator.
/// Wired the right way, VIN stays 9 V and 5V stays 5 V.
#[test]
fn a_reversed_adapter_on_nano_vin_warns_unless_a_series_diode_holds_it() {
    let scene = |extra: &str, wires: &str| {
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "jack": {{ "type": "barrel-jack-dc21", "voltage": 9 }}{extra}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [{wires}]
}}"#
        )
    };
    let run_scene = |text: &str, test: &str| {
        let dir = project(test);
        fs::write(dir.path().join("scene.jsonc"), text).unwrap();
        orbe(dir.path(), &["test", "-v"])
    };

    let bare = run_scene(
        &scene(
            "",
            r#"["jack.center", "nano.GND"], ["jack.sleeve", "nano.VIN"]"#,
        ),
        "open\nstep 20ms\nsnapshot\nget @nano.VIN\nexpect @nano.VIN < 0V\nexpect warning rating.supply_reversed @nano.VIN\nexpect warning rating.current @usb.host.i\nexpect warning rating.power @nano.regulator.p\nexpect warning rating.voltage @nano.led_pwr.v\n",
    );
    assert_eq!(bare.code, 0, "{}{}", bare.stdout, bare.stderr);
    assert!(bare.stdout.contains("nano.VIN -9"), "{}", bare.stdout);
    assert!(
        bare.stdout.contains("warning[rating.supply_reversed]"),
        "{}",
        bare.stdout
    );
    assert!(
        bare.stdout.contains("] nano.VIN supply is reversed"),
        "{}",
        bare.stdout
    );
    assert!(bare.stdout.contains("-0.3"), "{}", bare.stdout);

    let protected = run_scene(
        &scene(
            r#", "d1": { "type": "diode-1n4007" }"#,
            r#"["jack.center", "nano.GND"], ["jack.sleeve", "d1.anode"], ["d1.cathode", "nano.VIN"]"#,
        ),
        "open\nstep 20ms\nget @nano.VIN\nexpect no diagnostics\n",
    );
    assert_eq!(
        protected.code, 0,
        "{}{}",
        protected.stdout, protected.stderr
    );
    let vin = vin_line(&protected.stdout);
    assert!((vin - 4.1).abs() < 0.1, "VIN {vin}\n{}", protected.stdout);
    assert!(
        protected.stdout.contains("passed no diagnostics"),
        "{}",
        protected.stdout
    );

    let forward = run_scene(
        &scene(
            "",
            r#"["jack.center", "nano.VIN"], ["jack.sleeve", "nano.GND"]"#,
        ),
        "open\nstep 20ms\nget @nano.VIN\nget @nano.5V\nexpect no diagnostics\n",
    );
    assert_eq!(forward.code, 0, "{}{}", forward.stdout, forward.stderr);
    assert!(forward.stdout.contains("nano.VIN 9"), "{}", forward.stdout);
    let rail = labeled(&forward.stdout, "nano.5V");
    assert!((rail - 5.0).abs() < 0.01, "5V {rail}\n{}", forward.stdout);
    assert!(
        forward.stdout.contains("passed no diagnostics"),
        "{}",
        forward.stdout
    );
}

/// A light load on the Nano's 3V3 reads about 3.3 V. A load past the CH340G's
/// 30 mA rating warns. With the USB host at 0 V the pin is off.
#[test]
fn the_nano_3v3_pin_follows_the_ch340g_and_warns_past_its_rating() {
    let scene = |ohms: &str| {
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "load": {{ "type": "resistor-axial", "resistance": "{ohms}" }}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [["nano.3V3", "load.a"], ["load.b", "nano.GND"]]
}}"#
        )
    };
    let run_scene = |ohms: &str, test: &str| {
        let dir = project(test);
        fs::write(dir.path().join("scene.jsonc"), scene(ohms)).unwrap();
        orbe(dir.path(), &["test", "-v"])
    };

    let light = run_scene(
        "3300",
        "open\nstep 10ms\nget @nano.3V3\nexpect no diagnostics\n",
    );
    assert_eq!(light.code, 0, "{}{}", light.stdout, light.stderr);
    let v = labeled(&light.stdout, "nano.3V3");
    assert!((v - 3.3).abs() < 0.05, "3V3 {v}\n{}", light.stdout);

    // 115 ohm draws ~28.5 mA, just under the CH340G's 30 mA limit: no warning.
    let just_under = run_scene(
        "115",
        "open\nstep 10ms\nget @nano.3V3\nexpect no diagnostics\n",
    );
    assert_eq!(
        just_under.code, 0,
        "{}{}",
        just_under.stdout, just_under.stderr
    );
    let v = labeled(&just_under.stdout, "nano.3V3");
    assert!((v - 3.27).abs() < 0.05, "3V3 {v}\n{}", just_under.stdout);

    let heavy = run_scene(
        "10",
        "open\nstep 10ms\nget @nano.3V3\nexpect @nano.3V3 < 5V\n\
         expect warning regulator.current_limit @nano.3V3\n",
    );
    assert_eq!(heavy.code, 0, "{}{}", heavy.stdout, heavy.stderr);
    // The CH340G's sheet rates no current out of V3, so its clamp is the only warning.
    assert!(
        !heavy.stdout.contains("warning[rating.current]"),
        "{}",
        heavy.stdout
    );
    assert!(
        heavy.stdout.contains("warning[regulator.current_limit]"),
        "{}",
        heavy.stdout
    );
    assert!(
        heavy.stdout.contains("nano.3V3") && heavy.stdout.contains("34.8 mA"),
        "{}",
        heavy.stdout
    );

    // Power-on charging of the Nano's 3V3 decoupling cap (c_usb_a = 100 nF) from 0 V takes ~11 us
    // at 30 mA and raises no warning, as the CH340G sheet's 0.1 uF on V3 does at every power-on.
    let power_on = project(
        "open\nstep 10ms\nget @nano.3V3\nsnapshot\nexpect @nano.3V3 > 3.2V\nexpect no diagnostics\n",
    );
    fs::write(power_on.path().join("scene.jsonc"), scene("3300")).unwrap();
    let nano_part = power_on.path().join("parts/nano-board/part.jsonc");
    let nano_text = fs::read_to_string(&nano_part).unwrap();
    let needle = r#""c_usb_a": { "type": "capacitor-0603","#;
    assert!(nano_text.contains(needle), "{nano_text}");
    fs::write(
        &nano_part,
        nano_text.replace(
            needle,
            r#""c_usb_a": { "type": "capacitor-0603", "initial": "0","#,
        ),
    )
    .unwrap();
    let startup = orbe(power_on.path(), &["test", "-v"]);
    assert_eq!(startup.code, 0, "{}{}", startup.stdout, startup.stderr);
    assert!(
        !startup.stdout.contains("regulator.current_limit"),
        "{}",
        startup.stdout
    );

    // Charging a 10 uF bypass capacitor on the Nano's 5V rail from 0 V through the onboard
    // AMS1117 (powered from VIN = 9 V) takes ~17 us and raises no warning. Its current limit
    // passes 1 A for those microseconds, far under the 1 A it carries over the sheet's 30 ms.
    let vin_startup = project(
        "open\nstep 10ms\nget @nano.5V\nsnapshot\nexpect @nano.5V high\nexpect no diagnostics\n",
    );
    fs::write(
        vin_startup.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "jack": { "type": "barrel-jack-dc21", "voltage": 9 },
    "c_bypass": { "type": "capacitor-tantalum-3216", "capacitance": "10u", "initial": "0" }
  },
  "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
  "wires": [
    ["jack.center", "nano.VIN"], ["jack.sleeve", "nano.GND"],
    ["c_bypass.pos", "nano.5V"], ["c_bypass.neg", "nano.GND"]
  ]
}"#,
    )
    .unwrap();
    let vin_power_on = orbe(vin_startup.path(), &["test", "-v"]);
    assert_eq!(
        vin_power_on.code, 0,
        "{}{}",
        vin_power_on.stdout, vin_power_on.stderr
    );
    assert!(
        !vin_power_on.stdout.contains("regulator.current_limit"),
        "{}",
        vin_power_on.stdout
    );

    // With no USB cable, nothing powers the board.
    let dead = project(
        "open\nstep 10ms\nget @nano.3V3\nexpect @nano.3V3 < 1V\nexpect warning scene.no_supply @nano\n",
    );
    let unplugged = scene("3300")
        .replace("    \"usb\": { \"type\": \"usb-cable-mini-b\" },\n", "")
        .replace(", \"usb\": { \"mate\": \"nano.usb\" }", "");
    assert!(!unplugged.contains("usb-cable"), "{unplugged}");
    fs::write(dead.path().join("scene.jsonc"), unplugged).unwrap();
    let off = orbe(dead.path(), &["test", "-v"]);
    assert_eq!(off.code, 0, "{}{}", off.stdout, off.stderr);
    let v = labeled(&off.stdout, "nano.3V3");
    assert!(v.abs() < 0.2, "unpowered 3V3 {v}\n{}", off.stdout);
}

fn vin_line(stdout: &str) -> f64 {
    labeled(stdout, "nano.VIN")
}

fn labeled(stdout: &str, label: &str) -> f64 {
    let prefix = format!("{label} ");
    stdout
        .lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix(prefix.as_str())?;
            // A logic pin prints its level before the volts: `nano.5V high 5.0 V`.
            rest.split_whitespace().find_map(|word| word.parse().ok())
        })
        .unwrap_or_else(|| panic!("no {label} in {stdout}"))
}

/// Lines where this tantalum, not another part on its net, is past its reverse rating.
fn tantalum_voltage_warnings(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|line| line.contains("warning[rating.voltage] c1."))
        .collect()
}

/// USB alone holds VIN near 4.1 V through the regulator's diode, and so does USB beside a
/// reversed adapter that a series 1N4007 keeps out. A tantalum taken to about -3 V warns, beside
/// the regulator that the reversed supply heats.
#[test]
fn a_tantalum_on_nano_vin_charges_from_usb_and_warns_when_reversed() {
    let scene = |extra: &str, wires: &str| {
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "c1": {{ "type": "capacitor-tantalum-3216", "capacitance": "10u" }}{extra}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [{wires}]
}}"#
        )
    };
    let run_scene = |text: &str, expected: &str| {
        let dir = project(&format!(
            "open\nstep 20ms\nget @nano.VIN\nget @c1.v\n{expected}"
        ));
        fs::write(dir.path().join("scene.jsonc"), text).unwrap();
        orbe(dir.path(), &["test", "-v"])
    };
    let quiet = |name: &str, run: &live::Run| {
        let vin = labeled(&run.stdout, "nano.VIN");
        let cap = labeled(&run.stdout, "c1.v");
        let warnings = tantalum_voltage_warnings(&run.stdout);
        assert!(
            warnings.is_empty(),
            "{name}: VIN {vin} V, c1.v {cap} V\n{warnings:?}\n{}",
            run.stdout
        );
        assert!(
            (cap - 4.1).abs() < 0.1,
            "{name}: c1.v {cap} V, VIN {vin} V\n{}",
            run.stdout
        );
    };

    let usb = run_scene(
        &scene("", r#"["c1.pos", "nano.VIN"], ["c1.neg", "nano.GND"]"#),
        "expect @nano.5V high\n",
    );
    assert_eq!(usb.code, 0, "{}{}", usb.stdout, usb.stderr);
    quiet("USB only", &usb);

    let held = run_scene(
        &scene(
            r#", "jack": { "type": "barrel-jack-dc21", "voltage": 9 }, "d1": { "type": "diode-1n4007" }"#,
            r#"["jack.center", "nano.GND"], ["jack.sleeve", "d1.anode"], ["d1.cathode", "nano.VIN"], ["c1.pos", "nano.VIN"], ["c1.neg", "nano.GND"]"#,
        ),
        "expect @nano.5V high\n",
    );
    assert_eq!(held.code, 0, "{}{}", held.stdout, held.stderr);
    quiet("reversed 9 V behind 1N4007", &held);

    let reversed = run_scene(
        &scene(
            r#", "jack": { "type": "barrel-jack-dc21", "voltage": 3 }"#,
            r#"["jack.center", "nano.GND"], ["jack.sleeve", "nano.VIN"], ["c1.pos", "nano.VIN"], ["c1.neg", "nano.GND"]"#,
        ),
        "expect warning rating.voltage @c1.pos\nexpect warning rating.supply_reversed @nano.VIN\nexpect warning rating.current @usb.host.i\nexpect warning rating.power @nano.regulator.p\n",
    );
    assert_eq!(reversed.code, 0, "{}{}", reversed.stdout, reversed.stderr);
    let vin = labeled(&reversed.stdout, "nano.VIN");
    let cap = labeled(&reversed.stdout, "c1.v");
    assert!(
        cap < -2.5,
        "reversed c1.v {cap} V, VIN {vin} V\n{}",
        reversed.stdout
    );
    assert!(
        !tantalum_voltage_warnings(&reversed.stdout).is_empty(),
        "reversed c1.v {cap} V, VIN {vin} V\n{}",
        reversed.stdout
    );
}

/// A button on 5V through 22 ohm puts 0.989 W on a 0.25 W resistor while it is pressed. Its
/// 212 mA is over the button's 50 mA rating too.
fn pressed_overload(test: &str) -> tempfile::TempDir {
    let dir = project(test);
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "btn1": { "type": "tactile-switch-6mm", "bounce": null },
    "r1": { "type": "resistor-axial", "resistance": "22" }
  },
  "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
  "wires": [["nano.5V", "btn1.a"], ["btn1.b", "r1.a"], ["r1.b", "nano.GND"]]
}"#,
    )
    .unwrap();
    dir
}

/// Each rating warning a step lists: its code, ref, `t_ps` and data.
fn rating_changes(step: &serde_json::Value) -> Vec<(String, String, u64, serde_json::Value)> {
    step["data"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|change| change["kind"] == "diagnostic")
        .map(|change| &change["diagnostic"])
        .map(|d| {
            (
                d["code"].as_str().unwrap().to_string(),
                d["refs"][0].as_str().unwrap().to_string(),
                ps(&d["t_ms"]),
                d["data"].clone(),
            )
        })
        .collect()
}

/// The rating warnings a step lists on `r1`, past the button's own.
fn r1_changes(step: &serde_json::Value) -> Vec<(String, String, u64, serde_json::Value)> {
    let mut changes = rating_changes(step);
    changes.retain(|(_, part, _, _)| part.starts_with("r1."));
    changes
}

/// Pressed at 100 ms, once the Nano's 66 ms start from reset is over and it draws its running
/// current, the resistor is over its rating now. Its mean with a 10.2 ms time constant of
/// 0.98901613 W rounds above 0.25 W only after `tau * ln(0.98901613 / (0.98901613 - 0.2505))`,
/// 2.979090498 ms, so the step to 2 ms lists it over now and `expect no diagnostics` fails. The
/// next step lists the filter's warning from that picosecond, beside the sample.
#[test]
fn an_overload_that_starts_mid_run_is_over_now_before_its_window_warns() {
    const MS: u64 = 1_000_000_000;
    let failing =
        pressed_overload("open\nstep 100ms\npress @btn1\nstep 2ms\nexpect no diagnostics\n");
    let run = orbe(failing.path(), &["test", "--json"]);
    let entry = run.json()["data"]["tests"][0].clone();
    assert_eq!(entry["error"]["code"], "expect_failed", "{}", run.stdout);
    assert_eq!(run.code, 1);

    let replies = replies_in(&pressed_overload(
        "open\nstep 100ms\nexpect no diagnostics\npress @btn1\nstep 2ms\nstep 5ms\n",
    ));
    let pressed = ps(&replies[3]["data"]["landed_ms"]);
    assert!((100 * MS..100 * MS + 1_000).contains(&pressed), "{pressed}");
    let [(code, part, t_ps, now)] = r1_changes(&replies[4]).try_into().unwrap();
    assert_eq!((code.as_str(), part.as_str()), ("rating.power", "r1.p"));
    assert_eq!(t_ps, pressed);
    assert_eq!(now["now"], true, "{now}");
    assert!(
        (now["sample"].as_f64().unwrap() - 0.989).abs() < 1e-3,
        "{now}"
    );
    assert!(now["peak"].as_f64().unwrap() < 0.25, "{now}");
    // Listed at the step's first 1 ms slice, when the filter has risen 1 ms toward 0.989 W, so
    // `tau * ln((0.989 - 0.0924) / (0.989 - 0.25))` more holds it to the rating.
    let held = ps(&now["held_ms"]);
    assert!(held.abs_diff(1_972_000_000) < 20_000_000, "{held}");

    let [(code, part, t_ps, window)] = r1_changes(&replies[5]).try_into().unwrap();
    assert_eq!((code.as_str(), part.as_str()), ("rating.power", "r1.p"));
    assert_eq!(window["now"], false, "{window}");
    assert!(
        (window["sample"].as_f64().unwrap() - 0.989).abs() < 1e-3,
        "{window}"
    );
    assert!(window["peak"].as_f64().unwrap() > 0.25, "{window}");
    assert_eq!(t_ps, pressed + 2_979_090_498);
}

#[test]
fn the_first_target_reads_the_engine_values_while_pressed() {
    let dir = project(
        "open\nstep 50ms\npress @btn1\nstep 50ms\nget @nano.D13\nget @led1\nget @led1.i\nexpect @led1 lit\n",
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(
        run.stdout.contains("\n  nano.D13 high ") && run.stdout.contains(" V\n"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("\n  led1 lit ") && run.stdout.contains(" mA"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .lines()
            .any(|line| line.trim().starts_with("led1.i ") && line.contains(" mA")),
        "{}",
        run.stdout
    );

    let json =
        replies("open\nstep 50ms\npress @btn1\nstep 50ms\nget @nano.D13\nget @led1\nget @led1.i\n");
    assert_eq!(json[4]["data"]["refs"][0], "nano.D13");
    assert_eq!(json[4]["data"]["kind"], "pin");
    assert_eq!(json[4]["data"]["value"]["level"], "high");
    let volts = json[4]["data"]["value"]["v"].as_f64().unwrap();
    assert!(volts > 3.0 && volts < 5.0, "{volts}");
    assert_eq!(json[5]["data"]["kind"], "part");
    assert_eq!(json[5]["data"]["value"]["state"], "lit");
    let current = json[5]["data"]["value"]["i"].as_f64().unwrap();
    assert!(current > 0.005 && current < 0.02, "{current}");
    let glow = json[5]["data"]["value"]["brightness"].as_f64().unwrap();
    assert!(glow > 0.001, "{glow}");
    assert_eq!(ps(&json[5]["data"]["value"]["over_ms"]), 20_000_000_000u64);
    assert_eq!(json[6]["data"]["kind"], "quantity");
    let amps = json[6]["data"]["value"].as_f64().unwrap();
    assert!(amps > 0.005 && amps < 0.02, "{amps}");
    assert_eq!(ps(&json[6]["t_ms"]), 100_000_000_000u64);
}

const TRANSCRIPT: &str = "\
# every live command once
open
step 100ms
expect @led1 off
press @btn1
step --until @led1 lit --timeout 50ms
expect @nano.D13 high
expect @led1.i > 5mA
snapshot
release @btn1
step 50ms
expect no diagnostics
close
";

#[test]
fn each_command_replies_in_text() {
    let dir = project(TRANSCRIPT);
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    let blocks: Vec<&str> = run.stdout.split("tests/a.test:").skip(1).collect();
    let block = |n: usize| blocks[n].lines().collect::<Vec<_>>();

    assert_eq!(
        block(0),
        [
            "2> open",
            "  opened scene.jsonc at t=0: nano, usb, btn1, r2, r1, led1 (6 scene parts, expanding to 23 engine parts, 36 nets)",
        ]
    );
    assert_eq!(block(1)[0], "3> step 100ms");
    assert_eq!(block(1)[1], "  t=100ms (from 0s)");
    assert!(
        block(1)
            .iter()
            .any(|line| line.contains("brightness led1 off "))
    );
    // The board's LEDs did not change, so the step leaves them out.
    assert!(!block(1).iter().any(|line| line.contains("nano.led_")));
    assert_eq!(block(2)[0], "4> expect @led1 off");
    assert!(
        block(2)[1].starts_with("  passed @led1 off (led1 off, i="),
        "{}",
        blocks[2]
    );
    assert_eq!(
        block(3),
        [
            "5> press @btn1",
            "  pressed btn1 at t=100ms; reads show it after t=100ms"
        ]
    );

    let until = block(4);
    assert_eq!(until[0], "6> step --until @led1 lit --timeout 50ms");
    assert_eq!(until[1], "  t=106ms (from 100ms), @led1 lit by 106ms");
    assert!(
        until[2].contains("by 103ms led1 dim") && until[2].contains(" mA"),
        "{}",
        until[2]
    );
    assert!(
        until[4].contains("by 106ms led1 lit") && until[4].contains(" mA"),
        "{}",
        until[4]
    );
    assert_eq!(
        until[5],
        "    edges  nano.D2 3 (now high), nano.D13 3 (now high); `--edges` lists them"
    );

    assert_eq!(
        block(5),
        [
            "7> expect @nano.D13 high",
            "  passed @nano.D13 high (nano.D13 high)"
        ]
    );
    assert_eq!(block(6)[0], "8> expect @led1.i > 5mA");
    assert!(
        block(6)[1].starts_with("  passed @led1.i > 5mA (led1.i = ")
            && block(6)[1].ends_with(" mA)"),
        "{}",
        block(6)[1]
    );

    let snapshot = block(7);
    assert_eq!(snapshot[0], "9> snapshot");
    assert_eq!(snapshot[1], "  t=106ms  scene=scene.jsonc");
    assert_eq!(
        snapshot[2],
        "  nano  nano-board          5V=high  D13=high  D2=high  GND=0V"
    );
    assert_eq!(snapshot[3], "  usb   usb-cable-mini-b    GND=0V");
    assert!(
        snapshot[4].starts_with("  btn1  tactile-switch-6mm  i="),
        "{}",
        snapshot[4]
    );
    assert!(
        snapshot[5].starts_with("  r2    resistor-axial      i="),
        "{}",
        snapshot[5]
    );
    assert!(
        snapshot[6].starts_with("  r1    resistor-axial      i="),
        "{}",
        snapshot[6]
    );
    assert!(
        snapshot[7].contains("led1") && snapshot[7].contains("lit") && snapshot[7].contains(" mA"),
        "{}",
        snapshot[7]
    );
    assert_eq!(snapshot[8], "  diagnostics  none");
    assert_eq!(snapshot.len(), 9, "{}", snapshot.join("\n"));

    assert_eq!(
        block(8),
        [
            "10> release @btn1",
            "  released btn1 at t=106ms; reads show it after t=106ms"
        ]
    );
    let step = block(9);
    assert_eq!(
        step[..3],
        [
            "11> step 50ms",
            "  t=156ms (from 106ms)",
            "    by 127ms led1 dim, brightness=936 µA over 20ms"
        ]
    );
    assert!(
        step.iter().any(|line| line.contains("by 131ms led1 off")),
        "{}",
        step.join("\n")
    );
    assert!(
        step.iter()
            .any(|line| line.starts_with("    edges  nano.D2 3 (now low), nano.D13 3 (now low)")),
        "{}",
        step.join("\n")
    );
    assert_eq!(
        block(10),
        [
            "12> expect no diagnostics",
            "  passed no diagnostics (no diagnostics; a chip warning can show up to 10ms late, a floating input's 60ms)"
        ]
    );
    assert_eq!(
        block(11)[..2],
        [
            "13> close",
            "  closed at t=156ms; this session saw no warnings"
        ]
    );
    let summary: Vec<&str> = run
        .stdout
        .lines()
        .skip_while(|line| !line.starts_with("PASS "))
        .take(3)
        .collect();
    assert_eq!(
        summary,
        [
            "PASS tests/a.test (scene.jsonc)",
            "1 passed, 0 failed",
            "Build scene.jsonc: clean, 156ms simulated"
        ]
    );
}

#[test]
fn each_command_replies_with_one_json_envelope() {
    let json = replies(TRANSCRIPT);
    assert_eq!(json.len(), 12);
    for reply in &json {
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["session"], "tests/a.test");
        assert!(reply["error"].is_null());
    }
    let [
        open,
        step,
        expect,
        press,
        until,
        high,
        compare,
        snapshot,
        release,
        step2,
        clean,
        close,
    ] = json.as_slice()
    else {
        unreachable!()
    };
    assert_eq!(
        (Some(ps(&open["t_ms"])), open["state"].as_str()),
        (Some(0), Some("paused"))
    );
    assert_eq!(open["data"]["scene"], "scene.jsonc");
    assert_eq!(
        open["data"]["parts"],
        serde_json::json!(["nano", "usb", "btn1", "r2", "r1", "led1"])
    );
    assert_eq!(
        (
            open["data"]["engine_parts"].as_u64(),
            open["data"]["nets"].as_u64()
        ),
        (Some(23), Some(36))
    );
    assert_eq!(open["data"]["diagnostics"].as_array().unwrap().len(), 0);

    assert_eq!(ps(&step["t_ms"]), 100_000_000_000u64);
    assert_eq!(ps(&step["data"]["from_ms"]), 0);
    assert!(step["data"]["met_at_ms"].is_null());
    assert!(step["data"]["changes"].as_array().unwrap().is_empty());
    assert_eq!(step["data"]["more"], 0);
    let leds = step["data"]["leds"].as_array().unwrap();
    // The board's LEDs did not change, so the step leaves them out.
    assert_eq!(leds.len(), 1);
    assert_eq!(leds[0]["refs"][0], "led1");
    assert_eq!(leds[0]["state"], "off");
    assert!(leds[0]["brightness"].as_f64().unwrap() < 1e-6);
    assert_eq!(expect["data"]["passed"], true);
    assert_eq!(expect["data"]["expected"], "@led1 off");
    assert_eq!(
        press["data"],
        serde_json::json!({ "refs": ["btn1"], "landed_ms": 100.0 })
    );

    assert_eq!(ps(&until["t_ms"]), 106_000_000_000u64);
    assert_eq!(ps(&until["data"]["from_ms"]), 100_000_000_000u64);
    assert_eq!(ps(&until["data"]["met_by_ms"]), 106_000_000_000u64);
    assert_eq!(until["data"]["check"]["passed"], true);
    let edges = until["data"]["edges"].as_array().unwrap();
    assert_eq!(
        edges[0],
        serde_json::json!({ "kind": "edge", "at_ms": 100.0, "refs": ["nano.D2"], "level": "high" })
    );
    assert_eq!(edges[1]["refs"][0], "nano.D13");
    let changes = until["data"]["changes"].as_array().unwrap();
    assert_eq!(changes[0]["kind"], "led");
    assert_eq!(changes[0]["refs"][0], "led1");
    assert_eq!(changes[0]["state"], "dim");
    assert!(changes[0]["brightness"].as_f64().unwrap() > 0.0005);

    assert_eq!(high["data"]["actual"], "nano.D13 high");
    let actual = compare["data"]["actual"].as_str().unwrap();
    assert!(
        actual.starts_with("led1.i = ") && actual.ends_with(" mA"),
        "{actual}"
    );

    let parts = snapshot["data"]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["refs"][0], "nano");
    assert_eq!(parts[0]["type"], "nano-board");
    assert_eq!(parts[0]["pins"]["D13"]["level"], "high");
    assert_eq!(parts[5]["value"]["state"], "lit");
    assert!(parts[5]["value"]["brightness"].as_f64().unwrap() > 0.001);
    assert_eq!(snapshot["data"]["serial"], serde_json::json!([]));
    assert_eq!(snapshot["data"]["diagnostics"].as_array().unwrap().len(), 0);

    assert_eq!(ps(&release["data"]["landed_ms"]), 106_000_000_000u64);
    assert_eq!(step2["data"]["edges"][0]["level"], "low");
    assert_eq!(
        clean["data"]["actual"],
        "no diagnostics; a chip warning can show up to 10ms late, a floating input's 60ms"
    );
    assert_eq!(
        close["data"],
        serde_json::json!({ "closed": true, "at_ms": 156.0, "saw": "no warnings" })
    );
    assert_eq!(
        (close["state"].as_str(), Some(ps(&close["t_ms"]))),
        (Some("closed"), Some(0))
    );
}

#[test]
fn a_failing_test_reports_its_line_with_expected_and_actual() {
    let dir = project("open\nstep 10ms\nexpect @led1 lit\nexpect @led1 off\n");
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(
        lines[0],
        "FAIL tests/a.test:3 (scene.jsonc): expect @led1 lit"
    );
    assert_eq!(
        lines[1],
        "  error[expect_failed]: expected @led1 lit at t=10ms"
    );
    assert_eq!(lines[2], "    expected: @led1 lit");
    assert!(
        lines[3].starts_with("    actual:   led1 off, i="),
        "{}",
        lines[3]
    );
    assert_eq!(lines[4], "0 passed, 1 failed");

    let run = orbe(dir.path(), &["test", "--json", "-v"]);
    assert_eq!(run.code, 1);
    let json = run.json();
    assert_eq!(json["ok"], false);
    assert_eq!(
        (
            json["data"]["passed"].as_u64(),
            json["data"]["failed"].as_u64()
        ),
        (Some(0), Some(1))
    );
    let entry = &json["data"]["tests"][0];
    assert_eq!(entry["file"], "tests/a.test");
    assert_eq!(entry["line"], 3);
    assert_eq!(entry["command"], "expect @led1 lit");
    assert_eq!(entry["expected"], "@led1 lit");
    assert!(
        entry["actual"]
            .as_str()
            .unwrap()
            .starts_with("led1 off, i=")
    );
    assert_eq!(entry["error"]["code"], "expect_failed");
    assert_eq!(
        entry["replies"].as_array().unwrap().len(),
        3,
        "the line after the failure never ran"
    );
}

#[test]
fn a_missing_part_is_part_missing_with_the_orbe_add_hint() {
    let dir = project("open\n");
    fs::remove_dir_all(dir.path().join("parts/led-5mm")).unwrap();
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(run.code, 1);
    let entry = &run.json()["data"]["tests"][0];
    assert_eq!(entry["error"]["code"], "part_missing");
    assert!(
        entry["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("orbe add led-5mm"),
        "{entry}"
    );
    let check = orbe(dir.path(), &["check", "scene.jsonc", "--json"]);
    let check_hint = &check.json()["data"]["diagnostics"][0]["hint"];
    assert_eq!(
        &entry["error"]["hint"], check_hint,
        "open gives check's hint"
    );

    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1);
    assert!(
        run.stdout
            .starts_with("FAIL tests/a.test:1: open\n  scene.jsonc:"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("error[part_missing]"), "{}", run.stdout);
    assert!(
        !dir.path().join("parts/led-5mm").exists(),
        "open copies no part"
    );
}

#[test]
fn each_error_code() {
    let cases: &[(&str, &str, &str)] = &[
        ("blink", "usage", "`blink` is not a command"),
        ("step 100ms", "no_session", "no session is open"),
        (
            "open missing.jsonc",
            "io_error",
            "no scene file at missing.jsonc",
        ),
        (
            "open\npress @btn2",
            "unknown_ref",
            "@btn2: no part named `btn2`",
        ),
        (
            "open\nget @nano.D99",
            "unknown_ref",
            "`nano` has no pin or part named `D99`",
        ),
        (
            "open\nexpect @r1 lit",
            "no_reading",
            "`r1` states no `lit` reading",
        ),
        (
            "open\nexpect @led1 high",
            "no_reading",
            "@led1 cannot be high",
        ),
        (
            "open\nexpect @r1.b high",
            "no_reading",
            "no chip pin shares its net",
        ),
        (
            "open\nexpect @led1.i > 5V",
            "no_reading",
            "@led1.i is in A, not V",
        ),
        (
            "open\nget @nano",
            "no_reading",
            "`nano` has no reading of its own",
        ),
        (
            "open\nget @nano.mcu.i",
            "no_reading",
            "the engine reports no `nano.mcu.i`",
        ),
        (
            "open\nexpect @led1 lit",
            "expect_failed",
            "expected @led1 lit",
        ),
        (
            "open\nexpect serial contains \"ready\"",
            "expect_failed",
            "expected serial contains \"ready\"",
        ),
        (
            "open\nstep --until @led1 lit --timeout 5ms",
            "until_timeout",
            "did not hold within 5ms",
        ),
        ("open\npress @r1", "not_settable", "`r1` takes no input"),
        (
            "open\npress @nano",
            "not_settable",
            "`nano` has no engine part of its own",
        ),
        (
            "open\npress @nano.D2",
            "not_settable",
            "@nano.D2 is not a part",
        ),
        (
            "open\npress @btn1\npress @btn1",
            "no_change",
            "`btn1` is already in that state",
        ),
        (
            "open\nrelease @btn1",
            "no_change",
            "`btn1` is already in that state",
        ),
    ];
    for (test, code, message) in cases {
        let (error, _) = failed(test);
        assert_eq!(error["code"], *code, "{test}: {error}");
        assert!(
            error["message"].as_str().unwrap().contains(message),
            "{test}: {error}"
        );
    }
    let (error, _) = failed("open\npress @btn2");
    assert_eq!(error["hint"], "parts: nano, usb, btn1, r2, r1, led1");
    let (_, entry) = failed("open\nexpect serial contains \"ready\"");
    assert_eq!(
        entry["actual"],
        "no serial; serial can reach orbe up to one step (10ms) late"
    );
}

#[test]
fn a_scene_that_does_not_check_refuses_to_open() {
    let dir = project("open\n");
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        text.replace("\"nano.D13\", \"r1.a\"", "\"nano.D14\", \"r1.a\""),
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(
        run.json()["data"]["tests"][0]["error"]["code"],
        "scene_invalid"
    );

    let dir = project("open\n");
    fs::remove_file(dir.path().join("build/button.ino.hex")).unwrap();
    let run = orbe(dir.path(), &["test", "--json"]);
    assert_eq!(
        run.json()["data"]["tests"][0]["error"]["code"],
        "firmware_missing"
    );
}

#[test]
fn test_paths_name_files_or_project_folders() {
    let dir = project("open\nexpect @led1 off\n");
    fs::write(dir.path().join("tests/b.test"), "open\nexpect @led1 lit\n").unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 1);
    assert!(
        run.stdout.starts_with(
            "PASS tests/a.test (scene.jsonc)\nFAIL tests/b.test:2 (scene.jsonc): expect @led1 lit\n"
        ),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("1 passed, 1 failed\n"));

    let run = orbe(dir.path(), &["test", "tests/a.test"]);
    assert_eq!(run.code, 0, "{}", run.stdout);
    assert!(
        run.stdout.starts_with(
            "PASS tests/a.test (scene.jsonc)\n1 passed, 0 failed\nBuild scene.jsonc: not fully checked, 0s simulated\n"
        ),
        "{}",
        run.stdout
    );

    let run = orbe(dir.path(), &["test", "nowhere"]);
    assert_eq!(run.code, 3);
    assert_eq!(
        run.stderr,
        "error[io_error]: no test file or folder at nowhere\n  hint: name a .test file or a project folder\n"
    );

    let run = orbe(dir.path(), &["test", "parts", "--json"]);
    assert_eq!(run.code, 2);
    assert_eq!(run.json()["error"]["code"], "usage");
}

/// The catalog's GL5528 under 10 kohm, and a 10 kohm trimmer at half, seated on a breadboard.
/// From the GL5528 sheet, R is 15 kohm at 10 lx, the centre of its 10 to 20 kohm, and falls 0.6
/// decades per decade of light, to 3.768 kohm at 100 lx and 946.4 ohm at 1000 lx. In the dark
/// it is 1 Mohm. `ldr.a` is `V(5V) * R / (10k + R)` and the wiper is half the 5V pin, which sits
/// one USB diode drop under the host's 5 V, at 4.756 V.
#[test]
fn the_breadboard_ldr_follows_its_sheet_and_the_trimmer_divides() {
    let dir = common::overlaid(
        &common::repo().join("packages/scene/tests/good/ldr_and_trimmer_on_a_breadboard"),
    );
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(
        dir.path().join("tests/light.test"),
        "\
open
expect @trim.wiper > 2.3818V   # t=0 reset draw, 4.766 V / 2: 2.3828 V
expect @trim.wiper < 2.3838V
step 70ms
expect @trim.wiper > 2.3772V   # past the 66 ms start from reset, running draw, 4.756 V / 2: 2.3782 V
expect @trim.wiper < 2.3792V
set light 10
step 1ms
expect @ldr.a > 2.8528V   # 15 kohm: 2.8538 V
expect @ldr.a < 2.8548V
set light 100
step 1ms
expect @ldr.a > 1.3007V   # 3.768 kohm: 1.3017 V
expect @ldr.a < 1.3027V
set light 1000
step 1ms
expect @ldr.a > 0.4102V   # 946.4 ohm: 0.4112 V
expect @ldr.a < 0.4122V
set light 0
step 1ms
expect @ldr.a > 4.7086V   # 1 Mohm: 4.7096 V
expect @ldr.a < 4.7106V
expect no diagnostics
",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

/// The scene's 10 kohm over a light-dependent resistor, whose resistance is `10 kohm * 10 lx /
/// light`. The scene holds 300 lx and steps to 50 lx at 20 ms. `ldr.v` is `V(5V) * R / (10k + R)`,
/// with the Nano's 5V pin at 4.761 V on USB.
#[test]
fn set_light_moves_the_divider_to_the_curve_s_value() {
    let dir = common::overlaid(&common::repo().join("packages/scene/tests/good/world_ldr"));
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(
        dir.path().join("tests/light.test"),
        "\
open
step 10ms
expect @ldr.v > 0.15V   # 300 lx: 333 ohm, 0.154 V
expect @ldr.v < 0.16V
step 15ms
expect @ldr.v > 0.78V   # 50 lx from 20 ms: 2 kohm, 0.794 V
expect @ldr.v < 0.80V
set light 1000
step 1ms
expect @ldr.v > 0.045V  # 100 ohm, 0.0471 V
expect @ldr.v < 0.050V
set light 0
step 1ms
expect @ldr.v > 4.7V    # the dark: 1 Mohm, 4.715 V
",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("\n  set light to 1000 lx at t=25ms; reads show it after t=25ms\n"),
        "{}",
        run.stdout
    );

    fs::write(
        dir.path().join("tests/light.test"),
        "open\nstep 1ms\nset light 80\nexpect @ldr.v > 0V\n",
    )
    .unwrap();
    let json = live::replies_in(&dir);
    assert_eq!(
        json[2]["data"],
        serde_json::json!({
            "quantity": "light",
            "value": 80.0,
            "unit": "lx",
            "landed_ms": 1.0,
            "dropped": 1,
        }),
        "a set at 1 ms lands then, and drops the scene's step at 20 ms"
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("\n  set light to 80 lx at t=1ms; dropped 1 later scheduled step of light\n"),
        "{}",
        run.stdout
    );

    fs::write(
        dir.path().join("tests/light.test"),
        "open\nstep 25ms\nset light 50\nexpect @ldr.v > 0V\n",
    )
    .unwrap();
    let json = live::replies_in(&dir);
    assert_eq!(json[2]["ok"], true, "{}", json[2]);
    assert_eq!(
        json[2]["data"],
        serde_json::json!({
            "quantity": "light",
            "value": 50.0,
            "unit": "lx",
            "landed_ms": 20.0,
            "already": true,
        }),
        "50 lx is already in force after the scene's step at 20 ms"
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("\n  light is already 50 lx\n"),
        "{}",
        run.stdout
    );

    let (error, _) = failed("open\nset humidity 40\n");
    assert_eq!(error["code"], "not_settable");
    assert_eq!(error["message"], "the scene does not declare humidity");

    let (error, _) = failed("open\nget humidity\n");
    assert_eq!(error["code"], "not_settable");
    assert_eq!(error["message"], "the scene does not declare humidity");
}

/// `get light` reads the world value in force now. A `set` lands later, so the next `get`
/// still shows the previous value until a `step` passes that landing.
#[test]
fn get_light_reads_the_value_in_force_and_world_dot_reads_the_same() {
    let dir = common::overlaid(&common::repo().join("packages/scene/tests/good/world_ldr"));
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(
        dir.path().join("tests/light.test"),
        "\
open
get light
set light 80
get light
step 21ms
get light
get @world.light
expect @ldr.v > 0V
",
    )
    .unwrap();
    let json = live::replies_in(&dir);
    let world = |n: usize, value: f64| {
        assert_eq!(
            json[n]["data"],
            serde_json::json!({ "quantity": "light", "value": value, "unit": "lx" }),
            "{}",
            json[n]
        );
    };
    world(1, 300.0);
    assert_eq!(
        json[2]["data"],
        serde_json::json!({
            "quantity": "light",
            "value": 80.0,
            "unit": "lx",
            "landed_ms": 1e-9,
            "dropped": 1,
        }),
        "the set lands at 1 ps, drops the 20 ms step, and carries no already flag"
    );
    world(3, 300.0);
    world(5, 80.0);
    world(6, 80.0);

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stdout.matches("\n  light 300 lx\n").count(),
        2,
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "\n  set light to 80 lx at t=0.000000001ms; dropped 1 later scheduled step of light\n"
        ),
        "{}",
        run.stdout
    );
    assert_eq!(
        run.stdout.matches("\n  light 80 lx\n").count(),
        2,
        "{}",
        run.stdout
    );
}

/// Setting light while three later steps are pending lands now and drops them. Temperature's
/// step still runs. A test file's `set` is this same command.
#[test]
fn set_light_now_drops_later_steps_and_leaves_temperature() {
    let dir = common::overlaid(&common::repo().join("packages/scene/tests/good/world_ldr"));
    live::edit_scene(
        &dir,
        "    \"temperature\": 30,\n    \"light\": { \"initial\": 300, \"steps\": [{ \"at\": \"20ms\", \"to\": 50 }] },",
        "    \"temperature\": { \"initial\": 30, \"steps\": [{ \"at\": \"40ms\", \"to\": 40 }] },\n    \"light\": { \"initial\": 300, \"steps\": [{ \"at\": \"30ms\", \"to\": 80 }, { \"at\": \"50ms\", \"to\": 50 }, { \"at\": \"70ms\", \"to\": 10 }] },",
    );
    fs::create_dir_all(dir.path().join("tests")).unwrap();
    fs::write(
        dir.path().join("tests/light.test"),
        "\
open
step 1ms
set light 1000
step 20ms
get light
get temperature
step 60ms
get light
get temperature
",
    )
    .unwrap();
    let json = live::replies_in(&dir);
    assert_eq!(
        json[2]["data"],
        serde_json::json!({
            "quantity": "light",
            "value": 1000.0,
            "unit": "lx",
            "landed_ms": 1.0,
            "dropped": 3,
        }),
        "{}",
        json[2]
    );
    let world = |n: usize, quantity: &str, value: f64, unit: &str| {
        assert_eq!(
            json[n]["data"],
            serde_json::json!({ "quantity": quantity, "value": value, "unit": unit }),
            "{}",
            json[n]
        );
    };
    world(4, "light", 1000.0, "lx");
    world(5, "temperature", 30.0, "degC");
    world(7, "light", 1000.0, "lx");
    world(8, "temperature", 40.0, "degC");

    fs::write(
        dir.path().join("tests/light.test"),
        "\
open
step 1ms
set light 1000
step 20ms
expect @ldr.v > 0.045V
expect @ldr.v < 0.050V
step 60ms
expect @ldr.v > 0.045V
expect @ldr.v < 0.050V
",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains(
            "\n  set light to 1000 lx at t=1ms; dropped 3 later scheduled steps of light\n"
        ),
        "{}",
        run.stdout
    );
}

/// A Nano's A6 and A7 are the TQFP's ADC6 and ADC7. Dividers from 5V put 2/3 of it on A6 and
/// 1/3 on A7, and the sketch prints both codes every 10 ms from 66 ms after power-on.
#[test]
fn a_nano_reads_the_voltage_on_a6_and_a7() {
    let dir = project(
        "\
open
step 116ms
expect serial contains \"A6=682 A7=341\"
expect no diagnostics
",
    );
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/analog_a6_a7.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "r6a": { "type": "resistor-axial", "resistance": "10k" },
    "r6b": { "type": "resistor-axial", "resistance": "20k" },
    "r7a": { "type": "resistor-axial", "resistance": "20k" },
    "r7b": { "type": "resistor-axial", "resistance": "10k" },
  },
  "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
  "wires": [
    ["nano.5V", "r6a.a"],
    ["r6a.b", "nano.A6"],
    ["nano.A6", "r6b.a"],
    ["r6b.b", "nano.GND"],
    ["nano.5V", "r7a.a"],
    ["r7a.b", "nano.A7"],
    ["nano.A7", "r7b.a"],
    ["r7b.b", "nano.GND"],
  ],
}
"#,
    )
    .unwrap();
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/analog_a6_a7.hex"),
        dir.path().join("build/analog_a6_a7.ino.hex"),
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

/// A Nano reads a DHT22 every 2 s, from 2 s on, and prints what it read. A read sends what the
/// sensor measured as the read before it ended, so a set after the first read shows on the third.
#[test]
fn set_temperature_and_humidity_change_a_later_dht22_reading() {
    let dir = project(
        "\
open
step 2100ms
expect serial contains \"n=1 t=23.4 h=61.7\"
set temperature 30
set humidity 40
step 2000ms
expect serial contains \"n=2 t=23.4 h=61.7\"
step 2000ms
expect serial contains \"n=3 t=30.0 h=40.0\"
expect no diagnostics
",
    );
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/dht22.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "dht": { "type": "dht22" },
    "rp": { "type": "resistor-axial", "resistance": "5.1k" },
  },
  "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
  "wires": [
    ["nano.5V", "dht.VDD"],
    ["nano.GND", "dht.GND"],
    ["nano.D2", "dht.DATA"],
    ["nano.5V", "rp.a"],
    ["rp.b", "dht.DATA"],
    ["nano.5V", "nano.AREF"],
  ],
  "world": { "temperature": 23.4, "humidity": 61.7 },
}
"#,
    )
    .unwrap();
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/dht22.hex"),
        dir.path().join("build/dht22.ino.hex"),
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}

fn bmp_scene(dir: &std::path::Path, extra_parts: &str, wires: &str) {
    fs::copy(
        common::repo().join("packages/engine/tests/firmware/sketch/bmp280.hex"),
        dir.join("build/bmp280.ino.hex"),
    )
    .unwrap();
    fs::write(
        dir.join("scene.jsonc"),
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/bmp280.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    {extra_parts}
    "mod": {{ "type": "gy-bmp280" }}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [{wires}]
}}"#
        ),
    )
    .unwrap();
}

/// A transcript that reads one temperature and one pressure, expects the stock sketch's
/// `config_in_normal` warning, then prints what else warned.
const BMP_READS: &str = "open\nstep 1ms\nset temperature 20\nset pressure 101325\n\
step --until serial contains \" Pa\" --timeout 2s\n\
expect serial contains \"Temperature = 20.00\"\n\
expect serial contains \"Pressure = 101325.02\"\n\
expect warning chip.protocol config_in_normal @mod.u\nsnapshot\n";

/// An `expect warning` on a code that checks several rules names one. A line with none is
/// refused with the line to write, for the rule that fired.
#[test]
fn an_expect_warning_with_no_rule_prints_the_line_to_write() {
    let dir = project(&BMP_READS.replace("chip.protocol config_in_normal", "chip.protocol"));
    bmp_scene(
        dir.path(),
        "",
        r#"["nano.5V", "mod.VCC"], ["nano.GND", "mod.GND"], ["nano.A4", "mod.SDA"], ["nano.A5", "mod.SCL"]"#,
    );
    let run = orbe(dir.path(), &["test"]);
    assert_eq!(run.code, 2, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("`chip.protocol` checks several rules, and this line names none")
            && run
                .stdout
                .contains("write `expect warning chip.protocol config_in_normal @mod.u`"),
        "{}",
        run.stdout
    );
}

/// Powering the 3.3 V module from the Nano's 5V pin is past Table 3. The sensor still reads,
/// and the run warns on VDD past 4.25 V.
#[test]
fn a_bmp280_on_5v_still_reads_and_warns_it_is_past_the_sheet() {
    let dir = project(&format!(
        "{BMP_READS}expect warning rating.voltage @mod.VCC\n"
    ));
    bmp_scene(
        dir.path(),
        "",
        r#"["nano.5V", "mod.VCC"], ["nano.GND", "mod.GND"], ["nano.A4", "mod.SDA"], ["nano.A5", "mod.SCL"]"#,
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("warning[rating.voltage] mod.VCC reaches")
            && run.stdout.contains("4.25 V rating"),
        "{}",
        run.stdout
    );
}

/// The module on the Nano's 3V3 with SDA and SCL straight to A4 and A5, no level shifter.
/// The Nano's 5 V pull-ups lift both lines past VDDIO + 0.3 V. The sensor still reads, and the
/// run warns on both pins.
#[test]
fn a_bmp280_on_the_nano_s_5_v_i2c_lines_reads_and_warns_on_sda_and_scl() {
    let dir = project(&format!("{BMP_READS}{I2C_LINES_WARN}"));
    bmp_scene(
        dir.path(),
        "",
        r#"["nano.3V3", "mod.VCC"], ["nano.GND", "mod.GND"], ["nano.A4", "mod.SDA"], ["nano.A5", "mod.SCL"]"#,
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_i2c_lines_warn(&run.stdout);
    assert!(!run.stdout.contains("] mod.VCC"), "{}", run.stdout);
}

/// The test lines that ask for the warnings on SDA and SCL.
const I2C_LINES_WARN: &str =
    "expect warning rating.voltage @mod.SDA\nexpect warning rating.voltage @mod.SCL\n";

/// SDA and SCL past their rating, as one line for the two pins of the module.
fn assert_i2c_lines_warn(stdout: &str) {
    let line = stdout
        .lines()
        .find(|line| line.contains("warning[rating.voltage] mod.S"))
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(
        line.contains("mod.SDA") && line.contains("mod.SCL") && line.contains("likewise"),
        "{line}"
    );
}

/// A GY-BMP280 on the Nano's 3V3 sharing A4/A5 with a 5 V `lcd1602-i2c` backpack.
/// The backpack's 4.7 kohm pull-ups to 5 V feed about 0.2 mA through the GY-BMP280's
/// 10 kohm pull-ups into 3V3. On a host-connected Nano, the CH340G's internal 3.3 V
/// domain (~4.8 mA on V3) sinks that back-feed so `mod.VCC` stays near 3.295 V with
/// no VDD/VDDIO over-voltage warning (only SDA and SCL warn from the 5 V pull-ups).
#[test]
fn a_bmp280_on_nano_3v3_sharing_i2c_with_5v_lcd_does_not_warn_on_vdd() {
    let dir = project(&format!(
        "{BMP_READS}get @mod.VCC\nexpect @mod.VCC > 3.25V\nexpect @mod.VCC < 3.35V\n{I2C_LINES_WARN}"
    ));
    bmp_scene(
        dir.path(),
        r#""lcd": { "type": "lcd1602-i2c" },"#,
        r#"["nano.3V3", "mod.VCC"], ["nano.GND", "mod.GND"], ["nano.A4", "mod.SDA"], ["nano.A5", "mod.SCL"], ["nano.5V", "lcd.VCC"], ["nano.GND", "lcd.GND"], ["nano.A4", "lcd.SDA"], ["nano.A5", "lcd.SCL"]"#,
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let vcc = labeled(&run.stdout, "mod.VCC");
    assert!((vcc - 3.295).abs() < 0.01, "mod.VCC {vcc}\n{}", run.stdout);
    assert!(
        !run.stdout.contains("] mod.VCC"),
        "false VDD/VDDIO over-voltage warning:\n{}",
        run.stdout
    );
    assert_i2c_lines_warn(&run.stdout);
}

/// An open VCC leaves the BMP280 off. The module's pull-ups then tie SDA and SCL to its dead
/// rail: once the Nano pulls SDA low, SCL sits near 1.7 V, under the Nano's input high, and
/// Wire waits on it. The sketch prints its banner and never a reading.
#[test]
fn an_unpowered_bmp280_holds_the_bus_and_the_sketch_never_reads() {
    let dir = project(&format!(
        "open\nstep 500ms\nexpect serial contains \"BMP280 test\"\nexpect @mod.VCC < 1.71V\nexpect @mod.SCL < 2V\nsnapshot\nexpect warning scene.unconnected @mod.VCC\n{I2C_LINES_WARN}"
    ));
    bmp_scene(
        dir.path(),
        "",
        r#"["nano.GND", "mod.GND"], ["nano.A4", "mod.SDA"], ["nano.A5", "mod.SCL"]"#,
    );
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(!run.stdout.contains("Temperature ="), "{}", run.stdout);
    assert!(!run.stdout.contains("config_in_normal"), "{}", run.stdout);
}

/// A GY-BMP280 sharing I2C with a powered SSD1306 OLED module whose own VCC is left unwired
/// gets back-powered through the OLED's 4.7 kohm pull-ups and its own 10 kohm pull-ups. The
/// floating VCC rises above 1.71 V while idle, then sags under 1.71 V during I2C traffic and
/// conversions, emitting `rating.supply_low`. Wiring `mod.VCC` to `board.3V3` keeps it silent.
#[test]
fn a_bmp280_back_powered_through_oled_pullups_warns_supply_low_and_powered_stays_silent() {
    let setup = |powered: bool, transcript: &str| {
        let dir = project(transcript);
        fs::copy(
            common::repo().join("blocks/devkitc-gy-bmp280/build/bmp280.ino.bin"),
            dir.path().join("build/bmp280.ino.bin"),
        )
        .unwrap();
        fs::copy(
            common::repo().join("blocks/devkitc-gy-bmp280/build/bmp280.ino.partitions.bin"),
            dir.path().join("build/bmp280.ino.partitions.bin"),
        )
        .unwrap();
        let mod_vcc = if powered {
            r#"["board.3V3", "mod.VCC"],"#
        } else {
            ""
        };
        fs::write(
            dir.path().join("scene.jsonc"),
            format!(
                r#"{{
  "format": 4,
  "parts": {{
    "board": {{
      "type": "esp32s3-devkitc-1",
      "app": "build/bmp280.ino.bin",
      "partitions": "build/bmp280.ino.partitions.bin",
    }},
    "usb": {{ "type": "usb-cable-micro-b" }},
    "oled": {{ "type": "oled-ssd1306-128x64" }},
    "mod": {{ "type": "gy-bmp280" }},
  }},
  "layout": {{ "board": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "board.j2" }} }},
  "nets": {{ "GND": "board.GND" }},
  "wires": [
    ["board.3V3", "oled.VCC"],
    ["board.GND", "oled.GND"],
    ["board.GPIO9", "oled.SCL"],
    ["board.GPIO8", "oled.SDA"],
    {mod_vcc}
    ["board.GND", "mod.GND"],
    ["board.GPIO9", "mod.SCL"],
    ["board.GPIO8", "mod.SDA"],
  ],
}}"#
            ),
        )
        .unwrap();
        dir
    };

    let back_powered = setup(
        false,
        &format!(
            "open\nstep 1500ms\nexpect warning rating.supply_low @mod\nexpect warning scene.unconnected @mod.VCC\nsnapshot\n{I2C_LINES_WARN}"
        ),
    );
    let run = orbe(back_powered.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("warning[rating.supply_low] mod.VCC")
            && run.stdout.contains("below its 1.71 V minimum"),
        "{}",
        run.stdout
    );

    let powered = setup(
        true,
        "open\nstep --until serial contains \" Pa\" --timeout 3s\nexpect serial contains \"Temperature = 25.00\"\nsnapshot\n\
         expect warning chip.protocol config_in_normal @mod.u\n",
    );
    let run = orbe(powered.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        !run.stdout.contains("rating.supply_low] mod"),
        "{}",
        run.stdout
    );
}

/// `set pressure 30000` then `set pressure 101325` before time moves drops the pending step.
/// The same for temperature. The value a read sees never changed.
#[test]
fn set_pressure_back_before_time_moves_keeps_the_value_in_force() {
    let dir = project(
        "open\nset pressure 30000\nset pressure 101325\nset temperature 0\nset temperature 25\nexpect no diagnostics\n",
    );
    fs::copy(
        common::repo().join("blocks/devkitc-gy-bmp280/scene.jsonc"),
        dir.path().join("scene.jsonc"),
    )
    .unwrap();
    fs::copy(
        common::repo().join("blocks/devkitc-gy-bmp280/build/bmp280.ino.bin"),
        dir.path().join("build/bmp280.ino.bin"),
    )
    .unwrap();
    fs::copy(
        common::repo().join("blocks/devkitc-gy-bmp280/build/bmp280.ino.partitions.bin"),
        dir.path().join("build/bmp280.ino.partitions.bin"),
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("set pressure to 30000 Pa at t=0.000000001ms"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("pressure is already 101325 Pa; dropped 1 later scheduled step of pressure"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains(
            "temperature is already 25 degC; dropped 1 later scheduled step of temperature"
        ),
        "{}",
        run.stdout
    );
}

#[test]
fn nano_lcd1602_i2c_reads_and_checks_text_and_backlight() {
    let dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks/nano-lcd1602-i2c"), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    common::link_parts(dir.path());
    fs::write(
        dir.path().join("tests/hello.test"),
        "\
open
step 1200ms
get @lcd.text
get @lcd.backlight
get @lcd
expect @lcd.backlight lit
expect @lcd.text line 0 \"Hello\"
expect @lcd.text line 1 \"orbe 16x2 LCD\"
expect @lcd.text contains \"orbe\"
expect no diagnostics
",
    )
    .unwrap();

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("Hello"), "{}", run.stdout);
    assert!(run.stdout.contains("orbe 16x2 LCD"), "{}", run.stdout);
    assert!(run.stdout.contains("lcd.backlight lit"), "{}", run.stdout);

    let json = replies_in(&dir);
    assert_eq!(json[2]["data"]["kind"], "text");
    assert_eq!(json[2]["data"]["value"]["on"], true);
    assert_eq!(json[2]["data"]["value"]["backlight"], true);
    assert_eq!(json[2]["data"]["value"]["lines"][0], "Hello           ");
    assert_eq!(json[2]["data"]["value"]["lines"][1], "orbe 16x2 LCD   ");
    assert_eq!(json[3]["data"]["kind"], "backlight");
    assert_eq!(json[3]["data"]["value"]["state"], "lit");
    assert_eq!(json[4]["data"]["refs"][0], "lcd");
    assert_eq!(json[4]["data"]["kind"], json[2]["data"]["kind"]);
    assert_eq!(json[4]["data"]["value"], json[2]["data"]["value"]);
}

/// An LCD set to 0x3F leaves the Block's sketch, which writes to 0x27, unanswered.
#[test]
fn an_lcd_at_0x3f_does_not_answer_a_sketch_for_0x27() {
    let dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks/nano-lcd1602-i2c"), dir.path());
    fs::remove_file(dir.path().join("block.jsonc")).unwrap();
    common::link_parts(dir.path());
    let scene = dir.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    let set = text.replace(
        r#""type": "lcd1602-i2c""#,
        r#""type": "lcd1602-i2c", "address": "0x3F""#,
    );
    assert_ne!(set, text);
    fs::write(&scene, set).unwrap();
    fs::write(
        dir.path().join("tests/hello.test"),
        "open\nstep 1200ms\nexpect @lcd.backlight dark\n",
    )
    .unwrap();
    let run = orbe(dir.path(), &["test", "-v"]);
    assert!(
        run.stdout.contains("lcd.backlight dark"),
        "{}{}",
        run.stdout,
        run.stderr
    );
}

#[test]
fn get_on_servo_and_oled_reads_their_part_readings() {
    // SG90 servo: `get @servo` reports its angle in text and JSON, matching `@servo.angle`.
    let servo_dir = tempfile::tempdir().unwrap();
    common::copy_dir(
        &common::repo().join("blocks/nano-servo-sweep"),
        servo_dir.path(),
    );
    fs::remove_file(servo_dir.path().join("block.jsonc")).unwrap();
    common::link_parts(servo_dir.path());
    fs::write(
        servo_dir.path().join("tests/sweep.test"),
        "open\nstep 250ms\nget @servo\nget @servo.angle\nsnapshot\nexpect no diagnostics\n",
    )
    .unwrap();
    let run = orbe(servo_dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("servo angle="), "{}", run.stdout);
    let json = replies_in(&servo_dir);
    assert_eq!(json[2]["data"]["refs"][0], "servo");
    assert_eq!(json[2]["data"]["kind"], "part");
    assert_eq!(json[2]["data"]["value"]["angle"], json[3]["data"]["value"]);
    assert_eq!(
        json[4]["data"]["parts"][3]["value"]["angle"],
        json[3]["data"]["value"]
    );

    // SSD1306 OLED module: `get @oled` matches `get @oled.display.screen` in text and JSON.
    let oled_dir = tempfile::tempdir().unwrap();
    common::copy_dir(&common::repo().join("blocks/nano-oled"), oled_dir.path());
    fs::remove_file(oled_dir.path().join("block.jsonc")).unwrap();
    common::link_parts(oled_dir.path());
    fs::write(
        oled_dir.path().join("tests/hello.test"),
        "open\nstep 200ms\nget @oled\nget @oled.display.screen\nget @oled.display\nexpect no diagnostics\n",
    )
    .unwrap();
    let run = orbe(oled_dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("oled ssd1306 128x64 on,"),
        "{}",
        run.stdout
    );
    let json_run = orbe(oled_dir.path(), &["test", "--json", "-v"]);
    assert_eq!(json_run.code, 0, "{}{}", json_run.stdout, json_run.stderr);
    let json: Vec<serde_json::Value> = json_run.json()["data"]["tests"][0]["replies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["reply"].clone())
        .collect();
    assert_eq!(json[2]["data"]["refs"][0], "oled");
    assert_eq!(json[2]["data"]["kind"], "screen");
    assert_eq!(json[2]["data"]["value"], json[3]["data"]["value"]);
    assert_eq!(json[4]["data"]["refs"][0], "oled.display");
    assert_eq!(json[4]["data"]["kind"], "screen");
    assert_eq!(json[4]["data"]["value"], json[3]["data"]["value"]);
}
