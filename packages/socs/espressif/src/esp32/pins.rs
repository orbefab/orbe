//! The pads: GPIO, the GPIO matrix, IO_MUX and the RTC side of the pads that have one.
//!
//! IO_MUX gives each pad to one of its functions. Function 2 is GPIO on every pad, and so is
//! function 0 on the pads that have no other. The GPIO function drives the pad from
//! `GPIO_OUT` or from the peripheral signal `GPIO_FUNCn_OUT_SEL_CFG` names. A pad given to a signal
//! of [`MODELED`] drives that signal's level. A pad given to any other drives nothing, since a
//! sketch that starts that peripheral stops at its registers. The clock outputs have no registers
//! of their own, so the model refuses them here.
//!
//! The pads with an RTC side take their pulls and their drive strength from RTC_IO, and the others
//! theirs from IO_MUX. Each of the four strengths gives about half the current of the next, 40 mA
//! at the most and 20 mA after reset. The ADC reads a pad whatever has it.
//!
//! `MUX_SEL` in RTC_IO gives a pad to the RTC's own GPIO, which drives it from `RTC_GPIO_OUT` and
//! reads it into `RTC_GPIO_IN`. GPIO then neither drives the pad nor reads it. The model refuses
//! the other RTC functions of a pad, which are the DAC, touch and the ULP's I2C, and the settings a
//! pad may switch to for a sleep.
//!
//! A hold keeps what the pad does and whether its input is on as they are, whatever a register
//! or a reset then says, until it ends. Each RTC pad has a bit of its own in RTC_IO and one in
//! `RTC_CNTL_HOLD_FORCE_REG`, and each other pad one in `RTC_IO_DIG_PAD_HOLD_REG`.
//!
//! In a deep sleep the digital core has no power, so a pad with no RTC side lets go, unless
//! `RTC_CNTL_DG_PAD_AUTOHOLD_EN` has all of them held for the length of the sleep. A pad with an
//! RTC side does what RTC_IO has it do, and lets go too where the RTC peripherals lose their power.
//! A light sleep leaves each pad as it is. `RTC_GPIO_PINn` and `GPIO_PINn` have a level of a pad
//! wake the chip from one.
//!
//! GPIO6 to GPIO11 carry the flash. A store that takes one of them from it ends the run, since the
//! chip then fetches no more code. A pad carries the flash on IO_MUX's function 1, or on the GPIO
//! function with its SPI signal and no other setting of the matrix, as IDF's bootloader leaves
//! all but the clock. A pad the flash's data comes in on needs its input on too, and loses it
//! where the matrix reads its signal from elsewhere. A store that takes the signal off the matrix
//! goes on, since `esp_restart()` makes one from IRAM, once it needs the flash no more.
//!
//! GPIO9 and GPIO10 carry data only while SPI0 reads the flash on four lines. On fewer they are
//! the flash's HOLD and WP pins. WP guards only the flash's status registers, so the run goes on
//! without it. HOLD low stops the flash, unless a bit in the flash turns the pin off, and the
//! model does not know that bit. So a store that takes GPIO9 ends the run as something the model
//! can't tell.
//!
//! A pad reads the level its net last had. One with no net reads what it drives, else its pull,
//! else low. With both pulls it keeps its last level. A pad whose input is off reads 0.
//!
//! A change of level latches the pad's edge bit, and a level interrupt stands while the level
//! does. Each CPU has its own enable in `GPIO_PINn`, and its own interrupt line.
//!
//! ESP32 TRM v5.5, chapter 6, IDF v5.5.5,
//! `components/soc/esp32/register/soc/{gpio,io_mux,rtc_io}_reg.h`, and for the state of the pads
//! after reset and their strengths ESP32 datasheet v5.3, table IO_MUX and its note 8.

use super::blocks::Refused;
use super::{i2c, spi};
use crate::holds::{Frozen, Held};
use crate::s3::{PadDrive, Tick};

pub(crate) const GPIO: u32 = 0x3ff4_4000;
pub(crate) const IO_MUX: u32 = 0x3ff4_9000;
/// RTC_IO's block, inside RTC_CNTL's page.
pub(crate) const RTC_IO: std::ops::Range<u32> = 0x3ff4_8400..0x3ff4_8800;

const PADS: usize = 40;
const ALL: u64 = (1 << PADS) - 1;
/// GPIO34 to GPIO39 have no output and no pull.
const OUTPUTS: u64 = (1 << 34) - 1;
/// The pads the package has none of: GPIO20 only on some, 24 and 28 to 31.
const ABSENT: u64 = 1 << 24 | 0xf << 28;

/// `GPIO_PIN0_REG`. Before it lie the words that set levels, and from it on what each pad and each
/// signal is given to.
pub(crate) const SETTINGS: u32 = 0x88;
const PIN_CTRL: u32 = 0x00;
/// The pad at each IO_MUX offset from 0x04 on. `components/soc/esp32/gpio_periph.c`.
const MUX_ORDER: [u8; 36] = [
    36, 37, 38, 39, 34, 35, 32, 33, 25, 26, 27, 14, 12, 13, 15, 2, 0, 4, 16, 17, 9, 10, 11, 6, 7,
    8, 5, 18, 19, 20, 21, 22, 3, 1, 23, 24,
];
const FUN_PD: u32 = 1 << 7;
const FUN_PU: u32 = 1 << 8;
const FUN_IE: u32 = 1 << 9;
/// A pad's drive strength, 0 to 3. Every pad resets to 2, on both sides.
const FUN_DRV_SHIFT: u32 = 10;
const FUN_DRV: u32 = 0x3 << FUN_DRV_SHIFT;
const FUN_DRV_RESET: u32 = 2 << FUN_DRV_SHIFT;
const MCU_SEL_SHIFT: u32 = 12;
/// The pads whose function 0 is GPIO.
const GPIO_FUNCTION_0: u64 = 1 << 0 | 1 << 2 | 1 << 4 | 1 << 5 | 0x0fff << 16 | 0xff << 32;
/// The pads whose function 1 is a clock output: GPIO0, GPIO1 and GPIO3.
const CLOCK_FUNCTION_1: u64 = 1 << 0 | 1 << 1 | 1 << 3;
/// The pads whose input is on after reset, and those with a pull-up there and no RTC side.
const RESET_IE: u64 = 0x00ff_ffff;
const RESET_PU: u64 = 1 << 1 | 1 << 3 | 1 << 5 | 0x3f << 6;

const OUT_SEL: u32 = 0x1ff;
const OUT_SEL_GPIO: u32 = 256;
const OUT_INV: u32 = 1 << 9;
const OEN_SEL: u32 = 1 << 10;
const OEN_INV: u32 = 1 << 11;
/// `SIG_IN_FUNC224` to `228`, which pass an input signal on to a pad.
const PASS_THROUGH: std::ops::RangeInclusive<u32> = 224..=228;
const IN_SEL: u32 = 0x3f;
const IN_LOW: u32 = 0x30;
const IN_HIGH: u32 = 0x38;
const IN_INV: u32 = 1 << 6;
const SIG_IN_SEL: u32 = 1 << 7;

const PAD_DRIVER: u32 = 1 << 2;
const INT_TYPE_SHIFT: u32 = 7;
const WAKEUP: u32 = 1 << 10;
/// Each CPU's bit of `INT_ENA` in `GPIO_PINn`, the PRO CPU's first, and the bits of their NMIs
/// and the SDIO slave.
const INT_ENA: [u32; 2] = [1 << 15, 1 << 13];
const INT_ENA_OTHERS: u32 = 1 << 14 | 1 << 16 | 1 << 17;

/// `U0TXD_OUT_IDX`, `U1TXD_OUT_IDX` and `U2TXD_OUT_IDX`, which RXD's indexes equal.
pub(crate) const UART_SIGNALS: [u8; 3] = [14, 17, 198];
/// `LEDC_HS_SIG_OUT0_IDX`. The other 7 high-speed channels and the 8 low-speed ones follow it.
pub(crate) const LEDC_SIGNAL: u8 = 71;
/// `PWM0_OUT0A_IDX` and `PWM1_OUT0A_IDX`, each with the unit's other five outputs after it.
pub(crate) const MOTOR_SIGNALS: [u8; 2] = [32, 108];
/// `RMT_SIG_OUT0_IDX` and `RMT_SIG_IN0_IDX`, each with the other seven channels' after it.
pub(crate) const RMT_SIGNAL: u8 = 87;
pub(crate) const RMT_INPUT: u8 = 83;
/// The first of each run of peripheral outputs the model has, with how many there are.
/// `components/soc/esp32/include/soc/gpio_sig_map.h`.
const MODELED: [(u8, u8); 15] = [
    (14, 1),
    (17, 1),
    (198, 1),
    (LEDC_SIGNAL, 16),
    (RMT_SIGNAL, 8),
    (MOTOR_SIGNALS[0], 6),
    (MOTOR_SIGNALS[1], 6),
    (i2c::SIGNALS[0][0], 2),
    (i2c::SIGNALS[1][0], 2),
    (spi::OUTPUTS[0][0], 1),
    (spi::OUTPUTS[0][1], 2),
    (spi::OUTPUTS[0][3], 2),
    (spi::OUTPUTS[1][0], 1),
    (spi::OUTPUTS[1][1], 1),
    (spi::OUTPUTS[1][2], 3),
];
/// Each UART's TXD pad on IO_MUX with its function, and its RXD pad's.
const UART_TXD: [(usize, u32); 3] = [(1, 0), (10, 4), (17, 4)];
const UART_RXD: [(usize, u32); 3] = [(3, 0), (9, 4), (16, 4)];
/// The pads IO_MUX's function 1 gives CLK, D and CS0 of SPI2 and SPI3, each with its signal, and
/// those it gives their Q. HD and WP, which only four data lines use, are not here.
const SPI_FUNCTION: u32 = 1;
const SPI_PADS: [(usize, u8); 6] = [
    (14, spi::OUTPUTS[0][0]),
    (13, spi::OUTPUTS[0][1]),
    (15, spi::OUTPUTS[0][2]),
    (18, spi::OUTPUTS[1][0]),
    (23, spi::OUTPUTS[1][1]),
    (5, spi::OUTPUTS[1][2]),
];
const SPI_MISO: [(usize, u8); 2] = [(12, spi::MISO[0]), (19, spi::MISO[1])];

