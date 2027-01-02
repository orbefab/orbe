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
//! - `h_bridge`, a motor driver's bridge, in `UNLAUNCHED_KINDS` in `model.rs`. Milestone
//!   "Release 4. Motors and battery power".
//! - `cst9217`, the touch controller of a round display board, in `UNLAUNCHED_KINDS` in
//!   `model.rs`. Its milestone is the finished round devices.
//! - `qmi8658`, the motion sensor of the same board, in `UNLAUNCHED_KINDS` in `model.rs`. Its
//!   milestone is the finished round devices.
//! - `axp2101`, the power chip of the same board, in `UNLAUNCHED_KINDS` in `model.rs`. Its
//!   milestone is the finished round devices.
//! - `co5300`, the screen controller of the same board, in `UNLAUNCHED_KINDS` in `model.rs`. Its
//!   milestone is the finished round devices.
//! - `gear_ratio` of a `dc_motor`, in `UNLAUNCHED_KEYS` in `model.rs`. Milestone "Release 4.
//!   Motors and battery power".
//! - `flash_size` of an `esp32s3`, in `UNLAUNCHED_KEYS` in `model.rs`. Its milestone is the
//!   finished round devices.
//!
//! A launch PR reads its keys in every build, or takes its kind out of `waits_for_launch` or
//! its key out of `UNLAUNCHED_KEYS` in `model.rs`, and takes it out of this list.

/// Whether this build opens what has not launched.
pub const OPEN: bool = cfg!(feature = "preview");
