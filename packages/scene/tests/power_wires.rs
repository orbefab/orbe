//! Every catalog part with a supply pin, placed alone on a supply: wired right it is quiet, with
//! one supply or ground wire left out it warns `scene.unconnected` on that pin, and with its
//! supply and ground swapped it warns `rating.supply_reversed` once.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use orbe_engine::Session;
use orbe_model::Time;
use orbe_scene::Files;

use crate::common;

const SUPPLY: &str = r#"{
  "format": 1,
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
}
"#;

/// The names a catalog part gives a supply pin.
const SUPPLIES: [&str; 16] = [
    "VCC", "VDD", "VDDIO", "VLOGIC", "VDDA", "VCI", "VS", "VIN", "IN", "5V", "3V3", "LV", "HV",
    "VBAT", "VBUS", "VSYS",
];

/// One part of the sweep.
struct Case {
    id: &'static str,
    volts: f64,
    supplies: &'static [&'static str],
    grounds: &'static [&'static str],
    /// Its supply and ground may trade places with no harm and no loss.
    either_way: bool,
}

const fn case(
    id: &'static str,
    volts: f64,
    supplies: &'static [&'static str],
    grounds: &'static [&'static str],
) -> Case {
    Case {
        id,
        volts,
        supplies,
        grounds,
        either_way: false,
    }
}

const fn either_way(case: Case) -> Case {
    Case {
        either_way: true,
        ..case
    }
}

const GND: &[&str] = &["GND"];
const VCC: &[&str] = &["VCC"];