/// The pads that carry the flash, each with its SPI signal, which has one index in both
/// directions: the clock, Q, D, HD, WP and CS0. `FLASH_CLK_IO` and its fellows in
/// `components/bootloader_support/bootloader_flash/include/bootloader_flash_config.h`.
const FLASH: [(usize, u32); 6] = [(6, 0), (7, 1), (8, 2), (9, 3), (10, 4), (11, 5)];
/// The pads of HD and WP, which carry data only on four lines.
const FLASH_HD: usize = 9;
const FLASH_WP: usize = 10;
/// The IO_MUX function that gives a pad to SPI0 and SPI1, `MSPI_FUNC_NUM`.
const FLASH_FUNCTION: u32 = 1;

/// One pad's part of an RTC_IO register.
struct RtcPad {
    offset: u32,
    pad: usize,
    pull_up: u32,
    pull_down: u32,
    /// `MUX_SEL`, which gives the pad to the RTC.
    mux_sel: u32,
    hold: u32,
    /// `FUN_IE`, the RTC's input.
    input: u32,
    /// `FUN_SEL`, 0 for the RTC's GPIO.
    function: u32,
    /// `SLP_SEL`, which has the pad take other settings in a sleep.
    sleeps: u32,
    /// Its bit of `RTC_CNTL_HOLD_FORCE_REG`.
    hold_force: u32,
    /// Where its drive strength's two bits start.
    strength: u32,
    /// The bits that power the DAC or a touch pad.
    analog: (u32, &'static str),
}

/// Touch pad `index`.
const fn touch(index: u32, offset: u32, pad: usize) -> RtcPad {
    RtcPad {
        offset,
        pad,
        pull_up: 1 << 27,
        pull_down: 1 << 28,
        mux_sel: 1 << 19,
        hold: 1 << 31,
        input: 1 << 13,
        function: 0x3 << 17,
        sleeps: 1 << 16,
        hold_force: 1 << (8 + index),
        strength: 29,
        analog: (1 << 20 | 1 << 22, "a touch pad"),
    }
}

/// The pad of DAC `index`, from 0.
const fn dac(index: u32, offset: u32, pad: usize) -> RtcPad {
    RtcPad {
        offset,
        pad,
        pull_up: 1 << 27,
        pull_down: 1 << 28,
        mux_sel: 1 << 17,
        hold: 1 << 29,
        input: 1 << 11,
        function: 0x3 << 15,
        sleeps: 1 << 14,
        hold_force: 1 << (2 + index),
        strength: 30,
        analog: (1 << 10 | 1 << 18, "the DAC"),
    }
}

/// GPIO34 to GPIO39, which have no pulls and no output. `input` is the place of `FUN_IE`, from
/// which the other fields lie as in one another's.
const fn sense(offset: u32, pad: usize, [hold, mux_sel, input, force]: [u32; 4]) -> RtcPad {
    RtcPad {
        offset,
        pad,
        pull_up: 0,
        pull_down: 0,
        mux_sel: 1 << mux_sel,
        hold: 1 << hold,
        input: 1 << input,
        function: 0x3 << (input + 3),
        sleeps: 1 << (input + 2),
        hold_force: 1 << force,
        strength: 0,
        analog: (0, ""),
    }
}

/// Where `RTC_IO_SENSOR_PADS_REG` lies, the first of the pads' registers. The pads of
/// [`RTC_PADS`] are in the order of the RTC's own numbers for them, `RTCIO_GPIO36_CHANNEL` and its
/// fellows. `components/soc/esp32/rtc_io_periph.c`.
const RTC_PADS_AT: u32 = 0x7c;
const RTC_PADS: [RtcPad; 18] = [
    sense(0x7c, 36, [31, 27, 19, 4]),
    sense(0x7c, 37, [30, 26, 14, 5]),
    sense(0x7c, 38, [29, 25, 9, 6]),
    sense(0x7c, 39, [28, 24, 4, 7]),
    sense(0x80, 34, [31, 29, 23, 0]),
    sense(0x80, 35, [30, 28, 18, 1]),
    dac(0, 0x84, 25),
    dac(1, 0x88, 26),
    RtcPad {
        offset: 0x8c,
        pad: 33,
        pull_up: 1 << 27,
        pull_down: 1 << 28,
        mux_sel: 1 << 18,
        hold: 1 << 29,
        input: 1 << 11,
        function: 0x3 << 15,
        sleeps: 1 << 14,
        hold_force: 1 << 17,
        strength: 30,
        analog: (1 << 19, "the 32 kHz crystal's pads"),
    },
    RtcPad {
        offset: 0x8c,
        pad: 32,
        pull_up: 1 << 22,
        pull_down: 1 << 23,
        mux_sel: 1 << 17,
        hold: 1 << 24,
        input: 1 << 5,
        function: 0x3 << 9,
        sleeps: 1 << 8,
        hold_force: 1 << 16,
        strength: 25,
        analog: (1 << 19, "the 32 kHz crystal's pads"),
    },
    touch(0, 0x94, 4),
    touch(1, 0x98, 0),
    touch(2, 0x9c, 2),
    touch(3, 0xa0, 15),
    touch(4, 0xa4, 13),
    touch(5, 0xa8, 12),
    touch(6, 0xac, 14),
    touch(7, 0xb0, 27),
];
/// The pads with an RTC side.
const RTC_SIDE: u64 = {
    let (mut bits, mut k) = (0, 0);
    while k < RTC_PADS.len() {
        bits |= 1 << RTC_PADS[k].pad;
        k += 1;
    }
    bits
};
/// The pad of each bit of `RTC_IO_DIG_PAD_HOLD_REG`, or 40 for none. `GPIO_HOLD_MASK` in
/// `components/soc/esp32/gpio_periph.c`.
const DIG_HOLDS: [u8; 17] = [3, 1, 6, 7, 8, 9, 10, 11, 5, 16, 17, 18, 19, 40, 21, 22, 23];
/// Where the RTC's words for its 18 pads start in `RTC_GPIO_OUT_REG` and its fellows.
const RTC_BITS_SHIFT: u32 = 14;
/// `RTC_GPIO_PIN0_REG`, and past the last one. Each has `PAD_DRIVER`, `INT_TYPE` and
/// `WAKEUP_ENABLE` where `GPIO_PINn` has them.
const RTC_PINS: std::ops::Range<u32> = 0x28..0x70;
const DIG_PAD_HOLD: u32 = 0x74;
/// `RTC_IO_EXT_WAKEUP0_REG`, with the RTC's number of a pad from bit 27 on.
const EXT_WAKEUP0: u32 = 0xbc;
/// The registers of [`RTC_PADS`] from [`RTC_PADS_AT`] on, with their reset values.
const RTC_WORDS: [u32; 14] = [
    0,
    0,
    0x8000_0000,
    0x8000_0000,
    0x8410_0010,
    0, // `RTC_IO_TOUCH_CFG_REG`, kept nowhere
    0x5200_0000,
    0x4a00_0000,
    0x5200_0000,
    0x4a00_0000,
    0x5200_0000,
    0x5200_0000,
    0x4a00_0000,
    0x4200_0000,
];

/// `GPIO_IN_REG` and `GPIO_IN1_REG`.
pub(crate) const IN: u32 = 0x3c;
pub(crate) const IN1: u32 = 0x40;
/// `GPIO_STRAP_REG`, and its bit for each strapping pad. ESP32 TRM v5.5, register 6.13, and IDF
/// v5.5.5, `components/soc/esp32/include/soc/boot_mode.h`.
pub(crate) const STRAP: u32 = 0x38;
const STRAPS: [(usize, u32); 6] = [
    (12, 1 << 5),
    (0, 1 << 4),
    (2, 1 << 3),
    (4, 1 << 2),
    (15, 1 << 1),
    (5, 1 << 0),
];

const PART: &str = "GPIO";
const RTC_PART: &str = "the RTC pins (RTC_IO)";

/// The name of `pad`.
pub(crate) fn name(pad: u8) -> &'static str {
    const NAMES: [&str; PADS] = [
        "GPIO0", "GPIO1", "GPIO2", "GPIO3", "GPIO4", "GPIO5", "GPIO6", "GPIO7", "GPIO8", "GPIO9",
        "GPIO10", "GPIO11", "GPIO12", "GPIO13", "GPIO14", "GPIO15", "GPIO16", "GPIO17", "GPIO18",
        "GPIO19", "GPIO20", "GPIO21", "GPIO22", "GPIO23", "GPIO24", "GPIO25", "GPIO26", "GPIO27",
        "GPIO28", "GPIO29", "GPIO30", "GPIO31", "GPIO32", "GPIO33", "GPIO34", "GPIO35", "GPIO36",
        "GPIO37", "GPIO38", "GPIO39",
    ];
    NAMES[usize::from(pad)]
}

/// The set bits of `bits`.
pub(crate) fn pads(mut bits: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        (bits != 0).then(|| {
            let pad = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            pad
        })
    })
}

