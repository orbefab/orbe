//! The Espressif SoCs around the [`orbe_xtensa`] core. [`s3`] is the ESP32-S3, and [`esp32`] the
//! classic ESP32, which a part can name behind the preview gate only.

#![forbid(unsafe_code)]

mod ahead;
mod built_for;
mod crypto;
pub mod esp32;
mod holds;
mod host;
#[cfg(test)]
mod program;
mod running;
pub mod s3;
mod shift;
mod sleep;

pub use built_for::built_for;
