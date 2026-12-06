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
        for hostile in ["\u{1b}[2J", "\u{9b}31m", "\r", "\u{7}"] {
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
