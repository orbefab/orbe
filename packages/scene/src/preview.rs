//! The preview gate. A feature that takes more than one PR lands on main unwired, and a release
//! ships main, so the formats and engine kinds it adds stay refused in every build but one made
//! with `--features preview`. A release build refuses to ship such a binary.
//!
//! What the gate opens:
//! - part format 14 and scene format 5, which carry a part's `mounts`, `keepouts` and `fit`
//!   and a layout's `mount` ([`crate::mechanics`]), and so a Block's folder of its own part,
//!   which `orbe-registry` takes only with a scene format this build reads;
//! - the screen kinds the engine draws that `SCREEN_KINDS` in `model.rs` does not list yet,
//!   such as `ili9341`, `gc9a01` and `sh1106`.
//!
//! A launch PR moves its format into `PART_FORMATS` or `SCENE_FORMATS`, or its kind into
//! `SCREEN_KINDS`, and takes it out of this list.

/// Whether this build opens what has not launched.
pub const OPEN: bool = cfg!(feature = "preview");

/// The part formats a build with the gate open reads: the launched ones and format 14.
#[cfg(feature = "preview")]
pub(crate) const PART_FORMATS: &[u32] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];

/// The scene formats a build with the gate open reads: the launched ones and format 5.
#[cfg(feature = "preview")]
pub(crate) const SCENE_FORMATS: &[u32] = &[1, 2, 3, 4, 5];
