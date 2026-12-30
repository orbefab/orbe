//! The RTC side of GPIO0 to GPIO21, whose RTC number is their GPIO number, and the words that hold
//! pads.
//!
//! `MUX_SEL` in a pad's RTC_IO word gives it to the RTC's own GPIO, which drives it from
//! `RTC_GPIO_OUT`, reads it into `RTC_GPIO_IN` and pulls it by `RUE` and `RDE`. The digital GPIO
//! then neither drives the pad, pulls it nor reads it. While asleep, `SLP_SEL` switches output
//! and input enable to `SLP_OE` and `SLP_IE`. The other RTC functions and touch are kept and do
//! not run.
//!
//! Each RTC pad has a hold bit of its own in `RTC_CNTL_PAD_HOLD_REG`, and each other pad one in
//! `RTC_CNTL_DIG_PAD_HOLD_REG`. In a deep sleep the digital core has no power, so the pads with no
//! RTC side let go, unless `RTC_CNTL_DG_PAD_AUTOHOLD_EN` or `RTC_CNTL_DG_PAD_FORCE_HOLD` holds all
//! of them.
//!
//! IDF v5.5.5, `components/soc/esp32s3/register/soc/rtc_io_reg.h` and `rtc_cntl_reg.h`, and
//! `components/hal/esp32s3/include/hal/{rtc_io_ll,gpio_ll}.h`.

use super::gpio::PadDrive;

/// The pads with an RTC side, one bit each.
pub(crate) const RTC_SIDE: u64 = (1 << PADS) - 1;
const PADS: usize = 22;

/// RTC_IO's block, inside RTC_CNTL's page.
pub(crate) const BLOCK: std::ops::Range<u32> = 0x400..0x800;
/// `RTC_CNTL_PWC_REG`, `RTC_CNTL_DIG_ISO_REG`, `RTC_CNTL_PAD_HOLD_REG` and
/// `RTC_CNTL_DIG_PAD_HOLD_REG`, each with its bits that hold pads.
pub(crate) const HOLDS: [(u32, u32); 4] = [
    (0x88, PAD_FORCE_HOLD),
    (DIG_ISO, FORCE_HOLD | FORCE_UNHOLD | AUTOHOLD_EN),
    (0xd8, RTC_SIDE as u32),
    (0xdc, u32::MAX),
];
const PAD_FORCE_HOLD: u32 = 1 << 21;
const FORCE_HOLD: u32 = 1 << 15;
const FORCE_UNHOLD: u32 = 1 << 14;
pub(crate) const DIG_ISO: u32 = 0x94;
pub(crate) const AUTOHOLD_EN: u32 = 1 << 11;
/// The GPIO of `RTC_CNTL_DIG_PAD_HOLD_REG`'s bit 0. `GPIO_HOLD_MASK` in
/// `components/soc/esp32s3/gpio_periph.c`.
const DIGITAL_FROM: u32 = 21;

/// The offsets in RTC_CNTL's page of `RTC_GPIO_PINn_REG` and of the pads' own words.
pub(crate) const PINS: std::ops::Range<u32> = 0x428..0x480;
pub(crate) const WORDS: std::ops::Range<u32> = 0x484..0x4dc;
const BITS_SHIFT: u32 = 10;
const PAD_DRIVER: u32 = 1 << 2;
/// `RTC_GPIO_PINn_INT_TYPE` (`[9:7]`) and `RTC_GPIO_PINn_WAKEUP_ENABLE` (bit 10) for light-sleep
/// GPIO wakeup (ESP32-S3 TRM v1.8, Register 6.51, p. 520).
const INT_TYPE: u32 = 0x7 << 7;
const WAKEUP_ENABLE: u32 = 1 << 10;
const DRV: u32 = 0x3 << 29;
const PULL_DOWN: u32 = 1 << 28;
const PULL_UP: u32 = 1 << 27;
const MUX_SEL: u32 = 1 << 19;
const FUN_SEL: u32 = 0x3 << 17;
/// `RTC_IO_*_SLP_SEL`, `SLP_IE` and `SLP_OE` (ESP32-S3 TRM v1.8, Registers 6.52-6.55, pp. 521-524).
const SLP_SEL: u32 = 1 << 16;
const SLP_IE: u32 = 1 << 15;
const SLP_OE: u32 = 1 << 14;
const FUN_IE: u32 = 1 << 13;
/// The bits of a pad's word that the model runs. `DRV` has the strength it has on the digital side.
pub(crate) const WORD_RUN: u32 =
    DRV | PULL_DOWN | PULL_UP | MUX_SEL | SLP_SEL | SLP_IE | SLP_OE | FUN_IE;
pub(crate) const PIN_RUN: u32 = PAD_DRIVER | INT_TYPE | WAKEUP_ENABLE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RtcIo {
    words: [u32; PADS],
    pins: [u32; PADS],
    out: u32,
    enable: u32,
    ext_wakeup0: u32,
    /// The words of [`HOLDS`].
    holds: [u32; 4],
}

