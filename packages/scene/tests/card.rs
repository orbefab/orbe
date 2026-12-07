//! A card for every catalog part, and how search ranks them.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use jsonc_parser::{JsonValue, ParseOptions, parse_to_value};
use sha2::{Digest, Sha256};

use orbe_scene::{
    Param, builtin_blocks, card, cards, catalog_cards, folder_hash, ids_with_segment,
    missing_fields, near_names, param_sentence, search, search_blocks,
};

fn parts_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../parts")
}

fn blocks_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../blocks")
}

fn title_word(title: &str, word: &str) -> bool {
    title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|have| have.eq_ignore_ascii_case(word))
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
    assert!(chip.buy.is_none());

    let board = card(&parts_dir(), "nano-board").unwrap();
    assert!(board.description.is_some());
    assert!(board.categories.is_some());
    assert_eq!(
        board.uses.get("led-0603").map(String::as_str),
        Some("0.2.3")
    );
    assert!(board.used_by.is_empty());
    let docs = board.docs.unwrap();
    assert!(docs.iter().any(|doc| doc.url.is_some()));
    assert!(board.pins.iter().any(|pin| pin.refs.is_some()));
    assert!(board.buy.is_none());
}

#[test]
fn search_ranks_an_exact_id_then_whole_words_then_the_rest() {
    let led = search(&parts_dir(), "led");
    let mut saw_rest = false;
    let mut title_hits = Vec::new();
    for card in &led {
        if title_word(&card.title, "led") {
            assert!(!saw_rest, "{}", card.name);
            title_hits.push(card.name.as_str());
        } else {
            saw_rest = true;
        }
    }
    assert_eq!(
        title_hits,
        [
            "lcd1602-backlight",
            "led-0603",
            "led-0805",
            "led-3mm",
            "led-3mm-blue",
            "led-3mm-green",
            "led-3mm-white",
            "led-3mm-yellow",
            "led-5mm",
            "led-5mm-blue",
            "led-5mm-green",
            "led-5mm-rgb-ca",
            "led-5mm-rgb-cc",
            "led-5mm-white",
            "led-5mm-yellow",
            "max7219-8x8",
            "max7219-matrix-4in1",
            "max7219-matrix-8x8",
            "neopixel-ring-16",
            "neopixel-stick-8",
            "sk68xxmini-hs",
            "ws2812b-5050",
            "ws2812e-1313",
        ]
    );
    let rest: Vec<&str> = led
        .iter()
        .skip(title_hits.len())
        .map(|card| card.name.as_str())
        .collect();
    assert!(rest.contains(&"display-7seg-ca"));
    assert!(rest.contains(&"esp32s3-devkitc-1"));
    assert!(rest.windows(2).all(|pair| pair[0] < pair[1]));

    assert_eq!(search(&parts_dir(), "led-5mm")[0].name, "led-5mm");
    assert_eq!(search(&parts_dir(), "LED-5MM")[0].name, "led-5mm");

    let resistors = search(&parts_dir(), "resistor");
    let names: Vec<&str> = resistors.iter().map(|card| card.name.as_str()).collect();
    assert_eq!(
        &names[..4],
        [
            "potentiometer-wh148",
            "resistor-0603",
            "resistor-array-4x0603",
            "resistor-axial",
        ]
    );

    let switches = search(&parts_dir(), "switch");
    let names: Vec<&str> = switches.iter().map(|card| card.name.as_str()).collect();
    assert_eq!(
        &names[..16],
        [
            "ec11-switch",
            "joystick-ky023",
            "joystick-ky023-switch",
            "keypad-4x4",
            "keypad-4x4-key",
            "ky-040",
            "nmos-irf520-to220",
            "npn-2n2222-to92",
            "npn-l8050-sot23",
            "pmos-irf9540n-to220",
            "pnp-2n3906-to92",
            "sscm110100",
            "tactile-switch-6mm",
            "tactile-switch-ntc013",
            "tactile-switch-smd",
            "tactile-switch-ts42",
        ]
    );
    let diode = names
        .iter()
        .position(|name| *name == "diode-cd1206")
        .unwrap();
    assert!(diode > 12, "{names:?}");

    let boards = search(&parts_dir(), "board");
    let names: Vec<&str> = boards.iter().map(|card| card.name.as_str()).collect();
    assert_eq!(
        &names[..4],
        ["esp32s3-devkitc-1", "jc3636k718", "nano-board", "uno-board"]
    );
    let diode = names
        .iter()
        .position(|name| *name == "diode-1n4007")
        .unwrap();
    let resistor = names
        .iter()
        .position(|name| *name == "resistor-axial")
        .unwrap();
    assert!(diode > 1 && resistor > 1, "{names:?}");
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
        assert_eq!(card.hash, folder_hash(&dir).unwrap(), "{}", card.name);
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
    assert!(serde_json::to_value(bounce).unwrap()["default"].is_null());
    assert_eq!(
        serde_json::to_value(max_bounces).unwrap()["default"],
        serde_json::json!(2)
    );
    assert_eq!(param_sentence(bounce), "a value in s, not set by default");
    assert_eq!(param_sentence(max_bounces), "a number, 2 by default");
}

