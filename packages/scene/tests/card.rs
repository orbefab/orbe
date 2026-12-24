//! A card for every catalog part.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use jsonc_parser::{JsonValue, ParseOptions, parse_to_value};
use sha2::{Digest, Sha256};

use orbe_scene::{Param, card, cards, catalog_cards, is_estimate, missing_fields, param_sentence};

fn parts_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../parts")
}

fn blocks_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../blocks")
}

/// The parts this build leaves out of the catalog, which name an engine kind it refuses.
fn unlaunched() -> BTreeSet<String> {
    orbe_scene::unlaunched(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

#[test]
fn every_catalog_part_is_a_card() {
    let mut ids: Vec<String> = fs::read_dir(parts_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| parts_dir().join(id).join("part.jsonc").is_file())
        .collect();
    ids.sort();
    let cards = catalog_cards(&parts_dir());
    let names: Vec<String> = cards.iter().map(|card| card.name.clone()).collect();
    assert_eq!(names, ids);
    for card in &cards {
        let json = serde_json::to_value(card).unwrap();
        assert_eq!(
            json.get("buy").is_some(),
            card.buy.is_some(),
            "{}",
            card.name
        );
        assert!(json.get("name").is_some());
        assert!(json.get("uses").is_some());
        assert!(json.get("used_by").is_some());
        assert!(json.get("not_simulated").is_some());
        assert!(!card.files.is_empty(), "{}", card.name);
        assert!(!card.license.is_empty(), "{}", card.name);
        assert!(card.hash.starts_with("sha256:"), "{}", card.name);
        assert_eq!(card.hash.len(), 71, "{}", card.name);
        for file in &card.files {
            assert_eq!(file.sha256.len(), 64, "{} {}", card.name, file.path);
            assert!(file.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(!file.license.is_empty());
        }
    }
    let missing = missing_fields(&cards);
    println!("{missing}");
    assert_eq!(
        missing.buy,
        cards.iter().filter(|card| card.buy.is_none()).count()
    );
    assert!(missing.buy < missing.parts);
}

#[test]
fn a_passive_a_chip_and_a_board_keep_only_what_their_files_say() {
    let passive = card(&parts_dir(), "resistor-axial").unwrap();
    assert!(passive.description.is_some());
    assert!(passive.categories.is_some());
    assert!(passive.real.generic);
    assert_eq!(passive.real.maker.as_deref(), Some("Yageo"));
    assert_eq!(passive.real.number.as_deref(), Some("CFR-25"));
    let docs = passive.docs.unwrap();
    assert_eq!(docs.len(), 1);
    assert!(docs[0].url.is_none());
    assert!(passive.ratings.iter().any(|rating| rating.name == "power"));
    assert_eq!(
        passive.buy.as_ref().map(|links| links[0].url.as_str()),
        Some("https://www.digikey.com/en/products/detail/yageo/CFR-25JB-52-220R/1295")
    );
    assert!(passive.uses.is_empty());
    assert_eq!(passive.license, "MIT OR Apache-2.0");
    assert!(passive.hash.starts_with("sha256:"));
    assert!(
        passive
            .files
            .iter()
            .all(|file| file.license == "MIT OR Apache-2.0")
    );

    let chip = card(&parts_dir(), "atmega328p-dip28").unwrap();
    assert!(
        chip.description
            .as_deref()
            .unwrap()
            .contains("ATmega328P-PU")
    );
    assert!(
        chip.categories
            .as_ref()
            .unwrap()
            .iter()
            .any(|category| category == "microcontroller")
    );
    assert_eq!(chip.real.maker.as_deref(), Some("Microchip"));
    assert_eq!(chip.real.number.as_deref(), Some("ATmega328P-PU"));
    let docs = chip.docs.unwrap();
    assert!(docs.iter().any(|doc| {
        doc.name == "DS40002061B"
            && doc.url.as_deref()
                == Some("https://ww1.microchip.com/downloads/en/DeviceDoc/ATmega48A-PA-88A-PA-168A-PA-328-P-DS-DS40002061B.pdf")
    }));
    assert!(
        docs.iter()
            .any(|doc| doc.name == "avr-1.8.6 boards.txt" && doc.url.is_none())
    );
    assert!(
        chip.params
            .iter()
            .any(|param| param.name == "firmware" && param.required)
    );
    let buy = chip.buy.unwrap();
    assert_eq!(buy.len(), 1);
    assert_eq!(buy[0].seller, "LCSC");
    assert_eq!(
        buy[0].url,
        "https://www.lcsc.com/product-detail/C33901.html"
    );

    let board = card(&parts_dir(), "nano-board").unwrap();
    assert!(board.description.is_some());
    assert!(board.categories.is_some());
    assert_eq!(
        board.uses.get("led-0603").map(String::as_str),
        Some("0.2.4")
    );
    assert!(board.used_by.is_empty());
    let docs = board.docs.unwrap();
    assert!(docs.iter().any(|doc| doc.url.is_some()));
    assert!(board.pins.iter().any(|pin| pin.refs.is_some()));
    let buy = board.buy.unwrap();
    assert_eq!(buy.len(), 1);
    assert_eq!(buy[0].seller, "ProtoSupplies");
}

/// A part folder whose `part.jsonc` places each of `children` once and uses them.
fn part_placing(id: &str, children: &[&str]) -> (String, orbe_scene::Folder) {
    let uses: Vec<String> = children
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|child| format!("\"{child}\": \"0.1.0\""))
        .collect();
    let parts: Vec<String> = children
        .iter()
        .enumerate()
        .map(|(i, child)| {
            format!("\"c{i}\": {{ \"type\": \"{child}\", \"x\": {{ \"param\": \"x\" }} }}")
        })
        .collect();
    let text = format!(
        r#"{{
  "format": 11,
  "part": "{id}",
  "version": "0.1.0",
  "title": "{id}",
  "license": "MIT",
  "uses": {{ {} }},
  "params": {{ "x": {{}} }},
  "parts": {{ {} }},
  "pins": {{ "a": [1] }}
}}"#,
        uses.join(", "),
        parts.join(", ")
    );
    (
        id.to_string(),
        std::collections::BTreeMap::from([("part.jsonc".to_string(), text.into_bytes())]),
    )
}

