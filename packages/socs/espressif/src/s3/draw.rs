//! What the chip is doing that sets the current it draws from its supply, as the rows of the
//! ESP32-S3 Series Datasheet v2.2 current tables name it: Table 5-7 for the Wi-Fi radio, Table
//! 5-9 for the CPUs in modem sleep, and Table 5-10 for the sleeps and power off.
//!
//! The chip knows which row it is in and when that changes. The part holds each row's current,
//! so the chip crate holds no figure.

use orbe_model::air::Rate;

use super::clock::Source;

/// One row of the datasheet's current tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Unpowered, held below the brown-out threshold, or stopped after its supply came back:
    /// Table 5-10's power-off row.
    Off,
    /// Light sleep, Table 5-10.
    LightSleep,
    /// Deep sleep, Table 5-10.
    DeepSleep,
    /// The radio's RF receives on a channel and puts no frame on the air, Table 5-7's RX rows.
    Rx,
    /// A frame on the air, Table 5-7's TX row for its rate's kind.
    Tx(Modulation),
    /// The radio neither receives nor sends, Table 5-9: the CPU clock's row, with `running` of
    /// the two cores out of `WAITI`.
    Cpu { clock: Speed, running: u8 },
}

/// The kind of rate a frame goes out at, each one TX row of Table 5-7.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modulation {
    /// 802.11b, DSSS and CCK.
    Dsss,
    /// 802.11g, ERP-OFDM.
    Ofdm,
    /// 802.11n, HT20.
    Ht,
}

/// The CPU clock rows of Table 5-9.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    /// The crystal, 40 MHz, or the crystal divided down, which Table 5-9 has no row for.
    Mhz40,
    Mhz80,
    Mhz160,
    Mhz240,
}

impl Speed {
    pub(crate) const ALL: [Speed; 4] = [Speed::Mhz40, Speed::Mhz80, Speed::Mhz160, Speed::Mhz240];

    pub(crate) fn of(source: Source) -> Speed {
        match source {
            Source::Xtal(_) => Speed::Mhz40,
            Source::Pll(80) => Speed::Mhz80,
            Source::Pll(160) => Speed::Mhz160,
            Source::Pll(_) => Speed::Mhz240,
        }
    }
}

impl Modulation {
    pub(crate) const ALL: [Modulation; 3] = [Modulation::Dsss, Modulation::Ofdm, Modulation::Ht];

    pub(crate) fn of(rate: Rate) -> Modulation {
        match rate {
            Rate::Dsss1 | Rate::Dsss2(_) | Rate::Cck5_5(_) | Rate::Cck11(_) => Modulation::Dsss,
            Rate::Ofdm(_) => Modulation::Ofdm,
            Rate::Ht(_) => Modulation::Ht,
        }
    }
}

impl Load {
    /// How many loads there are.
    pub const COUNT: usize = 7 + 3 * Speed::ALL.len();

    /// Every load, each at its [`index`](Load::index).
    pub const ALL: [Load; Load::COUNT] = {
        let mut all = [Load::Off; Load::COUNT];
        all[1] = Load::LightSleep;
        all[2] = Load::Rx;
        all[Load::COUNT - 1] = Load::DeepSleep;
        let mut k = 0;
        while k < Modulation::ALL.len() {
            all[3 + k] = Load::Tx(Modulation::ALL[k]);
            k += 1;
        }
        let mut c = 0;
        while c < Speed::ALL.len() {
            let mut running = 0;
            while running < 3 {
                all[6 + 3 * c + running] = Load::Cpu {
                    clock: Speed::ALL[c],
                    running: running as u8,
                };
                running += 1;
            }
            c += 1;
        }
        all
    };

    /// Its place in [`Load::ALL`].
    pub const fn index(self) -> u8 {
        match self {
            Load::Off => 0,
            Load::LightSleep => 1,
            Load::Rx => 2,
            Load::Tx(modulation) => 3 + modulation as u8,
            Load::Cpu { clock, running } => 6 + 3 * clock as u8 + running,
            Load::DeepSleep => Load::COUNT as u8 - 1,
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

    #[test]
    fn each_clock_source_takes_its_row() {
        assert_eq!(Speed::of(Source::Xtal(1)), Speed::Mhz40);
        assert_eq!(Speed::of(Source::Xtal(2)), Speed::Mhz40);
        assert_eq!(Speed::of(Source::Pll(80)), Speed::Mhz80);
        assert_eq!(Speed::of(Source::Pll(160)), Speed::Mhz160);
        assert_eq!(Speed::of(Source::Pll(240)), Speed::Mhz240);
    }
}
