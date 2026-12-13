//! What a registry someone else serves cannot make a client do: name a URL or a file outside
//! the registry, or hand a terminal a control code.

mod common;

use std::collections::BTreeMap;

use common::third_party;
use orbe_registry::{
    Item, build, path_problem, read_index, read_item, text_problem, validate_index, validate_record,
};
use serde_json::{Value, json};

fn output() -> BTreeMap<String, Vec<u8>> {
    build(third_party().path()).unwrap().output
}

/// `index.json` with `edit` applied, as `validate_index` judges it.
fn index_with(output: &BTreeMap<String, Vec<u8>>, edit: impl Fn(&mut Value)) -> Result<(), String> {
    let mut value: Value = serde_json::from_slice(&output["index.json"]).unwrap();
    edit(&mut value);
    validate_index(&read_index(&serde_json::to_vec(&value).unwrap()).unwrap())
}

#[test]
fn an_index_names_a_registry_and_lists_ids_and_hashes() {
    let output = output();
    index_with(&output, |_| {}).unwrap();
    index_with(&output, |index| {
        index["homepage"] = json!("https://acme.example")
    })
    .unwrap();

    let refused = |edit: &dyn Fn(&mut Value), says: &str| {
        let message = index_with(&output, edit).unwrap_err();
        assert!(message.contains(says), "{message}");
    };
    refused(
        &|index| index["name"] = json!("not-a-registry"),
        "registry's name",
    );
    refused(
        &|index| index["homepage"] = json!("javascript:alert(1)"),
        "not an https URL",
    );
    refused(
        &|index| index["homepage"] = json!("http://acme.example"),
        "not an https URL",
    );
    for name in ["file:///etc/hosts?", "../../escape", "con", "index", "Lamp"] {
        refused(
            &|index| {
                let row = &mut index["items"][0];
                row["name"] = json!(name);
                row["url"] = json!(format!("{name}@{}.json", row["version"].as_str().unwrap()));
            },
            "which is not an id",
        );
    }
    for sha256 in [
        "../../secret",
        "A".repeat(64).as_str(),
        "a".repeat(63).as_str(),
    ] {
        refused(
            &|index| index["items"][0]["sha256"] = json!(sha256),
            "not 64 lowercase hex digits",
        );
    }
}

#[test]
fn a_record_names_an_id_a_folder_hash_and_hex_file_hashes() {
    let output = output();
    let bytes = &output["lamp@1.2.0.json"];
    read_item(bytes).unwrap();
    let with = |field: &str, to: &str| {
        let mut value: Value = serde_json::from_slice(bytes).unwrap();
        value[field] = json!(to);
        read_item(&serde_json::to_vec(&value).unwrap()).unwrap_err()
    };
    for name in ["../lamp", "con", "file:///etc/hosts"] {
        assert!(with("name", name).contains("which is not an id"), "{name}");
    }
    for hash in ["sha256:../../x", "lamp", "a".repeat(64).as_str()] {
        assert!(with("hash", hash).contains("a folder hash is"), "{hash}");
    }

    let Item::Part(part) = read_item(bytes).unwrap() else {
        panic!("lamp is a part");
    };
    let mut files = part.head.files.clone();
    validate_record(&files, None, "").unwrap();
    files[0].sha256 = "../../secret".into();
    files[0].url = "files/../../secret".into();
    let message = validate_record(&files, None, "").unwrap_err();
    assert!(message.contains("not 64 lowercase hex digits"), "{message}");
}

#[test]
fn a_device_name_with_spaces_before_its_dot_is_refused() {
    for path in ["con .txt", "aux  .jsonc", "firmware/NUL .c", "com1 "] {
        assert!(path_problem(path).is_some(), "{path:?}");
    }
    assert_eq!(path_problem("cone .txt"), None);
}