/// A part that is built from itself, here or through other parts, as a folder fetched from
/// someone's registry can be, is refused, naming the loop, instead of recursing until the
/// stack runs out.
#[test]
fn parts_built_from_each_other_are_refused() {
    for (folders, says) in [
        (
            vec![part_placing("aa", &["aa"])],
            "`aa` is built from itself: `aa` places `aa`",
        ),
        (
            vec![part_placing("aa", &["bb"]), part_placing("bb", &["aa"])],
            "`aa` is built from itself: `aa` places `bb` places `aa`",
        ),
        (
            vec![
                part_placing("aa", &["bb"]),
                part_placing("bb", &["cc"]),
                part_placing("cc", &["aa"]),
            ],
            "`aa` is built from itself: `aa` places `bb` places `cc` places `aa`",
        ),
    ] {
        let parts = folders.into_iter().collect();
        assert_eq!(cards(&parts).unwrap_err(), says);
    }
}

/// `p0` places two `p1`, each placing two `p2`, and so on: a part from someone's registry can
/// hold millions of parts with a few small files. A part that holds too many, or nests too
/// deep, is refused at once. One that holds fewer gives its card at once, its ratings worked
/// out once per part however many places use it.
#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
#[test]
fn parts_shared_by_many_parents_are_counted_and_read_once() {
    let started = std::time::Instant::now();
    let diamond = |levels: usize| -> std::collections::BTreeMap<String, orbe_scene::Folder> {
        let mut parts: std::collections::BTreeMap<_, _> = (0..levels)
            .map(|i| {
                let child = format!("p{}", i + 1);
                part_placing(&format!("p{i}"), &[&child, &child])
            })
            .collect();
        parts.insert(
            format!("p{levels}"),
            std::collections::BTreeMap::from([(
                "part.jsonc".to_string(),
                format!(
                    r#"{{ "format": 11, "part": "p{levels}", "version": "0.1.0", "title": "leaf", "license": "MIT",
  "params": {{ "x": {{ "unit": "ohm" }} }}, "pins": {{ "a": [1], "b": [2] }},
  "model": {{ "kind": "resistor", "resistance": {{ "param": "x" }},
    "ratings": {{ "power": {{ "value": 0.25, "unit": "W", "source": "user" }} }} }} }}"#
                )
                .into_bytes(),
            )]),
        );
        parts
    };
    assert_eq!(
        cards(&diamond(60)).unwrap_err(),
        "`p0` holds parts more than 16 levels down, and a part nests at most 16"
    );
    assert_eq!(
        cards(&diamond(14)).unwrap_err(),
        "`p5` holds 1022 parts at any depth, and a part holds at most 1000"
    );
    let found = cards(&diamond(8)).unwrap();
    let top = found.iter().find(|card| card.name == "p0").unwrap();
    assert_eq!(top.ratings.len(), 1);
    assert_eq!(top.params.len(), 1);
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

/// A key written twice gives two readers two values, so a part file that writes one twice
/// gives no card.
#[test]
fn a_part_file_that_writes_a_key_twice_gives_no_card() {
    let (id, mut files) = part_placing("aa", &[]);
    let text = String::from_utf8(files["part.jsonc"].clone()).unwrap();
    let text = text.replacen(
        "\"title\": \"aa\",",
        "\"title\": \"aa\", \"title\": \"bb\",",
        1,
    );
    files.insert("part.jsonc".into(), text.into_bytes());
    let found = cards(&[(id, files)].into_iter().collect()).unwrap_err();
    assert_eq!(
        found,
        "`aa` part.jsonc did not parse: `title` is listed twice"
    );
}

