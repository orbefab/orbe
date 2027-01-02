//! What each catalog part is to a test: what it lights, shows, turns, sounds or switches, and
//! whether the engine simulates it at all. A new part has to appear here with what it does, so
//! a build that leaves it unread or unsimulated never reads as clean.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use orbe_scene::{Code, Lint};
use orbe_session::{Files, test};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Every part of the catalog, by id, with its file.
fn catalog() -> Vec<(String, Value)> {
    let mut parts: Vec<(String, Value)> = fs::read_dir(repo().join("parts"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|dir| dir.join("part.jsonc").is_file())
        .map(|dir| {
            let text = fs::read_to_string(dir.join("part.jsonc")).unwrap();
            let id = dir.file_name().unwrap().to_str().unwrap().to_string();
            (id, orbe_scene::read_value(&text).unwrap())
        })
        .collect();
    parts.sort_by(|(a, _), (b, _)| a.cmp(b));
    assert!(!parts.is_empty());
    parts
}

/// The parts that need an ESP32 or ESP32-S3 image. Their own chip is quiet, and a board's screen and
/// LEDs count once a sketch wrote to them, which the Blocks on them test.
fn needs_an_image(id: &str) -> bool {
    id.starts_with("esp32") || matches!(id, "jc3636k718" | "xiao-esp32s3")
}

/// The scene's folder, and a scene in memory of the one part `id` as `x`, with each param it
/// requires at its own example, and `more` parts and wires.
fn scene_of(id: &str, part: &Value, more: &[(&str, Value)], wires: &Value) -> (PathBuf, Files) {
    let dir = repo().join("blocks/one-part");
    let mut x = json!({ "type": id });
    for (name, param) in part["params"].as_object().into_iter().flatten() {
        if name == "firmware" {
            x[name] = json!("build/button.ino.hex");
        } else if param["required"] == true {
            x[name] = param["example"].clone();
        }
    }
    let supply = json!({ "type": "barrel-jack-dc21", "voltage": "5V" });
    let mut parts = json!({ "x": x, "psu": supply });
    for (name, part) in more {
        parts[*name] = part.clone();
    }
    let scene = json!({ "format": 1, "parts": parts, "wires": wires, "ground": "psu.sleeve" });
    let hex = fs::read(repo().join("blocks/nano-button-led/build/button.ino.hex")).unwrap();
    // A folder with a `block.jsonc` reads the repo's own `parts/`.
    let files: Vec<(PathBuf, Arc<[u8]>)> = vec![
        (dir.join("block.jsonc"), b"{}".to_vec().into()),
        (
            dir.join("scene.jsonc"),
            scene.to_string().into_bytes().into(),
        ),
        (dir.join("build/button.ino.hex"), hex.into()),
    ];
    (dir, Files::over_disk(files))
}

/// `check` of every part, several at once, by id.
fn of_each<T: Send>(check: impl Fn(&str, &Value) -> T + Sync) -> BTreeMap<String, T> {
    let parts: Vec<_> = (catalog().into_iter())
        .filter(|(id, _)| !needs_an_image(id))
        .collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    let mut found = Vec::new();
                    while let Some((id, part)) = parts.get(next.fetch_add(1, Ordering::Relaxed)) {
                        found.push((id.clone(), orbe_scene::as_command(|| check(id, part))));
                    }
                    found
                })
            })
            .collect();
        (workers.into_iter())
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    })
}

/// Each part a person sees, hears or feels do something, with the names a test reads it by.
/// Every other part is an input, or only other parts see what it does.
#[test]
fn a_test_reads_each_part_that_lights_shows_moves_or_sounds() {
    let found = of_each(|id, part| {
        let (dir, files) = scene_of(id, part, &[], &json!([]));
        let report = test::run(
            files,
            &dir.join("tests/x.test"),
            "open\nexpect no diagnostics\n",
            &dir,
        );
        let seen = report.seen.first();
        let seen = seen.unwrap_or_else(|| panic!("{id}: {report:#?}"));
        let lights: Vec<String> = seen.module_lights.keys().cloned().collect();
        [seen.outputs.clone(), lights]
    });
    let [shown, lights] = [0, 1].map(|list| -> Vec<String> {
        (found.iter())
            .filter(|(_, lists)| !lists[list].is_empty())
            .map(|(id, lists)| format!("{id}: {}", lists[list].join(" ")))
            .collect()
    });
    assert_eq!(shown, SHOWN, "{shown:#?}");
    assert_eq!(lights, MODULE_LIGHTS, "{lights:#?}");
}

/// Each light on a catalog board or module that says it has power or repeats a pin, so no test
/// has to read it. A light that is what its module is for belongs in [`SHOWN`], and
/// `find_outputs` in `src/live/exercise.rs` has to tell it apart first.
const MODULE_LIGHTS: [&str; 15] = [
    "ds3231-module: x.led",
    "flame-sensor-ky026: x.l1 x.l2",
    "gas-sensor-mq2: x.d1 x.d2",
    "gy-521: x.led",
    "gy-neo6mv2: x.led",
    "ir-obstacle-fc51: x.d1 x.d2",
    "ir-receiver-ky022: x.led",
    "nano-board: x.led_l x.led_pwr",
    "pro-mini-board: x.led_13 x.led_pwr",
    "relay-module-1ch: x.led",
    "soil-moisture-resistive: x.d1 x.d2",
    "sound-sensor-ky038: x.l1 x.l2",
    "touch-ttp223: x.led",
    "uno-board: x.led_l x.led_on",
    "water-level-sensor: x.d1",
];