const CASES: &[Case] = &[
    case("ahct125-dip14", 5.0, VCC, GND),
    case("ams1117-3v3-sot223", 5.0, &["IN"], GND),
    case("ams1117-sot223", 5.0, &["IN"], GND),
    case("bme280", 3.3, &["VDD", "VDDIO"], GND),
    case("bmp280", 3.3, &["VDD", "VDDIO"], GND),
    // Its ground pin only passes through, and no part inside meets it.
    either_way(case("bss138-level-shifter", 3.3, &["LV", "HV"], &[])),
    case("ch340g", 5.0, VCC, GND),
    case("cst816s-qfn20", 3.3, &["VDDA"], GND),
    case("dht11", 5.0, &["VDD"], GND),
    case("dht22", 5.0, &["VDD"], GND),
    case("ds18b20", 5.0, &["VDD"], GND),
    case("ds3231", 5.0, VCC, GND),
    case("ds3231-module", 5.0, VCC, GND),
    case("flame-sensor-ky026", 5.0, VCC, GND),
    case("gas-sensor-mq2", 5.0, VCC, GND),
    case("gy-521", 5.0, VCC, GND),
    case("gy-bme280", 3.3, VCC, GND),
    case("gy-bmp280", 3.3, VCC, GND),
    case("gy-neo6mv2", 5.0, VCC, GND),
    case("hc-sr04", 5.0, VCC, GND),
    case("hc-sr501", 5.0, VCC, GND),
    case("hc595-dip16", 5.0, VCC, GND),
    case("hd44780-1602", 5.0, &["VDD"], &["VSS"]),
    case("hd44780-1602-i2c", 5.0, VCC, GND),
    case("hx711", 5.0, &["DVDD"], &["AGND"]),
    case("hx711-module", 5.0, VCC, GND),
    case("hx711-regulator", 5.0, &["IN"], GND),
    case("ir-obstacle-fc51", 5.0, VCC, GND),
    case("ir-receiver-1838", 5.0, VCC, GND),
    case("ir-receiver-ky022", 5.0, VCC, GND),
    either_way(case("joystick-ky023", 5.0, VCC, GND)),
    either_way(case("ky-040", 5.0, VCC, GND)),
    case("l298", 5.0, &["VS", "VSS"], GND),
    case("l298n-module", 5.0, &["12V"], GND),
    case("lcd-st7789-240x240", 3.3, VCC, GND),
    case("lcd1602", 5.0, &["VDD"], &["VSS"]),
    case("lcd1602-i2c", 5.0, VCC, GND),
    case("lm358-dip8", 5.0, VCC, GND),
    case("lm393-soic8", 5.0, VCC, GND),
    case("lm7805-to220", 9.0, &["IN"], GND),
    case("lm78m05-dpak", 9.0, &["IN"], GND),
    case("lmv358-msop8", 5.0, VCC, GND),
    case("lp2985-sot23-5", 5.0, &["IN"], GND),
    case("max7219-8x8", 5.0, VCC, GND),
    case("mic5205-sot23-5", 7.0, &["IN"], GND),
    case("max7219-matrix-4in1", 5.0, VCC, GND),
    case("max7219-matrix-8x8", 5.0, VCC, GND),
    case("microsd-card", 3.3, VCC, GND),
    case("microsd-module-3v3", 3.3, &["3V3"], GND),
    case("microsd-module-5v", 5.0, VCC, GND),
    case("microsd-module-5v-shared-bus", 5.0, VCC, GND),
    case("mpu6050", 3.3, &["VDD", "VLOGIC"], GND),
    case("neo-6m", 3.3, VCC, GND),
    case("neopixel-ring-16", 5.0, &["5V"], GND),
    case("neopixel-stick-8", 5.0, &["5V"], GND),
    case("oled-sh1106-128x64", 5.0, VCC, GND),
    case("oled-ssd1306-128x64", 5.0, VCC, GND),
    case("relay-module-1ch", 5.0, VCC, GND),
    case("servo-sg90", 5.0, VCC, GND),
    case("sgm2212-sot223", 5.0, &["IN"], GND),
    case("sgm6029c-wlcsp6", 5.0, &["IN"], GND),
    case("sh1106-oled-132x64", 3.3, &["VDD"], &["VSS"]),
    case("sk68xxmini-hs", 5.0, &["VDD"], GND),
    case("soil-moisture-capacitive", 5.0, VCC, GND),
    case("soil-moisture-resistive", 5.0, VCC, GND),
    case("sound-sensor-ky038", 5.0, VCC, GND),
    case("ssd1306-oled-128x64", 3.3, &["VDD"], &["VSS"]),
    case("st7789-tft", 3.3, VCC, GND),
    case("st77916-round-lcd-360", 3.3, &["VCI"], GND),
    case("tmp36", 5.0, &["VS"], GND),
    case("touch-ttp223", 5.0, VCC, GND),
    case("ttp223-sot23-6", 5.0, &["VDD"], &["VSS"]),
    case("water-level-sensor", 5.0, VCC, GND),
    case("ws2812b-5050", 5.0, &["VDD"], &["VSS"]),
    case("ws2812e-1313", 5.0, &["VDD"], GND),
    case("xc6206-sot23", 5.0, &["VIN"], &["VSS"]),
];

/// Parts with a pin of a supply's name and no supply to leave out here.
const NOT_CASES: &[(&str, &str)] = &[
    (
        "atmega16u2-qfn32",
        "its model is its serial output, a source",
    ),
    ("cp2102n-qfn28", "its model is its serial outputs, sources"),
    ("eta6003q3q", "its model is a source"),
    ("jc3636k718", "it holds its own charger, a source"),
    ("tlv62569-sot23-5", "its model is a source"),
    ("resonator-cstce", "its IN is a clock pin"),
    (
        "soil-moisture-capacitive-timer",
        "its board's VCC, a case above, is what a wire reaches",
    ),
    ("usb-b-socket", "it has no model"),
    ("usb-c-socket", "it has no model"),
    ("usb-micro-b", "it has no model"),
    ("usb-mini-b", "it has no model"),
    ("usb-cable-b", "it is a source"),
    ("usb-cable-c", "it is a source"),
    ("usb-cable-micro-b", "it is a source"),
    ("usb-cable-mini-b", "it is a source"),
    ("usb-host-5v", "it is a source"),
    (
        "atmega328p-dip28",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "atmega328p-tqfp32",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32-d0wd-v3-qfn48",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32-devkitc-v4",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32-wroom-32e",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32s3-devkitc-1",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32s3-n16r8-board",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32s3-qfn56",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32s3-wroom-1-n16r8",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "esp32s3r8-qfn56",
        "it runs firmware, which has scene.no_supply",
    ),
    ("nano-board", "it runs firmware, which has scene.no_supply"),
    (
        "pro-mini-board",
        "it runs firmware, which has scene.no_supply",
    ),
    (
        "xiao-esp32s3",
        "it runs firmware, which has scene.no_supply",
    ),
    ("uno-board", "it runs firmware, which has scene.no_supply"),
];