#[test]
fn file_hashes_and_the_folder_hash_match_the_catalog() {
    for card in catalog_cards(&parts_dir()) {
        let dir = parts_dir().join(&card.name);
        assert_eq!(card.hash, common::folder_hash(&dir), "{}", card.name);
        for file in &card.files {
            let bytes = fs::read(dir.join(&file.path)).unwrap();
            assert_eq!(
                file.bytes,
                bytes.len() as u64,
                "{} {}",
                card.name,
                file.path
            );
            let digest = Sha256::digest(&bytes);
            let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            assert_eq!(file.sha256, hex, "{} {}", card.name, file.path);
        }
    }
}

#[test]
fn used_by_matches_the_uses_graph() {
    let cards = catalog_cards(&parts_dir());
    for card in &cards {
        let mut expect: Vec<&str> = cards
            .iter()
            .filter(|other| other.uses.contains_key(&card.name))
            .map(|other| other.name.as_str())
            .collect();
        expect.sort();
        let have: Vec<&str> = card.used_by.iter().map(String::as_str).collect();
        assert_eq!(have, expect, "{}", card.name);
    }
}

#[test]
fn a_null_rating_stays_on_the_card_and_a_number_default_keeps_its_unit() {
    let led = card(&parts_dir(), "led-3mm").unwrap();
    let names: Vec<&str> = led
        .ratings
        .iter()
        .map(|rating| rating.name.as_str())
        .collect();
    assert_eq!(names, ["current", "power", "reverse_voltage"]);
    let led_current = led
        .ratings
        .iter()
        .find(|rating| rating.name == "current")
        .unwrap();
    let led_power = led
        .ratings
        .iter()
        .find(|rating| rating.name == "power")
        .unwrap();
    let led_reverse = led
        .ratings
        .iter()
        .find(|rating| rating.name == "reverse_voltage")
        .unwrap();
    assert_eq!(led_current.value, Some(0.03));
    assert_eq!(led_power.value, Some(0.075));
    assert_eq!(led_reverse.value, Some(5.0));

    let diode = card(&parts_dir(), "diode-1n4007").unwrap();
    let current = diode
        .ratings
        .iter()
        .find(|rating| rating.name == "current")
        .unwrap();
    let power = diode
        .ratings
        .iter()
        .find(|rating| rating.name == "power")
        .unwrap();
    assert_eq!(current.value, Some(1.0));
    assert!(power.value.is_none());

    let pot = card(&parts_dir(), "potentiometer-wh148").unwrap();
    let position = pot
        .params
        .iter()
        .find(|param| param.name == "position")
        .unwrap();
    let json = serde_json::to_value(position).unwrap();
    assert_eq!(json["default"], serde_json::json!(0.5));
    assert_eq!(json["above"], serde_json::json!(0));
    assert_eq!(json["below"], serde_json::json!(1));
    assert_eq!(json["unit"], "1");
    assert_eq!(json["live"], true);
    assert_eq!(
        param_sentence(position),
        "a number above 0 and below 1, 0.5 by default, and `set` changes it while a session runs"
    );
    let resistance = pot
        .params
        .iter()
        .find(|param| param.name == "resistance")
        .unwrap();
    assert!(
        serde_json::to_value(resistance)
            .unwrap()
            .get("live")
            .is_none()
    );

    let switch = card(&parts_dir(), "tactile-switch-6mm").unwrap();
    let bounce = switch
        .params
        .iter()
        .find(|param| param.name == "bounce")
        .unwrap();
    let max_bounces = switch
        .params
        .iter()
        .find(|param| param.name == "max_bounces")
        .unwrap();
    assert_eq!(serde_json::to_value(bounce).unwrap()["default"], "5ms");
    assert_eq!(
        serde_json::to_value(max_bounces).unwrap()["default"],
        serde_json::json!(2)
    );
    assert_eq!(param_sentence(bounce), "a value in s, \"5ms\" by default");
    assert_eq!(param_sentence(max_bounces), "a number, 2 by default");
}

/// A module that passes its `bounce` on to a switch inside it prints that switch's time.
#[test]
fn a_part_that_bounces_prints_the_time_its_default_rests_on() {
    let mut found = Vec::new();
    for card in catalog_cards(&parts_dir()) {
        let time = card.values.iter().find(|value| value.name == "bounce_time");
        let param = card.params.iter().find(|param| param.name == "bounce");
        let default = param.map(|param| serde_json::to_value(param).unwrap()["default"].clone());
        let printed = time.map(|time| serde_json::json!(format!("{}{}", time.value, time.unit)));
        assert_eq!(printed, default, "{}", card.name);
        if let Some(time) = time {
            found.push((card.name, is_estimate(time.source.as_ref())));
        }
    }
    for (name, estimate) in [
        ("joystick-ky023", true),
        ("ky-040", true),
        ("keypad-4x4", false),
        ("tactile-switch-6mm", false),
    ] {
        assert!(found.contains(&(name.to_string(), estimate)), "{found:?}");
    }
}

