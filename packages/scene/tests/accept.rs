//! `accept` names one warning code and one pin, part or quantity, with a reason. On a composite
//! part it names a child's pin. On a scene's part it is a build choice. A wildcard, a leaf part,
//! an unknown code, an orbe limit, an empty reason, a pin the part lacks and a bound the code
//! cannot take are refused.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use orbe_scene::{Diagnostic, Files, MapAccept};

fn findings(text: &str) -> Vec<Diagnostic> {
    let mut files = BTreeMap::new();
    files.insert("part.jsonc".to_string(), text.as_bytes().to_vec());
    orbe_scene::part_findings("sample", &files)
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog(root: &Path) -> Vec<(String, Vec<u8>)> {
    let mut parts = Vec::new();
    for entry in fs::read_dir(root.join("parts")).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path().join("part.jsonc");
        if !path.is_file() {
            continue;
        }
        let id = entry.file_name().into_string().unwrap();
        for file in fs::read_dir(entry.path()).unwrap() {
            let file = file.unwrap();
            if file.path().is_file() {
                let name = file.file_name().into_string().unwrap();
                parts.push((format!("{id}/{name}"), fs::read(file.path()).unwrap()));
            }
        }
    }
    parts
}

/// The LCD Block's scene with `accept` on its `lcd` part.
fn lcd_scene(accept: &str) -> Result<orbe_scene::Netlist, Vec<Diagnostic>> {
    let root = repo();
    let folder = root.join("blocks/nano-lcd-st7789");
    let scene = fs::read_to_string(folder.join("scene.jsonc")).unwrap();
    let scene = scene.replace(
        r#""lcd": { "type": "lcd-st7789-240x240" },"#,
        &format!(r#""lcd": {{ "type": "lcd-st7789-240x240", "accept": {accept} }},"#),
    );
    assert!(
        scene.contains("accept"),
        "the scene names its lcd as it did"
    );
    let files = Files::memory([
        ("block.jsonc", fs::read(folder.join("block.jsonc")).unwrap()),
        ("scene.jsonc", scene.into_bytes()),
    ])
    .with_catalog(catalog(&root));
    // The image is not part of the memory Block, so only findings other than missing firmware
    // count.
    match orbe_scene::read_unbuilt(&files, Path::new("scene.jsonc")) {
        Ok(Ok(netlist)) => Ok(netlist),
        Ok(Err(unbuilt)) => Ok(unbuilt.netlist),
        Err(errors) => Err(errors),
    }
}

fn refused(accept: &str) -> Vec<String> {
    match lcd_scene(accept) {
        Ok(_) => panic!("{accept} was not refused"),
        Err(errors) => errors.iter().map(|e| e.message.clone()).collect(),
    }
}

#[test]
fn a_part_accept_rejects_wildcards_and_leaf_parts() {
    let composite = |code: &str, pin: &str| {
        format!(
            r#"{{
  "format": 7,
  "part": "board",
  "version": "0.1.0",
  "title": "Board",
  "summary": "Composite test part.",
  "tags": ["test"],
  "license": "MIT OR Apache-2.0",
  "docs": {{}},
  "real": {{ "generic": true, "maker": null, "number": null, "datasheet": "test" }},
  "pins": {{ "VCC": [1], "GND": [2] }},
  "accept": [
    {{ "warning": "{code}", "pin": "{pin}", "why": "By board design." }}
  ],
  "parts": {{ "r1": {{ "type": "resistor-axial", "resistance": "1k" }} }},
  "wires": [["VCC", "r1.a"], ["GND", "r1.b"]]
}}"#
        )
    };
    let wild_code = findings(&composite("rating.*", "r1.a"));
    assert!(
        wild_code
            .iter()
            .any(|d| d.message.contains("not a single warning code")),
        "{wild_code:#?}"
    );
    let wild_pin = findings(&composite("rating.supply_low", "r1.*"));
    assert!(
        wild_pin.iter().any(|d| d.message.contains("wildcard")),
        "{wild_pin:#?}"
    );
    let limit = findings(&composite("chip.unmodeled_register", "r1.a"));
    assert!(
        limit.iter().any(|d| d.message.contains("orbe limit")),
        "{limit:#?}"
    );

    let leaf = r#"{
  "format": 7,
  "part": "leaf",
  "version": "0.1.0",
  "title": "Leaf",
  "summary": "Leaf test part.",
  "tags": ["test"],
  "license": "MIT OR Apache-2.0",
  "docs": {},
  "real": { "generic": true, "maker": null, "number": null, "datasheet": "test" },
  "pins": { "a": [1], "b": [2] },
  "accept": [
    { "warning": "rating.supply_low", "pin": "u.VCC", "why": "Not allowed on a leaf." }
  ],
  "model": { "kind": "resistor", "resistance": { "value": 1000, "unit": "ohm", "source": "user" } }
}"#;
    let leaf_found = findings(leaf);
    assert!(
        leaf_found
            .iter()
            .any(|d| d.message.contains("composite part")),
        "{leaf_found:#?}"
    );
}