#[test]
fn every_text_file_a_project_gets_is_checked_whatever_the_case_of_its_extension() {
    let escape = "say \u{1b}[2J hi\n";
    for path in [
        "README.MD",
        "part.JSONC",
        "notes.Json",
        "firmware/NOTICE",
        "firmware/app/app.ino",
        "firmware/app/app.H",
        "firmware/app/lib.c",
        "firmware/app/lib.cpp",
        "tests/run.TEST",
    ] {
        let problem = text_problem(path, escape.as_bytes());
        assert!(
            problem.is_some_and(|p| p.contains("control character")),
            "{path}"
        );
        let clean = b"{ \"a\": \"plain\ttext\" }\n";
        assert_eq!(text_problem(path, clean), None, "{path}");
    }
    assert!(text_problem("firmware/app/app.ino", b"\xff\xfe").is_some());
}

#[test]
fn a_licence_may_hold_form_feeds_and_no_other_control_character() {
    let pages = "GNU LESSER GENERAL PUBLIC LICENSE\n\u{c}\n  0. Additional Definitions.\n";
    for path in ["firmware/LICENSE-runtime", "LICENSE-rom", "LICENSE"] {
        assert_eq!(text_problem(path, pages.as_bytes()), None, "{path}");
        for hostile in ["\u{1b}[2J", "\u{9b}31m", "a\rb", "\u{7}", "\u{202e}"] {
            let text = format!("{pages}{hostile}\n");
            let problem = text_problem(path, text.as_bytes());
            assert!(
                problem.is_some_and(|p| p.contains("control character")),
                "{path} {hostile:?}"
            );
        }
        assert!(text_problem(path, b"\xff\xfe").is_some(), "{path}");
    }
    for path in [
        "README.md",
        "firmware/NOTICE",
        "firmware/app/app.ino",
        "LICENSE-notes.md",
    ] {
        let problem = text_problem(path, pages.as_bytes());
        assert!(
            problem.is_some_and(|p| p.contains("control character")),
            "{path}"
        );
    }
}

