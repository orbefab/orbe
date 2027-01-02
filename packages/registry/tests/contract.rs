//! What docs/registry.md promises a client, checked against what the build writes: every record
//! and index validates against the schemas it ships with, the schemas refuse what the contract
//! forbids, absent fields are left out, and a record maps to `orbe part --json` as documented.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{record, repo, sha256, third_party, written};
use jsonschema::Validator;
use orbe_registry::{
    Dependency, INDEX_SCHEMA, ITEM_SCHEMA, Item, Registry, build, control_char, is_block_file,
    path_problem, pattern, read_index, read_item,
};
use serde_json::{Value, json};

fn validator(output: &BTreeMap<String, Vec<u8>>, name: &str) -> Validator {
    let schema: Value = serde_json::from_slice(&output[name]).unwrap();
    assert!(
        jsonschema::draft202012::meta::is_valid(&schema),
        "{name} is a Draft 2020-12 schema"
    );
    jsonschema::draft202012::new(&schema).unwrap()
}

fn errors(validator: &Validator, value: &Value) -> Vec<String> {
    validator
        .iter_errors(value)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect()
}

/// Runs each named check on one registry, and returns the names of those that failed.
macro_rules! failed {
    ($registry:expr, [$($check:ident),* $(,)?]) => {{
        let mut failed = Vec::new();
        $(
            if catch_unwind(AssertUnwindSafe(|| $check($registry))).is_err() {
                failed.push(stringify!($check));
            }
        )*
        failed
    }};
}

/// What this repo's registry holds. A build of it takes seconds and every test is a process of
/// its own, so one test builds it and runs every check on it. A failed check prints its message
/// and the rest still run. Only the check that compares two builds makes another.
#[test]
fn the_repos_registry_keeps_the_contract() {
    let registry = build(&repo()).unwrap();
    let failed = failed!(
        &registry,
        [
            every_record_and_the_index_validate_against_the_schemas,
            the_schemas_refuse_what_the_contract_forbids_and_allow_new_fields,
            an_absent_field_is_left_out_and_null_is_only_ever_a_value,
            a_part_left_out_of_search_is_false_on_its_index_row_and_absent_from_its_record,
            a_part_record_maps_to_orbe_part_json_both_ways,
            registry_text_holds_no_control_character_but_newline_and_tab,
            two_builds_write_the_same_bytes,
            every_url_holds_the_bytes_its_hash_names,
            the_repo_names_the_official_registry,
            a_block_depends_on_every_part_it_runs_at_the_versions_in_the_same_build,
            the_item_schema_has_the_part_and_block_types,
            every_item_is_a_part_or_a_block_of_the_repo,
            a_listed_parts_description_is_one_or_two_short_sentences,
            the_catalog_esp32s3_parts_build_with_no_rom_and_no_app,
        ]
    );
    assert!(failed.is_empty(), "these checks failed: {failed:#?}");
}

/// Every record and the index of `registry` validate against its schemas. Returns the count of
/// records and of the items the build made.
fn every_file_validates(registry: &Registry) -> (usize, usize) {
    let items = validator(&registry.output, ITEM_SCHEMA);
    let index = validator(&registry.output, INDEX_SCHEMA);
    let value: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    assert_eq!(errors(&index, &value), Vec::<String>::new(), "index.json");
    let mut records = 0;
    for (path, bytes) in &registry.output {
        if path.contains('@') {
            let value: Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(errors(&items, &value), Vec::<String>::new(), "{path}");
            records += 1;
        }
    }
    (records, registry.items.len())
}

fn every_record_and_the_index_validate_against_the_schemas(registry: &Registry) {
    let (records, items) = every_file_validates(registry);
    assert_eq!(records, items);
    assert_eq!(
        every_file_validates(&build(third_party().path()).unwrap()).0,
        2
    );
}