/// The DevKitC-1 accepts its own LED's supply minimum, resolved to the LED's engine pin.
#[test]
fn the_devkitc_board_accepts_its_own_led() {
    let scene = repo().join("blocks/devkitc-button-led/scene.jsonc");
    let netlist = orbe_scene::read(&Files::disk(), &scene).expect("the Block reads");
    let accepts: Vec<&MapAccept> = netlist.refs.accepts.iter().collect();
    assert_eq!(accepts.len(), 1, "{accepts:#?}");
    let accept = accepts[0];
    assert_eq!(accept.warning, "rating.supply_low");
    assert_eq!(accept.part.as_deref(), Some("esp32s3-devkitc-1"));
    assert_eq!(accept.name, "board.led.VDD");
    assert_eq!(
        accept.refs.iter().collect::<Vec<_>>(),
        ["#board__led.pin.VCC"],
        "the LED's VDD pin is its engine model's VCC"
    );
    assert!(accept.why.contains("SGM2212"), "{}", accept.why);
}

/// `esp32s3-devkitc-1` 0.3.4 as orbe 0.13.0 published it, which writes `accept` as
/// `accepted_warnings` with `code` for `warning`. A published card keeps its bytes.
fn published_devkitc() -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/published-0.13.0/esp32s3-devkitc-1/part.jsonc"),
    )
    .unwrap()
}

/// The `"uses": { ... }` of a part file's text.
fn uses_of(text: &str) -> &str {
    let start = text.find("\"uses\"").expect("the card has `uses`");
    let end = start + text[start..].find('}').expect("`uses` closes");
    &text[start..=end]
}

/// The repo's parts with the published DevKitC-1 card in place of its own. Its `uses` names
/// the repo's versions, since a child raised since then is not in the repo at its old version.
fn catalog_with_published_devkitc() -> Vec<(String, Vec<u8>)> {
    let mut parts = catalog(&repo());
    let card = parts
        .iter_mut()
        .find(|(path, _)| path == "esp32s3-devkitc-1/part.jsonc")
        .expect("the repo has the DevKitC-1");
    let now = String::from_utf8(card.1.clone()).unwrap();
    let published = String::from_utf8(published_devkitc()).unwrap();
    card.1 = published
        .replacen(uses_of(&published), uses_of(&now), 1)
        .into_bytes();
    parts
}