/// The holds that RTC_CNTL sets for the pads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Holds {
    /// `RTC_CNTL_HOLD_FORCE_REG`.
    pub(crate) force: u32,
    /// `RTC_CNTL_DG_PAD_FORCE_UNHOLD`, with which no pad without an RTC side is held.
    pub(crate) digital_off: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Pins {
    out: u64,
    enable: u64,
    out_sel: [u32; PADS],
    in_sel: [u32; 256],
    mux: [u32; PADS],
    rtc: [u32; RTC_WORDS.len()],
    /// Each pad's RTC pulls and strength as `FUN_PU`, `FUN_PD` and `FUN_DRV`, for the pads of
    /// [`RTC_PADS`].
    rtc_pulls: [Option<u32>; PADS],
    /// The pads `MUX_SEL` gives to the RTC, and those of them with their RTC input on.
    rtc_has: u64,
    rtc_reads: u64,
    /// `RTC_GPIO_OUT_REG`, `RTC_GPIO_ENABLE_REG` and `RTC_GPIO_PINn_REG`, a bit or a word for each
    /// of [`RTC_PADS`].
    rtc_out: u32,
    rtc_enable: u32,
    rtc_pin: [u32; RTC_PADS.len()],
    dig_pad_hold: u32,
    ext_wakeup0: u32,
    holds: Holds,
    /// Whether all the pads without an RTC side are held, for the length of a deep sleep.
    auto_hold: bool,
    held: Held<PADS>,
    /// In a deep sleep, the pads whose side has its power.
    powered: Option<u64>,
    pin: [u32; PADS],
    /// The pads each CPU takes interrupts from, the PRO CPU's first.
    enabled: [u64; 2],
    status: u64,
    /// The level of each pad's net, for a pad that has one.
    nets: [Option<bool>; PADS],
    /// The level of every pad, whether its input is on or not.
    levels: u64,
    /// The level of each peripheral output.
    signals: [bool; 256],
    /// The peripheral output each pad is given to, and the pads each output is given to.
    sources: [Option<u8>; PADS],
    routes: [u64; 256],
    drives: [PadDrive; PADS],
    pin_ctrl: u32,
    /// The strapping pads' levels, once the ROM read them after a system reset. Later levels do
    /// not change them.
    strap: Option<u32>,
    /// The pads that neither drive nor pull and that the program has not read since, and when it
    /// first read each since the pad last stopped.
    unread: u64,
    off_reads: [Option<Tick>; PADS],
}

impl Pins {
    /// The pads after a reset of the digital core.
    pub(crate) fn new() -> Pins {
        let mut mux = [0; PADS];
        for (pad, word) in mux.iter_mut().enumerate() {
            let bit = |bits: u64, value| if bits >> pad & 1 != 0 { value } else { 0 };
            *word = FUN_DRV_RESET | bit(RESET_IE, FUN_IE) | bit(RESET_PU, FUN_PU);
        }
        let mut pins = Pins {
            out: 0,
            enable: 0,
            out_sel: [OUT_SEL_GPIO; PADS],
            in_sel: [0; 256],
            mux,
            rtc: RTC_WORDS,
            rtc_pulls: [None; PADS],
            rtc_has: 0,
            rtc_reads: 0,
            rtc_out: 0,
            rtc_enable: 0,
            rtc_pin: [0; RTC_PADS.len()],
            dig_pad_hold: 0,
            ext_wakeup0: 0,
            holds: Holds {
                force: 0,
                digital_off: true,
            },
            auto_hold: false,
            held: Held::none(),
            powered: None,
            pin: [0; PADS],
            enabled: [0; 2],
            status: 0,
            nets: [None; PADS],
            levels: 0,
            signals: [false; 256],
            sources: [None; PADS],
            routes: [0; 256],
            drives: [PadDrive::Off; PADS],
            pin_ctrl: 0,
            strap: None,
            unread: ALL,
            off_reads: [None; PADS],
        };
        for word in 0..RTC_WORDS.len() {
            pins.take_rtc_pads(word);
        }
        for signal in UART_SIGNALS.into_iter().chain(i2c::SIGNALS.concat()).chain(
            spi::OUTPUTS
                .iter()
                .flat_map(|signals| signals[2..].to_vec()),
        ) {
            pins.signals[usize::from(signal)] = true;
        }
        (0..PADS).for_each(|pad| pins.take_source(pad));
        pins.refresh(ALL);
        pins.status = 0;
        pins
    }

    /// A reset of the digital core, and with `rtc` of the RTC domain. The nets keep their levels,
    /// and without `rtc` the RTC side and the holds keep all they have.
    pub(crate) fn reset(&mut self, rtc: bool) {
        let old = std::mem::replace(self, Pins::new());
        self.nets = old.nets;
        self.off_reads = old.off_reads;
        if !rtc {
            self.strap = old.strap;
            self.rtc = old.rtc;
            self.rtc_pulls = old.rtc_pulls;
            (self.rtc_has, self.rtc_reads) = (old.rtc_has, old.rtc_reads);
            self.rtc_out = old.rtc_out;
            self.rtc_enable = old.rtc_enable;
            self.rtc_pin = old.rtc_pin;
            self.dig_pad_hold = old.dig_pad_hold;
            self.ext_wakeup0 = old.ext_wakeup0;
            self.holds = old.holds;
            self.auto_hold = old.auto_hold;
            self.held = old.held;
            self.powered = old.powered;
        }
        self.refresh(ALL);
        self.status = 0;
    }

    pub(crate) fn drive(&self, pad: u8) -> PadDrive {
        self.drives[usize::from(pad)]
    }

    /// Sets the level of a pad's net.
    pub(crate) fn set_net(&mut self, pad: u8, level: bool) {
        self.nets[usize::from(pad)] = Some(level);
        self.refresh(1 << pad);
    }

    /// Sets the level of a peripheral output.
    pub(crate) fn set_signal(&mut self, signal: u8, level: bool) {
        let signal = usize::from(signal);
        if self.signals[signal] != level {
            self.signals[signal] = level;
            self.refresh(self.routes[signal]);
        }
    }

    /// The pads given to a peripheral output.
    pub(crate) fn route(&self, signal: u8) -> u64 {
        self.routes[usize::from(signal)]
    }

    /// Whether a pad puts out peripheral output `signal`. One that is held or that the RTC has does
    /// not.
    pub(crate) fn carried(&self, signal: u8) -> bool {
        pads(self.route(signal)).any(|pad| self.output(pad).is_some())
    }

    /// Takes the peripheral output `pad` is given to, whether its output is on or not.
    fn take_source(&mut self, pad: usize) {
        let modeled = |signal: u32| {
            let mut runs = MODELED.iter();
            runs.any(|&(first, count)| {
                (first.into()..u32::from(first) + u32::from(count)).contains(&signal)
            })
        };
        let source = if self.is_gpio(pad) {
            let signal = self.out_sel[pad] & OUT_SEL;
            modeled(signal).then_some(signal as u8)
        } else {
            let txd = (pad, self.function(pad));
            let index = UART_TXD.iter().position(|&at| at == txd);
            let uart = index.map(|index| UART_SIGNALS[index]);
            uart.or_else(|| self.spi_signal(&SPI_PADS, pad))
        };
        if let Some(old) = std::mem::replace(&mut self.sources[pad], source) {
            self.routes[usize::from(old)] &= !(1 << pad);
        }
        if let Some(new) = source {
            self.routes[usize::from(new)] |= 1 << pad;
        }
    }

    /// The signal of `among` IO_MUX gives `pad` to.
    fn spi_signal(&self, among: &[(usize, u8)], pad: usize) -> Option<u8> {
        let given = among.iter().find(|given| given.0 == pad);
        given
            .filter(|_| self.function(pad) == SPI_FUNCTION)
            .map(|given| given.1)
    }

    /// The pad UART `index`'s RXD reads, or the level it reads where no pad gives it one.
    fn rxd_from(&self, index: usize) -> Result<usize, bool> {
        let sel = self.in_sel[usize::from(UART_SIGNALS[index])];
        if sel & SIG_IN_SEL == 0 {
            let (pad, function) = UART_RXD[index];
            return if self.function(pad) == function {
                Ok(pad)
            } else {
                Err(true)
            };
        }
        match sel & IN_SEL {
            IN_HIGH => Err(true),
            IN_LOW => Err(false),
            pad if (pad as usize) < PADS => Ok(pad as usize),
            _ => Err(true),
        }
    }

    /// The level UART `index`'s RXD reads, high where nothing gives it one.
    pub(crate) fn rxd(&self, index: usize) -> bool {
        let sel = self.in_sel[usize::from(UART_SIGNALS[index])];
        let inverted = sel & SIG_IN_SEL != 0 && sel & IN_INV != 0;
        let level = match self.rxd_from(index) {
            Ok(pad) => self.input(pad),
            Err(level) => level,
        };
        level ^ inverted
    }

    /// The one pad that puts out peripheral output `signal` as it is, if any has it, or `None`
    /// where it is inverted, off or on several pads. A pad that keeps the signal of a bus that has
    /// moved on, with its output off, is none of them.
    pub(crate) fn plain_output(&self, signal: u8) -> Option<Option<u8>> {
        let given = self.route(signal);
        if given == 0 {
            return Some(None);
        }
        let mut on = pads(given).filter_map(|pad| Some((pad, self.output(pad)?)));
        match (on.next(), on.next()) {
            (Some((pad, level)), None) if level == self.signals[usize::from(signal)] => {
                Some(Some(pad as u8))
            }
            _ => None,
        }
    }

    /// Whether a store of `value` at `offset` may turn on or off a pad that a peripheral has.
    pub(crate) fn turns(&self, offset: u32, value: u32) -> bool {
        let first = match offset {
            0x20..=0x28 => 0,
            0x2c..=0x34 => 32,
            _ => return false,
        };
        // The words themselves set every pad, and their set and clear registers those of `value`.
        let every = matches!(offset, 0x20 | 0x2c);
        let named = |pad: usize| every || value >> (pad - first) & 1 != 0;
        (first..PADS.min(first + 32)).any(|pad| self.sources[pad].is_some() && named(pad))
    }

    /// The one pad that carries `signal`, a peripheral's output and its input of the same index,
    /// both ways as an open drain.
    pub(crate) fn open_drain(&self, signal: u8) -> Option<u8> {
        let given = self.plain_output(signal)?;
        let given = given.filter(|&pad| self.pin[usize::from(pad)] & PAD_DRIVER != 0);
        given.filter(|_| self.plain_input(signal) == Some(given))
    }