#[test]
fn a_null_default_reads_back_from_the_json_a_record_carries() {
    let capacitor = card(&parts_dir(), "capacitor-0603").unwrap();
    let json = serde_json::to_string(&capacitor.params).unwrap();
    let params: Vec<Param> = serde_json::from_str(&json).unwrap();
    assert_eq!(params, capacitor.params);
    let initial = params.iter().find(|param| param.name == "initial").unwrap();
    assert_eq!(initial.default, Some(None));
    assert_eq!(param_sentence(initial), "a value in V, not set by default");

    let resistor = card(&parts_dir(), "resistor-axial").unwrap();
    let json = serde_json::to_string(&resistor.params).unwrap();
    let params: Vec<Param> = serde_json::from_str(&json).unwrap();
    assert_eq!(params, resistor.params);
    let resistance = params
        .iter()
        .find(|param| param.name == "resistance")
        .unwrap();
    assert_eq!(resistance.default, None);
}

#[test]
fn every_file_of_a_board_is_mit_or_apache() {
    let uno = card(&parts_dir(), "uno-board").unwrap();
    let licence = |path: &str| {
        uno.files
            .iter()
            .find(|file| file.path == path)
            .map(|file| file.license.as_str())
    };
    for path in ["part.jsonc", "uno-board.glb"] {
        assert_eq!(licence(path), Some("MIT OR Apache-2.0"), "{path}");
    }
    assert!(
        uno.files
            .iter()
            .all(|file| file.path != "model.py" && file.path != "asset.json")
    );
    assert_eq!(uno.license, "MIT OR Apache-2.0");
    let nano = card(&parts_dir(), "nano-board").unwrap();
    assert!(
        nano.files
            .iter()
            .all(|file| file.license == "MIT OR Apache-2.0")
    );
}

/// orbe carries the ESP32-S3 ROM, so the chip's folder holds no ROM and no app: every file is
/// the part's own.
#[test]
fn the_esp32s3_chip_ships_no_rom_and_no_app() {
    for id in ["esp32s3-qfn56", "esp32s3r8-qfn56"] {
        let chip = card(&parts_dir(), id).unwrap();
        assert_eq!(chip.license, "MIT OR Apache-2.0", "{id}");
        for file in &chip.files {
            assert_eq!(file.license, "MIT OR Apache-2.0", "{id} {}", file.path);
            assert!(
                !file.path.ends_with(".elf") && !file.path.ends_with(".bin"),
                "{id} ships {}",
                file.path
            );
        }
    }
}

#[test]
fn lcd1602_i2c_card_describes_its_pins_params_parts_and_readings() {
    let lcd = card(&parts_dir(), "lcd1602-i2c").unwrap();
    let pin_names: Vec<&str> = lcd.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(pin_names, ["GND", "VCC", "SDA", "SCL"]);
    let param_names: Vec<&str> = lcd.params.iter().map(|param| param.name.as_str()).collect();
    assert!(param_names.contains(&"address"), "{param_names:?}");
    assert!(param_names.contains(&"backlight_jumper"), "{param_names:?}");
    for child in [
        "hd44780-1602-i2c",
        "pin-header-1x4",
        "resistor-0603",
        "trimmer-3362p",
    ] {
        assert!(lcd.uses.contains_key(child), "missing child {child}");
    }
    assert!(
        lcd.description
            .as_deref()
            .unwrap_or("")
            .contains("PCF8574 I2C backpack")
    );
    assert!(!lcd.not_simulated.is_empty());
    assert_eq!(lcd.license, "MIT OR Apache-2.0");

    let leaf = card(&parts_dir(), "hd44780-1602-i2c").unwrap();
    assert!(leaf.used_by.contains(&"lcd1602-i2c".to_string()));
    assert_eq!(leaf.license, "MIT OR Apache-2.0");
}

#[test]
fn starter_kit_thermistor_and_batteries_show_ratings() {
    let ntc = card(&parts_dir(), "thermistor-ntc-10k").unwrap();
    assert!(ntc.ratings.iter().any(|rating| {
        rating.name == "power" && rating.value == Some(0.005) && rating.characterized
    }));
    assert!(ntc.ratings.iter().any(|rating| {
        rating.name == "voltage" && rating.value == Some(50.0) && !rating.characterized
    }));
    let bat9 = card(&parts_dir(), "battery-9v").unwrap();
    assert!(bat9.ratings.iter().any(|rating| {
        rating.name == "current" && rating.value == Some(0.05) && rating.characterized
    }));
    let bataa = card(&parts_dir(), "battery-aa-4x").unwrap();
    assert!(bataa.ratings.iter().any(|rating| {
        let sustained = rating
            .basis
            .as_ref()
            .and_then(|basis| basis.get("sustained"));
        rating.name == "current"
            && rating.value == Some(0.5)
            && rating.characterized
            && sustained
                .and_then(|s| s.get("tau"))
                .and_then(|tau| tau.get("value"))
                .and_then(|v| v.as_f64())
                == Some(0.25)
            && sustained.and_then(|s| s.get("peak")).is_none()
    }));
}

