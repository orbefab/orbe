//! A project whose parts nest past the limits, as one built from someone's registry can, is
//! refused when it is read, before the circuit holds a part once per place.

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use orbe_scene::{Diagnostic, Files};

/// `parts/<id>/part.jsonc`, placing each of `children` once.
fn placing(id: &str, children: &[&str]) -> (String, Vec<u8>) {
    let parts: Vec<String> = children
        .iter()
        .enumerate()
        .map(|(i, child)| format!("\"c{i}\": {{ \"type\": \"{child}\" }}"))
        .collect();
    let text = format!(
        "{{ \"format\": 11, \"part\": \"{id}\", \"version\": \"0.1.0\", \"title\": \"{id}\", \"license\": \"MIT\",\n  \"parts\": {{ {} }},\n  \"pins\": {{ \"a\": [1] }} }}\n",
        parts.join(", ")
    );
    (format!("parts/{id}/part.jsonc"), text.into_bytes())
}

fn scene(placed: &str) -> (String, Vec<u8>) {
    (
        "scene.jsonc".to_string(),
        format!("{{ \"format\": 4, \"parts\": {{ \"x\": {{ \"type\": \"{placed}\" }} }} }}\n")
            .into_bytes(),
    )
}

/// What the reader says of `files`, or a panic when it takes longer than `limit`.
fn read_within(files: Vec<(String, Vec<u8>)>, limit: Duration) -> Vec<Diagnostic> {
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let files = Files::memory(files);
        let found = match orbe_scene::read(&files, Path::new("scene.jsonc")) {
            Ok(_) => Vec::new(),
            Err(found) => found,
        };
        let _ = send.send(found);
    });
    receive
        .recv_timeout(limit)
        .unwrap_or_else(|_| panic!("the reader took more than {limit:?}"))
}

/// `d0` places `d1` eight times, each placing `d2` eight times, and so on: each part file is
/// read once, but the circuit held 8^7 parts, and `orbe check` ran for as long as anyone
/// waited. Two places a level, 18 levels down, did the same.
#[test]
fn a_part_that_holds_too_many_parts_is_refused_when_read() {
    for (levels, wide, says) in [
        (
            7,
            8,
            "`d3` holds 4680 parts at any depth, and a part holds at most 1000",
        ),
        (
            18,
            2,
            "`d0` holds parts more than 16 levels down, and a part nests at most 16",
        ),
    ] {
        let mut files = vec![scene("d0")];
        for i in 0..levels {
            let next = format!("d{}", i + 1);
            files.push(placing(&format!("d{i}"), &vec![next.as_str(); wide]));
        }
        files.push(placing(&format!("d{levels}"), &[]));
        let found = read_within(files, Duration::from_secs(20));
        let first = found
            .iter()
            .find(|d| d.code.as_str() == "scene.cycle")
            .unwrap_or_else(|| panic!("{found:#?}"));
        assert_eq!(first.file, "scene.jsonc");
        assert_eq!(first.message, says);
    }
}

#[test]
fn a_part_that_nests_too_deep_is_refused_when_read() {
    let mut files = vec![scene("p0")];
    for i in 0..40 {
        files.push(placing(&format!("p{i}"), &[&format!("p{}", i + 1)]));
    }
    files.push(placing("p40", &[]));
    let found = read_within(files, Duration::from_secs(20));
    assert!(
        found.iter().any(|d| d.code.as_str() == "scene.cycle"
            && d.message
                == "`p0` holds parts more than 16 levels down, and a part nests at most 16"),
        "{found:#?}"
    );
}

/// A part holding 1000 parts the engine refuses. The engine stops at the first part it
/// refuses, and each was found by reading the whole netlist again, so the time grew with the
/// square of the parts: 600 took 5 s in a debug build, and 1000 more than 30 s.
#[test]
fn many_parts_the_engine_refuses_are_found_in_one_pass() {
    let resistor = r#"{ "format": 5, "part": "bare-r", "version": "0.1.0", "title": "bare", "license": "MIT",
  "pins": { "a": [1], "b": [2] },
  "params": { "resistance": { "unit": "ohm", "required": true, "min_exclusive": 0, "sets": "/resistance" } },
  "model": { "kind": "resistor" } }
"#;
    let children: Vec<String> = (0..1000)
        .map(|i| format!("\"r{i}\": {{ \"type\": \"bare-r\", \"resistance\": \"1k\" }}"))
        .collect();
    let many = format!(
        "{{ \"format\": 11, \"part\": \"many\", \"version\": \"0.1.0\", \"title\": \"many\", \"license\": \"MIT\",\n  \"parts\": {{ {} }},\n  \"pins\": {{ \"a\": \"r0.a\" }} }}\n",
        children.join(", ")
    );
    let files = vec![
        scene("many"),
        ("parts/many/part.jsonc".to_string(), many.into_bytes()),
        (
            "parts/bare-r/part.jsonc".to_string(),
            resistor.as_bytes().to_vec(),
        ),
    ];
    let found = read_within(files, Duration::from_secs(20));
    assert!(
        found.iter().any(|d| d.file == "parts/bare-r/part.jsonc"),
        "{found:#?}"
    );
}
