//! Every ref the part card's `read with orbe get` line lists resolves through `resolve`, the
//! path `orbe get` uses, and reads unless the minimal scene leaves that pin unsimulated.

mod common;

use std::path::Path;

use common::repo;
use orbe_session::{Command, Live, Ref, read_line, reads, resolve};

#[test]
fn every_listed_ref_resolves_through_get() {
    let folders = orbe_scene::folders_in(&repo().join("parts"));
    let cards = orbe_scene::cards(&folders).expect("the catalog reads");
    assert!(cards.len() > 100, "the catalog has {} parts", cards.len());
    for card in &cards {
        let files = orbe_registry::place_part(&folders, &cards, card);
        let net = orbe_scene::read(&files, Path::new("scene.jsonc")).unwrap_or_else(|found| {
            let text = found
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            panic!("{} did not read:\n{text}", card.name);
        });
        let reported = orbe_session::model_reports(&net.json, &net.blobs);
        let reports = |engine: &str| reported.get(engine).cloned().unwrap_or_default();
        let listed = reads(&net.refs, "r1", &reports);
        let line = read_line(&card.name, &listed);
        let refs = refs_in(&line);
        assert_eq!(refs, expected_refs(&card.name, &listed), "{}", card.name);
        let mut live = Live::new("t", files);
        let opened = live.run(&Command::Open(Path::new("scene.jsonc").to_path_buf()));
        assert!(opened.ok(), "{}: {}", card.name, opened.text());
        for shown in &refs {
            let instance = on_instance(&card.name, shown);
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
                    text.contains("is not simulated"),
                    "{} lists {shown}, and `orbe get {instance}` refuses it: {text}",
                    card.name
                );
            }
        }
    }
}

fn expected_refs(id: &str, listed: &orbe_session::Reads) -> Vec<String> {
    let mut refs = Vec::new();
    if listed.state.is_some() {
        refs.push(format!("@{id}"));
    }
    for seg in &listed.segments {
        refs.push(format!("@{id}.{seg}"));
    }
    if let Some(pin) = &listed.hole {
        refs.push(format!("@{id}.{pin}"));
    }
    refs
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

fn on_instance(id: &str, shown: &str) -> String {
    let body = shown
        .strip_prefix('@')
        .unwrap_or_else(|| panic!("{shown} is not a ref"));
    let rest = body
        .strip_prefix(id)
        .unwrap_or_else(|| panic!("{shown} does not start with {id}"));
    format!("@r1{rest}")
}