#[test]
fn max7219_modules_show_pins() {
    for id in ["max7219-matrix-8x8", "max7219-matrix-4in1"] {
        let module = card(&parts_dir(), id).unwrap();
        let pins: Vec<&str> = module.pins.iter().map(|p| p.name.as_str()).collect();
        for want in ["VCC", "GND", "DIN", "CS", "CLK", "DOUT"] {
            assert!(pins.contains(&want), "{id} missing pin {want}: {pins:?}");
        }
        assert_eq!(module.license, "MIT OR Apache-2.0");
    }
}

#[test]
fn starter_kit_rgb_ring_and_joystick_show_ratings() {
    for id in ["led-5mm-rgb-cc", "led-5mm-rgb-ca"] {
        let rgb = card(&parts_dir(), id).unwrap();
        let pin_names: Vec<&str> = rgb.pins.iter().map(|pin| pin.name.as_str()).collect();
        assert_eq!(pin_names, ["R", "COM", "B", "G"], "{id}");
        for (name, value) in [
            ("red.current", 0.03),
            ("red.power", 0.075),
            ("red.reverse_voltage", 5.0),
            ("green.current", 0.025),
            ("green.power", 0.1025),
            ("green.reverse_voltage", 5.0),
            ("blue.current", 0.03),
            ("blue.power", 0.12),
            ("blue.reverse_voltage", 5.0),
        ] {
            assert!(
                rgb.ratings
                    .iter()
                    .any(|r| r.name == name && r.value == Some(value) && !r.characterized),
                "{id}: missing rating {name}={value} in {:?}",
                rgb.ratings
            );
        }
    }

    let ring = card(&parts_dir(), "neopixel-ring-16").unwrap();
    assert!(
        ring.ratings
            .iter()
            .any(|r| r.name == "supply_voltage" && r.value == Some(5.3))
    );
    assert!(
        ring.ratings
            .iter()
            .any(|r| r.name == "rail_margin" && r.value == Some(0.3))
    );
    assert!(ring.uses.contains_key("ws2812b-5050"));

    let joy = card(&parts_dir(), "joystick-ky023").unwrap();
    let pin_names: Vec<&str> = joy.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(pin_names, ["GND", "VCC", "VRX", "VRY", "SW"]);
    assert!(joy.uses.contains_key("joystick-ky023-pot"));
    assert!(joy.uses.contains_key("joystick-ky023-switch"));
    assert!(joy.params.iter().any(|p| p.name == "x" && p.live));
    assert!(joy.params.iter().any(|p| p.name == "y" && p.live));
    // The module's pots and switch rate apart, so it shows no shared rating, and each inner
    // part's card shows its own.
    assert!(
        joy.ratings.is_empty(),
        "joystick-ky023 ratings: {:?}",
        joy.ratings
    );
    let pot = card(&parts_dir(), "joystick-ky023-pot").unwrap();
    assert!(
        pot.ratings
            .iter()
            .any(|r| r.name == "voltage" && r.value == Some(5.0) && !r.characterized),
        "joystick-ky023-pot ratings: {:?}",
        pot.ratings
    );
    let switch = card(&parts_dir(), "joystick-ky023-switch").unwrap();
    assert!(
        switch
            .ratings
            .iter()
            .any(|r| r.name == "current" && r.value == Some(0.05) && !r.characterized),
        "joystick-ky023-switch ratings: {:?}",
        switch.ratings
    );
}

#[test]
fn tmp36_shows_ratings_and_pins() {
    let tmp = card(&parts_dir(), "tmp36").unwrap();
    let pin_names: Vec<&str> = tmp.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(pin_names, ["VS", "VOUT", "GND"]);
    assert_eq!(tmp.real.maker.as_deref(), Some("Analog Devices"));
    assert_eq!(tmp.real.number.as_deref(), Some("TMP36GT9Z"));
    for (name, value) in [
        ("supply_min", 2.7),
        ("supply_max", 5.5),
        ("supply_voltage", 7.0),
    ] {
        assert!(
            tmp.ratings
                .iter()
                .any(|r| r.name == name && r.value == Some(value) && !r.characterized),
            "tmp36: missing rating {name}={value} in {:?}",
            tmp.ratings
        );
    }
}

