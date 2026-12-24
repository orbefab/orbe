//! The fixture scenes read into the netlists investigation 4 measured.

mod common;

use std::fs;

use common::project;
use orbe_scene::Files;
use serde_json::Value;

fn read(scene: &str) -> (orbe_scene::Netlist, Value) {
    let project = project("nano-button");
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join(scene))
        .unwrap_or_else(|d| panic!("{scene} did not read: {d:#?}"));
    let json: Value = serde_json::from_str(&netlist.json).unwrap();
    (netlist, json)
}

#[test]
fn first_target_has_23_parts_and_36_nets() {
    let (netlist, json) = read("scene.jsonc");
    assert_eq!(netlist.parts, 23);
    assert_eq!(netlist.ground, "GND");
    let mut nets = netlist.nets.clone();
    nets.sort();
    let mut expected: Vec<String> = [
        "GND",
        "led1__anode",
        "nano__3V3",
        "nano__5V",
        "nano__AREF",
        "nano__VIN",
        "nano__RESET",
        "nano__diode__anode",
        "nano__led_l__anode",
        "nano__led_pwr__anode",
        "nano__mcu__PB6",
        "nano__mcu__PB7",
        "nano__r_txd__a",
        "nano__usb_serial__DTR",
    ]
    .into_iter()
    .map(str::to_string)
    .chain((0..=7).map(|i| format!("nano__A{i}")))
    .chain((0..=13).map(|i| format!("nano__D{i}")))
    .collect();
    expected.sort();
    assert_eq!(nets, expected);
    assert_eq!(json["nets"][0], "GND", "ground is the first net");
    let names: Vec<&str> = json["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    for name in [
        "btn1",
        "r1",
        "r2",
        "led1",
        "nano__mcu",
        "usb__host",
        "nano__usb_serial__host_tx",
        "nano__usb_serial__host_dtr",
        "nano__usb_serial__supply",
        "nano__usb_serial__core",
        "nano__diode",
        "nano__resonator__load_in",
    ] {
        assert!(names.contains(&name), "no engine part {name}: {names:?}");
    }
    let mcu = json["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "nano__mcu")
        .unwrap();
    assert_eq!(mcu["pins"]["PB5"], "nano__D13");
    assert_eq!(mcu["pins"]["GND_8"], "GND");
    assert_eq!(
        mcu["firmware"].as_str().unwrap(),
        fs::read_to_string(common::firmware()).unwrap()
    );
}

#[test]
fn scene_params_are_user_values_and_defaults_fill_the_rest() {
    let (_, json) = read("scene.jsonc");
    let part = |name: &str| {
        json["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(
        part("r1")["resistance"],
        serde_json::json!({ "value": 220, "unit": "ohm" })
    );
    assert_eq!(part("r2")["resistance"]["value"], 10_000.0);
    assert_eq!(part("led1")["saturation_current"]["value"], 6.711e-10);
    assert_eq!(
        part("btn1")["bounce"],
        serde_json::json!({
            "window": { "value": 5_000_000_000u64, "unit": "ps" },
            "max_bounces": { "value": 2, "unit": "1" }
        }),
        "a switch bounces for its card's time"
    );
    assert!(
        json["parts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["name"] != "nano__c_reset"),
        "c_reset is not simulated"
    );
    assert_eq!(
        part("nano__r_l")["resistance"],
        serde_json::json!({ "value": 1000, "unit": "ohm" }),
        "a part file's value reaches the netlist without its source"
    );
}

#[test]
fn two_buttons_ground_is_gnd() {
    let (netlist, json) = read("two-buttons.jsonc");
    assert_eq!(netlist.parts, 23);
    assert_eq!(netlist.nets.len(), 35);
    assert_eq!(netlist.ground, "GND");
    for net in ["btn1__out", "btn1__vcc", "btn2__out"] {
        assert!(netlist.nets.contains(&net.to_string()), "no net {net}");
    }
    let part = |name: &str| {
        json["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(
        part("btn1__r")["resistance"]["value"],
        10_000.0,
        "the part's default passes through"
    );
    assert_eq!(
        part("btn2__r")["resistance"]["value"],
        4_700.0,
        "the scene's value passes through"
    );
}

#[test]
fn two_buttons_with_nets_names_ground_gnd() {
    let (netlist, _) = read("two-buttons-nets.jsonc");
    assert_eq!(netlist.nets.len(), 35);
    assert_eq!(netlist.ground, "GND");
    for net in ["VCC", "btn1__out", "btn2__out"] {
        assert!(netlist.nets.contains(&net.to_string()), "no net {net}");
    }
}

/// An edit to a copied part is the project's. Check reports nothing about it, and the
/// netlist uses the edited value.
#[test]
fn an_edited_copy_checks_and_the_run_uses_it() {
    let project = project("nano-button");
    edit_led_resistance(project.path());
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
        .expect("an edited copy checks");
    let led = engine_part(&netlist, "led1");
    assert_eq!(led["series_resistance"]["value"].as_f64(), Some(1000.0));
}

#[test]
fn a_bounce_window_fills_the_switch_with_its_default_count() {
    let project = project("nano-button");
    let scene = project.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        text.replacen(
            "{ \"type\": \"tactile-switch-6mm\" }",
            "{ \"type\": \"tactile-switch-6mm\", \"bounce\": \"1ms\" }",
            1,
        ),
    )
    .unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &scene).unwrap();
    let json: Value = serde_json::from_str(&netlist.json).unwrap();
    let btn1 = json["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "btn1")
        .unwrap();
    assert_eq!(
        btn1["bounce"]["window"],
        serde_json::json!({ "value": 1_000_000_000u64, "unit": "ps" })
    );
    assert_eq!(btn1["bounce"]["max_bounces"]["value"], 2);
}

fn scene_errors(root: &std::path::Path) -> Vec<orbe_scene::Diagnostic> {
    orbe_scene::read(&Files::disk(), &root.join("scene.jsonc"))
        .err()
        .unwrap_or_else(|| panic!("scene read with no findings"))
}
fn edit_led_resistance(root: &std::path::Path) {
    let file = root.join("parts/led-5mm/part.jsonc");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(
        &file,
        text.replacen("\"value\": 2.115", "\"value\": 1000", 1),
    )
    .unwrap();
}
#[test]
fn a_passed_through_bounce_default_matches_setting_it() {
    let direct = project("nano-button");
    let scene = direct.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        text.replacen(
            "{ \"type\": \"tactile-switch-6mm\" }",
            "{ \"type\": \"tactile-switch-6mm\", \"bounce\": \"1ms\" }",
            1,
        ),
    )
    .unwrap();
    let direct = orbe_scene::read(&Files::disk(), &scene).unwrap();

    let via = project("nano-button");
    fs::write(
        via.path().join("parts/bouncy.jsonc"),
        "{\n  \"format\": 1,\n  \"params\": { \"bounce\": { \"default\": \"1ms\" } },\n  \"parts\": { \"sw\": { \"type\": \"tactile-switch-6mm\", \"bounce\": { \"param\": \"bounce\" } } },\n  \"pins\": { \"a\": \"sw.a\", \"b\": \"sw.b\" }\n}\n",
    )
    .unwrap();
    let scene = via.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        text.replacen(
            "{ \"type\": \"tactile-switch-6mm\" }",
            "{ \"type\": \"./parts/bouncy.jsonc\" }",
            1,
        ),
    )
    .unwrap();
    let via = orbe_scene::read(&Files::disk(), &scene).unwrap_or_else(|d| panic!("{d:#?}"));
    let bounce = |json: &str| {
        let value: Value = serde_json::from_str(json).unwrap();
        value["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "btn1" || p["name"] == "btn1__sw")
            .unwrap()["bounce"]
            .clone()
    };
    assert_eq!(bounce(&direct.json), bounce(&via.json));
}

#[test]
fn max_bounces_without_bounce_is_a_finding() {
    let project = project("nano-button");
    let scene = project.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        text.replacen(
            "{ \"type\": \"tactile-switch-6mm\" }",
            "{ \"type\": \"tactile-switch-6mm\", \"bounce\": null, \"max_bounces\": 4 }",
            1,
        ),
    )
    .unwrap();
    let found = scene_errors(project.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, orbe_scene::Code::Param);
    assert_eq!(found[0].file, "scene.jsonc");
    assert_eq!((found[0].line, found[0].column), (7, 76));
    assert_eq!(
        found[0].message,
        "`btn1.max_bounces` has no effect while `btn1.bounce` is null, which turns `bounce` off"
    );
    assert!(found[0].hint.contains("`btn1.bounce`"), "{}", found[0].hint);
}

/// `"bounce": null` turns a switch's bounce off, on the switch and through a part that passes
/// its own `bounce` on.
#[test]
fn a_null_bounce_turns_a_bouncing_switch_off() {
    let direct = with_scene(
        BTN1,
        "{ \"type\": \"tactile-switch-6mm\", \"bounce\": null }",
    );
    let netlist = orbe_scene::read(&Files::disk(), &direct.path().join("scene.jsonc"))
        .unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(engine_part(&netlist, "btn1")["bounce"], Value::Null);

    for (set, window) in [
        ("", Some(1_000_000_000)),
        (", \"bounce\": null", None),
        (", \"bounce\": \"3ms\"", Some(3_000_000_000u64)),
    ] {
        let via = with_scene(
            BTN1,
            &format!("{{ \"type\": \"./parts/bouncy.jsonc\"{set} }}"),
        );
        fs::write(
            via.path().join("parts/bouncy.jsonc"),
            "{\n  \"format\": 1,\n  \"params\": { \"bounce\": { \"default\": \"1ms\" } },\n  \"parts\": { \"sw\": { \"type\": \"tactile-switch-6mm\", \"bounce\": { \"param\": \"bounce\" } } },\n  \"pins\": { \"a\": \"sw.a\", \"b\": \"sw.b\" }\n}\n",
        )
        .unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &via.path().join("scene.jsonc"))
            .unwrap_or_else(|d| panic!("{set}: {d:#?}"));
        let bounce = &engine_part(&netlist, "btn1__sw")["bounce"];
        assert_eq!(
            bounce["window"]["value"].as_u64(),
            window,
            "{set}: {bounce}"
        );
        assert_eq!(bounce.is_null(), window.is_none(), "{set}: {bounce}");
    }
}