/// The DevKitC-1 card 0.13.0 published still reads, and its accept of its own LED applies as
/// it did then.
#[test]
fn the_published_devkitc_card_with_accepted_warnings_still_accepts_its_led() {
    let text = String::from_utf8(published_devkitc()).unwrap();
    assert!(
        text.contains(r#""accepted_warnings": ["#),
        "the fixture is the old card"
    );
    let mut folder = BTreeMap::new();
    folder.insert("part.jsonc".to_string(), text.into_bytes());
    let alone = orbe_scene::part_findings("esp32s3-devkitc-1", &folder);
    assert!(alone.is_empty(), "{alone:#?}");

    let block = repo().join("blocks/devkitc-button-led");
    let files = Files::memory([
        ("block.jsonc", fs::read(block.join("block.jsonc")).unwrap()),
        ("scene.jsonc", fs::read(block.join("scene.jsonc")).unwrap()),
    ])
    .with_catalog(catalog_with_published_devkitc());
    let netlist = match orbe_scene::read_unbuilt(&files, Path::new("scene.jsonc")) {
        Ok(Ok(netlist)) => netlist,
        Ok(Err(unbuilt)) => unbuilt.netlist,
        Err(errors) => panic!("the Block does not read: {errors:#?}"),
    };
    let accepts: Vec<&MapAccept> = netlist.refs.accepts.iter().collect();
    assert_eq!(accepts.len(), 1, "{accepts:#?}");
    let accept = accepts[0];
    assert_eq!(accept.warning, "rating.supply_low");
    assert_eq!(accept.part.as_deref(), Some("esp32s3-devkitc-1"));
    assert_eq!(accept.name, "board.led.VDD");
    assert_eq!(
        accept.refs.iter().collect::<Vec<_>>(),
        ["#board__led.pin.VCC"]
    );
    assert!(accept.why.contains("SGM2212"), "{}", accept.why);

    let mut folders: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for (path, bytes) in catalog_with_published_devkitc() {
        let (id, name) = path.split_once('/').unwrap();
        folders
            .entry(id.to_string())
            .or_default()
            .insert(name.to_string(), bytes);
    }
    let cards = orbe_scene::cards(&folders).expect("the parts read as cards");
    let card = cards
        .iter()
        .find(|card| card.name == "esp32s3-devkitc-1")
        .unwrap();
    let json = serde_json::to_string(card).unwrap();
    assert!(
        json.contains("accepted rating.supply_low on led.VDD"),
        "the card shows the accept: {json}"
    );
}

/// The published DevKitC-1 card with its one `accepted_warnings` entry replaced by `entry`, and
/// the findings the reader gives it alone.
fn published_devkitc_with(entry: &str) -> Vec<Diagnostic> {
    let text = String::from_utf8(published_devkitc()).unwrap();
    let start = text.find(r#""accepted_warnings": ["#).unwrap();
    let end = start + text[start..].find("],").unwrap();
    let text = format!(
        "{}\"accepted_warnings\": [{entry}{}",
        &text[..start],
        &text[end..]
    );
    findings(&text)
}

/// The old key reads only in the shape 0.13.0 took. Any other is refused as a key the part does
/// not have, with the hint to write `accept`.
fn assert_old_key_refused(entry: &str) {
    let found = published_devkitc_with(entry);
    assert!(
        found
            .iter()
            .any(|d| d.message.contains("accepted_warnings") && d.hint.contains("accept")),
        "{entry} is not refused under the old key: {found:#?}"
    );
}

#[test]
fn the_old_accept_key_takes_its_published_shape() {
    let found = published_devkitc_with(
        r#"{ "code": "rating.supply_low", "pin": "led.VDD", "why": "The board's 3.3 V LDO." }"#,
    );
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_old_accept_key_refuses_warning_for_code() {
    assert_old_key_refused(
        r#"{ "warning": "rating.supply_low", "pin": "led.VDD", "why": "The board's 3.3 V LDO." }"#,
    );
}

#[test]
fn the_old_accept_key_refuses_up_to() {
    assert_old_key_refused(
        r#"{ "code": "rating.voltage", "pin": "led.VDD", "why": "The vendor rates it.", "up_to": "5V" }"#,
    );
}

#[test]
fn the_old_accept_key_refuses_both_code_and_warning() {
    assert_old_key_refused(
        r#"{ "code": "rating.supply_low", "warning": "rating.supply_low", "pin": "led.VDD", "why": "The board's 3.3 V LDO." }"#,
    );
}

#[test]
fn the_old_accept_key_refuses_an_entry_with_no_why() {
    assert_old_key_refused(r#"{ "code": "rating.supply_low", "pin": "led.VDD" }"#);
}

#[test]
fn the_old_accept_key_refuses_an_empty_list() {
    assert_old_key_refused("");
}

/// The repo writes `accept`: in parts, Blocks and their scenes, the registry and every test input.
/// Only a card a release already published keeps the old key.
#[test]
fn no_repo_file_writes_the_old_accept_key() {
    let root = repo().canonicalize().unwrap();
    let published = root.join("packages/scene/tests/fixtures/published-0.13.0");
    let mut files = Vec::new();
    json_files(&root, &published, &mut files);
    assert!(files.iter().any(|path| path.ends_with("registry.jsonc")));
    assert!(files.iter().any(|path| path.ends_with("scene.jsonc")));
    for path in files {
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("accepted_warnings"),
            "{} writes `accepted_warnings`; write `accept` with `warning`",
            path.strip_prefix(&root).unwrap().display()
        );
    }
}

/// Every `.json` and `.jsonc` file under `dir`, past build output, installed packages, hidden
/// folders and the published cards in `skip`.
fn json_files(dir: &Path, skip: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" && name != "node_modules" && path != skip
            {
                json_files(&path, skip, files);
            }
        } else if name.ends_with(".json") || name.ends_with(".jsonc") {
            files.push(path);
        }
    }
}

/// A scene's part accepts a warning on one of its pins, a child part or a quantity, with an
/// optional bound.
#[test]
fn a_scene_part_accepts_a_pin_a_part_or_a_quantity() {
    let netlist = lcd_scene(
        r#"[
          { "warning": "rating.voltage", "pin": "VCC", "why": "The vendor rates it at 5 V.", "up_to": "5.25V" },
          { "warning": "rating.current", "pin": "backlight.i", "why": "The vendor's backlight resistor." }
        ]"#,
    )
    .unwrap_or_else(|errors| panic!("{errors:#?}"));
    let accepts = &netlist.refs.accepts;
    assert_eq!(accepts.len(), 2, "{accepts:#?}");
    assert_eq!(accepts[0].part, None);
    assert_eq!(accepts[0].name, "lcd.VCC");
    assert!(!accepts[0].refs.is_empty(), "{accepts:#?}");
    assert_eq!(accepts[0].up_to, Some((5.25, "5.25V".to_string())));
    assert_eq!(accepts[1].name, "lcd.backlight.i");
    assert_eq!(
        accepts[1].refs.iter().collect::<Vec<_>>(),
        ["#lcd__backlight.i"]
    );
}