fn the_schemas_refuse_what_the_contract_forbids_and_allow_new_fields(registry: &Registry) {
    let items = validator(&registry.output, ITEM_SCHEMA);
    let index = validator(&registry.output, INDEX_SCHEMA);
    let led = record(&registry.output, "led-5mm@0.3.5");
    let block = record(&registry.output, "nano-button-led@0.4.7");
    let row: Value = serde_json::from_slice::<Value>(&registry.output["index.json"]).unwrap();

    let mutated = |base: &Value, pointer: &str, value: Value| {
        let mut base = base.clone();
        *base
            .pointer_mut(pointer)
            .unwrap_or_else(|| panic!("{pointer}")) = value;
        base
    };
    let refused = [
        (
            mutated(&led, "/name", json!("../../evil")),
            "a name that is a path",
        ),
        (mutated(&led, "/name", json!("index")), "the index's name"),
        (
            mutated(&led, "/name", json!("con")),
            "a Windows device name",
        ),
        (
            mutated(&led, "/version", json!("banana")),
            "a version that is not numbers",
        ),
        (
            mutated(&led, "/version", json!("+01.2.3")),
            "a version with a sign and a leading zero",
        ),
        (
            mutated(&led, "/format", json!(2)),
            "a format this client does not know",
        ),
        (
            mutated(&led, "/description", Value::Null),
            "null for an absent field",
        ),
        (mutated(&led, "/title", json!("")), "an empty title"),
        (mutated(&led, "/license", json!("")), "an empty licence"),
        (
            mutated(&led, "/hash", json!("sha256:XYZ")),
            "a folder hash that is not hex",
        ),
        (
            mutated(&led, "/files/0/path", json!("../../escape")),
            "a file path that climbs out",
        ),
        (
            mutated(&led, "/files/0/path", json!("/etc/passwd")),
            "an absolute file path",
        ),
        (
            mutated(&led, "/files/0/path", json!("a\\b")),
            "a file path with a backslash",
        ),
        (
            mutated(&led, "/files/0/sha256", json!("not-hex")),
            "a file hash that is not hex",
        ),
        (
            mutated(&led, "/files/0/url", json!("https://evil.example/x")),
            "a file URL on another host",
        ),
        (
            mutated(&led, "/registryDependencies", json!(["a@b@c"])),
            "a dependency outside the grammar",
        ),
        (
            mutated(&block, "/board", json!("Nano Board")),
            "a board that is not an id",
        ),
    ];
    for (value, what) in refused {
        assert!(!items.is_valid(&value), "the item schema takes {what}");
    }
    let mut rows = row.clone();
    rows["items"][0]["url"] = json!("../other.json");
    assert!(
        !index.is_valid(&rows),
        "the index schema takes a row URL outside the registry"
    );
    let mut rows = row.clone();
    rows["name"] = json!("acme");
    assert!(
        !index.is_valid(&rows),
        "the index schema takes a name with no @"
    );

    let mut newer = led.clone();
    newer["aFieldFromLater"] = json!({ "any": "value" });
    newer["files"][0]["mirror"] = json!("x");
    assert!(
        items.is_valid(&newer),
        "a client ignores fields it does not know"
    );
    assert!(items.is_valid(&mutated(
        &led,
        "/registryDependencies",
        json!(["@acme/lamp@1.0.0"])
    )));
    let mut rows = row;
    rows["mirrors"] = json!([]);
    assert!(index.is_valid(&rows));
}

/// Where `value` holds null, as JSON pointers with array indexes as `*`.
fn nulls(value: &Value, at: String, found: &mut Vec<String>) {
    match value {
        Value::Null => found.push(at),
        Value::Array(items) => {
            for item in items {
                nulls(item, format!("{at}/*"), found);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                nulls(item, format!("{at}/{key}"), found);
            }
        }
        _ => {}
    }
}

/// Where a schema allows null, as JSON pointers.
fn nullable(schema: &Value, at: String, found: &mut Vec<String>) {
    match schema {
        Value::String(s) if s == "null" => found.push(at),
        Value::Array(items) => {
            for item in items {
                nullable(item, at.clone(), found);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if key != "description" {
                    nullable(item, format!("{at}/{key}"), found);
                }
            }
        }
        _ => {}
    }
}

fn an_absent_field_is_left_out_and_null_is_only_ever_a_value(registry: &Registry) {
    let mut found = Vec::new();
    for (path, bytes) in &registry.output {
        if path.ends_with(".json") && !path.contains("schema") {
            let value: Value = serde_json::from_slice(bytes).unwrap();
            nulls(&value, String::new(), &mut found);
        }
    }
    found.sort();
    found.dedup();
    assert_eq!(found, ["/params/*/default", "/ratings/*/value"]);

    let mut schema_nulls = Vec::new();
    let schema: Value = serde_json::from_slice(&registry.output[ITEM_SCHEMA]).unwrap();
    nullable(&schema, String::new(), &mut schema_nulls);
    let index: Value = serde_json::from_slice(&registry.output[INDEX_SCHEMA]).unwrap();
    nullable(&index, String::new(), &mut schema_nulls);
    let fields: Vec<&str> = schema_nulls
        .iter()
        .map(|at| &at[..at.match_indices('/').nth(4).map_or(at.len(), |(i, _)| i)])
        .collect();
    assert_eq!(
        fields,
        [
            "/$defs/Param/properties/default",
            "/$defs/Rating/properties/value"
        ],
        "{schema_nulls:?}"
    );
}