    /// The one pad that puts out peripheral output `signal` as it is, high and low.
    pub(crate) fn push_pull(&self, signal: u8) -> Option<u8> {
        let given = self.plain_output(signal)?;
        given.filter(|&pad| self.pin[usize::from(pad)] & PAD_DRIVER == 0)
    }

    /// The level of peripheral output `signal`.
    pub(crate) fn signal(&self, signal: u8) -> bool {
        self.signals[usize::from(signal)]
    }

    /// The pads that put out peripheral output `signal` with their input on, and those of them
    /// that `level` of it puts high.
    pub(crate) fn shown(&self, signal: u8, level: bool) -> [u64; 2] {
        let on = |&pad: &usize| self.output(pad).is_some() && self.mux[pad] & FUN_IE != 0;
        let shown = pads(self.route(signal)).filter(on);
        shown.fold([0; 2], |[all, high], pad| {
            let inverted = self.is_gpio(pad) && self.out_sel[pad] & OUT_INV != 0;
            [all | 1 << pad, high | u64::from(level ^ inverted) << pad]
        })
    }

    /// The pad that gives a peripheral input its level as it is, if any, or `None` where it is
    /// inverted.
    pub(crate) fn plain_input(&self, signal: u8) -> Option<Option<u8>> {
        let sel = self.in_sel[usize::from(signal)];
        let inverted = sel & SIG_IN_SEL != 0 && sel & IN_INV != 0;
        (!inverted).then(|| self.given(signal).ok().map(|pad| pad as u8))
    }

    /// Whether peripheral input `signal` comes through the matrix.
    pub(crate) fn through_matrix(&self, signal: u8) -> bool {
        self.in_sel[usize::from(signal)] & SIG_IN_SEL != 0
    }

    /// The pad that gives peripheral input `signal` its level, or the level the matrix gives it.
    fn given(&self, signal: u8) -> Result<usize, bool> {
        let sel = self.in_sel[usize::from(signal)];
        match sel & IN_SEL {
            _ if sel & SIG_IN_SEL == 0 => {
                let mut direct = SPI_MISO.iter().chain(&SPI_PADS);
                let pad = direct.find(|given| given.1 == signal);
                let pad = pad.filter(|given| self.function(given.0) == SPI_FUNCTION);
                pad.map(|given| given.0).ok_or(false)
            }
            IN_HIGH => Err(true),
            pad if (pad as usize) < PADS => Ok(pad as usize),
            _ => Err(false),
        }
    }

    /// Whether a pad gives peripheral input `signal` its level.
    pub(crate) fn gives(&self, signal: u8) -> bool {
        self.given(signal).is_ok()
    }

    /// The level of peripheral input `signal`, low where nothing gives it one.
    pub(crate) fn input_signal(&self, signal: u8) -> bool {
        let sel = self.in_sel[usize::from(signal)];
        let level = self
            .given(signal)
            .map_or_else(|level| level, |pad| self.input(pad));
        level ^ (sel & SIG_IN_SEL != 0 && sel & IN_INV != 0)
    }

    /// The pads whose every change something in the chip sees: an edge interrupt, a level one, a
    /// UART's RXD, or one of the peripheral inputs in `inputs`, one bit for each signal.
    pub(crate) fn heard(&self, inputs: u128) -> u64 {
        let interrupts = |&pad: &usize| self.pin[pad] >> INT_TYPE_SHIFT & 0x7 != 0;
        let uarts = (0..UART_SIGNALS.len()).filter_map(|index| self.rxd_from(index).ok());
        let inputs = (0..128).filter(|&signal| inputs >> signal & 1 != 0);
        let inputs = inputs.filter_map(|signal| self.given(signal).ok());
        let heard = (0..PADS).filter(interrupts).chain(uarts).chain(inputs);
        heard.fold(0, |bits, pad| bits | 1 << pad)
    }

    /// Whether each CPU's GPIO interrupt line is high, the PRO CPU's first.
    pub(crate) fn lines(&self) -> [bool; 2] {
        if self.enabled == [0; 2] {
            return [false; 2];
        }
        self.enabled.map(|enabled| self.pending(enabled) != 0)
    }

    fn function(&self, pad: usize) -> u32 {
        self.mux[pad] >> MCU_SEL_SHIFT & 0x7
    }

    fn is_gpio(&self, pad: usize) -> bool {
        match self.function(pad) {
            0 => GPIO_FUNCTION_0 >> pad & 1 != 0,
            function => function == 2,
        }
    }

    /// Whether `pad` carries the flash, which SPI0 reads on `lines` data lines.
    fn carries_flash(&self, pad: usize, lines: u8) -> bool {
        let Some(&(_, signal)) = FLASH.iter().find(|&&(at, _)| at == pad) else {
            return false;
        };
        let from = self.in_sel[signal as usize];
        let heard = from & SIG_IN_SEL == 0 || from == SIG_IN_SEL | pad as u32;
        let given = match self.function(pad) {
            FLASH_FUNCTION => true,
            _ => self.is_gpio(pad) && self.out_sel[pad] == signal,
        };
        // The pads the data comes in on: Q, then D, then HD and WP.
        let read = match pad {
            7 => true,
            8 => lines >= 2,
            FLASH_HD | FLASH_WP => lines == 4,
            _ => false,
        };
        given && (!read || heard && self.mux[pad] & FUN_IE != 0)
    }

    /// What a store does that took `pad` from a flash read on `lines` data lines.
    fn taken(pad: usize, lines: u8) -> Result<(), Refused> {
        match pad {
            FLASH_WP if lines < 4 => Ok(()),
            FLASH_HD if lines < 4 => Err(Refused::FlashHold(pad as u8)),
            _ => Err(Refused::FlashPin(pad as u8)),
        }
    }

    /// The level the RTC's GPIO gives `pad`, which it has, while its output is on.
    fn rtc_output(&self, pad: usize) -> Option<bool> {
        let index = RTC_PADS.iter().position(|rtc| rtc.pad == pad)?;
        let on = self.rtc_enable >> index & 1 != 0 && OUTPUTS >> pad & 1 != 0;
        let level = self.rtc_out >> index & 1 != 0;
        let open_drain = self.rtc_pin[index] & PAD_DRIVER != 0;
        (on && !(open_drain && level)).then_some(level)
    }

    /// Whether GPIO has no say in what `pad` does: a hold, the RTC or a deep sleep has it.
    fn is_away(&self, pad: usize) -> bool {
        (self.held.pads() | self.rtc_has) >> pad & 1 != 0 || self.powered.is_some()
    }

    /// The level the output GPIO or IO_MUX gives the pad, while that is on.
    fn output(&self, pad: usize) -> Option<bool> {
        if OUTPUTS >> pad & 1 == 0 || self.is_away(pad) {
            return None;
        }
        let signal = self.sources[pad].map(|signal| self.signals[usize::from(signal)]);
        if !self.is_gpio(pad) {
            return signal;
        }
        let sel = self.out_sel[pad];
        let enabled = self.enable >> pad & 1 != 0;
        let (enabled, level) = match signal {
            _ if sel & OUT_SEL == OUT_SEL_GPIO => (enabled, self.out >> pad & 1 != 0),
            Some(level) => (sel & OEN_SEL == 0 || enabled, level),
            None => return None,
        };
        (enabled ^ (sel & OEN_INV != 0)).then_some(level ^ (sel & OUT_INV != 0))
    }

    fn pulls(&self, pad: usize) -> u32 {
        if OUTPUTS >> pad & 1 == 0 {
            return 0;
        }
        self.rtc_pulls[pad].unwrap_or(self.mux[pad]) & (FUN_PU | FUN_PD)
    }

    /// How many times the pad's strength is halved from the strongest, 0 while it does not drive.
    pub(crate) fn weaker(&self, pad: u8) -> u8 {
        let pad = usize::from(pad);
        if let Some(frozen) = self.held.get(pad) {
            return frozen.weaker;
        }
        if !matches!(self.drives[pad], PadDrive::High | PadDrive::Low) {
            return 0;
        }
        let set = self.rtc_pulls[pad].unwrap_or(self.mux[pad]);
        3 - ((set & FUN_DRV) >> FUN_DRV_SHIFT) as u8
    }

    fn driven(&self, pad: usize) -> PadDrive {
        if let Some(frozen) = self.held.get(pad) {
            return frozen.drive;
        }
        if self.powered.is_some_and(|powered| powered >> pad & 1 == 0) {
            return PadDrive::Off;
        }
        let rtc = self.rtc_has >> pad & 1 != 0;
        let open_drain = !rtc && self.pin[pad] & PAD_DRIVER != 0;
        let output = if rtc {
            self.rtc_output(pad)
        } else {
            self.output(pad)
        };
        match output {
            Some(true) if !open_drain => PadDrive::High,
            Some(false) => PadDrive::Low,
            _ => match self.pulls(pad) {
                0 => PadDrive::Off,
                FUN_PU => PadDrive::PullUp,
                FUN_PD => PadDrive::PullDown,
                _ => PadDrive::PullBoth,
            },
        }
    }

    /// Whether GPIO has the pad with its input on, and whether the RTC has.
    fn listens(&self, pad: usize) -> [bool; 2] {
        if let Some(frozen) = self.held.get(pad) {
            return [frozen.input; 2];
        }
        let gpio = self.mux[pad] & FUN_IE != 0 && self.rtc_has >> pad & 1 == 0;
        [gpio, self.rtc_reads >> pad & 1 != 0]
    }

    /// Whether the pad reads high, with its input on.
    fn input(&self, pad: usize) -> bool {
        self.levels >> pad & 1 != 0 && self.listens(pad)[0]
    }

