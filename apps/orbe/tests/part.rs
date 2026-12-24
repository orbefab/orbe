//! `orbe part` and `orbe search`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use orbe_scene::{Files, PlugPart, breadboard_line};
use serde_json::Value;

#[path = "../../../packages/scene/tests/common/mod.rs"]
mod common;
#[path = "registry_env.rs"]
mod registry_env;

fn orbe(args: &[&str]) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    registry_env::apply(&mut command);
    let output = command.args(args).output().unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    (output.status.code().unwrap(), stdout, stderr)
}

/// Output past 8,000 characters prints its start and the file that holds it all. This is the
/// whole of it, and the file is removed.
fn whole(stdout: String) -> String {
    let Some((_, path)) = stdout.rsplit_once(" are in ") else {
        return stdout;
    };
    let path = path.trim_end();
    let text = fs::read_to_string(path).unwrap();
    fs::remove_file(path).unwrap();
    text
}

fn card_json(stdout: &str) -> Value {
    let envelope: Value = serde_json::from_str(stdout).unwrap();
    assert_eq!(envelope["ok"], true, "{stdout}");
    envelope["data"].clone()
}

/// File hashes, byte counts, the folder hash and `used_by` change when a comment or another
/// part changes. The checked-in cards keep the rest of the record.
fn without_volatile(mut value: Value) -> Value {
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    object.remove("hash");
    object.remove("used_by");
    // Derived from the placed part when `orbe part` runs, not stored on the card.
    object.remove("reads");
    if let Some(files) = object.get_mut("files").and_then(Value::as_array_mut) {
        for file in files {
            if let Some(file) = file.as_object_mut() {
                file.remove("sha256");
                file.remove("bytes");
            }
        }
    }
    value
}

#[test]
fn part_json_matches_the_checked_in_cards() {
    for id in ["resistor-axial", "atmega328p-dip28", "nano-board"] {
        let (code, stdout, stderr) = orbe(&["part", id, "--json"]);
        assert_eq!(code, 0, "{stderr}");
        assert!(stderr.is_empty());
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/cards/{id}.json"));
        let expected: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let got = without_volatile(card_json(&stdout));
        let expected = without_volatile(expected);
        assert_eq!(
            got,
            expected,
            "{id}\nexpected:\n{}\ngot:\n{}",
            serde_json::to_string_pretty(&expected).unwrap(),
            serde_json::to_string_pretty(&got).unwrap()
        );
    }
}

