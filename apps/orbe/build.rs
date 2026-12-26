//! Builds the viewer page into `orbe` when `apps/viewer/dist` holds one, so a session serves
//! it with nothing else installed. Without it, `orbe` builds with no page, and `orbe open --headed` says how
//! to build one. Building the page needs Node, which `cargo build` never runs.
//! Also writes one test function per Block folder under `blocks/` into `OUT_DIR/block_tests.rs`,
//! so `tests/test_command.rs` runs every Block in parallel under nextest.

use std::fmt::Write;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let app = manifest.join("../viewer");
    let dist = app.join("dist");
    let mut files = Vec::new();
    if dist.join("index.html").is_file() {
        walk(&dist, &mut files);
        println!("cargo:rerun-if-changed={}", dist.display());
    } else if app.is_dir() {
        println!("cargo:rerun-if-changed={}", app.display());
    }
    files.sort();
    let mut table = String::from("pub(crate) static PAGE: &[(&str, &[u8])] = &[\n");
    for file in &files {
        let name = file
            .strip_prefix(&dist)
            .unwrap()
            .components()
            .map(|c| {
                c.as_os_str()
                    .to_str()
                    .expect("a UTF-8 file name in the page")
            })
            .collect::<Vec<_>>()
            .join("/");
        let path = file.to_str().expect("a UTF-8 path to the page");
        writeln!(table, "    ({name:?}, include_bytes!({path:?})),").unwrap();
    }
    table.push_str("];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("page.rs");
    std::fs::write(out, table).unwrap();

    write_block_tests(&manifest);
}

fn write_block_tests(manifest: &Path) {
    let blocks = manifest.join("../../blocks");
    let mut ids = Vec::new();
    if blocks.is_dir() {
        println!("cargo:rerun-if-changed={}", blocks.display());
        for entry in std::fs::read_dir(&blocks).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                ids.push(
                    path.file_name()
                        .unwrap()
                        .to_str()
                        .expect("a UTF-8 Block folder name")
                        .to_string(),
                );
            }
        }
        ids.sort();
    }
    let mut code = String::from("const GENERATED_BLOCKS: &[&str] = &[\n");
    for id in &ids {
        writeln!(code, "    {id:?},").unwrap();
    }
    code.push_str("];\n\n");
    for id in &ids {
        let mut ident: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        if ident.starts_with(|c: char| c.is_ascii_digit()) {
            ident.insert(0, '_');
        }
        writeln!(
            code,
            "#[test]\nfn {ident}() {{\n    super::block_passes({id:?});\n}}\n"
        )
        .unwrap();
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("block_tests.rs");
    std::fs::write(out, code).unwrap();
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push(path);
        }
    }
}
