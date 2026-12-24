//! What the chip is doing that sets the current it draws from its supply, as the rows of the
//! ESP32 Series Datasheet v5.3 name it: Table 5-4 for the Wi-Fi radio, Table 4-2 for the CPUs while
//! the radio is off, and its power-off row.
//!
//! The chip knows which row it is in and when that changes. The part holds each row's current,
//! so the chip crate holds no figure. The sleep modes have no row, since the model runs none.

use crate::s3::{Modulation, Speed};

/// One row of the datasheet's current tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Without its supply, or held in reset by `CHIP_PU`.
    Off,
    /// The radio is tuned to a channel and puts no frame on the air.
    Rx,
    /// A frame on the air, by its rate's kind.
    Tx(Modulation),
    /// The radio is off: the CPU clock's row, with `running` of the two cores out of `WAITI`.
    Cpu { clock: Speed, running: u8 },
}

/// The place of the first CPU row in [`Load::ALL`], past the radio's.
const CPU: usize = 2 + Modulation::ALL.len();

impl Load {
    /// How many loads there are.
    pub const COUNT: usize = CPU + 3 * Speed::ALL.len();

    /// Every load, each at its [`index`](Load::index).
    pub const ALL: [Load; Load::COUNT] = {
        let mut all = [Load::Off; Load::COUNT];
        all[1] = Load::Rx;
        let mut k = 0;
        while k < Modulation::ALL.len() {
            all[2 + k] = Load::Tx(Modulation::ALL[k]);
            k += 1;
        }
        let mut k = CPU;
        while k < Load::COUNT {
            all[k] = Load::Cpu {
                clock: Speed::ALL[(k - CPU) / 3],
                running: ((k - CPU) % 3) as u8,
            };
            k += 1;
        }
        all
    };

    /// Its place in [`Load::ALL`].
    pub const fn index(self) -> u8 {
        match self {
            Load::Off => 0,
            Load::Rx => 1,
            Load::Tx(modulation) => 2 + modulation as u8,
            Load::Cpu { clock, running } => CPU as u8 + 3 * clock as u8 + running,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_load_sits_at_its_index() {
        for (k, load) in Load::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(load.index()), k, "{load:?}");
        }
    }
}
