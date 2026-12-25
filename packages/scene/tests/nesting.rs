//! A project whose parts nest past the limits, as one built from someone's registry can, is
//! refused when it is read, before the circuit holds a part once per place.

use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use orbe_scene::{Diagnostic, Files};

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