/// The project as the fixture leaves it, with `from` replaced by `to` in the scene.
fn with_scene(from: &str, to: &str) -> tempfile::TempDir {
    let project = project("nano-button");
    let scene = project.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    assert!(text.contains(from), "{from}");
    fs::write(&scene, text.replacen(from, to, 1)).unwrap();
    project
}

fn engine_part(netlist: &orbe_scene::Netlist, name: &str) -> Value {
    let json: Value = serde_json::from_str(&netlist.json).unwrap();
    json["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no engine part {name}"))
        .clone()
}

const BTN1: &str = "{ \"type\": \"tactile-switch-6mm\" }";

/// A copy of the catalog ATmega as a project part, with a `clock` param in Hz that sets the
/// engine's integer `clock_hz`, used as `u2`.
fn clock_project(clock: Option<&str>) -> tempfile::TempDir {
    let project = project("nano-button");
    let catalog =
        fs::read_to_string(common::repo().join("parts/atmega328p-tqfp32/part.jsonc")).unwrap();
    let firmware = "\"firmware\": { \"file\": \"hex\", \"as\": \"text\", \"required\": true, \"example\": \"example.hex\", \"sets\": \"/firmware\" }";
    assert!(catalog.contains(firmware));
    let version = orbe_scene::card(&common::repo().join("parts"), "atmega328p-tqfp32")
        .unwrap()
        .version;
    let part = catalog
        .replacen(
            &format!("\"part\": \"atmega328p-tqfp32\", \"version\": \"{version}\", "),
            "",
            1,
        )
        .replacen(
            firmware,
            &format!("{firmware}, \"clock\": {{ \"unit\": \"Hz\", \"default\": \"16M\", \"sets\": \"/clock_hz\" }}"),
            1,
        );
    fs::write(project.path().join("parts/mcu.jsonc"), part).unwrap();
    let clock = clock
        .map(|c| format!(", \"clock\": {c}"))
        .unwrap_or_default();
    let scene = project.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene)
        .unwrap()
        .replacen(
            "\"parts\": {",
            &format!("\"parts\": {{\n    \"u2\": {{ \"type\": \"./parts/mcu.jsonc\", \"firmware\": \"build/button.ino.hex\"{clock} }},"),
            1,
        )
        .replacen("\"wires\": [", "\"wires\": [\n    [\"u2.GND\", \"nano.GND\"],", 1);
    fs::write(&scene, text).unwrap();
    project
}