impl RtcIo {
    pub(crate) fn new() -> RtcIo {
        // `DRV` is 2, and `RDE` is on but for GPIO15 to GPIO18.
        let mut words = [0x5000_0000; PADS];
        words[15..=18].fill(0x4000_0000);
        RtcIo {
            words,
            pins: [0; PADS],
            out: 0,
            enable: 0,
            ext_wakeup0: 0,
            holds: [0; 4],
        }
    }

    /// The register at `offset` in RTC_CNTL's page, with the RTC pads' levels in `inputs`.
    pub(crate) fn read(&self, offset: u32, inputs: u32) -> Option<u32> {
        Some(match offset {
            0x400 => self.out << BITS_SHIFT,
            0x40c => self.enable << BITS_SHIFT,
            0x404 | 0x408 | 0x410 | 0x414 => 0,
            0x424 => inputs << BITS_SHIFT,
            _ if PINS.contains(&offset) => self.pins[((offset - PINS.start) / 4) as usize],
            _ if WORDS.contains(&offset) => self.words[((offset - WORDS.start) / 4) as usize],
            0x4dc => self.ext_wakeup0,
            _ => return None,
        })
    }

    /// Writes the register at `offset`, or returns false for one not kept.
    pub(crate) fn write(&mut self, offset: u32, value: u32) -> bool {
        let bits = value >> BITS_SHIFT;
        match offset {
            0x400 => self.out = bits,
            0x404 => self.out |= bits,
            0x408 => self.out &= !bits,
            0x40c => self.enable = bits,
            0x410 => self.enable |= bits,
            0x414 => self.enable &= !bits,
            0x424 => {}
            _ if PINS.contains(&offset) => {
                self.pins[((offset - PINS.start) / 4) as usize] = value;
            }
            _ if WORDS.contains(&offset) => {
                self.words[((offset - WORDS.start) / 4) as usize] = value;
            }
            0x4dc => self.ext_wakeup0 = value,
            _ => return false,
        }
        true
    }

    /// Takes the words of [`HOLDS`], and returns whether they moved.
    pub(crate) fn take_holds(&mut self, holds: [u32; 4]) -> bool {
        std::mem::replace(&mut self.holds, holds) != holds
    }

    /// The pads the RTC has.
    pub(crate) fn has(&self) -> u64 {
        let given = self.words.iter().enumerate();
        given
            .filter(|(_, word)| *word & MUX_SEL != 0)
            .fold(0, |pads, (pad, _)| pads | 1 << pad)
    }

    /// The pads the holds keep, awake or in a deep sleep.
    pub(crate) fn held(&self, deep: bool) -> u64 {
        let [pwc, iso, rtc, digital] = self.holds;
        let rtc = if pwc & PAD_FORCE_HOLD != 0 {
            RTC_SIDE
        } else {
            u64::from(rtc) & RTC_SIDE
        };
        let all = FORCE_HOLD | if deep { AUTOHOLD_EN } else { 0 };
        let digital = match iso {
            _ if iso & FORCE_UNHOLD != 0 => 0,
            _ if iso & all != 0 => u64::MAX,
            // In a deep sleep the pads with no RTC side are held all together or not at all.
            _ if deep => 0,
            _ => u64::from(digital) << DIGITAL_FROM,
        };
        rtc | digital & ((1 << super::gpio::PADS) - 1) & !RTC_SIDE
    }

    /// What the RTC does with `pad`, which it has.
    pub(crate) fn drive(&self, pad: usize, sleeping: bool) -> PadDrive {
        let word = self.words[pad];
        let oe = if sleeping && word & SLP_SEL != 0 {
            word & SLP_OE != 0
        } else {
            self.enable >> pad & 1 != 0
        };
        let on = word & FUN_SEL == 0 && oe;
        match self.out >> pad & 1 != 0 {
            false if on => PadDrive::Low,
            true if on && self.pins[pad] & PAD_DRIVER == 0 => PadDrive::High,
            _ => match (word & PULL_UP != 0, word & PULL_DOWN != 0) {
                (true, true) => PadDrive::PullBoth,
                (true, false) => PadDrive::PullUp,
                (false, true) => PadDrive::PullDown,
                (false, false) => PadDrive::Off,
            },
        }
    }

    /// Whether the RTC reads `pad`, which it has.
    pub(crate) fn listens(&self, pad: usize, sleeping: bool) -> bool {
        let word = self.words[pad];
        if sleeping && word & SLP_SEL != 0 {
            word & SLP_IE != 0
        } else {
            word & FUN_IE != 0
        }
    }

    /// `RTC_GPIO_PINn_REG` for RTC pad `pad` (`0..22`).
    pub(crate) fn pin(&self, pad: usize) -> u32 {
        self.pins[pad]
    }

    /// The pad `RTC_IO_EXT_WAKEUP0_REG` picks for `ext0`.
    pub(crate) fn ext0(&self) -> usize {
        (self.ext_wakeup0 >> 27) as usize
    }
}
