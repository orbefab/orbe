//! Public facade. Constructors, the instruction loop, and the host queues.
//!
//! After each instruction the bus advances devices only when an event is due,
//! then the interrupt controller serves at most one request if the pending
//! mask is set. While the core is sleeping, [`Cpu::run_until`] jumps to the
//! next event. A budget is a cycle: there is no instruction-count run.

use orbe_avr::{Activity, Core, PassProbe};

use crate::boot::{
    Access, Bootloader, GETCH_WORD, OPTIBOOT_MCUSR_AT, OPTIBOOT_TO_APP, OPTIBOOT_WDCE_AT,
    OPTIBOOT_WDT_OFF_AT, OPTIBOOT_WORD, WAIT_FIRST, Wait,
};
use crate::bus::Bus;
use crate::chip::{FLASH_WORDS, IRQ_CYCLES, RAMEND, SPH, SPL, USART0, VECTORS};
use crate::fuses::FuseBytes;
use crate::irq;
use crate::periph::spi::{HeldByte, Hold};
use crate::periph::system::{BORF, EXTRF, PORF, WDRF};
use crate::periph::usart::Sent;
use crate::{Level, Noted, PinLevels, PinReport, Refusal, Refused, StackOverflow};

mod seam;

/// Parity bit on a host serial frame (DS40002061B §20.4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

/// Character size, parity, and stop bits for the host's serial transmitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SerialFrame {
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
}

impl SerialFrame {
    /// 8 data bits, no parity, one stop bit. `UCSRnC` resets to this size.
    pub const EIGHT_N_1: Self = Self {
        data_bits: 8,
        parity: Parity::None,
        stop_bits: 1,
    };
}

impl Default for SerialFrame {
    fn default() -> Self {
        Self::EIGHT_N_1
    }
}

/// Oscillator assumed until [`Cpu::set_clock_hz`]. Baud in hertz uses it.
pub const DEFAULT_CLOCK_HZ: u32 = 16_000_000;

/// `VPOT` falling and rising, in millivolts: Table 29-11's typical power-on reset thresholds,
/// 1.3 V and 1.4 V (page 314).
const POWER_ON_WINDOW_MV: (u16, u16) = (1_300, 1_400);

/// Host byte stream. A new host stream is a variant here, not a method on [`Cpu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// USART0.
    ///
    /// A taken byte is stamped with the cycle its last stop bit ends
    /// (DS40002061B §20.6). [`Cpu::supply`] drives `RXD` with that frame.
    /// The bit time follows the USART's `UBRR`, `U2X`, and frame unless
    /// [`Cpu::set_host_serial`] set another. A byte supplied while `RXEN`
    /// is clear is still driven, and the receiver misses it.
    Usart0,
    /// MOSI from a master chip. [`Cpu::take`] yields each byte at the cycle `SPIF` is set. The
    /// master reads `MISO` from its pad, which [`Cpu::drive_pin`] drives.
    Spi,
    /// MISO sampled by a host master.
    ///
    /// [`Cpu::queue_spi_master`] arms `SS`, `SCK`, and `MOSI` and returns.
    /// [`Cpu::take`] yields each MISO byte at that frame's last SCK edge.
    /// [`Cpu::supply`] does not accept this channel. MISO is taken, not supplied.
    SpiHostMaster,
}

/// A channel [`Cpu::supply`] accepts.
///
/// No SPI channel is here. A master chip reads `MISO` from its pad, and the host master has no
/// inbound bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyChannel {
    Usart0,
}

/// Host-master clock for [`Cpu::queue_spi_master`].
///
/// `mode` is `CPOL` in bit 1 and `CPHA` in bit 0, the same packing as `SPCR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpiClock {
    /// SCK period in CPU cycles. Each half is `period / 2`, and at least one.
    pub period: u32,
    /// `CPOL << 1 | CPHA`.
    pub mode: u8,
    pub lsb_first: bool,
}

/// One programmed ATmega328P.
#[derive(Debug)]
pub struct Cpu {
    core: Core,
    bus: Bus,
    clock_hz: u32,
    /// Host baud override for USART0. `None` follows the USART.
    host_serial: Option<(u32, SerialFrame)>,
    /// Supply in millivolts. Default 5000. §11.5.
    vcc_mv: i32,
    /// Host is holding the RESET pin low.
    reset_held: bool,
    /// VCC is below `VBOT-`.
    bod_held: bool,
    /// The host's own reading of `VCC` against the brown-out window, from
    /// [`Self::set_brown_out`]: `true` below it. `None` reads `vcc_mv`.
    bod_low: Option<bool>,
    /// `VCC` fell through `VBOT-` less than `tBOD` ago, as [`Self::note_low_vcc`] says.
    bod_waits: bool,
    /// The power-on reset holds the chip: `VCC` fell through `VPOT` and has not risen through
    /// it since (§11.3).
    por_held: bool,
    /// The host's own reading of `VCC` against `VPOT`, from [`Self::set_power_on_reset`]:
    /// `true` below it. `None` reads `vcc_mv`.
    por_low: Option<bool>,
    /// What the boot section holds. It runs from the reset vector while `BOOTRST` is
    /// programmed.
    bootloader: Bootloader,
    /// The start-up that runs is the bootloader's, not a wake.
    booting: Option<Boot>,
    /// The sketch's first instruction has been reached since the start of the run.
    started: bool,
    /// The cycle the sketch started on after the last reset. `None` until it does.
    sketch_from: Option<u64>,
}

/// What the bootloader does while the core waits on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Boot {
    /// Its way straight to the sketch, which ends with the first fetch.
    ToApp,
    /// Its wait for an upload, at the access that comes next.
    Wait(Wait),
}

clone_fields!(Cpu {
    core,
    bus,
    clock_hz,
    host_serial,
    vcc_mv,
    reset_held,
    bod_held,
    bod_low,
    bod_waits,
    por_held,
    por_low,
    bootloader,
    booting,
    started,
    sketch_from
});

/// Why [`Cpu::reset_as`] ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetKind {
    /// Supply rose through the power-on threshold. Clears the other `MCUSR` flags.
    PowerOn,
    /// The host pulled `RESET`.
    External,
    /// The watchdog reached its period in reset mode.
    Watchdog,
    /// `VCC` fell through `VBOT-`.
    BrownOut,
}

enum ResetWhen {
    /// Host `reset()`: the timeline restarts at the first instruction.
    Restart,
    /// An in-run reset: `cycles()` continues through the start-up time-out.
    Delay,
    /// Stay stopped until the pin rises or `VCC` recovers.
    Hold,
}

impl Cpu {
    pub fn new() -> Self {
        Self {
            core: Core::new(RAMEND, FLASH_WORDS - 1),
            bus: Bus::new(),
            clock_hz: DEFAULT_CLOCK_HZ,
            host_serial: None,
            vcc_mv: 5_000,
            reset_held: false,
            bod_held: false,
            bod_low: None,
            bod_waits: false,
            por_held: false,
            por_low: None,
            bootloader: Bootloader::None,
            booting: None,
            started: false,
            sketch_from: None,
        }
    }

    /// Supply rises at cycle 0, as a part does when its board is plugged in. The power-on reset
    /// holds the core through the start from reset the fuses select, the start-up time and the
    /// additional delay of Table 9-4 or 9-6 (§9.2.2, §11.3), and the bootloader runs after it
    /// while `BOOTRST` is programmed. Only then is the first instruction of the image fetched.
    /// A brown-out or a low `RESET` from the host holds it further, as in a run.
    pub fn power_on(&mut self) {
        assert_eq!(self.cycles(), 0, "power-on is the start of a run");
        self.begin_reset_delay();
    }