    /// The RTC's pads that read high, a bit for each of [`RTC_PADS`].
    fn rtc_inputs(&self) -> u32 {
        let high = |rtc: &RtcPad| self.levels >> rtc.pad & 1 != 0 && self.listens(rtc.pad)[1];
        let pads = RTC_PADS.iter().zip(0..);
        pads.fold(0, |bits, (rtc, index)| bits | u32::from(high(rtc)) << index)
    }

    /// Holds and lets go of the pads as the registers now say, and returns those that changed.
    fn follow_holds(&mut self) -> u64 {
        let mut held = 0;
        for rtc in &RTC_PADS {
            let word = self.rtc[Self::rtc_word(rtc.offset).expect("a pad's register")];
            let on = word & rtc.hold != 0 || self.holds.force & rtc.hold_force != 0;
            held |= u64::from(on) << rtc.pad;
        }
        // In a deep sleep the pads with no RTC side are held all together or not at all.
        if self.auto_hold {
            held |= ALL & !RTC_SIDE;
        } else if !self.holds.digital_off && self.powered.is_none() {
            for (bit, &pad) in DIG_HOLDS.iter().enumerate() {
                held |= u64::from(self.dig_pad_hold >> bit & 1) << pad;
            }
            held &= ALL;
        }
        let mut kept = std::mem::replace(&mut self.held, Held::none());
        let changed = kept.hold(held, |pad| Frozen {
            drive: self.drives[pad],
            weaker: self.weaker(pad as u8),
            input: self.listens(pad) != [false; 2],
        });
        self.held = kept;
        changed
    }

    /// Takes the holds RTC_CNTL sets.
    pub(crate) fn hold(&mut self, holds: Holds) {
        self.holds = holds;
        let changed = self.follow_holds();
        self.refresh(changed);
    }

    /// The chip goes into a deep sleep, with all the pads that have no RTC side held or none, and
    /// with power on the RTC's side of the others or not.
    pub(crate) fn sleep(&mut self, auto_hold: bool, rtc_powered: bool) {
        self.auto_hold = auto_hold && !self.holds.digital_off;
        self.powered = Some(if rtc_powered { RTC_SIDE } else { 0 });
        self.follow_holds();
        self.refresh(ALL);
    }

    /// The chip wakes from a deep sleep, which reset GPIO and IO_MUX as it began. A hold bit still
    /// set holds its pad on as the sleep did, or as the reset leaves it.
    pub(crate) fn wake(&mut self) {
        self.auto_hold = false;
        self.powered = None;
        self.refresh(ALL & !self.held.pads());
        let changed = self.follow_holds();
        self.refresh(changed);
    }

    /// Sets the level of a pad's net while GPIO's clock stands, so no edge latches.
    pub(crate) fn set_net_asleep(&mut self, pad: u8, level: bool) {
        let status = self.status;
        self.set_net(pad, level);
        self.status = status;
    }

    /// Whether the pad `RTC_IO_EXT_WAKEUP0_REG` picks reads `high`, with its RTC input on.
    pub(crate) fn wakes_ext0(&self, high: bool) -> bool {
        let index = self.ext_wakeup0 >> 27;
        let pad = RTC_PADS.get(index as usize).map(|rtc| rtc.pad);
        pad.is_some_and(|pad| self.listens(pad)[1] && (self.levels >> pad & 1 != 0) == high)
    }

    /// The pads of `select`, a bit for each of [`RTC_PADS`], that wake the chip as `ext1` does: any
    /// that reads high, or with `high` false all of them once each reads low. A pad whose input is
    /// off reads low.
    pub(crate) fn wakes_ext1(&self, select: u32, high: bool) -> u32 {
        match self.rtc_inputs() & select {
            up if high => up,
            0 => select,
            _ => 0,
        }
    }

    /// Whether a pad stands at the level that `GPIO_PINn` or `RTC_GPIO_PINn` has wake the chip from
    /// a light sleep.
    pub(crate) fn wakes_light_sleep(&self) -> bool {
        let stands = |word: u32, pad: usize, on: bool| {
            let high = on && self.levels >> pad & 1 != 0;
            word & WAKEUP != 0
                && match word >> INT_TYPE_SHIFT & 0x7 {
                    4 => !high,
                    5 => high,
                    _ => false,
                }
        };
        let on = |pad| self.listens(pad) != [false; 2];
        let rtc = RTC_PADS.iter().zip(self.rtc_pin);
        (0..PADS).any(|pad| stands(self.pin[pad], pad, on(pad)))
            || rtc
                .into_iter()
                .any(|(rtc, word)| stands(word, rtc.pad, on(rtc.pad)))
    }

    /// Whether any pad is configured to wake from light sleep.
    pub(crate) fn has_light_sleep_wake(&self) -> bool {
        let mut all = self.pin.iter().chain(&self.rtc_pin);
        all.any(|&w| w & WAKEUP != 0 && matches!(w >> INT_TYPE_SHIFT & 0x7, 4 | 5))
    }

    /// The chip falls asleep at `now` and wakes by the pads of `select`, as `ext1` takes them, and
    /// with `ext0` by its pad, which reads each of them from there on.
    pub(crate) fn watched_asleep(&mut self, now: Tick, ext0: bool, select: u32) {
        let ext0 = if ext0 {
            1 << (self.ext_wakeup0 >> 27)
        } else {
            0
        };
        for (index, rtc) in RTC_PADS.iter().enumerate() {
            let bit = 1 << rtc.pad;
            if (select | ext0) >> index & 1 != 0 && self.unread & bit != 0 {
                self.unread &= !bit;
                self.off_reads[rtc.pad] = Some(now);
            }
        }
    }

    /// Takes what the pads of `changed` now drive and read, and latches their edges.
    fn refresh(&mut self, changed: u64) {
        for pad in pads(changed & ALL) {
            let before = self.input(pad);
            let drive = self.driven(pad);
            if std::mem::replace(&mut self.drives[pad], drive) != drive {
                self.unread &= !(1 << pad);
                if drive == PadDrive::Off {
                    self.unread |= 1 << pad;
                    self.off_reads[pad] = None;
                }
            }
            let level = match (self.nets[pad], drive) {
                (Some(level), _) => level,
                (None, PadDrive::High | PadDrive::PullUp | PadDrive::UsbPullUp) => true,
                (None, PadDrive::PullBoth) => self.levels >> pad & 1 != 0,
                (None, PadDrive::Low | PadDrive::PullDown | PadDrive::Off) => false,
            };
            self.levels = self.levels & !(1 << pad) | u64::from(level) << pad;
            self.latch(pad, before);
        }
    }

    /// Latches the edge from `before` to the pad's input now.
    fn latch(&mut self, pad: usize, before: bool) {
        let now = self.input(pad);
        let edge = match self.pin[pad] >> INT_TYPE_SHIFT & 0x7 {
            1 => !before && now,
            2 => before && !now,
            3 => before != now,
            _ => false,
        };
        self.status |= u64::from(edge) << pad;
    }

    /// The pads of `among` with a latched edge or a level interrupt that stands.
    fn pending(&self, among: u64) -> u64 {
        let holds = |&pad: &usize| match self.pin[pad] >> INT_TYPE_SHIFT & 0x7 {
            4 => !self.input(pad),
            5 => self.input(pad),
            _ => false,
        };
        let held = pads(among & !self.status).filter(holds);
        held.fold(self.status & among, |bits, pad| bits | 1 << pad)
    }

    /// The levels `GPIO_IN` and `GPIO_IN1` read, with those `hidden` has of [`Buses::hidden`].
    ///
    /// [`Buses::hidden`]: super::buses::Buses::hidden
    pub(crate) fn inputs(&self, [hidden, high]: [u64; 2]) -> [u32; 2] {
        let on = pads(self.levels).filter(|&pad| self.input(pad));
        let levels = on.fold(0, |bits, pad| bits | 1 << pad) & !hidden | high;
        [levels as u32, (levels >> 32) as u32]
    }

    /// Latches the strapping pads' levels at the first read of `GPIO_STRAP_REG` after a system
    /// reset, which the ROM makes. The chip latches them as it leaves the reset. GPIO0 low there has
    /// the ROM wait for a download, and GPIO12 high runs the flash's supply at 1.8 V, too low for
    /// the 3.3 V flash of every board the model has. ESP32 datasheet v5.3, section 3.
    pub(crate) fn latch_straps(&mut self) -> Result<u32, Refused> {
        if let Some(strap) = self.strap {
            return Ok(strap);
        }
        let high = |pad: usize| self.levels >> pad & 1 != 0;
        let on = STRAPS.iter().filter(|&&(pad, _)| high(pad));
        let strap = on.fold(0, |word, &(_, bit)| word | bit);
        let bad = [(0, !high(0)), (12, high(12))];
        if let Some((pad, _)) = bad.into_iter().find(|&(_, bad)| bad) {
            return Err(Refused::Strap(pad));
        }
        self.strap = Some(strap);
        Ok(strap)
    }

    /// Whether any off, listening pad in `GPIO_IN` (or with `high` `GPIO_IN1`) is unread.
    pub(crate) fn has_unread(&self, high: bool) -> bool {
        let bank = if high {
            ALL & !0xffff_ffff
        } else {
            0xffff_ffff
        };
        pads(self.unread & bank).any(|pad| self.listens(pad)[0])
    }

    /// The program reads `GPIO_IN` at `now`, or with `high` `GPIO_IN1`, keeping the bits in `kept`.
    pub(crate) fn looked(&mut self, now: Tick, high: bool, kept: u32) {
        let bank = (u64::from(kept) << if high { 32 } else { 0 }) & ALL;
        self.read_off(now, self.unread & bank);
    }

    /// The program gave a pad an interrupt or its input at `now`, which reads the pad from there on.
    pub(crate) fn watched(&mut self, now: Tick) {
        let taken = self.unread & (self.enabled[0] | self.enabled[1]);
        let typed = pads(taken).filter(|&pad| self.pin[pad] >> INT_TYPE_SHIFT & 0x7 != 0);
        let taken = typed.fold(0, |bits, pad| bits | 1 << pad);
        self.read_off(now, taken);
    }