#[test]
fn a_scene_accept_is_refused_when_it_names_nothing_it_can_accept() {
    let messages = refused(r#"[{ "warning": "rating.voltag", "pin": "VCC", "why": "x" }]"#);
    assert!(
        messages
            .iter()
            .any(|m| m.contains("`rating.voltag` is not a warning code")),
        "{messages:#?}"
    );
    let messages =
        refused(r#"[{ "warning": "chip.unsupported_setting", "pin": "VCC", "why": "x" }]"#);
    assert!(
        messages.iter().any(|m| m.contains("orbe limit")),
        "{messages:#?}"
    );
    let messages = refused(r#"[{ "warning": "rating.voltage", "pin": "VCC", "why": " " }]"#);
    assert!(
        messages.iter().any(|m| m.contains("`why` is empty")),
        "{messages:#?}"
    );
    let messages = refused(r#"[{ "warning": "rating.voltage", "pin": "VEE", "why": "x" }]"#);
    assert!(
        messages.iter().any(|m| m.contains("has no pin `VEE`")),
        "{messages:#?}"
    );
    let messages =
        refused(r#"[{ "warning": "rating.supply_low", "pin": "VCC", "why": "x", "up_to": "3V" }]"#);
    assert!(
        messages.iter().any(|m| m.contains("takes no `up_to`")),
        "{messages:#?}"
    );
    let messages =
        refused(r#"[{ "warning": "rating.voltage", "pin": "VCC", "why": "x", "up_to": "5A" }]"#);
    assert!(
        messages.iter().any(|m| m.contains("not a positive amount")),
        "{messages:#?}"
    );
    let messages = refused(r#"[{ "warning": "rating.voltage", "pin": "VCC" }]"#);
    assert!(
        messages.iter().any(|m| m.contains("has no `why`")),
        "{messages:#?}"
    );
}

#[path = "common/mod.rs"]
mod common;

/// A Nano with a USB cable and a 7 V barrel jack, with `extra` parts, the jack's center on
/// `feed`, `accept` on the Nano and `wires` added.
fn nano_scene(feed: &str, accept: &str, extra: &str, wires: &str) -> tempfile::TempDir {
    let dir = common::project("nano-button");
    let accept = match accept {
        "" => String::new(),
        entries => format!(r#", "accept": {entries}"#),
    };
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex"{accept} }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "jack": {{ "type": "barrel-jack-dc21", "voltage": 7 }},
    {extra}
  }},
  "layout": {{ "nano": {{ "at": [0, 0, 0] }}, "usb": {{ "mate": "nano.usb" }} }},
  "wires": [["jack.center", "{feed}"], ["jack.sleeve", "nano.GND"]{wires}]
}}"#
        ),
    )
    .unwrap();
    dir
}

fn read_in(dir: &tempfile::TempDir) -> Result<orbe_scene::Netlist, Vec<Diagnostic>> {
    orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc"))
}

fn refs_of(dir: &tempfile::TempDir) -> Vec<String> {
    let netlist = read_in(dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    assert_eq!(netlist.refs.accepts.len(), 1, "{:#?}", netlist.refs.accepts);
    netlist.refs.accepts[0].refs.iter().cloned().collect()
}

fn refused_in(dir: &tempfile::TempDir) -> Vec<String> {
    match read_in(dir) {
        Ok(netlist) => panic!("the accept was not refused: {:#?}", netlist.refs.accepts),
        Err(errors) => errors.iter().map(|e| e.message.clone()).collect(),
    }
}

/// An entry on a child's pin covers that child's engine pins alone, never another chip the
/// board joins to the same rail.
#[test]
fn a_pin_accept_inside_a_board_covers_that_child_alone() {
    let dir = nano_scene(
        "nano.5V",
        r#"[{ "warning": "rating.voltage", "pin": "usb_serial.VCC", "why": "Only the CH340G." }]"#,
        "",
        "",
    );
    let refs = refs_of(&dir);
    assert!(!refs.is_empty());
    assert!(
        refs.iter().all(|r| r.starts_with("#nano__usb_serial")),
        "{refs:#?}"
    );
}

/// An entry on a board pin covers the engine pins the board joins to it, never a pin the
/// scene wires to it.
#[test]
fn a_pin_accept_never_reaches_a_pin_the_scene_wires_to_it() {
    let dir = nano_scene(
        "nano.D2",
        r#"[{ "warning": "rating.voltage", "pin": "D2", "why": "Only D2." }]"#,
        "",
        r#", ["nano.D2", "nano.D3"]"#,
    );
    assert_eq!(refs_of(&dir), ["#nano__mcu.pin.PD2"]);
}

/// A quantity a rating watches is named after its part, or after the entry of its model that
/// rates it. One nothing rates is refused, since no warning can ever be about it.
#[test]
fn a_quantity_accept_names_what_a_rating_watches() {
    let dir = nano_scene(
        "nano.VIN",
        r#"[{ "warning": "rating.current", "pin": "regulator.iout", "why": "x" }]"#,
        "",
        "",
    );
    assert_eq!(refs_of(&dir), ["#nano__regulator.iout"]);
    for pin in ["usb_serial.rail.iout", "usb_serial.iout"] {
        let dir = nano_scene(
            "nano.VIN",
            &format!(r#"[{{ "warning": "rating.current", "pin": "{pin}", "why": "x" }}]"#),
            "",
            "",
        );
        let messages = refused_in(&dir);
        assert!(
            messages
                .iter()
                .any(|m| m.contains("nothing in it rates `iout`")),
            "{pin}: {messages:#?}"
        );
    }
}

/// A quantity several entries of a model rate, such as each channel's `i` of an RGB LED, is
/// named by its entry. The quantity alone is refused, so one channel's accept never covers
/// another's.
#[test]
fn a_quantity_several_entries_rate_is_named_by_its_entry() {
    let rgb = |pin: &str| {
        format!(
            r#""rgb": {{ "type": "led-5mm-rgb-cc", "accept": [{{ "warning": "rating.current", "pin": "{pin}", "why": "x" }}] }},"#
        )
    };
    let dir = nano_scene("nano.VIN", "", &rgb("red.i"), "");
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let refs: Vec<&String> = netlist.refs.accepts[0].refs.iter().collect();
    assert_eq!(refs, ["#rgb__red.i"]);
    let dir = nano_scene("nano.VIN", "", &rgb("i"), "");
    let messages = refused_in(&dir);
    assert!(
        messages
            .iter()
            .any(|m| m.contains("`i`, which 3 entries of `rgb`'s model rate")),
        "{messages:#?}"
    );
    let Err(errors) = read_in(&dir) else {
        panic!("a bare `i` was not refused");
    };
    assert!(
        errors.iter().any(|e| e.hint.contains("`red.i`")),
        "{errors:#?}"
    );
}

/// `rating.current` and `rating.voltage` are about a chip's pin or a two-terminal part's
/// quantity, so an entry names either: a 20 ohm load on D13 warns on the chip's pin, and an
/// LED held at -7 V warns on its `v`.
#[test]
fn a_rating_is_named_by_the_pin_or_the_quantity_it_warns_on() {
    let dir = nano_scene(
        "nano.VIN",
        r#"[{ "warning": "rating.current", "pin": "D13", "why": "x" }]"#,
        "",
        "",
    );
    // The board's own LED resistor sits on D13 too.
    assert_eq!(refs_of(&dir), ["#nano__mcu.pin.PB5", "#nano__r_l.pin.a"]);
    let dir = nano_scene(
        "nano.VIN",
        "",
        r#""led2": { "type": "led-5mm", "accept": [{ "warning": "rating.voltage", "pin": "v", "why": "x" }] },"#,
        "",
    );
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let refs: Vec<&String> = netlist.refs.accepts[0].refs.iter().collect();
    assert_eq!(refs, ["#led2.v"]);
}

/// `net.floating` names the pin's net, and a part's warning names the part behind a pin of
/// a leaf part.
#[test]
fn a_net_or_a_leaf_part_is_named_by_its_pin() {
    let dir = nano_scene(
        "nano.VIN",
        "",
        r#""r_float": { "type": "resistor-axial", "resistance": "10k", "accept": [{ "warning": "net.floating", "pin": "a", "why": "x" }] },"#,
        "",
    );
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let refs: Vec<&String> = netlist.refs.accepts[0].refs.iter().collect();
    assert_eq!(refs.len(), 1, "{refs:#?}");
    assert!(refs[0].starts_with("#net."), "{refs:#?}");

    let dir = nano_scene(
        "nano.VIN",
        "",
        r#""u1": { "type": "atmega328p-dip28", "firmware": "build/button.ino.hex", "accept": [{ "warning": "scene.no_supply", "pin": "VCC", "why": "x" }] },"#,
        "",
    );
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let refs: Vec<&String> = netlist.refs.accepts[0].refs.iter().collect();
    assert_eq!(refs, ["#u1"]);
    let warning = netlist
        .warnings
        .iter()
        .find(|w| w.code.as_str() == "scene.no_supply")
        .expect("u1 has no supply");
    assert!(netlist.accept_of(warning).is_some(), "{warning:#?}");
}

/// A warning and a name it can never be about are refused, as is a code that refuses the
/// netlist before a run.
#[test]
fn an_accept_that_can_never_match_is_refused() {
    let cases = [
        (
            r#"{ "warning": "rating.voltage", "pin": "usb_serial", "why": "x" }"#,
            "is about a pin",
        ),
        (
            r#"{ "warning": "rating.power", "pin": "5V", "why": "x" }"#,
            "is about a quantity",
        ),
        (
            r#"{ "warning": "rating.current", "pin": "usb_serial", "why": "x" }"#,
            "is about a pin or a quantity",
        ),
        (
            r#"{ "warning": "chip.protocol", "rule": "bit", "pin": "usb_serial.iout", "why": "x" }"#,
            "no pin `iout`",
        ),
        (
            r#"{ "warning": "net.short", "pin": "5V", "why": "x" }"#,
            "not a warning a run raises",
        ),
    ];
    for (entry, says) in cases {
        let dir = nano_scene("nano.VIN", &format!("[{entry}]"), "", "");
        let messages = refused_in(&dir);
        assert!(
            messages.iter().any(|m| m.contains(says)),
            "{entry}: {messages:#?}"
        );
    }
}

/// A Nano on a breadboard with a 3-pin header plugged in along one strip, `accept` on the
/// header, and the strip wired to ground.
fn header_on_one_strip(accept: &str) -> tempfile::TempDir {
    let dir = common::project("nano-button");
    let accept = match accept {
        "" => String::new(),
        entries => format!(r#", "accept": {entries}"#),
    };
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            r#"{{
  "format": 4,
  "parts": {{
    "bb": {{ "type": "breadboard-400" }},
    "nano": {{ "type": "nano-board", "firmware": "build/button.ino.hex" }},
    "usb": {{ "type": "usb-cable-mini-b" }},
    "hdr": {{ "type": "pin-header-1x3"{accept} }}
  }},
  "layout": {{
    "bb": {{ "at": [0, 0, 0] }},
    "nano": {{ "on": {{ "D13": "bb.d1" }} }},
    "usb": {{ "mate": "nano.usb" }},
    "hdr": {{ "on": {{ "1": "bb.a18" }}, "rotate": [0, 0, 90] }}
  }},
  "nets": {{ "GND": "nano.GND" }},
  "wires": [["bb.a14", "bb.X14"], ["bb.d18", "bb.X17"]]
}}"#
        ),
    )
    .unwrap();
    dir
}

/// `scene.shorted` on a part with nothing simulated inside, such as a pin header along one
/// strip, is about the part itself, so an entry on one of its pins covers it.
#[test]
fn a_shorted_part_with_nothing_simulated_is_named_by_itself() {
    let dir = header_on_one_strip("");
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let shorted = netlist
        .warnings
        .iter()
        .find(|w| w.code.as_str() == "scene.shorted")
        .expect("the strip shorts the header");
    assert_eq!(shorted.refs, ["#hdr"]);

    let dir = header_on_one_strip(
        r#"[{ "warning": "scene.shorted", "pin": "1", "why": "It only joins wires." }]"#,
    );
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let refs: Vec<&String> = netlist.refs.accepts[0].refs.iter().collect();
    assert_eq!(refs, ["#hdr"]);
    let shorted = netlist
        .warnings
        .iter()
        .find(|w| w.code.as_str() == "scene.shorted")
        .expect("the strip shorts the header");
    assert!(netlist.accept_of(shorted).is_some(), "{shorted:#?}");
}

/// A code that checks several rules is accepted one rule at a time, so an entry with no rule is
/// refused with the entry to write, and an accept never covers a rule it does not name.
#[test]
fn an_accept_of_a_code_with_rules_names_its_rule() {
    let bmp = |entry: &str| {
        let part = format!(r#""mod": {{ "type": "gy-bmp280", "accept": [{entry}] }},"#);
        nano_scene("nano.VIN", "", &part, "")
    };
    let dir = bmp(r#"{ "warning": "chip.protocol", "pin": "u", "why": "Sent late." }"#);
    let Err(errors) = read_in(&dir) else {
        panic!("an entry with no rule was not refused");
    };
    assert!(
        errors.iter().any(|e| {
            e.message == "`chip.protocol` checks several rules, and this entry names none"
                && e.hint.starts_with(
                    r#"write { "warning": "chip.protocol", "rule": "<rule>", "pin": "u", "why": "Sent late." }, with the rule the warning's message names, one of "#,
                )
                && e.hint.contains("config_in_normal")
        }),
        "{errors:#?}"
    );
    for (entry, says) in [
        (
            r#"{ "warning": "chip.protocol", "rule": "config_in_norm", "pin": "u", "why": "x" }"#,
            "`config_in_norm` is not a rule of `chip.protocol`",
        ),
        (
            r#"{ "warning": "rating.voltage", "rule": "bit", "pin": "VCC", "why": "x" }"#,
            "`rating.voltage` checks one thing, so it takes no `rule`",
        ),
        (
            r#"{ "warning": "chip.unmodeled_feature", "pin": "u", "why": "x" }"#,
            "is an orbe limit, which nothing can accept",
        ),
    ] {
        let messages = refused_in(&bmp(entry));
        assert!(
            messages.iter().any(|m| m.contains(says)),
            "{entry}: {messages:#?}"
        );
    }
    let dir = bmp(
        r#"{ "warning": "chip.protocol", "rule": "config_in_normal", "pin": "u", "why": "x" }"#,
    );
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    assert_eq!(
        netlist.refs.accepts[0].rule.as_deref(),
        Some("config_in_normal")
    );
}

/// Each part with no model is its own `scene.no_model` warning, about that part, so the
/// verdict keeps one entry for each.
#[test]
fn each_part_with_no_model_is_its_own_warning() {
    let dir = common::project("nano-button");
    let header = fs::read_to_string(repo().join("parts/pin-header-1x3/part.jsonc")).unwrap();
    for id in ["w1", "w2"] {
        let part = header
            .replace("\"pin-header-1x3\"", &format!("\"{id}\""))
            .replace("  \"joins_only\": true,\n", "");
        assert!(!part.contains("joins_only"));
        fs::create_dir_all(dir.path().join(id)).unwrap();
        fs::write(dir.path().join(id).join("part.jsonc"), part).unwrap();
    }
    fs::write(
        dir.path().join("scene.jsonc"),
        r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/button.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "p1": { "type": "./w1" },
    "p2": { "type": "./w2" }
  },
  "layout": { "nano": { "at": [0, 0, 0] }, "usb": { "mate": "nano.usb" } },
  "wires": [["p1.1", "nano.D3"], ["p2.1", "nano.D4"]]
}"#,
    )
    .unwrap();
    let netlist = read_in(&dir).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let refs: Vec<&Vec<String>> = netlist
        .warnings
        .iter()
        .filter(|w| w.code.as_str() == "scene.no_model")
        .map(|w| &w.refs)
        .collect();
    assert_eq!(refs, [&vec!["#p1".to_string()], &vec!["#p2".to_string()]]);
}