const SHOWN: [&str; 47] = [
    "buzzer-12mm: x",
    "dc-motor-rf300fa: x",
    "display-7seg-ca: x.seg_a x.seg_b x.seg_c x.seg_d x.seg_dp x.seg_e x.seg_f x.seg_g",
    "display-7seg-cc: x.seg_a x.seg_b x.seg_c x.seg_d x.seg_dp x.seg_e x.seg_f x.seg_g",
    "hd44780-1602: x",
    "hd44780-1602-i2c: x",
    "lcd-st7789-240x240: x",
    "lcd1602: x",
    "lcd1602-backlight: x",
    "lcd1602-i2c: x",
    "led-0603: x",
    "led-0603-blue: x",
    "led-0805: x",
    "led-3mm: x",
    "led-3mm-blue: x",
    "led-3mm-green: x",
    "led-3mm-white: x",
    "led-3mm-yellow: x",
    "led-5mm: x",
    "led-5mm-blue: x",
    "led-5mm-green: x",
    "led-5mm-rgb-ca: x.blue x.green x.red",
    "led-5mm-rgb-cc: x.blue x.green x.red",
    "led-5mm-white: x",
    "led-5mm-yellow: x",
    "max7219-8x8: x",
    "max7219-matrix-4in1: x.m0 x.m1 x.m2 x.m3",
    "max7219-matrix-8x8: x",
    "microsd-card: x",
    "microsd-module-3v3: x.card",
    "microsd-module-5v: x.card",
    "microsd-module-5v-shared-bus: x.card",
    "neopixel-ring-16: x.px1 x.px10 x.px11 x.px12 x.px13 x.px14 x.px15 x.px16 x.px2 x.px3 x.px4 x.px5 x.px6 x.px7 x.px8 x.px9",
    "neopixel-stick-8: x.px1 x.px2 x.px3 x.px4 x.px5 x.px6 x.px7 x.px8",
    "oled-sh1106-128x64: x",
    "oled-ssd1306-128x64: x",
    "relay-module-1ch: x",
    "relay-srd-05vdc-sl-c: x",
    "servo-sg90: x",
    "sh1106-oled-132x64: x",
    "sk68xxmini-hs: x",
    "ssd1306-oled-128x64: x",
    "st7789-tft: x",
    "st7789-tft-backlight: x",
    "st77916-round-lcd-360: x",
    "ws2812b-5050: x",
    "ws2812e-1313: x",
];

/// Each part the engine runs nothing for. One that only joins wires, or has no pins, leaves a
/// build checked, and its file says so. Any other acts in the real circuit, so orbe refuses a
/// wire to it, or the build that has one is not fully checked.
#[test]
fn a_part_with_no_model_only_joins_wires_or_is_never_quiet() {
    let (mut joins, mut acts) = (Vec::new(), Vec::new());
    for (id, part) in catalog() {
        let pins = part["pins"].as_object();
        let Some(pin) = pins.and_then(|pins| pins.keys().next()) else {
            continue;
        };
        if part.get("model").is_some() || part.get("parts").is_some() {
            assert_ne!(part["joins_only"], true, "{id} has a model");
            continue;
        }
        if part["joins_only"] == true {
            joins.push(id);
            continue;
        }
        let other = json!({ "type": "resistor-axial", "resistance": "1k" });
        let wires = json!([[format!("x.{pin}"), "r.a"]]);
        let (dir, files) = scene_of(&id, &part, &[("r", other)], &wires);
        let (Ok(found) | Err(found)) =
            orbe_scene::check(&files, &dir.join("scene.jsonc")).map(|found| found.warnings);
        let named = [Code::NotSimulated, Code::Lint(Lint::NoModel)];
        assert!(
            found.iter().any(|d| named.contains(&d.code)),
            "{id}: {found:#?}"
        );
        acts.push(id);
    }
    assert_eq!(acts, ["crystal-3215", "crystal-hc49us", "lesd5d5-sod523"]);
    assert_eq!(joins, JOINS);
}

/// Boards, sockets, headers and terminals.
const JOINS: [&str; 24] = [
    "breadboard-400",
    "breadboard-830",
    "dip-socket-28",
    "pin-header-1x12",
    "pin-header-1x15",
    "pin-header-1x16",
    "pin-header-1x19",
    "pin-header-1x2",
    "pin-header-1x22",
    "pin-header-1x3",
    "pin-header-1x4",
    "pin-header-1x5",
    "pin-header-1x6",
    "pin-header-1x7",
    "pin-header-1x8",
    "pin-header-2x3",
    "screw-terminal-3p-5mm",
    "socket-strip-1x10",
    "socket-strip-1x6",
    "socket-strip-1x8",
    "usb-b-socket",
    "usb-c-socket",
    "usb-micro-b",
    "usb-mini-b",
];