    /// Whether the sketch's first instruction has been reached since [`Self::power_on`].
    pub(crate) fn started(&self) -> bool {
        self.started
    }

    /// The cycle the sketch started on after the last reset, whatever caused it. `None` while a
    /// reset holds the chip and while its bootloader runs, and for a chip that runs from its
    /// first instruction with no power-on, until its first reset.
    pub(crate) fn sketch_from(&self) -> Option<u64> {
        self.sketch_from
    }

    /// What the boot section holds. See [`crate::Bootloader`].
    pub fn set_bootloader(&mut self, bootloader: Bootloader) {
        self.bootloader = bootloader;
    }

    /// Power-on reset that restarts the host timeline.
    ///
    /// Flash and EEPROM are kept. SRAM is cleared: the datasheet leaves the
    /// power-on contents undefined, and this model fills it with zero. Cycle 0
    /// is the first instruction. The fuse start-up time-out has already
    /// elapsed, so existing programs are not shifted by it. [`Self::reset_as`]
    /// is the in-run reset, and that one does insert the time-out.
    /// `SP` is RAMEND. The host clock, fuses, `VCC`, and host serial setting
    /// are kept. A host pin drive is not.
    pub(crate) fn reset(&mut self) {
        self.perform_reset(ResetKind::PowerOn, ResetWhen::Restart);
    }

    /// Reset while the cycle counter keeps running. The start-up time-out from
    /// the fuses elapses before the first instruction (§11.1). SRAM is kept
    /// except on [`ResetKind::PowerOn`].
    pub(crate) fn reset_as(&mut self, kind: ResetKind) {
        self.perform_reset(kind, ResetWhen::Delay);
    }

    /// Hold the chip in reset. Ports return to their reset state immediately
    /// (§11.1). [`Self::release_reset`] starts the time-out.
    /// While the power-on reset holds the chip, a low `RESET` is no reset of its own: the power-on
    /// reset clears `EXTRF` for as long as it lasts (§11.9.1), and `RESET` low then holds the chip
    /// past it, as an external reset, once `VCC` rises through `VPOT` (Figure 11-3).
    pub fn pull_reset(&mut self) {
        if self.reset_held {
            return;
        }
        self.reset_held = true;
        if self.por_held {
            return;
        }
        self.perform_reset(ResetKind::External, ResetWhen::Hold);
    }

    /// Release `RESET`. If `VCC` is also above the brown-out threshold, the
    /// start-up time-out runs and then the reset vector is fetched.
    pub fn release_reset(&mut self) {
        if !self.reset_held {
            return;
        }
        self.reset_held = false;
        if !self.bod_held && !self.por_held {
            self.begin_reset_delay();
        }
    }

    /// Pull and release `RESET` at the current cycle. The pulse is long enough
    /// to reset (Table 29-11 `tRST` is 2.5 µs; this call does not model a
    /// shorter spike).
    pub(crate) fn pulse_reset(&mut self) {
        self.reset_held = false;
        self.perform_reset(ResetKind::External, ResetWhen::Delay);
    }

    /// Replace the fuse bytes. `CLKPR`'s initial value is applied immediately
    /// when no instruction has run yet, and on the next reset after that.
    /// A running program's current `CLKPS` is left as it is unless `cycles` is 0.
    pub fn set_fuses(&mut self, low: u8, high: u8, extended: u8) {
        self.bus.set_fuses(FuseBytes {
            low,
            high,
            extended,
        });
    }

    pub fn fuses(&self) -> FuseBytes {
        self.bus.fuses().bytes
    }

    /// Word address `BOOTRST` selects. The model fetches the image from 0, after the
    /// bootloader's way there when one is set.
    pub fn boot_word(&self) -> u16 {
        let fuses = self.bus.fuses();
        if fuses.bootrst { fuses.boot_word } else { 0 }
    }

    /// Supply voltage. The default is 5.0 V. Below the fuse `BODLEVEL` the
    /// chip holds in reset (§11.5). Thresholds use Table 29-12's typical
    /// `VBOT` and Table 29-11's 50 mV hysteresis.
    /// Below `VPOT` the power-on reset holds it, as [`Self::set_power_on_reset`] says.
    pub fn set_vcc(&mut self, volts: f32) {
        self.vcc_mv = (f64::from(volts) * 1000.0).round() as i32;
        self.por_low = None;
        self.bod_low = None;
        self.bod_waits = false;
        self.consider_por();
        self.consider_bod();
    }

    pub fn vcc(&self) -> f32 {
        self.vcc_mv as f32 / 1000.0
    }

    pub fn is_held_in_reset(&self) -> bool {
        self.core.is_held()
    }

    /// Whether internal reset holds the chip: either `RESET` low or brown-out holds it, or the
    /// post-reset start-up time-out is still running (DS40002061B §11.1).
    pub fn in_reset(&self) -> bool {
        self.counters_held()
    }

    /// EEPROM image.
    pub fn eeprom(&self) -> Vec<u8> {
        self.bus.eeprom_bytes()
    }

    /// Replace EEPROM. A short slice leaves the remaining bytes at `0xFF`.
    pub fn set_eeprom(&mut self, bytes: &[u8]) {
        self.bus.set_eeprom(bytes);
    }

    /// Watchdog oscillator, in hertz. The default is the typical 128 kHz.
    pub fn set_wdt_hz(&mut self, hz: u32) {
        self.bus.set_wdt_hz(hz);
    }

    /// System clock used to turn [`Cpu::set_host_serial`]'s baud into cycles.
    /// The part itself has no frequency. The default is 16 MHz.
    pub fn set_clock_hz(&mut self, hz: u32) {
        self.clock_hz = hz.max(1);
        self.bus.set_osc_hz(self.clock_hz);
    }

    /// CPU clock: the oscillator divided by `CLKPR` (§9.11). `cycles()` counts
    /// these clocks, not oscillator clocks.
    pub fn cpu_hz(&self) -> u32 {
        self.bus.cpu_hz()
    }

    /// Oscillator cycles since power-on on this timeline. A `CLKPR` division
    /// of N makes one CPU cycle N oscillator cycles.
    pub fn oscillator_cycles(&self) -> u64 {
        self.bus.oscillator_cycles(self.cycles())
    }

    pub fn clock_div(&self) -> u32 {
        self.bus.clock_div()
    }

    /// Host transmitter on `channel`'s `RXD` pin.
    ///
    /// `baud_hz` becomes `cpu_hz / baud_hz` CPU cycles per bit, rounded down,
    /// captured at this call. A later `CLKPR` write does not retune a host
    /// baud already stored. A later [`Cpu::supply`] uses `frame` instead of
    /// the USART's registers. The setting applies to the next host frame, not
    /// one already on the wire. `baud_hz` of 0 is ignored.
    pub fn set_host_serial(&mut self, channel: Channel, baud_hz: u32, frame: SerialFrame) {
        if channel != Channel::Usart0 || baud_hz == 0 {
            return;
        }
        self.host_serial = Some((baud_hz, frame));
        self.apply_host_serial();
    }

    fn apply_host_serial(&mut self) {
        let Some((baud, frame)) = self.host_serial else {
            return;
        };
        let bit_cycles = u64::from(self.cpu_hz()) / u64::from(baud);
        if bit_cycles == 0 {
            return;
        }
        let parity = match frame.parity {
            Parity::None => 0,
            Parity::Even => 1,
            Parity::Odd => 2,
        };
        self.bus
            .set_host_serial(USART0, bit_cycles, frame.data_bits, parity, frame.stop_bits);
    }
}