#[test]
fn a_null_default_reads_back_from_the_json_a_record_carries() {
    let switch = card(&parts_dir(), "tactile-switch-6mm").unwrap();
    let json = serde_json::to_string(&switch.params).unwrap();
    let params: Vec<Param> = serde_json::from_str(&json).unwrap();
    assert_eq!(params, switch.params);
    let bounce = params.iter().find(|param| param.name == "bounce").unwrap();
    assert_eq!(bounce.default, Some(None));
    assert_eq!(param_sentence(bounce), "a value in s, not set by default");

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
fn one_id_segment_names_that_part_and_several_stay_a_list() {
    let owned = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| (*id).to_string()).collect() };
    assert_eq!(
        ids_with_segment("1n4007", &parts_dir(), &blocks_dir()),
        owned(&["diode-1n4007"])
    );
    assert_eq!(
        ids_with_segment("1N4007", &parts_dir(), &blocks_dir()),
        owned(&["diode-1n4007"])
    );
    assert_eq!(
        ids_with_segment("switch", &parts_dir(), &blocks_dir()),
        owned(&[
            "ec11-switch",
            "joystick-ky023-switch",
            "tactile-switch-6mm",
            "tactile-switch-ntc013",
            "tactile-switch-smd",
            "tactile-switch-ts42",
        ])
    );
    assert!(ids_with_segment("not-a-part-zzzz", &parts_dir(), &blocks_dir()).is_empty());
    assert_eq!(
        ids_with_segment("fade", &parts_dir(), &blocks_dir()),
        owned(&["nano-led-fade"])
    );
}

#[test]
fn search_finds_a_block_by_a_word_of_its_id() {
    let fade = search_blocks(&parts_dir(), &blocks_dir(), "fade");
    assert_eq!(fade.len(), 1);
    assert_eq!(fade[0].name, "nano-led-fade");
    assert_eq!(
        near_names("nano-led-fad", &parts_dir(), &blocks_dir())
            .first()
            .map(String::as_str),
        Some("nano-led-fade")
    );
    let names: Vec<String> = builtin_blocks(&parts_dir(), &blocks_dir())
        .into_iter()
        .map(|card| card.name)
        .collect();
    assert_eq!(names, common::block_ids());
}