/// Pins that hold no signal to pull: a chip's own outputs of power, or no connection.
const BARE: [&str; 17] = [
    "OUT", "VOUT", "V3", "5V", "NC", "RESV", "CPOUT", "REGOUT", "BYPASS", "ISET", "VCC", "VBAT",
    "VCOMH", "COM", "IREF", "E_PLUS", "E_MINUS",
];

/// Each of `id`'s pins by name, from its file.
fn pins(project: &Path, id: &str) -> Vec<String> {
    let text = fs::read_to_string(project.join("parts").join(id).join("part.jsonc")).unwrap();
    let Some(start) = text.find("\n  \"pins\"") else {
        return Vec::new();
    };
    let body = &text[start..];
    let open = body.find('{').unwrap();
    let mut depth = 0;
    let mut end = 0;
    for (at, c) in body.char_indices().skip(open) {
        depth += match c {
            '{' => 1,
            '}' => -1,
            _ => 0,
        };
        if depth == 0 {
            end = at;
            break;
        }
    }
    let mut names = Vec::new();
    for line in body[open + 1..end].lines() {
        let line = line.split("//").next().unwrap();
        for (at, _) in line.match_indices("\":") {
            let name = line[..at].rsplit('"').next().unwrap();
            names.push(name.to_string());
        }
    }
    names
}