#[test]
fn a_hertz_value_reaches_an_integer_field_as_an_integer() {
    for (clock, hz) in [
        (None, 16_000_000u64),
        (Some("\"8M\""), 8_000_000),
        (Some("8000000"), 8_000_000),
        (
            Some("{ \"value\": 8000000, \"unit\": \"Hz\", \"source\": \"user\" }"),
            8_000_000,
        ),
        (
            Some("{ \"value\": 8000000.0, \"unit\": \"Hz\", \"source\": \"user\" }"),
            8_000_000,
        ),
    ] {
        let project = clock_project(clock);
        let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
            .unwrap_or_else(|d| panic!("{clock:?}: {d:#?}"));
        let value = &engine_part(&netlist, "u2")["clock_hz"]["value"];
        assert_eq!(value.as_u64(), Some(hz), "{clock:?}: {value}");
    }
}

#[test]
fn a_whole_value_object_is_an_integer() {
    let project = with_scene(
        BTN1,
        "{ \"type\": \"tactile-switch-6mm\", \"bounce\": { \"value\": 1000000000.0, \"unit\": \"ps\", \"source\": \"user\" }, \"max_bounces\": { \"value\": 2.0, \"unit\": \"1\", \"source\": \"user\" } }",
    );
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
        .unwrap_or_else(|d| panic!("{d:#?}"));
    let bounce = &engine_part(&netlist, "btn1")["bounce"];
    assert_eq!(
        bounce["window"]["value"].as_u64(),
        Some(1_000_000_000),
        "{bounce}"
    );
    assert_eq!(bounce["max_bounces"]["value"].as_u64(), Some(2), "{bounce}");
}

/// A switch part whose model already has a bounce object, with `bounce` defaulting to 1 ms.
const ON_SWITCH: &str = r#"{
  "format": 1,
  "pins": { "a": [1], "b": [2] },
  "params": {
    "bounce": { "unit": "s", "default": "1ms", "sets": "/bounce/window" },
    "speed": { "default": "fast", "choices": { "fast": { "sets": { "/bounce/max_bounces": { "value": 2.0, "unit": "1", "source": "user" } } } } },
  },
  "model": {
    "kind": "switch",
    "on_resistance": { "value": 0.1, "unit": "ohm", "source": "user" },
    "off_resistance": { "value": 1e8, "unit": "ohm", "source": "user" },
    "initial": "open",
    "events": [],
    "bounce": { "window": { "value": 1000000000, "unit": "ps", "source": "user" }, "max_bounces": { "value": 3, "unit": "1", "source": "user" } },
  },
}
"#;

