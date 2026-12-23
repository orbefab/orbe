//! What the chip is doing that sets the current it draws from its supply, as the rows of the
//! ESP32 Series Datasheet v5.3 name it: Table 4-2 for the CPUs while the radio is off, and its
//! power-off row.
//!
//! The chip knows which row it is in and when that changes. The part holds each row's current,
//! so the chip crate holds no figure. The radio and the sleep modes have no row, so a sketch that
//! uses one on a chip whose draw is followed ends its run.

use crate::s3::Speed;

/// One row of the datasheet's current tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Without its supply, or held in reset by `CHIP_PU`.
    Off,
    /// The CPU clock's row, with `running` of the two cores out of `WAITI`.
    Cpu { clock: Speed, running: u8 },
}

impl Load {
    /// How many loads there are.
    pub const COUNT: usize = 1 + 3 * Speed::ALL.len();

    /// Every load, each at its [`index`](Load::index).
    pub const ALL: [Load; Load::COUNT] = {
        let mut all = [Load::Off; Load::COUNT];
        let mut k = 1;
        while k < Load::COUNT {
            all[k] = Load::Cpu {
                clock: Speed::ALL[(k - 1) / 3],
                running: ((k - 1) % 3) as u8,
            };
            k += 1;
        }
        all
    };

    /// Its place in [`Load::ALL`].
    pub const fn index(self) -> u8 {
        match self {
            Load::Off => 0,
            Load::Cpu { clock, running } => 1 + 3 * clock as u8 + running,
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
