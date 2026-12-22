//! A 3.3 V SPI display on a 5 V Nano. The Nano sends its SPI bytes as records, so the frame
//! draws in about a second. Wired straight to the Nano's pins, the 5 V highs on the panel's
//! data and clock lines warn, since they pass its input rating. Wired through dividers, as the
//! panel's sheet asks of a 5 V host, and fed from a 3.3 V regulator that can carry the module,
//! it draws with no warning.

#![cfg(unix)]

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use live::{common, orbe};

/// A folder with the Nano LCD Block's firmware and reference screen, and `scene`.
fn project(scene: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let block = common::repo().join("blocks/nano-lcd-st7789");
    for file in ["build/hello.ino.hex", "tests/hello.screen"] {
        let to = dir.path().join(file);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(block.join(file), to).unwrap();
    }
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    dir
}

/// Once the panel on another supply kept every SPI byte on its edges, an analog solve for each,
/// and the first frame stopped the step at 684 ms as stuck after two minutes. `CLK` sits on
/// `D13`, whose L LED draws about 3 mA through 1 kohm, so its high is 4.66 V where `DIN`'s is
/// 4.74 V. It once read the same on both, as the level check left the LED out. The module's
/// panel and backlight draw more than the Nano's `3V3` can give, so the rail sags to about
/// 2.9 V and the input rating with it. `CS`, `DC` and `RST` sit on plain pins and pass the
/// rating too.
#[test]
fn a_3v3_panel_on_a_5v_nano_draws_its_frame_and_warns_on_din_and_clk() {
    let block = common::repo().join("blocks/nano-lcd-st7789");
    let scene = fs::read_to_string(block.join("scene.jsonc")).unwrap();
    let five_volt = r#"["bb.b12", "bb.g20""#;
    assert!(scene.contains(five_volt), "the Block wires 5V to VCC");
    let dir = project(&scene.replace(five_volt, r#"["bb.b2", "bb.g20""#));
    let test = "open\nstep 1500ms\nexpect @lcd.display.screen shows tests/hello.screen\n\
expect warning chip.link_levels @lcd.DIN\nexpect warning chip.link_levels @lcd.CLK\n\
expect warning regulator.current_limit @nano.3V3\n\
expect warning chip.link_levels @lcd.CS\nexpect warning rating.voltage @lcd\n";
    fs::write(dir.path().join("tests/hello.test"), test).unwrap();

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for (pin, volts) in [("lcd.DIN", "4.74"), ("lcd.CLK", "4.66")] {
        let over = format!("but {pin} sees its high at {volts} V, over the 3.23 V");
        assert!(run.stdout.contains(&over), "{over}\n{}", run.stdout);
    }
}

/// An `accept` of `chip.link_levels` covers the taker's pin, the input the level breaks. The
/// panel's `CLK` accepted covers its own warning, and the Nano's `D11` accepted covers none, as
/// every part on that line shares it, so `DIN`'s warning stays a problem.
#[test]
fn a_link_levels_accept_covers_the_taker_it_names() {
    let block = common::repo().join("blocks/nano-lcd-st7789");
    let scene = fs::read_to_string(block.join("scene.jsonc")).unwrap();
    let accept = |pin: &str| {
        format!(
            r#""accept": [{{ "warning": "chip.link_levels", "pin": "{pin}", "why": "5 V host" }}] }}"#
        )
    };
    let scene = scene
        .replace(r#"["bb.b12", "bb.g20""#, r#"["bb.b2", "bb.g20""#)
        .replace(
            r#""firmware": "build/hello.ino.hex" }"#,
            &format!(r#""firmware": "build/hello.ino.hex", {}"#, accept("D11")),
        )
        .replace(
            r#""type": "lcd-st7789-240x240" }"#,
            &format!(r#""type": "lcd-st7789-240x240", {}"#, accept("CLK")),
        );
    assert_eq!(scene.matches("chip.link_levels").count(), 2, "{scene}");
    let dir = project(&scene);
    let test = "open\nstep 1500ms\nexpect warning regulator.current_limit @nano.3V3\n\
expect warning chip.link_levels @lcd.CS\nexpect warning rating.voltage @lcd\n";
    fs::write(dir.path().join("tests/hello.test"), test).unwrap();

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    for line in [
        "  problem      warning[chip.link_levels] nano.D11 sent an SPI record",
        "  accepted     chip.link_levels on nano.D11 in the scene, raised by no test. Reason given: 5 V host\n",
        "  accepted     chip.link_levels on lcd.CLK in the scene. Seen: nano.D13 sent an SPI record",
    ] {
        assert!(run.stdout.contains(line), "{line}\n{}", run.stdout);
    }
}

/// Two panels share the Nano's `D11` and `D13`, straight, so the 5 V highs pass the input rating
/// of both on each line. Whichever panel accepts its warnings, they cover that panel, and the
/// other's stay problems.
#[test]
fn two_panels_on_one_5v_bus_each_warn_and_take_their_own_accept() {
    let entry = |pin: &str| {
        format!(r#"{{ "warning": "chip.link_levels", "pin": "{pin}", "why": "5 V host" }}"#)
    };
    let accept = format!(r#", "accept": [{}, {}]"#, entry("DIN"), entry("CLK"));
    for (accepted, open) in [("lcd1", "lcd2"), ("lcd2", "lcd1")] {
        let mut parts = String::new();
        let mut wires = String::new();
        for lcd in ["lcd1", "lcd2"] {
            let accept = if lcd == accepted { accept.as_str() } else { "" };
            parts += &format!(
                r#""{lcd}": {{ "type": "lcd-st7789-240x240"{accept} }},
    "#
            );
            wires += &format!(
                r#"["reg.VOUT", "{lcd}.VCC"], ["nano.GND", "{lcd}.GND"], ["nano.GND", "{lcd}.CS"],
    ["reg.VOUT", "{lcd}.RST"], ["nano.GND", "{lcd}.BL"], ["dc_top.b", "{lcd}.DC"],
    ["nano.D11", "{lcd}.DIN"], ["nano.D13", "{lcd}.CLK"],
    "#
            );
        }
        let scene = format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/hello.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "reg": {{ "type": "xc6206-sot23" }},
    "dc_top": {{ "type": "resistor-axial", "resistance": "1k" }},
    "dc_bottom": {{ "type": "resistor-axial", "resistance": "2k" }},
    {parts}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    ["nano.5V", "reg.VIN"], ["nano.GND", "reg.VSS"],
    ["nano.D7", "dc_top.a"], ["dc_top.b", "dc_bottom.a"], ["dc_bottom.b", "nano.GND"],
    {wires}
  ],
}}
"#
        );
        let dir = project(&scene);
        let test = "open\nstep 480ms\nexpect @reg.VOUT > 3.2V\n";
        fs::write(dir.path().join("tests/hello.test"), test).unwrap();

        let run = orbe(dir.path(), &["test", "-v"]);
        assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
        let problems: Vec<&str> = (run.stdout.lines())
            .filter(|line| line.starts_with("  problem "))
            .collect();
        assert_eq!(problems.len(), 2, "{}", run.stdout);
        for pin in ["DIN", "CLK"] {
            let sees = format!("but {open}.{pin} ");
            assert!(
                problems.iter().any(|line| line.contains(&sees)),
                "{sees}\n{}",
                run.stdout
            );
            let covers = format!(
                "  accepted     chip.link_levels on {accepted}.{pin} in the scene. Seen: nano."
            );
            assert!(run.stdout.contains(&covers), "{covers}\n{}", run.stdout);
        }
    }
}

/// The panel on a 3.3 V regulator from the Nano's `5V`, wired as its sheet asks of a 5 V host.
/// The Nano's own `3V3` cannot feed the module's panel and backlight. 1 kohm and 2 kohm
/// dividers bring `DIN`, `CLK` and `DC` to 3.2 V, `CS` is tied to ground and `RST` and `BL` to
/// the regulator's output. The bytes reach it as records at the divided levels, so it draws the Block's frame in
/// about a second with no warning. Once the dividers kept every byte on its edges, which the
/// panel cannot read, so it warned rule `bus` and stayed dark after minutes.
#[test]
fn a_3v3_panel_behind_dividers_draws_its_frame_with_no_warning() {
    let mut parts = String::new();
    let mut wires = String::new();
    for (pin, line) in [("D11", "DIN"), ("D13", "CLK"), ("D7", "DC")] {
        let name = line.to_lowercase();
        parts += &format!(
            r#""{name}_top": {{ "type": "resistor-axial", "resistance": "1k" }},
    "{name}_bottom": {{ "type": "resistor-axial", "resistance": "2k" }},
    "#
        );
        wires += &format!(
            r#"["nano.{pin}", "{name}_top.a"], ["{name}_top.b", "lcd.{line}"],
    ["{name}_bottom.a", "lcd.{line}"], ["{name}_bottom.b", "nano.GND"],
    "#
        );
    }
    let scene = format!(
        r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/hello.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "lcd": {{ "type": "lcd-st7789-240x240" }},
    "reg": {{ "type": "xc6206-sot23" }},
    {parts}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [
    ["nano.5V", "reg.VIN"], ["nano.GND", "reg.VSS"],
    ["reg.VOUT", "lcd.VCC"], ["nano.GND", "lcd.GND"], ["nano.GND", "lcd.CS"],
    ["reg.VOUT", "lcd.RST"], ["reg.VOUT", "lcd.BL"],
    {wires}
  ],
}}
"#
    );
    let dir = project(&scene);
    let test = "open\nstep 1500ms\nexpect @lcd.display.screen shows tests/hello.screen\nexpect no diagnostics\n";
    fs::write(dir.path().join("tests/hello.test"), test).unwrap();

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}