    fn read_off(&mut self, now: Tick, among: u64) {
        for pad in pads(among) {
            if self.listens(pad)[0] {
                self.unread &= !(1 << pad);
                self.off_reads[pad] = Some(now);
            }
        }
    }

    /// The pads currently routed to peripheral output `signal`, one bit per pad.
    pub(crate) fn routed(&self, signal: u8) -> u64 {
        self.routes[usize::from(signal)]
    }

    /// When the program first read `pad` since the pad last stopped driving and pulling.
    pub(crate) fn off_read(&self, pad: u8) -> Option<Tick> {
        self.off_reads[usize::from(pad)]
    }

    /// The register at `offset` in the GPIO block.
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        let [low, high] = [|bits: u64| bits as u32, |bits: u64| (bits >> 32) as u32];
        Some(match offset {
            0x04 => low(self.out),
            0x10 => high(self.out),
            0x20 => low(self.enable),
            0x2c => high(self.enable),
            IN | IN1 => self.inputs([0; 2])[usize::from(offset == IN1)],
            0x44 => low(self.pending(ALL)),
            0x50 => high(self.pending(ALL)),
            0x60 => low(self.pending(self.enabled[1])),
            0x68 => low(self.pending(self.enabled[0])),
            0x74 => high(self.pending(self.enabled[1])),
            0x7c => high(self.pending(self.enabled[0])),
            0x08 | 0x0c | 0x14 | 0x18 | 0x24 | 0x28 | 0x30 | 0x34 => 0,
            0x48 | 0x4c | 0x54 | 0x58 => 0,
            0x88..0x128 => self.pin[(offset - 0x88) as usize / 4],
            0x130..0x530 => self.in_sel[(offset - 0x130) as usize / 4],
            0x530..0x5d0 => self.out_sel[(offset - 0x530) as usize / 4],
            _ => return None,
        })
    }

    /// Writes the register at `offset` in GPIO's block, while the flash is read on `lines` data
    /// lines.
    pub(crate) fn write(
        &mut self,
        offset: u32,
        value: u32,
        lines: u8,
    ) -> Option<Result<(), Refused>> {
        let refused = |what| Some(Err(Refused::Setting(PART, what)));
        /// Applies a store to a word (0), its set (1) or its clear (2) register.
        fn apply(bits: &mut u64, high: bool, how: u32, value: u32) -> u64 {
            let shift = if high { 32 } else { 0 };
            let value = u64::from(value) << shift & ALL;
            let old = *bits;
            *bits = match how {
                0 => old & !(0xffff_ffff << shift) | value,
                1 => old | value,
                _ => old & !value,
            };
            old ^ *bits
        }
        let changed = match offset {
            0x04..=0x0c => apply(&mut self.out, false, (offset - 0x04) / 4, value),
            0x10..=0x18 => apply(&mut self.out, true, (offset - 0x10) / 4, value),
            0x20..=0x28 => apply(&mut self.enable, false, (offset - 0x20) / 4, value),
            0x2c..=0x34 => apply(&mut self.enable, true, (offset - 0x2c) / 4, value),
            0x44..=0x4c => {
                apply(&mut self.status, false, (offset - 0x44) / 4, value);
                0
            }
            0x50..=0x58 => {
                apply(&mut self.status, true, (offset - 0x50) / 4, value);
                0
            }
            0x88..0x128 => {
                let pad = (offset - 0x88) as usize / 4;
                if value & INT_ENA_OTHERS != 0 {
                    return refused("a pin interrupt as an NMI or for the SDIO slave");
                }
                if value >> INT_TYPE_SHIFT & 0x7 > 5 {
                    return refused("a reserved interrupt type");
                }
                self.pin[pad] = value;
                for (enabled, bit) in self.enabled.iter_mut().zip(INT_ENA) {
                    *enabled = *enabled & !(1 << pad) | u64::from(value & bit != 0) << pad;
                }
                1 << pad
            }
            0x130..0x530 => {
                let signal = (offset - 0x130) / 4;
                let pad = (FLASH.iter()).find(|&&(_, at)| at == signal);
                let pad = pad.map(|&(pad, _)| pad);
                let flash = pad.filter(|&pad| self.carries_flash(pad, lines));
                self.in_sel[signal as usize] = value & 0xff;
                if let Some(pad) = flash
                    && !self.carries_flash(pad, lines)
                    && let Err(taken) = Self::taken(pad, lines)
                {
                    return Some(Err(taken));
                }
                0
            }
            0x530..0x5d0 => {
                if PASS_THROUGH.contains(&(value & OUT_SEL)) {
                    return refused("an input passed on to another pin");
                }
                let pad = (offset - 0x530) as usize / 4;
                let flash = self.carries_flash(pad, lines);
                self.out_sel[pad] = value & 0xfff;
                if flash
                    && !self.carries_flash(pad, lines)
                    && let Err(taken) = Self::taken(pad, lines)
                {
                    return Some(Err(taken));
                }
                self.take_source(pad);
                1 << pad
            }
            _ => return None,
        };
        self.refresh(changed);
        Some(Ok(()))
    }

    fn mux_pad(offset: u32) -> Option<usize> {
        let at = (offset.checked_sub(4)? / 4) as usize;
        let pad = usize::from(*MUX_ORDER.get(at)?);
        (ABSENT >> pad & 1 == 0).then_some(pad)
    }

    pub(crate) fn read_mux(&self, offset: u32) -> Option<u32> {
        if offset == PIN_CTRL {
            return Some(self.pin_ctrl);
        }
        Some(self.mux[Self::mux_pad(offset)?])
    }

    /// As [`Pins::write`], in IO_MUX's block.
    pub(crate) fn write_mux(
        &mut self,
        offset: u32,
        value: u32,
        lines: u8,
    ) -> Option<Result<(), Refused>> {
        if offset == PIN_CTRL {
            // The clock each clock output carries, and [`CLOCK_FUNCTION_1`] refuses those.
            self.pin_ctrl = value;
            return Some(Ok(()));
        }
        let pad = Self::mux_pad(offset)?;
        if value >> MCU_SEL_SHIFT & 0x7 == 1 && CLOCK_FUNCTION_1 >> pad & 1 != 0 {
            let what = "a clock output on a pin";
            return Some(Err(Refused::Setting("the pin functions (IO_MUX)", what)));
        }
        let before = self.input(pad);
        let flash = self.carries_flash(pad, lines);
        self.mux[pad] = value;
        if flash
            && !self.carries_flash(pad, lines)
            && let Err(taken) = Self::taken(pad, lines)
        {
            return Some(Err(taken));
        }
        self.take_source(pad);
        self.latch(pad, before);
        self.refresh(1 << pad);
        Some(Ok(()))
    }

    fn rtc_word(offset: u32) -> Option<usize> {
        let word = (offset.checked_sub(RTC_PADS_AT)? / 4) as usize;
        (word < RTC_WORDS.len() && word != 5).then_some(word)
    }

    /// The register at `offset` in the RTC_IO block.
    pub(crate) fn read_rtc(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            0x00 => self.rtc_out << RTC_BITS_SHIFT,
            0x0c => self.rtc_enable << RTC_BITS_SHIFT,
            0x04 | 0x08 | 0x10 | 0x14 => 0,
            0x24 => self.rtc_inputs() << RTC_BITS_SHIFT,
            _ if RTC_PINS.contains(&offset) => self.rtc_pin[(offset - RTC_PINS.start) as usize / 4],
            DIG_PAD_HOLD => self.dig_pad_hold,
            // `RTC_IO_HALL_SENS_REG`, where a store only takes the value it holds.
            0x78 => 0,
            EXT_WAKEUP0 => self.ext_wakeup0,
            _ => self.rtc[Self::rtc_word(offset)?],
        })
    }

    /// Whether a store of `value` at `offset` in the RTC_IO block may give a pad to the RTC or to
    /// GPIO, or hold one or let it go.
    pub(crate) fn turns_rtc(&self, offset: u32, value: u32) -> bool {
        if offset == DIG_PAD_HOLD {
            return value != self.dig_pad_hold;
        }
        let Some(word) = Self::rtc_word(offset) else {
            return false;
        };
        let pads = RTC_PADS.iter().filter(|pad| pad.offset == offset);
        let bits = pads.fold(0, |bits, pad| bits | pad.mux_sel | pad.hold);
        (self.rtc[word] ^ value) & bits != 0
    }

    pub(crate) fn write_rtc(&mut self, offset: u32, value: u32) -> Option<Result<(), Refused>> {
        let refused = |what| Some(Err(Refused::Setting(RTC_PART, what)));
        let bits = value >> RTC_BITS_SHIFT;
        match offset {
            0x00 => self.rtc_out = bits,
            0x04 => self.rtc_out |= bits,
            0x08 => self.rtc_out &= !bits,
            0x0c => self.rtc_enable = bits,
            0x10 => self.rtc_enable |= bits,
            0x14 => self.rtc_enable &= !bits,
            _ if RTC_PINS.contains(&offset) => {
                self.rtc_pin[(offset - RTC_PINS.start) as usize / 4] = value;
            }
            DIG_PAD_HOLD => {
                self.dig_pad_hold = value;
                let changed = self.follow_holds();
                self.refresh(changed);
                return Some(Ok(()));
            }
            0x78 if value == 0 => return Some(Ok(())),
            0x78 => return refused("the Hall sensor"),
            EXT_WAKEUP0 => {
                self.ext_wakeup0 = value;
                return Some(Ok(()));
            }
            _ => return self.write_rtc_pads(offset, value),
        }
        self.refresh(RTC_SIDE);
        Some(Ok(()))
    }

    /// A store to the register at `offset`, which has pads of [`RTC_PADS`].
    fn write_rtc_pads(&mut self, offset: u32, value: u32) -> Option<Result<(), Refused>> {
        let refused = |what| Some(Err(Refused::Setting(RTC_PART, what)));
        let word = Self::rtc_word(offset)?;
        for pad in RTC_PADS.iter().filter(|pad| pad.offset == offset) {
            if value & pad.analog.0 != 0 {
                return refused(pad.analog.1);
            }
            if value & pad.mux_sel != 0 && value & pad.function != 0 {
                return refused("a pin given to the ULP's I2C or another RTC function");
            }
            if value & pad.sleeps != 0 {
                return refused("a pin's own settings for a sleep");
            }
        }
        self.rtc[word] = value;
        let here = self.take_rtc_pads(word);
        self.refresh(here);
        // A hold that starts here keeps what the rest of the store set.
        let changed = self.follow_holds();
        self.refresh(changed);
        Some(Ok(()))
    }

    /// Takes the pulls and strengths RTC_IO's word `word` sets, which pads the RTC has and which of
    /// them it reads, and returns the word's pads.
    fn take_rtc_pads(&mut self, word: usize) -> u64 {
        let offset = RTC_PADS_AT + 4 * word as u32;
        let mut bits = 0;
        for pad in RTC_PADS.iter().filter(|pad| pad.offset == offset) {
            let on = |bit, pull| if self.rtc[word] & bit != 0 { pull } else { 0 };
            let strength = (self.rtc[word] >> pad.strength & 0x3) << FUN_DRV_SHIFT;
            let pulls = on(pad.pull_up, FUN_PU) | on(pad.pull_down, FUN_PD);
            self.rtc_pulls[pad.pad] = Some(pulls | strength);
            let bit = 1 << pad.pad;
            let given = u64::from(self.rtc[word] & pad.mux_sel != 0) << pad.pad;
            let input = u64::from(self.rtc[word] & pad.input != 0) << pad.pad;
            self.rtc_has = self.rtc_has & !bit | given;
            self.rtc_reads = self.rtc_reads & !bit | given & input;
            bits |= bit;
        }
        bits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mux(pad: u8) -> u32 {
        4 + 4 * MUX_ORDER.iter().position(|&at| at == pad).unwrap() as u32
    }

    fn write(pins: &mut Pins, offset: u32, value: u32) {
        pins.write(offset, value, 4).unwrap().unwrap();
    }

    #[test]
    fn the_pads_start_as_the_datasheet_lists_them() {
        let pins = Pins::new();
        let on = |wanted| {
            let drives = pins.drives.iter().enumerate();
            let on = drives.filter(|&(_, &drive)| drive == wanted);
            on.map(|(pad, _)| pad).collect::<Vec<_>>()
        };
        assert_eq!(on(PadDrive::PullDown), [2, 4, 12, 13]);
        assert_eq!(on(PadDrive::PullUp), [0, 3, 5, 6, 7, 8, 9, 10, 11, 14, 15]);
        assert_eq!(on(PadDrive::High), [1], "U0TXD idles high");
        assert_eq!(pins.read(0x44), Some(0));
        assert_eq!(MUX_ORDER[(0x90 / 4) - 1], 24);
        assert_eq!(MUX_ORDER[(0x44 / 4) - 1], 0);
        assert!(pins.read_mux(0x90).is_none(), "no GPIO24");
    }

    #[test]
    fn a_pin_drives_its_out_bit_once_enabled() {
        let mut pins = Pins::new();
        pins.write_mux(mux(2), 2 << MCU_SEL_SHIFT | FUN_IE, 4);
        write(&mut pins, 0x08, 1 << 2);
        assert_eq!(pins.drive(2), PadDrive::PullDown);
        write(&mut pins, 0x24, 1 << 2);
        assert_eq!(pins.drive(2), PadDrive::High);
        assert_eq!(pins.read(0x3c).unwrap() >> 2 & 1, 1, "it reads itself");
        write(&mut pins, 0x88 + 8, PAD_DRIVER);
        assert_eq!(pins.drive(2), PadDrive::PullDown, "open drain");
        write(&mut pins, 0x530 + 8, OUT_SEL_GPIO | OUT_INV);
        assert_eq!(pins.drive(2), PadDrive::Low);
        write(&mut pins, 0x30, 1 << 1);
        pins.write_mux(mux(33), 2 << MCU_SEL_SHIFT, 4);
        assert_eq!(pins.drive(33), PadDrive::Low, "the high word");
        write(&mut pins, 0x30, 1 << 2);
        assert_eq!(pins.drive(34), PadDrive::Off, "an input only pad");
    }

    #[test]
    fn a_pads_strength_comes_from_the_side_that_has_its_pulls() {
        let mut pins = Pins::new();
        assert_eq!(pins.weaker(18), 0, "it does not drive");
        for pad in [18, 4, 25, 32, 33] {
            pins.write_mux(mux(pad), 2 << MCU_SEL_SHIFT | FUN_DRV_RESET, 4);
            let enable = if pad < 32 { 0x24 } else { 0x30 };
            write(&mut pins, enable, 1 << (pad % 32));
            assert_eq!(pins.weaker(pad), 1, "GPIO{pad} at reset");
            pins.write_mux(mux(pad), 2 << MCU_SEL_SHIFT | 3 << FUN_DRV_SHIFT, 4);
            assert_eq!(pins.weaker(pad), u8::from(pad != 18), "GPIO{pad}");
        }
        let pads = [
            (0x94, 29, 4),
            (0x84, 30, 25),
            (0x8c, 25, 32),
            (0x8c, 30, 33),
        ];
        for (offset, shift, pad) in pads {
            let kept = pins.read_rtc(offset).unwrap() & !(0x3 << shift);
            for strength in 0..4 {
                let store = pins.write_rtc(offset, kept | strength << shift);
                assert_eq!(store, Some(Ok(())));
                assert_eq!(pins.weaker(pad), 3 - strength as u8, "GPIO{pad}");
            }
        }
    }

    #[test]
    fn a_uart_reaches_a_pad_through_the_matrix_or_io_mux() {
        let mut pins = Pins::new();
        pins.write_mux(mux(27), 2 << MCU_SEL_SHIFT, 4);
        write(&mut pins, 0x530 + 4 * 27, 17);
        assert_eq!([pins.route(17), pins.route(14)], [1 << 27, 1 << 1]);
        pins.set_signal(17, false);
        assert_eq!(pins.drive(27), PadDrive::Low);
        pins.set_signal(14, false);
        assert_eq!(pins.drive(1), PadDrive::Low);

        assert!(pins.rxd(1), "function 4 of GPIO9 is not picked");
        assert!(pins.rxd(0), "GPIO3's pull-up");
        pins.set_net(3, false);
        assert!(!pins.rxd(0));
        write(&mut pins, 0x130 + 4 * 14, SIG_IN_SEL | 26);
        assert!(!pins.rxd(0), "GPIO26 has its input off");
        write(&mut pins, 0x130 + 4 * 14, SIG_IN_SEL | IN_HIGH);
        assert!(pins.rxd(0));
    }

    #[test]
    fn a_falling_edge_interrupts_the_cpu_that_asked() {
        let mut pins = Pins::new();
        pins.write_mux(mux(4), 2 << MCU_SEL_SHIFT | FUN_IE, 4);
        pins.write_rtc(0x94, 1 << 27).unwrap().unwrap();
        assert_eq!(pins.drive(4), PadDrive::PullUp);
        write(&mut pins, 0x88 + 16, INT_ENA[1] | 2 << INT_TYPE_SHIFT);
        assert_eq!(pins.lines(), [false; 2]);
        pins.set_net(4, false);
        assert_eq!(pins.lines(), [false, true]);
        assert_eq!(pins.read(0x60), Some(1 << 4));
        write(&mut pins, 0x4c, 1 << 4);
        assert_eq!(pins.lines(), [false; 2]);
        write(&mut pins, 0x88 + 16, INT_ENA[0] | 4 << INT_TYPE_SHIFT);
        write(&mut pins, 0x4c, 1 << 4);
        assert_eq!(pins.lines(), [true, false], "a level stands");
        pins.set_net(4, true);
        assert_eq!(pins.lines(), [false; 2]);
    }

    #[test]
    fn a_pad_the_flash_uses_stays_the_flashs() {
        // As IDF's bootloader leaves them: the clock on IO_MUX and the others on the matrix.
        let mut booted = Pins::new();
        let gpio = 2 << MCU_SEL_SHIFT | FUN_IE;
        booted.write_mux(mux(6), 1 << MCU_SEL_SHIFT | FUN_IE, 4);
        for (pad, signal) in &FLASH[1..] {
            let at = mux(*pad as u8);
            booted.write_mux(at, 1 << MCU_SEL_SHIFT | FUN_IE, 4);
            write(&mut booted, 0x530 + 4 * *pad as u32, *signal);
            write(&mut booted, 0x130 + 4 * signal, SIG_IN_SEL | *pad as u32);
            booted.write_mux(at, gpio, 4).unwrap().unwrap();
        }
        for lines in [1, 2, 4] {
            for (pad, signal) in FLASH {
                let (at, out_sel) = (mux(pad as u8), 0x530 + 4 * pad as u32);
                // HD is the flash's HOLD on fewer than four lines, and WP does nothing to a read.
                let taken = Some(match pad {
                    9 if lines < 4 => Err(Refused::FlashHold(9)),
                    10 if lines < 4 => Ok(()),
                    _ => Err(Refused::FlashPin(pad as u8)),
                });
                // The same setting again, a pull, a drive strength, an output bit and an enable.
                let mut pins = booted.clone();
                let kept = pins.read_mux(at).unwrap();
                for value in [kept, kept | FUN_PU, kept | 3 << 10] {
                    assert_eq!(pins.write_mux(at, value, lines), Some(Ok(())));
                }
                for offset in [0x08, 0x24] {
                    assert_eq!(pins.write(offset, 1 << pad, lines), Some(Ok(())));
                }
                if pad == 6 {
                    assert_eq!(pins.write(out_sel, OUT_SEL_GPIO, lines), Some(Ok(())));
                    assert_eq!(pins.write_mux(at, gpio, lines), taken);
                    continue;
                }
                assert_eq!(pins.write(out_sel, signal, lines), Some(Ok(())));
                for value in [OUT_SEL_GPIO, signal | OEN_SEL, signal | OUT_INV] {
                    assert_eq!(pins.clone().write(out_sel, value, lines), taken);
                }
                let read = match lines {
                    1 => pad == 7,
                    2 => pad == 7 || pad == 8,
                    _ => pad != 11,
                };
                let lost = if read { taken } else { Some(Ok(())) };
                let in_sel = 0x130 + 4 * signal;
                let same = pins.write(in_sel, SIG_IN_SEL | pad as u32, lines);
                assert_eq!(same, Some(Ok(())));
                for value in [SIG_IN_SEL | 4, SIG_IN_SEL | IN_HIGH] {
                    assert_eq!(pins.clone().write(in_sel, value, lines), lost);
                }
                let reset = pins.clone().write(in_sel, 0x30, lines);
                assert_eq!(reset, Some(Ok(())), "as esp_restart does");
                assert_eq!(pins.write_mux(at, kept & !FUN_IE, lines), lost);
            }
        }
        let told = Refused::FlashPin(6).to_string();
        assert!(told.contains("GPIO6") && told.contains("flash"), "{told}");
        let told = Refused::FlashHold(9).to_string();
        assert!(told.contains("GPIO9") && told.contains("HOLD"), "{told}");
        let mut pins = Pins::new();
        assert_eq!(pins.write_mux(mux(7), gpio, 4), Some(Ok(())), "not yet its");
        // A pad that is free of the flash is a pin as any other.
        let mut pins = booted;
        pins.write(0x530 + 40, OUT_SEL_GPIO, 2).unwrap().unwrap();
        pins.write(0x08, 1 << 10, 2).unwrap().unwrap();
        pins.write(0x24, 1 << 10, 2).unwrap().unwrap();
        assert_eq!(pins.output(10), Some(true));
    }

    /// GPIO4 given to the RTC, whose channel 10 it is: bit 24 of the RTC's registers.
    #[test]
    fn the_rtc_drives_and_reads_a_pad_given_to_it() {
        let rtc = |pins: &mut Pins, offset, value| {
            pins.write_rtc(offset, value).unwrap().unwrap();
        };
        let mut pins = Pins::new();
        pins.write_mux(mux(4), 2 << MCU_SEL_SHIFT | FUN_IE, 4);
        write(&mut pins, 0x24, 1 << 4);
        assert_eq!(pins.drive(4), PadDrive::Low);
        assert!(pins.turns_rtc(0x94, 1 << 19), "MUX_SEL");
        rtc(&mut pins, 0x94, 1 << 19 | 1 << 13);
        assert_eq!(pins.drive(4), PadDrive::Off, "the RTC has its output off");
        rtc(&mut pins, 0x10, 1 << 24);
        rtc(&mut pins, 0x04, 1 << 24);
        assert_eq!(pins.drive(4), PadDrive::High);
        assert_eq!(pins.read_rtc(0x24), Some(1 << 24));
        assert_eq!(pins.read(0x3c).unwrap() >> 4 & 1, 0, "GPIO reads nothing");
        rtc(&mut pins, 0x28 + 40, PAD_DRIVER);
        assert_eq!(pins.drive(4), PadDrive::Off, "open drain");
        rtc(&mut pins, 0x94, 0);
        assert_eq!(pins.drive(4), PadDrive::Low, "GPIO has it again");
    }

    #[test]
    fn a_hold_keeps_a_pad_until_it_ends() {
        let mut pins = Pins::new();
        for (pad, high) in [(18, 1 << 18), (19, 1 << 19), (4, 1 << 4)] {
            pins.write_mux(mux(pad), 2 << MCU_SEL_SHIFT | FUN_IE, 4);
            write(&mut pins, 0x24, high);
            write(&mut pins, 0x08, high);
        }
        let holds = |force, digital_off| Holds { force, digital_off };
        pins.write_rtc(DIG_PAD_HOLD, 1 << 11);
        write(&mut pins, 0x0c, 1 << 18);
        assert_eq!(
            pins.drive(18),
            PadDrive::Low,
            "RTC_CNTL lets no digital pad be held"
        );
        write(&mut pins, 0x08, 1 << 18);
        // GPIO4 by its bit of `RTC_CNTL_HOLD_FORCE_REG`.
        pins.hold(holds(1 << 8, false));
        write(&mut pins, 0x0c, 1 << 18 | 1 << 4);
        assert_eq!([18, 4].map(|pad| pins.drive(pad)), [PadDrive::High; 2]);
        pins.reset(false);
        assert_eq!([18, 4].map(|pad| pins.drive(pad)), [PadDrive::High; 2]);
        pins.hold(holds(0, false));
        assert_eq!(pins.drive(4), PadDrive::PullDown, "as the reset left it");
        pins.reset(true);
        assert_eq!(pins.drive(18), PadDrive::Off, "power-on ends all of them");
    }

    #[test]
    fn a_held_pad_reads_its_net_if_its_input_was_on() {
        for (input, reads) in [(FUN_IE, 1 << 4), (0, 0)] {
            let mut pins = Pins::new();
            pins.write_mux(mux(4), 2 << MCU_SEL_SHIFT | input, 4);
            pins.hold(Holds {
                force: 1 << 8,
                digital_off: false,
            });
            pins.write_mux(mux(4), 2 << MCU_SEL_SHIFT | FUN_IE ^ input, 4);
            pins.set_net(4, true);
            assert_eq!(pins.inputs([0; 2])[0] & 1 << 4, reads);
            // GPIO4 is RTC_GPIO10, which `ext0` watches.
            pins.write_rtc(EXT_WAKEUP0, 10 << 27).unwrap().unwrap();
            assert_eq!(pins.wakes_ext0(true), input != 0);
        }
    }

    #[test]
    fn a_deep_sleep_lets_go_of_the_pads_with_no_power_and_no_hold() {
        let up = || {
            let mut pins = Pins::new();
            for pad in [18, 19, 4] {
                pins.write_mux(mux(pad), 2 << MCU_SEL_SHIFT, 4);
                write(&mut pins, 0x24, 1 << pad);
                write(&mut pins, 0x08, 1 << pad);
            }
            pins.write_rtc(0x94, 1 << 27).unwrap().unwrap();
            pins.write_rtc(DIG_PAD_HOLD, 1 << 11);
            pins.hold(Holds {
                force: 0,
                digital_off: false,
            });
            pins
        };
        let drives = |pins: &Pins| [18, 19, 4].map(|pad| pins.drive(pad));
        let (high, off, pulled) = (PadDrive::High, PadDrive::Off, PadDrive::PullUp);
        let mut pins = up();
        pins.sleep(false, true);
        assert_eq!(drives(&pins), [off, off, pulled]);
        let mut pins = up();
        pins.sleep(true, false);
        assert_eq!(drives(&pins), [high, high, off]);
        pins.reset(false);
        assert_eq!(drives(&pins), [high, high, off]);
        pins.wake();
        assert_eq!(
            drives(&pins),
            [high, off, pulled],
            "GPIO18 has a hold of its own"
        );
    }

    #[test]
    fn a_pad_wakes_the_chip_by_the_level_asked_for() {
        let mut pins = Pins::new();
        for pad in [4, 0] {
            let rtc = if pad == 4 { 0x94 } else { 0x98 };
            pins.write_rtc(rtc, 1 << 19 | 1 << 13).unwrap().unwrap();
            pins.set_net(pad, false);
        }
        let both = 1 << 10 | 1 << 11;
        pins.write_rtc(EXT_WAKEUP0, 10 << 27);
        assert!(pins.wakes_ext0(false) && !pins.wakes_ext0(true));
        assert_eq!(
            [true, false].map(|high| pins.wakes_ext1(both, high)),
            [0, both]
        );
        pins.set_net(4, true);
        assert!(pins.wakes_ext0(true) && !pins.wakes_ext0(false));
        assert_eq!(
            [true, false].map(|high| pins.wakes_ext1(both, high)),
            [1 << 10, 0]
        );

        assert!(!pins.wakes_light_sleep());
        pins.write_mux(mux(18), 2 << MCU_SEL_SHIFT | FUN_IE, 4);
        write(&mut pins, 0x88 + 4 * 18, WAKEUP | 5 << INT_TYPE_SHIFT);
        assert!(!pins.wakes_light_sleep());
        pins.set_net(18, true);
        assert!(pins.wakes_light_sleep());
    }

    #[test]
    fn what_the_pads_do_not_do_is_refused_by_name() {
        let mut pins = Pins::new();
        let refusal = |told: Option<Result<(), Refused>>| told.unwrap().unwrap_err().to_string();
        assert!(refusal(pins.write_rtc(0x84, 1 << 18)).contains("the DAC"));
        assert!(refusal(pins.write_rtc(0x94, 1 << 20)).contains("a touch pad"));
        assert!(refusal(pins.write_rtc(0x94, 1 << 19 | 1 << 17)).contains("RTC function"));
        assert!(refusal(pins.write_rtc(0x80, 1 << 25)).contains("for a sleep"));
        assert_eq!(pins.write_rtc(0x80, 1 << 23), Some(Ok(())), "a plain input");
        assert!(refusal(pins.write_rtc(0x78, 1 << 31)).contains("the Hall sensor"));
        assert!(refusal(pins.write_mux(mux(0), 1 << 12, 4)).contains("clock output"));
        assert!(pins.write_rtc(0x90, 0).is_none());
        assert!(pins.write(0x00, 0, 4).is_none());
    }
}
