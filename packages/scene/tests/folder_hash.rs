//! The folder hash of a fixture that is not a catalog part, so a part change does not touch it.
//!
//! `__pycache__/a.pyc` is in the fixture. The hash leaves that build output out and covers
//! `note.txt` and the fixture's `.gitignore`. It does not read that `.gitignore`. The digest
//! below is that set. A change to the hash function changes the digest.

use crate::common;

use std::path::PathBuf;

use common::folder_hash;

#[test]
fn the_fixture_folder_hashes_to_the_recorded_digest() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/folder-hash");
    assert_eq!(
        folder_hash(&dir),
        "sha256:979ea1c8b9d286a5a5c6699b7ba0d890068f829e31f64e222598ae67c15503ab"
    );
}
