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

/// Distinct `(scl, sda)` pad pairs an I2C peripheral started a transfer on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UsedI2c {
    pairs: [(u8, u8); 4],
    len: u8,
}

impl UsedI2c {
    pub(crate) fn push(&mut self, pair: (u8, u8)) {
        let n = usize::from(self.len);
        if n < self.pairs.len() && !self.pairs[..n].contains(&pair) {
            self.pairs[n] = pair;
            self.len += 1;
        }
    }

    pub(crate) fn slice(&self) -> &[(u8, u8)] {
        &self.pairs[..usize::from(self.len)]
    }
}