#[test]
fn a_set_bounce_takes_effect_whatever_its_default() {
    let direct = with_scene(
        BTN1,
        "{ \"type\": \"./parts/sw.jsonc\", \"bounce\": \"2ms\" }",
    );
    fs::write(direct.path().join("parts/sw.jsonc"), ON_SWITCH).unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &direct.path().join("scene.jsonc"))
        .unwrap_or_else(|d| panic!("{d:#?}"));
    let bounce = &engine_part(&netlist, "btn1")["bounce"];
    assert_eq!(
        bounce["window"]["value"].as_u64(),
        Some(2_000_000_000),
        "{bounce}"
    );
    assert_eq!(
        bounce["max_bounces"]["value"].as_u64(),
        Some(2),
        "the choice's 2.0 is an integer: {bounce}"
    );

    for child in ["./sw.jsonc", "tactile-switch-6mm"] {
        let via = with_scene(BTN1, "{ \"type\": \"./parts/bouncy.jsonc\" }");
        fs::write(via.path().join("parts/sw.jsonc"), ON_SWITCH).unwrap();
        fs::write(
            via.path().join("parts/bouncy.jsonc"),
            format!("{{\n  \"format\": 1,\n  \"params\": {{ \"bounce\": {{ \"default\": \"2ms\" }} }},\n  \"parts\": {{ \"sw\": {{ \"type\": \"{child}\", \"bounce\": {{ \"param\": \"bounce\" }} }} }},\n  \"pins\": {{ \"a\": \"sw.a\", \"b\": \"sw.b\" }}\n}}\n"),
        )
        .unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &via.path().join("scene.jsonc"))
            .unwrap_or_else(|d| panic!("{child}: {d:#?}"));
        let bounce = &engine_part(&netlist, "btn1__sw")["bounce"];
        assert_eq!(
            bounce["window"]["value"].as_u64(),
            Some(2_000_000_000),
            "{child}: {bounce}"
        );
    }
}

#[test]
fn a_deleted_copy_is_only_part_missing() {
    let project = project("nano-button");
    fs::remove_dir_all(project.path().join("parts/led-5mm")).unwrap();
    let found = scene_errors(project.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, orbe_scene::Code::PartMissing);
    assert_eq!(found[0].file, "scene.jsonc");
    assert_eq!((found[0].line, found[0].column), (10, 23));
    assert_eq!(found[0].message, "part `led-5mm` is not in parts/");
    assert_eq!(
        found[0].hint,
        format!(
            "run `orbe add -C {} led-5mm`. a scene finds parts/ only in its project's folder",
            project.path().display()
        )
    );
}

fn unreadable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
}

/// Puts a directory back to mode 755 so the test directory can be removed.
struct OpenDir(std::path::PathBuf);

impl Drop for OpenDir {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn an_unreadable_part_file_is_one_io_error() {
    if common::mode_000_reads() {
        return;
    }
    let project = project("nano-button");
    let file = project.path().join("parts/led-5mm/part.jsonc");
    unreadable(&file);
    let found = scene_errors(project.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, orbe_scene::Code::Io);
    assert_eq!(found[0].file, "parts/led-5mm/part.jsonc");
    assert!(
        found[0]
            .message
            .contains("cannot read parts/led-5mm/part.jsonc"),
        "{}",
        found[0].message
    );
    assert_chmod_names(&found[0].hint, &file);
}

#[test]
fn an_unreadable_parts_directory_is_one_io_error() {
    if common::mode_000_reads() {
        return;
    }
    let project = project("nano-button");
    let parts = project.path().join("parts");
    unreadable(&parts);
    let _open = OpenDir(parts.clone());
    let found = scene_errors(project.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, orbe_scene::Code::Io);
    assert_eq!(found[0].file, "parts");
    assert!(
        found[0].message.contains("cannot read parts:"),
        "{}",
        found[0].message
    );
    assert!(
        found[0].message.contains("Permission denied"),
        "{}",
        found[0].message
    );
    assert_chmod_dir(&found[0].hint, &parts);
    assert!(!found[0].hint.contains("orbe add"), "{}", found[0].hint);
}

#[test]
fn an_unreadable_part_directory_is_one_io_error() {
    if common::mode_000_reads() {
        return;
    }
    let project = project("nano-button");
    let folder = project.path().join("parts/led-5mm");
    unreadable(&folder);
    let _open = OpenDir(folder.clone());
    let found = scene_errors(project.path());
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, orbe_scene::Code::Io);
    assert_eq!(found[0].file, "parts/led-5mm");
    assert!(
        found[0].message.contains("cannot read parts/led-5mm:"),
        "{}",
        found[0].message
    );
    assert_chmod_dir(&found[0].hint, &folder);
    assert!(
        !found[0].message.contains("no part.jsonc"),
        "{}",
        found[0].message
    );
    assert!(!found[0].hint.contains("--overwrite"), "{}", found[0].hint);
}
fn assert_chmod_names(hint: &str, file: &std::path::Path) {
    assert_chmod_mode(hint, file, "u+r");
}

/// The chmod in `hint` is `u+rx` and names `dir`.
fn assert_chmod_dir(hint: &str, dir: &std::path::Path) {
    assert_chmod_mode(hint, dir, "u+rx");
}

fn assert_chmod_mode(hint: &str, file: &std::path::Path, mode: &str) {
    let command = hint
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no command in {hint}"));
    let path = command
        .strip_prefix(&format!("chmod {mode} "))
        .unwrap_or_else(|| panic!("not a chmod {mode}: {hint}"));
    let resolved = std::env::current_dir().unwrap().join(path);
    assert_eq!(
        resolved.canonicalize().unwrap(),
        file.canonicalize().unwrap(),
        "{hint}"
    );
}