/// The pins of `id` a wire may not name, since the part does not simulate them.
fn unsimulated(project: &Path, id: &str) -> BTreeSet<String> {
    let ends: Vec<String> = pins(project, id)
        .iter()
        .map(|name| format!(r#"["u.{name}", "r.a"]"#))
        .collect();
    let text = format!(
        r#"{{ "format": 1, "parts": {{ "u": {{ "type": "{id}" }}, "r": {{ "type": "resistor-axial", "resistance": "10k" }} }}, "wires": [{}], "ground": "r.b" }}"#,
        ends.join(", ")
    );
    let path = project.join("every-pin.jsonc");
    fs::write(&path, text).unwrap();
    let found = orbe_scene::read(&Files::disk(), &path)
        .err()
        .unwrap_or_default();
    found
        .iter()
        .filter(|d| d.code.as_str() == "not_simulated")
        .filter_map(|d| {
            Some(
                d.message
                    .split_once(": ")?
                    .0
                    .strip_prefix("u.")?
                    .to_string(),
            )
        })
        .collect()
}

fn has_supply_name(names: &[String]) -> bool {
    names.iter().any(|name| SUPPLIES.contains(&name.as_str()))
}

/// A scene of `case` on `v1`, its signals pulled to `pull` through 10 kohm, with its supplies on
/// `rails[0]` and its grounds on `rails[1]`, and the pin `without` left open.
fn write_scene(
    project: &Path,
    case: &Case,
    pull: &str,
    rails: [&str; 2],
    without: Option<&str>,
) -> std::path::PathBuf {
    fs::create_dir_all(project.join("supply")).unwrap();
    fs::write(project.join("supply/part.jsonc"), SUPPLY).unwrap();
    let mut parts = format!(
        r#""v1": {{ "type": "./supply/part.jsonc", "voltage": "{}" }}, "u": {{ "type": "{}" }}"#,
        case.volts, case.id
    );
    let mut wires: Vec<String> = Vec::new();
    for (names, rail) in [(case.supplies, rails[0]), (case.grounds, rails[1])] {
        for name in names.iter().filter(|name| Some(**name) != without) {
            wires.push(format!(r#"["{rail}", "u.{name}"]"#));
        }
    }
    let named = [case.supplies, case.grounds].concat();
    let unsimulated = unsimulated(project, case.id);
    let signals = pins(project, case.id).into_iter().filter(|name| {
        !named.contains(&name.as_str())
            && !BARE.contains(&name.as_str())
            && !(case.id == "l298n-module"
                && matches!(
                    name.as_str(),
                    "ENA" | "ENB" | "OUT1" | "OUT2" | "OUT3" | "OUT4"
                ))
            && !unsimulated.contains(name)
    });
    for (k, name) in signals.enumerate() {
        parts += &format!(r#", "r{k}": {{ "type": "resistor-axial", "resistance": "10k" }}"#);
        wires.push(format!(r#"["u.{name}", "r{k}.a"]"#));
        wires.push(format!(r#"["r{k}.b", "{pull}"]"#));
    }
    let text = format!(
        r#"{{ "format": 1, "parts": {{ {parts} }}, "wires": [{}], "ground": "v1.neg" }}"#,
        wires.join(", ")
    );
    let path = project.join("scene.jsonc");
    fs::write(&path, text).unwrap();
    path
}

/// The `scene.unconnected` warnings about `u` that a test judges.
fn unconnected(scene: &Path) -> Vec<String> {
    let netlist =
        orbe_scene::read(&Files::disk(), scene).unwrap_or_else(|found| panic!("{found:#?}"));
    netlist
        .warnings
        .iter()
        .filter(|w| w.code.as_str() == "scene.unconnected" && w.message.contains("`u"))
        .map(|w| w.message.clone())
        .collect()
}

/// The `rating.` codes of a run with a reversed supply or a voltage outside its window, each with
/// what it is about.
fn voltages(scene: &Path) -> Vec<String> {
    let netlist =
        orbe_scene::read(&Files::disk(), scene).unwrap_or_else(|found| panic!("{found:#?}"));
    let mut session = Session::open_json(netlist.json.as_bytes(), &netlist.blobs).unwrap();
    session.advance_to(Time::from_ps(2_000_000_000));
    session
        .diagnostics()
        .iter()
        .filter(|d| ["rating.voltage", "rating.supply_reversed"].contains(&d.code()))
        .map(|d| format!("{} {}", d.code(), d.refs()[0]))
        .collect()
}

#[test]
fn the_sweep_holds_every_catalog_part_with_a_supply_pin() {
    let project = common::project("nano-button");
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(common::repo().join("parts")).unwrap() {
        let id = entry.unwrap().file_name().into_string().unwrap();
        if has_supply_name(&pins(project.path(), &id)) {
            found.insert(id);
        }
    }
    let listed: BTreeSet<String> = CASES
        .iter()
        .map(|case| case.id)
        .chain(NOT_CASES.iter().map(|(id, _)| *id))
        .map(str::to_string)
        .collect();
    assert_eq!(
        found.difference(&listed).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "add each to CASES, or to NOT_CASES with why"
    );
}

/// The signals sit on a shared bus with a pull-up to the supply, which feeds no part and grounds
/// none.
#[test]
fn a_supply_or_ground_wire_left_out_names_that_pin() {
    let wrong: Vec<String> = common::in_parallel_with(
        CASES,
        || common::project("nano-button"),
        |project, case| {
            let mut wrong = Vec::new();
            let mut check = |without: Option<&str>, want: Vec<String>| {
                let scene = write_scene(
                    project.path(),
                    case,
                    "v1.pos",
                    ["v1.pos", "v1.neg"],
                    without,
                );
                let got = unconnected(&scene);
                println!(
                    "{:<24} without {:<8} {got:?}",
                    case.id,
                    without.unwrap_or("-")
                );
                if got != want {
                    wrong.push(format!(
                        "{} without {without:?}: got {got:?}, want {want:?}",
                        case.id
                    ));
                }
            };
            check(None, Vec::new());
            for pin in case.supplies.iter().chain(case.grounds) {
                let want = if case.id == "hx711-module" && *pin == "GND" {
                    vec!["`u` has no wire on GND or E_MINUS".to_string()]
                } else if case.id == "l298n-module" && *pin == "12V" {
                    vec![
                        "`u` has no wire on 12V".to_string(),
                        "`u` has no wire on 12V or 5V".to_string(),
                    ]
                } else {
                    vec![format!("`u` has no wire on {pin}")]
                };
                check(Some(pin), want);
            }
            wrong
        },
    )
    .into_iter()
    .flatten()
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The signals sit at the lower rail, which is under the reversed part's ground pin.
#[test]
fn a_reversed_part_warns_once() {
    let wrong: Vec<String> = common::in_parallel_with(
        CASES,
        || common::project("nano-button"),
        |project, case| {
            let mut wrong = Vec::new();
            for pull in ["v1.neg", "v1.pos"] {
                let scene = write_scene(project.path(), case, pull, ["v1.neg", "v1.pos"], None);
                let got = voltages(&scene);
                println!("{:<24} signals at {pull} {got:?}", case.id);
                let reversed = got
                    .iter()
                    .filter(|line| line.starts_with("rating.supply_reversed"));
                let want = usize::from(!case.either_way);
                if got.len() != want || reversed.count() != want {
                    wrong.push(format!("{} signals at {pull}: {got:?}", case.id));
                }
                let right = write_scene(project.path(), case, pull, ["v1.pos", "v1.neg"], None);
                let mut right = voltages(&right);
                // A 5 V pull-up on a 3.3 V chip's pin, or on an op-amp's input, is over its rating.
                if pull == "v1.pos" {
                    right.retain(|line| line.starts_with("rating.supply_reversed"));
                }
                if !right.is_empty() {
                    wrong.push(format!(
                        "{} wired right, signals at {pull}: {right:?}",
                        case.id
                    ));
                }
            }
            wrong
        },
    )
    .into_iter()
    .flatten()
    .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A part with an internal regulator whose output pin is wired to a load still names its missing
/// supply input pin (`VCC` or `IN`), never its own regulated output (`E_PLUS` or `OUT`).
#[test]
fn a_forgotten_supply_with_a_wired_regulator_output_names_the_input_pin() {
    let project = common::project("nano-button");
    let dir = project.path();
    fs::create_dir_all(dir.join("supply")).unwrap();
    fs::write(dir.join("supply/part.jsonc"), SUPPLY).unwrap();
    let cases = [
        ("hx711-module", "E_PLUS", "GND", "`u` has no wire on VCC"),
        ("lm7805-to220", "OUT", "GND", "`u` has no wire on IN"),
    ];
    for (part, output, gnd, want) in cases {
        let scene = format!(
            r#"{{
              "format": 1,
              "parts": {{
                "v1": {{ "type": "./supply/part.jsonc", "voltage": "5" }},
                "u": {{ "type": "{part}" }},
                "r": {{ "type": "resistor-axial", "resistance": "1k" }}
              }},
              "wires": [
                ["v1.neg", "u.{gnd}"],
                ["u.{output}", "r.a"],
                ["r.b", "v1.neg"]
              ],
              "ground": "v1.neg"
            }}"#
        );
        let path = dir.join(format!("{part}-missing-supply.jsonc"));
        fs::write(&path, scene).unwrap();
        assert_eq!(unconnected(&path), vec![want], "{part}");
    }
}
