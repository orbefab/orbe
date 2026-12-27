//! A project written file by file, for a test whose scene no fixture holds.

use std::fs;

use tempfile::TempDir;

use crate::common;

pub const SUPPLY: &str = r#"{
  "format": 1, "part": "supply", "version": "0.1.0", "title": "Supply", "license": "MIT",
  "pins": { "pos": [1], "neg": [2] },
  "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
  "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } },
}"#;

/// A project of `files`, by path, beside the catalog parts and `registry.jsonc`.
pub fn project(files: &[(&str, &[u8])]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::link_parts(dir.path());
    for (path, bytes) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    dir
}