fn pin_net(json: &str, part: &str, pin: &str) -> String {
    let value: Value = serde_json::from_str(json).unwrap();
    value["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == part)
        .unwrap_or_else(|| panic!("no part {part}"))["pins"][pin]
        .as_str()
        .unwrap()
        .to_string()
}

fn jumper_board(root: &std::path::Path, drop_jumper: bool) {
    let mark = if drop_jumper {
        ", \"not_simulated\": \"left out\""
    } else {
        ""
    };
    fs::write(
        root.join("parts/jumper.jsonc"),
        "{\n  \"format\": 1,\n  \"pins\": { \"a\": [1], \"b\": [2] },\n  \"wires\": [[\"a\", \"b\"]]\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("parts/board.jsonc"),
        format!(
            "{{\n  \"format\": 1,\n  \"parts\": {{\n    \"j\": {{ \"type\": \"./jumper.jsonc\"{mark} }},\n    \"ra\": {{ \"type\": \"resistor-axial\", \"resistance\": \"100\" }},\n    \"rb\": {{ \"type\": \"resistor-axial\", \"resistance\": \"100\" }}\n  }},\n  \"wires\": [[\"j.a\", \"ra.a\"], [\"j.b\", \"rb.a\"]],\n  \"pins\": {{ \"pa\": \"ra.b\", \"pb\": \"rb.b\" }}\n}}\n"
        ),
    )
    .unwrap();
    let scene = root.join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    let text = text.replacen(
        "\"led1\": { \"type\": \"led-5mm\" },",
        "\"led1\": { \"type\": \"led-5mm\" },\n    \"board\": { \"type\": \"./parts/board.jsonc\" },",
        1,
    );
    let text = text.replacen(
        "[\"led1.cathode\", \"nano.GND\"],",
        "[\"led1.cathode\", \"nano.GND\"],\n    [\"board.pa\", \"nano.D13\"],\n    [\"board.pb\", \"nano.GND\"],",
        1,
    );
    fs::write(&scene, text).unwrap();
}

#[test]
fn a_dropped_jumper_does_not_join_its_wires() {
    let kept = project("nano-button");
    jumper_board(kept.path(), false);
    let kept = orbe_scene::read(&Files::disk(), &kept.path().join("scene.jsonc"))
        .unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(
        pin_net(&kept.json, "board__ra", "a"),
        pin_net(&kept.json, "board__rb", "a")
    );

    let dropped = project("nano-button");
    jumper_board(dropped.path(), true);
    let dropped = orbe_scene::read(&Files::disk(), &dropped.path().join("scene.jsonc"))
        .unwrap_or_else(|d| panic!("{d:#?}"));
    assert_ne!(
        pin_net(&dropped.json, "board__ra", "a"),
        pin_net(&dropped.json, "board__rb", "a")
    );
}

/// A local switch with `params` and a model whose `bounce` is `bounce` and whose events are
/// `events`, used as `btn1` with `values`.
fn switch_project(params: &str, bounce: &str, events: &str, values: &str) -> tempfile::TempDir {
    let project = with_scene(
        BTN1,
        &format!("{{ \"type\": \"./parts/sw.jsonc\"{values} }}"),
    );
    fs::write(
        project.path().join("parts/sw.jsonc"),
        format!(
            r#"{{
  "format": 1,
  "pins": {{ "a": [1], "b": [2] }},
  "params": {{ {params} }},
  "model": {{
    "kind": "switch",
    "on_resistance": {{ "value": 0.1, "unit": "ohm", "source": "user" }},
    "off_resistance": {{ "value": 1e8, "unit": "ohm", "source": "user" }},
    "initial": "open",
    "events": {events},
    "bounce": {bounce},
  }},
}}
"#
        ),
    )
    .unwrap();
    project
}

#[test]
fn every_netlist_counts_the_parts_it_writes() {
    let mut netlists = Vec::new();
    for scene in ["scene.jsonc", "two-buttons.jsonc", "two-buttons-nets.jsonc"] {
        netlists.push(read(scene).0);
    }
    let chosen = switch_project(
        r#""contacts": { "required": true, "choices": { "gold": { "sets": { "/bounce": { "window": { "value": 1000000000, "unit": "ps", "source": "user" } } } } } }, "max_bounces": { "unit": "1", "default": 2, "sets": "/bounce/max_bounces" }"#,
        "null",
        "[]",
        ", \"contacts\": \"gold\"",
    );
    netlists.push(
        orbe_scene::read(&Files::disk(), &chosen.path().join("scene.jsonc"))
            .unwrap_or_else(|d| panic!("{d:#?}")),
    );
    for netlist in netlists {
        let json: Value = serde_json::from_str(&netlist.json).unwrap();
        assert_eq!(
            netlist.parts,
            json["parts"].as_array().unwrap().len(),
            "the count is the parts written"
        );
    }
}

#[test]
fn a_choice_that_writes_the_whole_object_opens_it() {
    let contacts = r#""contacts": { "required": true, "choices": {
      "gold": { "sets": { "/bounce": { "window": { "value": 1000000000, "unit": "ps", "source": "user" } } } },
      "silver": { "sets": { "/bounce": { "window": { "value": 3000000000, "unit": "ps", "source": "user" } } } } } }"#;
    let max = r#""max_bounces": { "unit": "1", "default": 2, "sets": "/bounce/max_bounces" }"#;
    for (params, values, window, edges) in [
        (
            format!("{contacts}, {max}"),
            ", \"contacts\": \"gold\", \"max_bounces\": 4",
            1_000_000_000u64,
            4u64,
        ),
        (
            format!("{max}, {contacts}"),
            ", \"contacts\": \"silver\"",
            3_000_000_000,
            2,
        ),
    ] {
        let project = switch_project(&params, "null", "[]", values);
        let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
            .unwrap_or_else(|d| panic!("{values}: {d:#?}"));
        let bounce = &engine_part(&netlist, "btn1")["bounce"];
        assert_eq!(bounce["window"]["value"].as_u64(), Some(window), "{bounce}");
        assert_eq!(
            bounce["max_bounces"]["value"].as_u64(),
            Some(edges),
            "{bounce}"
        );
    }
}

