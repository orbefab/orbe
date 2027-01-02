//! GPIO, IO_MUX and the GPIO matrix: which level each pad drives, what `GPIO_IN` reads, the
//! level an input signal reads, and the pads' interrupts.
//!
//! A pad drives from the matrix when its IO_MUX function is the GPIO one: function 1 on every
//! pad, or function 0 on a pad whose function 0 is its GPIO. The matrix's signal 256 is the
//! pad's own `GPIO_OUT` bit, with `GPIO_ENABLE` as its output enable. A peripheral signal the
//! SoC gives a level, as SPI2 does its idle levels, RMT does signal 81, and the UARTs do signals
//! 12, 15 and 18, drives that level, enabled by the peripheral
//! unless `OEN_SEL` hands the enable to `GPIO_ENABLE`. Some functions bypass the matrix.
//! GPIO43 in function 0 drives UART0 TXD, signal 12, and GPIO17 in function 2 drives UART1 TXD,
//! signal 15. SPI2's CS0, clock and four data lines each have two pads, as [`Gpio::direct`]
//! lists. The peripheral enables the pad. UART2 and SPI3 have no such pin. A pad routed to a signal
//! with no level, or to another IO_MUX function, drives nothing. A pad whose `GPIO_PINn` sets
//! `PAD_DRIVER` is open drain, and drives nothing for a high level. A pad that does not drive
//! pulls up when `FUN_WPU` is set, pulls down when `FUN_WPD` is set, and pulls both ways when
//! both are, through both resistors to their rails.
//!
//! With `SIG_IN_SEL` clear, UART0 RXD reads GPIO44 in function 0 and UART1 RXD reads GPIO18 in
//! function 2, each while `FUN_IE` is set. A clear input enable, or any other function, leaves
//! the signal unread, which a UART takes as the idle mark. `SIG_IN_SEL` set reads the matrix.
//!
//! Each change that can move a level senses the pads, and latches each edge its pad's
//! `INT_TYPE` names into `GPIO_STATUS`. A level type is pending while its level holds.
//!
//! GPIO has no say in a pad that a hold keeps or that the RTC has, nor in any pad in a deep sleep,
//! as [`super::rtc_io`] says.

use super::Tick;
use super::rtc_io::{RTC_SIDE, RtcIo};
use crate::holds::{Frozen, Held};

/// Pads GPIO0 to GPIO48. GPIO22 to GPIO25 have no pad, and their bits do nothing.
pub(crate) const PADS: usize = 49;

/// The bits of the 54 the registers hold.
const BITS: u64 = (1 << 54) - 1;

/// The output signals of the matrix, 0 to 255. 256 is the pad's own `GPIO_OUT` bit.
const SIGNALS: usize = 256;

/// `FUNCn_OUT_SEL_CFG`'s value for the pad's own `GPIO_OUT` bit.
const SIG_GPIO_OUT: u32 = 0x100;
const OUT_SEL: u32 = 0x1ff;
const OUT_INV_SEL: u32 = 1 << 9;
const OEN_SEL: u32 = 1 << 10;
const OEN_INV_SEL: u32 = 1 << 11;

/// `FUNCn_IN_SEL_CFG`'s fields, and the two `IN_SEL` values that read a constant.
const IN_SEL: u32 = 0x3f;
const IN_INV_SEL: u32 = 1 << 6;
const SIG_IN_SEL: u32 = 1 << 7;
const IN_HIGH: u32 = 0x38;
const IN_LOW: u32 = 0x3c;

/// `GPIO_PINn`'s fields.
const PAD_DRIVER: u32 = 1 << 2;
const INT_TYPE_SHIFT: u32 = 7;
const WAKEUP_ENABLE: u32 = 1 << 10;
const INT_ENA_SHIFT: u32 = 13;
const PIN_BITS: u32 = (1 << 18) - 1;
/// `SYNC2_BYPASS`, `SYNC1_BYPASS` and `CONFIG`, kept and not run. The model reads a pad's level
/// at the tick it changes, through no synchronizer.
pub(crate) const PIN_UNRUN: u32 = 0x3 | 0x3 << 3 | 0x3 << 11;

const MCU_OE: u32 = 1 << 0;
const SLP_SEL: u32 = 1 << 1;
const MCU_WPD: u32 = 1 << 2;
const MCU_WPU: u32 = 1 << 3;
const MCU_IE: u32 = 1 << 4;
const FUN_WPD: u32 = 1 << 7;
const FUN_WPU: u32 = 1 << 8;
pub(crate) const FUN_IE: u32 = 1 << 9;
const MCU_SEL_SHIFT: u32 = 12;
pub(crate) const MCU_SEL: u32 = 0x7 << MCU_SEL_SHIFT;
pub(crate) const FUNCTION_4: u32 = 4 << MCU_SEL_SHIFT;
/// `FUN_DRV` 2, no pull, input off and function 0, as every pad but GPIO0 reads at power-on
/// here. The datasheet's power-on pulls and input enables on the other pads are not modeled.
const IO_MUX_RESET: u32 = 0x800;
/// GPIO0's word at power-on: [`IO_MUX_RESET`] with its weak pull-up and its input on. ESP32-S3
/// Series Datasheet v2.2, Table 2-1 (p. 16): GPIO0's Pin Settings are "WPU, IE" at reset and
/// after reset (note 6: WPU, internal weak pull-up resistor enabled; IE, input enabled). Table
/// 3-1 (p. 32): GPIO0, the boot-mode strapping pin, defaults to a weak pull-up, bit value 1.
const IO_MUX_RESET_GPIO0: u32 = IO_MUX_RESET | FUN_WPU | FUN_IE;

/// `FSPIQ`, SPI2's D1 and its MISO.
const FSPIQ: u16 = 102;

/// The pads whose IO_MUX function 0 is their GPIO, from IDF's `io_mux_reg.h`: 0 to 21, 33 to
/// 38, 45 and 46. Function 0 of the others is flash SPI, JTAG, UART0 or the SPI clock pair.
const GPIO_FUNCTION_0: u64 = 0x3fffff | (0x3f << 33) | (0x3 << 45);

/// What a pad does to its net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadDrive {
    High,
    Low,
    PullUp,
    /// The USB PHY's Full-Speed D+ pull-up on GPIO20 while `USB_PAD_ENABLE` and `DP_PULLUP` own
    /// the pad.
    UsbPullUp,
    PullDown,
    /// Both pulls, each to its rail.
    PullBoth,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Gpio {
    out: u64,
    enable: u64,
    out_sel: [u32; 54],
    in_sel: [u32; 256],
    io_mux: [u32; PADS],
    /// The level each pad with a net reads, `None` for one with no net.
    pads: [Option<bool>; PADS],
    /// The level of each peripheral output signal the SoC drives, `None` for one it does not.
    signals: [Option<bool>; SIGNALS],
    /// `GPIO_PIN0` to `GPIO_PIN48`, as stored.
    pin: [u32; PADS],
    /// The pads whose `GPIO_PINn` sets `INT_ENA` bit 0.
    enabled: u64,
    /// `GPIO_STATUS` and `GPIO_STATUS1` as one word, the latched edges.
    status: u64,
    /// `GPIO_IN` and `GPIO_IN1` as one word, as the last change left them.
    levels: u64,
    /// Whether a pad with a net may pull down. A part that names no pull-down resistor clears
    /// it, and a store that sets `FUN_WPD` on such a pad ends the run.
    pull_down: bool,
    /// Whether `USB_SERIAL_JTAG_USB_PAD_ENABLE` claims GPIO19 (D-) and GPIO20 (D+) for the USB
    /// PHY, disconnecting GPIO matrix outputs on those two pads.
    usb_pad_enable: bool,
    /// Whether the USB PHY's Full-Speed D+ pull-up is asserted on GPIO20 (when `usb_pad_enable`
    /// is also set).
    usb_dp_pullup: bool,
    /// Whether SPI2 drives `FSPIQ` on a pad whose IO_MUX function is that signal. It is its input
    /// on a bus with a MISO, which the pad must leave to the target.
    fspiq_out: bool,
    /// The RTC side of the pads and the words that hold them, and the pads those hold.
    rtc: RtcIo,
    held: Held<PADS>,
    /// Current sleep state of the pads.
    asleep: SleepState,
    /// Deferred edge sense after a light-sleep wake that moved a netted pad's drive, so the first
    /// post-wake look sees the restored circuit levels together.
    wake_sense_pending: bool,
    /// The pads GPIO has no say in.
    away: u64,
    /// Bitmask of netted pads (`pads[pad].is_some()`).
    netted_mask: u64,
    /// Bitmask of netted pads currently at [`PadDrive::Off`].
    prev_off: u64,
    /// First tick a netted pad was read (via `GPIO_IN`/`GPIO_IN1` or an enabled GPIO interrupt)
    /// while at [`PadDrive::Off`] with `FUN_IE` set, since its drive last turned off.
    off_reads: [Option<Tick>; PADS],
    /// What the parts on its pads take whole.
    pub(crate) whole: Whole,
}

/// The outputs of a chip whose lines take what SPI and RMT send whole, one bit each. What goes to
/// any other goes by its edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Whole {
    /// As the CS, the clock, the data or the MISO of an SPI transfer.
    pub cs: u64,
    pub clock: u64,
    pub data: u64,
    pub miso: u64,
    /// As RMT's pulses.
    pub pulses: u64,
    /// The clocks of parts that read no edges, which get each transfer whole whatever else is on
    /// its lines.
    pub only: u64,
}

impl Default for Whole {
    fn default() -> Whole {
        let all = u64::MAX;
        Whole {
            cs: all,
            clock: all,
            data: all,
            miso: all,
            pulses: all,
            only: 0,
        }
    }
}

/// How a sleep affects pad settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SleepState {
    Awake,
    Light,
    /// Deep sleep, carrying whether the RTC's side of the pads keeps its power.
    Deep(bool),
}

/// `GPIO_PINn`'s `INT_TYPE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger {
    Off,
    Rise,
    Fall,
    Any,
    Low,
    High,
}

impl Trigger {
    /// The type `GPIO_PINn` word `pin` names, `None` for the reserved 6 and 7.
    fn of(pin: u32) -> Option<Trigger> {
        Some(match pin >> INT_TYPE_SHIFT & 0x7 {
            0 => Trigger::Off,
            1 => Trigger::Rise,
            2 => Trigger::Fall,
            3 => Trigger::Any,
            4 => Trigger::Low,
            5 => Trigger::High,
            _ => return None,
        })
    }
}

