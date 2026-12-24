//! The preview gate. A feature that takes more than one PR lands on main unwired, and a release
//! ships main, so the keys and engine kinds it adds stay refused in every build but one made
//! with `--features preview`. A release build refuses to ship such a binary.
//!
//! What the gate opens, each with the GitHub milestone it launches in. By that milestone's
//! release it is launched or deleted.
//! - a part's `mounts`, `keepouts` and `fit` and a layout's `mount` ([`crate::mechanics`]),
//!   and so a Block's folder of its own part, which `orbe-registry` takes only with the gate
//!   open. Its milestone is the mechanics release, which comes after motors and
//!   battery power.
//! - the screen kinds the engine draws that `SCREEN_KINDS` in `model.rs` does not list yet,
//!   `ili9341` and `gc9a01`. Milestone "Release 3. The classic ESP32".
//! - the engine kind `esp32`, the classic ESP32, and its ROM in `built_in.rs`, with
//!   the parts and the Block `unlaunched` in `registry.jsonc` names. The same milestone.
//!
//! A launch PR reads its keys in every build, or takes its kind out of `waits_for_launch` in
//! `model.rs`, and takes it out of this list.

use std::collections::BTreeSet;
use std::path::Path;

/// Whether this build opens what has not launched.
pub const OPEN: bool = cfg!(feature = "preview");

/// The parts and Blocks under `root` this build leaves out of the catalog: the ids `unlaunched`
/// in its `registry.jsonc` names. A build with the gate open leaves none out.
pub fn unlaunched(root: &Path) -> BTreeSet<String> {
    if OPEN {
        return BTreeSet::new();
    }
    let manifest = std::fs::read_to_string(root.join("registry.jsonc"))
        .ok()
        .and_then(|text| crate::read_value(&text).ok());
    let ids = manifest.as_ref().and_then(|m| m["unlaunched"].as_array());
    ids.into_iter()
        .flatten()
        .filter_map(|id| Some(id.as_str()?.to_string()))
        .collect()
}