#[test]
fn a_part_prints_where_to_buy_it_and_a_part_without_buy_says_none() {
    let (code, stdout, stderr) = orbe(&["part", "led-5mm"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("\nbuy\n"), "{stdout}");
    assert!(
        stdout.contains("  DigiKey  https://www.digikey.com/en/products/detail/kingbright/WP7113ID/1747663  2026-11-08\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "\nbrightness\n  the average i over 20ms\n  lit while that average is above 2 mA\n  dim while that average is above 100 uA and at or below 2 mA\n  off while that average is at or below 100 uA\n"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "\nread with `orbe get`, with <name> the part's name in your scene: `@<name>` (lit, dim or off), `@<name>.brightness`, `@<name>.i`, `@<name>.v`, `@<name>.p`, `@<name>.anode`, `@<name>.cathode`\n"
        ),
        "{stdout}"
    );
    let (code, stdout, stderr) = orbe(&["part", "led-5mm", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let data = card_json(&stdout);
    assert_eq!(data["lit"]["above"], 0.002);
    assert_eq!(data["lit"]["of"], "i");
    assert_eq!(data["dim"]["above"], 0.0001);
    assert_eq!(
        data["buy"],
        serde_json::json!([
            {
                "seller": "DigiKey",
                "url": "https://www.digikey.com/en/products/detail/kingbright/WP7113ID/1747663",
                "checked": "2026-11-08"
            }
        ])
    );
    assert_eq!(data["reads"]["note"], "lit, dim or off");
    assert_eq!(
        data["reads"]["refs"],
        serde_json::json!([
            "@<name>",
            "@<name>.brightness",
            "@<name>.i",
            "@<name>.v",
            "@<name>.p",
            "@<name>.anode",
            "@<name>.cathode"
        ])
    );

    // A chip that only sits inside a board is never bought alone.
    let (code, stdout, stderr) = orbe(&["part", "atmega328p-tqfp32"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("\nbuy\n  none\n"), "{stdout}");
    let (code, stdout, stderr) = orbe(&["part", "atmega328p-tqfp32", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(card_json(&stdout).get("buy").is_none());
}

/// A cable reads the quantities of the one source inside it, so its card names them.
#[test]
fn a_cable_card_names_its_quantities() {
    let (code, stdout, stderr) = orbe(&["part", "usb-cable-micro-b"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stdout.contains(
            "\nread with `orbe get`, with <name> the part's name in your scene: `@<name>.i`, `@<name>.v`, `@<name>.p`, `@<name>.<pin>` for each pin above\n"
        ),
        "{stdout}"
    );
}

#[test]
fn a_screen_names_the_bare_ref_and_a_board_does_not() {
    let line = |id: &str| {
        let (code, stdout, stderr) = orbe(&["part", id]);
        assert_eq!(code, 0, "{stderr}{stdout}");
        let start = stdout
            .find("read with `orbe get`")
            .unwrap_or_else(|| panic!("{id} has no read line:\n{stdout}"));
        stdout[start..].lines().next().unwrap().to_string()
    };
    for id in ["oled-ssd1306-128x64", "max7219-matrix-8x8"] {
        let text = line(id);
        assert!(
            text.contains("with <name> the part's name in your scene"),
            "{id}: {text}"
        );
        assert!(text.contains("`@<name>`"), "{id}: {text}");
        assert!(!text.contains(&format!("`@{id}`")), "{id}: {text}");
        assert!(!text.contains(".display"), "{id}: {text}");
        assert!(!text.contains(".led_l"), "{id}: {text}");
    }
    let board = line("nano-board");
    assert!(
        !board.contains("`@<name>`"),
        "get @nano has no reading of its own: {board}"
    );
    assert!(board.contains("`@<name>."), "{board}");

    let (code, stdout, stderr) = orbe(&["part", "oled-ssd1306-128x64", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let data = card_json(&stdout);
    let refs = data["reads"]["refs"].as_array().unwrap();
    assert_eq!(refs[0], "@<name>");
    assert!(data["reads"].get("note").is_none(), "{}", data["reads"]);
}

#[test]
fn a_chip_prints_its_summary_categories_and_datasheet_url() {
    let (code, stdout, stderr) = orbe(&["part", "atmega328p-dip28"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("DS40002061B"), "{stdout}");
    assert!(stdout.contains("ATmega328P, PDIP-28"), "{stdout}");
    assert!(
        stdout.contains("ATmega328P-PU in a 300 mil PDIP-28"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("ww1.microchip.com"),
        "doc links stay in --json:\n{stdout}"
    );
    assert!(
        stdout.contains("categories  microcontroller, avr, dip"),
        "{stdout}"
    );
    let (code, stdout, stderr) = orbe(&["part", "atmega328p-dip28", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let data = card_json(&stdout);
    let docs = data["docs"].as_array().unwrap();
    assert!(docs.iter().any(|doc| {
        doc["url"].as_str()
            == Some(
                "https://ww1.microchip.com/downloads/en/DeviceDoc/ATmega48A-PA-88A-PA-168A-PA-328-P-DS-DS40002061B.pdf",
            )
    }));
}

#[test]
fn an_unknown_id_exits_with_near_matches() {
    let (code, stdout, stderr) = orbe(&["part", "resistor-axil"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[unknown_part]: no Block or part named `resistor-axil`\n"));
    assert!(stderr.contains("`resistor-axial`"), "{stderr}");

    let (code, stdout, stderr) = orbe(&["part", "LED-5MM", "--json"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "unknown_part");
    assert!(
        envelope["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("led-5mm")
    );
}

#[test]
fn search_with_no_words_lists_the_parts_a_scene_can_place() {
    let (code, stdout, stderr) = orbe(&["search"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("\nldr-5mm  "), "{stdout}");
    assert!(stdout.contains("\nresistor-axial  "), "{stdout}");
    assert!(stdout.contains("atmega328p-dip28"), "{stdout}");
    assert!(stdout.contains("led-5mm"), "{stdout}");
    assert!(!stdout.contains("atmega328p-tqfp32"), "{stdout}");
    assert!(!stdout.contains("led-0603"), "{stdout}");
    let blocks = stdout
        .rfind("\nblocks\n")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(stdout[..blocks].contains("resistor-axial"), "{stdout}");
    assert!(stdout[blocks..].contains("nano-button-led"), "{stdout}");
    assert!(!stdout[blocks..].contains("resistor-axial"), "{stdout}");

    let (code, stdout, stderr) = orbe(&["search", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["ok"], true, "{stdout}");
    let groups = envelope["data"]["groups"].as_array().unwrap();
    assert_eq!(groups.last().unwrap()["category"], "blocks");
    let ids: Vec<&str> = groups
        .iter()
        .flat_map(|group| group["items"].as_array().unwrap())
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"ldr-5mm") && ids.contains(&"resistor-axial"));
    assert!(ids.contains(&"atmega328p-dip28"));
    assert!(ids.contains(&"led-5mm"));
    assert!(!ids.contains(&"atmega328p-tqfp32"));
    assert!(!ids.contains(&"led-0603"));
    assert!(envelope["data"].get("parts").is_none(), "{stdout}");
}

#[test]
fn part_says_how_it_plugs_into_a_breadboard() {
    let text = |id: &str| {
        let (code, stdout, stderr) = orbe(&["part", id]);
        assert_eq!(code, 0, "{stderr}{stdout}");
        stdout
    };
    assert!(
        text("led-5mm").contains(
            "plugs into a breadboard: name one lead's hole with on, such as \"on\": { \"anode\": \"bb.c21\" }, and orbe seats the other lead in the next hole\n"
        ),
        "{}",
        text("led-5mm")
    );
    assert!(
        text("resistor-axial").contains(
            "plugs into a breadboard: name one lead's hole with on, such as \"on\": { \"a\": \"bb.c21\" }, and orbe seats the other lead 4 holes along the row, so the part spans 5 holes\n"
        ),
        "{}",
        text("resistor-axial")
    );
    assert!(
        text("ldr-5mm").contains(
            "plugs into a breadboard: name one lead's hole with on, such as \"on\": { \"a\": \"bb.c21\" }, and orbe seats the other lead in the next hole\n"
        ),
        "{}",
        text("ldr-5mm")
    );
    assert!(
        text("led-0603")
            .contains("does not plug into a breadboard: it has no leads that go into a hole\n"),
        "{}",
        text("led-0603")
    );
    assert!(
        text("breadboard-400").contains("it is a breadboard; other parts plug into its holes\n"),
        "{}",
        text("breadboard-400")
    );
    assert!(
        text("nano-board").contains("plugs into a breadboard"),
        "{}",
        text("nano-board")
    );
    assert!(
        text("npn-2n2222-to92").contains(
            "plugs into a breadboard: name one pin's hole with on, such as \"on\": { \"collector\": \"bb.c21\" }, and orbe seats the other leads\n"
        ),
        "{}",
        text("npn-2n2222-to92")
    );
    assert!(
        text("pnp-2n3906-to92").contains(
            "plugs into a breadboard: name one pin's hole with on, such as \"on\": { \"emitter\": \"bb.c21\" }, and orbe seats the other leads\n"
        ),
        "{}",
        text("pnp-2n3906-to92")
    );
    assert!(
        text("zener-1n4733a").contains(
            "plugs into a breadboard: name one lead's hole with on, such as \"on\": { \"anode\": \"bb.c21\" }, and orbe seats the other lead 4 holes along the row, so the part spans 5 holes\n"
        ),
        "{}",
        text("zener-1n4733a")
    );
    assert!(
        text("esp32s3-devkitc-1").contains(
            "plugs into a breadboard: name one pin's hole with on, such as \"on\": { \"GPIO3\": \"bb.c21\" }, \"rotate\": [0, 0, 90], and orbe seats the other leads\n"
        ),
        "{}",
        text("esp32s3-devkitc-1")
    );
    assert!(
        text("neopixel-stick-8").contains(
            "plugs into a breadboard: name one pin's hole with on, such as \"on\": { \"GND\": \"bb.c21\" }, \"rotate\": [0, 0, 90], and orbe seats the other leads\n"
        ),
        "{}",
        text("neopixel-stick-8")
    );
    assert!(
        text("tactile-switch-6mm").contains(
            "plugs into a breadboard: name one pin's hole with on, such as \"on\": { \"b\": \"bb.d1\" }, \"rotate\": [0, 0, 90], and orbe seats the other leads\n"
        ),
        "{}",
        text("tactile-switch-6mm")
    );

    // `--json` carries the line the text prints.
    let (code, stdout, stderr) = orbe(&["part", "led-5mm", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        card_json(&stdout)["breadboard"]
            .as_str()
            .unwrap()
            .starts_with("plugs into a breadboard: "),
        "{stdout}"
    );
}

#[test]
fn search_prints_title_matches_before_the_rest() {
    let (code, stdout, stderr) = orbe(&["search", "led"]);
    assert_eq!(code, 0, "{stderr}");
    let names = names_of(&stdout);
    assert!(stdout.starts_with("parts\n"), "{stdout}");
    assert_eq!(names[0], "led-3mm");
    assert!(!names.contains(&"led-0603"), "{stdout}");
    assert!(!names.contains(&"led-0805"), "{stdout}");
    assert!(!names.contains(&"sk68xxmini-hs"), "{stdout}");
    let led = names.iter().position(|name| *name == "led-5mm").unwrap();
    let board = names
        .iter()
        .position(|name| *name == "esp32s3-devkitc-1")
        .unwrap();
    assert!(led < board);

    let (code, stdout, stderr) = orbe(&["search", "blue", "led"]);
    assert_eq!(code, 0, "{stderr}");
    let blue = names_of(&stdout);
    assert_eq!(
        blue,
        [
            "led-3mm-blue",
            "led-5mm-blue",
            "led-5mm-rgb-ca",
            "led-5mm-rgb-cc",
            "nano-rgb-led",
        ]
    );

    let (code, stdout, _) = orbe(&["search", "led-5mm", "--json"]);
    assert_eq!(code, 0);
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["data"]["parts"][0]["id"], "led-5mm");

    let (code, stdout, stderr) = orbe(&["search", "zzzz-no-such-part"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        stdout,
        "orbe has no part or Block that matches zzzz-no-such-part\nhint: `orbe skills get parts` says how to make a part of your own\n"
    );
    let (code, stdout, stderr) = orbe(&["search", "potentiometer", "knob", "dimmer"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        stdout,
        "orbe has no part or Block that matches potentiometer knob dimmer\nhint: every word must match; try one word, such as 'orbe search potentiometer'\nhint: `orbe skills get parts` says how to make a part of your own\n"
    );
    let (code, stdout, _) = orbe(&["search", "zzzz-no-such-part", "--json"]);
    assert_eq!(code, 0);
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["data"]["parts"].as_array().unwrap().len(), 0);
    assert_eq!(envelope["data"]["blocks"].as_array().unwrap().len(), 0);
}

#[test]
fn search_finds_a_block_and_part_describes_it() {
    let (code, stdout, stderr) = orbe(&["search", "fade"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(stdout, "blocks\n  nano-led-fade  LED fade on a Nano\n");
    let (code, stdout, _) = orbe(&["search", "fade", "--json"]);
    assert_eq!(code, 0);
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["data"]["parts"].as_array().unwrap().len(), 0);
    assert_eq!(envelope["data"]["blocks"][0]["id"], "nano-led-fade");

    // The list passes 8,000 characters, so it prints its start and the file that holds it.
    let (code, stdout, stderr) = orbe(&["blocks"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains(" are in "), "{stdout}");
    let stdout = whole(stdout);
    for id in common::block_ids() {
        assert!(stdout.contains(&id), "{stdout}");
    }

    // A temporary folder that takes no file still keeps the output under 8,000 characters.
    let dir = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    registry_env::apply(&mut command);
    let output = command
        .env("TMPDIR", dir.path().join("missing"))
        .arg("blocks")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stdout}");
    assert!(stdout.chars().count() < 8_000, "{stdout}");
    assert!(stdout.contains(" could not be written to "), "{stdout}");
    assert!(
        stdout.ends_with("set TMPDIR to a folder orbe can write to keep them\n"),
        "{stdout}"
    );

    let (code, stdout, stderr) = orbe(&["part", "nano-led-fade"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("LED fade on a Nano\n"), "{stdout}");
    assert!(
        stdout.contains("An LED on D9 of an Arduino Nano fades up and down by PWM.\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("a Block. install it with `orbe add nano-led-fade` in an empty folder\n"),
        "{stdout}"
    );
    assert!(!stdout.contains("\nhash  "), "{stdout}");
    assert!(!stdout.contains("\ndocs\n"), "{stdout}");
    assert!(!stdout.contains("\nfiles\n"), "{stdout}");
    let (code, stdout, stderr) = orbe(&["part", "fade"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.starts_with("nano-led-fade  "), "{stdout}");

    let (code, stdout, stderr) = orbe(&["part", "nano-led-fad"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("did you mean `nano-led-fade`"), "{stderr}");
}

/// The ids `orbe search` lists, under its `parts` and `blocks` headings.
fn names_of(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|line| line.starts_with("  "))
        .map(|line| line.split_whitespace().next().unwrap())
        .collect()
}

#[test]
fn search_lists_switches_and_boards_before_summary_matches() {
    let (code, stdout, stderr) = orbe(&["search", "switch"]);
    assert_eq!(code, 0, "{stderr}");
    let names = names_of(&stdout);
    assert!(!names.contains(&"tactile-switch-smd"), "{stdout}");
    assert!(!names.contains(&"tactile-switch-ts42"), "{stdout}");
    assert!(!names.contains(&"diode-cd1206"), "{stdout}");
    let rest = names
        .iter()
        .position(|name| *name == "barrel-jack-dc21")
        .unwrap();
    for name in [
        "nmos-irf520-to220",
        "npn-2n2222-to92",
        "pmos-irf9540n-to220",
        "tactile-switch-6mm",
    ] {
        let at = names.iter().position(|found| *found == name).unwrap();
        assert!(
            at < rest,
            "{name} at {at}, barrel-jack-dc21 at {rest}\n{stdout}"
        );
    }

    let (code, stdout, stderr) = orbe(&["search", "board"]);
    assert_eq!(code, 0, "{stderr}");
    let names = names_of(&stdout);
    assert_eq!(
        &names[..5],
        [
            "esp32-devkitc-v4",
            "esp32s3-devkitc-1",
            "jc3636k718",
            "nano-board",
            "uno-board"
        ]
    );
}

#[test]
fn search_for_crystal_finds_the_hc49us_and_hides_crystal_3215_that_the_nano_installs() {
    let (code, stdout, stderr) = orbe(&["search", "crystal"]);
    assert_eq!(code, 0, "{stderr}");
    let names = names_of(&stdout);
    assert!(!names.contains(&"crystal-3215"), "{stdout}");
    assert!(names.contains(&"crystal-hc49us"), "{stdout}");

    let (code, stdout, stderr) = orbe(&["part", "crystal-3215"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("crystal-3215"), "{stdout}");

    let dir = tempfile::tempdir().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
    registry_env::apply(&mut command);
    let output = command
        .args(["add", "nano-board"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(0), "{stdout}{stderr}");
    assert!(
        dir.path()
            .join("parts/nano-board/parts/crystal-3215/part.jsonc")
            .is_file(),
        "{stdout}"
    );
}

#[test]
fn a_unique_id_segment_prints_that_part_and_several_list_like_an_unknown_id() {
    let (code, stdout, stderr) = orbe(&["part", "1n4007"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.starts_with("diode-1n4007  "), "{stdout}");
    assert!(stdout.contains("license  MIT OR Apache-2.0\n"), "{stdout}");
    assert!(!stdout.contains("\nhash  "), "{stdout}");
    assert!(!stdout.contains("\ndocs\n"), "{stdout}");
    assert!(!stdout.contains("\nfiles\n"), "{stdout}");
    assert!(stdout.contains("power  unrated\n"), "{stdout}");

    let (code, stdout, stderr) = orbe(&["part", "1N4007", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let data = card_json(&stdout);
    assert_eq!(data["name"], "diode-1n4007");
    assert_eq!(data["license"], "MIT OR Apache-2.0");
    assert!(data.get("hash").is_none(), "{stdout}");
    // `--sources` adds the sources and nothing else, so no file hashes either way.
    let (code, stdout, stderr) = orbe(&["part", "1N4007", "--json", "--sources"]);
    assert_eq!(code, 0, "{stderr}");
    let sourced = card_json(&stdout);
    assert!(sourced.get("hash").is_none(), "{stdout}");
    assert!(sourced.get("files").is_none(), "{stdout}");
    assert!(
        data["ratings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|rating| rating["name"] == "power" && rating["value"].is_null())
    );

    let (code, stdout, stderr) = orbe(&["part", "switch"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.starts_with("tactile-switch-6mm  "), "{stdout}");

    let (code, stdout, stderr) = orbe(&["part", "capacitor"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.starts_with("error[unknown_part]: no Block or part named `capacitor`\n"));
    for name in ["capacitor-ceramic-disc", "capacitor-electrolytic-radial"] {
        assert!(stderr.contains(&format!("`{name}`")), "{stderr}");
    }
    for hidden in [
        "capacitor-0603",
        "capacitor-electrolytic-smd",
        "capacitor-tantalum-3216",
    ] {
        assert!(!stderr.contains(hidden), "{stderr}");
    }

    let (code, stdout, stderr) = orbe(&["part", "capacitor", "--json"]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["ok"], false);
    assert_eq!(envelope["error"]["code"], "unknown_part");
    let hint = envelope["error"]["hint"].as_str().unwrap();
    assert!(hint.contains("capacitor-ceramic-disc"), "{hint}");
    assert!(hint.contains("capacitor-electrolytic-radial"), "{hint}");
    assert!(!hint.contains("capacitor-0603"), "{hint}");
}

#[test]
fn unknown_id_suggestions_skip_unlisted_parts() {
    let dir = tempfile::tempdir().unwrap();
    let run_add = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_orbe"));
        registry_env::apply(&mut command);
        let output = command.args(args).current_dir(dir.path()).output().unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };

    // The chip and the module of the same name are parts of the board alone, so neither is here.
    let hint = "did you mean `esp32-bmp280-oled`, `esp32-button-led`, `esp32-devkitc-v4`, `esp32-ldr-led`, `esp32-wifi-bme280-sleep`, `esp32-wifi-mqtt-relay`?";
    let (code, stdout, stderr) = run_add(&["add", "esp32"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(
        stderr,
        format!("error[unknown_part]: no Block or part named `esp32`\n  hint: {hint}\n")
    );

    let (code, stdout, stderr) = run_add(&["add", "esp32", "--json"]);
    assert_eq!(code, 1, "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "unknown_part");
    assert_eq!(envelope["error"]["hint"], hint);

    let (code, stdout, stderr) = orbe(&["part", "esp32"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(
        stderr,
        format!("error[unknown_part]: no Block or part named `esp32`\n  hint: {hint}\n")
    );

    let (code, stdout, stderr) = orbe(&["part", "esp32s3-qfn56"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.starts_with("esp32s3-qfn56  "), "{stdout}");
}

fn ratings_of(text: &str) -> &str {
    let rest = text
        .split_once("\nratings\n")
        .unwrap_or_else(|| panic!("no ratings section:\n{text}"))
        .1;
    rest.split_once("\n\n").unwrap_or((rest, "")).0
}

/// A board has no ratings of its own. The text lists each direct dependency that states a
/// number, once, under that part's id. A leaf part keeps its own ratings.
#[test]
fn a_board_prints_ratings_from_its_chips() {
    let (code, stdout, stderr) = orbe(&["part", "led-5mm"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        ratings_of(&stdout),
        "  current  30 mA, mean with a 1 ms time constant, peak 160 mA\n  power  75 mW, mean with a 10.2 ms est. time constant\n  reverse_voltage  5 V"
    );
    assert!(
        stdout.contains("datasheet  Kingbright WP7113ID"),
        "{stdout}"
    );
    assert!(!stdout.contains("\nhash  "), "{stdout}");
    assert!(!stdout.contains("\ndocs\n"), "{stdout}");
    assert!(!stdout.contains("\nfiles\n"), "{stdout}");
    assert!(stdout.contains("\nbuy\n"), "{stdout}");

    let (code, stdout, stderr) = orbe(&["part", "nano-board"]);
    assert_eq!(code, 0, "{stderr}");
    let ratings = ratings_of(&stdout);
    assert!(
        ratings.contains("  atmega328p-tqfp32\n    pin_current  40 mA"),
        "{ratings}"
    );
    assert!(
        ratings.contains("  ams1117-sot223\n    current  1 A, mean with a 30 ms time constant (characterized load)"),
        "{ratings}"
    );
    assert!(
        ratings.contains("  ch340g\n    rail.input_voltage  5.3 V"),
        "{ratings}"
    );
    assert_eq!(ratings.matches("led-0603").count(), 1, "{ratings}");
    assert!(!ratings.contains("capacitor-0603"), "{ratings}");
    assert!(!ratings.contains("resistor-0603"), "{ratings}");
    assert!(!ratings.contains("unrated"), "{ratings}");

    let (code, stdout, stderr) = orbe(&["part", "uno-board"]);
    assert_eq!(code, 0, "{stderr}");
    let ratings = ratings_of(&stdout);
    assert!(
        ratings.contains("  atmega328p-dip28\n    pin_current  40 mA"),
        "{ratings}"
    );
    assert!(
        ratings.contains("  ams1117-sot223\n    current  1 A, mean with a 30 ms time constant (characterized load)"),
        "{ratings}"
    );
    assert!(!ratings.contains("capacitor-0603"), "{ratings}");

    let (code, stdout, stderr) = orbe(&["part", "esp32s3-devkitc-1"]);
    assert_eq!(code, 0, "{stderr}");
    let ratings = ratings_of(&stdout);
    assert!(ratings.contains("  esp32s3-wroom-1-n16r8\n"), "{ratings}");
    assert!(ratings.contains("    supply_voltage  3.6 V"), "{ratings}");
    assert!(
        ratings.contains("  sgm2212-sot223\n    current  800 mA, peak"),
        "{ratings}"
    );
    assert!(!ratings.contains("capacitor-0603"), "{ratings}");

    for id in ["led-5mm", "nano-board", "uno-board", "esp32s3-devkitc-1"] {
        let (code, stdout, stderr) = orbe(&["part", id, "--json", "--sources"]);
        assert_eq!(code, 0, "{id} {stderr}");
        let sourced = card_json(&stdout);
        assert!(sourced.get("docs").is_some(), "{id}");
        let (code, stdout, stderr) = orbe(&["part", id, "--json"]);
        assert_eq!(code, 0, "{id} {stderr}");
        let plain = card_json(&stdout);
        // The two differ only in the sources.
        let mut keys: Vec<&String> = sourced.as_object().unwrap().keys().collect();
        let mut plain_keys: Vec<&String> = plain.as_object().unwrap().keys().collect();
        keys.sort();
        plain_keys.sort();
        assert_eq!(keys, plain_keys, "{id}");
        assert!(
            sourced.get("hash").is_none() && sourced.get("files").is_none(),
            "{id}"
        );
    }
}

fn not_simulated_of(text: &str) -> &str {
    let rest = text
        .split_once("\nnot simulated\n")
        .unwrap_or_else(|| panic!("no not simulated section:\n{text}"))
        .1;
    rest.split_once("\n\n").unwrap_or((rest, "")).0
}

/// A module or a board lists what each part inside it leaves out, after its own notes, under
/// the refs that place that part and its id. A part placed only as `not_simulated` children
/// adds nothing. `--json` stays the card's own record.
#[test]
fn a_module_prints_what_its_parts_do_not_simulate() {
    let (code, stdout, stderr) = orbe(&["part", "relay-module-1ch"]);
    assert_eq!(code, 0, "{stderr}");
    let titles = not_simulated_of(&stdout);
    assert!(
        titles.contains("\n  q  npn-l8050-sot23\n    beta roll-off\n    switching times\n"),
        "{titles}"
    );
    assert!(
        titles.ends_with("\n  `--notes` prints the inner notes whole"),
        "{titles}"
    );
    let (code, stdout, stderr) = orbe(&["part", "relay-module-1ch", "--notes"]);
    assert_eq!(code, 0, "{stderr}");
    let gaps = not_simulated_of(&stdout);
    assert!(
        gaps.starts_with("  the silkscreen and the screw heads: "),
        "{gaps}"
    );
    assert!(
        gaps.contains("\n  q  npn-l8050-sot23\n    beta roll-off: A real L8050's gain falls"),
        "{gaps}"
    );
    assert!(
        gaps.contains("\n  d  diode-do41-flush\n    reverse breakdown: A real 1N4007 breaks down"),
        "{gaps}"
    );
    assert!(
        gaps.contains("\n  k  relay-srd-05vdc-sl-c\n    where a real coil pulls in: "),
        "{gaps}"
    );
    assert_eq!(gaps.matches("npn-l8050-sot23").count(), 1, "{gaps}");
    let (code, stdout, stderr) = orbe(&["part", "relay-module-1ch", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(
        card_json(&stdout)["not_simulated"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{stdout}"
    );

    let (code, stdout, stderr) = orbe(&["part", "esp32s3-devkitc-1"]);
    assert_eq!(code, 0, "{stderr}");
    let gaps = not_simulated_of(&stdout);
    assert!(gaps.starts_with("  GPIO35, GPIO36 and GPIO37 ("), "{gaps}");
    assert!(!gaps.contains("RST (RST)"), "{gaps}");
    assert!(
        gaps.contains("\n  mod  esp32s3-wroom-1-n16r8\n    IO35, IO36 and IO37 ("),
        "{gaps}"
    );
    assert!(
        gaps.contains("\n  d2, d3, d4, d8, d9, d10  lesd5d5-sod523\n"),
        "{gaps}"
    );
    // The board leaves out both L8050s.
    assert!(!gaps.contains("npn-l8050-sot23"), "{gaps}");

    // The board's 5V note does not stand for the USB bridge's own draw on that rail.
    let (code, stdout, stderr) = orbe(&["part", "nano-board", "--notes"]);
    assert_eq!(code, 0, "{stderr}");
    let gaps = not_simulated_of(&stdout);
    assert!(gaps.contains("\n  usb_serial  ch340g\n"), "{gaps}");
    assert!(
        gaps.contains("    supply current (VCC): The real CH340G's draw"),
        "{gaps}"
    );
    assert!(
        gaps.contains("\n  led_l, led_pwr  led-0603\n    yellow and green: "),
        "{gaps}"
    );

    let (code, stdout, stderr) = orbe(&["part", "led-5mm"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(!not_simulated_of(&stdout).contains("\n    "), "{stdout}");
}

/// A child note on a pin the card's own notes also name still prints when its words differ.
#[test]
fn a_module_prints_a_child_note_on_a_pin_its_own_notes_name() {
    let (code, stdout, stderr) = orbe(&["part", "lcd1602", "--notes"]);
    assert_eq!(code, 0, "{stderr}");
    let gaps = not_simulated_of(&stdout);
    assert!(
        gaps.starts_with("  the bias ladder's resistance (V0): "),
        "{gaps}"
    );
    assert!(
        gaps.contains(
            "\n  display  hd44780-1602\n    contrast between crisp and gone (V0): Real glass fades"
        ),
        "{gaps}"
    );
}

/// A part inside a part inside the board lists its notes under its ref path, each part id once.
#[test]
fn a_board_prints_what_the_chip_inside_its_module_does_not_simulate() {
    let (code, stdout, stderr) = orbe(&["part", "esp32s3-devkitc-1", "--notes"]);
    assert_eq!(code, 0, "{stderr}");
    let stdout = whole(stdout);
    let gaps = not_simulated_of(&stdout);
    assert!(
        gaps.contains(
            "\n  mod.u1  esp32s3-qfn56\n    Bluetooth, I2S, CAN, touch pins and deep sleep: "
        ),
        "{gaps}"
    );
    assert!(gaps.contains("    clamp diodes: "), "{gaps}");
    assert!(gaps.contains("    power-on restart: "), "{gaps}");
    assert!(
        gaps.contains("    LNA_IN (LNA_IN): The real chip's radio works through this pin"),
        "{gaps}"
    );
    assert_eq!(gaps.matches("esp32s3-qfn56").count(), 1, "{gaps}");
}

#[test]
fn a_null_rating_prints_unrated() {
    let (code, stdout, stderr) = orbe(&["part", "diode-1n4007"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("power  unrated\n"), "{stdout}");
    assert!(!stdout.contains("current  unrated\n"), "{stdout}");
    let (code, stdout, stderr) = orbe(&["part", "resistor-0603", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let ratings = &card_json(&stdout)["ratings"];
    assert_eq!(ratings.as_array().unwrap().len(), 1);
    assert_eq!(ratings[0]["name"], "power");
    assert!(ratings[0]["value"].is_null());
}

/// Lints `id` placed as its card's breadboard `line` prints it, in `project`. The error names
/// what failed.
fn seats_as_printed(
    parts_dir: &std::path::Path,
    project: &std::path::Path,
    id: &str,
    line: &str,
) -> Result<(), String> {
    let Some(after) = line.split("such as ").nth(1) else {
        return Err(format!("{id}: no `such as ` in `{line}`"));
    };
    let Some(snippet) = after.split(", and orbe seats").next() else {
        return Err(format!("{id}: no `, and orbe seats` in `{line}`"));
    };
    let layout_entry: Value = match serde_json::from_str(&format!("{{ {snippet} }}")) {
        Ok(value) => value,
        Err(err) => {
            return Err(format!("{id}: invalid layout snippet `{snippet}`: {err}"));
        }
    };

    let board = if line.contains("breadboard-400") {
        "breadboard-400"
    } else {
        "breadboard-830"
    };

    let card = serde_json::to_value(orbe_scene::card(parts_dir, id).unwrap()).unwrap();
    let mut part_spec = serde_json::Map::new();
    part_spec.insert("type".into(), Value::String(id.to_string()));
    if let Some(params) = card["params"].as_array() {
        // A part that takes a bootloader is an ESP32, whose files an ESP32-S3 does not run.
        let esp32 = params.iter().any(|param| param["name"] == "bootloader");
        let build = if esp32 { "build/esp32" } else { "build" };
        for param in params {
            if param["required"].as_bool() != Some(true) {
                continue;
            }
            let name = param["name"].as_str().unwrap();
            let value = match name {
                "firmware" => Value::String("build/button.ino.hex".into()),
                "app" => Value::String(format!("{build}/button.ino.bin")),
                "partitions" => Value::String(format!("{build}/button.ino.partitions.bin")),
                "bootloader" => Value::String(format!("{build}/button.ino.bootloader.bin")),
                _ => param["example"].clone(),
            };
            assert!(
                !value.is_null(),
                "{id}: required param `{name}` has no example in card"
            );
            part_spec.insert(name.into(), value);
        }
    }

    let part_text = fs::read_to_string(parts_dir.join(id).join("part.jsonc")).unwrap();
    let has_ground = orbe_scene::names_ground(&part_text);
    let mut parts = serde_json::Map::new();
    parts.insert("bb".into(), serde_json::json!({ "type": board }));
    parts.insert("dut".into(), Value::Object(part_spec));
    let mut layout = serde_json::Map::new();
    layout.insert("bb".into(), serde_json::json!({ "at": [0, 0, 0] }));
    layout.insert("dut".into(), layout_entry);
    let mut scene = serde_json::Map::new();
    scene.insert("format".into(), serde_json::json!(1));
    if !has_ground {
        parts.insert(
            "ref_gnd".into(),
            serde_json::json!({ "type": "resistor-axial", "resistance": "10k" }),
        );
        layout.insert("ref_gnd".into(), serde_json::json!({ "at": [200, 0, 0] }));
        scene.insert("ground".into(), serde_json::json!("ref_gnd.a"));
    }
    scene.insert("parts".into(), Value::Object(parts));
    scene.insert("layout".into(), Value::Object(layout));

    let scene_path = project.join("scene.jsonc");
    fs::write(&scene_path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();

    let misplaced = |code: &str| {
        matches!(
            code,
            "scene.unplaced" | "scene.shorted" | "scene.covered_hole" | "scene.overlap"
        )
    };
    // `orbe lint` calls `lint_unbuilt`, which is `lint` on a scene whose firmware is built.
    let warnings = orbe_scene::as_command(|| orbe_scene::lint(&Files::disk(), &scene_path))
        .map_err(|errors| format!("{id}: failed to load ({line})\n  {errors:#?}"))?;
    let bad: Vec<_> = (warnings.iter())
        .filter(|d| misplaced(d.code.as_str()))
        .collect();
    if !bad.is_empty() {
        return Err(format!("{id}: lint warnings ({line})\n  {bad:#?}"));
    }
    if !PRINTED.contains(&id) {
        return Ok(());
    }

    let output = Command::new(env!("CARGO_BIN_EXE_orbe"))
        .args(["lint", "scene.jsonc", "--json"])
        .current_dir(project)
        .output()
        .unwrap();
    let lint_out = String::from_utf8(output.stdout).unwrap();
    let lint_err = String::from_utf8(output.stderr).unwrap();
    let envelope: Value = serde_json::from_str(&lint_out)
        .unwrap_or_else(|e| panic!("{id}: bad lint json ({e}): {lint_out}{lint_err}"));
    if envelope["ok"] != true {
        return Err(format!(
            "{id}: `orbe lint` failed to load ({line})\n  {lint_out}"
        ));
    }
    let printed = envelope["data"]["diagnostics"].as_array().unwrap();
    if (printed.iter()).any(|d| misplaced(d["code"].as_str().unwrap())) {
        return Err(format!("{id}: `orbe lint` warnings ({line})\n  {lint_out}"));
    }
    Ok(())
}

/// Part `id` of the catalog as the breadboard line reads one: its `part.jsonc` and anchors.
fn plug(parts_dir: &std::path::Path, id: &str) -> Option<PlugPart> {
    let read = |name: &str| {
        let text = fs::read_to_string(parts_dir.join(id).join(name)).ok()?;
        jsonc_parser::parse_to_serde_value::<Value>(&text, &Default::default()).ok()
    };
    let anchors = read(&format!("{id}.anchors.json"))
        .and_then(|value| value["anchors"].as_array().cloned())
        .unwrap_or_default();
    Some(PlugPart {
        value: read("part.jsonc")?,
        anchors,
    })
}

/// The parts whose line is also read from what `orbe part` prints, and whose scene `orbe lint`
/// also lints.
const PRINTED: [&str; 3] = [
    "esp32s3-devkitc-1",
    "tactile-switch-6mm",
    "neopixel-stick-8",
];

/// Every catalog part whose card prints a breadboard seating line seats as printed on a
/// breadboard-830 (or the board the card names) with no layout error and no placement warning.
/// The line and the lint are read in process, since a process for each of the catalog's parts
/// costs far more than the check. The commands run on [`PRINTED`].
#[test]
fn every_part_card_breadboard_line_seats_as_printed() {
    let repo = common::repo();
    let parts_dir = repo.join("parts");
    let mut ids: Vec<String> = fs::read_dir(&parts_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|id| parts_dir.join(id).join("part.jsonc").is_file())
        .collect();
    ids.sort();

    let devkitc_build = repo.join("blocks/devkitc-button-led/build");
    // Each thread lints in its own project.
    let new_project = || {
        let project = common::project("nano-button");
        fs::copy(
            devkitc_build.join("button.ino.bin"),
            project.path().join("build/button.ino.bin"),
        )
        .unwrap();
        fs::copy(
            devkitc_build.join("button.ino.partitions.bin"),
            project.path().join("build/button.ino.partitions.bin"),
        )
        .unwrap();
        common::copy_dir(
            &repo.join("blocks/esp32-button-led/build"),
            &project.path().join("build/esp32"),
        );
        project
    };

    // Each part's line, when its card prints one, and what failed for it.
    let seated = common::in_parallel_with(&ids, new_project, |project, id| {
        let line = breadboard_line(id, &|id| plug(&parts_dir, id))
            .unwrap_or_else(|| panic!("{id} has no breadboard line"));
        if PRINTED.contains(&id.as_str()) {
            let (code, stdout, stderr) = orbe(&["part", id]);
            assert_eq!(code, 0, "{id}: {stderr}");
            assert!(stdout.lines().any(|l| l == line), "{id}: {line}\n{stdout}");
        }
        if !line.starts_with("plugs into a breadboard:") {
            return None;
        }
        Some(seats_as_printed(&parts_dir, project.path(), id, &line).err())
    });
    let mut checked = Vec::new();
    let mut failures = Vec::new();
    for (id, seated) in ids.iter().zip(seated) {
        let Some(failure) = seated else {
            continue;
        };
        checked.push(id.as_str());
        failures.extend(failure);
    }

    assert!(
        PRINTED.iter().all(|id| checked.contains(id)),
        "checked parts: {checked:?}"
    );
    assert!(
        failures.is_empty(),
        "{} part card(s) failed to seat as printed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The rows `orbe search` lists as parts for the words of `query`, best first.
fn search_parts(query: &str) -> Vec<Value> {
    let mut args = vec!["search"];
    args.extend(query.split_whitespace());
    args.push("--json");
    let (code, stdout, stderr) = orbe(&args);
    assert_eq!(code, 0, "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    envelope["data"]["parts"].as_array().unwrap().clone()
}

fn ids(rows: &[Value]) -> Vec<&str> {
    rows.iter().map(|row| row["id"].as_str().unwrap()).collect()
}

fn title_word(title: &str, word: &str) -> bool {
    title
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|have| have.eq_ignore_ascii_case(word))
}

/// The ids the hint of `orbe part <id>` names for an unknown id, in its order.
fn near_ids(id: &str) -> Vec<String> {
    let (code, stdout, stderr) = orbe(&["part", id, "--json"]);
    assert_eq!(code, 1, "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(envelope["error"]["code"], "unknown_part", "{stdout}");
    envelope["error"]["hint"]
        .as_str()
        .unwrap()
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// Search lists an exact id first, then parts with every word as a whole word of the id, the
/// title or a tag, then the rest, each group by id. Unlisted parts are left out.
#[test]
fn search_ranks_an_exact_id_then_whole_words_then_the_rest() {
    let led = search_parts("led");
    let mut saw_rest = false;
    let mut title_hits = Vec::new();
    for row in &led {
        let id = row["id"].as_str().unwrap();
        if title_word(row["title"].as_str().unwrap(), "led") {
            assert!(!saw_rest, "{id}");
            title_hits.push(id);
        } else {
            saw_rest = true;
        }
    }
    assert_eq!(
        title_hits,
        [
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
            "max7219-matrix-4in1",
            "max7219-matrix-8x8",
            "neopixel-ring-16",
            "neopixel-stick-8",
        ]
    );
    let names = ids(&led);
    let rest = &names[title_hits.len()..];
    assert!(rest.contains(&"display-7seg-ca"), "{rest:?}");
    assert!(rest.contains(&"esp32s3-devkitc-1"), "{rest:?}");
    assert!(rest.windows(2).all(|pair| pair[0] < pair[1]), "{rest:?}");

    assert_eq!(ids(&search_parts("led-5mm"))[0], "led-5mm");
    assert_eq!(ids(&search_parts("LED-5MM"))[0], "led-5mm");
    // The bare panel is hidden, since only a module places it.
    assert_eq!(
        ids(&search_parts("ssd1306 oled 128x64")),
        ["oled-ssd1306-128x64"]
    );
    assert_eq!(
        &ids(&search_parts("max7219 matrix 8x8"))[..2],
        ["max7219-matrix-8x8", "max7219-matrix-4in1"]
    );

    let resistors = search_parts("resistor");
    assert_eq!(
        &ids(&resistors)[..2],
        ["potentiometer-wh148", "resistor-axial"]
    );

    let switches = search_parts("switch");
    assert_eq!(
        &ids(&switches)[..8],
        [
            "joystick-ky023",
            "keypad-4x4",
            "ky-040",
            "nmos-irf520-to220",
            "nmos-irlz44n-to220",
            "npn-2n2222-to92",
            "pmos-irf9540n-to220",
            "pnp-2n3906-to92",
        ]
    );

    let boards = search_parts("board");
    let names = ids(&boards);
    assert_eq!(
        &names[..5],
        [
            "esp32-devkitc-v4",
            "esp32s3-devkitc-1",
            "jc3636k718",
            "nano-board",
            "uno-board"
        ]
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

/// A word that is only the start of a longer word, such as "shift" in "shifter", ranks after a
/// whole-word match even when its id comes first, as `ahct125-dip14`'s does.
#[test]
fn search_ranks_a_whole_word_before_a_longer_word_it_begins() {
    assert_eq!(
        &ids(&search_parts("shift"))[..3],
        ["hc595-dip16", "ahct125-dip14", "bss138-level-shifter"]
    );
    assert_eq!(
        &ids(&search_parts("pot"))[..2],
        ["potentiometer-wh148", "joystick-ky023"]
    );
}

/// An unknown id names the closest listed ids, the closest first, and at most 8. A word that
/// is no id's segment is unknown too.
#[test]
fn an_unknown_id_names_the_closest_ids_first() {
    assert_eq!(
        near_ids("LED-5MM").first().map(String::as_str),
        Some("led-5mm")
    );
    assert_eq!(
        near_ids("resistor-axil").first().map(String::as_str),
        Some("resistor-axial")
    );
    assert_eq!(
        near_ids("nano-led-fad").first().map(String::as_str),
        Some("nano-led-fade")
    );
    assert!(near_ids("not-a-part-zzzz").len() <= 8);
    let leds = near_ids("led-5mm-re");
    assert_eq!(leds.len(), 8, "{leds:?}");
    assert_eq!(leds[0], "led-5mm-green");

    let (code, stdout, stderr) = orbe(&["blocks", "--json"]);
    assert_eq!(code, 0, "{stderr}");
    let envelope: Value = serde_json::from_str(&stdout).unwrap();
    let blocks: Vec<String> = ids(envelope["data"]["blocks"].as_array().unwrap())
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(blocks, common::block_ids());
}

/// Each part's tags, maker, number and summary make it findable by the words a user types,
/// with or without a separator. A word a part does not have finds nothing, and a query never
/// matches across a space, so `nano` does not find `common anode`.
#[test]
fn catalog_tags_make_each_part_findable() {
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
        ("rgb led", "led-5mm-rgb-cc"),
        ("rgb led", "led-5mm-rgb-ca"),
        ("common anode", "led-5mm-rgb-ca"),
        ("common cathode", "led-5mm-rgb-cc"),
        ("neopixel ring", "neopixel-ring-16"),
        ("ws2812 ring", "neopixel-ring-16"),
        ("joystick", "joystick-ky023"),
        ("thumbstick", "joystick-ky023"),
        ("tmp36", "tmp36"),
        ("temperature", "tmp36"),
        ("thermometer", "tmp36"),
        ("sensor", "tmp36"),
        ("analog", "tmp36"),
        ("to-92", "tmp36"),
        ("through-hole", "tmp36"),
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
        ("altimeter", "gy-bmp280"),
        ("thermometer", "dht22"),
        ("thermometer", "gy-bmp280"),
        ("hygrometer", "dht22"),
        ("hygrometer", "gy-bme280"),
        ("bme280", "gy-bme280"),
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
        let hits = search_parts(query);
        assert!(
            ids(&hits).contains(&want),
            "query `{query}` missed `{want}` (got: {:?})",
            ids(&hits)
        );
    }
    for (query, never) in [
        ("bme280", "gy-bmp280"),
        ("bme280", "bmp280"),
        ("piezo", "buzzer-12mm"),
        ("nano", "display-7seg-ca"),
        ("nano", "led-5mm-rgb-ca"),
    ] {
        let hits = search_parts(query);
        assert!(
            !ids(&hits).contains(&never),
            "query `{query}` found `{never}`"
        );
    }
}