fn merged_status(kind: ResetKind, old: u8) -> u8 {
    match kind {
        // §11.9.1. Power-on clears the other three flags.
        ResetKind::PowerOn => PORF,
        ResetKind::External => old | EXTRF,
        ResetKind::BrownOut => old | BORF,
        ResetKind::Watchdog => old | WDRF,
    }
}

impl Cpu {
    pub fn load_words(&mut self, words: &[u16]) {
        self.core.load_words(words);
        self.watch_loaded();
    }

    /// Little-endian program image. A trailing odd byte is padded with zero.
    pub fn load_flash(&mut self, bytes: &[u8]) {
        let words = bytes
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair.get(1).copied().unwrap_or(0)]))
            .collect();
        self.core.set_flash(words);
        self.watch_loaded();
    }

    /// The checks a host turned on before it loaded the program watch this one's variables.
    fn watch_loaded(&mut self) {
        if self.bus.gaps().on {
            self.watch_gaps();
        }
    }

    pub fn reg(&self, index: u8) -> u8 {
        self.core.reg(index)
    }

    pub fn set_reg(&mut self, index: u8, value: u8) {
        self.core.set_reg(index, value);
    }

    pub fn sreg(&self) -> u8 {
        self.core.sreg()
    }

    pub fn set_sreg(&mut self, value: u8) {
        self.core.set_sreg(value);
    }

    pub fn pc(&self) -> u16 {
        self.core.pc()
    }

    pub fn cycles(&self) -> u64 {
        self.core.cycles()
    }

    /// How many `WDR` instructions have executed. This is not a reset count.
    pub fn wdr_executions(&self) -> u32 {
        self.core.wdr_executions()
    }

    pub fn is_sleeping(&self) -> bool {
        self.core.is_sleeping()
    }

    pub fn is_stopped(&self) -> bool {
        self.core.is_stopped()
    }

    pub fn unknown(&self) -> Option<u16> {
        self.core.unknown()
    }

    /// Turns on the checks for what the model does not run, for a host that hands the pads over
    /// as levels, as [`crate::Timeline`] does. From here on the chip stops at the first such
    /// instruction or setting, which [`Self::refusal`] gives, and lists in [`Self::noted`] the
    /// registers it keeps without running. A reset keeps it on.
    pub fn watch_gaps(&mut self) {
        self.bus.watch_gaps(self.core.data_end());
    }

    /// What stopped the chip: an instruction or a setting the model does not run. A run ends
    /// at the first instruction boundary it reaches after it, and steps no further. Free ops
    /// inside that run can pass it, and [`crate::Timeline`] shows nothing past it. An in-run
    /// reset keeps it.
    pub fn refusal(&self) -> Option<Refusal> {
        self.bus.refusal()
    }

    /// The first store with the stack run out of SRAM, which an in-run reset keeps.
    pub fn stack_overflow(&self) -> Option<StackOverflow> {
        self.bus.gaps().stack.sram
    }

    /// The first push over the sketch's variables, which an in-run reset keeps.
    pub fn data_overwritten(&self) -> Option<StackOverflow> {
        self.bus.gaps().stack.data
    }

    /// The registers the firmware reached that the model keeps without running, each once, in
    /// the order reached. An in-run reset keeps them.
    pub fn noted(&self) -> &[Noted] {
        &self.bus.gaps().noted
    }

    /// The oscillator cycle of a load of `ACSR` whose check waits on what the firmware does
    /// next. The chip may yet refuse at it, so a host shows nothing past it until it resolves.
    pub fn gap_pending(&self) -> Option<u64> {
        self.bus.gaps().acsr_read.map(|(_, refusal)| refusal.at)
    }

    /// Files a refusal for a word that decodes to nothing, and for a load of `ACSR` whose
    /// bound passed. Whether the chip is refused.
    #[inline(always)]
    fn gaps_due(&mut self) -> bool {
        if self.bus.gaps().on
            && (self.core.first_unknown().is_some() || self.bus.gaps().acsr_read.is_some())
        {
            self.check_gaps();
        }
        self.bus.refusal().is_some()
    }

    #[cold]
    fn check_gaps(&mut self) {
        // §37 lists the instruction set. A word outside it does nothing the datasheet names,
        // and the model runs it as a one-cycle no-op. With Optiboot selected, the boot section
        // holds erased words instead of Optiboot's binary, so a call into it (such as `do_spm`
        // at word `0x3FFE`) lands here and names Optiboot.
        if let Some((pc, cycle)) = self.core.first_unknown() {
            if self.bootloader == Bootloader::Optiboot && pc >= OPTIBOOT_WORD {
                self.bus.refuse(
                    Refused::Unsimulated {
                        peripheral: "Optiboot",
                        what: "its boot-section code (such as do_spm)",
                    },
                    cycle,
                    pc,
                );
            } else {
                self.bus.refuse(Refused::Instruction("unknown"), cycle, pc);
            }
        }
        self.bus.gap_deadline(self.cycles());
    }

    /// Plant a data-space byte without logging it.
    pub fn poke(&mut self, addr: u16, value: u8) {
        self.bus.poke(&mut self.core, addr, value);
    }

    pub fn peek(&self, addr: u16) -> u8 {
        self.bus.peek(&self.core, addr)
    }

    /// The oscillator cycle the firmware first read pin id `pin` at since the pin's drive last
    /// turned off, as far as the core has run: the first instruction since then to load its
    /// port's `PINx`, or the first cycle since then that an enabled `INTn` or `PCINTn`
    /// interrupt watched it. Each counts only while the pin is an input with its pull-up off
    /// and its digital input on. A pin whose drive is no longer off keeps the read of the
    /// stretch that just ended. [`Self::peek`] does not count.
    pub fn pin_read_at(&self, pin: u32) -> Option<u64> {
        self.bus.pin_read_at(pin)
    }

    /// The pins [`Self::pin_read_at`] is asked of, one bit per pin id, every one until this says
    /// so. A load of `PINx` that can tell nothing new of them is not looked at, so the answer for
    /// any other pin may leave a read out.
    pub fn ask_reads(&mut self, pins: u64) {
        self.bus.ask_reads(pins);
    }

    pub fn flash_word(&self, addr: u16) -> u16 {
        self.core.flash_word(addr)
    }

    /// Number of `delay()` spins recognized in the loaded image.
    #[doc(hidden)]
    pub fn spin_count(&self) -> usize {
        self.core.spin_count()
    }

    /// Every timer clock calls `step` instead of projecting `TCNT`.
    #[cfg(test)]
    pub(crate) fn arm_stepped_timers(&mut self) {
        self.bus.arm_stepped_timers();
    }

    /// `(TCNT, flag byte)` for each timer on this part.
    #[cfg(test)]
    pub(crate) fn timer_observe(&self) -> Vec<(u16, u8)> {
        self.bus.timer_observe()
    }

    /// Run until `limit` cycles have been completed, or the core stops.
    ///
    /// While sleeping with nothing pending, time jumps to the next device
    /// event, or to `limit` when that event is sooner.
    pub fn run_until(&mut self, limit: u64) {
        self.run(limit, false);
    }

    fn run(&mut self, limit: u64, until_news: bool) {
        let div = self.clock_div();
        let frames = self.bus.frames();
        let in_reset = self.counters_held();
        let mut probe = PassProbe::new();
        while self.cycles() < limit && !self.core.is_stopped() && !self.gaps_due() {
            if self.core.can_fetch() {
                if !self.run_free(limit, until_news, div, frames, &mut probe) {
                    if probe.resting() {
                        self.step();
                    } else {
                        self.step_probed(limit, &mut probe);
                    }
                }
            } else if self.core.is_held() {
                self.advance_held(limit);
                break;
            } else {
                probe.spoil();
                let before = self.cycles();
                self.coast(limit);
                if !self.core.can_fetch() && self.cycles() == before {
                    break;
                }
            }
            if until_news && (self.has_news(div, frames) || self.counters_held() != in_reset) {
                break;
            }
        }
        self.gaps_due();
    }

    /// Run `n` cycles, or until the core stops.
    ///
    /// A start-up time-out with nothing else scheduled still advances.
    pub fn run_cycles(&mut self, n: u64) {
        self.run_until(self.cycles().saturating_add(n));
    }

    /// Advance a sleeping or starting core to `limit`, the next event, or the
    /// end of the start-up delay, whichever is sooner.
    fn coast(&mut self, limit: u64) {
        if matches!(self.core.activity(), Activity::Sleep) && self.bus.sleep_wake_pending() {
            self.start_wake();
        }
        let startup_at = match self.core.activity() {
            Activity::Startup { until, .. } => until,
            _ => u64::MAX,
        };
        let counters_held = self.counters_held();
        let next = if counters_held {
            u64::MAX
        } else {
            self.bus.next_event()
        };
        let dest = limit.min(startup_at).min(next);
        if dest > self.cycles() {
            let spent = dest.wrapping_sub(self.cycles());
            self.core.advance_cycles(spent);
            if counters_held {
                self.bus.set_cycle(self.cycles());
            } else {
                self.bus.tick(spent);
            }
        }
        if self.bus.take_wdt_reset() {
            self.perform_reset(ResetKind::Watchdog, ResetWhen::Delay);
            return;
        }
        if let Activity::Startup { until, from_reset } = self.core.activity()
            && self.cycles() >= until
        {
            self.finish_startup(from_reset);
            return;
        }
        if matches!(self.core.activity(), Activity::Sleep) && self.bus.sleep_wake_pending() {
            self.start_wake();
        }
    }

    /// §11.1. Internal reset stays held through the time-out. Only the global cycle counter
    /// runs; free-running counters restart at release.
    fn counters_held(&self) -> bool {
        self.core.is_held()
            || matches!(
                self.core.activity(),
                Activity::Startup {
                    from_reset: true,
                    ..
                }
            )
    }

    fn advance_held(&mut self, limit: u64) {
        if limit > self.cycles() {
            let spent = limit.wrapping_sub(self.cycles());
            self.core.advance_cycles(spent);
            self.bus.set_cycle(self.cycles());
        }
    }

    fn start_wake(&mut self) {
        let delay = self.bus.wake_delay(self.cpu_hz());
        if delay == 0 {
            self.complete_wake();
            return;
        }
        let until = self.cycles().saturating_add(delay);
        self.core.set_activity(Activity::Startup {
            until,
            from_reset: false,
        });
    }

    fn finish_startup(&mut self, from_reset: bool) {
        if from_reset {
            self.bus.release_epoch(self.cycles());
            self.core.set_activity(Activity::Fetch);
            self.bus.arm_watchdog();
            self.start_bootloader();
            if self.booting.is_none() {
                self.start_sketch();
            }
            return;
        }
        match self.booting {
            Some(Boot::ToApp) => self.finish_bootloader(),
            Some(Boot::Wait(wait)) => self.wait_for_upload(wait),
            None => self.complete_wake(),
        }
    }

    /// The reset has released, and the reset vector is the boot section's. The bootloader runs
    /// with the clocks running, so the prescaler and the watchdog count from the release. See
    /// [`crate::boot`].
    fn start_bootloader(&mut self) {
        let boot_word = self.boot_word();
        if boot_word == 0 {
            return;
        }
        let Some(cycles) = self.bootloader.to_app(boot_word) else {
            return;
        };
        let until = if self.bus.mcusr() & EXTRF != 0 {
            // `optiboot.c` `main`: with `EXTRF` set it waits for an upload.
            self.booting = Some(Boot::Wait(Wait::START));
            let erased = cycles - OPTIBOOT_TO_APP;
            self.cycles() + erased + WAIT_FIRST
        } else {
            self.booting = Some(Boot::ToApp);
            self.cycles().saturating_add(cycles)
        };
        self.core.set_activity(Activity::Startup {
            until,
            from_reset: false,
        });
    }

    fn start_sketch(&mut self) {
        self.started = true;
        self.sketch_from = Some(self.cycles());
    }

    /// What Optiboot leaves for the sketch. Its stores, each on its own cycle counted back from
    /// the sketch's first fetch: `MCUSR = 0`, then `WDTCSR = WDCE | WDE` and `WDTCSR = 0`, which
    /// turns the watchdog off now that `WDRF` is clear, unless `WDTON` holds it on (Table 11-1).
    /// Its registers: `r1`, `r24`, `r30` and `r31` are 0, `r25` is `0x18`, and `SREG` has `Z`
    /// from the last `EOR`. Its stack: the
    /// `rcall appStart` never returns, so `SP` stays two below `RAMEND` over that return address,
    /// `0x3F05`, and the return address of `rcall watchdogConfig`, `0x3FF7`, sits below it.
    fn finish_bootloader(&mut self) {
        self.booting = None;
        self.start_sketch();
        let start = self.cycles() - OPTIBOOT_TO_APP;
        const { assert!(OPTIBOOT_MCUSR_AT < OPTIBOOT_WDCE_AT) };
        self.bus.set_mcusr(0);
        self.bus
            .write_wdtcsr(0x18, start + OPTIBOOT_WDCE_AT, start + OPTIBOOT_WDT_OFF_AT);
        for (reg, value) in [(1, 0), (24, 0), (25, 0x18), (30, 0), (31, 0)] {
            self.core.set_reg(reg, value);
        }
        // `eor r31, r31` last sets `Z` and clears `S`, `V` and `N` (DS40002198B, `EOR`).
        self.core.set_sreg(self.core.sreg() & !0x1E | 0x02);
        for (k, byte) in [0x3F, 0xF7, 0x3F, 0x05].into_iter().enumerate() {
            self.poke(RAMEND - 3 + k as u16, byte);
        }
        let sp = RAMEND - 2;
        self.poke(SPL, sp as u8);
        self.poke(SPH, (sp >> 8) as u8);
        self.core.set_activity(Activity::Fetch);
    }

    /// Makes `wait`'s access on this cycle, the cycle its instruction starts, with the bus
    /// calls `Core::step` makes for it, retires that instruction as [`Self::retire`] does, and
    /// waits for the next. The 1 s watchdog ends the wait with a reset, unless a byte reaches
    /// `getch` first.
    fn wait_for_upload(&mut self, wait: Wait) {
        use orbe_avr::Bus as _;
        let start = self.cycles();
        let access = wait.access();
        let set = match access {
            Access::Store {
                addr,
                value,
                cycles,
            } => {
                self.bus.store(&mut self.core, addr, value, cycles);
                false
            }
            Access::SetBit { addr, bit } => {
                self.bus.write_bit(&mut self.core, addr, bit, true);
                false
            }
            Access::Wdr => {
                self.bus.watchdog_reset_timer();
                false
            }
            Access::SkipIfSet { addr, bit } => self.bus.peek(&self.core, addr) & (1 << bit) != 0,
            Access::Load { addr, bit } => self.bus.load(&self.core, addr) & (1 << bit) != 0,
        };
        let stall = u64::from(self.bus.take_stall());
        let spent = access.cycles(set) + stall;
        self.core.advance_cycles(spent);
        self.bus.tick(spent);
        if self.bus.take_wdt_reset() {
            self.perform_reset(ResetKind::Watchdog, ResetWhen::Delay);
            return;
        }
        let (next, cycles) = wait.next(set).unwrap_or_else(|| {
            let what = Refused::Unsimulated {
                peripheral: "Optiboot",
                what: "the upload a byte on RXD starts after a reset from the RESET pin",
            };
            self.bus.refuse(what, self.cycles(), GETCH_WORD);
            (wait, 5)
        });
        self.booting = Some(Boot::Wait(next));
        self.core.set_activity(Activity::Startup {
            until: start + cycles + stall,
            from_reset: false,
        });
    }

    fn complete_wake(&mut self) {
        let irq = self.bus.pending_irq() != 0;
        self.bus.end_sleep();
        self.core.set_activity(Activity::Fetch);
        self.consider_bod();
        if self.core.is_held() || !irq {
            return;
        }
        if self.service_interrupt(true) {
            self.finish_step();
        }
    }

    /// External, watchdog, and power-on complete a program when `VCC` is at
    /// or above `VBOT−`. Brown-out does not. With BOD fused off there is no
    /// threshold, so a reset completes the byte.
    fn eeprom_write_survives(&self, kind: ResetKind) -> bool {
        if kind == ResetKind::BrownOut {
            return false;
        }
        self.bus
            .bod_window()
            .is_none_or(|window| self.below_bod(window) != Some(true))
    }

    fn perform_reset(&mut self, kind: ResetKind, when: ResetWhen) {
        let now = self.cycles();
        self.check_gaps();
        let gaps = self.bus.take_gaps_across_reset();
        // §8.4.2. The write finishes when VCC is still sufficient. A brown-out
        // means it was not, and the datasheet leaves that byte undefined.
        // This model keeps the old value in that case.
        if self.eeprom_write_survives(kind) {
            self.bus.commit_eeprom_pending();
        }
        let eeprom = self.bus.eeprom_bytes();
        let sram = if kind == ResetKind::PowerOn {
            None
        } else {
            Some(self.bus.sram_snapshot())
        };
        let old_flags = self.bus.mcusr();
        let fuses = self.bus.fuses().bytes;
        let vcc = self.vcc_mv;
        let (bod_low, bod_waits) = (self.bod_low, self.bod_waits);
        let reset_held = self.reset_held;
        let bod_held = self.bod_held;
        let (por_held, por_low) = (self.por_held, self.por_low);
        let wdrs = self.core.wdr_executions();
        let epochs = self.bus.epochs();
        let program = self.core.program();
        let clock = self.clock_hz;
        let bootloader = self.bootloader;
        let started = self.started;
        let host = self.host_serial;
        let asks = self.bus.asks_for_samples();
        let pins = self.bus.pin_levels();
        let off_reads = self.bus.off_reads();
        let asked = self.bus.asked_reads();
        let pads = self.bus.host_levels();
        let sent = self.bus.take_sent_across_reset();
        let i2c = self.bus.take_i2c_across_reset();
        let hold = self.bus.take_spi_hold();
        let reset_at = self.bus.oscillator_cycles(now);
        let records = self.bus.take_twi_records(reset_at);
        *self = Self::new();
        self.bus
            .set_spi_hold(hold.map(|hold| Hold::after_reset(hold, reset_at)));
        self.bus.set_twi_records(records);
        self.clock_hz = clock;
        self.bootloader = bootloader;
        self.started = started;
        self.bus.set_osc_hz(clock);
        self.bus.ask_reads(asked);
        self.vcc_mv = vcc;
        self.bod_low = bod_low;
        self.bod_waits = bod_waits;
        self.reset_held = reset_held;
        self.bod_held = bod_held;
        self.por_held = por_held;
        self.por_low = por_low;
        self.host_serial = host;
        if asks {
            self.bus.ask_for_samples();
        }
        self.bus.set_fuses(fuses);
        self.bus.set_eeprom(&eeprom);
        if let Some(bytes) = sram.as_deref() {
            self.bus.restore_sram(bytes);
        }
        self.bus.set_mcusr(merged_status(kind, old_flags));
        self.apply_host_serial();
        self.core.set_program(program);
        match when {
            ResetWhen::Restart => {
                if gaps.on {
                    self.watch_gaps();
                }
            }
            ResetWhen::Delay => {
                self.core.set_cycles(now);
                self.bus.set_cycle(now);
                self.core.set_wdr_executions(wdrs);
                self.bus.restore_epochs(epochs, now);
                self.bus.restore_sent_across_reset(sent);
                self.bus.restore_i2c_across_reset(i2c);
                self.bus.restore_gaps(gaps);
                self.begin_reset_delay();
            }
            ResetWhen::Hold => {
                self.core.set_cycles(now);
                self.bus.set_cycle(now);
                self.core.set_wdr_executions(wdrs);
                self.bus.restore_epochs(epochs, now);
                self.bus.restore_sent_across_reset(sent);
                self.bus.restore_i2c_across_reset(i2c);
                self.bus.restore_gaps(gaps);
                self.core.set_activity(Activity::Held);
            }
        }
        // A timeline restart has no previous host. An in-run reset does: what the host
        // drives stays on the pads, and ports are back at their reset level on this
        // cycle (§11.1).
        if !matches!(when, ResetWhen::Restart) {
            for (pin, level) in pads.into_iter().enumerate() {
                if level != Level::Released {
                    self.bus.drive_pin(pin as u32, level);
                }
            }
            self.bus.note_reset_pins(pins, now);
            self.bus.carry_off_reads(off_reads);
        }
    }

    /// The power-on reset is active whenever `VCC` is below `VPOT`, and holds the chip from
    /// there without delay (§11.3). It sets `PORF` and clears the other flags (§11.9.1), so a
    /// `RESET` that read low only because the chip had no supply, or a brown-out on the way
    /// down, leaves no flag.
    fn consider_por(&mut self) {
        let below = self.por_low.or_else(|| {
            let (low, high) = POWER_ON_WINDOW_MV;
            match self.vcc_mv {
                mv if mv < i32::from(low) => Some(true),
                mv if mv > i32::from(high) => Some(false),
                _ => None,
            }
        });
        match (self.por_held, below) {
            (false, Some(true)) => {
                self.por_held = true;
                self.perform_reset(ResetKind::PowerOn, ResetWhen::Hold);
                self.bod_held = false;
            }
            (true, Some(false)) => {
                self.por_held = false;
                self.leave_power_on_reset();
            }
            _ => {}
        }
    }

    /// `VCC` rose through `VPOT`. A reset source still active here is a reset of its own and
    /// sets its flag (§11.2, §11.9.1): `RESET` below its threshold holds the chip as an
    /// external reset (Figure 11-3), and `VCC` short of `VBOT+` with brown-out on holds it as a
    /// brown-out reset, which ends only at `VBOT+` (§11.5). With neither, the delay counter
    /// starts here (§11.3, Figure 11-2).
    fn leave_power_on_reset(&mut self) {
        let mut flags = self.bus.mcusr();
        if self.reset_held {
            flags |= EXTRF;
        }
        let brown_out = self
            .bus
            .bod_window()
            .is_some_and(|window| self.below_bod(window) != Some(false));
        if brown_out {
            self.bod_held = true;
            flags |= BORF;
        }
        self.bus.set_mcusr(flags);
        if !self.reset_held && !brown_out {
            self.begin_reset_delay();
        }
    }

    fn consider_bod(&mut self) {
        if self.por_held {
            return;
        }
        if self.core.is_sleeping() && self.bus.bod_off_in_sleep() {
            return;
        }
        let Some(window) = self.bus.bod_window() else {
            return;
        };
        match (self.bod_held, self.below_bod(window)) {
            (false, Some(true)) if !self.bod_waits => {
                self.bod_held = true;
                self.perform_reset(ResetKind::BrownOut, ResetWhen::Hold);
            }
            (true, Some(false)) => {
                self.bod_held = false;
                if !self.reset_held {
                    self.begin_reset_delay();
                }
            }
            _ => {}
        }
    }

    /// `VCC` against `VBOT-` and `VBOT+`: `Some(true)` below the window, `Some(false)` above
    /// it, `None` inside it.
    fn below_bod(&self, (low, high): (u16, u16)) -> Option<bool> {
        self.bod_low.or_else(|| match self.vcc_mv {
            mv if mv < i32::from(low) => Some(true),
            mv if mv > i32::from(high) => Some(false),
            _ => None,
        })
    }

    fn begin_reset_delay(&mut self) {
        let extra = self.bus.reset_delay(self.cpu_hz());
        let until = self.cycles().saturating_add(extra);
        self.core.set_activity(Activity::Startup {
            until,
            from_reset: true,
        });
    }

    /// Runs one instruction, or enters the interrupt pending at the boundary the core sits on.
    ///
    /// A flag a host [`Self::poke`] raised between two steps is pending at that boundary, so the
    /// entry comes first, as in a run (§7.7.1). After `SEI` or `RETI` one instruction still runs
    /// before it (§7.7).
    #[inline(always)]
    pub fn step(&mut self) {
        if self.core.is_stopped() || self.gaps_due() {
            return;
        }
        if !self.core.can_fetch() {
            self.step_halted();
            return;
        }
        if self.bus.pending_irq() != 0 && self.take_boundary_interrupt() {
            return;
        }
        let before = self.core.cycles();
        self.core.step(&mut self.bus);
        let spent = self.core.cycles().wrapping_sub(before);
        self.retire(spent);
        self.gaps_due();
    }

    /// [`Self::step`] inside a run, with `probe` watching the op. At the boundary before it, a
    /// pass the probe found repeats is skipped up to `limit` or the next event, as a free run
    /// skips one.
    #[inline(always)]
    fn step_probed(&mut self, limit: u64, probe: &mut PassProbe) {
        if self.core.is_stopped() || self.gaps_due() {
            return;
        }
        if self.bus.pending_irq() != 0 {
            // An entry pushes through the bus the probe does not watch.
            probe.spoil();
            if self.take_boundary_interrupt() {
                return;
            }
        }
        // An `ACSR` read waits on a deadline that moves with the cycle.
        if !self.bus.quiet() || self.bus.gaps().acsr_read.is_some() {
            probe.spoil();
        }
        let room = self.bus.next_event().saturating_sub(self.bus.cycle());
        let bound = limit.min(self.core.cycles().saturating_add(room));
        let skipped = probe.visit(&mut self.core, &self.bus, bound);
        if skipped != 0 {
            self.bus.pass(skipped);
        }
        let before = self.core.cycles();
        self.core.step(&mut probe.bus(&mut self.bus));
        // An op that reaches the bound fires an event, and one that leaves an interrupt pending
        // may enter it on retiring.
        if self.core.cycles() >= bound || self.bus.pending_irq() != 0 {
            probe.spoil();
        }
        let spent = self.core.cycles().wrapping_sub(before);
        self.retire(spent);
        self.gaps_due();
    }

    /// Runs free ops, steady loads and idle stores from here while the bus is quiet and no
    /// interrupt can be taken. Returns `true` when it retired an op that reached `limit` or the
    /// next event, and `false` before any other op, which the caller steps. `probe` sees the
    /// projected loads, which a later pass can read otherwise.
    #[inline(always)]
    fn run_free(
        &mut self,
        limit: u64,
        until_news: bool,
        div: u32,
        frames: u64,
        probe: &mut PassProbe,
    ) -> bool {
        let irq_open = self.bus.pending_irq() != 0 && self.core.interrupts_enabled();
        if irq_open || !self.bus.quiet() || (until_news && self.has_news(div, frames)) {
            return false;
        }
        let start = self.core.cycles();
        let room = self.bus.next_event().saturating_sub(self.bus.cycle());
        let bound = limit.min(start.saturating_add(room));
        let bus = probe.bus(&mut self.bus);
        let last = self.core.run_free(&bus, bound);
        if last.is_none() {
            self.core.skip_spin_at(&bus, bound);
        }
        let passed = self.core.cycles().wrapping_sub(start);
        match last {
            None => {
                self.bus.pass(passed);
                false
            }
            Some(spent) => {
                probe.spoil();
                self.bus.pass(passed.wrapping_sub(spent));
                self.retire(spent);
                true
            }
        }
    }

    /// The bus side of an instruction that took `spent` cycles: the devices, then a `SLEEP`, a
    /// watchdog reset, or an interrupt.
    #[inline(always)]
    fn retire(&mut self, spent: u64) {
        // `SLEEP` has already set `Core::sleeping`. A watchdog reset is
        // reported only when `tick` took its slow path and fired the event.
        let watchdog = self.bus.tick(spent);
        if watchdog || self.core.is_sleeping() || self.core.is_stopped() {
            self.finish_step();
            return;
        }
        if self.bus.pending_irq() == 0 {
            return;
        }
        if self.service_interrupt(false) {
            self.finish_step();
        }
    }

    /// Sleep, reset start-up, or a held reset. Kept off the fetch path.
    #[inline(never)]
    fn step_halted(&mut self) {
        if self.core.is_held() {
            return;
        }
        let target = match self.core.activity() {
            Activity::Startup { until, .. } => until,
            _ => self.cycles().saturating_add(1),
        };
        self.coast(target);
    }

    /// A `SLEEP`, a watchdog reset, or a core that stopped inside the instruction.
    #[inline(never)]
    fn finish_step(&mut self) {
        if self.bus.take_sleep_arm() && !self.bus.begin_sleep() {
            // Table 10-2 marks `SM` 100 and 101 reserved, so no sleep mode says what the chip
            // does. `SLEEP` is one word and one cycle.
            self.core.set_activity(Activity::Fetch);
            let (cycle, pc) = (
                self.cycles().saturating_sub(1),
                self.core.pc().wrapping_sub(1),
            );
            self.bus.refuse(Refused::Sleep, cycle, pc);
        }
        if self.bus.take_wdt_reset() {
            self.perform_reset(ResetKind::Watchdog, ResetWhen::Delay);
            return;
        }
        if self.core.is_stopped() {
            return;
        }
        if self.core.is_sleeping() {
            if self.bus.sleep_wake_pending() {
                self.start_wake();
            }
            return;
        }
        if self.bus.pending_irq() == 0 {
            return;
        }
        if self.service_interrupt(false) {
            self.finish_step();
        }
    }

    /// Enters the interrupt pending at this boundary, by vector. Whether the core advanced.
    fn take_boundary_interrupt(&mut self) -> bool {
        let before = self.cycles();
        if self.service_interrupt(false) {
            self.finish_step();
        }
        self.cycles() != before
    }

    /// `true` when the entry cycles fired a watchdog reset.
    #[inline]
    fn service_interrupt(&mut self, from_sleep: bool) -> bool {
        if self.core.irq_delay_pending() || !self.core.interrupts_enabled() {
            return false;
        }
        let lines = self.bus.pending_irq();
        if lines == 0 {
            return false;
        }
        let Some((number, word)) = irq::select(lines, VECTORS.len()) else {
            return false;
        };
        let cycles = irq::entry_cycles(IRQ_CYCLES, from_sleep);
        self.bus.ack_irq(number);
        self.core.enter_interrupt(&mut self.bus, word, cycles);
        self.bus.tick(cycles)
    }

    pub fn take_pin(&mut self) -> Option<PinReport> {
        self.bus.take_pin()
    }

    /// Pin reports dropped because the queue was full.
    pub fn pin_overflow(&self) -> u64 {
        self.bus.pin_overflow()
    }

    /// Level of every pin. [`Level::Released`] is floating. A pull-up reads high.
    pub fn pin_levels(&self) -> PinLevels {
        self.bus.pin_levels()
    }

    /// Drive `pin` ([`crate::Port::pin_id`]) from the host at the current cycle.
    ///
    /// [`Level::Released`] is high-Z. A released input with its pull-up on reads
    /// high. A released input with no pull-up reads low; that level is undefined
    /// on the die (DS40002061B Table 14-1).
    pub fn drive_pin(&mut self, pin: u32, level: Level) {
        self.bus.drive_pin(pin, level);
    }

    /// Analog voltage on `pin` ([`crate::Port::pin_id`]) at the current cycle.
    ///
    /// The same pad feeds the digital input. At `VCC` = 5.0 V, Table 30-1 gives
    /// `VIL` max = 1.5 V and `VIH` min = 3.0 V. Between those, the previous
    /// level holds. A later [`Self::drive_pin`] replaces this voltage, and a
    /// later call here replaces a digital drive.
    pub fn set_voltage(&mut self, pin: u32, volts: f32) {
        self.bus
            .set_pin_voltage(pin, crate::analog::microvolts(volts));
    }

    /// Voltage on an ADC channel. Channels with a pad (ADC0–ADC5 on the 328P)
    /// are the same wire as [`Self::set_voltage`]. ADC6 and ADC7 have no digital pad.
    pub fn set_channel_voltage(&mut self, channel: u8, volts: f32) {
        self.bus
            .set_channel_voltage(channel, crate::analog::microvolts(volts));
    }

    /// `AVCC`, default 5.0 V. `REFS` = `01` uses this (§24.9.1, Table 24-3).
    pub fn set_avcc(&mut self, volts: f32) {
        self.bus.set_avcc(crate::analog::microvolts(volts));
    }

    /// `AREF`, default 5.0 V. An unset `AREF` is this default, not a floating
    /// node. `REFS` = `00` uses it.
    pub fn set_aref(&mut self, volts: f32) {
        self.bus.set_aref(crate::analog::microvolts(volts));
    }

    /// Temperature in °C for the §24.8 sensor. The mapping is Table 24-2's
    /// typical column, not a calibrated offset. The default is 25 °C.
    pub fn set_temperature_c(&mut self, celsius: f32) {
        self.bus
            .set_temperature_milli(crate::analog::millidegrees(celsius));
    }

    /// §24.6. Called after ADC noise reduction has halted the CPU.
    /// Starts one conversion when `ADEN` is set, the ADC is idle, and
    /// auto-trigger is off. This call does not enter sleep.
    pub(crate) fn adc_noise_reduction(&mut self) {
        self.bus.adc_noise_reduction();
    }

    /// While `running` is false, edge detectors that need the I/O clock do not
    /// sample (DS40002061B §13, §16.6.1, §17.3). Sleep modes that stop `clkI/O`
    /// call this.
    pub(crate) fn set_io_clock_running(&mut self, running: bool) {
        self.bus.set_io_clock_running(running);
    }

    /// Queue `bytes` on `channel`.
    ///
    /// On a USART channel the bytes are a waveform on `RXD`, starting at the
    /// current cycle. See [`Channel::Usart0`].
    pub fn supply(&mut self, channel: SupplyChannel, bytes: &[u8]) {
        match channel {
            SupplyChannel::Usart0 => self.bus.supply_usart(USART0, bytes),
        }
    }

    /// Arm a host master at cycle `at`. Returns immediately.
    ///
    /// `true` when the transfer is armed. `false` when `bytes` is empty or a
    /// transfer is already active. A `false` return changes nothing. `at` in the past starts at the current cycle.
    ///
    /// The host drives `SS`, `SCK`, and `MOSI` through the same pad events as
    /// [`Cpu::drive_pin`]. `SS` goes low at `at` and high one cycle after the
    /// last SCK edge. Each MISO byte is taken from [`Channel::SpiHostMaster`]
    /// at that frame's last SCK edge.
    ///
    /// `clock.period` is the SCK period in CPU cycles. §19.2 asks each half
    /// to be longer than two CPU cycles, so 8 is the shortest square wave
    /// that satisfies it. The model still samples a faster clock.
    #[must_use = "false leaves the current transfer unchanged"]
    pub fn queue_spi_master(&mut self, at: u64, bytes: &[u8], clock: SpiClock) -> bool {
        let at = at.max(self.cycles());
        self.bus
            .arm_host_spi(at, bytes, clock.period, clock.mode, clock.lsb_first)
    }

    /// Arms the SPI master to shift each master byte with `SCK` and `MOSI` held, for a host
    /// that knows every part on those pins takes the bytes as a target reads them. `cs` holds
    /// the id of each pin whose low selects a target, and `tied` says a target has its `CS`
    /// tied, so it takes the bytes no pin selects too. A byte holds only as the SPI module says.
    /// `reads` has a bit for the id of each pin of `cs` whose target answers on `MISO`. The host
    /// takes each byte under one at its `SPIF`, and hands back what the target shifted out before
    /// the core runs on. Empty `cs` with `tied` false disarms it. Every reset keeps the arming and
    /// the held bytes not yet taken.
    pub fn hold_spi(&mut self, cs: &[u32], tied: bool, reads: u64) {
        let hold = (!cs.is_empty() || tied).then(|| Box::new(Hold::new(cs, reads)));
        self.bus.set_spi_hold(hold);
    }

    /// Arms the SPI master to shift each master byte with `SCK` and `MOSI` held, for a host
    /// that knows every part on those pins is a shift register that takes each clock whatever
    /// its `CS` reads, as a MAX7219 does, so every byte reaches it. `latch` holds the id of each
    /// pin on its `CS`, a latch whose rise takes what it holds. A byte holds only as the SPI
    /// module says, and a store that moves a latch pin while a held byte shifts is refused, since
    /// the targets would latch part of a byte. Every reset keeps the arming.
    ///
    /// `draws` says whether `SCK` and `MOSI` each feed a load that draws from the chip's supply
    /// at one level, such as a board's LED. The module then says, from the start of each held
    /// byte to its `SPIF`, how much more of the time each would spend high on its edges than
    /// at the level it holds, which [`Cpu::take_spi_share`] hands over. At each held byte's
    /// `SPIF`, `MOSI` takes the byte's last bit, as its edges leave it, which the timeline shows
    /// from its next stop.
    pub fn hold_shift_spi(&mut self, latch: &[u32], draws: [bool; 2]) {
        self.bus
            .set_spi_hold(Some(Box::new(Hold::latching(latch, draws))));
    }

    /// Files a refusal a host found in a pin report of CPU cycle `cycle`, at instruction `pc`,
    /// where the core sat past it.
    pub(crate) fn refuse_at(&mut self, what: Refused, cycle: u64, pc: u16) {
        self.bus.refuse(what, cycle, pc);
    }

    /// The oldest change of the shares [`Cpu::hold_shift_spi`] asked for that the host has not
    /// taken: from an oscillator cycle on, how much more of the time `SCK` and `MOSI` would
    /// each spend high on their edges than at the level they hold, from -1 to 1.
    pub(crate) fn take_spi_share(&mut self) -> Option<(u64, [f64; 2])> {
        self.bus.take_spi_share()
    }

    /// What the target shifted out beside the held byte that just ended.
    pub(crate) fn spi_answered(&mut self, byte: u8) {
        self.bus.spi_answered(byte);
    }

    /// The pin id of the SPI module's `MOSI`.
    pub(crate) fn spi_mosi(&self) -> Option<u32> {
        self.bus.spi_mosi()
    }

    /// The oldest master byte the SPI module shifted with its pins held that the host has not
    /// taken, at its `SPIF`.
    pub(crate) fn take_held_spi(&mut self) -> Option<HeldByte> {
        self.bus.take_held()
    }

    /// The oscillator cycle the SPI byte under way with its pins held started at, if one is.
    pub(crate) fn held_spi_since(&self) -> Option<u64> {
        self.bus.held_spi_since()
    }

    /// The oscillator's frequency, as [`Cpu::set_clock_hz`] set it.
    pub(crate) fn clock_hz(&self) -> u32 {
        self.clock_hz
    }

    /// Pin `pin` changed at oscillator cycle `at`: a held SPI byte under way that started
    /// before it with `pin` as its chip select reaches no target.
    pub(crate) fn tear_held_spi(&mut self, pin: u32, at: u64) {
        self.bus.tear_held_spi(pin, at);
    }

    /// The next byte the model delivered on `channel`, and its cycle.
    ///
    /// A USART byte's cycle is the end of its last stop bit. [`Channel::Spi`] is a master
    /// chip's MOSI byte at `SPIF`. [`Channel::SpiHostMaster`] is the MISO byte
    /// a host master sampled, at that frame's last SCK edge. `None` when the
    /// queue is empty.
    pub fn take(&mut self, channel: Channel) -> Option<(u8, u64)> {
        match channel {
            Channel::Usart0 => self.bus.usart_mut(USART0)?.take_at(),
            Channel::Spi => self.bus.take_spi(),
            Channel::SpiHostMaster => self.bus.take_spi_host_master(),
        }
    }

    /// The next asynchronous frame a USART sent whose last stop bit ended at or before
    /// oscillator cycle `through`. [`Self::take`] on [`Channel::Usart0`] pops the same queue.
    /// This one drops each Master SPI mode byte ahead of the frame, and stops at the first entry
    /// that ended after `through`. An in-run reset keeps the frames that ended at or before its
    /// cycle and drops the one on the wire. A power-on reset keeps none.
    pub fn take_sent(&mut self, through: u64) -> Option<Sent> {
        self.bus.take_sent(through)
    }

    /// The next TWI phase the master finished, at any cycle.
    pub fn take_i2c(&mut self) -> Option<crate::I2cStamp> {
        self.bus.take_i2c(u64::MAX)
    }

    /// Arms the TWI to run its bus as records, held to `hold`, or disarms it with `None`. The
    /// TWI runs its bit table as before and moves no pad. A reset keeps the arming.
    pub fn hold_i2c(&mut self, hold: Option<orbe_mcu::I2cHold>) {
        let rec = hold.map(|hold| Box::new(crate::periph::twi::Records::new(hold, self.clock_hz)));
        self.bus.set_twi_records(rec);
    }

    /// The records of the TWI [`Cpu::hold_i2c`] armed.
    pub(crate) fn i2c_records_mut(&mut self) -> &mut crate::periph::twi::Records {
        self.bus.i2c_records_mut()
    }

    /// See [`Twi::lose_target`](crate::periph::twi::Twi::lose_target).
    pub(crate) fn lose_i2c_target(&mut self, at: u64, address: u8) -> bool {
        (self.bus.twi_mut()).is_some_and(|twi| twi.lose_target(at, address))
    }

    /// The TWI.
    pub(crate) fn twi(&self) -> &crate::periph::twi::Twi {
        self.bus.twi().expect("a chip with a TWI")
    }

    /// Whether the SPI module drives `SCK` and `MOSI` as a master now, with `SPE` and `MSTR`
    /// set. Otherwise they are plain port pins.
    pub fn spi_drives_pins(&self) -> bool {
        self.bus.spi_drives_pins()
    }

    /// Whether a peripheral drives pin id `pin` now in place of its port bit, such as the SPI
    /// master on `SCK`, a timer's compare output or the USART's `TXD`.
    pub(crate) fn peripheral_drives(&self, pin: u32) -> bool {
        self.bus.peripheral_drives(pin)
    }

    /// Whether the TWI, with `TWEN` set, runs its bus as records now.
    pub fn i2c_open(&self) -> bool {
        self.bus.twi_open()
    }

    pub fn runs_i2c_records(&self) -> bool {
        self.bus.twi_runs_records()
    }

    /// Whether the supply a bus of records waits for is there, and the cycles it takes to settle.
    pub(crate) fn i2c_supply(&self) -> Option<(bool, u64)> {
        self.bus.i2c_supply()
    }

    /// The oscillator cycle of the TWI's first record not taken.
    pub(crate) fn i2c_record_due(&self) -> Option<u64> {
        self.bus.i2c_record_due()
    }

    /// See [`crate::periph::twi::Twi::cut_from`].
    pub(crate) fn cut_i2c_from(&mut self, floor: u64) {
        self.bus.cut_twi_from(floor);
    }

    /// The TWI's records that end at or before oscillator cycle `through`.
    pub(crate) fn take_i2c_records(&mut self, through: u64) -> Vec<crate::periph::twi::I2cOut> {
        self.bus.take_i2c_records(through)
    }

    /// The targets' answer to the TWI's record that reads, the ACK in bit 0 after a byte it
    /// wrote, or the byte it reads.
    pub(crate) fn i2c_answered(&mut self, byte: u8) {
        self.bus.i2c_answered(byte);
    }

    /// The next TWI phase that ended at or before oscillator cycle `through`. An in-run reset
    /// keeps the phases that ended and drops the one on the bus. A power-on reset keeps none.
    pub fn take_i2c_through(&mut self, through: u64) -> Option<crate::I2cStamp> {
        self.bus.take_i2c(through)
    }
}