#[test]
fn a_json_file_that_does_not_parse_is_refused_before_its_escapes_hide() {
    let problem = text_problem("part.jsonc", br#"{ "a": "\u001b[31m" "#).unwrap();
    assert!(problem.starts_with("is not JSON"), "{problem}");
    let problem = text_problem("part.jsonc", br#"{ "a": "\u001b[31m" }"#).unwrap();
    assert!(problem.contains("control character"), "{problem}");
    assert_eq!(
        text_problem("part.jsonc", b"{ // a note\n \"a\": 1, }\n"),
        None
    );
}

/// A key written twice is read as its first value by orbe's part reader and as its last by
/// other JSON readers, so a check that read the other one passed what orbe then printed.
/// orbe's reader reads the text here too, and refuses a key written twice.
#[test]
fn a_json_key_written_twice_is_refused() {
    let hidden = br#"{ "ratings": { "power": { "value": 0.25, "unit": "\u001b[31mPWNED\u001b[0m" } }, "ratings": {} }"#;
    for path in [
        "part.jsonc",
        "extra.jsonc",
        "notes.JSON",
        "firmware/app/data.json",
    ] {
        let problem = text_problem(path, hidden).unwrap();
        assert_eq!(
            problem, "is not JSON orbe reads: line 1: `ratings` is listed twice",
            "{path}"
        );
    }
    let key = br#"{ "\u001b[2J": 1, "\u001b[2J": 2 }"#;
    let problem = text_problem("part.jsonc", key).unwrap();
    assert!(!problem.chars().any(char::is_control), "{problem:?}");
    assert_eq!(
        text_problem("part.jsonc", br#"{ "a": { "b": 1 }, "c": { "b": 2 } }"#),
        None
    );
}

/// Every file but a model, an image or a firmware image is text, whatever its name, so one
/// whose name no list knows yet still gets the check.
#[test]
fn every_file_but_a_binary_one_is_checked_as_text() {
    let escape = "say \u{1b}[2J hi\n";
    for path in [
        "REUSE.toml",
        "NOTICE-hello",
        "notice",
        "license",
        "LICENSE.txt",
        "License-Rom",
        "COPYING",
        "notes.txt",
        "model.py",
        "a.yaml",
        "firmware/app/app.S",
        "Makefile",
    ] {
        let problem = text_problem(path, escape.as_bytes());
        assert!(
            problem.is_some_and(|p| p.contains("control character")),
            "{path}"
        );
        assert!(text_problem(path, b"\xff\xfe").is_some(), "{path}");
    }
}

/// A file is binary when its bytes are: not UTF-8, starting as a model, a print file, an image, a ROM or an
/// ESP32 image starts, under that kind's extension. A file named `.glb`, `.bin` or `.hex` whose
/// bytes read as text is text, since a part param can read any file `"as": "text"`, and an
/// Intel HEX image is text, with a carriage return before each newline.
#[test]
fn a_file_is_binary_by_its_bytes_and_text_otherwise() {
    let escape = "say \u{1b}[2J hi\n";
    for path in [
        "led.glb",
        "LED.GLB",
        "rom.elf",
        "build/app.ino.hex",
        "build/app.ino.bin",
        "card.png",
        "card.JPG",
        "case/case.3mf",
    ] {
        let problem = text_problem(path, escape.as_bytes());
        assert!(
            problem.is_some_and(|p| p.contains("control character")),
            "{path}"
        );
        assert!(text_problem(path, b"\xff\xfe\r\n").is_some(), "{path}");
    }
    let hex = b":100000000C9435000C945D000C945D000C945D0024\r\n:00000001FF\r\n";
    assert_eq!(text_problem("build/app.ino.hex", hex), None);
    assert_eq!(text_problem("build/app.ino.hex", b":00000001FF\n"), None);
    let problem = text_problem("build/app.ino.hex", b":00000001FF\r\x1b[2J\r\n").unwrap();
    assert!(problem.contains("control character"), "{problem}");

    let glb = b"glTF\x02\x00\x00\x00\xff\xfe\x1b[2J";
    let rom = b"\x7fELF\x01\x01\x01\x00\xff\x1b[2J";
    let app = b"\xe9\x06\x02\x2f\x1b[2J";
    let table = b"\xaa\x50\x01\x02\x1b[2J";
    let png = b"\x89PNG\r\n\x1a\n\x1b[2J";
    let print = b"PK\x03\x04\x14\x00\xff\x1b[2J";
    for (path, bytes) in [
        ("model.glb", &glb[..]),
        ("case/case.3mf", print),
        ("CASE.3MF", print),
        ("MODEL.GLB", glb),
        ("esp32s3_rom.elf", rom),
        ("build/app.ino.bin", app),
        ("build/app.ino.partitions.bin", table),
        ("card.png", png),
    ] {
        assert_eq!(text_problem(path, bytes), None, "{path}");
    }
    // The bytes and the name must agree, so text under a binary name, or a binary start
    // under a text name, is read as text.
    for (path, bytes) in [
        ("README.md", &png[..]),
        ("firmware/app/app.ino", app),
        ("build/app.ino.hex", app),
        ("model.bin", glb),
        ("part.jsonc", rom),
        ("case.zip", print),
        ("case.3mf", glb),
    ] {
        assert!(text_problem(path, bytes).is_some(), "{path}");
    }
}

/// Unicode's format characters and its line and paragraph separators reorder or hide text,
/// as a right-to-left override does in a source file, so they are refused wherever a control
/// character is.
#[test]
fn a_format_character_or_a_separator_is_refused_as_a_control_character_is() {
    for c in [
        '\u{202e}',
        '\u{202a}',
        '\u{2066}',
        '\u{2069}',
        '\u{200b}',
        '\u{200f}',
        '\u{2028}',
        '\u{2029}',
        '\u{feff}',
        '\u{ad}',
        '\u{e0001}',
    ] {
        let text = format!("int ok = 1; // {c} done\n");
        for path in ["firmware/app/app.ino", "README.md", "LICENSE"] {
            let problem = text_problem(path, text.as_bytes());
            assert!(
                problem.is_some_and(|p| p.contains("control character")),
                "{path} {c:?}"
            );
        }
        let escaped = format!(r#"{{ "summary": "\u{:04x}" }}"#, c as u32 & 0xffff);
        if (c as u32) < 0x10000 {
            assert!(
                text_problem("part.jsonc", escaped.as_bytes()).is_some(),
                "{c:?}"
            );
        }
        assert!(path_problem(&format!("a{c}b.txt")).is_some(), "{c:?}");
    }
    assert_eq!(
        text_problem("README.md", "caf\u{e9} \u{2014} \u{2264} 5 V\n".as_bytes()),
        None
    );
}

/// An index row or a record that writes a key twice was checked as its last value and read as
/// its first, so a first value holding an escaped ESC reached the terminal in a serde message.
/// The bytes are read once now, a key written twice is refused, also when an escape spells it,
/// and no message echoes a control character.
#[test]
fn an_index_or_a_record_that_writes_a_key_twice_is_refused() {
    let output = output();
    let index = String::from_utf8(output["index.json"].clone()).unwrap();
    let record = String::from_utf8(output["lamp@1.2.0.json"].clone()).unwrap();
    for (key, twice) in [
        (
            r#""type":"#,
            r#""type": "\u001b[31mPWNED\u001b[0m", "type":"#,
        ),
        (r#""type":"#, r#""\u0074ype": "\u001b[31mPWNED", "type":"#),
    ] {
        assert!(index.contains(key));
        let hostile = index.replacen(key, twice, 1);
        let message = read_index(hostile.as_bytes()).unwrap_err();
        assert!(message.contains("`type` is listed twice"), "{message}");
        assert!(!message.chars().any(char::is_control), "{message:?}");
    }
    let key = r#""registryDependencies":"#;
    assert!(record.contains(key));
    let hostile = record.replacen(
        key,
        r#""registryDependencies": ["\u001b[31mX\u001b[0m"], "registryDependencies":"#,
        1,
    );
    let message = read_item(hostile.as_bytes()).unwrap_err();
    assert!(
        message.contains("`registryDependencies` is listed twice"),
        "{message}"
    );
    assert!(!message.chars().any(char::is_control), "{message:?}");
    let hostile = record.replacen(
        key,
        r#""\u001b[2J": 1, "\u001b[2J": 2, "registryDependencies":"#,
        1,
    );
    let message = read_item(hostile.as_bytes()).unwrap_err();
    assert!(!message.chars().any(char::is_control), "{message:?}");
    read_item(record.as_bytes()).unwrap();
}

/// A file of many keys is read in time in step with its size. The duplicate check scanned every
/// key before each one, so this took 84 seconds in a debug build. It takes about one alone, and
/// the limit leaves room for a machine running every test at once.
#[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
#[test]
fn a_file_of_many_keys_is_read_in_time_in_step_with_its_size() {
    let keys: Vec<String> = (0..50_000).map(|i| format!("\"k{i}\": {i}")).collect();
    let many = format!("{{ {} }}", keys.join(", "));
    let twice: Vec<String> = (0..25_000)
        .flat_map(|i| [format!("\"k{i}\": 1"), format!("\"k{i}\": 2")])
        .collect();
    let twice = format!("{{ {} }}", twice.join(", "));
    let started = std::time::Instant::now();
    assert_eq!(text_problem("extra.jsonc", many.as_bytes()), None);
    assert_eq!(text_problem("extra.json", many.as_bytes()), None);
    let problem = text_problem("extra.jsonc", twice.as_bytes()).unwrap();
    assert!(problem.contains("`k0` is listed twice"), "{problem}");
    let message = read_item(twice.as_bytes()).unwrap_err();
    assert!(message.contains("`k0` is listed twice"), "{message}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
}

/// A TOML string can escape a control character, as JSON can, and a `REUSE.toml` licence
/// reaches a card.
#[test]
fn a_toml_file_that_escapes_a_control_character_or_does_not_parse_is_refused() {
    let escaped = b"version = 1\n[[annotations]]\npath = \"x\"\nSPDX-License-Identifier = \"\\u001b[31mMIT\"\n";
    let problem = text_problem("REUSE.toml", escaped).unwrap();
    assert!(problem.contains("control character"), "{problem}");
    let key = b"version = 1\n\"\\u001b[2J\" = 1\n";
    let problem = text_problem("REUSE.toml", key).unwrap();
    assert!(problem.contains("control character in a key"), "{problem}");
    let problem = text_problem("REUSE.toml", b"version = \n").unwrap();
    assert!(problem.starts_with("is not TOML"), "{problem}");
    assert_eq!(
        text_problem(
            "REUSE.toml",
            b"version = 1\n[[annotations]]\npath = \"x\"\nSPDX-License-Identifier = \"MIT\"\n"
        ),
        None
    );
}