#[test]
fn keypad_shows_pins_and_ratings() {
    let pad = card(&parts_dir(), "keypad-4x4").unwrap();
    let pin_names: Vec<&str> = pad.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(pin_names, ["R1", "R2", "R3", "R4", "C1", "C2", "C3", "C4"]);
    assert!(pad.uses.contains_key("keypad-4x4-key"));
    assert!(
        pad.ratings
            .iter()
            .any(|r| r.name == "current" && r.value == Some(0.03) && !r.characterized),
        "keypad-4x4 ratings: {:?}",
        pad.ratings
    );
    assert!(
        pad.ratings
            .iter()
            .any(|r| r.name == "voltage" && r.value == Some(24.0) && !r.characterized),
        "keypad-4x4 ratings: {:?}",
        pad.ratings
    );
}

// `why` on a `not_simulated` entry and on an `accept` entry.
// The catalog prints both under "not simulated".
const NOTE_MAX: usize = 160;
// A Block README body, with its title line and fenced code left out.
// The longest body today is 574 characters, so the cap sits a little above that.
const README_MAX: usize = 600;

fn readme_body(text: &str) -> String {
    let mut lines = text.lines();
    let mut kept = Vec::new();
    if let Some(first) = lines.next()
        && !first.trim_start().starts_with('#')
    {
        kept.push(first);
    }
    let mut in_code = false;
    for line in lines {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if !in_code {
            kept.push(line);
        }
    }
    kept.join("\n").trim().to_string()
}

fn note_lengths(path: &Path) -> Vec<(String, usize)> {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let parsed = parse_to_value(&text, &ParseOptions::default())
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        .unwrap_or_else(|| panic!("{} is empty", path.display()));
    let JsonValue::Object(part) = parsed else {
        panic!("{} is not an object", path.display());
    };
    let Some(entries) = part.get_array("not_simulated") else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let JsonValue::Object(entry) = entry else {
            continue;
        };
        let Some(why) = entry.get_string("why") else {
            continue;
        };
        let what = entry
            .get_string("what")
            .map(|text| text.to_string())
            .unwrap_or_else(|| format!("entry {index}"));
        notes.push((what, why.chars().count()));
    }
    notes
}

fn warning_lengths(path: &Path) -> Vec<(String, String, usize)> {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let parsed = parse_to_value(&text, &ParseOptions::default())
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        .unwrap_or_else(|| panic!("{} is empty", path.display()));
    let JsonValue::Object(part) = parsed else {
        panic!("{} is not an object", path.display());
    };
    let Some(entries) = part.get_array("accept") else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    for entry in entries.iter() {
        let JsonValue::Object(entry) = entry else {
            continue;
        };
        let Some(why) = entry.get_string("why") else {
            continue;
        };
        let code = entry
            .get_string("warning")
            .map(|text| text.to_string())
            .unwrap_or_else(|| "missing warning".to_string());
        let pin = entry
            .get_string("pin")
            .map(|text| text.to_string())
            .unwrap_or_else(|| "missing pin".to_string());
        warnings.push((code, pin, why.chars().count()));
    }
    warnings
}