#[test]
fn a_choice_sets_a_list_item() {
    let project = switch_project(
        r#""late": { "default": "no", "choices": { "no": { "sets": { "/events/0/t_ps": 1000000000 } }, "yes": { "sets": { "/events/0/t_ps": 2000000000 } } } }"#,
        "null",
        r#"[{ "t_ps": 1000000000, "state": "closed" }]"#,
        ", \"late\": \"yes\"",
    );
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
        .unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(
        engine_part(&netlist, "btn1")["events"][0]["t_ps"].as_u64(),
        Some(2_000_000_000)
    );
}

#[test]
fn an_unset_null_default_keeps_the_model_value() {
    let resistor = |values: &str| {
        let project = with_scene(
            "\"r1\": { \"type\": \"resistor-axial\", \"resistance\": \"220\" }",
            &format!("\"r1\": {{ \"type\": \"./parts/r.jsonc\"{values} }}"),
        );
        fs::write(
            project.path().join("parts/r.jsonc"),
            r#"{
  "format": 1,
  "pins": { "a": [1], "b": [2] },
  "params": { "wipe": { "unit": "ohm", "default": null, "sets": "/resistance" } },
  "model": {
    "kind": "resistor",
    "resistance": { "value": 1000, "unit": "ohm", "source": "user" },
    "ratings": { "power": null },
  },
}
"#,
        )
        .unwrap();
        let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
            .unwrap_or_else(|d| panic!("{values}: {d:#?}"));
        engine_part(&netlist, "r1")["resistance"]["value"].clone()
    };
    assert_eq!(resistor(""), 1000);
    assert_eq!(resistor(", \"wipe\": \"470\""), 470);
}

/// Every order of `params`' items.
fn orders(params: &[&str]) -> Vec<Vec<String>> {
    if params.len() <= 1 {
        return vec![params.iter().map(|p| p.to_string()).collect()];
    }
    let mut all = Vec::new();
    for (i, first) in params.iter().enumerate() {
        let mut rest = params.to_vec();
        rest.remove(i);
        for mut tail in orders(&rest) {
            tail.insert(0, first.to_string());
            all.push(tail);
        }
    }
    all
}

#[test]
fn reordering_param_declarations_does_not_change_the_netlist() {
    let params = [
        r#""contacts": { "default": "ideal", "choices": {
      "ideal": { "sets": { "/bounce": null } },
      "gold": { "sets": { "/bounce": { "window": { "value": 5000000000, "unit": "ps", "source": "user" }, "max_bounces": { "value": 3, "unit": "1", "source": "user" } } } },
      "silver": { "sets": { "/bounce": { "window": { "value": 3000000000, "unit": "ps", "source": "user" } } } } } }"#,
        r#""bounce": { "unit": "s", "default": null, "sets": "/bounce/window" }"#,
        r#""max_bounces": { "unit": "1", "default": 2, "sets": "/bounce/max_bounces" }"#,
    ];
    for (values, window, edges) in [
        (
            ", \"contacts\": \"gold\"",
            Some(5_000_000_000u64),
            Some(3u64),
        ),
        (
            ", \"contacts\": \"gold\", \"max_bounces\": 5",
            Some(5_000_000_000),
            Some(5),
        ),
        (", \"contacts\": \"silver\"", Some(3_000_000_000), Some(2)),
        (
            ", \"contacts\": \"silver\", \"bounce\": \"1ms\"",
            Some(1_000_000_000),
            Some(2),
        ),
        (", \"bounce\": \"1ms\"", Some(1_000_000_000), Some(2)),
        ("", None, None),
    ] {
        let mut seen = Vec::new();
        for order in orders(&params) {
            let project = switch_project(&order.join(", "), "null", "[]", values);
            let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
                .unwrap_or_else(|d| panic!("{values} {order:?}: {d:#?}"));
            seen.push(engine_part(&netlist, "btn1"));
        }
        let bounce = &seen[0]["bounce"];
        assert_eq!(
            bounce["window"]["value"].as_u64(),
            window,
            "{values}: {bounce}"
        );
        assert_eq!(
            bounce["max_bounces"]["value"].as_u64(),
            edges,
            "{values}: {bounce}"
        );
        assert!(
            seen.iter().all(|part| *part == seen[0]),
            "{values}: the order of params changed btn1: {seen:#?}"
        );
    }
}

