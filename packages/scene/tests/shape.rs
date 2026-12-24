//! A `format` names a file's shape only. Every format a binary reads names the same shape, so
//! every part reads in each of them, a missing format is told the newest, and one outside the
//! list is refused. A part opened by a `./` path is the user's file, and an older format names
//! that file and says how to update it. It never names `orbe add`, which would write
//! `parts/<id>/` and leave the file as it is.

mod common;

use std::collections::BTreeMap;
use std::fs;

use orbe_scene::{Code, Diagnostic, Files};

fn owned_hint() -> String {
    let current = orbe_scene::PART_FORMATS.iter().copied().max().unwrap();
    format!(
        "update this file to format {current}, including its model. if it copies a catalog part, point the scene at that id instead of this path"
    )
}

fn part_text(part_line: &str) -> String {
    let part = if part_line.is_empty() {
        String::new()
    } else {
        format!("\n  {part_line}")
    };
    format!(
        r#"{{
  "format": 0,{part}
  "pins": {{ "a": [1], "b": [2] }}
}}
"#
    )
}

fn check(part_line: &str) -> orbe_scene::Diagnostic {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("mine")).unwrap();
    fs::write(dir.path().join("mine/part.jsonc"), part_text(part_line)).unwrap();
    let scene_format = orbe_scene::SCENE_FORMATS.iter().copied().max().unwrap();
    fs::write(
        dir.path().join("scene.jsonc"),
        format!(
            "{{\n  \"format\": {scene_format},\n  \"parts\": {{ \"lamp\": {{ \"type\": \"./mine/part.jsonc\" }} }}\n}}\n"
        ),
    )
    .unwrap();
    let Err(mut found) = orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc")) else {
        panic!("an older path part checked");
    };
    assert_eq!(found.len(), 1, "{found:#?}");
    found.remove(0)
}

#[test]
fn a_path_part_at_an_older_format_is_updated_in_place() {
    let hint = owned_hint();
    for (part_line, label) in [
        ("\"part\": \"led-5mm\",", "catalog id in the file"),
        ("\"part\": \"my-lamp\",", "a name that is not a catalog id"),
        ("", "no part key"),
    ] {
        let found = check(part_line);
        assert_eq!(found.code, Code::PartFormat, "{label}");
        assert_eq!(
            found.message, "mine/part.jsonc is written for an older orbe",
            "{label}"
        );
        assert_eq!(found.hint, hint, "{label}");
        assert!(
            !found.hint.contains("orbe add"),
            "{label} printed an add: {}",
            found.hint
        );
    }
}

fn part_findings(id: &str, text: &str) -> Vec<Diagnostic> {
    let mut files = BTreeMap::new();
    files.insert("part.jsonc".to_string(), text.as_bytes().to_vec());
    orbe_scene::part_findings(id, &files)
}

/// `text` with its first `"format": N` set to `format`.
fn with_format(text: &str, format: u32) -> String {
    let at = text.find("\"format\": ").expect("a format") + "\"format\": ".len();
    let end = at
        + text[at..]
            .find(|c: char| !c.is_ascii_digit())
            .expect("a format ends");
    format!("{}{format}{}", &text[..at], &text[end..])
}

/// Each catalog part reads with no finding at the oldest and the newest format this binary
/// reads, whatever keys and engine kinds it uses.
#[test]
fn every_catalog_part_reads_in_every_format() {
    let parts = common::repo().join("parts");
    let waiting = orbe_scene::unlaunched(&common::repo());
    let mut ids: Vec<String> = fs::read_dir(&parts)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|id| parts.join(id).join("part.jsonc").is_file())
        .filter(|id| !waiting.contains(id))
        .collect();
    ids.sort();
    assert!(ids.len() > 100, "{} parts", ids.len());
    let oldest = *orbe_scene::PART_FORMATS.first().unwrap();
    let newest = *orbe_scene::PART_FORMATS.last().unwrap();
    for id in &ids {
        let text = fs::read_to_string(parts.join(id).join("part.jsonc")).unwrap();
        for format in [oldest, newest] {
            let found = part_findings(id, &with_format(&text, format));
            assert_eq!(found, Vec::new(), "{id} at format {format}");
        }
    }
}

/// A file with no `format` is told the newest one this binary reads.
#[test]
fn a_file_with_no_format_is_told_the_newest() {
    let reads = |formats: &[u32]| {
        formats
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let found = part_findings("lamp", r#"{ "pins": { "a": [1] } }"#);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, Code::PartFormat);
    assert_eq!(found[0].message, "the file has no `format`");
    let newest = orbe_scene::PART_FORMATS.last().unwrap();
    assert_eq!(
        found[0].hint,
        format!(
            "add \"format\": {newest}; this binary reads format {}",
            reads(orbe_scene::PART_FORMATS)
        )
    );
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("scene.jsonc"), "{ \"parts\": {} }\n").unwrap();
    let Err(found) = orbe_scene::read(&Files::disk(), &dir.path().join("scene.jsonc")) else {
        panic!("a scene with no format checked");
    };
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].code, Code::Format);
    let newest = orbe_scene::SCENE_FORMATS.last().unwrap();
    assert_eq!(
        found[0].hint,
        format!(
            "add \"format\": {newest}; this binary reads format {}",
            reads(orbe_scene::SCENE_FORMATS)
        )
    );
}

/// docs/registry.md's "Part formats" is the text [`orbe_scene::formats_doc`] generates.
/// `ORBE_BLESS=1`, as `scripts/bless.sh` sets it, rewrites it.
#[test]
fn formats_doc_is_the_generated_one() {
    let path = common::repo().join("docs/registry.md");
    let doc = fs::read_to_string(&path).unwrap();
    let head = "### Part formats\n\n";
    let start = doc
        .find(head)
        .expect("docs/registry.md has a Part formats section")
        + head.len();
    let end = start
        + doc[start..]
            .find("\n\n## ")
            .expect("a section follows Part formats")
        + 1;
    let want = orbe_scene::formats_doc();
    if std::env::var_os("ORBE_BLESS").is_some() {
        fs::write(&path, format!("{}{want}{}", &doc[..start], &doc[end..])).unwrap();
        return;
    }
    assert_eq!(
        &doc[start..end],
        want,
        "docs/registry.md's Part formats is not the generated text. Run scripts/bless.sh"
    );
}