/// docs/registry.md's mapping from `orbe part --json` to a part record.
fn card_to_record(card: &Value) -> Value {
    let mut map = card.as_object().unwrap().clone();
    let uses = map.remove("uses").unwrap();
    let deps: Vec<String> = uses
        .as_object()
        .unwrap()
        .iter()
        .map(|(id, version)| format!("{id}@{}", version.as_str().unwrap()))
        .collect();
    map.insert("registryDependencies".into(), json!(deps));
    map.remove("used_by").unwrap();
    let gaps = map.remove("not_simulated").unwrap();
    map.insert("notSimulated".into(), gaps);
    for file in map["files"].as_array_mut().unwrap() {
        let sha = file["sha256"].as_str().unwrap().to_string();
        file["url"] = json!(format!("files/{sha}"));
    }
    map.insert("type".into(), json!("part"));
    map.insert("$schema".into(), json!(ITEM_SCHEMA));
    map.insert("format".into(), json!(1));
    Value::Object(map)
}

/// The same mapping backwards. `used_by` is not in a record, so it does not come back.
fn record_to_card(record: &Value) -> Value {
    let mut map = record.as_object().unwrap().clone();
    for key in ["type", "$schema", "format"] {
        map.remove(key).unwrap();
    }
    let deps = map.remove("registryDependencies").unwrap();
    let uses: serde_json::Map<String, Value> = deps
        .as_array()
        .unwrap()
        .iter()
        .map(|dep| {
            let dep = Dependency::parse(dep.as_str().unwrap()).unwrap();
            (dep.id, json!(dep.version.to_string()))
        })
        .collect();
    map.insert("uses".into(), Value::Object(uses));
    let gaps = map.remove("notSimulated").unwrap();
    map.insert("not_simulated".into(), gaps);
    for file in map["files"].as_array_mut().unwrap() {
        file.as_object_mut().unwrap().remove("url").unwrap();
    }
    Value::Object(map)
}

/// Part ids `registry.jsonc` leaves out of search: the parts a jumper wire cannot land on.
const HIDDEN: &[&str] = &[
    "ams1117-3v3-sot223",
    "ams1117-sot223",
    "atmega16u2-qfn32",
    "atmega328p-tqfp32",
    "auto-program-hold",
    "battery-9v-cell",
    "battery-aa-4x-cell",
    "bme280",
    "bmp280",
    "capacitor-0603",
    "capacitor-electrolytic-smd",
    "capacitor-tantalum-3216",
    "ch340g",
    "cp2102n-qfn28",
    "crystal-3215",
    "cst816s-qfn20",
    "diode-bat760-sod323",
    "diode-cd1206",
    "diode-do41-flush",
    "diode-m7-sma",
    "diode-sod123",
    "ds3231",
    "ec11-encoder",
    "ec11-switch",
    "esp32-d0wd-v3-qfn48",
    "esp32-wroom-32e",
    "esp32s3-qfn56",
    "esp32s3-wroom-1-n16r8",
    "esp32s3r8-qfn56",
    "eta6003q3q",
    "flame-sensor-ky026-eye",
    "gas-sensor-mq2-element",
    "hd44780-1602",
    "hx711",
    "hx711-regulator",
    "inductor-0805",
    "ir-obstacle-fc51-eyes",
    "ir-receiver-1838",
    "ir-remote-21-key",
    "joystick-ky023-pot",
    "joystick-ky023-switch",
    "keypad-4x4-key",
    "lcd1602-backlight",
    "led-0603",
    "led-0805",
    "lesd5d5-sod523",
    "lm393-soic8",
    "lm78m05-dpak",
    "lmv358-msop8",
    "lp2985-sot23-5",
    "mic5205-sot23-5",
    "mpu6050",
    "neo-6m",
    "max7219-8x8",
    "microsd-card",
    "npn-l8050-sot23",
    "nmos-bss138-sot23",
    "pin-jumper",
    "pmos-fdn340p-sot23",
    "ptc-fuse-1812",
    "resistor-0603",
    "resistor-array-4x0603",
    "resonator-cstce",
    "screw-terminal-2p-5mm",
    "screw-terminal-3p-5mm",
    "sgm2212-sot223",
    "sgm6029c-wlcsp6",
    "sh1106-oled-132x64",
    "sscm110100",
    "ssd1306-oled-128x64",
    "st77916-round-lcd-360",
    "st7789-tft",
    "st7789-tft-backlight",
    "sk68xxmini-hs",
    "soil-moisture-capacitive-timer",
    "soil-moisture-resistive-probe",
    "solder-jumper",
    "sound-sensor-ky038-mic",
    "tactile-switch-ntc013",
    "tactile-switch-pts820",
    "tactile-switch-skta",
    "tactile-switch-smd",
    "tactile-switch-ts42",
    "tlv62569-sot23-5",
    "trimmer-3296w",
    "ttp223-sot23-6",
    "usb-c-socket",
    "usb-host-5v",
    "usb-micro-b",
    "usb-mini-b",
    "water-level-sensor-comb",
    "ws2812e-1313",
    "ws2812b-5050",
];