fn required_args(part: &orbe_scene::Card) -> String {
    let mut fields = Vec::new();
    for param in &part.params {
        if !param.required {
            continue;
        }
        let value = if let Some(choices) = &param.choices {
            serde_json::to_string(&choices[0].name).unwrap()
        } else if param.file.is_some() {
            "\"build/button.ino.hex\"".to_string()
        } else if param.is_bool {
            "false".to_string()
        } else {
            let number_of = |bound: &Option<orbe_scene::Literal>| match bound {
                Some(orbe_scene::Literal::Number(raw)) => Some(raw.parse::<f64>().unwrap()),
                Some(orbe_scene::Literal::Name(_) | orbe_scene::Literal::Bool(_)) | None => None,
            };
            let lo = number_of(&param.min).or_else(|| number_of(&param.above));
            let hi = number_of(&param.max).or_else(|| number_of(&param.below));
            let number = match (lo, hi) {
                (Some(lo), Some(hi)) => (lo + hi) / 2.0,
                (Some(lo), None) => lo + 1.0,
                (None, Some(hi)) => hi - 1.0,
                (None, None) => 1.0,
            };
            serde_json::to_string(&number.to_string()).unwrap()
        };
        fields.push(format!("\"{}\": {value}", param.name));
    }
    if fields.is_empty() {
        String::new()
    } else {
        format!(", {}", fields.join(", "))
    }
}

#[test]
fn every_catalog_part_file_reads_without_a_finding() {
    let project = project("nano-button");
    let waiting = orbe_scene::unlaunched(&common::repo());
    let mut ids: Vec<String> = fs::read_dir(project.path().join("parts"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .filter(|id| {
            project
                .path()
                .join("parts")
                .join(id)
                .join("part.jsonc")
                .is_file()
        })
        .filter(|id| !waiting.contains(id))
        .collect();
    ids.sort();
    let catalog: Vec<String> = fs::read_dir(common::repo().join("parts"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|id| !waiting.contains(id))
        .collect();
    assert_eq!(
        ids.len(),
        catalog.len(),
        "the project holds every catalog part"
    );
    let summaries = orbe_scene::catalog_cards(&common::repo().join("parts"));
    let parts: String = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let summary = summaries.iter().find(|part| part.name == *id).unwrap();
            format!(
                "\"u{i}\": {{ \"type\": \"{id}\"{} }}, ",
                required_args(summary)
            )
        })
        .collect();
    fs::write(
        project.path().join("scene.jsonc"),
        format!("{{ \"format\": 1, \"parts\": {{ {parts} }} }}"),
    )
    .unwrap();
    let found = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc"))
        .err()
        .unwrap_or_default();
    let in_parts: Vec<_> = found.iter().filter(|d| d.file != "scene.jsonc").collect();
    assert!(in_parts.is_empty(), "{in_parts:#?}");
    for id in &ids {
        assert!(
            catalog.contains(id),
            "{id} is in parts/ but not in the catalog"
        );
    }
}

/// The two packages of the ATmega328P each hold a copy of the engine's values, and run the same.
#[test]
fn both_atmega328p_packages_give_the_engine_the_same_chip() {
    let project = project("nano-button");
    fs::write(
        project.path().join("scene.jsonc"),
        r#"{ "format": 1, "parts": {
            "tqfp": { "type": "atmega328p-tqfp32", "firmware": "build/button.ino.hex" },
            "dip": { "type": "atmega328p-dip28", "firmware": "build/button.ino.hex" },
        }, "wires": [["tqfp.GND", "dip.GND"]], "ground": "tqfp.GND" }"#,
    )
    .unwrap();
    let netlist = orbe_scene::read(&Files::disk(), &project.path().join("scene.jsonc")).unwrap();
    let chip = |name: &str| {
        let mut part = engine_part(&netlist, name);
        let fields = part.as_object_mut().unwrap();
        fields.remove("name");
        fields.remove("pins");
        part
    };
    assert_eq!(chip("tqfp"), chip("dip"));
}

#[test]
fn a_bad_item_at_the_end_of_a_long_list_is_placed_quickly() {
    let short = bad_item_at_the_end_of(4_000);
    let long = bad_item_at_the_end_of(32_000);
    assert!(
        long < short * 16,
        "8 times the bytes took {long:?} against {short:?}; a search that grows with the square of the list is back"
    );
}

/// Places the error on a 256 after `count - 1` good bytes, and returns how long reading took.
#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
fn bad_item_at_the_end_of(count: usize) -> std::time::Duration {
    let project = with_scene(
        "\"led1\": { \"type\": \"led-5mm\" },",
        "\"led1\": { \"type\": \"led-5mm\" },\n    \"tx\": { \"type\": \"./parts/ser.jsonc\" },",
    );
    let scene = project.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap().replacen(
        "[\"led1.cathode\", \"nano.GND\"],",
        "[\"led1.cathode\", \"nano.GND\"], [\"tx.pos\", \"nano.D2\"], [\"tx.neg\", \"nano.GND\"],",
        1,
    );
    fs::write(&scene, text).unwrap();
    let bytes = format!("{}256", "85,".repeat(count - 1));
    let part = format!(
        r#"{{
  "format": 1,
  "pins": {{ "pos": [1], "neg": [2] }},
  "model": {{
    "kind": "voltage_source",
    "voltage": {{
      "kind": "serial",
      "mark": {{ "value": 5, "unit": "V", "source": "user" }},
      "space": {{ "value": 0, "unit": "V", "source": "user" }},
      "events": [{{ "t_ps": 1000000000, "baud": 115200, "frame": "8N1", "bytes": [{bytes}] }}],
    }},
    "pins": {{ "p": "pos", "n": "neg" }},
  }},
}}
"#
    );
    let column = part.lines().nth(9).unwrap().find("256").unwrap() + 1;
    fs::write(project.path().join("parts/ser.jsonc"), part).unwrap();
    let started = std::time::Instant::now();
    let found = scene_errors(project.path());
    let took = started.elapsed();
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, orbe_scene::Code::Engine("netlist.syntax"));
    assert_eq!(found[0].file, "parts/ser.jsonc");
    assert_eq!((found[0].line, found[0].column), (10, column));
    assert!(
        found[0].message.contains("256 is outside 0 to 255"),
        "{}",
        found[0].message
    );
    assert!(!found[0].hint.is_empty());
    took
}