#[cfg(test)]
impl Cpu {
    pub(crate) fn raise_irq_at(&mut self, vector: u8, at_cycle: u64) {
        self.bus.raise_irq_at(vector, at_cycle);
    }

    pub(crate) fn irq_acked(&self, vector: u8) -> bool {
        self.bus.irq_acked(vector)
    }

    pub(crate) fn peripheral_cycles(&self) -> u64 {
        self.bus.peripheral_cycles()
    }
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{Cpu, ResetKind};
    use crate::Level;

    #[test]
    fn a_clone_and_a_reset_share_the_flash() {
        let mut cpu = Cpu::new();
        cpu.load_flash(&[0; 2048]);
        let copy = cpu.clone();
        assert!(cpu.core.shares_image(&copy.core));
        cpu.reset_as(ResetKind::Watchdog);
        assert!(cpu.core.shares_image(&copy.core));
    }

    /// §11.1. No device event fires while reset holds the core, through the hold and the
    /// start-up time-out after it. A pin that moves every cycle keeps exactly two samples
    /// waiting, the synchronizer's two stages, and a sample not yet due stays.
    #[test]
    fn a_pin_that_moves_while_reset_is_held_keeps_two_samples_waiting() {
        let mut cpu = Cpu::new();
        cpu.pull_reset();
        for held in [true, false] {
            if !held {
                cpu.release_reset();
            }
            for n in 0..80 {
                cpu.run_until(cpu.cycles() + 1);
                cpu.drive_pin(18, if n % 2 == 0 { Level::High } else { Level::Low });
            }
            assert!(cpu.counters_held(), "reset holds the core, held {held}");
            let waiting = cpu.bus.extint_waiting();
            assert_eq!(waiting, 2, "samples wait, held {held}");
        }
    }
}