#[test]
fn part_notes_and_block_readmes_stay_short() {
    let mut long = Vec::new();
    let mut notes = 0usize;
    let mut warnings = 0usize;
    let mut parts: Vec<_> = fs::read_dir(parts_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("part.jsonc").is_file())
        .collect();
    parts.sort();
    for dir in parts {
        let id = dir.file_name().unwrap().to_str().unwrap();
        let file = dir.join("part.jsonc");
        for (what, n) in note_lengths(&file) {
            notes += 1;
            if n > NOTE_MAX {
                long.push(format!("parts/{id}/part.jsonc: `{what}` is {n} characters"));
            }
        }
        for (code, pin, n) in warning_lengths(&file) {
            warnings += 1;
            if n > NOTE_MAX {
                long.push(format!(
                    "parts/{id}/part.jsonc: `{code}` on `{pin}` is {n} characters"
                ));
            }
        }
    }
    assert!(notes > 0, "no not_simulated notes");
    assert!(warnings > 0, "no accept reasons");

    let mut readmes = 0usize;
    let mut blocks: Vec<_> = fs::read_dir(blocks_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    blocks.sort();
    for dir in blocks {
        let id = dir.file_name().unwrap().to_str().unwrap();
        let path = dir.join("README.md");
        let text =
            fs::read_to_string(&path).unwrap_or_else(|err| panic!("blocks/{id}/README.md: {err}"));
        readmes += 1;
        let n = readme_body(&text).chars().count();
        if n > README_MAX {
            long.push(format!("blocks/{id}/README.md: body is {n} characters"));
        }
    }
    assert!(readmes > 0, "no Block READMEs");
    assert!(
        long.is_empty(),
        "part notes and accepted warning reasons stay within {NOTE_MAX} characters and Block README bodies within {README_MAX}:\n{}",
        long.join("\n")
    );
}

/// Whether a card value object rests on the sheet's typical figure, `basis: "typical"`.
fn basis_is_typical(limit: &jsonc_parser::JsonObject) -> bool {
    limit
        .get_object("source")
        .and_then(|source| source.get_object("datasheet"))
        .and_then(|sheet| sheet.get_string("basis"))
        .is_some_and(|basis| basis == "typical")
}

/// Each limit a margin warning reads, `input_threshold.low` and `.high`, and each supply
/// minimum `rating.supply_low` reads, `ratings.supply_min` and `ratings.io_supply_min`, that
/// gives no typical value beside it, by its dotted path.
fn margin_limits_without_typical(value: JsonValue, at: &str, missing: &mut Vec<String>) {
    let JsonValue::Object(object) = value else {
        if let JsonValue::Array(items) = value {
            for (index, item) in items.take_inner().into_iter().enumerate() {
                margin_limits_without_typical(item, &format!("{at}.{index}"), missing);
            }
        }
        return;
    };
    for (key, inner) in object.take_inner() {
        let path = if at.is_empty() {
            key.to_string()
        } else {
            format!("{at}.{key}")
        };
        let limits: Vec<(String, &jsonc_parser::JsonObject)> = match (&*key, &inner) {
            ("input_threshold", JsonValue::Object(threshold)) => ["low", "high"]
                .into_iter()
                .filter_map(|side| Some((format!("{path}.{side}"), threshold.get_object(side)?)))
                .collect(),
            ("supply_min" | "io_supply_min", JsonValue::Object(limit)) => {
                vec![(path.clone(), limit)]
            }
            _ => Vec::new(),
        };
        for (name, limit) in limits {
            if limit.get("value").is_some()
                && limit.get_object("typical").is_none()
                && !basis_is_typical(limit)
            {
                missing.push(name);
            }
        }
        margin_limits_without_typical(inner, &path, missing);
    }
}

#[test]
fn every_limit_a_margin_warning_reads_gives_its_typical_value() {
    let waiting = unlaunched();
    let mut missing = Vec::new();
    let mut ids: Vec<String> = fs::read_dir(parts_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| parts_dir().join(id).join("part.jsonc").is_file())
        .filter(|id| !waiting.contains(id))
        .collect();
    ids.sort();
    for id in ids {
        let path = parts_dir().join(&id).join("part.jsonc");
        let text = fs::read_to_string(&path).unwrap();
        let parsed = parse_to_value(&text, &ParseOptions::default())
            .unwrap()
            .unwrap();
        let mut found = Vec::new();
        // A clock raises the ATmega's supply minimum past `supply_min`, so a card with a
        // `clock_hz` says what minimum its clock gives, in its typical's note.
        if text.contains("\"clock_hz\"") {
            let part = match &parsed {
                JsonValue::Object(part) => Some(part),
                _ => None,
            };
            let typical = part
                .and_then(|part| part.get_object("model"))
                .and_then(|model| model.get_object("ratings"))
                .and_then(|ratings| ratings.get_object("supply_min"))
                .and_then(|min| min.get_object("typical"))
                .and_then(|typical| typical.get_object("source"))
                .and_then(|source| source.get_object("estimate"))
                .and_then(|estimate| estimate.get_string("note"))
                .map(|note| note.to_string());
            if !typical.is_some_and(|note| note.contains("clock")) {
                found.push(
                    "ratings.supply_min.typical, which names the clock's minimum".to_string(),
                );
            }
        }
        margin_limits_without_typical(parsed, "", &mut found);
        missing.extend(found.into_iter().map(|name| format!("{id} {name}")));
    }
    assert!(
        missing.is_empty(),
        "each guaranteed limit a margin warning reads states the typical value orbe runs \
         beside it, as write-part says: {missing:#?}"
    );
}

/// The limits past which a real part of each kind is damaged, by the engine's names. The engine
/// takes most of them as optional and checks nothing where one is missing, so a part without one
/// would burn on the bench after a build that passed. `null` says the sheet gives none, and the
/// card then prints `unrated`.
const DAMAGE_LIMITS: &[(&str, &[&str])] = &[
    (
        "ahct125",
        &[
            "pin_current",
            "supply_current",
            "rail_margin",
            "supply_voltage",
            "input_voltage",
        ],
    ),
    ("analog_temp_sensor", &["supply_voltage"]),
    (
        "atmega328p",
        &[
            "pin_current",
            "supply_current",
            "rail_margin",
            "reset_voltage",
            "supply_voltage",
        ],
    ),
    ("dc_motor", &["current", "voltage"]),
    ("detent_knob", &["current", "voltage"]),
    ("diode", &["current", "power"]),
    ("ds18b20", &["supply_voltage", "pin_margin"]),
    #[cfg(feature = "preview")]
    (
        "esp32",
        &[
            "pin_current",
            "sdio_current",
            "sink_current",
            "supply_current",
            "rail_margin",
            "supply_voltage",
        ],
    ),
    (
        "esp32s3",
        &[
            "pin_current",
            "supply_current",
            "rail_margin",
            "supply_voltage",
        ],
    ),
    (
        "hc595",
        &[
            "pin_current",
            "supply_current",
            "input_margin",
            "output_margin",
        ],
    ),
    ("hd44780", &["rail_margin", "supply_voltage"]),
    ("hd44780_i2c", &["rail_margin", "supply_voltage"]),
    ("led", &["current", "power", "reverse_voltage"]),
    ("linear_regulator", &["current", "power", "input_voltage"]),
    (
        "max7219",
        &[
            "rail_margin",
            "supply_voltage",
            "input_voltage",
            "supply_current",
        ],
    ),
    ("mpu6050", &["supply_voltage", "pin_margin"]),
    ("nmos", FET_LIMITS),
    ("npn", BJT_LIMITS),
    ("pmos", FET_LIMITS),
    ("pnp", BJT_LIMITS),
    ("potentiometer", &["voltage"]),
    ("quadrature_encoder", &["current", "voltage"]),
    (
        "relay",
        &["contact_current", "contact_voltage", "current", "power"],
    ),
    ("resistor", &["power"]),
    ("sg90", &["supply_voltage"]),
    ("sh1106", &["rail_margin", "supply_voltage"]),
    ("ssd1306", &["rail_margin", "supply_voltage"]),
    ("st7789", &["rail_margin", "supply_voltage"]),
    ("switch", &["current", "voltage"]),
    ("voltage_source", &["current"]),
    ("ws2812", &["rail_margin", "supply_voltage"]),
    ("zener", &["current", "power"]),
];

const FET_LIMITS: &[&str] = &[
    "drain_source_voltage",
    "gate_source_voltage",
    "drain_gate_voltage",
    "current",
    "power",
];
const BJT_LIMITS: &[&str] = &[
    "collector_emitter_voltage",
    "collector_base_voltage",
    "emitter_base_voltage",
    "current",
    "power",
];

/// Kinds the engine has no damage limit for on every part: a capacitor's only one is for a
/// polarized part, and the others take none, or only the range they work in.
const NO_DAMAGE_LIMIT: &[&str] = &[
    "capacitor",
    "cst816",
    "hc_sr04",
    "hc_sr501",
    "inductor",
    "st77916",
];

/// Parts that leave a limit of their kind out: the two backlights sit behind a module's own
/// resistor or transistor, and say nothing of reverse voltage.
const LEFT_OUT: &[(&str, &str)] = &[
    ("lcd1602-backlight", "reverse_voltage"),
    ("st7789-tft-backlight", "reverse_voltage"),
];

#[test]
fn every_part_gives_each_damage_limit_of_its_kind_or_says_it_has_none() {
    let waiting = unlaunched();
    let mut missing = Vec::new();
    let mut left_out = Vec::new();
    let mut kinds = BTreeSet::new();
    for entry in fs::read_dir(parts_dir()).unwrap() {
        let folder = entry.unwrap();
        let Ok(text) = fs::read_to_string(folder.path().join("part.jsonc")) else {
            continue;
        };
        let id = folder.file_name().into_string().unwrap();
        if waiting.contains(&id) {
            continue;
        }
        let part: serde_json::Value =
            jsonc_parser::parse_to_serde_value(&text, &ParseOptions::default()).unwrap();
        // A part with no model of its own is made of parts, and each gives its own.
        let Some(kind) = part["model"]["kind"].as_str() else {
            continue;
        };
        kinds.insert(kind.to_string());
        let Some((_, limits)) = DAMAGE_LIMITS.iter().find(|(of, _)| *of == kind) else {
            if !NO_DAMAGE_LIMIT.contains(&kind) {
                missing.push(format!(
                    "{id}: add `{kind}` to DAMAGE_LIMITS, or to NO_DAMAGE_LIMIT"
                ));
            }
            continue;
        };
        for limit in *limits {
            if part["model"]["ratings"].get(limit).is_some() {
                continue;
            }
            match LEFT_OUT.iter().find(|(of, key)| *of == id && key == limit) {
                Some(known) => left_out.push(*known),
                None => missing.push(format!("{id}: `ratings.{limit}`")),
            }
        }
    }
    missing.sort();
    assert!(
        missing.is_empty(),
        "each part gives every damage limit of its kind, or `null` where its sheet has none:\n{}",
        missing.join("\n")
    );
    left_out.sort_unstable();
    assert_eq!(
        left_out, LEFT_OUT,
        "a part that gives its limit now leaves the list"
    );
    for kind in DAMAGE_LIMITS.iter().map(|(kind, _)| *kind) {
        assert!(kinds.contains(kind), "no part is a `{kind}` any more");
    }
}