/// The `good` fixture's SPI part with `params` in place of its own, used as `rp` with `args`.
fn spi_with(params: &Value, args: &str) -> tempfile::TempDir {
    let case = common::repo()
        .join("packages/scene/tests/good/item_of_a_list_every_choice_writes_at_another_depth");
    let project = common::overlaid(&case);
    let part = project.path().join("parts/spi.jsonc");
    let text = fs::read_to_string(&part).unwrap();
    let line = text.lines().find(|l| l.contains("\"params\":")).unwrap();
    fs::write(
        &part,
        text.replacen(line, &format!("  \"params\": {params},"), 1),
    )
    .unwrap();
    let scene = project.path().join("scene.jsonc");
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, text.replacen("\"n\": \"nine\"", args, 1)).unwrap();
    project
}

/// A choice param that writes `pointer`, with `arms` arms.
fn chooser(pointer: &str, arms: usize, value: impl Fn(usize) -> Value) -> Value {
    let choices: serde_json::Map<String, Value> = (0..arms)
        .map(|j| {
            (
                format!("a{j}"),
                serde_json::json!({ "sets": { pointer: value(j) } }),
            )
        })
        .collect();
    serde_json::json!({ "default": "a0", "choices": choices })
}

/// How long a read takes with `arms` on each of the four choice params that write one way,
/// and the diagnostics, if the part did not read.
#[expect(
    clippy::disallowed_methods,
    reason = "the clock compares two arm counts"
)]
fn deep_choice(arms: usize) -> (Option<Vec<orbe_scene::Diagnostic>>, std::time::Duration) {
    let event = |j: usize| serde_json::json!([{ "t_ps": 10_000_000 + j * 1_000_000, "lanes": 1, "bytes": [85], "cs": "released", "phases": [{ "bits": 8, "lanes": 1, "value": 1 }] }]);
    let deep = serde_json::json!({
        "pe": chooser("/events", arms, event),
        "pe0": chooser("/events/0", arms, |j| serde_json::json!({ "t_ps": 10_000_000 + j * 1_000_000 })),
        "pp": chooser("/events/0/phases", arms, |j| serde_json::json!([{ "bits": 8, "lanes": 1, "value": j % 2 }])),
        "pp0": chooser("/events/0/phases/0", arms, |j| serde_json::json!({ "value": j % 2 })),
        "bits": { "default": "eight", "choices": { "eight": { "sets": { "/events/0/phases/0/bits": 8 } }, "four": { "sets": { "/events/0/phases/0/bits": 4 } } } },
    });
    let project = spi_with(&deep, "\"bits\": \"four\"");
    let files = Files::disk().with_test_kinds();
    let started = std::time::Instant::now();
    let found = orbe_scene::read(&files, &project.path().join("scene.jsonc")).err();
    (found, started.elapsed())
}

#[test]
fn choice_params_on_one_way_are_checked_in_time_that_follows_their_arms() {
    let (few_found, few) = deep_choice(3);
    assert!(few_found.is_none(), "{few_found:#?}");
    // Ten times the arms. A walk that follows the arms stays under forty times the time,
    // including a machine that slows the longer read. One that follows their product, 10^4
    // for these four params, does not. The longer read is abandoned after a minute, so a
    // product walk fails here instead of hanging. That minute is not the bound.
    let limit = few.saturating_mul(40);
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(deep_choice(30)).unwrap());
    let (many_found, many) = receive
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap_or_else(|_| {
            panic!("10 times the arms was still running after 60s (3 arms took {few:?}); a check that grows with the product of the arms is back")
        });
    assert!(many_found.is_none(), "{many_found:#?}");
    assert!(
        many < limit,
        "10 times the arms took {many:?} against {few:?}; a check that grows with the product of the arms is back"
    );
    println!("3 arms {few:?}, 30 arms {many:?}");

    let mut one_prefix = serde_json::Map::new();
    for k in 0..20 {
        let cs = |j: usize| serde_json::json!({ "cs": if j == 0 { "released" } else { "held" } });
        one_prefix.insert(format!("p{k}"), chooser("/events/0", 2, cs));
    }
    one_prefix.insert(
        "n".into(),
        serde_json::json!({ "default": "nine", "choices": { "nine": { "sets": { "/events/0/t_ps": 9 } } } }),
    );
    let project = spi_with(&Value::Object(one_prefix), "\"n\": \"nine\"");
    let found = orbe_scene::read(
        &Files::disk().with_test_kinds(),
        &project.path().join("scene.jsonc"),
    )
    .err()
    .unwrap();
    assert_eq!(found.len(), 19, "{found:#?}");
    assert!(
        found
            .iter()
            .all(|d| d.message.starts_with("params `p0` and `p")
                && d.message.ends_with("both write `/events/0`")),
        "{found:#?}"
    );
}