/// A GPIO block register the model keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reg {
    Out(Word),
    Enable(Word),
    /// `GPIO_STRAP_REG` (`0x38`), read-only boot strapping pins.
    Strap,
    In(usize),
    /// `GPIO_STATUS` and `GPIO_STATUS1`, and their `W1TC` words.
    Status(Word),
    /// `GPIO_PCPU_INT` and `GPIO_PCPU_INT1`, which both cores read.
    Pending(usize),
    Pin(usize),
    OutSel(usize),
    InSel(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Word {
    Set(usize),
    W1ts(usize),
    W1tc(usize),
}

impl Gpio {
    /// The pads listed in `netted` have nets, and read low until the first input.
    pub(crate) fn new(netted: &[u8]) -> Gpio {
        let mut pads = [None; PADS];
        let mut netted_mask = 0u64;
        for &gpio in netted {
            let pad = usize::from(gpio);
            pads[pad] = Some(false);
            netted_mask |= 1u64 << pad;
        }
        let mut io_mux = [IO_MUX_RESET; PADS];
        io_mux[0] = IO_MUX_RESET_GPIO0;
        // HD, WP, Q and D, which the flash's data came in on before the app started.
        for pad in [27, 28, 31, 32] {
            io_mux[pad] |= FUN_IE;
        }
        let mut gpio = Gpio {
            out: 0,
            enable: 0,
            out_sel: [SIG_GPIO_OUT; 54],
            in_sel: [0; 256],
            io_mux,
            pads,
            signals: [None; SIGNALS],
            pin: [0; PADS],
            enabled: 0,
            status: 0,
            levels: 0,
            pull_down: true,
            usb_pad_enable: true,
            usb_dp_pullup: true,
            fspiq_out: false,
            rtc: RtcIo::new(),
            held: Held::none(),
            asleep: SleepState::Awake,
            wake_sense_pending: false,
            away: 0,
            netted_mask,
            prev_off: 0,
            off_reads: [None; PADS],
            whole: Whole::default(),
        };
        gpio.levels = gpio.sample();
        gpio.prev_off = gpio.off_mask();
        gpio
    }

    /// The part names no pull-down resistor, so a store that sets `FUN_WPD` on a pad with a net
    /// ends the run. A pad with no net keeps the bit, since it is never stamped.
    pub(crate) fn omit_pull_down(&mut self) {
        self.pull_down = false;
    }

    /// A reset of the digital core at `now`, which leaves the RTC side, the holds and the nets'
    /// levels.
    pub(crate) fn reset_core(&mut self, now: Tick) {
        let netted: Vec<u8> = (0..PADS as u8)
            .filter(|&pad| self.netted_mask >> pad & 1 != 0)
            .collect();
        let old = std::mem::replace(self, Gpio::new(&netted));
        self.pads = old.pads;
        self.pull_down = old.pull_down;
        self.rtc = old.rtc;
        self.held = old.held;
        self.asleep = old.asleep;
        self.whole = old.whole;
        self.settle_pads(now);
    }

    /// The RTC_IO register at `offset` in RTC_CNTL's page.
    pub(crate) fn read_rtc(&self, offset: u32) -> Option<u32> {
        self.rtc.read(offset, self.rtc_inputs())
    }

    /// Writes the RTC_IO register at `offset` at `now`, as [`Gpio::write_io_mux`] does an IO_MUX
    /// one.
    pub(crate) fn write_rtc(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Result<bool, &'static str> {
        let before = self.rtc.clone();
        if !self.rtc.write(offset, value) {
            return Ok(false);
        }
        let pulls_down = |pad: usize| {
            (matches!(
                self.rtc.drive(pad, false),
                PadDrive::PullDown | PadDrive::PullBoth
            ) || matches!(
                self.rtc.drive(pad, true),
                PadDrive::PullDown | PadDrive::PullBoth
            )) && (self.rtc.has() & self.netted_mask) >> pad & 1 != 0
        };
        if !self.pull_down && (0..22).any(pulls_down) {
            self.rtc = before;
            return Err("pull_down");
        }
        self.settle_pads(now);
        Ok(true)
    }

    /// Takes the words that hold pads, those of [`super::rtc_io::HOLDS`], at `now`.
    pub(crate) fn take_holds(&mut self, now: Tick, holds: [u32; 4]) {
        if self.rtc.take_holds(holds) {
            self.settle_pads(now);
        }
    }

    fn is_deep(&self) -> bool {
        matches!(self.asleep, SleepState::Deep(_))
    }

    fn is_sleeping(&self) -> bool {
        self.asleep != SleepState::Awake
    }

    /// The IO_MUX control bits for `pad`, shifting the `MCU_*` sleep bits into the `FUN_*`
    /// positions while in light sleep with `IO_MUX_SLP_SEL` set (ESP32-S3 TRM v1.8, §6.8
    /// Table 6.8-1, p. 480; Register 6.36, p. 514).
    #[inline]
    fn active_mux(&self, pad: usize) -> u32 {
        let word = self.io_mux[pad];
        if self.asleep == SleepState::Light && word & SLP_SEL != 0 {
            (word & !(FUN_WPD | FUN_WPU | FUN_IE)) | ((word & (MCU_WPD | MCU_WPU | MCU_IE)) << 5)
        } else {
            word
        }
    }

    /// The chip enters light sleep at `now`, switching unheld pads whose `SLP_SEL` bit is set
    /// to their sleep settings (ESP32-S3 TRM v1.8, §6.8 Table 6.8-1, p. 480; Registers 6.36,
    /// 6.52-6.55, pp. 514, 521-524).
    pub(crate) fn enter_light_sleep(&mut self, now: Tick) {
        self.asleep = SleepState::Light;
        self.wake_sense_pending = false;
        self.sync_off_drives(now);
    }

    /// The chip goes into a deep sleep at `now`, with power on the RTC's side of the pads or not.
    pub(crate) fn sleep(&mut self, now: Tick, rtc_powered: bool) {
        // A hold begins while the pads still have their power.
        self.hold(true);
        self.asleep = SleepState::Deep(rtc_powered);
        self.wake_sense_pending = false;
        self.settle_pads(now);
    }

    /// The chip wakes from a deep sleep at `now`, which reset GPIO and IO_MUX as it began. A hold
    /// bit still set holds its pad on as the sleep did, or as the reset leaves it.
    pub(crate) fn wake(&mut self, now: Tick) {
        self.asleep = SleepState::Awake;
        self.wake_sense_pending = false;
        self.away = self.held.pads() | self.rtc.has();
        self.settle_pads(now);
    }

    /// Holds the pads the words now say.
    fn hold(&mut self, deep: bool) {
        let mut held = std::mem::replace(&mut self.held, Held::none());
        held.hold(self.rtc.held(deep), |pad| Frozen {
            drive: self.drive(pad),
            weaker: 0,
            input: self.listens(pad) != [false; 2],
        });
        self.held = held;
    }

    /// Follows the holds and the RTC side from `now` on.
    fn settle_pads(&mut self, now: Tick) {
        self.hold(self.is_deep());
        self.away = if self.is_deep() {
            u64::MAX
        } else {
            self.held.pads() | self.rtc.has()
        };
        self.sense();
        self.sync_off_drives(now);
    }

    fn is_away(&self, pad: usize) -> bool {
        self.away >> pad & 1 != 0
    }

    /// What a pad does that GPIO has no say in.
    fn drive_away(&self, pad: usize) -> PadDrive {
        if let Some(frozen) = self.held.get(pad) {
            return frozen.drive;
        }
        if self.rtc.has() >> pad & 1 != 0 && self.asleep != SleepState::Deep(false) {
            return self.rtc.drive(pad, self.is_sleeping());
        }
        PadDrive::Off
    }

    /// Whether GPIO has the pad with its input on, and whether the RTC has.
    fn listens(&self, pad: usize) -> [bool; 2] {
        if let Some(frozen) = self.held.get(pad) {
            return [frozen.input; 2];
        }
        let rtc = self.rtc.has() >> pad & 1 != 0;
        let gpio = self.active_mux(pad) & FUN_IE != 0 && !rtc && !self.is_deep();
        [gpio, rtc && self.rtc.listens(pad, self.is_sleeping())]
    }

    /// The RTC's pads that read high, one bit each.
    fn rtc_inputs(&self) -> u32 {
        let away = self.away & RTC_SIDE;
        let reads = (0..22).filter(|&pad| away >> pad & 1 != 0 && self.listens(pad)[1]);
        reads
            .filter(|&pad| self.level(pad))
            .fold(0, |bits, pad| bits | 1 << pad)
    }

    /// Whether `ext0`'s pad reads `high`, with its RTC input on.
    pub(crate) fn wakes_ext0(&self, high: bool) -> bool {
        let pad = self.rtc.ext0();
        pad < 22 && self.listens(pad)[1] && self.level(pad) == high
    }

    /// The RTC pads of `select` that wake the chip as `ext1` does: any that reads high, or with
    /// `high` false any that reads low. A pad whose input is off reads low.
    pub(crate) fn wakes_ext1(&self, select: u32, high: bool) -> u32 {
        let inputs = self.rtc_inputs();
        select & if high { inputs } else { !inputs }
    }

    /// Whether any pad stands at the level that `GPIO_PINn_REG` (ESP32-S3 TRM v1.8, Register 6.18,
    /// p. 507) or `RTC_GPIO_PINn_REG` (Register 6.51, p. 520) configured to wake the chip from
    /// light sleep.
    pub(crate) fn wakes_light_sleep(&self) -> bool {
        let stands = |word: u32, pad: usize, on: bool| {
            let high = on && self.level(pad);
            word & WAKEUP_ENABLE != 0
                && match word >> INT_TYPE_SHIFT & 0x7 {
                    4 => !high,
                    5 => high,
                    _ => false,
                }
        };
        (0..PADS).any(|pad| {
            let on = self.listens(pad) != [false; 2];
            stands(self.pin[pad], pad, on) || (pad < 22 && stands(self.rtc.pin(pad), pad, on))
        })
    }

    /// Whether any pad has `GPIO_PINn_REG` or `RTC_GPIO_PINn_REG` configured to wake from light sleep.
    pub(crate) fn has_light_sleep_wake(&self) -> bool {
        let armed = |w: u32| w & WAKEUP_ENABLE != 0 && matches!(w >> INT_TYPE_SHIFT & 0x7, 4 | 5);
        (0..PADS).any(|pad| armed(self.pin[pad]) || (pad < 22 && armed(self.rtc.pin(pad))))
    }

    /// The pads configured for level-triggered light-sleep GPIO wakeup, one bit each.
    fn gpio_wakeup_pads(&self) -> u64 {
        let armed =
            |word: u32| word & WAKEUP_ENABLE != 0 && matches!(word >> INT_TYPE_SHIFT & 0x7, 4 | 5);
        (0..PADS)
            .filter(|&pad| armed(self.pin[pad]) || (pad < 22 && armed(self.rtc.pin(pad))))
            .fold(0, |bits, pad| bits | 1 << pad)
    }

    /// The chip falls asleep at `now` and wakes by the RTC pads of `select`, with `ext0` by its
    /// pad, and with `gpio` by any pad armed for light-sleep GPIO wakeup, which reads each of them
    /// from there on.
    pub(crate) fn watched_asleep(&mut self, now: Tick, ext0: bool, select: u32, gpio: bool) {
        let ext0 = if ext0 { 1 << self.rtc.ext0() } else { 0 };
        let wake_gpio = if gpio { self.gpio_wakeup_pads() } else { 0 };
        let watched = (u64::from(select) | ext0 | wake_gpio) & self.prev_off;
        let mut pads = watched;
        while pads != 0 {
            let pad = pads.trailing_zeros() as usize;
            pads &= pads - 1;
            if self.off_reads[pad].is_none() {
                self.off_reads[pad] = Some(now);
            }
        }
    }

    /// Updates whether `USB_SERIAL_JTAG_USB_PAD_ENABLE` claims GPIO19 and GPIO20 for the USB PHY
    /// and whether the PHY's Full-Speed D+ pull-up is asserted on GPIO20.
    pub(crate) fn set_usb_pads(&mut self, pad_enable: bool, dp_pullup: bool) {
        if self.usb_pad_enable != pad_enable || self.usb_dp_pullup != dp_pullup {
            self.usb_pad_enable = pad_enable;
            self.usb_dp_pullup = dp_pullup;
            self.sense();
        }
    }

    /// A register at `offset` in the GPIO block, or `None` for one the model does not keep.
    fn reg(offset: u32) -> Option<Reg> {
        let word = |base: u32, half: usize| match offset - base {
            0 => Word::Set(half),
            4 => Word::W1ts(half),
            8 => Word::W1tc(half),
            _ => unreachable!(),
        };
        Some(match offset {
            0x04..=0x0c => Reg::Out(word(0x04, 0)),
            0x10..=0x18 => Reg::Out(word(0x10, 1)),
            0x20..=0x28 => Reg::Enable(word(0x20, 0)),
            0x2c..=0x34 => Reg::Enable(word(0x2c, 1)),
            0x38 => Reg::Strap,
            0x3c => Reg::In(0),
            0x40 => Reg::In(1),
            0x44 => Reg::Status(Word::Set(0)),
            0x4c => Reg::Status(Word::W1tc(0)),
            0x50 => Reg::Status(Word::Set(1)),
            0x58 => Reg::Status(Word::W1tc(1)),
            0x5c => Reg::Pending(0),
            0x68 => Reg::Pending(1),
            0x74..=0x134 => Reg::Pin(((offset - 0x74) / 4) as usize),
            0x154..=0x550 => Reg::InSel(((offset - 0x154) / 4) as usize),
            0x554..=0x628 => Reg::OutSel(((offset - 0x554) / 4) as usize),
            _ => return None,
        })
    }

    /// Whether any netted pad in bank `bank` (0 = 0..32, 1 = 32..PADS) is off, listening, and not
    /// yet marked read in this stretch.
    pub(crate) fn has_unread(&self, bank: usize) -> bool {
        let mut pads = self.prev_off & ((u64::from(u32::MAX) << (32 * bank)) & BITS);
        while pads != 0 {
            let pad = pads.trailing_zeros() as usize;
            pads &= pads - 1;
            if self.io_mux[pad] & FUN_IE != 0 && self.off_reads[pad].is_none() {
                return true;
            }
        }
        false
    }

    /// Marks the off, listening netted pads of bank `bank` selected by `kept` as read at `now`.
    pub(crate) fn note_in_read(&mut self, now: Tick, bank: usize, kept: u32) {
        let mut pads = self.prev_off & ((u64::from(kept) << (32 * bank)) & BITS);
        while pads != 0 {
            let pad = pads.trailing_zeros() as usize;
            pads &= pads - 1;
            if self.io_mux[pad] & FUN_IE != 0 && self.off_reads[pad].is_none() {
                self.off_reads[pad] = Some(now);
            }
        }
    }

    /// Writes a GPIO block register at `now`, updating floating-input read tracking.
    pub(crate) fn write_at(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Result<bool, &'static str> {
        let ok = self.write(offset, value)?;
        self.sync_off_drives(now);
        if let Some(Reg::Pin(n)) = Self::reg(offset)
            && n < PADS
            && (self.prev_off >> n) & 1 != 0
            && self.is_interrupt_watching(n)
            && self.io_mux[n] & FUN_IE != 0
            && self.off_reads[n].is_none()
        {
            self.off_reads[n] = Some(now);
        }
        Ok(ok)
    }

    /// Writes an IO_MUX word at `now`, updating floating-input read tracking.
    pub(crate) fn write_io_mux_at(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
    ) -> Result<bool, &'static str> {
        let ok = self.write_io_mux(offset, value)?;
        self.sync_off_drives(now);
        if let Some(pad) = Self::io_mux_pad(offset)
            && (self.prev_off >> pad) & 1 != 0
            && self.is_interrupt_watching(pad)
            && self.io_mux[pad] & FUN_IE != 0
            && self.off_reads[pad].is_none()
        {
            self.off_reads[pad] = Some(now);
        }
        Ok(ok)
    }

    /// Tracks netted pads transitioning into [`PadDrive::Off`] at `now`: clears any prior read
    /// from an earlier stretch, and marks pads watched by an enabled interrupt as read at `now`.
    pub(crate) fn sync_off_drives(&mut self, now: Tick) {
        let off = self.off_mask();
        let mut turned_off = off & !self.prev_off;
        while turned_off != 0 {
            let pad = turned_off.trailing_zeros() as usize;
            turned_off &= turned_off - 1;
            self.off_reads[pad] = None;
            if self.is_interrupt_watching(pad) && self.active_mux(pad) & FUN_IE != 0 {
                self.off_reads[pad] = Some(now);
            }
        }
        self.prev_off = off;
    }

    /// First tick netted pad `pad` was read while at [`PadDrive::Off`] since its drive last turned
    /// off (retained when the drive later leaves `Off`).
    pub(crate) fn off_read(&self, pad: usize) -> Option<Tick> {
        self.off_reads.get(pad).copied().flatten()
    }

    fn off_mask(&self) -> u64 {
        let mut mask = 0u64;
        let mut pads = self.netted_mask;
        while pads != 0 {
            let pad = pads.trailing_zeros() as usize;
            pads &= pads - 1;
            if self.drive(pad) == PadDrive::Off {
                mask |= 1u64 << pad;
            }
        }
        mask
    }

    fn is_interrupt_watching(&self, pad: usize) -> bool {
        (self.enabled >> pad) & 1 != 0
            && Trigger::of(self.pin[pad]).is_some_and(|t| t != Trigger::Off)
    }

    /// The GPIO block register at `offset`, a multiple of 4, or `None` for one not kept.
    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        let half = |bits: u64, half: usize| (bits >> (32 * half)) as u32;
        Some(match Self::reg(offset)? {
            Reg::Out(Word::Set(k)) => half(self.out, k),
            Reg::Enable(Word::Set(k)) => half(self.enable, k),
            Reg::Status(Word::Set(k)) => half(self.status | self.held((1 << PADS) - 1), k),
            Reg::Out(_) | Reg::Enable(_) | Reg::Status(_) => 0,
            // Boot strapping pins: GPIO0 high (bit 3 = SPI boot), GPIO45 low (bit 5 = 3.3 V
            // VDD_SPI), matching ESP32-S3 Datasheet v2.2 Table 3-1 and IDF `boot_mode.h`.
            Reg::Strap => 1 << 3,
            Reg::In(k) => half(self.levels, k),
            Reg::Pending(k) => half(self.pending(), k),
            Reg::Pin(n) => self.pin[n],
            Reg::OutSel(n) => self.out_sel[n],
            Reg::InSel(n) => self.in_sel[n],
        })
    }

    /// Writes the register at `offset`. `Ok(false)` for one not kept, which drops the write, and
    /// `Err` with the setting's name, writing nothing, for a `GPIO_PINn` word that sets an
    /// interrupt the model does not run.
    pub(crate) fn write(&mut self, offset: u32, value: u32) -> Result<bool, &'static str> {
        let Some(reg) = Self::reg(offset) else {
            return Ok(false);
        };
        let apply = |bits: &mut u64, word: Word| {
            let (k, op) = match word {
                Word::Set(k) => (k, 0),
                Word::W1ts(k) => (k, 1),
                Word::W1tc(k) => (k, 2),
            };
            let shift = 32 * k;
            let mask = (u64::from(u32::MAX) << shift) & BITS;
            let value = (u64::from(value) << shift) & mask;
            *bits = match op {
                0 => (*bits & !mask) | value,
                1 => *bits | value,
                _ => *bits & !value,
            };
        };
        match reg {
            Reg::Out(word) => apply(&mut self.out, word),
            Reg::Enable(word) => apply(&mut self.enable, word),
            Reg::Status(word) => apply(&mut self.status, word),
            Reg::Strap | Reg::In(_) | Reg::Pending(_) => {}
            Reg::Pin(n) => {
                if value >> INT_ENA_SHIFT & 0x1e != 0 {
                    return Err("pin_int_ena");
                }
                if Trigger::of(value).is_none() {
                    return Err("pin_int_type");
                }
                // `GPIO_PINn_WAKEUP_ENABLE` (bit 10, TRM v1.8, Register 6.18, p. 507) stays in
                // `PIN_BITS` and wakes the chip from light sleep when `RTC_GPIO_TRIG_EN` is set.
                self.pin[n] = value & PIN_BITS;
                let bit = 1 << n;
                self.enabled = (self.enabled & !bit) | u64::from(value >> INT_ENA_SHIFT & 1) << n;
            }
            Reg::OutSel(n) => self.out_sel[n] = value & 0xfff,
            Reg::InSel(n) => self.in_sel[n] = value & 0xff,
        }
        self.sense();
        Ok(true)
    }

    /// The IO_MUX register at `offset` in its block, a pad's for 0x04 to 0xc4.
    pub(crate) fn read_io_mux(&self, offset: u32) -> Option<u32> {
        Some(self.io_mux[Self::io_mux_pad(offset)?])
    }

    /// Writes the pad's IO_MUX word. `Ok(false)` for an offset that is not a pad. `Err` with
    /// `pull_down`, writing nothing, when the part names no pull-down and the word sets `FUN_WPD`
    /// (or `MCU_WPD` with `SLP_SEL`) on a pad with a net.
    pub(crate) fn write_io_mux(&mut self, offset: u32, value: u32) -> Result<bool, &'static str> {
        let Some(pad) = Self::io_mux_pad(offset) else {
            return Ok(false);
        };
        let value = value & 0xffff;
        let pulls_down = value & FUN_WPD != 0 || (value & SLP_SEL != 0 && value & MCU_WPD != 0);
        if !self.pull_down && self.pads[pad].is_some() && pulls_down {
            return Err("pull_down");
        }
        self.io_mux[pad] = value;
        self.sense();
        Ok(true)
    }

    fn io_mux_pad(offset: u32) -> Option<usize> {
        let pad = (offset.checked_sub(4)? / 4) as usize;
        (pad < PADS).then_some(pad)
    }

    /// The level a pad with a net reads from now on. A pad with no net reads no level, so a
    /// host that sets one breaks the contract, in every build.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn set_pad(&mut self, gpio: u8, level: bool) {
        self.set_pad_raw(gpio, level);
        self.finish_input(true);
    }

    /// Updates a netted pad's external level without sensing yet, so a batch of pads moving on
    /// the same tick can be sensed together via [`Gpio::finish_input`].
    pub(crate) fn set_pad_raw(&mut self, gpio: u8, level: bool) {
        let pad = &mut self.pads[usize::from(gpio)];
        assert!(pad.is_some(), "GPIO{gpio} has a net");
        *pad = Some(level);
    }

    /// Senses all pads once after a batch of [`Gpio::set_pad_raw`] updates or a deferred
    /// light-sleep wake.
    pub(crate) fn finish_input(&mut self, any: bool) {
        if any || self.wake_sense_pending {
            self.wake_sense_pending = false;
            self.sense();
        }
    }

    /// Runs a deferred light-sleep wake sense before a core runs or reads interrupts, returning
    /// whether a deferred sense ran.
    #[inline]
    pub(crate) fn flush_wake_sense(&mut self) -> bool {
        if self.wake_sense_pending {
            self.wake_sense_pending = false;
            self.sense();
            true
        } else {
            false
        }
    }

    /// Updates a netted pad's external level while digital GPIO clocks are gated in light sleep,
    /// without latching edge interrupts.
    pub(crate) fn set_pad_sleeping(&mut self, gpio: u8, level: bool) {
        let pad = &mut self.pads[usize::from(gpio)];
        assert!(pad.is_some(), "GPIO{gpio} has a net");
        *pad = Some(level);
    }

    /// Restores awake pad settings when light sleep ends. When `sense_now` is true, senses the
    /// pads immediately; when false, defers the first post-wake sense until the circuit delivers
    /// the restored pad levels for the wake tick (or before a core runs if no level changed).
    /// Measured on a DevKitC-1: a falling-edge pin pulled low in a light sleep and still low at
    /// the wake runs its handler once, 8 us before `esp_light_sleep_start` returns.
    pub(crate) fn wake_from_sleep(&mut self, now: Tick, sense_now: bool) {
        self.asleep = SleepState::Awake;
        if sense_now {
            self.wake_sense_pending = false;
            self.sense();
        } else {
            self.wake_sense_pending = true;
        }
        self.sync_off_drives(now);
    }

    /// The level peripheral output `signal` drives from now on.
    pub(crate) fn set_signal(&mut self, signal: u16, level: bool) {
        let held = &mut self.signals[usize::from(signal)];
        if *held != Some(level) {
            *held = Some(level);
            self.sense();
        }
    }

    /// Whether SPI2 drives its D1 from now on, for a pad that carries it past the matrix.
    pub(crate) fn set_fspiq_out(&mut self, out: bool) {
        if self.fspiq_out != out {
            self.fspiq_out = out;
            self.sense();
        }
    }

    /// Whether `signal` at `level` would move the drive of a pad with a net.
    pub(crate) fn moves(&self, signal: u16, level: bool) -> bool {
        self.signals[usize::from(signal)] != Some(level)
            && (0..PADS).any(|pad| {
                self.pads[pad].is_some() && self.carries(pad).is_some_and(|(s, _)| s == signal)
            })
    }

    /// The level input `signal` reads. `SIG_IN_SEL` set reads the matrix. Clear reads the UART
    /// function of GPIO44 or GPIO18, or `None` when that pad's input is off or its function is
    /// something else. A UART takes `None` as the idle mark.
    pub(crate) fn input(&self, signal: u16) -> Option<bool> {
        let sel = self.in_sel[usize::from(signal)];
        if sel & SIG_IN_SEL == 0 {
            return (self.direct_in(signal)).map(|pad| self.levels >> pad & 1 != 0);
        }
        let level = match sel & IN_SEL {
            IN_HIGH => true,
            IN_LOW => false,
            pad if (pad as usize) < PADS => self.levels >> pad & 1 != 0,
            _ => return None,
        };
        Some(level ^ (sel & IN_INV_SEL != 0))
    }

    /// The pad input `signal` reads, uninverted, through the matrix or, with `SIG_IN_SEL` clear,
    /// past it. A pad with its input off reads nothing.
    pub(crate) fn reads(&self, signal: u16) -> Option<u8> {
        let sel = self.in_sel[usize::from(signal)];
        if sel & SIG_IN_SEL == 0 {
            return self.direct_in(signal).map(|pad| pad as u8);
        }
        let pad = (sel & IN_SEL) as usize;
        let read = sel & IN_INV_SEL == 0
            && pad < PADS
            && self.active_mux(pad) & FUN_IE != 0
            && (!self.is_away(pad) || self.listens(pad)[0]);
        read.then_some(pad as u8)
    }

    /// Whether the pad's `GPIO_PINn` sets `PAD_DRIVER`.
    pub(crate) fn open_drain(&self, pad: u8) -> bool {
        self.pin[usize::from(pad)] & PAD_DRIVER != 0
    }

    /// The lowest pad that carries output `signal`: one the matrix drives with it, enabled, or
    /// one whose IO_MUX function is the signal.
    pub(crate) fn routed(&self, signal: u16) -> Option<u8> {
        (0..PADS)
            .find(|&pad| match self.direct(pad) {
                Some(direct) => direct == signal && self.signals[usize::from(signal)].is_some(),
                None => self.out_sel[pad] & OUT_SEL == u32::from(signal) && self.output(pad).0,
            })
            .map(|pad| pad as u8)
    }

    /// Whether a pad drives output `signal`. One that is held or that the RTC has does not.
    pub(crate) fn carried(&self, signal: u16) -> bool {
        (0..PADS).any(|pad| self.carries(pad).is_some_and(|(on, _)| on == signal))
    }

    /// Whether the matrix puts output `signal` on a pad, also one the SoC does not drive.
    pub(crate) fn selected(&self, signal: u16) -> bool {
        (0..PADS)
            .any(|pad| self.out_sel[pad] & OUT_SEL == u32::from(signal) && self.matrix_drives(pad))
    }

    /// The peripheral signal the pad drives, enabled, and whether `OUT_INV_SEL` inverts it. A
    /// function that bypasses the matrix is not inverted here.
    pub(crate) fn carries(&self, pad: usize) -> Option<(u16, bool)> {
        if let Some(signal) = self.direct(pad) {
            return self.output(pad).0.then_some((signal, false));
        }
        let sel = self.out_sel[pad];
        let signal = (sel & OUT_SEL) as u16;
        let peripheral = usize::from(signal) < SIGNALS && self.output(pad).0;
        peripheral.then_some((signal, sel & OUT_INV_SEL != 0))
    }

    /// Whether the pad takes its output from the GPIO matrix.
    fn matrix_drives(&self, pad: usize) -> bool {
        match self.function(pad) {
            1 => true,
            0 => GPIO_FUNCTION_0 >> pad & 1 != 0,
            _ => false,
        }
    }

    fn function(&self, pad: usize) -> u32 {
        (self.io_mux[pad] & MCU_SEL) >> MCU_SEL_SHIFT
    }

    /// The output signal the pad's IO_MUX function puts on it, past the matrix: U0TXD, U1TXD, or
    /// one of SPI2's on either of its two sets of pads. ESP32-S3 Technical Reference Manual
    /// v1.8, Table 6.12-1 (p. 493). SPI2's other five chip selects reach a pad only through the
    /// matrix (Table 6.11-1). `FSPIIO4` to `FSPIIO7` and `FSPIDQS`, function 2 of GPIO10 to
    /// GPIO14, carry only octal transfers, which SPI2 refuses, so those pads drive nothing.
    fn direct(&self, pad: usize) -> Option<u16> {
        Some(match (pad, self.function(pad)) {
            (43, 0) => 12,
            (17, 2) => 15,
            (9, 4) | (33, 2) => 104,
            (10, 4) | (34, 2) => 110,
            (11, 4) | (35, 2) => 103,
            (12, 4) | (36, 2) => 101,
            (13, 4) | (37, 2) => FSPIQ,
            (14, 4) | (38, 2) => 105,
            _ => return None,
        })
    }

    /// The pad an input `signal` reads when `SIG_IN_SEL` leaves it on IO_MUX, its input on.
    fn direct_in(&self, signal: u16) -> Option<usize> {
        let pads: &[(usize, u32)] = match signal {
            12 => &[(44, 0)],
            15 => &[(18, 2)],
            // `FSPID`, SPI2's D0, which it also reads on one line.
            103 => &[(11, 4), (35, 2)],
            FSPIQ => &[(13, 4), (37, 2)],
            _ => &[],
        };
        pads.iter()
            .find(|&&(pad, function)| {
                self.function(pad) == function && self.active_mux(pad) & FUN_IE != 0
            })
            .map(|&(pad, _)| pad)
    }

    /// The output enable and the level the pad drives when enabled.
    fn output(&self, pad: usize) -> (bool, bool) {
        if self.is_away(pad) {
            return (false, false);
        }
        if self.usb_pad_enable && matches!(pad, 19 | 20) {
            return (false, false);
        }
        let sleep_oe = (self.asleep == SleepState::Light && self.io_mux[pad] & SLP_SEL != 0)
            .then(|| self.io_mux[pad] & MCU_OE != 0);
        if sleep_oe == Some(false) {
            return (false, false);
        }
        if let Some(signal) = self.direct(pad) {
            return match self.signals[usize::from(signal)] {
                Some(level) if signal != FSPIQ || self.fspiq_out => {
                    (sleep_oe.unwrap_or(true), level)
                }
                _ => (false, false),
            };
        }
        let sel = self.out_sel[pad];
        if !self.matrix_drives(pad) {
            return (false, false);
        }
        let gpio_enable =
            (self.enable >> pad & 1 != 0) ^ (sel & OEN_SEL != 0 && sel & OEN_INV_SEL != 0);
        let (enable, level) = match (sel & OUT_SEL) as usize {
            signal if signal == SIG_GPIO_OUT as usize => {
                (sleep_oe.unwrap_or(gpio_enable), self.out >> pad & 1 != 0)
            }
            signal => match self.signals.get(signal).copied().flatten() {
                Some(level) => (sleep_oe.unwrap_or(sel & OEN_SEL == 0 || gpio_enable), level),
                None => return (false, false),
            },
        };
        (enable, level ^ (sel & OUT_INV_SEL != 0))
    }

    pub(crate) fn drive(&self, pad: usize) -> PadDrive {
        if self.is_away(pad) {
            return self.drive_away(pad);
        }
        if self.usb_pad_enable && matches!(pad, 19 | 20) {
            return if pad == 20 && self.usb_dp_pullup {
                PadDrive::UsbPullUp
            } else {
                PadDrive::Off
            };
        }
        let open_drain = self.pin[pad] & PAD_DRIVER != 0;
        match self.output(pad) {
            (true, true) if !open_drain => PadDrive::High,
            (true, false) => PadDrive::Low,
            _ => {
                let mux = self.active_mux(pad);
                match (mux & FUN_WPU != 0, mux & FUN_WPD != 0) {
                    (true, true) => PadDrive::PullBoth,
                    (true, false) => PadDrive::PullUp,
                    (false, true) => PadDrive::PullDown,
                    (false, false) => PadDrive::Off,
                }
            }
        }
    }

    /// `GPIO_IN` and `GPIO_IN1` as one word. A pad with its input disabled reads 0. One with a
    /// net reads its net. One with no net reads what it drives, else its pull. With both pulls
    /// it keeps the level it read last, since two equal pulls hold it at half the supply,
    /// between the input thresholds.
    fn sample(&self) -> u64 {
        (0..PADS)
            .filter(|&pad| {
                if self.is_away(pad) {
                    self.listens(pad)[0]
                } else {
                    self.active_mux(pad) & FUN_IE != 0
                }
            })
            .filter(|&pad| self.level(pad))
            .fold(0, |bits, pad| bits | 1 << pad)
    }

    /// The level at the pad, whether its input is on or not.
    fn level(&self, pad: usize) -> bool {
        match self.pads[pad] {
            Some(level) => level,
            None => match self.drive(pad) {
                PadDrive::High | PadDrive::PullUp | PadDrive::UsbPullUp => true,
                PadDrive::PullBoth => self.levels >> pad & 1 != 0,
                PadDrive::Low | PadDrive::PullDown | PadDrive::Off => false,
            },
        }
    }

    /// Takes the levels as they now are, and latches each edge whose pad's type takes it.
    fn sense(&mut self) {
        let levels = self.sample();
        let (rose, fell) = (levels & !self.levels, self.levels & !levels);
        self.levels = levels;
        let mut moved = rose | fell;
        while moved != 0 {
            let pad = moved.trailing_zeros() as usize;
            moved &= moved - 1;
            let bit = 1 << pad;
            let latched = match Trigger::of(self.pin[pad]) {
                Some(Trigger::Rise) => rose & bit,
                Some(Trigger::Fall) => fell & bit,
                Some(Trigger::Any) => bit,
                _ => 0,
            };
            self.status |= latched;
        }
    }

    /// The pads of `pads` whose level type matches their level.
    fn held(&self, mut pads: u64) -> u64 {
        let mut held = 0;
        while pads != 0 {
            let pad = pads.trailing_zeros() as usize;
            pads &= pads - 1;
            let high = self.levels >> pad & 1 != 0;
            let holds = match Trigger::of(self.pin[pad]) {
                Some(Trigger::Low) => !high,
                Some(Trigger::High) => high,
                _ => false,
            };
            held |= u64::from(holds) << pad;
        }
        held
    }

    /// `GPIO_PCPU_INT` and `GPIO_PCPU_INT1` as one word: the latched edges and the held levels
    /// of the pads whose interrupt is enabled.
    pub(crate) fn pending(&self) -> u64 {
        if self.enabled == 0 {
            return 0;
        }
        (self.status | self.held(self.enabled)) & self.enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPIO_FUNC: u32 = 1 << MCU_SEL_SHIFT;
    /// GPIO0's bit in `GPIO_IN`. A GPIO0 with no net reads its power-on pull-up.
    const GPIO0_UP: u32 = 1;

    fn gpio21() -> Gpio {
        let mut gpio = Gpio::new(&[21]);
        gpio.write_io_mux(0x4 + 4 * 21, GPIO_FUNC | FUN_IE).unwrap();
        gpio
    }

    #[test]
    fn a_pad_drives_its_out_bit_once_enabled() {
        let mut gpio = gpio21();
        assert_eq!(gpio.drive(21), PadDrive::Off);
        gpio.write(0x08, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::Off);
        gpio.write(0x24, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::High);
        gpio.write(0x0c, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::Low);
        assert_eq!(gpio.read(0x04), Some(0));
        assert_eq!(gpio.read(0x20), Some(1 << 21));
    }

    /// A level set on a pad with no net breaks the host contract, and panics in a release build
    /// too. It once passed there and gave the pad a net.
    #[test]
    #[should_panic(expected = "GPIO5 has a net")]
    fn a_level_on_a_pad_with_no_net_panics() {
        let mut gpio = Gpio::new(&[0, 4]);
        gpio.set_pad_sleeping(5, true);
    }

    #[test]
    fn gpio0_powers_on_pulled_up_with_its_input_on_and_every_other_pad_off() {
        let mut gpio = Gpio::new(&[0, 4]);
        assert_eq!(gpio.read_io_mux(0x4), Some(IO_MUX_RESET | FUN_WPU | FUN_IE));
        assert_eq!(gpio.drive(0), PadDrive::PullUp);
        assert_eq!(gpio.read_io_mux(0x4 + 4 * 4), Some(IO_MUX_RESET));
        assert_eq!(gpio.drive(4), PadDrive::Off);
        gpio.set_pad(0, true);
        assert_eq!(gpio.read(0x3c), Some(1), "GPIO_IN reads GPIO0's net");
        gpio.write_io_mux(0x4, GPIO_FUNC | FUN_IE).unwrap();
        assert_eq!(
            gpio.drive(0),
            PadDrive::Off,
            "the firmware can clear the pull-up"
        );
        let unnetted = Gpio::new(&[]);
        assert_eq!(
            unnetted.read(0x3c),
            Some(1),
            "an unnetted GPIO0 reads its pull-up"
        );
    }

    #[test]
    fn a_held_pad_reads_its_net_if_its_input_was_on() {
        for (input, reads) in [(FUN_IE, 1 << 4), (0, 0)] {
            let mut gpio = gpio4();
            gpio.write_io_mux(0x4 + 4 * 4, GPIO_FUNC | input).unwrap();
            gpio.take_holds(Tick(0), [0, 0, 1 << 4, 0]);
            gpio.write_io_mux(0x4 + 4 * 4, GPIO_FUNC | FUN_IE ^ input)
                .unwrap();
            gpio.set_pad(4, true);
            assert_eq!(gpio.read(0x3c).unwrap() & 1 << 4, reads);
            gpio.write_rtc(Tick(0), 0x4dc, 4 << 27).unwrap();
            assert_eq!(gpio.wakes_ext0(true), input != 0);
        }
    }

    #[test]
    fn a_pad_reads_its_net_and_one_with_no_net_reads_itself() {
        let mut gpio = gpio21();
        gpio.set_pad(21, true);
        assert_eq!(gpio.read(0x3c), Some(1 << 21 | GPIO0_UP));
        gpio.write_io_mux(0x4 + 4 * 21, GPIO_FUNC).unwrap();
        assert_eq!(gpio.read(0x3c), Some(GPIO0_UP), "input disabled");

        gpio.write_io_mux(0x4 + 4 * 5, GPIO_FUNC | FUN_IE | FUN_WPU)
            .unwrap();
        assert_eq!(gpio.read(0x3c), Some(1 << 5 | GPIO0_UP), "pulled up");
        assert_eq!(gpio.drive(5), PadDrive::PullUp);
        gpio.write(0x24, 1 << 5).unwrap();
        assert_eq!(gpio.read(0x3c), Some(GPIO0_UP), "drives its own low");
    }

    #[test]
    fn another_function_or_signal_drives_nothing() {
        let mut gpio = Gpio::new(&[]);
        gpio.write(0x30, 1 << (43 - 32)).unwrap();
        gpio.write(0x14, 1 << (43 - 32)).unwrap();
        assert_eq!(gpio.drive(43), PadDrive::Off, "U0TXD with no signal level");
        gpio.write_io_mux(0x4 + 4 * 43, GPIO_FUNC).unwrap();
        assert_eq!(gpio.drive(43), PadDrive::High);
        gpio.write(0x554 + 4 * 43, 12).unwrap();
        assert_eq!(gpio.drive(43), PadDrive::Off, "a peripheral signal");
        gpio.write(0x554 + 4 * 43, 12 | OEN_SEL).unwrap();
        assert_eq!(
            gpio.drive(43),
            PadDrive::Off,
            "a peripheral signal, enabled from GPIO_ENABLE"
        );
        gpio.write(0x554 + 4 * 43, SIG_GPIO_OUT | OUT_INV_SEL)
            .unwrap();
        assert_eq!(gpio.drive(43), PadDrive::Low, "inverted");
    }

    #[test]
    fn a_uart_function_drives_and_samples_without_the_matrix() {
        let mut gpio = Gpio::new(&[43, 44, 17, 18]);
        assert_eq!(gpio.input(12), None, "GPIO44 input disabled");
        assert_eq!(gpio.drive(43), PadDrive::Off, "U0TXD with no level");
        gpio.set_signal(12, true);
        assert_eq!(gpio.drive(43), PadDrive::High, "U0TXD idle mark");
        assert!(gpio.moves(12, false));
        assert!(!gpio.moves(12, true));
        gpio.set_signal(12, false);
        assert_eq!(gpio.drive(43), PadDrive::Low);
        assert_eq!(gpio.write_io_mux(0x4 + 4 * 43, GPIO_FUNC), Ok(true));
        assert_eq!(gpio.drive(43), PadDrive::Off, "the GPIO function");
        assert!(!gpio.moves(12, true), "the matrix no longer carries U0TXD");
        assert_eq!(gpio.write_io_mux(0x4 + 4 * 43, IO_MUX_RESET), Ok(true));
        assert_eq!(gpio.drive(43), PadDrive::Low, "function 0 again");

        assert_eq!(
            gpio.write_io_mux(0x4 + 4 * 44, IO_MUX_RESET | FUN_IE),
            Ok(true)
        );
        assert_eq!(gpio.input(12), Some(false), "the net starts low");
        gpio.set_pad(44, true);
        assert_eq!(gpio.input(12), Some(true));
        assert_eq!(
            gpio.write_io_mux(0x4 + 4 * 44, GPIO_FUNC | FUN_IE),
            Ok(true)
        );
        assert_eq!(gpio.input(12), None, "function 1 leaves U0RXD idle");
        assert_eq!(
            gpio.write_io_mux(0x4 + 4 * 44, IO_MUX_RESET | FUN_IE),
            Ok(true)
        );
        gpio.write(0x154 + 4 * 12, SIG_IN_SEL | 43).unwrap();
        assert_eq!(gpio.input(12), Some(false), "the matrix names GPIO43");
        gpio.write(0x154 + 4 * 12, 0).unwrap();
        assert_eq!(gpio.input(12), Some(true), "back on GPIO44");

        assert_eq!(gpio.drive(17), PadDrive::Off, "function 0 is GPIO");
        gpio.set_signal(15, true);
        assert_eq!(
            gpio.write_io_mux(0x4 + 4 * 17, 2 << MCU_SEL_SHIFT),
            Ok(true)
        );
        assert_eq!(gpio.drive(17), PadDrive::High, "U1TXD");
        assert!(gpio.moves(15, false));
        assert_eq!(
            gpio.write_io_mux(0x4 + 4 * 18, (2 << MCU_SEL_SHIFT) | FUN_IE),
            Ok(true)
        );
        assert_eq!(gpio.input(15), Some(false));
        gpio.set_pad(18, true);
        assert_eq!(gpio.input(15), Some(true));
        assert_eq!(gpio.input(18), None, "UART2 has no direct pin");
    }

    /// ESP32-S3 Technical Reference Manual v1.8, Table 6.12-1 (p. 493).
    #[test]
    fn each_spi2_signal_has_two_pads_past_the_matrix() {
        for (signal, pads) in [
            (104, [(9, 4), (33, 2)]),
            (110, [(10, 4), (34, 2)]),
            (103, [(11, 4), (35, 2)]),
            (101, [(12, 4), (36, 2)]),
            (102, [(13, 4), (37, 2)]),
            (105, [(14, 4), (38, 2)]),
        ] {
            for (pad, function) in pads {
                let case = format!("signal {signal} on GPIO{pad}");
                let mut gpio = Gpio::new(&[pad as u8]);
                gpio.set_signal(signal, true);
                gpio.set_fspiq_out(true);
                assert_eq!(gpio.routed(signal), None, "{case}");
                for other in 0..5 {
                    gpio.write_io_mux(4 + 4 * pad, other << MCU_SEL_SHIFT)
                        .unwrap();
                    let carries = (other == function).then_some(pad as u8);
                    assert_eq!(gpio.routed(signal), carries, "{case}, function {other}");
                }
                gpio.write_io_mux(4 + 4 * pad, function << MCU_SEL_SHIFT)
                    .unwrap();
                assert_eq!(gpio.drive(pad as usize), PadDrive::High, "{case}");
                gpio.set_signal(signal, false);
                assert_eq!(gpio.drive(pad as usize), PadDrive::Low, "{case}");
            }
        }
    }

    /// A target drives MISO, so SPI2's own pad for it stays an input until SPI2 sends on it.
    #[test]
    fn spi2s_miso_pad_past_the_matrix_drives_nothing_and_is_read_with_its_input_on() {
        for (pad, function) in [(13, 4), (37, 2)] {
            let mut gpio = Gpio::new(&[pad as u8]);
            gpio.set_signal(FSPIQ, true);
            gpio.write_io_mux(4 + 4 * pad, function << MCU_SEL_SHIFT)
                .unwrap();
            assert_eq!(gpio.drive(pad as usize), PadDrive::Off, "GPIO{pad}");
            assert_eq!(gpio.reads(FSPIQ), None, "GPIO{pad}, its input off");
            gpio.write_io_mux(4 + 4 * pad, function << MCU_SEL_SHIFT | FUN_IE)
                .unwrap();
            assert_eq!(gpio.reads(FSPIQ), Some(pad as u8), "GPIO{pad}");
            gpio.write(0x154 + 4 * u32::from(FSPIQ), SIG_IN_SEL | 5)
                .unwrap();
            assert_eq!(gpio.reads(FSPIQ), None, "GPIO5, its input off");
            gpio.write_io_mux(4 + 4 * 5, GPIO_FUNC | FUN_IE).unwrap();
            assert_eq!(gpio.reads(FSPIQ), Some(5), "the matrix names GPIO5");
        }
    }

    #[test]
    fn a_peripheral_signal_drives_its_level_enabled_by_the_peripheral() {
        let mut gpio = Gpio::new(&[]);
        gpio.write_io_mux(0x4 + 4 * 12, GPIO_FUNC).unwrap();
        gpio.write(0x554 + 4 * 12, 110).unwrap();
        assert_eq!(gpio.drive(12), PadDrive::Off, "a signal with no level");
        assert_eq!(gpio.routed(110), None);
        gpio.set_signal(110, true);
        assert_eq!(gpio.drive(12), PadDrive::High, "GPIO_ENABLE clear");
        gpio.write(0x554 + 4 * 12, 110 | OUT_INV_SEL).unwrap();
        assert_eq!(gpio.drive(12), PadDrive::Low, "inverted");
        gpio.write(0x554 + 4 * 12, 110 | OEN_SEL).unwrap();
        assert_eq!(gpio.drive(12), PadDrive::Off, "enabled from GPIO_ENABLE");
        assert_eq!(
            gpio.routed(110),
            None,
            "a pad that does not drive carries nothing"
        );
        gpio.write(0x24, 1 << 12).unwrap();
        assert_eq!(gpio.drive(12), PadDrive::High);
        gpio.write_io_mux(0x4 + 4 * 30, GPIO_FUNC).unwrap();
        gpio.write(0x554 + 4 * 30, 110).unwrap();
        assert_eq!(gpio.routed(110), Some(12), "the lowest pad");
    }

    #[test]
    fn a_signal_change_moves_the_level_of_a_pad_with_no_net() {
        let mut gpio = Gpio::new(&[]);
        gpio.write_io_mux(0x4 + 4 * 12, GPIO_FUNC | FUN_IE).unwrap();
        gpio.write(0x554 + 4 * 12, 110).unwrap();
        gpio.write(0x74 + 4 * 12, 1 << INT_TYPE_SHIFT).unwrap();
        gpio.set_signal(110, true);
        assert_eq!(gpio.read(0x3c), Some(1 << 12 | GPIO0_UP));
        assert_eq!(gpio.read(0x44), Some(1 << 12), "a rise");
        gpio.set_signal(110, false);
        assert_eq!(gpio.read(0x3c), Some(GPIO0_UP));
    }

    #[test]
    fn oen_inv_sel_inverts_gpio_enable_only_under_oen_sel() {
        let mut gpio = Gpio::new(&[]);
        gpio.write_io_mux(0x4 + 4 * 43, GPIO_FUNC).unwrap();
        gpio.write(0x14, 1 << (43 - 32)).unwrap();
        gpio.write(0x554 + 4 * 43, SIG_GPIO_OUT | OEN_INV_SEL)
            .unwrap();
        assert_eq!(gpio.drive(43), PadDrive::Off, "GPIO_ENABLE clear");
        gpio.write(0x554 + 4 * 43, SIG_GPIO_OUT | OEN_SEL | OEN_INV_SEL)
            .unwrap();
        assert_eq!(
            gpio.drive(43),
            PadDrive::High,
            "GPIO_ENABLE clear, inverted"
        );
        gpio.write(0x30, 1 << (43 - 32)).unwrap();
        assert_eq!(gpio.drive(43), PadDrive::Off, "GPIO_ENABLE set, inverted");
    }

    #[test]
    fn a_pad_that_does_not_drive_pulls_down_up_or_both_ways() {
        let mut gpio = gpio21();
        let mux = |pulls: u32| (0x4 + 4 * 21, GPIO_FUNC | FUN_IE | pulls);
        let (offset, value) = mux(FUN_WPD);
        gpio.write_io_mux(offset, value).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::PullDown);
        let (offset, value) = mux(FUN_WPU | FUN_WPD);
        gpio.write_io_mux(offset, value).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::PullBoth);
        let (offset, value) = mux(FUN_WPU);
        gpio.write_io_mux(offset, value).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::PullUp);
        let (offset, value) = mux(FUN_WPD);
        gpio.write_io_mux(offset, value).unwrap();
        gpio.write(0x24, 1 << 21).unwrap();
        gpio.write(0x08, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::High, "a driven pad does not pull");
        gpio.write(0x0c, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::Low);
        gpio.write(0x74 + 4 * 21, PAD_DRIVER).unwrap();
        gpio.write(0x08, 1 << 21).unwrap();
        assert_eq!(
            gpio.drive(21),
            PadDrive::PullDown,
            "an open-drain high pulls down"
        );
    }

    #[test]
    fn a_pad_with_no_net_reads_its_pull_down_and_keeps_its_level_under_both() {
        let mut gpio = Gpio::new(&[]);
        let mux = |pulls: u32| GPIO_FUNC | FUN_IE | pulls;
        gpio.write_io_mux(0x4 + 4 * 5, mux(FUN_WPU)).unwrap();
        assert_eq!(gpio.read(0x3c).unwrap() & 1 << 5, 1 << 5);
        gpio.write_io_mux(0x4 + 4 * 5, mux(FUN_WPU | FUN_WPD))
            .unwrap();
        assert_eq!(gpio.read(0x3c).unwrap() & 1 << 5, 1 << 5, "kept high");
        gpio.write_io_mux(0x4 + 4 * 5, mux(FUN_WPD)).unwrap();
        assert_eq!(gpio.read(0x3c).unwrap() & 1 << 5, 0);
        gpio.write_io_mux(0x4 + 4 * 5, mux(FUN_WPU | FUN_WPD))
            .unwrap();
        assert_eq!(gpio.read(0x3c).unwrap() & 1 << 5, 0, "kept low");
    }

    fn pin4(gpio: &mut Gpio, trigger: u32, enabled: bool) {
        let value = trigger << INT_TYPE_SHIFT | u32::from(enabled) << INT_ENA_SHIFT;
        gpio.write(0x74 + 4 * 4, value).unwrap();
    }

    fn gpio4() -> Gpio {
        let mut gpio = Gpio::new(&[4]);
        gpio.write_io_mux(0x4 + 4 * 4, GPIO_FUNC | FUN_IE).unwrap();
        gpio
    }

    #[test]
    fn open_drain_drives_off_or_pull_up_for_a_high_output() {
        let mut gpio = gpio21();
        gpio.write(0x24, 1 << 21).unwrap();
        gpio.write(0x08, 1 << 21).unwrap();
        gpio.write(0x74 + 4 * 21, PAD_DRIVER).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::Off);
        gpio.write_io_mux(0x4 + 4 * 21, GPIO_FUNC | FUN_IE | FUN_WPU)
            .unwrap();
        assert_eq!(gpio.drive(21), PadDrive::PullUp);
        gpio.write(0x0c, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::Low, "a low output still drives");
        gpio.write(0x74 + 4 * 21, 0).unwrap();
        gpio.write(0x08, 1 << 21).unwrap();
        assert_eq!(gpio.drive(21), PadDrive::High, "push-pull");
        assert_eq!(gpio.read(0x74 + 4 * 21), Some(0));

        gpio.write_io_mux(0x4 + 4 * 5, GPIO_FUNC | FUN_IE).unwrap();
        gpio.write(0x24, 1 << 5).unwrap();
        gpio.write(0x08, 1 << 5).unwrap();
        gpio.write(0x74 + 4 * 5, PAD_DRIVER).unwrap();
        assert_eq!(
            gpio.read(0x3c).unwrap() & 1 << 5,
            0,
            "a pad with no net floats low"
        );
    }

    #[test]
    fn the_input_matrix_reads_the_pad_in_sel_names_inverted_or_not() {
        const SIG_IN_SEL: u32 = 1 << 7;
        let mut gpio = gpio21();
        let scl = 0x154 + 4 * 89;
        assert_eq!(gpio.input(89), None, "on IO_MUX at reset");
        gpio.write(scl, SIG_IN_SEL | 21).unwrap();
        assert_eq!(gpio.input(89), Some(false));
        gpio.set_pad(21, true);
        assert_eq!(gpio.input(89), Some(true));
        gpio.write(scl, SIG_IN_SEL | 1 << 6 | 21).unwrap();
        assert_eq!(gpio.input(89), Some(false), "inverted");
        gpio.write(scl, SIG_IN_SEL | 0x38).unwrap();
        assert_eq!(gpio.input(89), Some(true), "constant 1");
        gpio.write(scl, SIG_IN_SEL | 0x3c).unwrap();
        assert_eq!(gpio.input(89), Some(false), "constant 0");
        gpio.write(scl, SIG_IN_SEL | 0x31).unwrap();
        assert_eq!(gpio.input(89), None, "no pad 49");
        assert_eq!(gpio.input(90), None, "each signal its own word");
    }

    #[test]
    fn an_edge_on_a_disabled_pin_is_latched_but_not_pending() {
        let mut gpio = gpio4();
        gpio.set_pad(4, true);
        pin4(&mut gpio, 2, false);
        gpio.set_pad(4, false);
        assert_eq!(gpio.read(0x44), Some(1 << 4));
        assert_eq!(gpio.read(0x5c), Some(0));
        assert_eq!(gpio.pending(), 0);
        gpio.write(0x74 + 4 * 5, 2 << INT_TYPE_SHIFT | 1 << INT_ENA_SHIFT)
            .unwrap();
        assert_eq!(gpio.read(0x5c), Some(0), "another pin enabled");
        pin4(&mut gpio, 2, true);
        assert_eq!(gpio.read(0x5c), Some(1 << 4), "pending once enabled");
        gpio.write(0x4c, 1 << 4).unwrap();
        assert_eq!(gpio.read(0x44), Some(0));
        assert_eq!(gpio.pending(), 0);
        gpio.set_pad(4, true);
        assert_eq!(gpio.pending(), 0, "a rise is not a fall");
    }

    #[test]
    fn each_edge_type_latches_its_edges() {
        for (trigger, rise, fall) in [
            (0, false, false),
            (1, true, false),
            (2, false, true),
            (3, true, true),
        ] {
            let mut gpio = gpio4();
            pin4(&mut gpio, trigger, true);
            gpio.set_pad(4, true);
            assert_eq!(gpio.pending() != 0, rise, "type {trigger}, rise");
            gpio.write(0x4c, 1 << 4).unwrap();
            gpio.set_pad(4, false);
            assert_eq!(gpio.pending() != 0, fall, "type {trigger}, fall");
        }
    }

    #[test]
    fn a_level_low_pin_reads_pending_again_after_w1tc_while_low() {
        let mut gpio = gpio4();
        gpio.set_pad(4, true);
        pin4(&mut gpio, 4, true);
        assert_eq!(gpio.pending(), 0);
        gpio.set_pad(4, false);
        assert_eq!(gpio.pending(), 1 << 4);
        gpio.write(0x4c, 1 << 4).unwrap();
        assert_eq!(gpio.pending(), 1 << 4, "still low");
        assert_eq!(gpio.read(0x44), Some(1 << 4));
        gpio.set_pad(4, true);
        assert_eq!(gpio.pending(), 0, "nothing latched");
        pin4(&mut gpio, 5, true);
        assert_eq!(gpio.pending(), 1 << 4, "level high");
    }

    #[test]
    fn a_level_that_changes_across_a_light_sleep_latches_its_edge_at_the_wake() {
        // Measured on a DevKitC-1, light sleep with only the timer wakeup: a fall that holds
        // through the wake runs a falling-edge handler once, a pulse inside the sleep runs none
        // for a falling or any-edge pin, and a low-level pin low at the wake runs once.
        for (trigger, pulse, pending) in [
            (2, false, true),
            (2, true, false),
            (3, true, false),
            (4, false, true),
        ] {
            let mut gpio = gpio4();
            gpio.set_pad(4, true);
            pin4(&mut gpio, trigger, true);
            gpio.set_pad_sleeping(4, false);
            if pulse {
                gpio.set_pad_sleeping(4, true);
            }
            assert_eq!(gpio.pending(), 0, "type {trigger}, pulse {pulse}: asleep");
            gpio.wake_from_sleep(Tick(0), true);
            assert_eq!(
                gpio.pending() != 0,
                pending,
                "type {trigger}, pulse {pulse}: woken"
            );
            gpio.write(0x4c, 1 << 4).unwrap();
            if trigger == 2 {
                assert_eq!(gpio.pending(), 0, "latched once");
            }
        }
    }

    #[test]
    fn the_high_word_holds_gpio32_and_up() {
        let mut gpio = Gpio::new(&[40]);
        gpio.write_io_mux(0x4 + 4 * 40, GPIO_FUNC | FUN_IE).unwrap();
        gpio.write(0x74 + 4 * 40, 1 << INT_TYPE_SHIFT | 1 << INT_ENA_SHIFT)
            .unwrap();
        gpio.set_pad(40, true);
        assert_eq!(gpio.read(0x50), Some(1 << 8));
        assert_eq!(gpio.read(0x68), Some(1 << 8));
        assert_eq!(gpio.read(0x5c), Some(0));
        gpio.write(0x58, 1 << 8).unwrap();
        assert_eq!(gpio.read(0x68), Some(0));
    }

    #[test]
    fn a_part_without_a_pull_down_refuses_it_on_a_pad_with_a_net() {
        let mut gpio = gpio21();
        gpio.omit_pull_down();
        let offset = 0x4 + 4 * 21;
        let before = gpio.read_io_mux(offset);
        assert_eq!(
            gpio.write_io_mux(offset, GPIO_FUNC | FUN_WPD),
            Err("pull_down")
        );
        assert_eq!(gpio.read_io_mux(offset), before);
        assert_eq!(
            gpio.write_io_mux(0x4 + 4 * 5, GPIO_FUNC | FUN_WPD),
            Ok(true)
        );
        assert_eq!(gpio.drive(5), PadDrive::PullDown);
    }

    #[test]
    fn gpio20_shows_usb_dp_pullup_while_usb_owns_it_and_releases_it_for_gpio() {
        let mut gpio = Gpio::new(&[]);
        assert_eq!(gpio.drive(19), PadDrive::Off);
        assert_eq!(gpio.drive(20), PadDrive::UsbPullUp);

        // An unnetted GPIO20 with input enabled reads high under the USB D+ pull-up.
        gpio.write_io_mux(0x4 + 4 * 20, GPIO_FUNC | FUN_IE).unwrap();
        assert_eq!(gpio.read(0x3c).unwrap() & (1 << 20), 1 << 20);

        // Clearing DP_PULLUP while USB_PAD_ENABLE is set drops the pull-up.
        gpio.set_usb_pads(true, false);
        assert_eq!(gpio.drive(20), PadDrive::Off);
        assert_eq!(gpio.read(0x3c).unwrap() & (1 << 20), 0);

        // Restoring DP_PULLUP restores UsbPullUp; clearing USB_PAD_ENABLE hands the pad to GPIO.
        gpio.set_usb_pads(true, true);
        assert_eq!(gpio.drive(20), PadDrive::UsbPullUp);
        gpio.set_usb_pads(false, true);
        assert_eq!(gpio.drive(20), PadDrive::Off);
        gpio.write_io_mux(0x4 + 4 * 20, GPIO_FUNC | FUN_IE | FUN_WPU)
            .unwrap();
        assert_eq!(gpio.drive(20), PadDrive::PullUp);
    }

    #[test]
    fn off_read_tracks_floating_gpio_in_reads_and_clears_when_drive_returns_off() {
        let mut gpio = Gpio::new(&[4, 40]);

        // With FUN_IE off at reset, reading GPIO_IN / GPIO_IN1 does not record a floating read.
        assert!(!gpio.has_unread(0));
        assert!(!gpio.has_unread(1));
        gpio.note_in_read(Tick(10), 0, u32::MAX);
        gpio.note_in_read(Tick(11), 1, u32::MAX);
        assert_eq!(gpio.off_read(4), None);
        assert_eq!(gpio.off_read(40), None);

        // Enable FUN_IE on GPIO4 with pull-up enabled -> reading GPIO_IN does not count.
        gpio.write_io_mux_at(Tick(20), 0x4 + 4 * 4, GPIO_FUNC | FUN_IE | FUN_WPU)
            .unwrap();
        assert!(!gpio.has_unread(0));
        gpio.note_in_read(Tick(25), 0, u32::MAX);
        assert_eq!(gpio.off_read(4), None);

        // Drop pull-up -> pad turns Off; reading another bit leaves GPIO4 unread; reading GPIO4
        // records Tick(40).
        gpio.write_io_mux_at(Tick(30), 0x4 + 4 * 4, GPIO_FUNC | FUN_IE)
            .unwrap();
        assert!(gpio.has_unread(0));
        gpio.note_in_read(Tick(35), 0, 1 << 5);
        assert_eq!(gpio.off_read(4), None);
        gpio.note_in_read(Tick(40), 0, 1 << 4);
        assert_eq!(gpio.off_read(4), Some(Tick(40)));
        assert!(!gpio.has_unread(0));
        // Later read in the same Off stretch keeps the first tick.
        gpio.note_in_read(Tick(50), 0, u32::MAX);
        assert_eq!(gpio.off_read(4), Some(Tick(40)));

        // Driving the pad keeps the read from the stretch that just ended.
        gpio.write_at(Tick(60), 0x24, 1 << 4).unwrap();
        assert_eq!(gpio.off_read(4), Some(Tick(40)));

        // Returning to Off clears the old stretch's read until a new read occurs.
        gpio.write_at(Tick(70), 0x28, 1 << 4).unwrap();
        assert_eq!(gpio.off_read(4), None);
        gpio.note_in_read(Tick(80), 0, 1 << 4);
        assert_eq!(gpio.off_read(4), Some(Tick(80)));

        // High bank GPIO40 (GPIO_IN1 at 0x40) tracks independently.
        gpio.write_io_mux_at(Tick(90), 0x4 + 4 * 40, GPIO_FUNC | FUN_IE)
            .unwrap();
        assert!(gpio.has_unread(1));
        gpio.note_in_read(Tick(95), 1, 1 << (40 - 32));
        assert_eq!(gpio.off_read(40), Some(Tick(95)));
    }

    #[test]
    fn slp_sel_switches_io_mux_and_rtc_pads_in_sleep_respects_holds_and_pull_down_omission() {
        let mut gpio = Gpio::new(&[4, 5, 6, 7, 8, 9]);
        // GPIO4: output HIGH awake, SLP_SEL with MCU_OE=0 and floating asleep.
        gpio.write_io_mux(0x4 + 4 * 4, GPIO_FUNC | SLP_SEL).unwrap();
        gpio.write(0x08, 1 << 4).unwrap();
        gpio.write(0x24, 1 << 4).unwrap();
        // GPIO5: input disabled awake with GPIO_ENABLE=0, OUT=1, SLP_SEL | MCU_OE=1 asleep.
        gpio.write_io_mux(0x4 + 4 * 5, GPIO_FUNC | SLP_SEL | MCU_OE)
            .unwrap();
        gpio.write(0x08, 1 << 5).unwrap();
        // GPIO6: FUN_IE | FUN_WPU awake, SLP_SEL | MCU_WPD (MCU_IE=0) asleep.
        gpio.write_io_mux(
            0x4 + 4 * 6,
            GPIO_FUNC | FUN_IE | FUN_WPU | SLP_SEL | MCU_WPD,
        )
        .unwrap();
        // GPIO7: SLP_SEL=0 with MCU_WPD set keeps awake FUN_WPU in light sleep.
        gpio.write_io_mux(0x4 + 4 * 7, GPIO_FUNC | FUN_IE | FUN_WPU | MCU_WPD)
            .unwrap();
        // GPIO8: output HIGH awake, SLP_SEL with MCU_OE=0, HELD -> hold overrides SLP_SEL.
        gpio.write_io_mux(0x4 + 4 * 8, GPIO_FUNC | FUN_IE | SLP_SEL)
            .unwrap();
        gpio.write(0x08, 1 << 8).unwrap();
        gpio.write(0x24, 1 << 8).unwrap();
        gpio.take_holds(Tick(0), [0, 0, 1 << 8, 0]);
        // GPIO9: given to RTC (MUX_SEL=1, RUE=1, RDE=0, FUN_IE=0), output HIGH awake,
        // RTC_IO SLP_SEL=1, SLP_OE=0, SLP_IE=1 asleep.
        gpio.write_rtc(Tick(0), 0x400, 1 << (10 + 9)).unwrap(); // RTC_GPIO_OUT
        gpio.write_rtc(Tick(0), 0x40c, 1 << (10 + 9)).unwrap(); // RTC_GPIO_ENABLE
        gpio.write_rtc(
            Tick(0),
            0x484 + 4 * 9,
            (1 << 27) | (1 << 19) | (1 << 16) | (1 << 15),
        )
        .unwrap();

        assert_eq!(gpio.drive(4), PadDrive::High);
        assert_eq!(gpio.drive(5), PadDrive::Off);
        assert_eq!(gpio.drive(6), PadDrive::PullUp);
        assert_eq!(gpio.drive(7), PadDrive::PullUp);
        assert_eq!(gpio.drive(8), PadDrive::High);
        assert_eq!(gpio.drive(9), PadDrive::High);
        assert!(gpio.listens(6)[0]);
        assert!(!gpio.listens(9)[1]);

        gpio.enter_light_sleep(Tick(100));
        assert_eq!(gpio.drive(4), PadDrive::Off, "MCU_OE=0 lets go asleep");
        assert_eq!(gpio.drive(5), PadDrive::High, "MCU_OE=1 enables output");
        assert_eq!(gpio.drive(6), PadDrive::PullDown, "MCU_WPD asleep");
        assert!(!gpio.listens(6)[0], "MCU_IE=0 disables input asleep");
        assert_eq!(gpio.drive(7), PadDrive::PullUp, "SLP_SEL=0 stays awake");
        assert_eq!(gpio.drive(8), PadDrive::High, "hold overrides SLP_SEL");
        assert!(gpio.listens(8)[0], "hold keeps awake input enable");
        assert_eq!(
            gpio.drive(9),
            PadDrive::PullUp,
            "RTC SLP_SEL with SLP_OE=0 falls back to RUE"
        );
        assert!(gpio.listens(9)[1], "RTC SLP_IE=1 enables input asleep");

        gpio.wake_from_sleep(Tick(200), true);
        assert_eq!(gpio.drive(4), PadDrive::High);
        assert_eq!(gpio.drive(5), PadDrive::Off);
        assert_eq!(gpio.drive(6), PadDrive::PullUp);
        assert!(gpio.listens(6)[0]);
        assert_eq!(gpio.drive(9), PadDrive::High);
        assert!(!gpio.listens(9)[1]);

        // Deep sleep with RTC pads powered also honors RTC_IO SLP_SEL/SLP_OE/SLP_IE.
        gpio.sleep(Tick(300), true);
        assert_eq!(gpio.drive(9), PadDrive::PullUp);
        assert!(gpio.listens(9)[1]);
        gpio.wake(Tick(400));
        assert_eq!(gpio.drive(9), PadDrive::High);

        // A part without a pull-down refuses MCU_WPD with SLP_SEL on a netted pad,
        // and refuses RTC SLP_SEL exposing RDE on a netted pad.
        let mut no_pd = Gpio::new(&[4, 9]);
        no_pd.omit_pull_down();
        assert_eq!(
            no_pd.write_io_mux(0x4 + 4 * 4, GPIO_FUNC | MCU_WPD),
            Ok(true),
            "MCU_WPD without SLP_SEL never stamps"
        );
        assert_eq!(
            no_pd.write_io_mux(0x4 + 4 * 4, GPIO_FUNC | SLP_SEL | MCU_WPD),
            Err("pull_down")
        );
        assert_eq!(
            no_pd.write_io_mux(0x4 + 4 * 5, GPIO_FUNC | SLP_SEL | MCU_WPD),
            Ok(true),
            "unnetted pad keeps sleep pull-down"
        );
        // RTC pad 9 driving HIGH with RDE=1 awake is allowed, but SLP_SEL with SLP_OE=0 exposes RDE.
        no_pd.write_rtc(Tick(0), 0x400, 1 << (10 + 9)).unwrap();
        no_pd.write_rtc(Tick(0), 0x40c, 1 << (10 + 9)).unwrap();
        assert_eq!(
            no_pd.write_rtc(Tick(0), 0x484 + 4 * 9, (1 << 28) | (1 << 19)),
            Ok(true)
        );
        assert_eq!(
            no_pd.write_rtc(Tick(0), 0x484 + 4 * 9, (1 << 28) | (1 << 19) | (1 << 16)),
            Err("pull_down")
        );
    }
}