#[test]
fn an_unknown_id_names_the_closest_parts() {
    assert!(card(&parts_dir(), "LED-5MM").is_none());
    assert_eq!(
        near_names("LED-5MM", &parts_dir(), &blocks_dir())
            .first()
            .map(String::as_str),
        Some("led-5mm")
    );
    assert_eq!(
        near_names("resistor-axil", &parts_dir(), &blocks_dir())
            .first()
            .map(String::as_str),
        Some("resistor-axial")
    );
    assert!(
        near_names("resistor-axial", &parts_dir(), &blocks_dir())
            .iter()
            .all(|id| id != "resistor-axial")
    );
    assert!(near_names("not-a-part-zzzz", &parts_dir(), &blocks_dir()).len() <= 8);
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

#[test]
fn the_esp32s3_rom_is_apache_and_the_part_names_it() {
    let chip = card(&parts_dir(), "esp32s3-qfn56").unwrap();
    assert_eq!(
        chip.license,
        "(MIT OR Apache-2.0) AND Apache-2.0 AND MIT AND BSD-3-Clause AND BSD-2-Clause AND LicenseRef-Cadence-Xtensa AND LicenseRef-newlib AND LicenseRef-GCC-Runtime-Library-Exception"
    );
    let licence = |path: &str| {
        chip.files
            .iter()
            .find(|file| file.path == path)
            .map(|file| file.license.as_str())
    };
    let image = "Apache-2.0 AND MIT AND BSD-3-Clause AND BSD-2-Clause AND LicenseRef-Cadence-Xtensa AND LicenseRef-newlib AND LicenseRef-GCC-Runtime-Library-Exception";
    assert_eq!(licence("esp32s3_rev0_rom.elf"), Some("Apache-2.0"));
    assert_eq!(licence("LICENSE-rom"), Some("Apache-2.0"));
    assert_eq!(licence("NOTICE"), Some("Apache-2.0"));
    assert_eq!(licence("part.jsonc"), Some("MIT OR Apache-2.0"));
    assert_eq!(licence("hello_world.bin"), Some(image));
    assert_eq!(licence("partition-table.bin"), Some(image));
    assert_eq!(licence("NOTICE-hello"), Some(image));
    assert_eq!(licence("LICENSE-freertos"), Some("MIT"));
    assert_eq!(licence("LICENSE-tlsf"), Some("BSD-3-Clause"));
    assert_eq!(licence("LICENSE-ubsan"), Some("BSD-2-Clause"));
    assert_eq!(licence("LICENSE-xtensa"), Some("LicenseRef-Cadence-Xtensa"));
    assert_eq!(licence("LICENSE-newlib"), Some("LicenseRef-newlib"));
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
fn starter_kit_thermistor_and_batteries_show_ratings_and_match_search() {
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
    for (query, want) in [
        ("thermistor", "thermistor-ntc-10k"),
        ("NTC", "thermistor-ntc-10k"),
        ("9V", "battery-9v"),
        ("9 volt", "battery-9v"),
        ("battery", "battery-9v"),
        ("battery", "battery-aa-4x"),
        ("AA", "battery-aa-4x"),
        ("6 volt", "battery-aa-4x"),
        ("double a", "battery-aa-4x"),
    ] {
        let hits = search(&parts_dir(), query);
        assert!(
            hits.iter().any(|card| card.name == want),
            "query `{query}` missed `{want}`"
        );
    }
}

#[test]
fn max7219_modules_show_pins_and_match_search() {
    for id in ["max7219-matrix-8x8", "max7219-matrix-4in1"] {
        let module = card(&parts_dir(), id).unwrap();
        let pins: Vec<&str> = module.pins.iter().map(|p| p.name.as_str()).collect();
        for want in ["VCC", "GND", "DIN", "CS", "CLK", "DOUT"] {
            assert!(pins.contains(&want), "{id} missing pin {want}: {pins:?}");
        }
        assert_eq!(module.license, "MIT OR Apache-2.0");
    }
    for (query, want) in [
        ("max7219", "max7219-matrix-8x8"),
        ("max7219", "max7219-matrix-4in1"),
        ("led matrix", "max7219-matrix-8x8"),
        ("led matrix", "max7219-matrix-4in1"),
        ("dot matrix", "max7219-matrix-8x8"),
        ("dot matrix", "max7219-matrix-4in1"),
        ("8x8", "max7219-matrix-8x8"),
        ("8x8", "max7219-matrix-4in1"),
        ("fc-16", "max7219-matrix-8x8"),
        ("fc-16", "max7219-matrix-4in1"),
    ] {
        let hits = search(&parts_dir(), query);
        assert!(
            hits.iter().any(|card| card.name == want),
            "query `{query}` missed `{want}`"
        );
    }
}

#[test]
fn starter_kit_rgb_ring_and_joystick_show_ratings_and_match_search() {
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
    assert!(
        joy.ratings
            .iter()
            .any(|r| r.name == "voltage" && r.value == Some(5.0) && !r.characterized),
        "joystick-ky023 ratings: {:?}",
        joy.ratings
    );

    for (query, want) in [
        ("rgb led", "led-5mm-rgb-cc"),
        ("rgb led", "led-5mm-rgb-ca"),
        ("common anode", "led-5mm-rgb-ca"),
        ("common cathode", "led-5mm-rgb-cc"),
        ("neopixel ring", "neopixel-ring-16"),
        ("ws2812 ring", "neopixel-ring-16"),
        ("joystick", "joystick-ky023"),
        ("thumbstick", "joystick-ky023"),
    ] {
        let hits = search(&parts_dir(), query);
        assert!(
            hits.iter().any(|card| card.name == want),
            "query `{query}` missed `{want}`"
        );
    }
}

#[test]
fn tmp36_shows_ratings_pins_and_matches_search() {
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
    for query in [
        "tmp36",
        "temperature",
        "thermometer",
        "sensor",
        "analog",
        "to-92",
        "through-hole",
    ] {
        let hits = search(&parts_dir(), query);
        assert!(
            hits.iter().any(|card| card.name == "tmp36"),
            "query `{query}` missed `tmp36`"
        );
    }
}

#[test]
fn keypad_and_search_aliases_show_ratings_and_normalize_separators() {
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

    for (query, want) in [
        ("keypad", "keypad-4x4"),
        ("4x4", "keypad-4x4"),
        ("membrane", "keypad-4x4"),
        ("ws2812b", "neopixel-stick-8"),
        ("sk6812", "neopixel-stick-8"),
        ("arduino", "uno-board"),
        ("arduino", "nano-board"),
        ("pushbutton", "tactile-switch-6mm"),
        ("push-button", "tactile-switch-6mm"),
        ("opamp", "lm358-dip8"),
        ("op-amp", "lm358-dip8"),
        ("comparator", "lm358-dip8"),
        ("photocell", "ldr-5mm"),
        ("barometer", "gy-bmp280"),
        ("altimeter", "bmp280"),
        ("thermometer", "dht22"),
        ("thermometer", "gy-bmp280"),
        ("hygrometer", "dht22"),
        ("pot", "potentiometer-wh148"),
        ("dial", "potentiometer-wh148"),
        ("speaker", "buzzer-12mm"),
        ("beeper", "buzzer-12mm"),
        ("595", "hc595-dip16"),
        ("shiftregister", "hc595-dip16"),
        ("dc-jack", "barrel-jack-dc21"),
        ("dcjack", "barrel-jack-dc21"),
        ("liquidcrystal", "lcd1602-i2c"),
        ("7seg", "display-7seg-cc"),
        ("7-seg", "display-7seg-cc"),
        ("ky023", "joystick-ky023"),
        ("ky040", "ky-040"),
        ("rotary encoder", "ky-040"),
        ("quadrature", "ky-040"),
        ("esp32", "esp32s3-devkitc-1"),
        ("esp32s3", "esp32s3-devkitc-1"),
        ("board", "esp32s3-devkitc-1"),
    ] {
        let hits = search(&parts_dir(), query);
        assert!(
            hits.iter().any(|card| card.name == want),
            "query `{query}` missed `{want}` (got: {:?})",
            hits.iter().map(|c| &c.name).collect::<Vec<_>>()
        );
    }
    // Honest negatives: BMP280 has no humidity and magnetic buzzer is not piezo.
    assert!(
        !search(&parts_dir(), "bme280")
            .iter()
            .any(|c| c.name == "gy-bmp280" || c.name == "bmp280")
    );
    assert!(
        !search(&parts_dir(), "piezo")
            .iter()
            .any(|c| c.name == "buzzer-12mm")
    );
    // Normalization must not glue across a space boundary to create false substring hits
    // (for example "common anode" must not match "nano").
    assert!(
        !search(&parts_dir(), "nano")
            .iter()
            .any(|c| c.name == "display-7seg-ca" || c.name == "led-5mm-rgb-ca")
    );
}

// `why` on a `not_simulated` entry and on an `accepted_warnings` entry.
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
    let Some(entries) = part.get_array("accepted_warnings") else {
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
            .get_string("code")
            .map(|text| text.to_string())
            .unwrap_or_else(|| "missing code".to_string());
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
    assert!(warnings > 0, "no accepted_warnings reasons");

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
