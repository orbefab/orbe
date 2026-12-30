//! Every ref the part card's `read with orbe get` line lists resolves through `resolve`, the
//! path `orbe get` uses, and reads unless the minimal scene leaves that pin unsimulated or
//! wires nothing to it that sets a voltage, such as a breadboard's hole.

mod common;

use std::path::Path;

use common::repo;
use orbe_session::{Command, Live, Ref, read_line, read_refs, reads, resolve};

#[test]
fn every_listed_ref_resolves_through_get() {
    let folders = orbe_scene::folders_in(&repo().join("parts"));
    let cards = orbe_scene::cards(&folders).expect("the catalog reads");
    assert!(cards.len() > 100, "the catalog has {} parts", cards.len());
    for card in &cards {
        let files =
            orbe_registry::place_part_with(&folders, &cards, card, common::built(card)).unwrap();
        let net = orbe_scene::read(&files, Path::new("scene.jsonc")).unwrap_or_else(|found| {
            let text = orbe_scene::Diagnostic::list(&found);
            panic!("{} did not read:\n{text}", card.name);
        });
        let reported = orbe_session::model_reports(&net.json, &net.blobs);
        let reports = |engine: &str| reported.get(engine).cloned().unwrap_or_default();
        let listed = reads(&net.refs, "r1", &reports);
        let line = read_line(&listed);
        if line.is_empty() {
            assert!(read_refs(&listed).is_empty(), "{}", card.name);
        } else {
            assert!(
                line.contains("with <name> the part's name in your scene"),
                "{}: {line}",
                card.name
            );
        }
        // A board's many pins print as one pattern, and `get` reads each of them.
        let refs = read_refs(&listed);
        let mut shown = refs.clone();
        if listed.pins > 4 {
            let before = usize::from(listed.bare) + listed.inner.len();
            let start = before + listed.segments.len() - listed.pins;
            shown.splice(start..start + listed.pins, ["@<name>.<pin>".to_string()]);
        }
        assert_eq!(
            refs_in(line.lines().next().unwrap_or("")),
            shown,
            "{}",
            card.name
        );
        let mut live = Live::new("t", files);
        let opened = live.run(&Command::Open(Path::new("scene.jsonc").to_path_buf()));
        assert!(opened.ok(), "{}: {}", card.name, opened.text());
        for shown in &refs {
            let instance = on_instance(shown);
            let parsed = Ref::parse(&instance).unwrap_or_else(|error| {
                panic!("{} lists {shown}, which does not parse: {error}", card.name)
            });
            let resolved = resolve(&net.refs, &parsed, &reports);
            assert!(
                resolved.is_ok(),
                "{} lists {shown} ({instance}), and resolve refuses it: {resolved:?}",
                card.name
            );
            let command = Command::parse(&format!("get {instance}"), Path::new(""))
                .unwrap()
                .unwrap();
            let reply = live.run(&command);
            if !reply.ok() {
                let text = reply.text();
                assert!(
                    text.contains("is not simulated")
                        || text.contains("has no voltage, because nothing on its net sets one"),
                    "{} lists {shown}, and `orbe get {instance}` refuses it: {text}",
                    card.name
                );
            }
        }
    }
}

fn refs_in(line: &str) -> Vec<String> {
    let mut refs = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("`@") {
        rest = &rest[start + 1..];
        let end = rest.find('`').unwrap_or(rest.len());
        refs.push(rest[..end].to_string());
        rest = &rest[end..];
    }
    refs
}

fn on_instance(shown: &str) -> String {
    shown.replace("<name>", "r1")
}
