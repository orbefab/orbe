//! A 3.3 V SPI display on a 5 V Nano: the Nano LCD Block with the panel's `VCC` moved to the
//! Nano's `3V3`. The Nano sends its SPI bytes as records, so the frame draws in about a second,
//! and the 5 V highs on the panel's data and clock lines warn, since they pass its input rating.

#![cfg(unix)]

mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use live::{common, orbe};

/// Once the panel on another supply kept every SPI byte on its edges, an analog solve for each,
/// and the first frame stopped the step at 684 ms as stuck after two minutes.
#[test]
fn a_3v3_panel_on_a_5v_nano_draws_its_frame_and_warns_on_din_and_clk() {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    let block = common::repo().join("blocks/nano-lcd-st7789");
    for file in ["build/hello.ino.hex", "tests/hello.screen"] {
        let to = dir.path().join(file);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(block.join(file), to).unwrap();
    }
    let scene = fs::read_to_string(block.join("scene.jsonc")).unwrap();
    let five_volt = r#"["bb.b12", "bb.g20""#;
    assert!(scene.contains(five_volt), "the Block wires 5V to VCC");
    let scene = scene.replace(five_volt, r#"["bb.b2", "bb.g20""#);
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    let over = |pin: &str| {
        format!("expect diagnostics contains \"{pin} sees its high at 4.76 V, over the 3.59 V\"\n")
    };
    let test = [
        "open\nstep 1500ms\nexpect @lcd.display.screen shows tests/hello.screen\n".to_string(),
        over("(lcd.DIN) on #net.lcd__DIN"),
        over("(lcd.CLK) on #net.lcd__CLK"),
    ]
    .concat();
    fs::write(dir.path().join("tests/hello.test"), test).unwrap();

    let run = orbe(dir.path(), &["test", "-v"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
}
