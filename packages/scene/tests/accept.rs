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