fn unlisted_in_manifest() -> BTreeSet<String> {
    let text = fs::read_to_string(repo().join("registry.jsonc")).unwrap();
    let value: Value =
        jsonc_parser::parse_to_serde_value(&text, &jsonc_parser::ParseOptions::default()).unwrap();
    value["unlisted"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect()
}

fn a_part_left_out_of_search_is_false_on_its_index_row_and_absent_from_its_record(
    registry: &Registry,
) {
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    let rows = index["items"].as_array().unwrap();
    let row = |name: &str| rows.iter().find(|row| row["name"] == name).unwrap();
    let left_out = unlisted_in_manifest();
    let want: BTreeSet<String> = HIDDEN.iter().map(|id| (*id).to_string()).collect();
    assert_eq!(left_out, want);
    for name in &left_out {
        assert_eq!(row(name)["listed"], json!(false), "{name}");
        let version = row(name)["version"].as_str().unwrap();
        let record = record(&registry.output, &format!("{name}@{version}"));
        assert!(record.get("listed").is_none(), "{name}");
    }
    for row in rows.iter().filter(|row| row["type"] == "part") {
        let name = row["name"].as_str().unwrap();
        if !left_out.contains(name) {
            assert!(row.get("listed").is_none(), "{name} is offered");
        }
    }
    assert!(row("led-5mm").get("listed").is_none());
}

fn a_part_record_maps_to_orbe_part_json_both_ways(registry: &Registry) {
    for card in orbe_scene::catalog_cards(&repo().join("parts")) {
        let mut cli = serde_json::to_value(&card).unwrap();
        // A card's model values and margin text come from its part file, which the record
        // holds whole.
        cli.as_object_mut().unwrap().remove("values");
        cli.as_object_mut().unwrap().remove("margin");
        let record = record(&registry.output, &format!("{}@{}", card.name, card.version));
        assert_eq!(card_to_record(&cli), record, "{} card to record", card.name);
        let mut without_used_by = cli.clone();
        without_used_by.as_object_mut().unwrap().remove("used_by");
        assert_eq!(
            record_to_card(&record),
            without_used_by,
            "{} record to card",
            card.name
        );
    }
}

#[test]
fn a_dependency_has_an_optional_registry_then_an_id_and_a_version() {
    let bare = Dependency::parse("led-5mm@0.1.0").unwrap();
    assert_eq!(
        (bare.registry.as_deref(), bare.id.as_str()),
        (None, "led-5mm")
    );
    let scoped = Dependency::parse("@acme/led-5mm@0.10.2").unwrap();
    assert_eq!(scoped.registry.as_deref(), Some("@acme"));
    assert_eq!(scoped.id, "led-5mm");
    assert_eq!(scoped.version.to_string(), "0.10.2");
    for text in ["led-5mm@0.1.0", "@acme/led-5mm@0.10.2"] {
        assert_eq!(Dependency::parse(text).unwrap().to_string(), text);
    }
    for bad in [
        "led-5mm",
        "led-5mm@01.0.0",
        "@acme/led-5mm",
        "@Acme/led-5mm@0.1.0",
        "acme/led-5mm@0.1.0",
        "@acme/led-5mm@0.1.0@0.2.0",
        "a@b@c",
        "@/led@0.1.0",
    ] {
        assert_eq!(Dependency::parse(bad), None, "{bad}");
    }
}

fn matches(pattern: &str, text: &str) -> bool {
    jsonschema::draft202012::new(&json!({ "type": "string", "pattern": pattern }))
        .unwrap()
        .is_valid(&json!(text))
}

/// The schema patterns and the build's own checks agree, so a client that validates with the
/// schema refuses what the build refuses.
#[test]
fn the_schema_patterns_say_what_the_build_checks() {
    let words = [
        "led-5mm",
        "index",
        "con",
        "com1",
        "lpt9",
        "console",
        "a",
        "Led",
        "5led",
        "led_5",
        "",
        "led-5mm@0.1.0",
        "@acme/led@1.0.0",
        "@acme/led@01.0.0",
        "led@1.2",
        "a@b@c",
        "0.1.0",
        "+01.2.3",
        "1.02.3",
        "10.0.0",
    ];
    for word in words {
        let id = orbe_scene::is_id(word) && !orbe_registry::RESERVED.contains(&word);
        assert_eq!(matches(pattern::ID, word), id, "id {word:?}");
        let version = orbe_scene::Version::parse(word).is_some();
        assert_eq!(matches(pattern::VERSION, word), version, "version {word:?}");
        let dependency = Dependency::parse(word).is_some();
        assert_eq!(
            matches(pattern::DEPENDENCY, word),
            dependency,
            "dependency {word:?}"
        );
    }
    for path in [
        "part.jsonc",
        "firmware/main.ino",
        ".env",
        "models/a b.glb",
        "../escape",
        "/abs",
        "a//b",
        "a/./b",
        "a\\b",
        "a:b",
        "a\u{7}b",
        "trailing.",
        "trailing ",
        "",
    ] {
        assert_eq!(
            matches(pattern::PATH, path),
            path_problem(path).is_none(),
            "path {path:?}"
        );
    }
    assert!(
        path_problem("firmware/AUX.c").is_some(),
        "the build also refuses device names"
    );
}

/// Every file of every Block in this repo is a file a Block ships, and nothing that reaches an
/// editor, an agent or CI from a project folder is.
#[test]
fn a_block_ships_only_its_scene_firmware_readme_and_tests() {
    let blocks = repo().join("blocks");
    let mut seen = 0;
    for entry in std::fs::read_dir(&blocks).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.join("block.jsonc").is_file() {
            continue;
        }
        let mut stack = vec![dir.clone()];
        while let Some(at) = stack.pop() {
            for entry in std::fs::read_dir(&at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let rel = path
                    .strip_prefix(&dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                assert!(is_block_file(&rel), "{}", path.display());
                seen += 1;
            }
        }
    }
    assert!(seen > 100, "{seen}");
    for path in [
        "firmware/button/pins.h",
        "firmware/button/util.c",
        "firmware/button/util.cpp",
        "build/button.ino.partitions.bin",
    ] {
        assert!(is_block_file(path), "{path}");
    }
    for path in [
        ".claude/settings.json",
        ".mcp.json",
        "CLAUDE.md",
        "AGENTS.md",
        ".vscode/settings.json",
        ".github/workflows/ci.yml",
        ".envrc",
        "parts/led-5mm/part.jsonc",
        "README.md.sh",
        "firmware/LICENSE-",
        "firmware/button/sketch.yaml",
        "firmware/button/.hidden.ino",
        "firmware/a/b/c.ino",
        "build/.hex",
        "build/button.ino.elf",
        "tests/run.sh",
        "tests/sub/a.test",
        "case/part.jsonc",
        "case/case.glb",
    ] {
        assert!(!is_block_file(path), "{path}");
    }
}

/// A record or an index that holds a control character in any string or key is refused before
/// any field is read, and the message names where without echoing it.
fn registry_text_holds_no_control_character_but_newline_and_tab(registry: &Registry) {
    assert_eq!(control_char("two\nlines\tand a tab"), None);
    for c in [
        '\u{1b}', '\u{7}', '\r', '\u{0}', '\u{7f}', '\u{9b}', '\u{202e}', '\u{2066}', '\u{2028}',
    ] {
        assert_eq!(control_char(&format!("a{c}b")), Some(c), "{c:?}");
    }
    let led = registry
        .output
        .iter()
        .find(|(path, _)| path.starts_with("led-5mm@"))
        .map(|(_, bytes)| bytes.clone())
        .unwrap();
    read_item(&led).unwrap();
    let mut value: Value = serde_json::from_slice(&led).unwrap();
    value["description"] = Value::String("\u{1b}]0;title\u{7}\u{1b}[2Jred".into());
    let bytes = serde_json::to_vec(&value).unwrap();
    let message = read_item(&bytes).unwrap_err();
    assert_eq!(
        message,
        "holds a control character in `description`, and registry text holds none but newline and tab"
    );
    let mut value: Value = serde_json::from_slice(&led).unwrap();
    value["type"] = Value::String("\u{1b}[2J".into());
    let message = read_item(&serde_json::to_vec(&value).unwrap()).unwrap_err();
    assert!(!message.contains('\u{1b}'), "{message}");
    assert!(message.contains("`type`"), "{message}");

    let index = &registry.output["index.json"];
    read_index(index).unwrap();
    let mut value: Value = serde_json::from_slice(index).unwrap();
    value["items"][0]["title"] = Value::String("\u{1b}[31mred".into());
    assert_eq!(
        read_index(&serde_json::to_vec(&value).unwrap()).unwrap_err(),
        "holds a control character in `items[0].title`, and registry text holds none but newline and tab"
    );
}

fn two_builds_write_the_same_bytes(registry: &Registry) {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    registry.write(first.path()).unwrap();
    build(&repo()).unwrap().write(second.path()).unwrap();
    let a = written(first.path());
    let b = written(second.path());
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (path, bytes) in &a {
        assert!(&b[path] == bytes, "{path} differs between two builds");
    }
    assert_eq!(a.len(), registry.report.files);
}

/// Every row's record and every record's file is in the output, under the URL the row or
/// record gives, with the SHA-256 and size it gives.
fn every_url_holds_the_bytes_its_hash_names(registry: &Registry) {
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    assert_eq!(index["$schema"], INDEX_SCHEMA);
    assert_eq!(index["format"], 1);
    assert_eq!(index["name"], orbe_scene::REGISTRY);
    assert_eq!(index["homepage"], "https://orbefab.com/orbe");
    let rows = index["items"].as_array().unwrap();
    assert_eq!(rows.len(), registry.items.len());
    for row in rows {
        let url = row["url"].as_str().unwrap();
        assert_eq!(
            url,
            format!(
                "{}@{}.json",
                row["name"].as_str().unwrap(),
                row["version"].as_str().unwrap()
            )
        );
        let bytes = &registry.output[url];
        assert_eq!(row["sha256"], sha256(bytes), "{url}");
        assert_eq!(row["bytes"], bytes.len(), "{url}");
        let record: Value = serde_json::from_slice(bytes).unwrap();
        for key in ["name", "type", "version"] {
            assert_eq!(record[key], row[key], "{url} {key}");
        }
        assert_eq!(record["$schema"], ITEM_SCHEMA, "{url}");
        assert_eq!(record["format"], 1, "{url}");
        let mut listed = String::new();
        for file in record["files"].as_array().unwrap() {
            let sha = file["sha256"].as_str().unwrap();
            assert_eq!(file["url"], format!("files/{sha}"));
            let stored = &registry.output[&format!("files/{sha}")];
            assert_eq!(sha256(stored), sha, "{url} {}", file["path"]);
            assert_eq!(file["bytes"], stored.len(), "{url} {}", file["path"]);
            assert!(!file["license"].as_str().unwrap().is_empty());
            listed.push_str(&format!("{sha}  {}\n", file["path"].as_str().unwrap()));
        }
        assert_eq!(
            record["hash"],
            format!("sha256:{}", sha256(listed.as_bytes())),
            "{url}: the folder hash is over the files it lists"
        );
    }
    let block = record(&registry.output, "nano-button-led@0.4.7");
    assert_eq!(
        block["license"],
        "(MIT OR Apache-2.0) AND LGPL-2.1-or-later AND BSD-3-Clause AND GPL-3.0-or-later WITH GCC-exception-3.1"
    );
    let mut paths = Vec::new();
    for file in block["files"].as_array().unwrap() {
        assert_eq!(file["license"], block["license"], "{}", file["path"]);
        paths.push(file["path"].as_str().unwrap());
    }
    assert!(!paths.contains(&"REUSE.toml"));
    assert!(paths.contains(&"firmware/NOTICE"));
    assert!(paths.contains(&"build/button.ino.hex"));
}

fn the_repo_names_the_official_registry(registry: &Registry) {
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    assert_eq!(index["name"], "@orbefab");
    assert_eq!(index["name"], orbe_scene::REGISTRY);
}

fn a_block_depends_on_every_part_it_runs_at_the_versions_in_the_same_build(registry: &Registry) {
    let block = record(&registry.output, "nano-button-led@0.4.7");
    let deps: Vec<&str> = block["registryDependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dep| dep.as_str().unwrap())
        .collect();
    for direct in [
        "nano-board@0.3.7",
        "usb-cable-mini-b@0.1.4",
        "tactile-switch-6mm@0.2.4",
        "resistor-axial@0.2.4",
        "led-5mm@0.3.5",
    ] {
        assert!(deps.contains(&direct), "{direct} in {deps:?}");
    }
    let board = record(&registry.output, "nano-board@0.3.7");
    for through_the_board in board["registryDependencies"].as_array().unwrap() {
        assert!(deps.contains(&through_the_board.as_str().unwrap()));
    }
    assert_eq!(block["board"], "nano-board");
    assert_eq!(block["version"], "0.4.7");
}

fn the_item_schema_has_the_part_and_block_types(registry: &Registry) {
    let schema: Value = serde_json::from_slice(&registry.output[ITEM_SCHEMA]).unwrap();
    let types: Vec<&Value> = schema["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|variant| &variant["properties"]["type"]["const"])
        .collect();
    assert_eq!(types, ["part", "block"]);
}

fn every_item_is_a_part_or_a_block_of_the_repo(registry: &Registry) {
    // A file beside the folders, such as blocks/README.md, is not an item.
    let folders = |kind: &str| {
        fs::read_dir(repo().join(kind))
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().path().is_dir())
            .count()
    };
    let parts = folders("parts");
    let blocks = folders("blocks");
    let (mut p, mut b) = (0, 0);
    for item in &registry.items {
        match item {
            Item::Part(_) => p += 1,
            Item::Block(_) => b += 1,
        }
    }
    assert_eq!((p, b), (parts, blocks));
}

/// A listed part's description is a catalog line: what the part is and the numbers that
/// define it. Ratings, what is not simulated and how to wire it have their own places, so
/// the longest description holds 30 words and 200 characters.
fn a_listed_parts_description_is_one_or_two_short_sentences(registry: &Registry) {
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    let mut over = Vec::new();
    for row in index["items"].as_array().unwrap() {
        if row["type"] != "part" || row["listed"] == false {
            continue;
        }
        let name = row["name"].as_str().unwrap();
        let text = row["description"].as_str().unwrap_or_default();
        let (words, chars) = (text.split_whitespace().count(), text.chars().count());
        if words > 30 || chars > 200 {
            over.push(format!("{name}: {words} words, {chars} characters"));
        }
    }
    assert!(
        over.is_empty(),
        "every listed part's description holds at most 30 words and 200 characters:\n{}",
        over.join("\n")
    );
}

/// The catalog's ESP32-S3 chips, module and boards build with no ROM and no app image: orbe
/// carries the ROM, and the `app` and `partitions` a scene sets are the files the user built.
fn the_catalog_esp32s3_parts_build_with_no_rom_and_no_app(registry: &Registry) {
    for id in [
        "esp32s3-qfn56",
        "esp32s3r8-qfn56",
        "esp32s3-wroom-1-n16r8",
        "esp32s3-devkitc-1",
        "esp32s3-n16r8-board",
        "jc3636k718",
        "xiao-esp32s3",
    ] {
        let version = common::newest(&registry.output, id);
        let item = record(&registry.output, &format!("{id}@{version}"));
        for file in item["files"].as_array().unwrap() {
            let path = file["path"].as_str().unwrap();
            assert!(
                !path.ends_with(".bin") && !path.ends_with(".elf") && !path.starts_with("LICENSE"),
                "{id} ships {path}"
            );
        }
    }
}
