//! The registry this repo's `parts/` and `blocks/` build into, and registries of other folders.

mod common;

use std::fs;

use common::{LAMP, MANIFEST, invalid, put, record, repo, sha256, third_party, written};
use orbe_registry::{Error, INDEX_SCHEMA, ITEM_SCHEMA, Item, LARGE, Why, build};
use orbe_scene::{Code, Diagnostic};
use serde_json::Value;

/// A small registry names its part and its Block, and stores the part file by hash.
#[test]
fn a_third_party_part_and_block_are_the_registry() {
    let src = third_party();
    let registry = build(src.path()).unwrap();
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    assert_eq!(index["name"], "@acme");
    let names: Vec<String> = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!(
                "{}@{}",
                row["name"].as_str().unwrap(),
                row["version"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(names, ["lamp@1.2.0", "lamp-demo@0.1.0"]);
    let lamp = record(&registry.output, "lamp@1.2.0");
    assert_eq!(lamp["type"], "part");
    assert_eq!(lamp["title"], "Lamp");
    assert!(
        lamp["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == "part.jsonc")
    );
    let block = record(&registry.output, "lamp-demo@0.1.0");
    assert_eq!(block["type"], "block");
    assert_eq!(block["board"], "lamp");
    assert!(
        block["registryDependencies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|dep| dep == "lamp@1.2.0")
    );
    assert!(
        registry
            .output
            .keys()
            .any(|path| path.starts_with("files/"))
    );
    assert!(registry.output.contains_key(ITEM_SCHEMA));
    assert!(registry.output.contains_key(INDEX_SCHEMA));
}

#[test]
fn two_builds_write_the_same_bytes() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let once = build(&repo()).unwrap();
    once.write(first.path()).unwrap();
    build(&repo()).unwrap().write(second.path()).unwrap();
    let a = written(first.path());
    let b = written(second.path());
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (path, bytes) in &a {
        assert!(&b[path] == bytes, "{path} differs between two builds");
    }
    assert_eq!(a.len(), once.report.files);
}

/// Every row's record and every record's file is in the output, under the URL the row or
/// record gives, with the SHA-256 and size it gives.
#[test]
fn every_url_holds_the_bytes_its_hash_names() {
    let registry = build(&repo()).unwrap();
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
    let block = record(&registry.output, "nano-button-led@0.4.4");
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

#[test]
fn the_repo_names_the_official_registry() {
    let registry = build(&repo()).unwrap();
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    assert_eq!(index["name"], "@orbefab");
    assert_eq!(index["name"], orbe_scene::REGISTRY);
}

#[test]
fn a_block_depends_on_every_part_it_runs_at_the_versions_in_the_same_build() {
    let registry = build(&repo()).unwrap();
    let block = record(&registry.output, "nano-button-led@0.4.4");
    let deps: Vec<&str> = block["registryDependencies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|dep| dep.as_str().unwrap())
        .collect();
    for direct in [
        "nano-board@0.3.4",
        "usb-cable-mini-b@0.1.1",
        "tactile-switch-6mm@0.2.3",
        "resistor-axial@0.2.3",
        "led-5mm@0.3.4",
    ] {
        assert!(deps.contains(&direct), "{direct} in {deps:?}");
    }
    let board = record(&registry.output, "nano-board@0.3.4");
    for through_the_board in board["registryDependencies"].as_array().unwrap() {
        assert!(deps.contains(&through_the_board.as_str().unwrap()));
    }
    assert_eq!(block["board"], "nano-board");
    assert_eq!(block["version"], "0.4.4");
}

#[test]
fn the_item_schema_has_the_part_and_block_types() {
    let registry = build(&repo()).unwrap();
    let schema: Value = serde_json::from_slice(&registry.output[ITEM_SCHEMA]).unwrap();
    let types: Vec<&Value> = schema["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|variant| &variant["properties"]["type"]["const"])
        .collect();
    assert_eq!(types, ["part", "block"]);
}

#[test]
fn another_folder_of_parts_and_blocks_builds_and_counts_what_it_lacks() {
    let src = third_party();
    let registry = build(src.path()).unwrap();
    let names: Vec<String> = registry.items.iter().map(Item::address).collect();
    assert_eq!(names, ["lamp@1.2.0", "lamp-demo@0.1.0"]);
    let index: Value = serde_json::from_slice(&registry.output["index.json"]).unwrap();
    assert_eq!(index["name"], "@acme");
    assert!(index.get("homepage").is_none());
    let block = record(&registry.output, "lamp-demo@0.1.0");
    assert_eq!(
        block["registryDependencies"],
        serde_json::json!(["lamp@1.2.0"])
    );
    let lamp = record(&registry.output, "lamp@1.2.0");
    for absent in ["description", "categories", "docs", "buy", "usedBy"] {
        assert!(lamp.get(absent).is_none(), "{absent}");
    }
    assert_eq!(lamp["license"], "MIT");

    let report = &registry.report;
    assert_eq!((report.parts, report.blocks), (1, 1));
    let parts = &report.missing.parts;
    assert_eq!(
        [
            parts.parts,
            parts.description,
            parts.categories,
            parts.docs,
            parts.datasheet_url,
            parts.buy
        ],
        [1; 6]
    );
    let blocks = &report.missing.blocks;
    assert_eq!(
        [blocks.blocks, blocks.description, blocks.categories],
        [1; 3]
    );
    assert_eq!(
        report.warnings(),
        [
            "1 parts: 1 lack a description, 1 lack categories, 1 lack a datasheet, 1 lack a datasheet url, 1 lack buy",
            "1 Blocks: 1 lack a description, 1 lack categories",
        ]
    );
    let out = src.path().join("out");
    registry.write(&out).unwrap();
    assert_eq!(written(&out).len(), report.files);
    assert_eq!(
        registry.write(&out),
        Err(Error::NotEmpty(out.clone())),
        "a second write into the same folder"
    );
    let siblings: Vec<String> = fs::read_dir(src.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        siblings.iter().all(|name| !name.contains("partial")),
        "the staging folder is gone: {siblings:?}"
    );
    let empty = src.path().join("empty");
    fs::create_dir(&empty).unwrap();
    registry.write(&empty).unwrap();
    assert_eq!(
        written(&empty),
        written(&out),
        "an empty folder takes a registry"
    );
}

#[test]
fn build_output_in_a_part_folder_is_not_in_the_registry() {
    let src = third_party();
    let bytecode = "bytecode";
    let cached = "cached";
    put(src.path(), "parts/lamp/a.pyc", bytecode);
    put(
        src.path(),
        "parts/lamp/__pycache__/lamp.cpython-312.pyc",
        cached,
    );
    put(src.path(), "parts/lamp/notes.txt", "an author file");
    let registry = build(src.path()).unwrap();
    let lamp = record(&registry.output, "lamp@1.2.0");
    let paths: Vec<&str> = lamp["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, vec!["notes.txt", "part.jsonc"]);
    assert!(
        !registry
            .output
            .contains_key(&format!("files/{}", sha256(bytecode.as_bytes())))
    );
    assert!(
        !registry
            .output
            .contains_key(&format!("files/{}", sha256(cached.as_bytes())))
    );
}

#[test]
fn a_hidden_or_large_file_is_named_in_the_warnings() {
    let src = third_party();
    put(src.path(), "parts/lamp/.env", "TOKEN=secret");
    put(
        src.path(),
        "parts/lamp/model.glb",
        &"x".repeat(LARGE as usize + 1),
    );
    let registry = build(src.path()).unwrap();
    let notices: Vec<(&str, &str, Why)> = registry
        .report
        .notices
        .iter()
        .map(|n| (n.item.as_str(), n.path.as_str(), n.why))
        .collect();
    assert_eq!(
        notices,
        [
            ("lamp@1.2.0", ".env", Why::Hidden),
            ("lamp@1.2.0", "model.glb", Why::Large)
        ]
    );
    let warnings = registry.report.warnings();
    assert!(
        warnings.contains(&"lamp@1.2.0 publishes the hidden file `.env`, since a file in an item's folder is published unless it is build output".to_string()),
        "{warnings:?}"
    );
    assert!(
        warnings
            .contains(&"lamp@1.2.0 publishes `model.glb`, 1000001 bytes, over 1 MB".to_string()),
        "{warnings:?}"
    );
}

#[test]
fn two_parts_with_one_files_bytes_store_it_once() {
    let src = tempfile::tempdir().unwrap();
    put(src.path(), "registry.jsonc", common::MANIFEST);
    let glb = "binary model bytes";
    for id in ["lamp", "lamp-red"] {
        put(
            src.path(),
            &format!("parts/{id}/part.jsonc"),
            &LAMP.replace("\"lamp\"", &format!("\"{id}\"")),
        );
        put(src.path(), &format!("parts/{id}/lamp.glb"), glb);
    }
    let registry = build(src.path()).unwrap();
    assert_eq!(registry.report.listed, 4);
    assert_eq!(registry.report.stored, 3);
    let stored = format!("files/{}", sha256(glb.as_bytes()));
    assert_eq!(registry.output[&stored], glb.as_bytes());
    for address in ["lamp@1.2.0", "lamp-red@1.2.0"] {
        let lamp = record(&registry.output, address);
        let urls: Vec<&Value> = lamp["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| &file["url"])
            .collect();
        assert!(urls.contains(&&Value::from(stored.as_str())), "{address}");
    }
}

#[test]
fn a_block_whose_parts_are_not_in_the_registry_does_not_build() {
    let src = third_party();
    put(
        src.path(),
        "blocks/lamp-demo/scene.jsonc",
        r#"{ "format": 1, "parts": { "l1": { "type": "lamp" }, "r1": { "type": "resistor-axial" } } }"#,
    );
    let message = invalid(src.path());
    assert!(
        message.contains("`resistor-axial`, which this registry lacks"),
        "{message}"
    );
    put(
        src.path(),
        "blocks/lamp-demo/scene.jsonc",
        r#"{ "format": 1, "parts": { "l1": { "type": "@acme/lamp" } } }"#,
    );
    let found = match build(src.path()) {
        Err(Error::Check(found)) => found,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the build accepted a Block that names `@acme/lamp`"),
    };
    assert_eq!(
        found,
        vec![Diagnostic {
            code: Code::Type,
            file: "blocks/lamp-demo/scene.jsonc".into(),
            line: 1,
            column: 43,
            message: "this orbe reads the @orbefab registry only".into(),
            hint: "name the part by its id, as \"type\": \"lamp\", or a part of your own by its folder, as \"type\": \"./lamp\""
                .into(),
            refs: Vec::new(),
        }]
    );
}

#[test]
fn one_name_names_one_item() {
    let src = third_party();
    put(src.path(), "blocks/lamp/block.jsonc", "{}");
    assert!(invalid(src.path()).contains("both a part and a Block"));

    let src = third_party();
    put(
        src.path(),
        "parts/lamp/part.jsonc",
        &LAMP.replace("\"lamp\"", "\"bulb\""),
    );
    assert!(invalid(src.path()).contains("names `bulb`"));
}

#[test]
fn a_part_that_uses_a_version_the_registry_lacks_does_not_build() {
    let src = third_party();
    put(
        src.path(),
        "parts/lamp-pair/part.jsonc",
        r#"{ "format": 1, "part": "lamp-pair", "version": "0.1.0", "title": "Two lamps", "license": "MIT", "uses": { "lamp": "1.0.0" }, "parts": { "a": { "type": "lamp" } } }"#,
    );
    assert!(invalid(src.path()).contains("uses `lamp@1.0.0`, which these parts lack"));
}

/// A part that lists a part it is built from as `@acme/lamp` is refused by the reader `orbe
/// check` runs, with the finding a `type` that names it gets.
#[test]
fn a_part_that_uses_another_registry_does_not_build() {
    let src = third_party();
    put(
        src.path(),
        "parts/lamp-pair/part.jsonc",
        r#"{ "format": 1, "part": "lamp-pair", "version": "0.1.0", "title": "Two lamps", "license": "MIT", "uses": { "@acme/lamp": "1.2.0" }, "parts": { "a": { "type": "lamp" } } }"#,
    );
    let found = match build(src.path()) {
        Err(Error::Check(found)) => found,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the build accepted a part that uses `@acme/lamp`"),
    };
    assert_eq!(
        found,
        vec![Diagnostic {
            code: Code::Type,
            file: "parts/lamp-pair/part.jsonc".into(),
            line: 1,
            column: 107,
            message: "this orbe reads the @orbefab registry only".into(),
            hint: "name the part by its id, as \"uses\": { \"lamp\": \"1.2.0\" }".into(),
            refs: Vec::new(),
        }]
    );
}

/// Whether this volume treats `a` and `A` as one name.
fn volume_folds_case() -> bool {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("orbe-case-a"), b"a").unwrap();
    fs::metadata(dir.path().join("orbe-case-A")).is_ok()
}

/// Each probe is a source a registry must refuse, with what its message names.
#[test]
fn the_build_refuses_what_a_client_could_not_trust() {
    type Change = dyn Fn(&std::path::Path);
    let probes: [(&str, &Change, &str); 15] = [
        (
            "a version with a sign and a leading zero",
            &|src| {
                put(
                    src,
                    "parts/lamp/part.jsonc",
                    &LAMP.replace("1.2.0", "+01.2.3"),
                )
            },
            "no version of the form `0.1.0`",
        ),
        (
            "a Block version with a leading zero",
            &|src| {
                put(
                    src,
                    "blocks/lamp-demo/block.jsonc",
                    r#"{ "format": 1, "block": "lamp-demo", "version": "0.01.0", "title": "A lamp", "board": "lamp", "license": "MIT" }"#,
                )
            },
            "no version of the form `0.1.0`",
        ),
        (
            "a part with no licence",
            &|src| {
                put(
                    src,
                    "parts/lamp/part.jsonc",
                    &LAMP.replace("  \"license\": \"MIT\",\n", ""),
                )
            },
            "`lamp` part.jsonc has no `license`",
        ),
        (
            "a part that names a path",
            &|src| {
                put(
                    src,
                    "parts/lamp/part.jsonc",
                    &LAMP.replace("\"part\": \"lamp\"", "\"part\": \"../../evil\""),
                )
            },
            "names `../../evil`",
        ),
        (
            "a part named index",
            &|src| {
                put(
                    src,
                    "parts/index/part.jsonc",
                    &LAMP.replace("\"lamp\"", "\"index\""),
                )
            },
            "`index` is reserved",
        ),
        (
            "a Block named con",
            &|src| put(src, "blocks/con/block.jsonc", "{}"),
            "`con` is reserved",
        ),
        (
            "a folder that is not an id",
            &|src| put(src, "parts/Bulb/part.jsonc", LAMP),
            "parts/Bulb is not an id",
        ),
        (
            "a file name with a colon",
            &|src| put(src, "parts/lamp/a:b.txt", ""),
            "parts/lamp/a:b.txt has a backslash",
        ),
        (
            "a file name with a backslash",
            &|src| put(src, "parts/lamp/a\\b.txt", ""),
            "has a backslash",
        ),
        (
            "a file named for a Windows device",
            &|src| put(src, "parts/lamp/firmware/aux.c", ""),
            "parts/lamp/firmware/aux.c has a name Windows keeps for a device",
        ),
        (
            "a file name ending in a dot",
            &|src| put(src, "parts/lamp/notes.", ""),
            "ends in a dot or a space",
        ),
        (
            "two files one case apart",
            &|src| {
                put(src, "parts/lamp/README.md", "");
                put(src, "parts/lamp/readme.md", "");
            },
            "which are one file on a disk that ignores case",
        ),
        (
            "two folders one case apart",
            &|src| {
                put(src, "parts/lamp/a/x.txt", "");
                put(src, "parts/lamp/A/y.txt", "");
            },
            "parts/lamp holds `A/y.txt` and `a/x.txt`, and a disk that ignores case holds the folder `A/` and the folder `a/` at one name",
        ),
        (
            "no manifest",
            &|src| fs::remove_file(src.join("registry.jsonc")).unwrap(),
            "has no registry.jsonc",
        ),
        (
            "a manifest whose name is not @<id>",
            &|src| put(src, "registry.jsonc", r#"{ "format": 1, "name": "acme" }"#),
            "a registry's name is `@` and an id",
        ),
    ];
    let folds_case = volume_folds_case();
    for (what, change, says) in probes {
        // `readme.md` is the same file as `README.md` on a volume that ignores case.
        if folds_case && what == "two files one case apart" {
            continue;
        }
        let src = third_party();
        change(src.path());
        let message = match build(src.path()) {
            Err(Error::Invalid(message)) => message,
            Err(other) => panic!("{what}: {other}"),
            Ok(_) => panic!("{what}: the build accepted it"),
        };
        assert!(message.contains(says), "{what}: {message}");
    }
}

/// The build checked a part's own files for paths one disk that ignores case holds at one
/// name, but not beside the copies of the parts it nests in `parts/`, so it built a part
/// `orbe add` then refused. It refuses that part now, as `orbe add` does, and a part that
/// ships its own copy of a part it uses too, whether the part names it in `uses` or only
/// places it.
#[test]
fn a_part_whose_files_and_nested_copies_collide_does_not_build() {
    let placed = r#"{ "format": 1, "part": "lamp-pair", "version": "0.1.0", "title": "Two lamps", "license": "MIT", "parts": { "a": { "type": "lamp" } } }"#;
    let used = r#"{ "format": 1, "part": "lamp-pair", "version": "0.1.0", "title": "Two lamps", "license": "MIT", "uses": { "lamp": "1.2.0" }, "parts": { "a": { "type": "lamp" } } }"#;
    for (part, file, says) in [
        (
            used,
            "PARTS",
            "`lamp-pair` would lay out `parts/lamp-pair/PARTS` and `parts/lamp-pair/parts/lamp/part.jsonc`, and a disk that ignores case holds the file `PARTS` and the folder `parts/` at one name",
        ),
        (
            used,
            "parts/lamp/part.jsonc",
            "`lamp-pair` would lay out `parts/lamp-pair/parts/lamp/part.jsonc` twice",
        ),
        (
            placed,
            "PARTS",
            "`lamp-pair` would lay out `parts/lamp-pair/PARTS` and `parts/lamp-pair/parts/lamp/part.jsonc`, and a disk that ignores case holds the file `PARTS` and the folder `parts/` at one name",
        ),
    ] {
        let src = third_party();
        put(src.path(), "parts/lamp-pair/part.jsonc", part);
        assert!(build(src.path()).is_ok(), "{file}: the pair alone builds");
        put(src.path(), &format!("parts/lamp-pair/{file}"), LAMP);
        let message = match build(src.path()) {
            Err(Error::Invalid(message)) => message,
            Err(other) => panic!("{file}: {other}"),
            Ok(_) => panic!("{file}: the build accepted it"),
        };
        assert_eq!(message, says, "{file}");
    }
}

/// `unlisted` hides a part without changing its record. A part file's `listed` field does not
/// hide it, and an id that is not a part is an error that names it.
#[test]
fn unlisted_hides_a_part_and_the_part_file_does_not() {
    let src = third_party();
    let offered = build(src.path()).unwrap();
    let offered_record = offered.output["lamp@1.2.0.json"].clone();

    put(
        src.path(),
        "registry.jsonc",
        r#"{ "format": 1, "name": "@acme", "unlisted": ["lamp"] }"#,
    );
    let hidden = build(src.path()).unwrap();
    assert_eq!(hidden.output["lamp@1.2.0.json"], offered_record);
    let index: Value = serde_json::from_slice(&hidden.output["index.json"]).unwrap();
    let lamp = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "lamp")
        .unwrap();
    assert_eq!(lamp["listed"], serde_json::json!(false));

    put(src.path(), "registry.jsonc", MANIFEST);
    put(
        src.path(),
        "parts/lamp/part.jsonc",
        &LAMP.replace(
            "\"version\": \"1.2.0\"",
            "\"version\": \"1.2.0\", \"listed\": false",
        ),
    );
    let flagged = build(src.path()).unwrap();
    let record: Value = serde_json::from_slice(&flagged.output["lamp@1.2.0.json"]).unwrap();
    assert!(record.get("listed").is_none(), "{record}");
    let index: Value = serde_json::from_slice(&flagged.output["index.json"]).unwrap();
    let lamp = index["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "lamp")
        .unwrap();
    assert!(lamp.get("listed").is_none(), "{lamp}");

    put(
        src.path(),
        "registry.jsonc",
        r#"{ "format": 1, "name": "@acme", "unlisted": ["missing"] }"#,
    );
    let message = match build(src.path()) {
        Err(Error::Invalid(message)) => message,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the build accepted an id that is not a part"),
    };
    assert!(message.contains("names `missing`"), "{message}");
}

/// A required param with no example is refused at that param's key. The in-memory scene's
/// missing-param line is not the finding a part author sees.
#[test]
fn a_required_param_with_no_example_is_refused_at_that_param() {
    let part = r#"{
  "format": 1,
  "part": "lamp",
  "version": "1.2.0",
  "title": "Lamp",
  "license": "MIT",
  "pins": { "a": [1], "b": [2] },
  "params": { "resistance": { "unit": "ohm", "required": true, "sets": "/resistance" } },
  "model": {
    "kind": "resistor",
    "resistance": { "value": 220, "unit": "ohm", "source": "user" },
    "ratings": { "power": null }
  }
}
"#;
    let src = third_party();
    put(src.path(), "parts/lamp/part.jsonc", part);
    fs::remove_dir_all(src.path().join("blocks")).unwrap();
    let at = part.find("\"resistance\"").unwrap();
    let before = &part[..at];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[line_start..].chars().count() + 1;
    let found = match build(src.path()) {
        Err(Error::Check(found)) => found,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the build accepted a required param with no example"),
    };
    assert_eq!(
        found,
        vec![Diagnostic {
            code: Code::Param,
            file: "parts/lamp/part.jsonc".into(),
            line,
            column,
            message: "required param `resistance` has no `example`".into(),
            hint: "add \"example\" with a value a scene could set".into(),
            refs: Vec::new(),
        }]
    );
}

#[test]
fn step_that_does_not_divide_range_is_refused_at_registry_build() {
    for step in ["0.3", "2"] {
        let part = format!(
            r#"{{
  "format": 8,
  "part": "lamp",
  "version": "1.2.0",
  "title": "Lamp",
  "license": "MIT",
  "pins": {{ "a": [1], "b": [2] }},
  "params": {{
    "resistance": {{ "unit": "ohm", "min": 0.1, "max": 0.9, "step": {step}, "default": 0.1, "sets": "/resistance" }}
  }},
  "model": {{
    "kind": "resistor",
    "resistance": {{ "value": 0.1, "unit": "ohm", "source": "user" }},
    "ratings": {{ "power": null }}
  }}
}}
"#
        );
        let src = third_party();
        put(src.path(), "parts/lamp/part.jsonc", &part);
        fs::remove_dir_all(src.path().join("blocks")).unwrap();
        let found = match build(src.path()) {
            Err(Error::Check(found)) => found,
            Err(other) => panic!("step {step}: {other}"),
            Ok(_) => panic!("step {step}: the build accepted a step that does not divide 0.1..0.9"),
        };
        assert!(
            found.iter().any(|d| d.code == Code::Param
                && d.file == "parts/lamp/part.jsonc"
                && d.message.contains("resistance")
                && d.message.contains("0.1")
                && d.message.contains("0.9")
                && d.message.contains(step)),
            "step {step}: {found:#?}"
        );
    }

    // A step that divides the range (0.02..4 step 0.01) still builds cleanly.
    let valid = r#"{
  "format": 8,
  "part": "lamp",
  "version": "1.2.0",
  "title": "Lamp",
  "license": "MIT",
  "pins": { "a": [1], "b": [2] },
  "params": {
    "resistance": { "unit": "ohm", "min": 0.02, "max": 4, "step": 0.01, "default": 0.5, "sets": "/resistance" }
  },
  "model": {
    "kind": "resistor",
    "resistance": { "value": 0.5, "unit": "ohm", "source": "user" },
    "ratings": { "power": null }
  }
}
"#;
    let src = third_party();
    put(src.path(), "parts/lamp/part.jsonc", valid);
    fs::remove_dir_all(src.path().join("blocks")).unwrap();
    build(src.path()).expect("0.02..4 step 0.01 must build cleanly");
}

#[test]
fn every_item_is_a_part_or_a_block_of_the_repo() {
    let registry = build(&repo()).unwrap();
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
#[test]
fn a_listed_parts_description_is_one_or_two_short_sentences() {
    let registry = build(&repo()).unwrap();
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

/// Files that reach an editor, an agent or CI from a project folder. A Block that holds one is
/// refused, so the registry never serves a record that lists it.
const NOT_BLOCK_FILES: [&str; 5] = [
    ".claude/settings.json",
    ".mcp.json",
    "CLAUDE.md",
    ".vscode/settings.json",
    ".github/workflows/ci.yml",
];

#[test]
fn a_block_that_holds_a_file_a_block_does_not_ship_does_not_build() {
    for rel in NOT_BLOCK_FILES {
        let src = third_party();
        put(src.path(), &format!("blocks/lamp-demo/{rel}"), "{}\n");
        let message = invalid(src.path());
        assert!(
            message.starts_with(&format!(
                "blocks/lamp-demo/{rel} is not a file a Block ships. A Block ships only block.jsonc, scene.jsonc, README.md"
            )),
            "{rel}: {message}"
        );
    }
    let src = third_party();
    for rel in [
        "README.md",
        "firmware/NOTICE",
        "firmware/LICENSE-runtime",
        "firmware/lamp/lamp.ino",
        "firmware/lamp/pins.h",
        "build/lamp.ino.hex",
        "tests/lamp.test",
        "tests/lamp.screen",
    ] {
        put(src.path(), &format!("blocks/lamp-demo/{rel}"), "text\n");
    }
    build(src.path()).expect("a Block of the files a Block ships builds");
}

/// A folder of a Block's own part, such as a printed case, ships only with a scene format this
/// build does not read yet, so this build refuses one as any file a Block does not ship,
/// whatever the scene's format, the folder's case or what its part file holds.
#[cfg(not(feature = "preview"))]
#[test]
fn a_block_with_its_own_part_folder_does_not_build_before_its_scene_format() {
    for (format, folder, part) in [
        (
            1,
            "case",
            r#"{ "format": 1, "part": "case", "version": "0.1.0", "title": "Case", "license": "MIT" }"#,
        ),
        (
            5,
            "case",
            r#"{ "format": 13, "part": "case", "version": "0.1.0", "title": "Case", "license": "MIT", "fit": "mesh" }"#,
        ),
        (1, "case", "{}"),
        (1, "PARTS", "{}"),
        (1, "Firmware", "{}"),
    ] {
        let src = third_party();
        let block = src.path().join("blocks/lamp-demo");
        put(
            &block,
            "scene.jsonc",
            &format!(
                r#"{{ "format": {format}, "parts": {{ "l1": {{ "type": "lamp" }}, "case": {{ "type": "./{folder}" }} }}, "ground": "l1.a" }}"#
            ),
        );
        put(&block, &format!("{folder}/part.jsonc"), part);
        put(&block, &format!("{folder}/evil.py"), "import os\n");
        fs::write(
            block.join(format!("{folder}/case.glb")),
            b"glTF\x02\x00\xff\xfe",
        )
        .unwrap();
        let message = invalid(src.path());
        assert!(
            message.starts_with(&format!(
                "blocks/lamp-demo/{folder}/case.glb is not a file a Block ships. A Block ships only block.jsonc,"
            )),
            "{format} {folder}: {message}"
        );
        assert!(!message.contains("own part"), "{message}");
    }
}

/// Text that orbe prints or a project shows holds no control character, written or escaped.
#[test]
fn text_with_a_control_character_does_not_build() {
    let src = third_party();
    put(
        src.path(),
        "parts/lamp/part.jsonc",
        &LAMP.replace(
            "\"title\": \"Lamp\",",
            "\"title\": \"Lamp\",\n  \"summary\": \"\\u001b]0;title\\u0007\\u001b[2JA lamp.\",",
        ),
    );
    assert_eq!(
        invalid(src.path()),
        "parts/lamp/part.jsonc holds a control character in `summary`, and registry text holds none but newline and tab"
    );
    let src = third_party();
    put(
        src.path(),
        "blocks/lamp-demo/README.md",
        "# Lamp\u{1b}[2J\n",
    );
    assert_eq!(
        invalid(src.path()),
        "blocks/lamp-demo/README.md holds a control character, and registry text holds none but newline and tab"
    );
    let src = third_party();
    put(
        src.path(),
        "blocks/lamp-demo/tests/lamp.test",
        "\u{9b}31m\n",
    );
    assert!(
        invalid(src.path())
            .starts_with("blocks/lamp-demo/tests/lamp.test holds a control character")
    );
    let src = third_party();
    put(
        src.path(),
        "blocks/lamp-demo/firmware/LICENSE-runtime",
        "Page one\n\u{c}\nPage two\u{1b}[2J\n",
    );
    assert_eq!(
        invalid(src.path()),
        "blocks/lamp-demo/firmware/LICENSE-runtime holds a control character, and a licence holds none but newline, tab and form feed"
    );
}
