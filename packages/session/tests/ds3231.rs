//! The DS3231 module (`ds3231-module`) on a Nano, driven by RTClib, and the plant light Block
//! through a power cut.

use std::path::{Path, PathBuf};

use orbe_session::{Command, Files, Live};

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

fn open(scene: &str, hex: &str) -> Live {
    let block = r#"{ "format": 1, "block": "test", "version": "0.0.0", "title": "test",
        "board": "nano-board", "license": "MIT OR Apache-2.0" }"#;
    let hex = std::fs::read(repo().join(hex)).unwrap();
    let files = Files::memory(vec![
        (PathBuf::from("block.jsonc"), block.into()),
        (PathBuf::from("build/a.hex"), hex),
        (PathBuf::from("scene.jsonc"), scene.into()),
    ])
    .with_catalog(catalog());
    let mut live = Live::new("t", files);
    ok(&mut live, "open");
    live
}

fn ok(live: &mut Live, line: &str) -> String {
    let reply = live.run(&Command::parse(line, Path::new("")).unwrap().unwrap());
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply.text()
}

/// RTClib 2.1.4 finds a new module without its time, sets it, and power-down sleep ends at each
/// alarm. The second alarm comes as the leap year's February goes on to the 29th.
#[test]
fn rtclib_sets_a_new_module_and_both_alarms_wake_the_nano() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "nano": { "type": "nano-board", "firmware": "build/a.hex" },
        "usb": { "type": "usb-cable-mini-b" },
        "clock": { "type": "ds3231-module" }
      },
      "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" }, "clock": { "at": [90, 0, 0] } },
      "wires": [
        ["nano.5V", "clock.VCC"], ["nano.GND", "clock.GND"], ["nano.A4", "clock.SDA"],
        ["nano.A5", "clock.SCL"], ["nano.D2", "clock.SQW"]
      ],
      "world": { "temperature": 31.3 }
    }"#;
    let mut live = open(scene, "packages/engine/tests/firmware/sketch/rtc_alarm.hex");
    ok(&mut live, "step 7s");
    let serial = ok(&mut live, "get serial");
    let lines: Vec<&str> = serial.lines().map(str::trim).collect();
    let want = [
        "lost power",
        "was 2000-01-01 00:00:00 Sat",
        "kept time",
        "1 - woke 2028-02-28 23:59:58 Mon",
        "- 2 woke 2028-02-29 00:00:00 Tue",
        "temperature 31.25",
        "edge 2028-02-29 00:00:01 Tue",
        "edge 2028-02-29 00:00:02 Tue",
    ];
    assert!(
        lines.windows(want.len()).any(|found| found == want),
        "{serial}"
    );
    ok(&mut live, "expect no diagnostics");
}

/// The Block on a 5 V supply through a switch in place of its cable. The lamp goes out with the
/// power, and five seconds later the clock has moved on by itself.
fn plant_light(clock: &str) -> Live {
    let scene =
        std::fs::read_to_string(repo().join("blocks/nano-plant-light/scene.jsonc")).unwrap();
    let swap = |scene: String, from: &str, to: &str| {
        assert!(scene.contains(from), "the Block's scene has no {from}");
        scene.replace(from, to)
    };
    let scene = swap(
        scene,
        r#""usb": { "type": "usb-cable-mini-b" },"#,
        r#""hub": { "type": "usb-host-5v" }, "power": { "type": "slide-switch-ss12d00", "bounce": null },"#,
    );
    let scene = swap(scene, r#""usb": { "mate": "nano.usb" },"#, "");
    let scene = swap(
        scene,
        r#""wires": ["#,
        r#""wires": [ ["hub.VBUS", "power.1"], ["power.2", "nano.5V"], ["hub.GND", "nano.GND"],"#,
    );
    let scene = swap(scene, "build/plant-light.ino.hex", "build/a.hex");
    let scene = swap(scene, r#""time": "2026-03-14T06:59:55""#, clock);
    let mut live = open(&scene, "blocks/nano-plant-light/build/plant-light.ino.hex");
    ok(&mut live, "step 6200ms");
    live
}

#[test]
fn a_plant_light_comes_back_right_after_a_power_cut() {
    let mut live = plant_light(r#""time": "2026-03-14T06:59:55""#);
    ok(&mut live, r#"expect @lcd.text line 0 "07:00:01""#);
    ok(&mut live, "expect @led1 lit");
    ok(&mut live, "set @power.position 3");
    ok(&mut live, "step 5s");
    ok(&mut live, "expect @led1 off");
    ok(&mut live, "expect @nano.5V < 0.5V");
    ok(&mut live, "set @power.position 1");
    ok(&mut live, "step 2s");
    ok(&mut live, r#"expect @lcd.text line 0 "07:00:08""#);
    ok(&mut live, "expect @led1 lit");
}

/// With no cell in the module the time goes with the power, and the sketch says so.
#[test]
fn a_plant_light_with_no_cell_asks_for_the_time_after_a_power_cut() {
    let mut live = plant_light(r#""time": "2026-03-14T06:59:55""#);
    ok(&mut live, "set @clock.cell false");
    ok(&mut live, "step 1s");
    ok(&mut live, r#"expect @lcd.text line 0 "07:00:02""#);
    ok(&mut live, "set @power.position 3");
    ok(&mut live, "step 1s");
    ok(&mut live, "set @power.position 1");
    ok(&mut live, "step 2s");
    ok(&mut live, r#"expect @lcd.text line 0 "Set the clock""#);
    ok(&mut live, "expect @led1 off");
}
