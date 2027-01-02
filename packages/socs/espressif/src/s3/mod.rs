//! The ESP32-S3 as one Xtensa LX7 core on its internal SRAM and RTC memory, with GPIO, IO_MUX
//! and the GPIO matrix, the interrupt matrix, SYSTIMER, the watchdogs, the timer groups' general
//! timers, the hardware RNG, the USB Serial/JTAG
//! console, UART0, UART1, UART2, SPI2, RMT, and for a chip booted from flash the mask ROM, the
//! flash behind SPI1 and the MMU, and the registers the boot path reads.
//!
//! The chip starts in one of two ways. [`Esp32s3::new`] starts it as a bare-metal ELF leaves it:
//! the segments in SRAM, the PC at the entry, the core's reset state otherwise, no ROM and no
//! flash, and the CPU on the 40 MHz crystal. [`Esp32s3::boot`] starts it as the board's
//! bootloader leaves an ESP-IDF app at its entry, from the captured state in `boot`. Every
//! peripheral counts the 480 MHz [`Tick`]s of `clock`, and the CPU's cycles map to ticks through
//! the clock `SYSTEM_SYSCLK_CONF_REG` and `SYSTEM_CPU_PER_CONF_REG` pick.
//!
//! The 512 KB SRAM shows through two windows: from `0x4037_0000` on the instruction bus, and
//! from `0x3fc8_8000` on the data bus, 32 KB into it. The core fetches through the first, the
//! ROM, the instruction cache window and RTC fast memory. It loads from every memory, and stores
//! to SRAM, RTC memory and the peripherals. Through the instruction bus only an aligned word goes: a
//! byte or halfword raises `LoadStoreError`, and an unaligned access `LoadStoreAlignment`, as
//! the board does. A load or store anywhere else outside the peripherals raises
//! `LoadStoreError`. A fetch from anywhere else ends the run.
//!
//! A peripheral register the model does not keep, in a block it runs, reads 0 and drops writes.
//! [`Esp32s3::unmodeled`] lists each one the firmware touched, with the first access's cycle and
//! PC. That access stops the core once, so the timeline can read the PC, and then runs again. An
//! access to such a register in a block the model does not simulate ends the run, naming the
//! block, as `blocks` says. A byte or halfword
//! access to a kept register reads or merges into its word.

mod aes;
mod analog;
mod app;
mod blocks;
mod boot;
mod bridge;
mod calibration;
pub(crate) mod clock;
pub(crate) mod code;
mod cores;
mod curve;
mod draw;
#[cfg(test)]
mod edges;
mod efuse;
mod events;
mod extmem;
pub(crate) mod fixed;
pub(crate) mod flash;
mod gates;
mod gdma;
mod gpio;
pub(crate) mod i2c;
mod icache;
mod image;
mod keys;
mod ledc;
mod matrix;
pub(crate) mod mcpwm;
mod pcnt;
mod psram;
mod rmt;
pub(crate) mod rng;
mod rom;
pub(crate) mod rsa;
mod rtc_io;
mod sar;
mod sha;
mod sleep;
mod soc;
pub(crate) mod spi1;
mod spi2;
mod timers;
mod tsens;
mod uart;
mod usb;
pub(crate) mod wifi;

use std::collections::VecDeque;
use std::sync::Arc;

use orbe_mcu::Place;
use orbe_xtensa::{Cause, Core, Stop, Unimplemented, Width};

use boot::Start;
use clock::{CpuClock, Source, XTAL};
use cores::Cores;
use flash::Flash;
use gpio::PADS;
use soc::{Ending, Soc};
use timers::{Action, Expiry, Watchdogs};

use crate::sleep::{Next, Sleeping};

pub use boot::Segment;
pub use bridge::{Bridge, PINS};
pub use clock::{TICK_HZ, Tick};
pub use cores::CoreId;
pub use draw::{Load, Modulation, Speed};
pub use efuse::EfuseSet;
pub use gpio::{PadDrive, Whole};
pub use image::{App, FlashSize, ImageRule};
pub use psram::PsramKind;
pub use rmt::{Flight, Train};

/// What a chip was still sending at a cut.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InFlight {
    /// The part of channel 0's RMT transmission that had started.
    pub train: Option<Flight>,
    /// The SPI2 then SPI3 transfers that had started and not ended, whole, each host's in the
    /// order they started.
    pub transfers: Vec<Transfer>,
}
pub use spi1::FlashRefusal;
pub use spi2::{Pads, Phase, Setting, Transfer};
pub use timers::{Reset, Watchdog};

/// Supply voltage the chip's brown-out detector finds too low, at or below it (volts).
///
/// ESP32-S3 Series Datasheet v2.2 Section 2.5.3 lists the brown-out detector as a chip reset
/// source without a numeric trip table or hysteresis figure, and ESP32-S3 Technical Reference
/// Manual v1.8 likewise publishes no numeric brown-out hysteresis. ESP-IDF v5.5.5
/// (`CONFIG_ESP_BROWNOUT_DET_LVL_SEL_7`, the default brown-out detector level) places the
/// ESP32-S3 brown-out threshold at 2.44 V. The model takes any level a program picks as this one.
pub const BROWN_OUT_V: f64 = 2.44;

/// Supply voltage at or below which the chip is off and forgets its memory (volts). Neither the
/// datasheet nor TRM v1.8 gives one, so it is the classic ESP32's.
pub const MIN_SUPPLY_V: f64 = 2.3;

/// Minimum recommended operating supply voltage `VDD` (volts).
///
/// ESP32-S3 Series Datasheet v2.2 Section 5.2, Table 5-2 (Recommended Operating Conditions)
/// specifies `VDDA`, `VDD3P3`, `VDD3P3_RTC` and `VDD3P3_CPU` from 3.0 V (min) to 3.6 V (max),
/// 3.3 V typical. Because neither the datasheet nor TRM v1.8 gives a numeric brown-out release
/// hysteresis, the supply watch requires `V(VCC) - V(GND)` to reach 3.0 V to power on or to
/// count as returned after a brown-out.
pub const OPERATING_SUPPLY_MIN_V: f64 = 3.0;

/// A window onto SRAM: its bus addresses, and where in SRAM it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub start: u32,
    pub end: u32,
    pub offset: u32,
    /// Whether the core fetches through it.
    pub code: bool,
}

/// The instruction-bus window, then the data-bus window.
pub const RAM: [Window; 2] = [
    Window {
        start: 0x4037_0000,
        end: 0x403e_0000,
        offset: 0,
        code: true,
    },
    Window {
        start: 0x3fc8_8000,
        end: 0x3fd0_0000,
        offset: 0x8000,
        code: false,
    },
];

/// A PC and the core whose PC it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pc {
    pub core: CoreId,
    pub pc: u32,
}

/// Why a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The next instruction of this core needs behavior the core does not model.
    Unsupported(CoreId, Unimplemented),
    /// A core fetched outside the instruction window, at this PC.
    UnmappedFetch(Pc),
    /// A core reached a jump to itself at this PC that nothing can take it out of.
    Halted(Pc),
    /// A watchdog's stage ran out and reset the CPU, the system or the RTC domain.
    Watchdog {
        watchdog: Watchdog,
        stage: u8,
        reset: Reset,
    },
    /// The store at this PC started an SPI2 or SPI3 transfer with a setting the model does not
    /// run.
    Setting(&'static str, Setting, Pc),
    /// The store at this PC started an eFuse program command, which would burn eFuses.
    EfuseProgram(Pc),
    /// The store at this PC sent the flash a command the model refuses.
    FlashCommand(FlashRefusal, Pc),
    /// The store at this PC took this pad of the flash, GPIO27 to GPIO32, for another use.
    FlashPin(u8, Pc),
    /// The store at this PC picked a CPU clock the model does not run: the RC fast clock, or a
    /// reserved setting.
    Clock(Pc),
    /// The store at this PC reset the chip for this cause.
    FaultRestart(ResetCause, Pc),
    /// The store at this PC set something the model does not run.
    Refused(Refused, Pc),
    /// The load at `pc` read `address` in a cache window, where the MMU maps no flash.
    UnmappedLoad { address: u32, pc: Pc },
    /// The load or store at `pc` accessed `address` past the end of the 8 MB PSRAM.
    PsramPastEnd { address: u32, write: bool, pc: Pc },
}

/// What the program on a core crashed with, as its panic handler took it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrashKind {
    /// The core raised this exception, and no handler returned from it.
    Exception(Cause),
    /// FreeRTOS's data breakpoint at the end of a task's stack.
    StackCanary,
    /// Another debug exception.
    Debug,
    /// Interrupts were off for too long.
    InterruptWatchdog,
    /// A task did not let the idle task run for too long.
    TaskWatchdog,
    /// The panic handler ran, and left no other sign.
    Panic,
}

/// A crash of the program: when its panic handler stalled the other CPU, on which core, and the
/// PC it crashed at, where the core holds one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crash {
    pub at: Tick,
    pub core: CoreId,
    pub kind: CrashKind,
    pub pc: Option<u32>,
}

/// Why firmware reset the chip, when the reset ends the run: the cause ESP-IDF records in
/// `RTC_CNTL_STORE6_REG` before the reset, or none the model can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetCause {
    Panic,
    InterruptWatchdog,
    TaskWatchdog,
    Watchdog,
    Brownout,
    Unreadable,
}

/// A write that sets something the model does not run, which ends the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// An interrupt enable of this peripheral, whose interrupt the model never raises.
    Interrupt(&'static str),
    /// A setting of this peripheral, by name, that the model does not run.
    Register(&'static str, &'static str),
    /// An access to a register of this block, which the model does not simulate, and the
    /// words that say what the block is.
    Unsimulated(&'static str, &'static str),
}

/// Where a run stopped before its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halt {
    /// At `at` a pad's drive changed, a record ended, an ADC conversion samples its pad, a
    /// UART byte's stop bit ended, the host finished reading a USB Serial/JTAG packet, or
    /// several of these. A record is an SPI2 transfer, an LEDC update that took effect on a pad
    /// with a net, an RMT transmission or a Wi-Fi frame. [`Esp32s3::drive`] gives the new
    /// drives, [`Esp32s3::take_transfers`], [`Esp32s3::take_duties`] and
    /// [`Esp32s3::take_trains`] the records, `take_aired` the frame, and [`Esp32s3::sample`]
    /// takes the pads' voltages at `at` before the chip runs on.
    Change {
        at: Tick,
        image: bool,
        record: bool,
        sample: bool,
    },
    /// The LEDC updates or MCPWM events that took effect at `at` moved a pad's drive, after the
    /// `Change` at `at` that holds any records. [`Esp32s3::drive`] gives the new drives.
    Moved(Tick),
    /// The digital core goes down at this tick, for a deep sleep or a reset of its own, and the
    /// chip runs on once `go_down` has it there.
    Down(Tick),
    /// The run ended at this tick. The chip runs no further.
    Fault(Tick, Fault),
}

impl Halt {
    pub fn at(self) -> Tick {
        match self {
            Halt::Change { at, .. } | Halt::Moved(at) | Halt::Down(at) | Halt::Fault(at, _) => at,
        }
    }
}

/// An LEDC update that took effect at `at`, or a route that put a netted pad on a channel at
/// `at`: `pad` sends `duty`. Every netted pad that carries the channel gets its own record, and
/// an inverted pad's duty is the steps the channel does not send. `duty` is `None` when a route
/// took `pad` off the channel at `at`, so the pad is a plain level again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Duty {
    pub at: Tick,
    pub pad: u8,
    pub duty: Option<orbe_model::Duty>,
}

/// The first access to a peripheral register the model does not keep, or the first write that
/// changes a register whose effect it does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touch {
    pub at: Tick,
    pub pc: Pc,
    pub write: bool,
    /// The model keeps the register's word and does not run what the write does.
    pub kept: bool,
}

impl Touch {
    /// The register as its block and offset, such as `TIMG0+0x24`.
    pub fn register(address: u32) -> String {
        blocks::name(address)
    }
}

/// What a chip booted from flash starts from: the ROM ELF, the whole flash, and the app image
/// the bootloader would pick there, as its entry and segments.
pub struct Boot<'a> {
    pub rom: &'a [u8],
    pub flash: Arc<[u8]>,
    pub entry: u32,
    pub segments: &'a [Segment],
}

/// `RTC_CNTL_RESET_STATE_REG` (`DR_REG_RTCCNTL_BASE + 0x38`, IDF v5.5.5
/// `components/soc/esp32s3/register/soc/rtc_cntl_reg.h`).
const RTC_CNTL_RESET_STATE_REG: u32 = 0x6000_8038;

/// Value of `RTC_CNTL_RESET_STATE_REG` after a `CHIP_PU` chip reset:
/// `RESET_CAUSE_PROCPU` (bits `[5:0]`) = `0x01` (`POWERON_RESET` / `RESET_REASON_CHIP_POWER_ON`),
/// `RESET_CAUSE_APPCPU` (bits `[11:6]`) = `0x01`, and vector-select / reset-flag bits `[15:12]`
/// set (`0xf`), matching the captured boot state except with PRO CPU reset cause `0x01` instead
/// of `0x0c` (ESP32-S3 Technical Reference Manual v1.8 Section 7.1.4, Table 7.1-1; IDF v5.5.5
/// `components/soc/esp32s3/include/soc/reset_reasons.h` and
/// `components/esp_system/port/soc/esp32s3/reset_reason.c`).
const RESET_STATE_POWERON: u32 = 0x0000_f041;
/// The same after a deep sleep, with cause `0x05` (`RESET_REASON_CORE_DEEP_SLEEP`) on both CPUs,
/// and after a store of `RTC_CNTL_SW_SYS_RST`, with `0x03` (`RESET_REASON_CORE_SW`).
const RESET_STATE_DEEP_SLEEP: u32 = 0x0000_f145;
const RESET_STATE_CORE_SW: u32 = 0x0000_f0c3;

/// A record that reads, waiting for its answer. It is an SPI transfer of SPI2 or SPI3, or an I2C
/// record of I2C0 or I2C1, by port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Awaiting {
    Spi(usize),
    I2c(usize),
}

/// Immutable inputs needed to cold-boot the chip again after a `CHIP_PU` chip reset. Held behind
/// an `Arc` so cloning `Esp32s3` for engine checkpoints copies only one pointer.
#[derive(Debug)]
enum ColdBoot {
    Elf {
        netted: Arc<[u8]>,
        entry: u32,
        segments: Arc<[(u32, Box<[u8]>)]>,
        rom: Option<rom::Image>,
    },
    Flash {
        netted: Arc<[u8]>,
        rom: rom::Image,
        entry: u32,
        segments: Arc<[Segment]>,
    },
}

/// What the chip starts over after.
enum After {
    PowerOn,
    /// It fell into a deep sleep at this tick, with the RTC domain of this chip.
    DeepSleep(Box<Soc>, Tick),
    /// Its program reset the digital core at this tick, with the same.
    CoreReset(Box<Soc>, Tick),
}

/// What the digital core goes down for.
#[derive(Clone, Copy, Debug)]
enum Down {
    Asleep(Sleeping),
    /// A reset at this tick.
    Reset(Tick),
}

impl Down {
    fn at(self) -> Tick {
        match self {
            Down::Asleep(asleep) => asleep.entered,
            Down::Reset(at) => at,
        }
    }
}

/// One ESP32-S3 running its firmware, on the timeline a run sees.
///
/// [`Esp32s3::run_until`] runs to a cycle and reports each image change, each SPI2 transfer's
/// end and the fault that ends the run, in cycle order, at the same cycles however a run splits
/// its limits.
#[derive(Clone, Debug)]
pub struct Esp32s3 {
    cores: Cores,
    soc: Soc,
    cold_boot: Arc<ColdBoot>,
    omit_pull_down: bool,
    efuse: EfuseSet,
    /// The external PSRAM [`Esp32s3::use_psram`] attached, which a `CHIP_PU` restart attaches
    /// again, empty, as the boot path finds it after a power-on.
    psram: Option<PsramKind>,
    /// Whether a USB host sits on the console's D+/D- (GPIO20 and GPIO19), which
    /// [`Esp32s3::use_usb_host`] sets and a `CHIP_PU` restart keeps.
    usb_host: bool,
    /// The sleep it is in, while its cores stand.
    sleeping: Option<Sleeping>,
    /// What its program asked for that takes the digital core down, until the halt that says so and
    /// [`Esp32s3::go_down`].
    down: Option<Down>,
    /// When the RTC watchdog resets the chip in the deep sleep it is in.
    dog: Option<Expiry>,
    /// The drive of each netted pad, as the last reported image left it.
    shown: [PadDrive; PADS],
    /// The tick of an image change not reported yet.
    changed: Option<Tick>,
    /// The tick an ADC conversion samples its pad at, not reported yet.
    sampled: Option<Tick>,
    /// How many of SPI2's and SPI3's transfers have had their end reported and wait to be taken.
    reported: [usize; 2],
    /// Port index (0 for SPI2, 1 for SPI3) of each reported reading transfer whose MISO answer
    /// has not landed yet, in the order [`Esp32s3::take_transfers`] yields them.
    awaiting_miso: VecDeque<Awaiting>,
    /// The `Duty` records, from the first not taken.
    duties: Vec<Duty>,
    /// How many of `duties` have been reported and wait to be taken.
    reported_duties: usize,
    /// The RMT transmissions that ended, one per netted pad, from the first not taken.
    trains: Vec<Train>,
    /// How many of `trains` have been reported and wait to be taken.
    reported_trains: usize,
    /// The tick through which every UART stop bit's end and USB packet's read was reported.
    reported_serial: Tick,
    /// The LEDC, MCPWM and UART signal changes that move a pad's drive and are not reported
    /// yet: each one's tick, signal and level, kept in tick order.
    moves: Vec<(Tick, u16, bool)>,
    /// The fault that ends the run, not reported yet.
    fault: Option<(Tick, Fault)>,
    ended: bool,
    /// The first tick a halt can still come at, as [`Esp32s3::close`] moves it.
    closed: Tick,
    /// What it draws from its supply as the last halt left it.
    drawn: Load,
    /// The tick of a change of what it draws, not reported yet.
    redrawn: Option<Tick>,
    /// Each crash of the program so far. The chip is copied on every landing, so copies share
    /// the list.
    crashes: Arc<Vec<Crash>>,
    /// The tick and PC of the store that reset the chip, which holds it in reset from then on.
    restarted: Option<(Tick, Pc)>,
    /// The tick it last booted at, 0 until its program resets its CPUs or it wakes from a deep
    /// sleep.
    booted: Tick,
    /// The PC after the store that started the last I2C0 or I2C1 transfer, which a setting the
    /// transfer meets later names.
    i2c_pc: [Pc; 2],
    /// The PC after the store that started the last SPI2 or SPI3 transfer GDMA fed from PSRAM,
    /// which an underflow names.
    spi_pc: [Pc; 2],
    /// The PC after the store that started the last RMT transmission, which a transmission
    /// that never ends names.
    rmt_pc: Pc,
    /// The PC after the last UART store, which a frame that meets a setting names.
    uart_pc: Pc,
}

impl Esp32s3 {
    /// The chip with `segments`, each an address and its bytes, loaded into SRAM and the PC at
    /// `entry`. `netted` names the GPIOs with nets. Every segment lies inside one [`RAM`] window.
    /// With `rom`, the ROM ELF, the chip has the mask ROM and the ROM's data in SRAM under the
    /// segments, so the APP CPU can run the ROM's reset path.
    pub fn new<'a>(
        netted: &[u8],
        entry: u32,
        segments: impl IntoIterator<Item = (u32, &'a [u8])>,
        rom: Option<&[u8]>,
    ) -> Esp32s3 {
        let segments: Arc<[(u32, Box<[u8]>)]> = segments
            .into_iter()
            .map(|(addr, data)| {
                assert!(
                    Soc::sram_offset(addr, false).is_some(),
                    "segment inside an SRAM window"
                );
                (addr, Box::<[u8]>::from(data))
            })
            .collect();
        let rom = rom.map(parse_rom);
        let cold_boot = Arc::new(ColdBoot::Elf {
            netted: Arc::from(netted),
            entry,
            segments,
            rom,
        });
        Esp32s3::build_from(cold_boot, None, false, EfuseSet::default(), false, None)
    }

    /// The chip booted from `boot.flash`, as the board's bootloader leaves it at the app's
    /// entry: the ROM's data in SRAM, the captured state applied, then the app's segments
    /// loaded or mapped, and the PC at `boot.entry`.
    pub fn boot(netted: &[u8], boot: Boot) -> Esp32s3 {
        let cold_boot = Arc::new(ColdBoot::Flash {
            netted: Arc::from(netted),
            rom: parse_rom(boot.rom),
            entry: boot.entry,
            segments: Arc::from(boot.segments),
        });
        Esp32s3::build_from(
            cold_boot,
            Some(Flash::new(boot.flash)),
            false,
            EfuseSet::default(),
            false,
            None,
        )
    }

    fn build_from(
        cold_boot: Arc<ColdBoot>,
        flash: Option<Flash>,
        omit_pull_down: bool,
        efuse: EfuseSet,
        radio: bool,
        after: Option<After>,
    ) -> Esp32s3 {
        let (core, mut soc) = match &*cold_boot {
            ColdBoot::Elf {
                netted,
                entry,
                segments,
                rom,
            } => {
                let mut soc =
                    Soc::new(CpuClock::new(Source::Xtal(1)), netted, Watchdogs::new(XTAL));
                soc.keep_crystal_clock();
                if let Some(rom) = rom {
                    apply_rom(&mut soc, rom);
                }
                for (addr, data) in segments.iter() {
                    soc.poke(*addr, data);
                }
                if after.is_some() {
                    soc.restore(RTC_CNTL_RESET_STATE_REG, RESET_STATE_POWERON);
                }
                let mut core = Core::new(CoreId::Pro.reset());
                core.set_pc(*entry);
                (core, soc)
            }
            ColdBoot::Flash {
                netted,
                rom,
                entry,
                segments,
            } => {
                let state: Vec<boot::Value> = boot::state().collect();
                let [sysclk_conf, cpu_per_conf] = boot::clock_words(&state);
                let source = Source::of(sysclk_conf, cpu_per_conf)
                    .expect("the captured clock is one the model runs");
                let mut soc = Soc::new(CpuClock::new(source), netted, Watchdogs::new(source.apb()));
                soc.boots_again = true;
                apply_rom(&mut soc, rom);
                soc.attach_flash(flash.expect("flash boot has flash"));
                let mut core = Core::new(CoreId::Pro.reset());
                // TRM v1.8 Section 7.1.4, Table 7.1-1: a CHIP_PU release is a chip power-on,
                // a Chip Reset, whose cause is `RESET_REASON_CHIP_POWER_ON` (0x01,
                // `POWERON_RESET`).
                let (start, reset_state) = match after {
                    None => (Start::PowerOn, None),
                    Some(After::PowerOn) => (Start::PowerOn, Some(RESET_STATE_POWERON)),
                    Some(After::DeepSleep(old, at)) => {
                        soc.take_rtc(*old, at, true);
                        (Start::DeepSleep, Some(RESET_STATE_DEEP_SLEEP))
                    }
                    Some(After::CoreReset(old, at)) => {
                        soc.take_rtc(*old, at, false);
                        (Start::CoreReset, Some(RESET_STATE_CORE_SW))
                    }
                };
                boot::apply(&state, &mut core, &mut soc, start);
                if let Some(word) = reset_state {
                    soc.restore(RTC_CNTL_RESET_STATE_REG, word);
                }
                boot::program_rom_uart(&state, &mut soc);
                load(&mut soc, segments, start);
                core.set_pc(*entry);
                if start == Start::DeepSleep {
                    boot::call_wake_stub(&mut core, &soc, *entry);
                }
                (core, soc)
            }
        };
        if omit_pull_down {
            soc.gpio.omit_pull_down();
        }
        soc.use_efuse(efuse);
        if radio {
            soc.use_radio(Tick(0));
        }
        Esp32s3::with(core, soc, cold_boot, omit_pull_down, efuse)
    }

    /// Where the PRO CPU stands, as a [`Pc`].
    pub(crate) fn pro_pc(&self) -> Pc {
        Pc {
            core: CoreId::Pro,
            pc: self.cores.core(CoreId::Pro).pc(),
        }
    }

    /// Whether FreeRTOS runs its tick on either core.
    pub(crate) fn os_ticks(&self) -> bool {
        self.soc.systimer.os_ticks()
    }

    /// When the program or erase the flash is in the middle of at `now` ends.
    pub(crate) fn flash_busy_until(&self, now: Tick) -> Option<Tick> {
        self.soc.spi1.busy_until(now)
    }

    /// Resets the chip as a `CHIP_PU` low-to-high chip reset or a power-on does: clears cores,
    /// SRAM, RTC memory and all internal peripherals, preserves external SPI flash contents (with
    /// MMU entries invalidated and remapped by the boot path), and sets
    /// `RTC_CNTL_RESET_STATE_REG` to `POWERON_RESET` (`0x01`).
    pub(crate) fn reset_chip_pu(&mut self) {
        self.start_over(After::PowerOn);
    }

    /// Takes the digital core down as [`Halt::Down`] told. The chip starts over with what the RTC
    /// domain keeps, with tick 0 at the tick of the halt, and in a deep sleep it sleeps there first.
    pub(crate) fn go_down(&mut self) {
        let down = self.down.take().expect("a halt told of it");
        let was = match down {
            Down::Asleep(was) => was,
            Down::Reset(at) => {
                let old = Box::new(self.soc.clone());
                self.start_over(After::CoreReset(old, at));
                return;
            }
        };
        let dog = self.soc.watchdogs.resets_asleep(was.entered);
        let old = Box::new(self.soc.clone());
        self.start_over(After::DeepSleep(old, was.entered));
        self.dog = dog;
        self.soc.enter_sleep(Tick(0), true);
        self.sleeping = Some(self.soc.sleep.asleep(Tick(0), true, was.takes, None));
        self.drawn = self.load_at(Tick(0));
    }

    /// Whether it is in a deep sleep.
    pub(crate) fn sleeps_deep(&self) -> bool {
        self.sleeping.is_some_and(|asleep| asleep.deep)
    }

    /// When the chip is in a sleep with no wake source set and no RTC watchdog left to reset it:
    /// the tick it entered the sleep and whether it is deep.
    pub(crate) fn asleep_no_wake(&self) -> Option<(Tick, bool)> {
        let asleep = self.sleeping?;
        let dog = if asleep.deep {
            self.dog
        } else {
            self.soc.watchdogs.rtc_sleep_deadline()
        };
        let has_wake = crate::sleep::any_wake(
            self.soc.sleep.sources(),
            self.soc.sleep.ext1_pads(),
            self.soc.gpio.has_light_sleep_wake(),
            self.soc.wifi_wake().is_some(),
        );
        (self.fault.is_none() && !has_wake && dog.is_none())
            .then_some((asleep.entered, asleep.deep))
    }

    /// Starts the chip over with its flash and what is wired to it.
    fn start_over(&mut self, after: After) {
        let mut flash = self.soc.take_flash();
        if let Some(flash) = flash.as_mut() {
            flash.reset_mmu();
        }
        let cold_boot = Arc::clone(&self.cold_boot);
        let omit_pull_down = self.omit_pull_down;
        let efuse = self.efuse;
        let radio = self.has_radio();
        let psram = self.psram;
        let usb_host = self.usb_host;
        let draws = self.follows_load();
        let i2c_armed = self.soc.i2c_armed.take();
        let whole = self.soc.gpio.whole;
        *self = Esp32s3::build_from(cold_boot, flash, omit_pull_down, efuse, radio, Some(after));
        self.soc.i2c_armed = i2c_armed;
        self.soc.gpio.whole = whole;
        if let Some(kind) = psram {
            self.use_psram(kind);
        }
        self.use_usb_host(usb_host);
        if draws {
            self.follow_load();
        }
    }

    /// Boots the chip again after a reset of both CPUs, with the PRO CPU at the app's entry at the
    /// cycle the reset landed on. The boot ROM and the bootloader take no time, as at power-on.
    /// The captured state is the board's after such a restart, so its reset reason is a software
    /// CPU reset's. A CPU reset leaves the pads and most peripherals as they were, as
    /// [`Soc::restart`] says.
    fn reboot(&mut self) {
        let boot = Arc::clone(&self.cold_boot);
        let ColdBoot::Flash {
            rom,
            entry,
            segments,
            ..
        } = &*boot
        else {
            unreachable!("only a chip booted from flash boots again");
        };
        let at = self.cores.core(CoreId::Pro).cycle();
        self.cores.crash_at_boot(self.soc.clock.tick(at), &self.soc);
        self.take_crash();
        let state: Vec<boot::Value> = boot::state().collect();
        let now = self.soc.restart(at, boot::clock_words(&state));
        self.booted = now;
        for (addr, bytes) in &rom.data {
            self.soc.poke(*addr, bytes);
        }
        let mut core = Core::reset(CoreId::Pro.reset(), at);
        boot::apply(&state, &mut core, &mut self.soc, Start::Cpus(now));
        self.soc.restarted(now);
        boot::program_rom_uart(&state, &mut self.soc);
        load(&mut self.soc, segments, Start::Cpus(now));
        core.set_pc(*entry);
        let old = std::mem::replace(&mut self.cores, Cores::new(core));
        if self.soc.draws {
            self.cores.follow_waits(&self.soc);
            self.cores.draw_as(&old, now);
            self.note_load(now);
        }
        if self.soc.image() != self.shown {
            self.changed = Some(self.changed.map_or(now, |at| at.min(now)));
        }
    }

    fn take_crash(&mut self) {
        if let Some(crash) = self.cores.crash.take() {
            Arc::make_mut(&mut self.crashes).push(crash);
        }
    }

    /// Each crash of the program so far, in order.
    pub fn crashes(&self) -> &[Crash] {
        &self.crashes
    }

    /// The part names no pull-down resistor. A store that sets `FUN_WPD` on a pad with a net
    /// ends the run and writes nothing. A pad with no net keeps the bit.
    pub fn omit_pull_down(&mut self) {
        self.omit_pull_down = true;
        self.soc.gpio.omit_pull_down();
    }

    /// The chip has the eFuses `set` gives, in place of the default set.
    pub fn use_efuse(&mut self, set: EfuseSet) {
        self.efuse = set;
        self.soc.use_efuse(set);
    }

    /// The chip has its Wi-Fi radio. It keeps the radio's registers that `esp_wifi_init` and
    /// `esp_wifi_start` use, which `docs/engine/esp32s3.md` lists by block. A chip without it
    /// refuses them, as before.
    pub fn use_radio(&mut self) {
        self.soc.use_radio(self.now());
        self.drawn = self.load_at(self.now());
    }

    /// The chip follows what it draws from its supply: each change of its [`load`](Self::load)
    /// is a halt, so each core also stops where its `WAITI` starts and ends. A chip that never
    /// asks keeps the load it started with and halts only where it did before.
    pub fn follow_load(&mut self) {
        self.soc.draws = true;
        self.cores.follow_waits(&self.soc);
        self.drawn = self.load_at(self.now());
    }

    /// Whether it follows what it draws.
    pub fn follows_load(&self) -> bool {
        self.soc.draws
    }

    /// Attaches external PSRAM on SPI0/SPI1 CS1. Without this call, CS1 commands and MMU bit 15
    /// mappings are refused, as on a chip with no PSRAM.
    pub fn use_psram(&mut self, kind: PsramKind) {
        self.psram = Some(kind);
        self.soc.use_psram(kind);
    }

    /// Whether a USB host sits on the console's D+ and D- (GPIO20 and GPIO19). A chip starts
    /// with one. Without it, as on a board with nothing in its USB socket, the console is never
    /// attached: no frame starts, so firmware that waits for SOF sees no host, and a packet the
    /// firmware commits stays in the FIFO. Call it before the run starts.
    pub fn use_usb_host(&mut self, host: bool) {
        self.usb_host = host;
        let now = self.now();
        self.soc.usb.set_host(now, host);
    }

    /// Whether a USB host sits on the console's D+ and D-.
    pub fn has_usb_host(&self) -> bool {
        self.usb_host
    }

    /// Whether the chip was built with its Wi-Fi radio.
    pub fn has_radio(&self) -> bool {
        self.soc.radio().is_some()
    }

    /// The channel the radio is tuned to, 1 to 14, or `None` before its RF PLL first started
    /// on a channel's centre or on a chip without it.
    pub fn tuned(&self) -> Option<u8> {
        self.soc.radio().and_then(wifi::Radio::tuned)
    }

    /// Whether the station can use a network it joined, as [`wifi::Radio::linked`] says.
    pub(crate) fn linked(&self) -> bool {
        self.soc.radio().is_some_and(wifi::Radio::linked)
    }

    /// The frame whose end the last `Change` halt with `record` reported, once.
    pub(crate) fn take_aired(&mut self) -> Option<wifi::Frame> {
        self.soc.radio_mut().and_then(wifi::Radio::take_aired)
    }

    /// The radio hears `mpdu`, a frame at `rate` that started at `start` and ended at `at` on the
    /// channel it is tuned to, at `rssi_dbm` over a noise floor of `noise_dbm`. It returns whether
    /// the MAC acknowledges it. A frame the model can't receive ends the run at `at`, by name.
    pub(crate) fn hear(
        &mut self,
        start: Tick,
        at: Tick,
        mpdu: &[u8],
        rate: orbe_model::air::Rate,
        rssi_dbm: i8,
        noise_dbm: i8,
    ) -> bool {
        let frame = wifi::Heard {
            start,
            mpdu,
            rate,
            rssi_dbm,
            noise_dbm,
        };
        match self.soc.hear(at, frame) {
            Ok(ack) => ack,
            Err(setting) => {
                let pc = Pc {
                    core: CoreId::Pro,
                    pc: self.cores.core(CoreId::Pro).pc(),
                };
                let refused = Refused::Register("RADIO", setting);
                self.fault.get_or_insert((at, Fault::Refused(refused, pc)));
                false
            }
        }
    }

    /// Whether any station acknowledged the frame that ended at the last halt. The chip takes it
    /// there before it runs on.
    pub fn acked(&mut self, ack: orbe_model::air::Ack) {
        if let Err((at, setting)) = self.soc.acked(self.now(), ack) {
            let pc = Pc {
                core: CoreId::Pro,
                pc: self.cores.core(CoreId::Pro).pc(),
            };
            let refused = Refused::Register("SENS", setting);
            self.fault.get_or_insert((at, Fault::Refused(refused, pc)));
        }
    }

    /// The GPIO of each ADC conversion the chip reported a `sample` halt for, until
    /// [`sample`](Self::sample) answers it.
    pub(crate) fn sampling(&self) -> impl Iterator<Item = u8> {
        self.soc.sampling()
    }

    /// Gives each ADC conversion the chip reported a `sample` halt for the code at its pad's
    /// voltage: `volts` of a GPIO that [`adc_pad`] names, against `GND`.
    pub fn sample(&mut self, volts: impl Fn(u8) -> f64) {
        self.soc.sample(volts);
    }

    /// Gives a pending temperature-sensor conversion the scene's ambient temperature in degC.
    pub fn sample_temperature(&mut self, temp_c: f64) {
        self.soc.sample_temperature(temp_c);
    }

    /// Makes it a copy of `source`, as `clone_from` does. Its cores keep the instructions they
    /// decoded when `source` holds the same code: a rewind to a copy taken with no move of the
    /// code and no line fetched first since.
    pub(crate) fn copy_from(&mut self, source: &Esp32s3) {
        let decodes = self
            .soc
            .code
            .same(&source.soc.code)
            .then(|| self.cores.take_decodes());
        let ahead = std::mem::take(&mut self.cores.ahead);
        self.clone_from(source);
        self.cores.ahead = ahead;
        if let Some(decodes) = decodes {
            self.cores.put_decodes(decodes);
        }
    }

    fn with(
        core: Core<orbe_xtensa::Esp32s3>,
        soc: Soc,
        cold_boot: Arc<ColdBoot>,
        omit_pull_down: bool,
        efuse: EfuseSet,
    ) -> Esp32s3 {
        let mut chip = Esp32s3 {
            cores: Cores::new(core),
            shown: soc.image(),
            soc,
            cold_boot,
            omit_pull_down,
            efuse,
            psram: None,
            usb_host: true,
            sleeping: None,
            down: None,
            dog: None,
            changed: None,
            sampled: None,
            reported: [0; 2],
            awaiting_miso: VecDeque::new(),
            duties: Vec::new(),
            reported_duties: 0,
            trains: Vec::new(),
            reported_trains: 0,
            reported_serial: Tick(0),
            moves: Vec::new(),
            fault: None,
            ended: false,
            closed: Tick(0),
            drawn: Load::Off,
            redrawn: None,
            crashes: Arc::default(),
            restarted: None,
            booted: Tick(0),
            i2c_pc: [Pc {
                core: CoreId::Pro,
                pc: 0,
            }; 2],
            spi_pc: [Pc {
                core: CoreId::Pro,
                pc: 0,
            }; 2],
            rmt_pc: Pc {
                core: CoreId::Pro,
                pc: 0,
            },
            uart_pc: Pc {
                core: CoreId::Pro,
                pc: 0,
            },
        };
        chip.drawn = chip.load_at(Tick(0));
        chip
    }

    /// Where each core stands, as [`orbe_mcu::Mcu::places`] says.
    pub(crate) fn places(&self, saw: impl FnMut(Place)) {
        let word = |addr| {
            let offset = Soc::sram_offset(addr, false).filter(|_| addr % 4 == 0)?;
            Some(self.soc.sram.read(offset, Width::Word))
        };
        self.cores.places(word, saw);
    }

    /// What it draws from its supply, as a row of the datasheet's current tables, from its last
    /// halt on. Each change of it is a halt.
    pub fn load(&self) -> Load {
        self.drawn
    }

    /// The row it stands in at `at`: light sleep, then a frame on the air, then the radio
    /// receiving, then the CPUs at their clock with the cores that run.
    fn load_at(&self, at: Tick) -> Load {
        match self.sleeping {
            Some(asleep) if asleep.deep => return Load::DeepSleep,
            Some(_) => return Load::LightSleep,
            None => {}
        }
        if let Some(radio) = self.soc.radio() {
            if let Some(rate) = radio.on_air(at) {
                return Load::Tx(Modulation::of(rate));
            }
            if radio.tuned().is_some() {
                return Load::Rx;
            }
        }
        Load::Cpu {
            clock: Speed::of(self.soc.clock.source),
            running: self.cores.counted(),
        }
    }

    /// Reports a halt at `at` when what it draws there is not what the last halt left.
    fn note_load(&mut self, at: Tick) {
        if self.soc.draws && self.load_at(at) != self.drawn {
            let at = at.max(self.closed);
            self.redrawn = Some(self.redrawn.map_or(at, |first| first.min(at)));
        }
    }

    /// Runs through tick `limit`, and returns the first image change, transfer end or fault at
    /// or before it. `None` when the chip reached the limit, or ended before.
    pub fn run_until(&mut self, limit: Tick) -> Option<Halt> {
        loop {
            self.close(limit);
            if self
                .sleeping
                .is_none_or(|asleep| asleep.reached == asleep.entered)
            {
                self.soc.settle_aes(self.now());
                self.settle_spi_dma();
                self.settle_pwm();
                self.settle_edges();
                self.settle_i2c(limit);
                self.settle_rmt();
                self.settle_uart();
                self.settle_sar();
            }
            if let Some(halt) = self.next_halt() {
                if halt.at() > limit {
                    return None;
                }
                self.report(halt);
                return Some(halt);
            }
            if self.ended || self.fault.is_some() || self.restarted.is_some() || self.now() > limit
            {
                return None;
            }
            if let Some(asleep) = self.sleeping {
                self.sleep_through(asleep, limit);
                continue;
            }
            if self.soc.gpio.flush_wake_sense() {
                self.soc.note_pins(self.now());
            }
            let watchdog = self.soc.watchdogs.deadline();
            let due = watchdog.map(|expiry| self.soc.clock.round_up(expiry.at));
            let pwm = [
                self.soc.ledc.next(self.soc.clock.source.apb()),
                self.soc.ledc.first_output(),
                self.soc.mcpwm.next(),
                self.soc.mcpwm.first_output(),
            ]
            .into_iter()
            .flatten()
            .min();
            // A register access works out what is due by its own tick, which can be past `now`.
            let passed = [
                self.soc.edges.first().map(|edge| edge.at),
                self.soc.duties.first().map(|duty| duty.at),
                self.i2c_moved(),
                self.i2c_ended(),
            ];
            let i2c = self.soc.i2c.iter().filter_map(i2c::I2c::next_event);
            let i2c = i2c.chain(passed.into_iter().flatten()).min();
            let spi = self.spi_ended();
            let rmt = self.soc.rmt.upcoming().map(|at| Tick(at.0 + 1));
            let edge = self.soc.next_edge().map(|at| Tick(at.0 + 1));
            let byte = self.soc.uart.sent_after(self.reported_serial);
            let uart = self.soc.uart.upcoming().into_iter().chain(byte).min();
            let uart = uart.map(|at| Tick(at.0 + 1));
            let train = self
                .trains
                .get(self.reported_trains)
                .map(|train| Tick(train.end.0 + 1));
            let frame = self.soc.radio().and_then(wifi::Radio::end);
            let now = self.now();
            let on_air = self
                .soc
                .radio()
                .filter(|_| self.soc.draws)
                .and_then(wifi::Radio::start)
                .filter(|&start| start > now);
            let settles = self.cores.settles().filter(|&at| at > now);
            let sar_fair = self.soc.sar_fair_contention();
            let packet = self.soc.usb.sent_after(self.now());
            let until = [
                Some(Tick(limit.0 + 1)),
                due,
                spi,
                frame,
                on_air,
                settles,
                sar_fair,
                packet,
                self.redrawn,
                pwm.map(|at| Tick(at.0 + 1)),
                i2c.map(|at| Tick(at.0 + 1)),
                rmt,
                edge,
                uart,
                train,
                self.soc.aes.next_event(),
            ]
            .into_iter()
            .flatten()
            .min()
            .expect("the limit");
            let until = self.soc.clock.cycle_after(until);
            let (id, stop) = self.cores.run_until(&mut self.soc, until);
            if let Some(change) = self.soc.changed.take() {
                debug_assert!(self.changed.is_none(), "a change stops the core");
                self.changed = Some(change);
            }
            if let Some(at) = self.soc.sampled.take() {
                debug_assert!(self.sampled.is_none(), "a sample stops the core");
                self.sampled = Some(at);
            }
            self.cores.settle(self.now(), &mut self.soc);
            if let Some(at) = self.soc.redrawn.take() {
                self.note_load(at);
            }
            if let Some(start) = self.soc.radio().and_then(wifi::Radio::start)
                && start <= self.now()
            {
                self.note_load(start);
            }
            self.take_crash();
            self.soc.rearmed = false;
            self.soc.reclocked = false;
            self.soc.started = false;
            for port in 0..2 {
                if let Some(core) = self.soc.i2c_started[port].take() {
                    self.i2c_pc[port] = Pc {
                        core,
                        pc: self.cores.core(core).pc(),
                    };
                }
                if let Some(core) = self.soc.spi_started[port].take() {
                    self.spi_pc[port] = Pc {
                        core,
                        pc: self.cores.core(core).pc(),
                    };
                }
            }
            if let Some(core) = self.soc.rmt_started.take() {
                self.rmt_pc = Pc {
                    core,
                    pc: self.cores.core(core).pc(),
                };
            }
            if let Some(core) = self.soc.uart_started.take() {
                self.uart_pc = Pc {
                    core,
                    pc: self.cores.core(core).pc(),
                };
            }
            if let (Some(expiry), Some(due)) = (watchdog, due)
                && self.now() >= due
                && self.soc.watchdogs.deadline() == watchdog
            {
                if let Action::Reset(reset) = expiry.action {
                    let fault = Fault::Watchdog {
                        watchdog: expiry.watchdog,
                        stage: expiry.stage,
                        reset,
                    };
                    self.fault = Some((due, fault));
                    continue;
                }
                self.soc.watchdogs.run_out(expiry);
            }
            if let Some(mut asleep) = self.soc.sleep_request.take()
                && self.fault.is_none()
            {
                // Both cores can still stand on a tick already told, and a sleep starts after it
                // and after the tick `try_enter_sleep` checked and settled every peripheral through.
                let entered = asleep.entered.max(self.now()).max(self.closed);
                if entered != asleep.entered {
                    let wifi_wake = self.soc.wifi_wake();
                    asleep = self
                        .soc
                        .sleep
                        .asleep(entered, asleep.deep, asleep.takes, wifi_wake);
                }
                if asleep.deep {
                    self.down = Some(Down::Asleep(asleep));
                } else {
                    let before = self.soc.image();
                    self.soc.enter_sleep(entered, false);
                    self.sleeping = Some(asleep);
                    if self.soc.image() != before {
                        self.changed = Some(self.changed.map_or(entered, |at| at.min(entered)));
                    }
                    self.note_load(entered);
                }
                // No core runs on that tick any more, so all of it is told before the sleep.
                self.closed = Tick(entered.0 + 1);
                continue;
            }
            let core = self.cores.core(id);
            let pc = Pc {
                core: id,
                pc: core.pc(),
            };
            let now = self.soc.clock.tick(core.cycle()).max(self.closed);
            match stop {
                Stop::Limit | Stop::Yield | Stop::Wait => {}
                Stop::Bus => {
                    if let Some(addr) = self.soc.first_touch.take() {
                        self.soc.unmodeled.get_mut(&addr).expect("touched").pc = pc;
                    } else if std::mem::take(&mut self.soc.change_stop) {
                        self.soc.pending.as_mut().expect("reported").2.pc = pc;
                    } else if let Some(ending) = self.soc.ending.take() {
                        let fault = match ending {
                            Ending::Setting(peripheral, setting) => {
                                Fault::Setting(peripheral, setting, pc)
                            }
                            Ending::EfuseProgram => Fault::EfuseProgram(pc),
                            Ending::FlashCommand(refusal) => Fault::FlashCommand(refusal, pc),
                            Ending::FlashPin(pad) => Fault::FlashPin(pad, pc),
                            Ending::Restart(None) => {
                                self.hold_in_reset(now, pc);
                                continue;
                            }
                            Ending::Restart(Some(cause)) => Fault::FaultRestart(cause, pc),
                            Ending::CoreReset => {
                                self.down = Some(Down::Reset(now));
                                // No core runs on that tick any more, so all of it is told before the reset.
                                self.closed = Tick(now.0 + 1);
                                continue;
                            }
                            Ending::Reboot => {
                                self.reboot();
                                continue;
                            }
                            Ending::Clock => Fault::Clock(pc),
                            Ending::Refused(refused) => Fault::Refused(refused, pc),
                            Ending::UnmappedLoad(address) => Fault::UnmappedLoad { address, pc },
                            Ending::PsramPastEnd { address, write } => {
                                Fault::PsramPastEnd { address, write, pc }
                            }
                        };
                        self.fault = Some((now, fault));
                    } else if self.soc.unmapped_fetch {
                        self.fault = Some((now, Fault::UnmappedFetch(pc)));
                    }
                }
                Stop::Spin => {
                    let nmi = self.soc.routes_to_nmi(id);
                    if self.soc.watchdogs.deadline().is_some() {
                        continue;
                    }
                    if self.soc.stalled(id) {
                        let refused = Refused::Register("RTC_CNTL", "pro_cpu_stall");
                        self.fault = Some((now, Fault::Refused(refused, pc)));
                    } else if !nmi {
                        self.fault = Some((now, Fault::Halted(pc)));
                    }
                }
                Stop::Unimplemented(missing) => {
                    self.fault = Some((now, Fault::Unsupported(id, missing)));
                }
            }
        }
    }

    /// Runs the sleep `asleep` to the next thing that happens in it by `limit`, or past `limit`
    /// where nothing does.
    fn sleep_through(&mut self, mut asleep: Sleeping, limit: Tick) {
        let next = asleep.next();
        let at = match next {
            Next::Look(at) | Next::Wake(at, _) => at,
            Next::Never => Tick(u64::MAX),
        };
        let dog = if asleep.deep {
            self.dog
        } else {
            self.soc.watchdogs.rtc_sleep_deadline()
        };
        let dog = dog.filter(|expiry| expiry.at < at);
        if dog.map_or(at, |expiry| expiry.at) > limit {
            asleep.reached = Tick(limit.0 + 1);
            self.sleeping = Some(asleep);
            return;
        }
        if let Some(expiry) = dog {
            asleep.reached = expiry.at;
            self.sleeping = Some(asleep);
            if let Action::Reset(reset) = expiry.action {
                let fault = Fault::Watchdog {
                    watchdog: expiry.watchdog,
                    stage: expiry.stage,
                    reset,
                };
                self.fault = Some((expiry.at, fault));
            } else {
                self.soc.watchdogs.run_out(expiry);
            }
        } else if let Next::Wake(_, sources) = next {
            self.wake(asleep, at, sources);
        } else {
            asleep.reached = at;
            let up = self.soc.wakes(at);
            asleep.look(at, up, self.soc.sleep.runs(&asleep, at));
            self.sleeping = Some(asleep);
        }
    }

    /// Ends the sleep `asleep` at `at`, for `sources`. After a deep one the chip boots there, as
    /// [`Esp32s3::go_down`] left it.
    fn wake(&mut self, asleep: Sleeping, at: Tick, sources: u32) {
        let before = self.soc.image();
        self.sleeping = None;
        if asleep.deep {
            self.soc.wake_from_sleep(&asleep, at, sources, true);
            self.booted = at;
            self.dog = None;
            if self.soc.image() != self.shown {
                self.changed = Some(at);
            }
        } else {
            self.soc.wake_from_sleep(&asleep, at, sources, false);
            if self.soc.image() != before {
                self.changed = Some(at);
            } else {
                self.soc.gpio.flush_wake_sense();
            }
        }
        self.cores.recounted(&self.soc);
        self.note_load(at);
    }

    /// Inserts a pending pad-drive move in tick order so `self.moves.first()` is always the
    /// earliest move.
    fn queue_move(&mut self, at: Tick, signal: u16, level: bool) {
        let index = self.moves.partition_point(|m| m.0 <= at);
        self.moves.insert(index, (at, signal, level));
    }

    /// Lets every LEDC update take effect and every LEDC and MCPWM edge pass that is due at a
    /// closed tick, before any fault.
    fn settle_pwm(&mut self) {
        let Some(through) = self.through() else {
            return;
        };
        self.soc.settle_pwm(through);
        let fault = self.fault.map(|(at, _)| at);
        let before_fault = |at: Tick| fault.is_none_or(|fault| at < fault);
        let due = self.soc.duties.partition_point(|duty| duty.at <= through);
        let duties = self.soc.duties.drain(..due);
        self.duties
            .extend(duties.filter(|duty| before_fault(duty.at)));
        let due = self.soc.edges.partition_point(|edge| edge.at <= through);
        for edge in self.soc.edges.drain(..due).collect::<Vec<_>>() {
            if !before_fault(edge.at) {
                continue;
            }
            self.pass(edge.at, edge.signal, edge.level);
        }
    }

    /// Has `signal` change to `level` at `at`. A change that moves a pad's drive waits for its
    /// `Moved` halt, and so does every later one of that signal, so they land in order.
    fn pass(&mut self, at: Tick, signal: u16, level: bool) {
        let queued = self.moves.iter().rev().find(|m| m.1 == signal);
        let moves = match queued {
            Some(&(_, _, last)) => last != level,
            None => self.soc.gpio.moves(signal, level),
        };
        if moves {
            self.queue_move(at, signal, level);
        } else if queued.is_none() {
            self.soc.gpio.set_signal(signal, level);
            self.soc.note_pins(at);
        }
    }

    /// Passes the edges of the SPI transfers and the RMT transmission that go out by them, due at
    /// a closed tick, before any fault. A move of a pad lands before the next tick's edges pass, so
    /// what a part answers on MISO is there when it is read.
    fn settle_edges(&mut self) {
        while let Some(at) = self.soc.next_edge()
            && at < self.closed
            && self.fault.is_none_or(|(fault, _)| at < fault)
            && self.moves.first().is_none_or(|first| at <= first.0)
        {
            for (signal, level) in self.soc.take_edges(at) {
                self.pass(at, signal, level);
            }
        }
    }

    /// Ends the GDMA streams from PSRAM whose SPI2 or SPI3 transfers have ended at a tick whose
    /// instructions have all run. One that underflowed ends the run at its transfer's end, where
    /// ESP-IDF's driver reads the underflow, naming the PC after the store that started it. The
    /// transfer never reaches the bus's devices, as the model does not say what SPI2 sent after
    /// the underflow.
    fn settle_spi_dma(&mut self) {
        let Some((port, start, end)) = self.soc.finish_spi_dma(self.now()) else {
            return;
        };
        if self.fault.is_none_or(|(at, _)| end < at) {
            self.soc.spi[port].drop_started_at(start);
            let fault = Fault::Setting(spi2::NAMES[port], Setting::DmaUnderflow, self.spi_pc[port]);
            self.fault = Some((end, fault));
        }
    }

    /// Runs every I2C event due through `limit` at a closed tick, and before any halt the chip has
    /// not reported, so an event never runs before the inputs of an earlier landing. A setting a
    /// transfer meets ends the run, naming the PC after the store that started it.
    fn settle_i2c(&mut self, limit: Tick) {
        if self.soc.i2c.iter().all(i2c::I2c::idle) {
            return;
        }
        let Some(Tick(through)) = self.through() else {
            return;
        };
        let halt = self.next_halt().map(|halt| match halt {
            Halt::Fault(at, _) => at.0.saturating_sub(1),
            halt => halt.at().0,
        });
        let through = [Some(through), Some(limit.0), halt]
            .into_iter()
            .flatten()
            .min();
        self.soc.settle_i2c(Tick(through.expect("a bound")));
        for port in 0..2 {
            if let Some((at, setting)) = self.soc.i2c[port].take_refused()
                && self.fault.is_none_or(|(fault, _)| at < fault)
            {
                let refused = Refused::Register(i2c::NAMES[port], setting);
                self.fault = Some((at, Fault::Refused(refused, self.i2c_pc[port])));
            }
        }
    }

    /// Lets every RMT entry take effect that is due at a closed tick, and takes the transmissions
    /// that ended. A transmission that passes 65,536 entries with no end word ends the run, naming
    /// the PC after the store that started it.
    fn settle_rmt(&mut self) {
        if self.soc.rmt.quiet() {
            return;
        }
        let Some(through) = self.through() else {
            return;
        };
        self.soc.rmt.settle(through);
        if let Some((at, setting)) = self.soc.rmt.take_refused()
            && self.fault.is_none_or(|(fault, _)| at < fault)
        {
            let refused = Refused::Register("RMT", setting);
            self.fault = Some((at, Fault::Refused(refused, self.rmt_pc)));
        }
        let fault = self.fault.map(|(at, _)| at);
        let trains = self
            .soc
            .rmt
            .drain()
            .into_iter()
            .filter(|train| fault.is_none_or(|fault| train.end < fault));
        self.trains.extend(trains);
    }

    /// Drives each UART TXD edge due at a closed tick, up to the first move that waits. An edge that
    /// moves a netted pad waits for its `Moved` halt, and the others change the pad at once.
    /// Once a moving edge clamps `bound` to its tick, every other port's edge at that same tick
    /// — including a start bit queued by a frame or idle gap ending there — is collected into
    /// the same `Moved` halt, while edges at later ticks wait for the host's input from it.
    /// A frame that meets a divider or a clock the model does not shift ends the run, naming
    /// the PC after the last UART store.
    fn settle_uart(&mut self) {
        let Some(through) = self.through() else {
            return;
        };
        let waits = self.moves.first().map(|&(at, ..)| at);
        let mut bound = waits.map_or(through, |at| at.min(through));
        let apb = self.soc.clock.source.apb();
        loop {
            while let Some(edge) = self.soc.uart.next_edge(bound) {
                if let Some(end) = self.soc.uart.tx_end_before(edge.at) {
                    self.soc.uart.settle(end, &self.soc.gpio, apb);
                    continue;
                }
                let signal = uart::SIGNAL[usize::from(edge.port)];
                let queued = self.moves.iter().rev().find(|m| m.1 == signal);
                let moves = match queued {
                    Some(&(_, _, level)) => level != edge.level,
                    None => self.soc.gpio.moves(signal, edge.level),
                };
                self.soc.uart.take_edge(usize::from(edge.port));
                if moves {
                    self.queue_move(edge.at, signal, edge.level);
                    self.soc
                        .uart
                        .after_edge(usize::from(edge.port), edge.at, &self.soc.gpio, apb);
                    self.soc
                        .uart
                        .note_moved_start(usize::from(edge.port), edge.at);
                    bound = edge.at;
                    continue;
                }
                if queued.is_none() {
                    self.soc.gpio.set_signal(signal, edge.level);
                    self.soc.note_pins(edge.at);
                }
                self.soc
                    .uart
                    .after_edge(usize::from(edge.port), edge.at, &self.soc.gpio, apb);
            }
            self.soc.uart.settle(bound, &self.soc.gpio, apb);
            if self.soc.uart.next_edge(bound).is_none() {
                break;
            }
        }
        if let Some((at, name, setting)) = self.soc.uart.take_refused()
            && self.fault.is_none_or(|(fault, _)| at < fault)
        {
            let refused = Refused::Register(name, setting);
            self.fault = Some((at, Fault::Refused(refused, self.uart_pc)));
        }
    }

    /// Ends the run when a scheduled fair-mode PWDET contention arrives on an in-progress ADC2
    /// conversion that was not disarmed before the TX frame went on the air.
    fn settle_sar(&mut self) {
        if self.ended {
            return;
        }
        if let Some(at) = self.soc.sar_fair_contention()
            && at <= self.now()
            && self.fault.is_none_or(|(fault, _)| at < fault)
        {
            let pc = Pc {
                core: CoreId::Pro,
                pc: self.cores.core(CoreId::Pro).pc(),
            };
            let refused = Refused::Register("SENS", "arbiter_fair");
            self.fault = Some((at, Fault::Refused(refused, pc)));
        }
    }

    /// Holds the chip in reset from `now`, after the store at `pc` reset it from `esp_restart`.
    /// The boot ROM does not run, so the core runs no further, and each pad drives as at
    /// power-on.
    fn hold_in_reset(&mut self, now: Tick, pc: Pc) {
        self.restarted = Some((now, pc));
        self.soc.reset_pads(now);
        if self.soc.image() != self.shown {
            self.changed = Some(now);
        }
    }

    /// The tick and PC of the store that reset the chip, if one did.
    pub fn restart(&self) -> Option<(Tick, Pc)> {
        self.restarted
    }

    /// The tick it last booted at: 0 at power-on or a `CHIP_PU` release, or the tick of the last
    /// reset of its CPUs it booted again after.
    pub(crate) fn booted(&self) -> Tick {
        self.booted
    }

    /// The tick through which both cores have run everything.
    fn now(&self) -> Tick {
        if let Some(asleep) = self.sleeping {
            asleep.reached
        } else {
            self.soc.clock.tick(self.cores.reached())
        }
    }

    /// Closes the ticks the next halt can be at, so that all of one tick comes out as at most one
    /// halt of each kind. They are the ticks both cores have run past, the tick a core's own step
    /// stopped the run at, and one the cores reached where something ends before its instructions.
    ///
    /// Every source settles through the last closed tick, and [`Esp32s3::next_halt`] tells of no
    /// later one. Every later access is stamped after it, even that of a core with a step left on
    /// that tick. So no tick is told before all of it is there, and nothing joins it afterwards.
    fn close(&mut self, limit: Tick) {
        let now = self.now();
        self.closed = self.closed.max(now);
        if now <= limit {
            let frame = self.soc.radio().and_then(wifi::Radio::end);
            let packet = self.soc.usb.sent_after(self.reported_serial);
            let before = [self.spi_ended(), frame, packet, self.redrawn];
            let before = before
                .into_iter()
                .filter(|at| at.is_some_and(|at| at <= now));
            let stops = before.chain([self.changed, self.sampled]).flatten();
            for at in stops {
                self.closed = self.closed.max(Tick(at.0 + 1));
                self.soc.stamp_from(self.closed);
            }
        }
    }

    /// The last closed tick, through which every source settles.
    fn through(&self) -> Option<Tick> {
        self.closed.0.checked_sub(1).map(Tick)
    }

    /// The end of the first SPI transfer not reported.
    fn spi_ended(&self) -> Option<Tick> {
        (0..2)
            .filter_map(|port| self.soc.spi[port].end(self.reported[port]))
            .min()
    }

    /// The end of the first I2C record not reported.
    fn i2c_ended(&self) -> Option<Tick> {
        let ports = self.soc.i2c.iter();
        ports.filter_map(i2c::I2c::unreported_end).min()
    }

    /// The tick of the first I2C move of a pad that waits for its halt.
    fn i2c_moved(&self) -> Option<Tick> {
        let ports = self.soc.i2c.iter();
        ports.filter_map(|bus| bus.moved().map(|(at, ..)| at)).min()
    }

    /// The earliest halt at a closed tick not reported. An image change and the records
    /// that end at one cycle are one halt, then the drive moves of that cycle's PWM edges,
    /// and either comes before a fault at that cycle.
    fn next_halt(&self) -> Option<Halt> {
        if self.ended {
            return None;
        }
        let closed = |at: &Tick| *at < self.closed;
        let duty = self.duties.get(self.reported_duties).map(|duty| duty.at);
        let train = self.trains.get(self.reported_trains).map(|train| train.end);
        let frame = self.soc.radio().and_then(wifi::Radio::end);
        let record = [self.spi_ended(), duty, train, frame, self.i2c_ended()]
            .into_iter()
            .flatten()
            .filter(closed)
            .min();
        let serial = [
            self.soc.uart.sent_after(self.reported_serial),
            self.soc.usb.sent_after(self.reported_serial),
        ]
        .into_iter()
        .flatten()
        .filter(closed)
        .min();
        let redrawn = self.redrawn.filter(closed);
        let change = [self.changed, record, self.sampled, serial, redrawn]
            .into_iter()
            .flatten()
            .min();
        let change = change.map(|at| {
            let halt = Halt::Change {
                at,
                image: self.changed == Some(at),
                record: record == Some(at),
                sample: self.sampled == Some(at),
            };
            (at, 0, halt)
        });
        debug_assert!(
            self.moves.is_sorted_by_key(|m| m.0),
            "pending moves out of tick order: {:?}",
            self.moves
        );
        let moved = [self.moves.first().map(|&(at, ..)| at), self.i2c_moved()]
            .into_iter()
            .flatten()
            .filter(closed)
            .min();
        let moved = moved.map(|at| (at, 1, Halt::Moved(at)));
        let fault = self
            .fault
            .map(|(at, fault)| (at, 2, Halt::Fault(at, fault)));
        let down = self.down.map(|down| (down.at(), 3, Halt::Down(down.at())));
        [change, moved, fault, down]
            .into_iter()
            .flatten()
            .min_by_key(|&(at, rank, _)| (at, rank))
            .map(|(.., halt)| halt)
    }

    fn report(&mut self, halt: Halt) {
        let at = halt.at();
        self.report_halt(halt);
        if self.soc.draws {
            if self.redrawn.is_some_and(|redrawn| redrawn <= at) {
                self.redrawn = None;
            }
            self.drawn = self.load_at(at);
        }
    }

    fn report_halt(&mut self, halt: Halt) {
        match halt {
            Halt::Change {
                at,
                image,
                record,
                sample,
            } => {
                if image {
                    self.shown = self.soc.image();
                    self.changed = None;
                }
                if sample {
                    self.sampled = None;
                }
                self.reported_serial = self.reported_serial.max(at);
                if record {
                    for port in 0..2 {
                        while self.soc.spi[port].end(self.reported[port]) == Some(at) {
                            if self.soc.spi[port].reads(self.reported[port]) {
                                self.awaiting_miso.push_back(Awaiting::Spi(port));
                            }
                            self.reported[port] += 1;
                        }
                    }
                    for port in 0..2 {
                        for _ in 0..self.soc.i2c[port].report(at) {
                            self.awaiting_miso.push_back(Awaiting::I2c(port));
                        }
                    }
                    let unreported = &self.duties[self.reported_duties..];
                    self.reported_duties += unreported.iter().take_while(|d| d.at == at).count();
                    let unreported = &self.trains[self.reported_trains..];
                    self.reported_trains += unreported.iter().take_while(|t| t.end == at).count();
                    if let Some(radio) = self.soc.radio_mut() {
                        radio.report(at);
                    }
                }
            }
            Halt::Moved(at) => {
                let before = self.soc.image();
                while let Some(&(_, signal, level)) = self.moves.first().filter(|m| m.0 == at) {
                    self.soc.gpio.set_signal(signal, level);
                    self.moves.remove(0);
                }
                for bus in &mut self.soc.i2c {
                    if let Some((signal, level)) = bus.land(at) {
                        self.soc.gpio.set_signal(signal, level);
                    }
                }
                self.soc.note_pins(at);
                // A store past `at` that waits for its own halt stays out of what this one shows.
                let after = self.soc.image();
                for (pad, shown) in self.shown.iter_mut().enumerate() {
                    if self.changed.is_none() || after[pad] != before[pad] {
                        *shown = after[pad];
                    }
                }
            }
            Halt::Down(_) => self.ended = true,
            Halt::Fault(..) => {
                self.fault = None;
                self.ended = true;
            }
        }
    }

    /// Puts the bytes an SPI transfer read on MISO into its host's `SPI_W0` on, or the answer
    /// to an I2C record that reads into its port, in the order [`Self::take_transfers`] and
    /// [`Self::take_i2c`] yielded the records that read at this stop. A chip that fell into a deep
    /// sleep since awaits none.
    pub fn answered(&mut self, miso: &[u8]) {
        let Some(awaiting) = self.awaiting_miso.pop_front() else {
            return;
        };
        match awaiting {
            Awaiting::Spi(port) => self.soc.spi[port].answered(miso),
            Awaiting::I2c(port) => self.soc.i2c[port].answered(miso[0]),
        }
    }

    /// Arms the I2C buses on `pads`, each a pair of `SCL` and `SDA` GPIO numbers, to run as
    /// records, held to `hold`. What a port starts on one of those pairs moves no pad while they
    /// are fed, as [`Esp32s3::feed_i2c`] says, and sends each bus event a target acts on as a
    /// record. A chip reset keeps the arming.
    pub fn hold_i2c(&mut self, pads: Vec<(u8, u8)>, hold: orbe_mcu::I2cHold) {
        self.soc.i2c_armed = Some(Box::new(i2c::Armed::new(pads, hold)));
    }

    /// Says whether the pull-ups of the I2C bus on `pads`, a pair [`Esp32s3::hold_i2c`] armed,
    /// have a supply from now on. While they have none a port moves those pads, also for the rest
    /// of a transfer that began with one. No target loses a byte to that.
    pub fn feed_i2c(&mut self, pads: (u8, u8), fed: bool) {
        let Some(armed) = &mut self.soc.i2c_armed else {
            return;
        };
        if armed.unfed.contains(&pads) != fed {
            return;
        }
        armed.unfed.retain(|&unfed| unfed != pads);
        if !fed {
            armed.unfed.push(pads);
        }
        for port in &mut self.soc.i2c {
            port.feed(pads, fed);
        }
    }

    /// The I2C target at `address` on `pads` lost its supply at `at`, and no other answers there.
    pub fn lose_i2c_target(&mut self, at: Tick, pads: (u8, u8), address: u8) {
        for port in &mut self.soc.i2c {
            port.lose_target(at, pads, address);
        }
    }

    /// The `SCL` and `SDA` GPIO pairs [`Esp32s3::hold_i2c`] armed.
    pub fn i2c_armed(&self) -> &[(u8, u8)] {
        self.soc.i2c_armed.as_ref().map_or(&[], |armed| &armed.pads)
    }

    /// The `SCL` and `SDA` GPIO pairs [`Esp32s3::hold_i2c`] armed that an I2C port drives now,
    /// its signals routed out on both pads. Any other armed pair is a pair of plain pads now.
    pub fn i2c_driven(&self) -> Vec<(u8, u8)> {
        (self.i2c_armed().iter().copied())
            .filter(|&pads| (self.soc.i2c.iter()).any(|port| port.drives(&self.soc.gpio, pads)))
            .collect()
    }

    pub fn i2c_buses(&self) -> [Option<(u8, u8)>; 2] {
        self.soc.i2c.each_ref().map(i2c::I2c::bus)
    }

    /// The I2C records whose ends were reported, I2C0 first, each with its port and its port's
    /// `SCL` and `SDA` pads.
    pub(crate) fn take_i2c(&mut self) -> Vec<(usize, Option<u8>, Option<u8>, i2c::Out)> {
        let mut all = Vec::new();
        for port in 0..2 {
            let [scl, sda] = self.soc.i2c[port].pads();
            for out in self.soc.i2c[port].take_records() {
                all.push((port, scl, sda, out));
            }
        }
        all
    }

    /// Lets go of the lines of each I2C bus of records `after_ps` past `at`, as [`i2c::I2c::cut`]
    /// says, and gives the last record of each that was in a transfer, as [`Self::take_i2c`] does.
    pub(crate) fn cut_i2c(
        &mut self,
        at: Tick,
        after_ps: u64,
    ) -> Vec<(usize, Option<u8>, Option<u8>, i2c::Out)> {
        let ports = self.soc.i2c.iter_mut().enumerate();
        let cut = ports.filter_map(|(port, i2c)| {
            let [scl, sda] = i2c.pads();
            Some((port, scl, sda, i2c.cut(at, after_ps)?))
        });
        cut.collect()
    }

    /// The SPI2 and SPI3 transfers whose ends were reported, SPI2 first then SPI3, each in the
    /// order they started.
    pub fn take_transfers(&mut self) -> impl Iterator<Item = Transfer> + '_ {
        let [n0, n1] = std::mem::take(&mut self.reported);
        let [spi2, spi3] = &mut self.soc.spi;
        spi2.take(n0).chain(spi3.take(n1))
    }

    /// The `Duty` records whose ends were reported, in time order.
    pub fn take_duties(&mut self) -> impl Iterator<Item = Duty> + '_ {
        let n = std::mem::take(&mut self.reported_duties);
        self.duties.drain(..n)
    }

    /// The RMT transmissions whose ends were reported, in the order they ended, one per pad.
    pub fn take_trains(&mut self) -> impl Iterator<Item = Train> + '_ {
        let n = std::mem::take(&mut self.reported_trains);
        self.trains.drain(..n)
    }

    /// An RMT transmission or an SPI transfer that started by `at` and ends after it. The chip
    /// has already run past `at`.
    pub fn transmission_open(&self, at: Tick) -> bool {
        self.soc.rmt.covers(at)
            || self
                .trains
                .iter()
                .any(|train| train.start <= at && train.end > at)
            || self
                .soc
                .spi
                .iter()
                .any(|spi| spi.running(at).next().is_some())
    }

    /// What it had started sending by `at` and not ended: the part of channel 0's RMT
    /// transmission that had started, and each SPI transfer whole. The chip is cloned and run
    /// to `at`, which meets no halt at or before `at`.
    pub fn in_flight(&self, at: Tick) -> InFlight {
        let mut copy = self.clone();
        assert!(
            copy.run_until(at).is_none(),
            "a cut meets no halt at or before {at:?}"
        );
        copy.soc.rmt.settle(at);
        InFlight {
            train: copy.soc.rmt.flight(at),
            transfers: copy
                .soc
                .spi
                .iter()
                .flat_map(|spi| spi.running(at).cloned())
                .collect(),
        }
    }

    /// The word at `addr`, as the core would load it at the cycle it has reached.
    #[cfg(test)]
    pub(crate) fn load_word(&mut self, addr: u32) -> Result<u32, orbe_xtensa::Exit> {
        let cycle = self.cores.reached();
        self.soc.load_word(cycle, addr)
    }

    /// What the pad of `gpio`, a netted one, drives in the last reported image.
    pub fn drive(&self, gpio: u8) -> PadDrive {
        self.shown[usize::from(gpio)]
    }

    /// The first tick the firmware read netted pad `gpio` as a digital input since its drive
    /// last turned off, as far as the chip has run.
    pub fn pin_read_at(&self, gpio: u8) -> Option<Tick> {
        self.soc.gpio.off_read(usize::from(gpio))
    }

    /// The levels of netted pads from tick `at` on, each a GPIO and its level. The chip has run
    /// through `at`. A core in `WAITI` polls on the first cycle after `at`, so a pad edge reaches
    /// it at the same cycle however the run splits.
    pub fn input(&mut self, at: Tick, pads: impl IntoIterator<Item = (u8, bool)>) {
        if let Some(asleep) = &mut self.sleeping {
            for (gpio, level) in pads {
                self.soc.gpio.set_pad_sleeping(gpio, level);
            }
            let up = self.soc.wakes(at);
            asleep.look(at, up, self.soc.sleep.runs(asleep, at));
            return;
        }
        // Each return from a run unparks both cores. A change that keeps one parked must rouse
        // it here.
        debug_assert!(!self.cores.parked(), "an input at {at:?} met a parked core");
        let mut any = false;
        for (gpio, level) in pads {
            self.soc.gpio.set_pad_raw(gpio, level);
            any = true;
        }
        self.soc.gpio.finish_input(any);
        for bus in &mut self.soc.i2c {
            bus.input(at, &self.soc.gpio);
        }
        let apb = self.soc.clock.source.apb();
        self.soc.uart.note_pins(at, &self.soc.gpio, apb);
        self.soc.note_pins(at);
    }

    /// The supply stands at or under [`BROWN_OUT_V`] from now on, or over it.
    pub(crate) fn supply(&mut self, under: bool) {
        self.soc.sleep.supply(under);
    }

    /// Whether the program has the brown-out detector reset the chip by itself.
    pub(crate) fn brown_out_resets(&self) -> bool {
        self.soc.sleep.brown_out_resets()
    }

    /// The next console byte whose packet went at or before `through`, with that tick.
    pub fn take_sent(&mut self, through: Tick) -> Option<(Tick, u8)> {
        self.soc.usb.take_sent(through)
    }

    /// The next UART byte, sent or received, whose stop bit ended at or before `through`.
    pub(crate) fn take_uart(&mut self, through: Tick) -> Option<uart::Sent> {
        self.soc.uart.log_ended(through.min(self.now()));
        self.soc.uart.take_sent(through)
    }

    /// Queues `bytes` for the console to receive from `at`, after every byte queued before.
    pub fn receive(&mut self, at: Tick, bytes: &[u8]) {
        self.soc.usb.receive(at, bytes);
    }

    /// Drops every console byte queued to arrive.
    pub(crate) fn clear_console(&mut self) {
        self.soc.usb.clear_received();
    }

    /// Each unmodeled register the firmware touched, by address, then each write that changed
    /// a register the model keeps without running its effect, in the order written.
    pub fn unmodeled(&self) -> impl Iterator<Item = (u32, Touch)> + '_ {
        self.soc
            .unmodeled
            .iter()
            .chain(self.soc.changes.iter().map(|(addr, touch)| (addr, touch)))
            .map(|(&addr, &touch)| (addr, touch))
    }

    /// The tick through which both cores have run everything.
    pub fn tick(&self) -> Tick {
        self.now()
    }

    /// Takes what `other`, the same run split at other limits, may hold otherwise and no later
    /// output reads, as [`Soc::take_bookkeeping`] says.
    pub(crate) fn take_bookkeeping(&mut self, other: &Esp32s3) {
        let reached = self.now();
        self.soc.take_bookkeeping(&other.soc, reached);
        // A count of the test's own, which a run cut more often takes more of.
        #[cfg(test)]
        {
            self.cores.slices_left = other.cores.slices_left;
        }
    }
}

/// Whether GPIO `gpio` is an ADC channel's pad: GPIO1 to GPIO10 are ADC1's channels 0 to 9, and
/// GPIO11 to GPIO20 ADC2's, `soc/esp32s3/include/soc/adc_channel.h`.
pub fn adc_pad(gpio: u8) -> bool {
    (1..=20).contains(&gpio)
}

/// Adds the mask ROM from the ROM ELF `rom`, and puts its data in SRAM.
fn parse_rom(rom: &[u8]) -> rom::Image {
    rom::load(rom, |addr, len| {
        Soc::sram_offset(addr, false).is_some()
            && Soc::sram_offset(addr + len as u32 - 1, false).is_some()
    })
    .expect("the pinned ROM ELF")
}

/// Loads the app's `segments` from the flash into RAM or maps them, as the bootloader does. An
/// empty segment copies and maps nothing, and one may start where a RAM ends. After a deep sleep
/// it leaves RTC memory as it is, as `should_load` in IDF v5.5.5's `esp_image_format.c` says.
fn load(soc: &mut Soc, segments: &[Segment], start: Start) {
    let rtc = |addr| soc::RTC_FAST.contains(&addr) || soc::RTC_SLOW.contains(&addr);
    let kept = |segment: &Segment| start == Start::DeepSleep && rtc(segment.addr);
    for segment in segments.iter().filter(|s| s.len > 0 && !kept(s)) {
        if segment.mapped() {
            soc.map_flash(segment.addr, segment.offset, segment.len);
        } else {
            let bytes = soc
                .read_flash(segment.offset as usize, segment.len as usize)
                .expect("segment inside attached flash");
            soc.poke(segment.addr, &bytes);
        }
    }
}

fn apply_rom(soc: &mut Soc, image: &rom::Image) {
    soc.attach_rom(image.rom.clone());
    for (addr, bytes) in &image.data {
        soc.poke(*addr, bytes);
    }
}

#[cfg(test)]
mod tests {
    use orbe_xtensa::{Bus, Cause, Cycle, Exit, Sr, Width};

    use super::rng;
    use super::soc::{
        EFUSE, Ending, GDMA, GPIO, IO_MUX, RTC_CNTL, SPI2, SPI3, SYSTEM, SYSTIMER, TIMG0, TIMG1,
        USB_SERIAL_JTAG,
    };
    use super::*;
    use crate::program::Program;

    /// The tick of crystal cycle `n`, a CPU cycle at power-on.
    fn c(n: u64) -> Tick {
        Tick(n * XTAL)
    }

    /// `pc` on the PRO CPU.
    fn pro(pc: u32) -> Pc {
        Pc {
            core: CoreId::Pro,
            pc,
        }
    }

    const BASE: u32 = 0x4037_0000;
    const GPIO21: u32 = 1 << 21;

    impl Program {
        fn new(literals: &[u32]) -> Program {
            Program::at(BASE, literals)
        }

        fn chip(&self) -> Esp32s3 {
            self.chip_on(&[21])
        }

        fn chip_on(&self, netted: &[u8]) -> Esp32s3 {
            Esp32s3::new(
                netted,
                self.entry(),
                [(BASE, self.image().as_slice())],
                None,
            )
        }
    }

    fn image_at(at: Tick) -> Halt {
        Halt::Change {
            at,
            image: true,
            record: false,
            sample: false,
        }
    }

    const LOOP: [u8; 3] = [0x06, 0xff, 0xff];
    /// `bnez a4` back to the instruction before it, 3 bytes back.
    const BNEZ_A4_BACK_3: [u8; 3] = [0x56, 0x94, 0xff];
    const PS: u8 = 230;
    const INTENABLE: u8 = 228;
    const WAITI: [u8; 3] = [0x00, 0x70, 0x00];
    /// Timer group 0's watchdog in flash boot mode, as at power-on, at its stage 0.
    const TIMG0_FLASHBOOT: Fault = Fault::Watchdog {
        watchdog: Watchdog::Timg0,
        stage: 0,
        reset: Reset::System,
    };

    /// Each halt and the drive of GPIO21 after it, through `through`, taking limits from
    /// `step`.
    fn halts(chip: &mut Esp32s3, through: u64, step: u64) -> Vec<(Halt, PadDrive)> {
        let mut seen = Vec::new();
        let mut limit = 0;
        while limit < through {
            limit = (limit + step).min(through);
            while let Some(halt) = chip.run_until(c(limit)) {
                assert!(halt.at() <= c(limit), "{halt:?} past {limit}");
                seen.push((halt, chip.drive(21)));
            }
        }
        seen
    }

    /// A transmission already listed still waits until both cores have reached its end.
    /// Reporting it earlier lets a halt from the core still behind land before it.
    #[test]
    fn a_train_the_cores_have_not_reached_is_not_a_halt_yet() {
        let mut program = Program::new(&[]);
        program.raw(&LOOP);
        let mut chip = program.chip();
        let end = c(10);
        chip.trains.push(Train {
            start: c(1),
            end,
            idle: false,
            pad: 21,
            pulses: vec![(true, 25_000)],
        });
        let halt = chip.run_until(c(40)).expect("the train's end");
        assert!(
            matches!(halt, Halt::Change { record: true, .. }) && halt.at() == end,
            "{halt:?}"
        );
        assert!(
            chip.tick() >= end,
            "the record was reported at {:?}, before the cores reached {end:?}",
            chip.tick()
        );
    }

    mod adc;
    mod code;
    mod crypto;
    mod dual;
    mod i2c;
    mod mcpwm;
    mod pads;
    mod pcnt;
    mod psram;
    mod psram_timing;
    mod radio;
    mod rmt;
    mod tsens;

    /// An app image may hold an empty segment, and one that starts where internal SRAM ends
    /// copies nothing. The boot skips it, as the bootloader does, where it once looked for RAM at
    /// that address and panicked.
    #[test]
    fn an_empty_segment_at_the_end_of_sram_boots() {
        let rom = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../packages/scene/rom/esp32s3_rev0_rom.elf"
        ))
        .unwrap();
        let mut flash = vec![0xff; 0x2000];
        flash[0x1000..0x1003].copy_from_slice(&LOOP);
        let segments = [
            Segment {
                addr: 0x4037_5000,
                offset: 0x1000,
                len: 3,
            },
            Segment {
                addr: 0x403e_0000,
                offset: 0x1003,
                len: 0,
            },
        ];
        let mut chip = Esp32s3::boot(
            &[21],
            Boot {
                rom: &rom,
                flash: flash.into(),
                entry: 0x4037_5000,
                segments: &segments,
            },
        );
        chip.run_until(c(100));
        assert_eq!(chip.pro_pc(), pro(0x4037_5000));
    }

    /// Two 0x00 bytes written back to back with `tx_idle_num` 0. GPIO21 must fall and rise
    /// for both frames: the second start bit is queued when the first stop bit ends.
    fn uart_queued() -> Program {
        let mut program = Program::new(&[
            IO_MUX + 0x58,
            1 << 12,
            GPIO + 0x5a8,
            12,
            0x6000_0078,
            (1 << 20) | (1 << 22) | (1 << 24) | (1 << 25),
            0x6000_0014,
            80,
            0x6000_0048,
            256,
            0x6000_0000,
            0x00,
        ]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0)
            .l32r(2, 2)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0)
            .l32r(2, 4)
            .l32r(3, 5)
            .rri8(6, 3, 2, 0)
            .l32r(2, 6)
            .l32r(3, 7)
            .rri8(6, 3, 2, 0)
            .l32r(2, 8)
            .l32r(3, 9)
            .rri8(6, 3, 2, 0)
            .l32r(2, 10)
            .l32r(3, 11)
            .rri8(6, 3, 2, 0)
            .rri8(6, 3, 2, 0)
            .raw(&LOOP);
        program
    }

    #[test]
    fn a_queued_byte_drives_its_start_bit_however_the_run_splits() {
        let bytes = |chip: &mut Esp32s3| {
            std::iter::from_fn(|| chip.take_uart(Tick(u64::MAX)))
                .map(|sent| (sent.port, sent.byte, sent.start, sent.end))
                .collect::<Vec<_>>()
        };
        let mut whole = uart_queued().chip();
        let seen = halts(&mut whole, 4000, 4000);
        let quiet = |halt: &Halt| {
            matches!(
                halt,
                Halt::Change {
                    image: false,
                    record: false,
                    sample: false,
                    ..
                }
            )
        };
        let drives: Vec<PadDrive> = seen
            .iter()
            .filter(|(halt, _)| !quiet(halt))
            .map(|&(_, drive)| drive)
            .collect();
        let ends: Vec<Tick> = seen
            .iter()
            .filter(|(halt, _)| quiet(halt))
            .map(|(halt, _)| halt.at())
            .collect();
        let sent = bytes(&mut whole);
        // The route idles the pad high. Each 0x00 frame then falls for its start bit and
        // rises for its stop bit, including the byte that was queued behind the first.
        assert_eq!(
            drives,
            [
                PadDrive::High,
                PadDrive::Low,
                PadDrive::High,
                PadDrive::Low,
                PadDrive::High
            ],
            "{seen:?}"
        );
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert!(sent.iter().all(|byte| byte.0 == 0 && byte.1 == 0x00));
        assert_eq!(
            ends,
            [sent[0].3, sent[1].3],
            "each stop bit's end is a halt"
        );
        assert_eq!(
            sent[1].2, sent[0].3,
            "the next start bit begins as the stop bit ends"
        );
        for step in [1, 3, 7, 40] {
            let mut split = uart_queued().chip();
            assert_eq!(halts(&mut split, 4000, step), seen, "limits {step} apart");
            assert_eq!(bytes(&mut split), sent, "limits {step} apart");
            assert_eq!(split.tick(), whole.tick(), "limits {step} apart");
        }
    }

    /// `RTC_CNTL_STORE6_REG`, where IDF records why it resets.
    const STORE6: u32 = RTC_CNTL + 0xc8;

    /// IDF's record of reset reason `hint` in `RTC_CNTL_STORE6_REG`.
    fn hint(hint: u32) -> u32 {
        hint | hint << 16 | 1 << 31
    }

    /// Raises GPIO21, then sets `RTC_CNTL_SW_SYS_RST`, which is the store at the PC it returns,
    /// on cycle 6: two loads, two stores, two loads.
    fn reset() -> (Program, u32) {
        let mut program = Program::new(&[GPIO, GPIO21, RTC_CNTL, 1 << 31]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0x24)
            .rri8(6, 3, 2, 0x08)
            .l32r(4, 2)
            .l32r(5, 3);
        let at = program.pc();
        program.rri8(6, 5, 4, 0x00).raw(&LOOP);
        (program, at)
    }

    /// A reset from `esp_restart`, which leaves `RTC_CNTL_STORE6_REG` 0, holds the chip from its
    /// store on: GPIO21 drops its drive at that cycle as at power-on, and the core runs no
    /// further, however the run splits its limits.
    #[test]
    fn a_reset_from_esp_restart_releases_the_pads_and_holds_the_core() {
        let (program, at) = reset();
        let chip = || {
            let mut chip = program.chip();
            chip.soc.restore(STORE6, 0);
            chip
        };
        let mut whole = chip();
        let seen = halts(&mut whole, 1000, 1000);
        let drives: Vec<PadDrive> = seen.iter().map(|&(_, drive)| drive).collect();
        assert_eq!(drives, [PadDrive::Low, PadDrive::High, PadDrive::Off]);
        assert_eq!(seen[2].0, image_at(c(6)));
        assert_eq!(whole.restart(), Some((c(6), pro(at))));
        assert_eq!(whole.run_until(c(100_000)), None);
        assert_eq!(whole.tick(), c(6), "the core stays at its reset");
        for step in [1, 2, 3, 7] {
            let mut split = chip();
            assert_eq!(halts(&mut split, 1000, step), seen, "limits {step} apart");
            assert_eq!(split.restart(), whole.restart(), "limits {step} apart");
            assert_eq!(split.tick(), c(6), "limits {step} apart");
        }
        let mut chip = chip();
        chip.soc.restore(STORE6, hint(3));
        halts(&mut chip, 1000, 1000);
        assert_eq!(
            chip.restart(),
            Some((c(6), pro(at))),
            "a hint of ESP_RST_SW"
        );
    }

    /// UART0 at 1 Mbaud sends a byte, then `SYSTEM_UART_RST` pulses. The pointers survive the
    /// reset after traffic, so the port's next TX write is refused until `txfifo_rst`.
    fn stale_uart0() -> Vec<(u32, u32)> {
        vec![
            (0x6000_0078, 1 << 20 | 1 << 22 | 1 << 24 | 1 << 25),
            (0x6000_0014, 80),
            (0x6000_0048, 256),
            (0x6000_0000, 0x55),
            (SYSTEM + 0x20, 1 << 2),
            (SYSTEM + 0x20, 0),
        ]
    }

    /// Every reset the model makes after UART0 went stale ends the run or holds the chip, and
    /// none reaches a UART0 FIFO write: the model runs neither the boot ROM's PRO CPU path nor
    /// the bootloader after a reset, so their UART0 log never follows one. A TX write after the
    /// same prefix is refused, which shows the prefix leaves UART0 stale.
    #[test]
    fn every_reset_after_a_stale_uart0_ends_or_holds_without_a_uart_refusal() {
        let last = |pairs: Vec<(u32, u32)>, store6: Option<u32>| {
            let program = stores(&[stale_uart0(), pairs].concat());
            let mut chip = program.chip();
            if let Some(word) = store6 {
                chip.soc.restore(STORE6, word);
            }
            let seen = halts(&mut chip, 1_000_000, 1_000_000);
            let refused = seen.iter().any(|&(halt, _)| {
                matches!(
                    halt,
                    Halt::Fault(_, Fault::Refused(Refused::Register("UART0", _), _))
                )
            });
            (seen.last().map(|&(halt, _)| halt), refused, chip.restart())
        };
        let write = stores(&[stale_uart0(), vec![(0x6000_0000, 0x00)]].concat());
        let (halt, refused, _) = last(vec![(0x6000_0000, 0x00)], None);
        assert!(refused, "{halt:?}");
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(_, Fault::Refused(Refused::Register("UART0", "fifo_pointers"), pc)))
                    if pc == store_pc(&write, 6)
            ),
            "{halt:?}"
        );

        // esp_restart: RTC_CNTL_SW_SYS_RST or RTC_CNTL_SW_PROCPU_RST with no hint holds the chip.
        for bit in [1 << 31, 1 << 5] {
            let (halt, refused, restart) = last(vec![(RTC_CNTL, bit)], Some(0));
            assert!(!refused, "{bit:#x}: {halt:?}");
            assert!(restart.is_some(), "{bit:#x}: {halt:?}");
        }
        // A software reset after IDF recorded a watchdog or a panic ends the run.
        for (word, cause) in [
            (hint(7), ResetCause::Watchdog),
            (hint(4), ResetCause::Panic),
        ] {
            let (halt, refused, _) = last(vec![(RTC_CNTL, 1 << 31)], Some(word));
            assert!(!refused, "{halt:?}");
            assert!(
                matches!(halt, Some(Halt::Fault(_, Fault::FaultRestart(got, _))) if got == cause),
                "{halt:?}"
            );
        }
        // Each watchdog's system or RTC reset ends the run.
        let watchdogs = [
            (vec![(TIMG0 + 0x50, 1)], Watchdog::Timg0, Reset::System),
            (
                vec![
                    (TIMG1 + 0x48, 0),
                    (TIMG1 + 0x50, 1),
                    (TIMG1 + 0x48, EN | 3 << 29),
                ],
                Watchdog::Timg1,
                Reset::System,
            ),
            (vec![(RTC_CNTL + 0x9c, 1)], Watchdog::Rtc, Reset::Rtc),
        ];
        for (pairs, watchdog, reset) in watchdogs {
            let (halt, refused, _) = last(pairs, None);
            assert!(!refused, "{watchdog:?}: {halt:?}");
            assert!(
                matches!(
                    halt,
                    Some(Halt::Fault(_, Fault::Watchdog { watchdog: w, reset: r, .. }))
                        if w == watchdog && r == reset
                ),
                "{watchdog:?}: {halt:?}"
            );
        }
    }

    /// A reset after IDF recorded a panic or a watchdog, or with no reason the model can read,
    /// ends the run at its store.
    #[test]
    fn a_reset_after_a_panic_or_a_watchdog_or_with_no_readable_reason_ends_the_run() {
        let (program, at) = reset();
        let cases = [
            (Some(hint(4)), ResetCause::Panic),
            (Some(hint(5)), ResetCause::InterruptWatchdog),
            (Some(hint(6)), ResetCause::TaskWatchdog),
            (Some(hint(7)), ResetCause::Watchdog),
            (Some(hint(9)), ResetCause::Brownout),
            (Some(hint(8)), ResetCause::Unreadable),
            (Some(1 << 31 | 5 << 16 | 4), ResetCause::Unreadable),
            (Some(0x4037_8000), ResetCause::Unreadable),
            (None, ResetCause::Unreadable),
        ];
        for (store6, cause) in cases {
            let mut chip = program.chip();
            if let Some(word) = store6 {
                chip.soc.restore(STORE6, word);
            }
            let seen = halts(&mut chip, 1000, 1000);
            assert_eq!(
                seen.last().map(|&(halt, _)| halt),
                Some(Halt::Fault(c(6), Fault::FaultRestart(cause, pro(at)))),
                "{store6:x?}"
            );
            assert_eq!(chip.restart(), None, "{store6:x?}");
        }
    }

    /// The core runs no cycle at or after a watchdog's deadline, so a store that ends the run
    /// before it names the store, and one due at the deadline never runs: timer group 0's hold
    /// is written to `hold` cycles, then an eFuse program command is due at cycle 5.
    #[test]
    fn a_store_that_ends_the_run_before_the_watchdog_runs_out_names_the_store() {
        for hold in 3..=7 {
            let mut program = Program::new(&[TIMG0, hold, EFUSE + 0x1d4, 2]);
            program
                .l32r(2, 0)
                .l32r(3, 1)
                .rri8(6, 3, 2, 0x50)
                .l32r(4, 2)
                .l32r(5, 3);
            let store = program.pc();
            program.rri8(6, 5, 4, 0x00).raw(&LOOP);
            let want = if u64::from(hold) <= 5 {
                Halt::Fault(c(hold.into()), TIMG0_FLASHBOOT)
            } else {
                Halt::Fault(c(5), Fault::EfuseProgram(pro(store)))
            };
            for step in [1, 1000] {
                let mut chip = program.chip();
                let seen = halts(&mut chip, 1000, step);
                assert_eq!(
                    seen.iter().map(|&(halt, _)| halt).collect::<Vec<_>>(),
                    [want],
                    "hold {hold}, limits {step} apart"
                );
            }
        }
    }

    /// A byte store of `EFUSE_PGM_CMD` merges into `EFUSE_CMD_REG`, so it ends the run as a
    /// word store does.
    #[test]
    fn a_byte_store_of_the_program_command_ends_the_run() {
        let mut program = Program::new(&[EFUSE + 0x1d4]);
        program.l32r(2, 0).movi(3, 2);
        let store = program.pc();
        program.rri8(4, 3, 2, 0).raw(&LOOP);
        assert_eq!(
            program.chip().run_until(c(1000)),
            Some(Halt::Fault(c(2), Fault::EfuseProgram(pro(store))))
        );
    }

    /// Each write that turns on an interrupt the model never raises, or a GDMA mode it does not run,
    /// ends the run at its store, and a write that leaves those bits clear does not.
    #[test]
    fn an_interrupt_the_model_never_raises_or_a_gdma_mode_ends_the_run() {
        let gdma = 0x6003_f000;
        let out = gdma + 4 * 0xc0 + 0x60;
        let refused = [
            (SPI2 + 0x34, 1 << 10, Refused::Interrupt("SPI2")),
            (SPI3 + 0x34, 1 << 10, Refused::Interrupt("SPI3")),
            (gdma + 0x10, 1 << 3, Refused::Interrupt("GDMA")),
            (out + 0x10, 1 << 2, Refused::Interrupt("GDMA")),
            (0x6003_b028, 1 << 1, Refused::Interrupt("SHA")),
            (0x6003_a0b0, 1 << 1, Refused::Interrupt("AES")),
            (0x6003_c82c, 1 << 1, Refused::Interrupt("RSA")),
            (0x6001_90c8, 1 << 12, Refused::Interrupt("LEDC")),
            (gdma, 1 << 4, Refused::Register("GDMA", "memory_copy")),
            (out, 1 << 2, Refused::Register("GDMA", "write_back")),
            (gdma + 0x20, 1 << 23, Refused::Register("GDMA", "restart")),
            (out + 0x20, 1 << 22, Refused::Register("GDMA", "restart")),
            (0x6000_000c, 1 << 5, Refused::Interrupt("UART0")),
        ];
        for (address, value, why) in refused {
            let program = store_after_two_loads(address, value, 0);
            let mut chip = program.chip();
            chip.soc
                .restore(SYSTEM + 0x18, 1 << 6 | 1 << 16 | 1 << 11 | 1 << 2 | 1 << 5);
            chip.soc.restore(
                SYSTEM + 0x1c,
                1 << 1 | 1 << 2 | 1 << 3 | 1 << 6 | 1 << 9 | 1 << 10,
            );
            chip.soc.restore(SYSTEM + 0x24, 0);
            assert_eq!(
                chip.run_until(c(1000)),
                Some(Halt::Fault(
                    c(2),
                    Fault::Refused(why, pro(program.entry() + 6))
                )),
                "{address:#x}"
            );
        }
        let mut chip = store_after_two_loads(TIMG0 + 0x70, 1 << 2, 0).chip();
        assert_eq!(chip.run_until(c(1000)), None, "the watchdog's interrupt");
        let mut chip = store_after_two_loads(TIMG0 + 0x70, 1, 0).chip();
        assert_eq!(chip.run_until(c(1000)), None, "timer 0's interrupt");
        let mut chip = store_after_two_loads(TIMG1 + 0x70, 2, 0).chip();
        assert_eq!(chip.run_until(c(1000)), None, "timer 1's interrupt");
    }

    /// `JTAG_IN_FLUSH`, SOF, error bits and zero-payload bits are not among the USB Serial/JTAG
    /// enables the model runs.
    #[test]
    fn enabling_sof_or_jtag_in_flush_ends_the_run() {
        for bit in [1 << 0, 1 << 1, 1 << 4, 1 << 10] {
            let program = store_after_two_loads(USB_SERIAL_JTAG + 0x10, bit, 0);
            assert_eq!(
                program.chip().run_until(c(1000)),
                Some(Halt::Fault(
                    c(2),
                    Fault::Refused(
                        Refused::Interrupt("USB_SERIAL_JTAG"),
                        pro(program.entry() + 6)
                    )
                )),
                "{bit:#x}"
            );
        }
    }

    /// `SERIAL_OUT_RECV_PKT`, `SERIAL_IN_EMPTY`, `IN_TOKEN_REC_IN_EP1` and `USB_BUS_RESET` may
    /// be enabled together.
    #[test]
    fn serial_out_recv_pkt_serial_in_empty_token_and_bus_reset_may_be_enabled() {
        let value = (1 << 2) | (1 << 3) | (1 << 8) | (1 << 9);
        let mut chip = store_after_two_loads(USB_SERIAL_JTAG + 0x10, value, 0).chip();
        assert_eq!(chip.run_until(c(1000)), None);
    }

    /// A board's USB host, or its lack, is the board's, so a restart and a reset of the block
    /// keep it.
    #[test]
    fn a_chip_with_no_usb_host_keeps_none_across_a_chip_pu_restart_and_a_block_reset() {
        let mut chip = stores(&[]).chip();
        assert!(chip.has_usb_host() && chip.soc.usb.has_host());
        chip.use_usb_host(false);
        chip.reset_chip_pu();
        assert!(!chip.has_usb_host() && !chip.soc.usb.has_host());
        chip.soc.usb = chip.soc.usb.reset();
        assert!(
            !chip.soc.usb.has_host(),
            "a block reset keeps the board's host"
        );
        chip.use_usb_host(true);
        chip.reset_chip_pu();
        assert!(chip.has_usb_host() && chip.soc.usb.has_host());
    }

    /// `USB_SERIAL_JTAG_CONF0_REG` keeps `HWCDC::begin()` and GPIO19/20 pull-up setup with no
    /// unmodeled-register warning, and refuses unmodeled fields.
    #[test]
    fn usb_conf0_keeps_allowed_writes_and_refuses_unmodeled_fields() {
        let conf0 = USB_SERIAL_JTAG + 0x18;
        let program = stores(&[
            (conf0, 0x4200),
            (conf0, 0x0200),
            (conf0, 0x0300),
            (conf0, 0x0100),
            (conf0, 0x4200),
        ]);
        let mut chip = program.chip();
        assert_eq!(chip.run_until(c(1000)), None);
        assert_eq!(chip.unmodeled().count(), 0);

        for (bit, setting) in [
            (1 << 0, "phy_sel"),
            (1 << 1, "exchg_pins"),
            (1 << 2, "exchg_pins"),
            (1 << 7, "vref"),
            (1 << 10, "pad_pull"),
            (1 << 11, "pad_pull"),
            (1 << 12, "pad_pull"),
            (1 << 13, "pullup_value"),
            (1 << 15, "phy_tx_edge"),
            (1 << 16, "jtag_bridge"),
        ] {
            let program = store_after_two_loads(conf0, 0x4200 | bit, 0);
            assert_eq!(
                program.chip().run_until(c(1000)),
                Some(Halt::Fault(
                    c(2),
                    Fault::Refused(
                        Refused::Register("USB_SERIAL_JTAG", setting),
                        pro(program.entry() + 6)
                    )
                )),
                "{bit:#x}"
            );
        }
    }

    /// While `USB_PAD_ENABLE` is set, GPIO19 and GPIO20 do not drive from the GPIO matrix and
    /// GPIO20 carries the USB PHY's D+ pull-up (`UsbPullUp`) while `DP_PULLUP` is active;
    /// clearing `USB_PAD_ENABLE` releases both pads to GPIO, and setting it again restores USB.
    #[test]
    fn usb_pad_enable_gates_gpio19_and_gpio20_output() {
        let mask = (1u32 << 19) | (1u32 << 20);
        let conf0 = USB_SERIAL_JTAG + 0x18;
        let program = stores(&[
            (GPIO + 0x08, mask),
            (GPIO + 0x24, mask),
            (conf0, 0x4100), // USB_PAD_ENABLE=1, PAD_PULL_OVERRIDE=1, DP_PULLUP=0
            (conf0, 0x0200), // USB_PAD_ENABLE=0: GPIO matrix takes both pads
            (conf0, 0x4200), // USB_PAD_ENABLE=1, DP_PULLUP=1: USB PHY reclaims both pads
        ]);
        let mut chip = program.chip_on(&[19, 20]);
        assert_eq!(chip.drive(19), PadDrive::Off);
        assert_eq!(chip.drive(20), PadDrive::UsbPullUp);
        // Overriding DP_PULLUP off drops GPIO20's USB pull-up while still blocking GPIO output.
        assert_eq!(chip.run_until(c(1000)), Some(image_at(c(8))));
        assert_eq!(chip.drive(19), PadDrive::Off);
        assert_eq!(chip.drive(20), PadDrive::Off);
        // Clearing USB_PAD_ENABLE lets the GPIO matrix drive both pads high.
        assert_eq!(chip.run_until(c(1000)), Some(image_at(c(11))));
        assert_eq!(chip.drive(19), PadDrive::High);
        assert_eq!(chip.drive(20), PadDrive::High);
        // Setting USB_PAD_ENABLE and DP_PULLUP returns GPIO19 to Off and GPIO20 to UsbPullUp.
        assert_eq!(chip.run_until(c(1000)), Some(image_at(c(14))));
        assert_eq!(chip.drive(19), PadDrive::Off);
        assert_eq!(chip.drive(20), PadDrive::UsbPullUp);
        assert_eq!(chip.run_until(c(1000)), None);
    }

    /// Enabling `IN_TOKEN_REC_IN_EP1` wakes a core in `WAITI` at the 1 ms USB frame boundary
    /// (480,000 ticks = 40,000 cycles at 40 MHz).
    #[test]
    fn in_token_rec_in_ep1_wakes_waiti_at_the_1_ms_frame() {
        let mut program = Program::new(&[
            0x600c_2000 + 4 * 96, // INTERRUPT_CORE0_USB_INTR_MAP_REG
            USB_SERIAL_JTAG + 0x10,
            USB_SERIAL_JTAG + 0x14,
            1 << 8,
            0xfff,
        ]);
        program
            .l32r(2, 0)
            .movi(3, 1)
            .rri8(6, 3, 2, 0) // map source 96 -> CPU int 1 (level 1)
            .l32r(2, 2)
            .l32r(3, 4)
            .rri8(6, 3, 2, 0) // INT_CLR = 0xfff
            .l32r(2, 1)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0) // INT_ENA = TOKEN_IN_EP1
            .movi(7, 2)
            .wsr(7, INTENABLE)
            .movi(7, 0)
            .wsr(7, PS)
            .raw(&WAITI)
            .raw(&LOOP);
        let mut chip = program.chip();
        assert_eq!(chip.run_until(c(39_999)), None);
        assert_eq!(
            chip.run_until(c(50_000)),
            Some(Halt::Fault(
                c(40_004),
                Fault::UnmappedFetch(pro(0x4000_0300))
            ))
        );
    }

    /// A store to a block the model does not simulate ends the run at the store, naming the
    /// block and what it is.
    #[test]
    fn a_store_to_a_block_the_model_does_not_simulate_ends_the_run() {
        let otg = "the USB OTG port that TinyUSB, USB MSC and USB HID use";
        let refused = [
            (0x6003_9000, "USB_WRAP", otg),
            (0x6003_9004, "USB_WRAP", otg),
            (0x6003_1204, "RADIO", "the Wi-Fi and Bluetooth radio"),
            (0x6000_885c, "SENS", "the touch sensor that touchRead uses"),
        ];
        for (address, block, what) in refused {
            let program = store_after_two_loads(address, 1, 0);
            assert_eq!(
                program.chip().run_until(c(1000)),
                Some(Halt::Fault(
                    c(2),
                    Fault::Refused(Refused::Unsimulated(block, what), pro(program.entry() + 6))
                )),
                "{address:#x}"
            );
        }
    }

    /// A load of a UART's `STATUS` or of `EP1_CONF` keeps the lines. A load of a FIFO takes a
    /// byte and a store to a status word may start a transfer, so each of those still moves them.
    #[test]
    fn only_a_load_of_a_status_word_keeps_the_lines() {
        for base in uart::BASES {
            assert!(!Soc::load_moves_lines(base + 0x1c), "{base:#x}");
            assert!(Soc::load_moves_lines(base), "{base:#x}");
            assert!(Soc::access_moves_lines(base + 0x1c), "{base:#x}");
        }
        assert!(!Soc::load_moves_lines(USB_SERIAL_JTAG + 0x04));
        assert!(!Soc::load_moves_lines(rng::WDEV_RND_REG));
        assert!(!Soc::load_moves_lines(RTC_CNTL + sar::SENS + 0x0c));
        assert!(Soc::load_moves_lines(RTC_CNTL + sar::SENS - 4));
        assert!(Soc::load_moves_lines(USB_SERIAL_JTAG));
        assert!(Soc::access_moves_lines(USB_SERIAL_JTAG + 0x04));
        assert!(Soc::load_moves_lines(USB_SERIAL_JTAG + 0x08));
    }

    /// A store to `SYSTIMER_UNIT0_OP_REG` or `SYSTIMER_UNIT1_OP_REG` keeps a straight run going
    /// while LEDC has no output waiting, and ends it once LEDC has output waiting. Stores to
    /// other SYSTIMER registers still move the lines.
    #[test]
    fn a_systimer_op_store_keeps_a_straight_run_unless_ledc_has_output() {
        struct Counting<'a> {
            inner: soc::CoreBus<'a>,
            polls: usize,
        }

        impl Bus for Counting<'_> {
            fn instruction_bus(&self, addr: u32) -> bool {
                self.inner.instruction_bus(addr)
            }
            fn fetch(&mut self, now: Cycle, addr: u32) -> Result<u32, Exit> {
                self.inner.fetch(now, addr)
            }
            fn load(&mut self, now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
                self.inner.load(now, addr, width)
            }
            fn store(
                &mut self,
                now: Cycle,
                addr: u32,
                width: Width,
                value: u32,
            ) -> Result<(), Exit> {
                self.inner.store(now, addr, width, value)
            }
            fn interrupts(&mut self, now: Cycle) -> u32 {
                self.polls += 1;
                self.inner.interrupts(now)
            }
            fn begin_step(&mut self, now: Cycle) {
                self.inner.begin_step(now);
            }
            fn access_moves_lines(&self, addr: u32) -> bool {
                self.inner.access_moves_lines(addr)
            }
            fn load_moves_lines(&self, addr: u32) -> bool {
                self.inner.load_moves_lines(addr)
            }
            fn next_event(&mut self, now: Cycle) -> Option<Cycle> {
                self.inner.next_event(now)
            }
            fn yields(&self) -> bool {
                self.inner.yields()
            }
            fn code_version(&self) -> Option<u64> {
                self.inner.code_version()
            }
            fn fetch_held(&self) -> bool {
                self.inner.fetch_held()
            }
        }

        let mut program = Program::new(&[SYSTIMER, 1 << 30]);
        program.l32r(2, 0).l32r(3, 1).movi(5, 40);
        let top = program.pc();
        program
            .s32i(3, 2, 0x04)
            .s32i(3, 2, 0x08)
            .rri8(2, 4, 2, 0x44)
            .addi(5, 5, -1)
            .bnez(5, top)
            .raw(&LOOP);

        let mut chip = program.chip();
        {
            let bus = chip.soc.bus();
            assert!(!bus.access_moves_lines(SYSTIMER + 0x04));
            assert!(!bus.access_moves_lines(SYSTIMER + 0x08));
            for offset in [0x00, 0x20, 0x34, 0x50, 0x64, 0x6c] {
                assert!(bus.access_moves_lines(SYSTIMER + offset), "{offset:#x}");
            }
        }
        let mut core = chip.cores.core(CoreId::Pro).clone();
        let mut bus = Counting {
            inner: chip.soc.bus(),
            polls: 0,
        };
        let stop = core.run_until(&mut bus, Cycle(500));
        assert_eq!(stop, orbe_xtensa::Stop::Spin);
        assert!(core.a(4) > 0, "snapshot latched a nonzero count");
        assert!(
            bus.polls < 15,
            "80 OP stores stayed in one straight run (polls = {})",
            bus.polls
        );

        // Once LEDC has output waiting, a SYSTIMER OP store rearms the run and ends the straight
        // run so the LEDC record and drive move are delivered on time.
        let mut ledc_prog = Program::new(&[SYSTIMER, 1 << 30]);
        ledc_prog.l32r(2, 0).l32r(3, 1).movi(5, 20);
        let top = ledc_prog.pc();
        ledc_prog
            .s32i(3, 2, 0x04)
            .s32i(3, 2, 0x08)
            .addi(5, 5, -1)
            .bnez(5, top)
            .raw(&LOOP);
        let setup = [ledc_on(3), duty(2).to_vec()].concat();
        let mut chip = ledc_prog.chip();
        for &(addr, value) in &setup {
            chip.soc
                .bus()
                .store(Cycle(0), addr, Width::Word, value)
                .unwrap();
        }
        chip.soc.rearmed = false;
        chip.soc.changed = None;
        chip.soc.ledc.settle(c(10), chip.soc.clock.source.apb());
        assert!(chip.soc.ledc.has_output());
        {
            let bus = chip.soc.bus();
            assert!(bus.access_moves_lines(SYSTIMER + 0x04));
            assert!(bus.access_moves_lines(SYSTIMER + 0x08));
        }
        let mut core = chip.cores.core(CoreId::Pro).clone();
        let mut bus = Counting {
            inner: chip.soc.bus(),
            polls: 0,
        };
        assert_eq!(core.run_until(&mut bus, Cycle(100)), orbe_xtensa::Stop::Bus);
        assert!(
            bus.inner.soc.rearmed,
            "OP store rearmed while LEDC output waited"
        );
    }

    /// A USB Serial/JTAG store while LEDC has output waiting rearms the run, as a SYSTIMER store
    /// does, in a release build as in a debug one. A release build once skipped the rearm for a
    /// USB store alone, so `Serial.print` beside a PWM pin ran differently there.
    #[test]
    fn a_usb_store_rearms_the_run_while_ledc_output_waits() {
        let setup = [ledc_on(3), duty(2).to_vec()].concat();
        let mut chip = Program::new(&[]).raw(&LOOP).chip();
        for &(addr, value) in &setup {
            chip.soc
                .bus()
                .store(Cycle(0), addr, Width::Word, value)
                .unwrap();
        }
        chip.soc.ledc.settle(c(10), chip.soc.clock.source.apb());
        assert!(chip.soc.ledc.has_output());
        chip.soc.rearmed = false;
        chip.soc
            .bus()
            .store(Cycle(10), USB_SERIAL_JTAG, Width::Word, u32::from(b'h'))
            .unwrap();
        assert!(chip.soc.rearmed, "a USB store rearmed the run");
    }

    /// A load from a block the model does not simulate ends the run at the load, where one
    /// from a block it runs is listed and reads 0.
    #[test]
    fn a_load_of_a_block_the_model_does_not_simulate_ends_the_run() {
        let mut program = Program::new(&[0x6003_9000]);
        program.l32r(2, 0);
        let load = program.pc();
        program.rri8(2, 3, 2, 0).raw(&LOOP);
        let otg = "the USB OTG port that TinyUSB, USB MSC and USB HID use";
        let mut chip = program.chip();
        assert_eq!(
            chip.run_until(c(1000)),
            Some(Halt::Fault(
                c(1),
                Fault::Refused(Refused::Unsimulated("USB_WRAP", otg), pro(load))
            ))
        );
        assert_eq!(chip.unmodeled().count(), 0);

        let mut program = Program::new(&[0x6000_8480]);
        program.l32r(2, 0).rri8(2, 3, 2, 0).raw(&LOOP);
        let mut chip = program.chip();
        assert_eq!(chip.run_until(c(1000)), None);
        let touched: Vec<(u32, Touch)> = chip.unmodeled().collect();
        assert_eq!(touched.len(), 1);
        assert_eq!(touched[0].0, 0x6000_8480);
        assert!(!touched[0].1.write);
    }

    /// Each write that changes a register the model keeps without running its effect is
    /// listed, with the PC of its own store, and the word keeps it. A write that leaves the word
    /// as it was is not listed. On SYSTEM's gates only a change of a bit the model keeps without
    /// running counts, and on `GPIO_PINn` only a change of a synchronizer or `CONFIG` bit.
    #[test]
    fn each_change_to_a_register_whose_effect_does_not_run_is_listed_and_kept() {
        let system = [(0x18, 1 << 29), (0x20, 1 << 1)];
        let spi0 = (0x18..=0x20)
            .step_by(4)
            .map(|offset| (0x6000_3000 + offset, 0x40));
        let system = system.map(|(offset, bit)| (SYSTEM + offset, bit));
        for (address, value) in system
            .into_iter()
            .chain(spi0)
            .chain([(RTC_CNTL + 0x74, 0x40), (GPIO + 0x74 + 4 * 21, 1 << 3)])
        {
            let mut program = Program::new(&[address, value, 0]);
            program.l32r(2, 0).l32r(3, 1).l32r(4, 2);
            let first = program.pc();
            program.rri8(6, 3, 2, 0);
            let second = program.pc();
            program.rri8(6, 4, 2, 0).rri8(6, 4, 2, 0).raw(&LOOP);
            let mut chip = program.chip();
            chip.soc.restore(address, 0);
            assert_eq!(chip.run_until(c(1000)), None, "{address:#x}");
            let listed: Vec<(u32, u32)> = chip
                .unmodeled()
                .map(|(at, touch)| (at, touch.pc.pc))
                .collect();
            assert_eq!(
                listed,
                [(address, first), (address, second)],
                "{address:#x}"
            );
            assert!(chip.unmodeled().all(|(_, touch)| touch.write && touch.kept));
            assert_eq!(chip.soc.bus().load(Cycle(0), address, Width::Word), Ok(0));
        }
        let mut chip = store_after_two_loads(SYSTEM + 0x18, 1 << 6 | 1 << 2, 0).chip();
        chip.soc.restore(SYSTEM + 0x18, 0);
        assert_eq!(chip.run_until(c(1000)), None);
        assert_eq!(chip.unmodeled().count(), 0, "SPI2 runs its clock bit");
        let mut chip = store_after_two_loads(GPIO + 0x74, 1 << 2 | 2 << 7 | 1 << 13, 0).chip();
        assert_eq!(chip.run_until(c(1000)), None);
        assert_eq!(chip.unmodeled().count(), 0, "GPIO_PIN0 runs the rest");
    }

    /// A jump to itself with every interrupt masked ends the run as halted once no watchdog
    /// runs and no source reaches the NMI line, as IDF's print-and-halt panic ends. While a
    /// watchdog runs, or a source is routed to the NMI line, the core spins on.
    #[test]
    fn a_jump_to_itself_that_nothing_can_leave_halts_the_run() {
        let mut program = Program::new(&[]);
        program.raw(&LOOP);
        let quiet = |chip: &mut Esp32s3| {
            chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
            chip.soc.watchdogs.write_rtc(Tick(0), 0x98, 0).unwrap();
        };
        let mut chip = program.chip();
        quiet(&mut chip);
        assert_eq!(
            chip.run_until(c(1000)),
            Some(Halt::Fault(c(0), Fault::Halted(pro(program.entry()))))
        );
        assert_eq!(program.chip().run_until(c(1000)), None, "a watchdog runs");
        let mut nmi = program.chip();
        quiet(&mut nmi);
        nmi.soc.restore(0x600c_2000, 14);
        assert_eq!(
            nmi.run_until(c(1000)),
            None,
            "a source reaches the NMI line"
        );
    }

    /// SPI2's reset bit puts its registers back to power-on, and an access while the bit holds
    /// it, or while a block's clock is off, ends the run at that access.
    #[test]
    fn a_peripheral_reset_clears_its_registers_and_a_held_or_unclocked_block_ends_the_run() {
        let user1 = SPI2 + 0x14;
        let mut program = Program::new(&[user1, 0x1234, SYSTEM + 0x20, 1 << 6, 0]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0)
            .l32r(4, 2)
            .l32r(5, 3)
            .l32r(7, 4)
            .rri8(6, 5, 4, 0)
            .rri8(6, 7, 4, 0)
            .raw(&LOOP);
        let mut chip = program.chip();
        assert_eq!(chip.run_until(c(1000)), None);
        assert_eq!(
            chip.soc.bus().load(Cycle(0), user1, Width::Word),
            Ok(0xb841_0007)
        );

        let mut program = Program::new(&[SYSTEM + 0x20, 1 << 6, user1]);
        program.l32r(2, 0).l32r(3, 1).rri8(6, 3, 2, 0).l32r(4, 2);
        let load = program.pc();
        program.rri8(2, 5, 4, 0).raw(&LOOP);
        let held = Refused::Register("SPI2", "held_in_reset");
        assert_eq!(
            program.chip().run_until(c(1000)),
            Some(Halt::Fault(c(4), Fault::Refused(held, pro(load))))
        );

        let program = store_after_two_loads(0x6001_9000, 0, 0);
        let off = Refused::Register("LEDC", "clock_off");
        assert_eq!(
            program.chip().run_until(c(1000)),
            Some(Halt::Fault(
                c(2),
                Fault::Refused(off, pro(program.entry() + 6))
            ))
        );
    }

    /// A write that gives GPIO26, or a flash pad, GPIO27 to GPIO32, another IO_MUX function takes
    /// it from SPI0 and SPI1 and ends the run. GPIO27 and GPIO28 carry data only on four lines.
    /// Their GPIO output enable and their matrix output reach no pad on function 0, so those
    /// writes finish, as do one that keeps function 0, as IDF's start-up writes those pads, and
    /// the same writes on the pads beside them.
    #[test]
    fn a_write_that_takes_a_flash_pad_ends_the_run() {
        // What reads the flash on 0, 1, 2 and 4 lines, 0 being no read yet.
        let read = |chip: &mut Esp32s3, lines: u8| {
            let command = match lines {
                0 => return,
                1 => 0x0b,
                2 => 0xbb,
                _ => 0xeb,
            };
            let mut flash = flash::Flash::new(vec![0xff; 0x1000].into());
            let spi1 = &mut chip.soc.spi1;
            spi1.transact(
                Tick(0),
                command,
                0,
                Some((24, 0)),
                0,
                &[],
                4,
                Some(&mut flash),
            )
            .unwrap();
            assert_eq!(spi1.lines(), lines);
        };
        let gpio = 1 << 12 | 0x800;
        for (pad, lines) in (26..=32).flat_map(|pad| [0, 1, 2, 4].map(|lines| (pad, lines))) {
            let mux = IO_MUX + 4 + 4 * pad;
            let program = store_after_two_loads(mux, gpio, 0);
            let pc = pro(program.entry() + 6);
            let limit = |name| Fault::Refused(Refused::Register(name, "flash_quad_pin"), pc);
            let fault = match (pad, lines) {
                (26, _) => Some(Fault::FlashCommand(FlashRefusal::Pads, pc)),
                (27, 0..4) => Some(limit("GPIO27")),
                (28, 0) => Some(limit("GPIO28")),
                (28, 1..4) => None,
                _ => Some(Fault::FlashPin(pad as u8, pc)),
            };
            let mut chip = program.chip();
            read(&mut chip, lines);
            let halt = chip.run_until(c(1000));
            let expected = fault.map(|fault| Halt::Fault(c(2), fault));
            assert_eq!(halt, expected, "GPIO{pad} on {lines} lines");
            let mut chip = store_after_two_loads(mux, 0xa0a, 0).chip();
            read(&mut chip, lines);
            assert_eq!(chip.run_until(c(1000)), None, "GPIO{pad} keeps function 0");
            // With its input off, only a pad the data comes in on is lost.
            let fault = match (pad, lines) {
                (27, 0) => Some(limit("GPIO27")),
                (28, 0) => Some(limit("GPIO28")),
                (27 | 28, 4) | (31, _) | (32, 2..) => Some(Fault::FlashPin(pad as u8, pc)),
                _ => None,
            };
            let mut chip = store_after_two_loads(mux, 0x80a, 0).chip();
            read(&mut chip, lines);
            let expected = fault.map(|fault| Halt::Fault(c(2), fault));
            let halt = chip.run_until(c(1000));
            assert_eq!(halt, expected, "GPIO{pad}'s input off on {lines} lines");
        }
        // An octal PSRAM's data and strobe are GPIO33 to GPIO37 on function 4. They are free
        // before start-up puts them there, and on a chip with no PSRAM.
        for (pad, psram) in (33..=38).flat_map(|pad| [(pad, true), (pad, false)]) {
            let mux = IO_MUX + 4 + 4 * pad;
            for (before, after, takes) in [
                (4, 2, true),
                (4, 1, true),
                (4, 4, false),
                (1, 4, false),
                (1, 2, false),
            ] {
                let program = store_after_two_loads(mux, after << 12 | 0xf00, 0);
                let mut chip = program.chip();
                if psram {
                    chip.use_psram(PsramKind::Octal8Mb);
                }
                chip.soc
                    .gpio
                    .write_io_mux(4 + 4 * pad, before << 12)
                    .unwrap();
                let fault = Fault::FlashCommand(FlashRefusal::Pads, pro(program.entry() + 6));
                let expected = (takes && psram && pad < 38).then_some(Halt::Fault(c(2), fault));
                let halt = chip.run_until(c(1000));
                let case = format!("GPIO{pad}, PSRAM {psram}, function {before} to {after}");
                assert_eq!(halt, expected, "{case}");
            }
        }
        for pad in [21, 26, 27, 28, 29, 30, 31, 32, 33] {
            let (enable, bit) = if pad < 32 {
                (0x20, 1 << pad)
            } else {
                (0x2c, 1 << (pad - 32))
            };
            let mut writes = vec![
                (GPIO + enable, bit),
                (GPIO + enable + 4, bit),
                (GPIO + 0x554 + 4 * pad, 0x80),
            ];
            if pad == 21 || pad == 33 {
                writes.push((IO_MUX + 4 + 4 * pad, gpio));
            }
            for (address, value) in writes {
                let halt = store_after_two_loads(address, value, 0)
                    .chip()
                    .run_until(c(1000));
                assert!(
                    !matches!(halt, Some(Halt::Fault(..))),
                    "GPIO{pad} {address:#x}: {halt:?}"
                );
            }
        }
    }

    /// A command started on SPI0, the cache's controller, ends the run.
    #[test]
    fn a_command_on_spi0_ends_the_run() {
        let program = store_after_two_loads(0x6000_3000, 1 << 18, 0);
        assert_eq!(
            program.chip().run_until(c(1000)),
            Some(Halt::Fault(
                c(2),
                Fault::FlashCommand(FlashRefusal::Spi0, pro(program.entry() + 6))
            ))
        );
    }

    /// Enabling SPI1 interrupts, auto-wait-idle, auto-suspend or manual suspend/resume ends the
    /// run loudly with `chip.unsupported_setting`.
    #[test]
    fn unsupported_spi1_controls_end_the_run() {
        const SPI1: u32 = 0x6000_2000;
        let cases = [
            (SPI1 + spi1::INT_ENA, 1, Refused::Interrupt("SPI1")),
            (
                SPI1 + spi1::WAITI_CTRL,
                spi1::WAITI_EN,
                Refused::Register("SPI1", "auto_wait_idle"),
            ),
            (
                SPI1 + spi1::SUS_CTRL,
                spi1::FLASH_PES_EN,
                Refused::Register("SPI1", "auto_suspend"),
            ),
            (
                SPI1 + spi1::SUS_CMD,
                spi1::SUS_CMD_UNRUN,
                Refused::Register("SPI1", "suspend"),
            ),
        ];
        for (address, value, expected) in cases {
            let program = store_after_two_loads(address, value, 0);
            assert_eq!(
                program.chip().run_until(c(1000)),
                Some(Halt::Fault(
                    c(2),
                    Fault::Refused(expected, pro(program.entry() + 6))
                )),
                "{address:#x} = {value:#x}"
            );
        }
        // Clearing WAITI_EN / FLASH_PES_EN / INT_ENA is allowed (as IDF does during init).
        for address in [
            SPI1 + spi1::INT_ENA,
            SPI1 + spi1::WAITI_CTRL,
            SPI1 + spi1::SUS_CTRL,
            SPI1 + spi1::SUS_CMD,
        ] {
            let mut chip = store_after_two_loads(address, 0, 0).chip();
            assert_eq!(chip.run_until(c(1000)), None, "clear {address:#x}");
        }
    }

    /// A load from a cache window ends the run where the MMU maps no flash: on a chip with no
    /// flash, through an invalid entry, and through a PSRAM entry.
    #[test]
    fn a_load_the_mmu_maps_to_no_flash_ends_the_run() {
        let load = |address: u32| {
            let mut program = Program::new(&[address]);
            program.l32r(2, 0).rri8(2, 3, 2, 0).raw(&LOOP);
            program
        };
        let program = load(0x3c00_0010);
        assert_eq!(
            program.chip().run_until(c(1000)),
            Some(Halt::Fault(
                c(1),
                Fault::UnmappedLoad {
                    address: 0x3c00_0010,
                    pc: pro(program.entry() + 3)
                }
            )),
            "no flash"
        );
        for (entry, mapped) in [(0, true), (1 << 14, false), (1 << 15, false)] {
            let mut chip = program.chip();
            let mut flash = Flash::new(vec![0xa5; 0x1_0000].into());
            flash.write_mmu(0, entry);
            chip.soc.attach_flash(flash);
            let halt = chip.run_until(c(1000));
            if mapped {
                assert_eq!(halt, None, "entry {entry:#x}");
                assert_eq!(chip.cores.core(CoreId::Pro).a(3), 0xa5a5_a5a5);
            } else {
                assert!(
                    matches!(halt, Some(Halt::Fault(_, Fault::UnmappedLoad { .. }))),
                    "entry {entry:#x}: {halt:?}"
                );
            }
        }
    }

    #[test]
    fn a_watchdog_left_running_ends_the_run_at_its_first_stage() {
        let mut program = Program::new(&[]);
        program.raw(&WAITI).raw(&LOOP);
        let mut chip = program.chip();
        let expiry = Watchdogs::new(XTAL)
            .deadline()
            .expect("a watchdog runs at power-on");
        assert_eq!(chip.run_until(Tick(expiry.at.0 - 1)), None);
        assert_eq!(
            chip.run_until(Tick(u64::MAX - 1)),
            Some(Halt::Fault(expiry.at, TIMG0_FLASHBOOT))
        );
        assert_eq!(chip.run_until(Tick(u64::MAX - 1)), None, "ended");
    }

    /// `l32r`, `l32r`, then `s32i` of the second literal to the first plus `offset`.
    fn store_after_two_loads(address: u32, value: u32, offset: u8) -> Program {
        let mut program = Program::new(&[address, value]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, offset)
            .raw(&LOOP);
        program
    }

    #[test]
    fn a_drive_change_on_the_watchdogs_last_cycle_comes_before_its_fault() {
        // Holds timer group 0's first stage to `hold` cycles, then raises GPIO21's enable.
        let program = |hold: u32| {
            let mut program = Program::new(&[TIMG0, hold, GPIO, GPIO21]);
            program
                .l32r(2, 0)
                .l32r(3, 1)
                .rri8(6, 3, 2, 0x50)
                .l32r(4, 2)
                .l32r(5, 3)
                .rri8(6, 5, 4, 0x24)
                .raw(&LOOP);
            program
        };
        let Some(Halt::Change { at: store, .. }) = program(1000).chip().run_until(c(1000)) else {
            panic!("the store changes GPIO21");
        };
        let at = Tick(store.0 + XTAL);
        for step in [1, 1000] {
            let mut chip = program((at.0 / XTAL) as u32).chip();
            assert_eq!(
                halts(&mut chip, 1000, step),
                [
                    (image_at(store), PadDrive::Low),
                    (Halt::Fault(at, TIMG0_FLASHBOOT), PadDrive::Low),
                ],
                "limits {step} apart"
            );
        }

        let mut chip = program(1).chip();
        let seen = halts(&mut chip, 1000, 1000);
        assert!(
            matches!(
                seen[..],
                [(Halt::Fault(at, TIMG0_FLASHBOOT), PadDrive::Off)] if at < store
            ),
            "a hold below the count ends the run before the drive changes: {seen:?}"
        );
    }

    /// Routes GPIO12 to SPI2's CS, turns SPI2's clock on, then syncs and starts a transfer of
    /// an 8-bit command with `user`, and then stores `then`'s value to its address.
    fn transfer(user: u32, then: Option<(u32, u32)>) -> Program {
        let (address, value) = then.unwrap_or_default();
        let mut program = Program::new(&[
            IO_MUX,
            1 << 12,
            GPIO + 0x500,
            110,
            SPI2,
            user,
            1 << 24,
            0x3,
            1 << 23,
            address,
            value,
        ]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0x34)
            .l32r(2, 2)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0x84)
            .l32r(2, 4)
            .l32r(3, 5)
            .rri8(6, 3, 2, 0x10)
            .l32r(3, 7)
            .rri8(6, 3, 2, 0xe8)
            .l32r(3, 8)
            .rri8(6, 3, 2, 0x00)
            .l32r(3, 6)
            .rri8(6, 3, 2, 0x00);
        if then.is_some() {
            program.l32r(2, 9).l32r(3, 10).rri8(6, 3, 2, 0x00);
        }
        program.raw(&LOOP);
        program
    }

    /// A load of a SYSTIMER register moves no line, so the core spins on after it without
    /// asking the peripherals again. A run split after the load starts a slice there, which
    /// asks them. Either way the chip holds the same state at the end, as a run from a
    /// snapshot and a run from the last commit must.
    #[test]
    fn a_run_split_after_a_systimer_load_holds_what_one_run_holds() {
        let mut program = Program::new(&[SYSTIMER + 0x40, 1_000_000]);
        program
            .l32r(2, 0)
            .rri8(2, 3, 2, 0)
            .l32r(4, 1)
            .rri8(0xc, 4, 4, 0xff)
            .raw(&BNEZ_A4_BACK_3)
            .raw(&LOOP);
        let mut whole = program.chip();
        assert_eq!(whole.run_until(c(1000)), None);
        for split in [10, 100, 500, 999] {
            let mut chip = program.chip();
            assert_eq!(chip.run_until(c(split)), None);
            assert_eq!(chip.run_until(c(1000)), None);
            chip.take_bookkeeping(&whole);
            // The test's own budget of slices counts each call's slices.
            chip.cores.slices_left = whole.cores.slices_left;
            assert_eq!(
                orbe_mcu::digest(&chip),
                orbe_mcu::digest(&whole),
                "split at cycle {split}"
            );
        }
    }

    #[test]
    fn a_transfer_ends_in_a_record_halt_however_the_run_splits() {
        let program = transfer(1 << 31, None);
        let run = |step: u64| {
            let mut chip = program.chip_on(&[12]);
            let mut seen = Vec::new();
            let mut limit = 0;
            while limit < 1000 {
                limit = (limit + step).min(1000);
                while let Some(halt) = chip.run_until(c(limit)) {
                    seen.push((
                        halt,
                        chip.drive(12),
                        chip.take_transfers().collect::<Vec<_>>(),
                        chip.tick(),
                    ));
                }
            }
            seen
        };
        let seen = run(1000);
        let [
            (routed, drive, ref none, _),
            (
                Halt::Change {
                    at,
                    image: false,
                    record: true,
                    sample: false,
                },
                _,
                ref sent,
                core,
            ),
        ] = seen[..]
        else {
            panic!("a CS route, then a transfer: {seen:?}");
        };
        assert!(matches!(
            routed,
            Halt::Change {
                image: true,
                record: false,
                ..
            }
        ));
        assert_eq!(drive, PadDrive::High, "CS idles high once routed");
        assert!(none.is_empty());
        let [ref transfer] = sent[..] else {
            panic!("one transfer: {sent:?}");
        };
        assert_eq!(transfer.end, at);
        assert!(
            core.0 <= at.0 + 2 * XTAL,
            "the core stops in the `j` that reaches the end, not at the limit: {core:?}"
        );
        assert_eq!(
            transfer.end.0 - transfer.start.0,
            8 * XTAL,
            "8 clocks at the crystal"
        );
        assert_eq!(transfer.pads.cs, Some(12));
        assert_eq!(transfer.pads.sclk, None);
        assert_eq!(
            transfer.phases,
            [Phase {
                bits: 8,
                lanes: 1,
                value: 0
            }]
        );
        for step in [1, 2, 3, 7] {
            assert_eq!(run(step), seen, "limits {step} apart");
        }
    }

    /// A turn of SPI2's clock off while it sends ends the run at its store. A GDMA reset bit
    /// that a transfer from the CPU buffer leaves set does not.
    #[test]
    fn spi2_clock_off_while_it_sends_ends_the_run() {
        let program = transfer(1 << 31, Some((SYSTEM + 0x18, 0xf9c1_e06f & !(1 << 6))));
        let off = Refused::Register("SPI2", "clock_off_while_sending");
        assert_eq!(
            program.chip_on(&[]).run_until(c(1000)),
            Some(Halt::Fault(
                c(17),
                Fault::Refused(off, pro(program.entry() + 17 * 3))
            ))
        );
        let program = transfer(1 << 31, Some((SYSTEM + 0x24, 0x1fe)));
        let halt = program.chip_on(&[]).run_until(c(1000));
        assert!(
            matches!(halt, Some(Halt::Change { record: true, .. })),
            "{halt:?}"
        );
    }

    const DESCRIPTOR: u32 = 0x3fce_0000;
    const BUFFER: u32 = 0x3fca_0000;

    /// A chip with GDMA clocked and out of reset, its channel 0 started on SPI2 at one
    /// descriptor for the 8 bytes at `buffer`, and SPI2 set and synced to send 8 bytes from
    /// DMA, with no CS setup or hold, at the crystal.
    fn dma_chip(buffer: u32) -> Esp32s3 {
        let mut program = Program::new(&[]);
        program.raw(&LOOP);
        let mut chip = program.chip_on(&[]);
        let soc = &mut chip.soc;
        soc.poke(buffer, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let head: u32 = 1 << 31 | 1 << 30 | 8 << 12 | 8;
        let descriptor: Vec<u8> = [head, buffer, 0]
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        soc.poke(DESCRIPTOR, &descriptor);
        for (cycle, address, value) in [
            (1, SYSTEM + 0x1c, 0x640),
            (2, SYSTEM + 0x24, 0x1be),
            (3, GDMA + 0xa8, 0),
            (4, GDMA + 0x80, DESCRIPTOR & 0xf_ffff | 1 << 21),
            (5, SPI2 + 0x10, 1 << 27),
            (6, SPI2 + 0x1c, 63),
            (7, SPI2 + 0x30, 1 << 28),
            (8, SPI2 + 0xe8, 0x3),
            (9, SPI2, 1 << 23),
        ] {
            assert_eq!(
                soc.bus().store(Cycle(cycle), address, Width::Word, value),
                Ok(())
            );
        }
        chip
    }

    /// `dma_chip` with its transfer started at cycle 10, which runs for 64 crystal cycles.
    fn sending(buffer: u32) -> Esp32s3 {
        let mut chip = dma_chip(buffer);
        assert_eq!(
            chip.soc.bus().store(Cycle(10), SPI2, Width::Word, 1 << 24),
            Ok(())
        );
        assert!(chip.soc.spi[0].busy(c(73)) && !chip.soc.spi[0].busy(c(74)));
        chip
    }

    /// While a transfer sends from GDMA, a store into a byte of its descriptors or buffers ends
    /// the run, before it lands. A store beside them, or after the transfer, lands.
    #[test]
    fn a_store_into_a_list_a_running_dma_transfer_sends_from_ends_the_run() {
        let refused = Some(Ending::Refused(Refused::Register("GDMA", "buffer_write")));
        for (address, width) in [
            (BUFFER + 4, Width::Word),
            (BUFFER + 7, Width::Byte),
            (BUFFER - 1, Width::Half),
            (DESCRIPTOR + 8, Width::Word),
        ] {
            let mut chip = sending(BUFFER);
            assert_eq!(
                chip.soc.bus().store(Cycle(11), address, width, 0),
                Err(Exit::Stop),
                "{address:#x}"
            );
            assert_eq!(chip.soc.ending, refused, "{address:#x}");
            assert_eq!(
                chip.soc.bus().load(Cycle(12), BUFFER + 4, Width::Word),
                Ok(0x0807_0605)
            );
        }
        let mut chip = sending(BUFFER);
        for address in [BUFFER + 8, BUFFER - 4, DESCRIPTOR + 12] {
            assert_eq!(
                chip.soc.bus().store(Cycle(11), address, Width::Word, 0),
                Ok(())
            );
        }
        assert_eq!(
            chip.soc.bus().store(Cycle(74), BUFFER, Width::Word, 0),
            Ok(())
        );
        assert_eq!(chip.soc.ending, None);
    }

    /// IDF's `esp_system_reset_modules_on_exit`, which its restart and panic paths run, sets
    /// these bits of `SYSTEM_PERIP_RST_EN1_REG`: `SYSTEM_DMA_RST` and the crypto and SDIO host
    /// resets. While a transfer sends from GDMA that store ends the run with GDMA's
    /// `reset_while_sending`, before it lands. Once the transfer has ended it lands.
    #[test]
    fn a_restart_while_a_transfer_sends_from_gdma_ends_the_run() {
        const RESTART_RST_EN1: u32 = 1 << 7 | 1 << 6 | 1 << 5 | 1 << 4 | 1 << 3 | 1 << 2 | 1 << 1;
        let mut chip = sending(BUFFER);
        let before = chip
            .soc
            .bus()
            .load(Cycle(11), SYSTEM + 0x24, Width::Word)
            .unwrap();
        assert_eq!(
            chip.soc.bus().store(
                Cycle(11),
                SYSTEM + 0x24,
                Width::Word,
                before | RESTART_RST_EN1
            ),
            Err(Exit::Stop)
        );
        let refused = Refused::Register("GDMA", "reset_while_sending");
        assert_eq!(chip.soc.ending, Some(Ending::Refused(refused)));
        assert_eq!(
            chip.soc.bus().load(Cycle(12), SYSTEM + 0x24, Width::Word),
            Ok(before)
        );
        let mut chip = sending(BUFFER);
        assert_eq!(
            chip.soc.bus().store(
                Cycle(74),
                SYSTEM + 0x24,
                Width::Word,
                before | RESTART_RST_EN1
            ),
            Ok(())
        );
        assert_eq!(chip.soc.ending, None);
        assert_eq!(
            chip.soc.bus().load(Cycle(75), SYSTEM + 0x24, Width::Word),
            Ok(before | RESTART_RST_EN1)
        );
    }

    /// While a transfer sends from GDMA, a GDMA reset or a turn of its clock off ends the run,
    /// as SPI2's own do. Once the transfer has ended, each lands. A transfer started while GDMA's
    /// clock is off has no channel to feed it.
    #[test]
    fn a_gate_change_that_stops_a_running_dma_transfer_ends_the_run() {
        for (address, value, block, setting) in [
            (SYSTEM + 0x24, 0x1fe, "GDMA", "reset_while_sending"),
            (SYSTEM + 0x1c, 0x600, "GDMA", "clock_off_while_sending"),
            (
                SYSTEM + 0x18,
                0xf9c1_e02f,
                "SPI2",
                "clock_off_while_sending",
            ),
            (SYSTEM + 0x20, 1 << 6, "SPI2", "reset_while_sending"),
        ] {
            let mut chip = sending(BUFFER);
            assert_eq!(
                chip.soc.bus().store(Cycle(11), address, Width::Word, value),
                Err(Exit::Stop),
                "{setting}"
            );
            let refused = Refused::Register(block, setting);
            assert_eq!(chip.soc.ending, Some(Ending::Refused(refused)));
            let mut chip = sending(BUFFER);
            assert_eq!(
                chip.soc.bus().store(Cycle(74), address, Width::Word, value),
                Ok(()),
                "{setting} after the transfer"
            );
        }
        let mut chip = dma_chip(BUFFER);
        assert_eq!(
            chip.soc
                .bus()
                .store(Cycle(10), SYSTEM + 0x1c, Width::Word, 0x600),
            Ok(())
        );
        assert_eq!(
            chip.soc.bus().store(Cycle(11), SPI2, Width::Word, 1 << 24),
            Err(Exit::Stop)
        );
        assert_eq!(
            chip.soc.ending,
            Some(Ending::Setting("SPI2", Setting::DmaLink))
        );
    }

    /// A store that starts a GDMA link the model does not feed ends the run before it lands.
    #[test]
    fn a_gdma_link_the_model_does_not_feed_ends_the_run() {
        for (address, value, setting) in [
            (
                GDMA + 0x20,
                DESCRIPTOR & 0xf_ffff | 1 << 22,
                "link_peripheral",
            ),
            (GDMA + 0xa8, 7, "peri_sel_while_started"),
        ] {
            let mut chip = dma_chip(BUFFER);
            assert_eq!(
                chip.soc.bus().store(Cycle(10), address, Width::Word, value),
                Err(Exit::Stop)
            );
            let refused = Refused::Register("GDMA", setting);
            assert_eq!(chip.soc.ending, Some(Ending::Refused(refused)));
        }
    }

    /// A change is listed once, when its store lands: a change that another reported store
    /// cuts in on, as an interrupt can between the stop and the store run again, is listed
    /// after that one, and a change whose store never runs again is not listed.
    #[test]
    fn a_change_is_listed_once_when_its_store_lands() {
        let (rtc, spi0) = (RTC_CNTL + 0x74, 0x6000_3018);
        let mut chip = Program::new(&[]).chip();
        chip.soc.restore(rtc, 0);
        chip.soc.restore(spi0, 0);
        let soc = &mut chip.soc;
        assert_eq!(
            soc.bus().store(Cycle(1), rtc, Width::Word, 1),
            Err(Exit::Stop)
        );
        assert_eq!(
            soc.bus().store(Cycle(2), spi0, Width::Word, 1),
            Err(Exit::Stop)
        );
        assert_eq!(soc.bus().store(Cycle(2), spi0, Width::Word, 1), Ok(()));
        assert_eq!(
            soc.bus().store(Cycle(3), rtc, Width::Word, 1),
            Err(Exit::Stop)
        );
        assert_eq!(soc.bus().store(Cycle(3), rtc, Width::Word, 1), Ok(()));
        assert_eq!(
            soc.bus().store(Cycle(4), spi0, Width::Word, 2),
            Err(Exit::Stop)
        );
        let listed: Vec<(u32, Tick)> = soc.changes.iter().map(|&(a, t)| (a, t.at)).collect();
        assert_eq!(listed, [(spi0, c(2)), (rtc, c(3))]);
    }

    /// While `SPI_TRANS_DONE` is enabled, a running transfer's end is the core's next event, so
    /// its interrupt rises on that tick with no access.
    #[test]
    fn the_end_of_a_transfer_whose_interrupt_is_enabled_is_the_next_event() {
        let program = transfer(1 << 31, Some((SPI2 + 0x34, spi2::TRANS_DONE)));
        let mut chip = program.chip_on(&[]);
        assert_eq!(chip.run_until(c(18)), None);
        let end = chip.soc.spi[0].end(0).expect("a transfer runs");
        assert!(c(18) < end);
        assert_eq!(
            chip.soc.bus().next_event(Cycle(18)),
            Some(chip.soc.clock.cycle_after(end))
        );
    }

    /// A reset of SPI2 puts its pads back to their idle levels, so a store that resets it and
    /// moves a pad ends the step there.
    #[test]
    fn a_reset_of_spi2_that_moves_a_pad_ends_the_step_at_its_store() {
        let mut program = Program::new(&[
            IO_MUX,
            1 << 12,
            GPIO + 0x500,
            110,
            SPI2,
            1 << 7,
            SYSTEM + 0x20,
            1 << 6,
        ]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0x34)
            .l32r(2, 2)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0x84)
            .l32r(2, 4)
            .l32r(3, 5)
            .rri8(6, 3, 2, 0x20)
            .l32r(2, 6)
            .l32r(3, 7)
            .rri8(6, 3, 2, 0)
            .raw(&LOOP);
        let mut chip = program.chip_on(&[12]);
        let mut drives = Vec::new();
        while let Some(halt) = chip.run_until(c(1000)) {
            assert!(matches!(halt, Halt::Change { image: true, .. }), "{halt:?}");
            drives.push((halt.at(), chip.drive(12)));
        }
        assert_eq!(
            drives,
            [
                (c(5), PadDrive::High),
                (c(8), PadDrive::Low),
                (c(11), PadDrive::High)
            ],
            "routed, MASTER_CS0_POL, then the reset"
        );
    }

    #[test]
    fn a_fetch_outside_the_instruction_window_ends_the_run() {
        let mut chip = Esp32s3::new(&[], 0x4000_0400, [], None);
        assert_eq!(
            chip.run_until(c(10)),
            Some(Halt::Fault(c(0), Fault::UnmappedFetch(pro(0x4000_0400))))
        );
        let data = RAM[1].start;
        let mut chip = Esp32s3::new(&[], data, [(data, [0u8; 4].as_slice())], None);
        assert_eq!(
            chip.run_until(c(10)),
            Some(Halt::Fault(c(0), Fault::UnmappedFetch(pro(data)))),
            "the data bus does not fetch"
        );
        let mut chip = Esp32s3::new(&[], 0x6c61_5674, [], None);
        assert_eq!(
            chip.run_until(c(10)),
            Some(Halt::Fault(c(0), Fault::UnmappedFetch(pro(0x6c61_5674))))
        );
    }

    /// `iram l8 +=01` and `iram s8 +=01` of the board's `s3-unaligned.txt`: a byte through the
    /// instruction bus raises cause 3 with the address in `EXCVADDR`, and the store writes
    /// nothing.
    #[test]
    fn a_byte_through_the_instruction_bus_takes_cause_3() {
        let at = 0x4037_8dc1;
        for (r, op) in [(0, "l8ui"), (4, "s8i")] {
            let mut program = Program::new(&[at, 0xa5]);
            program.l32r(2, 0).l32r(3, 1).rri8(r, 3, 2, 0);
            let mut chip = program.chip();
            chip.run_until(c(100));
            assert_eq!(
                chip.cores.core(CoreId::Pro).special(Sr::ExcCause),
                3,
                "{op}"
            );
            assert_eq!(
                chip.cores.core(CoreId::Pro).special(Sr::ExcVaddr),
                at,
                "{op}"
            );
            assert_eq!(
                chip.soc.bus().load(Cycle(0), at - 1, Width::Word),
                Ok(0),
                "{op}"
            );
        }

        let mut soc = Esp32s3::new(&[], BASE, [], None).soc;
        let iram = RAM[0].start + 0x8040;
        for width in [Width::Byte, Width::Half] {
            assert_eq!(
                soc.bus().load(Cycle(0), iram, width),
                Err(Exit::Fault(Cause::LoadStoreError))
            );
            assert_eq!(
                soc.bus().store(Cycle(0), iram, width, 1),
                Err(Exit::Fault(Cause::LoadStoreError))
            );
        }
        for width in [Width::Half, Width::Word] {
            assert_eq!(
                soc.bus().load(Cycle(0), iram + 1, width),
                Err(Exit::Fault(Cause::LoadStoreAlignment))
            );
            assert_eq!(
                soc.bus().store(Cycle(0), iram + 1, width, 1),
                Err(Exit::Fault(Cause::LoadStoreAlignment))
            );
        }
        assert_eq!(
            soc.bus().load(Cycle(0), RAM[1].start + 0x40, Width::Byte),
            Ok(0),
            "the data bus takes a byte"
        );
    }

    #[test]
    fn both_windows_reach_the_same_sram() {
        let mut soc = Esp32s3::new(&[], BASE, [], None).soc;
        let through_data = RAM[1].start + 0x40;
        let through_code = RAM[0].start + 0x8040;
        soc.bus()
            .store(Cycle(0), through_data, Width::Word, 0x1234_5678)
            .unwrap();
        assert_eq!(
            soc.bus().load(Cycle(0), through_code, Width::Word),
            Ok(0x1234_5678)
        );
        assert_eq!(
            soc.bus().load(Cycle(0), 0x5100_0000, Width::Word),
            Err(Exit::Fault(Cause::LoadStoreError))
        );
    }

    /// Each store of `pairs` in turn, the value to the address, store `k` at cycle `3k + 2`,
    /// then a jump to itself.
    fn stores(pairs: &[(u32, u32)]) -> Program {
        let literals: Vec<u32> = pairs.iter().flat_map(|&(a, v)| [a, v]).collect();
        let mut program = Program::new(&literals);
        for k in 0..pairs.len() {
            program.l32r(2, 2 * k).l32r(3, 2 * k + 1).rri8(6, 3, 2, 0);
        }
        program.raw(&LOOP);
        program
    }

    /// The PC of store `k` of [`stores`].
    fn store_pc(program: &Program, k: u32) -> Pc {
        pro(program.entry() + 9 * k + 6)
    }

    const LEDC: u32 = 0x6001_9000;

    /// Routes LEDC channel 0 to GPIO21, which drives it from store 1, at cycle 5, enables the
    /// pad, turns LEDC's clock on, picks the clock `clock` and starts timer 0 at 1 bit and divider
    /// 1, a period of two clock cycles. The timer counts from store 5, at cycle 17.
    fn ledc_on(clock: u32) -> Vec<(u32, u32)> {
        vec![
            (IO_MUX + 4 + 4 * 21, 1 << 12 | 3 << 10 | 1 << 9),
            (GPIO + 0x554 + 4 * 21, u32::from(ledc::SIGNAL)),
            (GPIO + 0x24, GPIO21),
            (SYSTEM + 0x18, 0xf9c1_e06f | 1 << 11),
            (LEDC + 0xd0, clock),
            (LEDC + 0xa0, 1 | 256 << 4 | 1 << 25),
        ]
    }

    /// The three stores that set channel 0 to `duty` of its steps on timer 0, as IDF's
    /// `ledc_set_duty` and `ledc_update_duty` do.
    fn duty(duty: u32) -> [(u32, u32); 3] {
        [
            (LEDC + 0x08, duty << 4),
            (LEDC + 0x0c, 1 << 31 | 1 << 30 | 1 << 20 | 1 << 10),
            (LEDC, 1 << 2 | 1 << 4),
        ]
    }

    fn record_at(at: Tick) -> Halt {
        Halt::Change {
            at,
            image: false,
            record: true,
            sample: false,
        }
    }

    /// Routes LEDC channel `channel` to GPIO22 and enables the pad, in three stores.
    fn pad22(channel: u16) -> [(u32, u32); 3] {
        [
            (IO_MUX + 4 + 4 * 22, 1 << 12 | 3 << 10 | 1 << 9),
            (GPIO + 0x554 + 4 * 22, u32::from(ledc::SIGNAL + channel)),
            (GPIO + 0x24, GPIO21 | 1 << 22),
        ]
    }

    /// GPIO22 drives its own `GPIO_OUT` low from cycle 23, and channel 0 sends 0 from cycle 33.
    /// The store at cycle 35 that routes the pad to the channel keeps its drive, and its record
    /// still stops the core at that store, before the two SRAM stores after it.
    #[test]
    fn a_route_that_keeps_the_drive_still_halts_at_its_store() {
        let pairs = [
            ledc_on(3),
            vec![
                (IO_MUX + 4 + 4 * 22, 1 << 12 | 3 << 10 | 1 << 9),
                (GPIO + 0x24, GPIO21 | 1 << 22),
            ],
            duty(0).to_vec(),
            vec![(GPIO + 0x554 + 4 * 22, u32::from(ledc::SIGNAL))],
            vec![(RAM[1].start + 0x100, 0); 2],
        ];
        let program = stores(&pairs.concat());
        let mut chip = program.chip_on(&[21, 22]);
        let mut at_route = None;
        while let Some(halt) = chip.run_until(c(1000)) {
            if halt == record_at(c(35)) {
                at_route = Some(chip.now());
            }
        }
        assert_eq!(at_route, Some(c(36)));
    }

    /// LEDC's reset bit ends the run at its store while a netted pad carries a channel, while an
    /// update waits for its overflow, or when an update takes effect at that store, on a pad or
    /// on none.
    #[test]
    fn an_led_reset_while_a_channel_runs_ends_the_run() {
        let reset = vec![(SYSTEM + 0x20, 1 << 11)];
        let why = Refused::Register("LEDC", "reset_while_running");
        let refused = |program: &Program, netted: &[u8], k, records| {
            let mut chip = program.chip_on(netted);
            let last = halts(&mut chip, 1000, 1000).pop().map(|(halt, _)| halt);
            let fault = Fault::Refused(why, store_pc(program, k));
            assert_eq!(last, Some(Halt::Fault(c(u64::from(3 * k + 2)), fault)));
            assert_eq!(chip.take_duties().count(), records);
        };
        let on_pad = stores(&[ledc_on(3), duty(1).to_vec(), reset.clone()].concat());
        refused(&on_pad, &[21], 9, 1);
        let mut slow = ledc_on(3);
        slow[5].1 = 1 | 2048 << 4 | 1 << 25;
        let waiting = stores(&[slow, duty(1).to_vec(), reset.clone()].concat());
        refused(&waiting, &[], 9, 0);
        let mut on = ledc_on(3);
        on[5].1 = 1 | 384 << 4 | 1 << 25;
        let pairs = [on, pad22(0).to_vec(), duty(1).to_vec(), reset];
        let due = stores(&pairs.concat());
        refused(&due, &[21, 22], 12, 0);
        refused(&due, &[], 12, 0);
    }

    /// Timer group 0's watchdog, armed at cycle 29, resets the system at cycle 49, inside a jump
    /// of the program's closing loop, so the core runs past it. The update sent at cycle 38 takes
    /// effect at the overflow at cycle 49 of a timer of 16 cycles a period, and the reset comes
    /// first.
    #[test]
    fn an_update_at_the_watchdogs_reset_is_not_sent() {
        let mut on = ledc_on(3);
        on[5].1 = 1 | 2048 << 4 | 1 << 25;
        let watchdog = [
            (TIMG0 + 0x48, 0),
            (TIMG0 + 0x50, 20),
            (TIMG0 + 0x54, 0),
            (TIMG0 + 0x48, EN | 3 << 29),
        ];
        let program = stores(&[on, watchdog.to_vec(), duty(1).to_vec()].concat());
        let mut chip = program.chip();
        let reset = Fault::Watchdog {
            watchdog: Watchdog::Timg0,
            stage: 0,
            reset: Reset::System,
        };
        let seen: Vec<Halt> = halts(&mut chip, 1000, 1000)
            .into_iter()
            .map(|(h, _)| h)
            .collect();
        assert_eq!(seen, [image_at(c(5)), Halt::Fault(c(49), reset)]);
    }

    /// LEDC's clock gate off, or an APB change under a timer that counts the APB clock, ends
    /// the run at its store. A crystal-clocked timer keeps counting across the APB change.
    #[test]
    fn a_clock_change_under_a_counting_led_timer_ends_the_run() {
        let last = |program: &Program| {
            halts(&mut program.chip(), 1000, 1000)
                .pop()
                .map(|(halt, _)| halt)
        };
        let off = stores(&[ledc_on(3), vec![(SYSTEM + 0x18, 0xf9c1_e06f)]].concat());
        let why = Refused::Register("LEDC", "clock_off_while_running");
        assert_eq!(
            last(&off),
            Some(Halt::Fault(c(20), Fault::Refused(why, store_pc(&off, 6))))
        );
        let pll = [(SYSTEM + 0x10, 0x6), (SYSTEM + 0x60, 1 << 10)];
        let apb = stores(&[ledc_on(1), pll.to_vec()].concat());
        let why = Refused::Register("LEDC", "clock_change_while_running");
        assert_eq!(
            last(&apb),
            Some(Halt::Fault(c(23), Fault::Refused(why, store_pc(&apb, 7))))
        );
        let xtal = stores(&[ledc_on(3), pll.to_vec()].concat());
        assert_eq!(
            last(&xtal),
            Some(image_at(c(5))),
            "the crystal does not change"
        );
    }

    const EN: u32 = 1 << 31;

    /// Timer group 0's watchdog, stopped and then started at cycle 11: stage 0 interrupts at
    /// cycle 21, and its source reads in the interrupt matrix's status from then while `INT_ENA`
    /// holds the bit. Stage 1 resets the system 5 cycles later.
    #[test]
    fn a_watchdog_stage_that_interrupts_raises_its_source_and_the_next_stage_resets() {
        let program = stores(&[
            (TIMG0 + 0x48, 0),
            (TIMG0 + 0x50, 10),
            (TIMG0 + 0x54, 5),
            (TIMG0 + 0x48, EN | 1 << 29 | 3 << 27),
        ]);
        let status = |chip: &mut Esp32s3| {
            let word = chip.soc.bus().load(Cycle(0), 0x600c_2190, Width::Word);
            word.map(|word| word >> (52 - 32) & 1)
        };
        let mut chip = program.chip();
        chip.soc.restore(TIMG0 + 0x70, 1 << 2);
        assert_eq!(chip.run_until(c(15)), None);
        assert_eq!(status(&mut chip), Ok(0));
        assert_eq!(chip.run_until(c(25)), None);
        assert_eq!(status(&mut chip), Ok(1));
        let reset = Fault::Watchdog {
            watchdog: Watchdog::Timg0,
            stage: 1,
            reset: Reset::System,
        };
        assert_eq!(chip.run_until(c(1000)), Some(Halt::Fault(c(26), reset)));

        let mut quiet = program.chip();
        assert_eq!(quiet.run_until(c(25)), None);
        assert_eq!(status(&mut quiet), Ok(0), "INT_ENA clear");
    }

    #[test]
    fn a_watchdog_stage_the_model_does_not_run_ends_the_run_at_its_store() {
        let refused = [
            (
                TIMG0 + 0x48,
                EN | 2 << 29,
                Refused::Register("TIMG0", "watchdog_cpu_reset"),
            ),
            (
                TIMG1 + 0x48,
                EN | 2 << 29,
                Refused::Register("TIMG1", "watchdog_cpu_reset"),
            ),
            (
                RTC_CNTL + 0x98,
                EN | 1 << 28,
                Refused::Register("RTC_CNTL", "watchdog_interrupt"),
            ),
            (
                RTC_CNTL + 0x98,
                EN | 6 << 28,
                Refused::Register("RTC_CNTL", "watchdog_stage"),
            ),
            (
                RTC_CNTL + 0xb4,
                300 << 18,
                Refused::Register("RTC_CNTL", "super_watchdog"),
            ),
        ];
        for (address, value, why) in refused {
            let program = store_after_two_loads(address, value, 0);
            assert_eq!(
                program.chip().run_until(c(1000)),
                Some(Halt::Fault(
                    c(2),
                    Fault::Refused(why, pro(program.entry() + 6))
                )),
                "{address:#x}"
            );
        }
    }

    /// Enables GPIO21 at cycle 2, lets level-1 interrupt 1 in, stops timer group 0's watchdog
    /// and holds its stage 0 to 0, starts it with `config` at cycle 12, and sets GPIO21 at
    /// cycle 13, at the PC it returns. Timer group 0's watchdog source reaches interrupt 1.
    fn armed(config: u32) -> (Esp32s3, u32) {
        let mut program = Program::new(&[GPIO, GPIO21, TIMG0, config]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0x24)
            .movi(7, 2)
            .wsr(7, INTENABLE)
            .movi(7, 0)
            .wsr(7, PS)
            .l32r(4, 2)
            .movi(5, 0)
            .rri8(6, 5, 4, 0x48)
            .rri8(6, 5, 4, 0x50)
            .l32r(5, 3)
            .rri8(6, 5, 4, 0x48);
        let set = program.pc();
        program.rri8(6, 3, 2, 0x08).raw(&LOOP);
        let mut chip = program.chip();
        chip.soc.restore(TIMG0 + 0x70, 1 << 2);
        chip.soc.restore(0x600c_2000 + 4 * 52, 1);
        (chip, set)
    }

    /// A watchdog start whose stage 0 runs out on the next cycle comes before the next
    /// instruction, however the run splits. A stage that resets ends the run before that
    /// instruction sets GPIO21. A stage that interrupts is taken at it, so `EPC1` holds its PC
    /// and GPIO21 stays low. The kernel vector is outside any memory, so the run ends there.
    #[test]
    fn a_watchdog_stage_due_just_after_its_start_comes_before_the_next_instruction() {
        for step in [1, 1000] {
            let (mut chip, _) = armed(EN | 3 << 29);
            assert_eq!(
                halts(&mut chip, 1000, step),
                [
                    (image_at(c(2)), PadDrive::Low),
                    (Halt::Fault(c(13), TIMG0_FLASHBOOT), PadDrive::Low),
                ],
                "limits {step} apart"
            );

            let (mut chip, set) = armed(EN | 1 << 29 | 3 << 27);
            let seen = halts(&mut chip, 1000, step);
            assert!(
                matches!(
                    seen[..],
                    [
                        (Halt::Change { .. }, PadDrive::Low),
                        (Halt::Fault(_, Fault::UnmappedFetch(pc)), PadDrive::Low),
                    ] if pc == pro(0x4000_0300)
                ),
                "limits {step} apart: {seen:?}"
            );
            assert_eq!(
                chip.cores.core(CoreId::Pro).special(Sr::Epc1),
                set,
                "limits {step} apart"
            );
        }
    }

    /// Four RNG reads, twenty-four crystal cycles apart, then TIMG0 T0 armed for ten counts at
    /// divider 2. The core waits, and the alarm wakes it. Halting every step, every seven steps
    /// and once at the end leaves the same fault and the same words.
    #[test]
    fn a_timer_alarm_and_rng_reads_split_across_halts_match() {
        let config = (1 << 31) | (1 << 30) | (2 << 13) | (1 << 10);
        let mut program = Program::new(&[TIMG0, 0x6003_507c, 0x3fc8_8000, config, 10]);
        program
            .l32r(2, 0)
            .movi(3, 0)
            .rri8(6, 3, 2, 0x48)
            .l32r(4, 1)
            .l32r(5, 2);
        for k in 0..4u8 {
            program.rri8(2, 6, 4, 0).rri8(6, 6, 5, k * 4);
            if k < 3 {
                for _ in 0..24 {
                    program.raw(&[0xf0, 0x20, 0x00]);
                }
            }
        }
        program
            .l32r(3, 4)
            .rri8(6, 3, 2, 0x10)
            .movi(3, 0)
            .rri8(6, 3, 2, 0x14)
            .rri8(6, 3, 2, 0x18)
            .rri8(6, 3, 2, 0x1c)
            .rri8(6, 3, 2, 0x20)
            .movi(7, 2)
            .wsr(7, INTENABLE)
            .movi(7, 0)
            .wsr(7, PS)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0x00)
            .raw(&WAITI)
            .raw(&LOOP);
        let make = || {
            let mut chip = program.chip();
            chip.soc.restore(TIMG0 + 0x70, 1);
            chip.soc.restore(0x600c_2000 + 4 * 50, 1);
            chip
        };
        let words = |chip: &mut Esp32s3| {
            [0, 4, 8, 12].map(|offset| chip.load_word(0x3fc8_8000 + offset).unwrap())
        };
        let mut done = make();
        let whole = halts(&mut done, 5000, 5000);
        let stored = words(&mut done);
        for step in [1, 7, 1000] {
            let mut chip = make();
            assert_eq!(halts(&mut chip, 5000, step), whole, "steps of {step}");
            assert_eq!(words(&mut chip), stored, "steps of {step}");
        }
        assert!(stored.iter().all(|word| *word != 0), "{stored:?}");
        assert!(
            stored.windows(2).any(|pair| pair[0] != pair[1]),
            "{stored:?}"
        );
        // The enable store is at cycle 97, the alarm 20 cycles later, and the vector entry
        // takes 4, so the unmapped fetch is at cycle 121.
        assert!(
            matches!(
                whole[..],
                [(Halt::Fault(at, Fault::UnmappedFetch(pc)), _)]
                    if pc == pro(0x4000_0300) && at == c(121)
            ),
            "{whole:?}"
        );
    }

    #[test]
    fn a_clear_rng_clock_bit_refuses_the_read_and_the_stream_stays_on_the_apb_index() {
        let off = Some(Ending::Refused(Refused::Register("RNG", "clock_off")));
        let mut open = Esp32s3::new(&[], BASE, [], None).soc;
        let mut gated = Esp32s3::new(&[], BASE, [], None).soc;
        assert_ne!(
            open.bus()
                .load(Cycle(0), rng::WDEV_RND_REG, Width::Word)
                .unwrap(),
            0,
            "the reset word has the clock bit set"
        );
        gated.restore(rng::WIFI_CLK_EN_REG, rng::WIFI_CLK_EN_RESET & !rng::RNG_EN);
        assert_eq!(
            gated.bus().load(Cycle(16), rng::WDEV_RND_REG, Width::Word),
            Err(Exit::Stop)
        );
        assert_eq!(gated.ending.take(), off);
        gated.restore(rng::WIFI_CLK_EN_REG, 0xffff_dfdf);
        assert_eq!(
            gated.bus().load(Cycle(16), rng::WDEV_RND_REG, Width::Word),
            open.bus().load(Cycle(16), rng::WDEV_RND_REG, Width::Word),
            "cycles while the bit was clear still count"
        );

        let mut kept = Esp32s3::new(&[], BASE, [], None).soc;
        kept.restore(rng::WIFI_CLK_EN_REG, 0xffff_dfdf);
        assert_eq!(
            kept.bus()
                .store(Cycle(1), rng::WIFI_CLK_EN_REG, Width::Word, 0xffff_dfdf),
            Ok(())
        );
        assert_eq!(
            kept.bus().store(
                Cycle(2),
                rng::WIFI_CLK_EN_REG,
                Width::Word,
                rng::WIFI_CLK_EN_RESET & !rng::RNG_EN,
            ),
            Ok(())
        );
        assert_eq!(kept.ending, None, "clearing the bit is not refused");
        assert_eq!(
            kept.bus().load(Cycle(3), rng::WDEV_RND_REG, Width::Word),
            Err(Exit::Stop)
        );
        assert_eq!(kept.ending, off);

        // A bare-metal chip has not kept the register. IDF's write is unmodeled there, and the
        // stream still runs, because the absence means the reset value.
        let program = store_after_two_loads(
            rng::WIFI_CLK_EN_REG,
            rng::WIFI_CLK_EN_RESET & !rng::RNG_EN,
            0,
        );
        let mut bare = program.chip();
        assert_eq!(bare.run_until(c(1000)), None);
        assert_ne!(
            bare.soc
                .bus()
                .load(Cycle(0), rng::WDEV_RND_REG, Width::Word)
                .unwrap(),
            0
        );
    }

    /// Boot clears the radio force-up bits. The register beside the baseband word ends the run,
    /// since the model does not simulate the radio.
    #[test]
    fn a_radio_force_up_is_quiet() {
        let mut program = Program::new(&[0x6001_d054, 0x6001_d050]);
        program
            .l32r(2, 0)
            .rri8(2, 3, 2, 0)
            .l32r(2, 0)
            .movi(3, 0)
            .rri8(6, 3, 2, 0)
            .l32r(2, 1);
        let load = program.pc();
        program.rri8(2, 3, 2, 0).raw(&LOOP);
        let mut chip = program.chip();
        let halt = chip.run_until(c(200));
        assert_eq!(chip.unmodeled().count(), 0);
        let radio = Refused::Unsimulated("BB", "the Wi-Fi and Bluetooth radio");
        assert!(
            matches!(halt, Some(Halt::Fault(_, Fault::Refused(refused, pc))) if refused == radio && pc == pro(load)),
            "{halt:?}"
        );
    }

    /// The RTC side of the pads runs, including its sleep-mode output and input enables, and what
    /// of it does not, such as touch and other RTC functions, is listed.
    #[test]
    fn an_rtc_pad_setting_the_model_does_not_run_is_listed() {
        for (offset, write, value, listed) in [
            (0x84, false, 0, false),
            (0x84, true, 1 << 19 | 1 << 13, false),
            (0xb0, true, 1 << 27, false),
            (0xb0, true, 1 << 28, false),
            (0xb0, true, 2 << 29, false),
            (0xb0, true, 1 << 16 | 1 << 15 | 1 << 14, false),
            (0xb0, true, 1 << 17, true),
            (0xb0, true, 1 << 20, true),
            (0x00, false, 0, false),
            (0x24, false, 0, false),
            (0x28, true, 1 << 2, false),
            (0x28, true, 4 << 7 | 1 << 10, false),
            (0x28, true, 1 << 11, true),
            (0xdc, true, 5 << 27, false),
            (0x80, false, 0, true),
        ] {
            let addr = 0x6000_8400 + offset;
            let mut program = Program::new(&[addr, value]);
            if write {
                program.l32r(2, 0).l32r(3, 1).rri8(6, 3, 2, 0);
            } else {
                program.l32r(2, 0).rri8(2, 3, 2, 0);
            }
            program.raw(&LOOP);
            let mut chip = program.chip();
            assert_eq!(chip.run_until(c(100)), None);
            let names: Vec<String> = chip
                .unmodeled()
                .map(|(at, _)| Touch::register(at))
                .collect();
            let expected = listed.then(|| format!("RTCIO+{offset:#x}"));
            assert_eq!(names, Vec::from_iter(expected), "{value:#x} at {offset:#x}");
            if write && !listed {
                assert_eq!(word(&mut chip, addr), value);
            }
        }
    }

    /// Each hold bit is kept, and holds the drive GPIO4 or GPIO38 had when it was set.
    #[test]
    fn a_hold_bit_keeps_what_its_pad_drives() {
        for (pad, offset, bits) in [
            (4, 0xd8, 1 << 4),
            (4, 0x88, 1 << 21),
            (38, 0xdc, 1 << 17),
            (38, 0x94, 1 << 15),
        ] {
            let mut chip = Program::new(&[]).raw(&LOOP).chip_on(&[pad]);
            let store = |chip: &mut Esp32s3, addr, value| {
                let stored = chip.soc.bus().store(Cycle(1), addr, Width::Word, value);
                let _: Result<(), Exit> = stored;
                assert!(chip.soc.ending.is_none(), "{addr:#x}");
            };
            let high = u32::from(pad >= 32);
            let bit = 1 << (pad % 32);
            store(&mut chip, GPIO + [0x24, 0x30][high as usize], bit);
            store(&mut chip, RTC_CNTL + offset, bits);
            store(&mut chip, GPIO + [0x08, 0x14][high as usize], bit);
            assert_eq!(
                chip.soc.gpio.drive(pad.into()),
                PadDrive::Low,
                "GPIO{pad} by {offset:#x}"
            );
            store(&mut chip, RTC_CNTL + offset, 0);
            assert_eq!(
                chip.soc.gpio.drive(pad.into()),
                PadDrive::High,
                "GPIO{pad} by {offset:#x}"
            );
            assert_eq!(chip.unmodeled().count(), 0);
        }
    }

    fn word(chip: &mut Esp32s3, addr: u32) -> u32 {
        chip.soc
            .bus()
            .load(Cycle(0), addr, Width::Word)
            .unwrap_or_else(|err| panic!("{addr:#x}: {err:?}"))
    }

    /// Boot pulses each reset bit while the peripheral is still at reset, and that lists nothing.
    /// The same pulse after the peripheral has moved puts it back, and lists nothing because the
    /// model runs the bit.
    #[test]
    fn a_reset_pulse_restores_the_peripheral_and_the_boot_pulse_is_quiet() {
        let boot: Vec<(u32, u32)> = [29, 13, 15, 3]
            .into_iter()
            .flat_map(|bit| [(SYSTEM + 0x20, 1 << bit), (SYSTEM + 0x20, 0)])
            .collect();
        let mut chip = stores(&boot).chip();
        assert_eq!(chip.run_until(c(200)), None);
        assert_eq!(chip.unmodeled().count(), 0, "the boot pulse is quiet");
        assert_eq!(word(&mut chip, SYSTIMER), 0x4600_0000);
        assert_eq!(word(&mut chip, TIMG0 + 0x48), 0x0004_c000);
        assert_eq!(word(&mut chip, RTC_CNTL + 0x98), 0x0001_3214);

        let systimer = stores(&[
            (SYSTIMER + 0x10, 0x123456),
            (SYSTIMER + 0x5c, 1),
            (SYSTIMER + 0x20, 50),
            (SYSTIMER + 0x34, 1 << 30 | 100),
            (SYSTIMER + 0x50, 1),
            (SYSTIMER, 0x4600_0000 | 1 << 24),
            (SYSTIMER + 0x04, 1 << 30),
            (SYSTEM + 0x20, 1 << 29),
            (SYSTEM + 0x20, 0),
            (SYSTIMER + 0x04, 1 << 30),
        ]);
        let mut chip = systimer.chip();
        assert_eq!(chip.run_until(c(21)), None);
        assert!(
            word(&mut chip, SYSTIMER + 0x44) > 0x1000,
            "the count had moved"
        );
        assert_eq!(word(&mut chip, SYSTIMER + 0x34), 1 << 30 | 100);
        assert_eq!(chip.run_until(c(1000)), None);
        assert!(
            word(&mut chip, SYSTIMER + 0x44) < 10,
            "the count is back at 0"
        );
        assert_eq!(word(&mut chip, SYSTIMER + 0x34), 0, "the alarm is cleared");
        assert_eq!(word(&mut chip, SYSTIMER), 0x4600_0000);
        assert_eq!(chip.unmodeled().count(), 0);

        let timer = |group: u32, bit: u32| {
            let base = if group == 0 { TIMG0 } else { TIMG1 };
            let mut pairs = vec![
                (base + 0x18, 0x99),
                (base + 0x20, 1),
                (base, 1 << 31 | 1 << 30 | 1 << 13),
                (base + 0x0c, 1),
                (base + 0x48, 0),
                (base + 0x50, 40),
                (base + 0x48, 1 << 31 | 3 << 29),
                (SYSTEM + 0x20, 1 << bit),
                (SYSTEM + 0x20, 0),
                (base + 0x0c, 1),
            ];
            if group == 1 {
                pairs.insert(0, (TIMG0 + 0x48, 0));
            }
            let mut chip = stores(&pairs).chip();
            let before = if group == 1 { c(15) } else { c(12) };
            assert_eq!(chip.run_until(before), None, "group {group}");
            assert_ne!(word(&mut chip, base + 0x04), 0, "group {group} had counted");
            assert_eq!(chip.run_until(c(200)), None, "group {group} watchdog");
            assert_eq!(word(&mut chip, base), 0x6000_2000, "group {group} timer");
            assert_eq!(word(&mut chip, base + 0x04), 0, "group {group} count");
            assert_eq!(
                word(&mut chip, base + 0x48),
                0x0004_c000,
                "group {group} watchdog"
            );
            assert_eq!(chip.unmodeled().count(), 0, "group {group}");
        };
        timer(0, 13);
        timer(1, 15);

        let rtc = stores(&[
            (TIMG0 + 0x48, 0),
            (RTC_CNTL + 0x98, 0),
            (RTC_CNTL + 0x9c, 1),
            (RTC_CNTL + 0x98, 1 << 31 | 3 << 28),
            (SYSTEM + 0x20, 1 << 3),
            (SYSTEM + 0x20, 0),
        ]);
        let mut chip = rtc.chip();
        assert_eq!(chip.run_until(c(12)), None);
        assert_eq!(word(&mut chip, RTC_CNTL + 0x98), 1 << 31 | 3 << 28);
        assert_eq!(chip.run_until(c(2000)), None, "the RTC watchdog was reset");
        assert_eq!(word(&mut chip, RTC_CNTL + 0x98), 0x0001_3214);
        assert_eq!(chip.unmodeled().count(), 0);
    }

    /// Routes GPIO4 to SPI3's CS0 (signal 71), turns SPI3's clock on, then syncs and starts a
    /// transfer of an 8-bit command with `user`, and then stores `then`'s value to its address.
    fn spi3_transfer(user: u32, then: Option<(u32, u32)>) -> Program {
        let (address, value) = then.unwrap_or_default();
        let mut program = Program::new(&[
            IO_MUX,
            1 << 12,
            GPIO + 0x500,
            71,
            SPI3,
            user,
            1 << 24,
            0x3,
            1 << 23,
            address,
            value,
        ]);
        program
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0x14) // IO_MUX GPIO4
            .l32r(2, 2)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0x64) // GPIO_FUNC4_OUT_SEL_CFG = 71 (SPI3_CS0_OUT_IDX)
            .l32r(2, 4)
            .l32r(3, 5)
            .rri8(6, 3, 2, 0x10)
            .l32r(3, 7)
            .rri8(6, 3, 2, 0xe8)
            .l32r(3, 8)
            .rri8(6, 3, 2, 0x00)
            .l32r(3, 6)
            .rri8(6, 3, 2, 0x00);
        if then.is_some() {
            program.l32r(2, 9).l32r(3, 10).rri8(6, 3, 2, 0x00);
        }
        program.raw(&LOOP);
        program
    }

    /// SPI3 transfers behave identically to SPI2: split-invariant end halts, CS0 signal 71 idling
    /// high, `peripheral == "SPI3"`, setting refusals naming SPI3, source 22 waking `WAITI`, and
    /// clock/reset gates on SYSTEM word 0 bit 16.
    #[test]
    fn spi3_transfers_gates_settings_and_interrupt_match_spi2() {
        let program = spi3_transfer(1 << 31, None);
        let run = |step: u64| {
            let mut chip = program.chip_on(&[4]);
            let mut seen = Vec::new();
            let mut limit = 0;
            while limit < 1000 {
                limit = (limit + step).min(1000);
                while let Some(halt) = chip.run_until(c(limit)) {
                    seen.push((
                        halt,
                        chip.drive(4),
                        chip.take_transfers().collect::<Vec<_>>(),
                        chip.tick(),
                    ));
                }
            }
            seen
        };
        let seen = run(1000);
        let [
            (routed, drive, ref none, _),
            (
                Halt::Change {
                    at,
                    image: false,
                    record: true,
                    sample: false,
                },
                _,
                ref sent,
                _,
            ),
        ] = seen[..]
        else {
            panic!("a CS route, then a transfer: {seen:?}");
        };
        assert!(matches!(
            routed,
            Halt::Change {
                image: true,
                record: false,
                ..
            }
        ));
        assert_eq!(drive, PadDrive::High, "SPI3 CS0 idles high once routed");
        assert!(none.is_empty());
        let [ref xfer] = sent[..] else {
            panic!("one transfer: {sent:?}");
        };
        assert_eq!(xfer.peripheral, "SPI3");
        assert_eq!(xfer.end, at);
        assert_eq!(xfer.end.0 - xfer.start.0, 8 * XTAL);
        assert_eq!(xfer.pads.cs, Some(4));
        for step in [1, 2, 3, 7] {
            assert_eq!(run(step), seen, "limits {step} apart");
        }

        // Unsupported setting names SPI3.
        let bad = spi3_transfer(1 << 31 | 1 << 29, None);
        let mut chip = bad.chip_on(&[]);
        assert_eq!(
            chip.run_until(c(1000)),
            Some(Halt::Fault(
                c(14),
                Fault::Setting("SPI3", Setting::Dummy, pro(bad.entry() + 14 * 3))
            ))
        );

        // Reset bit 16 restores SPI3_USER1 without touching SPI2, and held/clock-off accesses refuse.
        let user1 = SPI3 + 0x14;
        let reset_prog = stores(&[
            (SPI2 + 0x14, 0x5678),
            (user1, 0x1234),
            (SYSTEM + 0x20, 1 << 16),
            (SYSTEM + 0x20, 0),
        ]);
        let mut chip = reset_prog.chip();
        assert_eq!(chip.run_until(c(1000)), None);
        assert_eq!(word(&mut chip, user1), 0xb841_0007);
        assert_eq!(word(&mut chip, SPI2 + 0x14), 0x5678);

        let held = stores(&[(SYSTEM + 0x20, 1 << 16), (user1, 0)]);
        assert_eq!(
            held.chip().run_until(c(1000)),
            Some(Halt::Fault(
                c(5),
                Fault::Refused(
                    Refused::Register("SPI3", "held_in_reset"),
                    store_pc(&held, 1)
                )
            ))
        );
        let clock_off = stores(&[(SYSTEM + 0x18, 0xf9c1_e06f & !(1 << 16)), (user1, 0)]);
        assert_eq!(
            clock_off.chip().run_until(c(1000)),
            Some(Halt::Fault(
                c(5),
                Fault::Refused(
                    Refused::Register("SPI3", "clock_off"),
                    store_pc(&clock_off, 1)
                )
            ))
        );

        // Reset or clock off while sending refuses naming SPI3.
        let rst_sending = spi3_transfer(1 << 31, Some((SYSTEM + 0x20, 1 << 16)));
        assert_eq!(
            rst_sending.chip_on(&[]).run_until(c(1000)),
            Some(Halt::Fault(
                c(17),
                Fault::Refused(
                    Refused::Register("SPI3", "reset_while_sending"),
                    pro(rst_sending.entry() + 17 * 3)
                )
            ))
        );
        let clk_sending = spi3_transfer(1 << 31, Some((SYSTEM + 0x18, 0xf9c1_e06f & !(1 << 16))));
        assert_eq!(
            clk_sending.chip_on(&[]).run_until(c(1000)),
            Some(Halt::Fault(
                c(17),
                Fault::Refused(
                    Refused::Register("SPI3", "clock_off_while_sending"),
                    pro(clk_sending.entry() + 17 * 3)
                )
            ))
        );

        // SPI3 TRANS_DONE raises interrupt source 22 and wakes WAITI.
        let mut wake = Program::new(&[
            0x600c_2000 + 4 * 22,
            SPI3,
            1 << 31,
            0x3,
            1 << 23,
            1 << 24,
            spi2::TRANS_DONE,
        ]);
        wake.l32r(2, 0)
            .movi(3, 1)
            .rri8(6, 3, 2, 0) // map source 22 -> CPU int 1
            .l32r(2, 1)
            .l32r(3, 2)
            .rri8(6, 3, 2, 0x10)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0xe8)
            .l32r(3, 6)
            .rri8(6, 3, 2, 0x34) // INT_ENA = TRANS_DONE
            .l32r(3, 4)
            .rri8(6, 3, 2, 0x00) // UPDATE
            .l32r(3, 5)
            .rri8(6, 3, 2, 0x00) // USR
            .movi(7, 2)
            .wsr(7, INTENABLE)
            .movi(7, 0)
            .wsr(7, PS)
            .raw(&WAITI)
            .raw(&LOOP);
        let mut chip = wake.chip_on(&[]);
        let mut woke = None;
        while let Some(halt) = chip.run_until(c(200)) {
            if let Halt::Fault(_, fault) = halt {
                woke = Some(fault);
                break;
            }
        }
        assert_eq!(woke, Some(Fault::UnmappedFetch(pro(0x4000_0300))));
    }

    /// Programs a bare-metal sequence that drives GPIO4 high, sets up timer wakeup for
    /// `sleep_slow` slow-clock cycles, enters light sleep, polls `RTC_CNTL_INT_RAW` for wakeup or
    /// reject, then drives GPIO5 high and loops.
    fn light_sleep_program(sleep_slow: u32, timer1: u32, timer5: u32, reject_conf: u32) -> Program {
        let mut program = Program::new(&[
            GPIO + 0x08,                       // 0: GPIO_OUT_W1TS_REG
            1 << 4,                            // 1: GPIO4
            GPIO + 0x24,                       // 2: GPIO_ENABLE_W1TS_REG
            (1 << 4) | (1 << 5),               // 3: GPIO4 | GPIO5
            RTC_CNTL + sleep::TIMER1,          // 4
            timer1,                            // 5
            RTC_CNTL + sleep::TIMER5,          // 6
            timer5,                            // 7
            RTC_CNTL + sleep::WAKEUP_STATE,    // 8
            crate::sleep::TIMER << 15,         // 9
            RTC_CNTL + sleep::SLP_REJECT_CONF, // 10
            reject_conf,                       // 11
            RTC_CNTL + sleep::SLP_TIMER0,      // 12
            sleep_slow,                        // 13
            RTC_CNTL + sleep::SLP_TIMER1,      // 14
            1 << 16,                           // 15: MAIN_TIMER_ALARM_EN
            RTC_CNTL + sleep::INT_CLR,         // 16
            0x3,                               // 17: SLP_WAKEUP | SLP_REJECT
            RTC_CNTL + sleep::STATE0,          // 18
            1 << 31,                           // 19: SLEEP_EN
            RTC_CNTL + sleep::INT_RAW,         // 20
            1 << 5,                            // 21: GPIO5
        ]);
        // Enable GPIO4 & GPIO5 outputs, drive GPIO4 high.
        program
            .l32r(2, 2)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0)
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0);
        // Configure TIMER1, TIMER5, WAKEUP_STATE, SLP_REJECT_CONF, SLP_TIMER0/1, INT_CLR, STATE0.
        for &(addr, val) in &[
            (4, 5),
            (6, 7),
            (8, 9),
            (10, 11),
            (12, 13),
            (14, 15),
            (16, 17),
            (18, 19),
        ] {
            program.l32r(2, addr).l32r(3, val).rri8(6, 3, 2, 0);
        }
        // Poll INT_RAW until bit 0 or bit 1 is set, then drive GPIO5 high.
        program.l32r(2, 20).l32r(4, 17);
        let poll = program.pc();
        // l32i a3, a2, 0; and a3, a3, a4; beqz a3, poll
        program
            .rri8(2, 3, 2, 0)
            .raw(&[4 << 4, 3 << 4 | 3, 0x10])
            .beqz(3, poll);
        // Drive GPIO5 high, then spin.
        program.l32r(2, 0).l32r(3, 21).rri8(6, 3, 2, 0).raw(&LOOP);
        program
    }

    #[test]
    fn light_sleep_wakes_on_timer_holds_gpio_freezes_timers_and_matches_chunked_runs() {
        // TIMER1: XTL_BUF_WAIT = 20, CK8M_WAIT = 5. TIMER5: MIN_SLP_VAL = 2.
        let timer1 = (20 << 14) | (5 << 6);
        let timer5 = 2 << 8;
        let sleep_slow = 1000u32;
        let program = light_sleep_program(sleep_slow, timer1, timer5, 0);
        let mut chip = program.chip_on(&[4, 5, 6]);
        // Disable TIMG0 WDT so it stays quiet; start SYSTIMER unit 0 and TIMG0 T0.
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.systimer.write(Tick(0), 0x00, 1 << 30);
        chip.soc
            .watchdogs
            .write_timg(Tick(0), 0, 0x00, 1 << 31 | 1 << 30 | 2 << 13)
            .unwrap();
        // Enable falling-edge interrupt on GPIO6 so we can verify sleep ignores pin edges.
        chip.soc
            .gpio
            .write_at(Tick(0), 0x74 + 4 * 6, 2 << 7)
            .unwrap();
        chip.soc.gpio.set_pad(6, true);

        let mut chunked = chip.clone();
        // Run straight to 10 ms.
        let limit = Tick(4_800_000);
        let mut straight_halts = Vec::new();
        while let Some(halt) = chip.run_until(limit) {
            straight_halts.push((halt, chip.drive(4), chip.drive(5)));
        }
        // Outputs enabled (Low/Low), GPIO4 rose before sleep (High/Low), then GPIO5 rose only
        // after wakeup (~1029 slow cycles = ~7.57 ms).
        assert_eq!(straight_halts.len(), 3, "{straight_halts:?}");
        assert_eq!(straight_halts[0].1, PadDrive::Low);
        assert_eq!(straight_halts[0].2, PadDrive::Low);
        assert_eq!(straight_halts[1].1, PadDrive::High);
        assert_eq!(straight_halts[1].2, PadDrive::Low);
        let wake_halt_at = straight_halts[2].0.at();
        assert_eq!(straight_halts[2].1, PadDrive::High);
        assert_eq!(straight_halts[2].2, PadDrive::High);
        // Expected wakeup tick: 1000 + 20 (XTL) + 5 (CK8M) + 4 (WAKEUP_DELAY) = 1029 slow cycles.
        let expected_wake =
            (1029u128 * u128::from(TICK_HZ)).div_ceil(u128::from(sleep::SLOW_HZ)) as u64;
        assert!(
            wake_halt_at.0 >= expected_wake && wake_halt_at.0 <= expected_wake + 2_000,
            "wake halt at {wake_halt_at:?}, expected ~{expected_wake}"
        );
        // Wakeup cause is RTC_TIMER_TRIG_EN.
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_WAKEUP_CAUSE),
            Ok(crate::sleep::TIMER)
        );
        // RTC main timer advanced past 1029 slow cycles (10 ms at 136 kHz = 1360 cycles).
        assert_eq!(
            chip.soc.sleep.count(limit),
            (u128::from(limit.0) * u128::from(sleep::SLOW_HZ) / u128::from(TICK_HZ)) as u64
        );
        // SYSTIMER was frozen during the ~7.57 ms sleep, so at 10 ms its count is well under 3 ms
        // of 16 MHz ticks (< 48_000), whereas 10 ms unpaused would be 160_000.
        chip.soc.systimer.write(limit, 0x04, 1 << 30);
        let sys_lo = chip.soc.systimer.read(limit, 0x44).unwrap();
        assert!(
            sys_lo < 50_000,
            "SYSTIMER should freeze during sleep: {sys_lo}"
        );
        // TIMG0 T0 was likewise frozen during sleep (< 3 ms at 20 MHz = 60_000).
        chip.soc.watchdogs.write_timg(limit, 0, 0x0c, 1).unwrap();
        let t0_lo = chip.soc.watchdogs.read_timg(limit, 0, 0x04).unwrap();
        assert!(
            t0_lo < 65_000,
            "TIMG0 T0 should freeze during sleep: {t0_lo}"
        );

        // Chunked run (500 us slices, with external GPIO6 toggle mid-sleep) must match bit-for-bit
        // on all halts and drives, and must NOT latch a GPIO6 edge interrupt while sleeping.
        let mut chunked_halts = Vec::new();
        let mut t = 0u64;
        let step = 240_000u64; // 500 us
        while t < limit.0 {
            let next = (t + step).min(limit.0);
            while let Some(halt) = chunked.run_until(Tick(next)) {
                chunked_halts.push((halt, chunked.drive(4), chunked.drive(5)));
            }
            if next == 2_400_000 {
                // Mid-sleep (5 ms): GPIO4 is still held high, and falling GPIO6 does not latch IRQ.
                assert_eq!(chunked.drive(4), PadDrive::High);
                assert_eq!(chunked.drive(5), PadDrive::Low);
                chunked.input(Tick(next), [(6, false)]);
                assert_eq!(chunked.soc.gpio.pending() & (1 << 6), 0);
            }
            t = next;
        }
        assert_eq!(chunked_halts, straight_halts);
        assert_eq!(chunked.soc.gpio.pending() & (1 << 6), 0);
    }

    /// Each halt and the load after it, through `limit`, taking limits from `step`.
    fn loads(chip: &mut Esp32s3, limit: Tick, step: u64) -> Vec<(Halt, Load)> {
        let mut seen = Vec::new();
        let mut t = 0;
        while t < limit.0 {
            t = (t + step).min(limit.0);
            while let Some(halt) = chip.run_until(Tick(t)) {
                seen.push((halt, chip.load()));
            }
        }
        seen
    }

    /// The core waits from its second step on, so the chip draws for no running core from
    /// [`SETTLE`](crate::running::SETTLE) after that step, however the run splits.
    #[test]
    fn a_chip_that_follows_its_load_halts_where_its_core_has_waited_100_us() {
        let mut program = Program::new(&[]);
        program.movi(2, 1).raw(&WAITI).raw(&LOOP);
        let mut chip = program.chip();
        let mut plain = chip.clone();
        chip.follow_load();
        let mut chunked = chip.clone();
        let limit = Tick(2 * crate::running::SETTLE);
        let seen = loads(&mut chip, limit, limit.0);
        let idle = Load::Cpu {
            clock: Speed::Mhz40,
            running: 0,
        };
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].1, idle);
        assert_eq!(seen[0].0.at(), Tick(c(2).0 + crate::running::SETTLE));
        assert_eq!(loads(&mut chunked, limit, 997), seen);
        assert_eq!(loads(&mut plain, limit, limit.0), []);
    }

    #[test]
    fn light_sleep_rejects_past_alarm_immediately_when_reject_enabled() {
        let timer1 = (20 << 14) | (5 << 6);
        let timer5 = 2 << 8;
        // Target = 0 (already due) with LIGHT_SLP_REJECT_EN and timer reject enabled.
        let reject_conf = (1 << 30) | (crate::sleep::TIMER << 12);
        let program = light_sleep_program(0, timer1, timer5, reject_conf);
        let mut chip = program.chip_on(&[4, 5]);
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();

        let mut halts = Vec::new();
        while let Some(halt) = chip.run_until(c(500)) {
            halts.push((halt, chip.drive(4), chip.drive(5)));
        }
        assert_eq!(halts.len(), 3, "{halts:?}");
        // GPIO5 rose within a few dozen cycles (no sleep occurred).
        assert!(
            halts[2].0.at() < c(200),
            "rejected sleep should not suspend: {:?}",
            halts[2].0
        );
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_REJECT_CAUSE),
            Ok(crate::sleep::TIMER)
        );
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::INT_RAW).unwrap() & 0b11,
            0b10
        );
    }

    #[test]
    fn light_sleep_rtc_wdt_pauses_when_configured_and_fires_when_unpaused() {
        let timer1 = 0;
        let timer5 = 2 << 8;
        // Sleep for 1000 slow cycles (~7.35 ms); RTC WDT stage 0 timeout = 200 slow cycles (~1.47 ms).
        let program = light_sleep_program(1000, timer1, timer5, 0);

        // 1. With RTC_CNTL_WDT_PAUSE_IN_SLP (bit 9) set: WDT pauses during sleep, chip wakes cleanly.
        let mut paused = program.chip_on(&[4, 5]);
        paused
            .soc
            .watchdogs
            .write_timg(Tick(0), 0, 0x48, 0)
            .unwrap();
        paused
            .soc
            .watchdogs
            .write_rtc(Tick(0), 0xb0, 0x50d8_3aa1)
            .unwrap();
        paused.soc.watchdogs.write_rtc(Tick(0), 0x9c, 200).unwrap();
        // EN (bit 31) | STG0 = ResetSystem (4 << 28) | PAUSE_IN_SLP (bit 9)
        paused
            .soc
            .watchdogs
            .write_rtc(Tick(0), 0x98, 1 << 31 | 4 << 28 | 1 << 9)
            .unwrap();
        let mut saw_wake = false;
        while let Some(halt) = paused.run_until(Tick(4_000_000)) {
            assert!(
                !matches!(halt, Halt::Fault(..)),
                "paused WDT should not fire: {halt:?}"
            );
            if paused.drive(5) == PadDrive::High {
                saw_wake = true;
            }
        }
        assert!(saw_wake, "expected wake after paused RTC WDT");

        // 2. With RTC_CNTL_WDT_PAUSE_IN_SLP clear: WDT fires mid-sleep at ~200 slow cycles.
        let mut unpaused = program.chip_on(&[4, 5]);
        unpaused
            .soc
            .watchdogs
            .write_timg(Tick(0), 0, 0x48, 0)
            .unwrap();
        unpaused
            .soc
            .watchdogs
            .write_rtc(Tick(0), 0xb0, 0x50d8_3aa1)
            .unwrap();
        unpaused
            .soc
            .watchdogs
            .write_rtc(Tick(0), 0x9c, 200)
            .unwrap();
        unpaused
            .soc
            .watchdogs
            .write_rtc(Tick(0), 0x98, 1 << 31 | 4 << 28)
            .unwrap();
        let mut fault = None;
        while let Some(halt) = unpaused.run_until(Tick(4_000_000)) {
            if let Halt::Fault(at, f) = halt {
                fault = Some((at, f));
                break;
            }
        }
        let (at, f) = fault.expect("unpaused RTC WDT must fire during sleep");
        assert_eq!(
            f,
            Fault::Watchdog {
                watchdog: Watchdog::Rtc,
                stage: 0,
                reset: Reset::Rtc,
            }
        );
        let expected =
            Tick((400u128 * u128::from(TICK_HZ)).div_ceil(u128::from(sleep::SLOW_HZ)) as u64);
        assert_eq!(
            at, expected,
            "WDT should fire at 200 * RTC_STAGE0_SCALE slow cycles"
        );
    }

    #[test]
    fn light_sleep_refuses_unmodeled_modes_and_active_peripherals() {
        let cases: &[(&str, u32, u32, &str, &str)] = &[
            (
                "deep_sleep",
                RTC_CNTL + sleep::DIG_PWC,
                1 << 31,
                "RTC_CNTL",
                "deep_sleep",
            ),
            (
                "modem_pd",
                RTC_CNTL + sleep::DIG_PWC,
                1 << 30,
                "RTC_CNTL",
                "modem_pd",
            ),
            (
                "cpu_pd",
                RTC_CNTL + sleep::DIG_PWC,
                1 << 29,
                "RTC_CNTL",
                "cpu_pd",
            ),
            (
                "dig_peri_pd",
                RTC_CNTL + sleep::DIG_PWC,
                1 << 28,
                "RTC_CNTL",
                "dig_peri_pd",
            ),
            (
                "rtc_peri_pd",
                RTC_CNTL + sleep::PWC,
                1 << 20,
                "RTC_CNTL",
                "rtc_peri_pd",
            ),
            (
                "rtc_mem_pd",
                RTC_CNTL + sleep::PWC,
                1 << 10,
                "RTC_CNTL",
                "rtc_mem_pd",
            ),
            (
                "vddsdio_pd",
                RTC_CNTL + sleep::SDIO_CONF,
                1 << 21,
                "RTC_CNTL",
                "vddsdio_pd",
            ),
            (
                "slow_clock",
                RTC_CNTL + sleep::CLK_CONF,
                1 << 30,
                "RTC_CNTL",
                "slow_clock",
            ),
            (
                "wakeup_source",
                RTC_CNTL + sleep::WAKEUP_STATE,
                (1 << 3 | 1 << 10) << 15,
                "RTC_CNTL",
                "wakeup_bluetooth",
            ),
        ];
        for &(label, reg, val, block, setting) in cases {
            let mut program = Program::new(&[
                RTC_CNTL + sleep::WAKEUP_STATE,
                crate::sleep::TIMER << 15,
                RTC_CNTL + sleep::SLP_TIMER0,
                500,
                RTC_CNTL + sleep::SLP_TIMER1,
                1 << 16,
                reg,
                val,
                RTC_CNTL + sleep::STATE0,
                1 << 31,
            ]);
            for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9)] {
                program.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
            }
            program.raw(&LOOP);
            let mut chip = program.chip();
            chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
            chip.soc.restore(reg, 0);
            let halt = chip.run_until(c(1000));
            assert!(
                matches!(
                    halt,
                    Some(Halt::Fault(_, Fault::Refused(Refused::Register(b, s), _)))
                    if b == block && s == setting
                ),
                "{label}: got {halt:?}"
            );
        }

        // Entering sleep while UART0 is actively shifting a byte is refused as UART sleep_while_sending.
        let mut program = Program::new(&[
            0x6000_0000, // UART0 FIFO
            b'X' as u32,
            RTC_CNTL + sleep::WAKEUP_STATE,
            crate::sleep::TIMER << 15,
            RTC_CNTL + sleep::SLP_TIMER0,
            500,
            RTC_CNTL + sleep::SLP_TIMER1,
            1 << 16,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9)] {
            program.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        program.raw(&LOOP);
        let mut chip = program.chip();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        let halt = chip.run_until(c(1000));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("UART", "sleep_while_sending"), _)
                ))
            ),
            "active UART during sleep: got {halt:?}"
        );
    }

    /// `esp_sleep_enable_gpio_wakeup()` sets `RTC_GPIO_TRIG_EN` (`0x4`, TRM v1.8 Table 10.4-3,
    /// p. 580; Register 10.13, p. 594). A configured digital or RTC pad wakes light sleep at its
    /// level, rejects light sleep when already at that level with `LIGHT_SLP_REJECT_EN` (TRM v1.8
    /// §10.4.5, p. 581; Register 10.24, p. 606), and deep sleep with `GPIO` stays refused.
    #[test]
    fn light_sleep_wakes_on_gpio_level_and_rejects_when_already_active() {
        let gpio_wake = crate::sleep::GPIO << 15;
        // 1. Digital-only GPIO38 (LOW_LEVEL) wakes light sleep when pulled low.
        let mut program = Program::new(&[
            IO_MUX + 4 + 4 * 38,
            1 << 12 | 1 << 9, // GPIO function, FUN_IE
            GPIO + 0x74 + 4 * 38,
            4 << 7 | 1 << 10, // LOW_LEVEL | WAKEUP_ENABLE
            RTC_CNTL + sleep::WAKEUP_STATE,
            gpio_wake,
            RTC_CNTL + sleep::TIMER1,
            0, // zero XTL/CK8M wait so wake is WAKEUP_DELAY_CYCLES
            RTC_CNTL + sleep::TIMER5,
            2 << 8, // MIN_SLP_VAL = 2 slow cycles
            RTC_CNTL + sleep::STATE0,
            1 << 31,
            GPIO + 0x04,
            1 << 4, // mark wake on GPIO4
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9), (10, 11), (12, 13)] {
            program.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        program.raw(&LOOP);
        let image = program.image();
        let mut chip = Esp32s3::new(
            &[4, 38],
            program.entry(),
            [(program.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.gpio.write(0x20, 1 << 4).unwrap();
        chip.input(Tick(0), [(4, false), (38, true)]);
        // Enter sleep and stay asleep while GPIO38 stays high.
        let asleep_at = Tick(100_000);
        assert_eq!(chip.run_until(asleep_at), None);
        assert!(chip.sleeping.is_some(), "should still be in light sleep");
        // Pull GPIO38 low -> wakes chip with SLP_WAKEUP_CAUSE == GPIO (0x4).
        chip.input(asleep_at, [(38, false)]);
        let halt = chip.run_until(Tick(asleep_at.0 + 200_000));
        assert!(
            matches!(halt, Some(Halt::Change { image: true, .. })),
            "expected wake marker on GPIO4, got {halt:?}"
        );
        assert!(chip.sleeping.is_none());
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_WAKEUP_CAUSE),
            Ok(crate::sleep::GPIO)
        );

        // 2. Reject light sleep immediately when GPIO38 is already low and reject is enabled.
        let mut reject_prog = Program::new(&[
            IO_MUX + 4 + 4 * 38,
            1 << 12 | 1 << 9,
            GPIO + 0x74 + 4 * 38,
            4 << 7 | 1 << 10,
            RTC_CNTL + sleep::WAKEUP_STATE,
            gpio_wake,
            RTC_CNTL + sleep::SLP_REJECT_CONF,
            (1 << 30) | (crate::sleep::GPIO << 12),
            RTC_CNTL + sleep::STATE0,
            1 << 31,
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9)] {
            reject_prog.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        reject_prog.raw(&LOOP);
        let image = reject_prog.image();
        let mut chip = Esp32s3::new(
            &[38],
            reject_prog.entry(),
            [(reject_prog.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.input(Tick(0), [(38, false)]);
        assert_eq!(chip.run_until(c(500)), None);
        assert!(chip.sleeping.is_none(), "sleep should have been rejected");
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_REJECT_CAUSE),
            Ok(crate::sleep::GPIO)
        );

        // 3. RTC GPIO7 (HIGH_LEVEL) via RTC_GPIO_PIN7 wakes light sleep when pulled high.
        let mut rtc_prog = Program::new(&[
            RTC_CNTL + 0x484 + 4 * 7,
            1 << 19 | 1 << 13, // MUX_SEL | FUN_IE
            RTC_CNTL + 0x428 + 4 * 7,
            5 << 7 | 1 << 10, // HIGH_LEVEL | WAKEUP_ENABLE
            RTC_CNTL + sleep::WAKEUP_STATE,
            gpio_wake,
            RTC_CNTL + sleep::TIMER1,
            0,
            RTC_CNTL + sleep::TIMER5,
            2 << 8,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
            GPIO + 0x04,
            1 << 4,
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9), (10, 11), (12, 13)] {
            rtc_prog.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        rtc_prog.raw(&LOOP);
        let image = rtc_prog.image();
        let mut chip = Esp32s3::new(
            &[4, 7],
            rtc_prog.entry(),
            [(rtc_prog.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.gpio.write(0x20, 1 << 4).unwrap();
        chip.input(Tick(0), [(4, false), (7, false)]);
        assert_eq!(chip.run_until(asleep_at), None);
        assert!(chip.sleeping.is_some());
        chip.input(asleep_at, [(7, true)]);
        let halt = chip.run_until(Tick(asleep_at.0 + 200_000));
        assert!(matches!(halt, Some(Halt::Change { image: true, .. })));
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_WAKEUP_CAUSE),
            Ok(crate::sleep::GPIO)
        );

        // 4. Deep sleep with GPIO wakeup stays refused as wakeup_gpio.
        let mut deep_prog = Program::new(&[
            RTC_CNTL + sleep::DIG_PWC,
            1 << 31,
            RTC_CNTL + sleep::WAKEUP_STATE,
            gpio_wake,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5)] {
            deep_prog.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        deep_prog.raw(&LOOP);
        let mut chip = deep_prog.chip();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.boots_again = true;
        let halt = chip.run_until(c(500));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("RTC_CNTL", "wakeup_gpio"), _)
                ))
            ),
            "deep sleep GPIO wakeup should be refused, got {halt:?}"
        );
    }

    /// `esp_sleep_enable_wifi_wakeup()` sets `RTC_WIFI_TRIG_EN` (`0x20`, TRM v1.8 Table 10.4-3,
    /// p. 580). In light sleep without an armed TBTT SoC wakeup, Wi-Fi never wakes the chip and
    /// the timer wakes it; when TBTT 0 is armed with `TBTT_SOC_WAKEUP` (`0x6003_5028` bit 29),
    /// TBTT wakes the chip with cause `0x20`. Deep sleep with `WIFI` stays refused.
    #[test]
    fn light_sleep_with_wifi_wakeup_sleeps_until_timer_or_tbtt_and_refuses_deep_sleep() {
        const WIFI_WAKE: u32 = 1 << 5;
        // 1. No Wi-Fi associated / no radio: light sleep with WIFI | TIMER wakes by timer.
        let mut program = Program::new(&[
            RTC_CNTL + sleep::WAKEUP_STATE,
            (crate::sleep::TIMER | WIFI_WAKE) << 15,
            RTC_CNTL + sleep::TIMER1,
            0,
            RTC_CNTL + sleep::TIMER5,
            2 << 8,
            RTC_CNTL + sleep::SLP_TIMER0,
            20,
            RTC_CNTL + sleep::SLP_TIMER1,
            1 << 16,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
            GPIO + 0x04,
            1 << 4,
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9), (10, 11), (12, 13)] {
            program.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        program.raw(&LOOP);
        let image = program.image();
        let mut chip = Esp32s3::new(
            &[4],
            program.entry(),
            [(program.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.gpio.write(0x20, 1 << 4).unwrap();
        let halt = chip.run_until(Tick(500_000));
        assert!(
            matches!(halt, Some(Halt::Change { image: true, .. })),
            "expected timer wake marker on GPIO4, got {halt:?}"
        );
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_WAKEUP_CAUSE),
            Ok(crate::sleep::TIMER)
        );

        // With no timer beside it only an armed TBTT 0 can wake the chip.
        for armed in [false, true] {
            let tbtt = [
                0x6003_5020,
                0,
                0x6003_500c,
                1 << 8,
                0x6003_5030,
                1 | (24 << 16),
                0x6003_5028,
                1 << 31 | 1 << 29 | 3 << 27 | 1 << 26,
            ];
            let asleep = [
                RTC_CNTL + sleep::WAKEUP_STATE,
                WIFI_WAKE << 15,
                RTC_CNTL + sleep::STATE0,
                1 << 31,
            ];
            let words = [if armed { &tbtt[..] } else { &[] }, &asleep].concat();
            let mut program = Program::new(&words);
            for k in (0..words.len()).step_by(2) {
                program.l32r(2, k).l32r(3, k + 1).rri8(6, 3, 2, 0);
            }
            program.raw(&LOOP);
            let mut chip = program.chip();
            chip.use_radio();
            chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
            assert_eq!(chip.run_until(Tick(240_000)), None); // 0.5 ms
            assert!(chip.sleeping.is_some());
            assert_eq!(chip.asleep_no_wake().is_none(), armed);
        }

        // 2. Armed TBTT 0 with TBTT_SOC_WAKEUP wakes light sleep before a distant timer.
        let mut tbtt_prog = Program::new(&[
            0x6003_5020, // TBTT start = 0
            0,
            0x6003_500c, // latch TBTT 0 start
            1 << 8,
            0x6003_5030, // interval = 1 TU (1024 us), ahead = 24 us -> TBTT at 1000 us
            1 | (24 << 16),
            0x6003_5028, // TSF0_ON | TBTT_SOC_WAKEUP | TSF0_MODE | TBTT_ON
            1 << 31 | 1 << 29 | 3 << 27 | 1 << 26,
            RTC_CNTL + sleep::WAKEUP_STATE,
            (crate::sleep::TIMER | WIFI_WAKE) << 15,
            RTC_CNTL + sleep::TIMER1,
            0,
            RTC_CNTL + sleep::TIMER5,
            2 << 8,
            RTC_CNTL + sleep::SLP_TIMER0,
            13_600, // ~100 ms (much later than 1 ms TBTT)
            RTC_CNTL + sleep::SLP_TIMER1,
            1 << 16,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
            GPIO + 0x04,
            1 << 4,
        ]);
        for k in (0..22).step_by(2) {
            tbtt_prog.l32r(2, k).l32r(3, k + 1).rri8(6, 3, 2, 0);
        }
        tbtt_prog.raw(&LOOP);
        let image = tbtt_prog.image();
        let mut chip = Esp32s3::new(
            &[4],
            tbtt_prog.entry(),
            [(tbtt_prog.base, image.as_slice())],
            None,
        );
        chip.use_radio();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.gpio.write(0x20, 1 << 4).unwrap();
        let halt = chip.run_until(Tick(2_000_000)); // ~4.2 ms
        assert!(
            matches!(halt, Some(Halt::Change { image: true, .. })),
            "expected Wi-Fi TBTT wake marker on GPIO4, got {halt:?}"
        );
        assert_eq!(
            chip.load_word(RTC_CNTL + sleep::SLP_WAKEUP_CAUSE),
            Ok(WIFI_WAKE)
        );

        // 3. Deep sleep with WIFI wakeup stays refused as wakeup_wifi (TRM v1.8 Table 10.4-3).
        let mut deep_prog = Program::new(&[
            RTC_CNTL + sleep::DIG_PWC,
            1 << 31,
            RTC_CNTL + sleep::WAKEUP_STATE,
            WIFI_WAKE << 15,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
        ]);
        for &(a, v) in &[(0, 1), (2, 3), (4, 5)] {
            deep_prog.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
        }
        deep_prog.raw(&LOOP);
        let mut chip = deep_prog.chip();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.boots_again = true;
        let halt = chip.run_until(c(500));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("RTC_CNTL", "wakeup_wifi"), _)
                ))
            ),
            "deep sleep WIFI wakeup should be refused, got {halt:?}"
        );
    }

    /// While `SYSTEM_UART2_RST` holds UART2 in reset (TRM v1.8 §17.3.5, p. 826; Register 17.7,
    /// p. 834), stores to UART2 registers stay ignored. In particular, an IDF light-sleep
    /// `suspend_uarts`/`resume_uarts` sequence that writes `UART_FLOW_CONF_REG` around an
    /// intervening `SYSTEM_PERIP_RST_EN1_REG` write must not trip `UART2 sw_flow`.
    #[test]
    fn uart2_held_in_reset_ignores_light_sleep_flow_writes_after_rst_en1_write() {
        const UART2_FLOW: u32 = 0x6002_e034;
        let mut program = Program::new(&[
            SYSTEM + 0x1c, // CLK_EN1: clear UART2_CLK_EN (bit 9)
            1 << 10,
            SYSTEM + 0x24, // RST_EN1: hold UART2_RST (bit 9)
            1 << 9,
            SYSTEM + 0x18, // CLK_EN0: enable RMT_CLK_EN (bit 9)
            0xf9c1_e06f | 1 << 9,
            UART2_FLOW, // uart_ll_force_xoff: write 0, then 9 (SW_FLOW_CON_EN | FORCE_XOFF)
            0,
            9,
            1 << 9, // wake writes RST_EN1 while UART2_RST stays set
            4,      // uart_ll_force_xon: clears FORCE_XOFF (0), sets FORCE_XON (4), clears (0)
        ]);
        // Configure gates: UART2 unclocked & held in reset, RMT clocked.
        program.l32r(2, 0).l32r(3, 1).rri8(6, 3, 2, 0);
        program.l32r(2, 2).l32r(3, 3).rri8(6, 3, 2, 0);
        program.l32r(2, 4).l32r(3, 5).rri8(6, 3, 2, 0);
        // suspend_uarts -> uart_ll_force_xoff(2)
        program.l32r(2, 6).l32r(3, 7).rri8(6, 3, 2, 0);
        program.l32r(3, 8).rri8(6, 3, 2, 0);
        // wake writes RST_EN1 with UART2_RST still set
        program.l32r(2, 2).l32r(3, 9).rri8(6, 3, 2, 0);
        // resume_uarts -> uart_ll_force_xon(2): reads 0, writes 0, writes 4, writes 0
        program.l32r(2, 6).l32r(3, 7).rri8(6, 3, 2, 0);
        program.l32r(3, 10).rri8(6, 3, 2, 0);
        program.l32r(3, 7).rri8(6, 3, 2, 0);
        program.raw(&LOOP);
        let mut chip = program.chip();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        assert_eq!(chip.run_until(c(500)), None);
        assert_eq!(chip.load_word(UART2_FLOW), Ok(0));
    }

    /// A 100 us low pulse wakes light sleep by `GPIO` level (TRM v1.8 Register 6.18, p. 507;
    /// Register 6.51, p. 520; Table 10.4-3, p. 580). Because wakeup waits `XTL_BUF_WAIT` +
    /// `CK8M_WAIT` + `WAKEUP_DELAY_CYCLES` on `RC_SLOW_CLK` (Register 10.8, p. 591), the pulse
    /// ends before the CPU resumes, so `GPIO_IN_REG` (live input, §6.4.4 p. 476; Register 6.16,
    /// p. 506) reads high right after wake, whereas a held low level still reads low.
    #[test]
    fn short_low_pulse_wakes_light_sleep_and_reads_high_after_wake() {
        const SAVE: u32 = 0x3fcb_0000;
        let run_case = |hold_low: bool| -> (u32, u32) {
            let mut program = Program::new(&[
                IO_MUX + 4 + 4 * 7,
                1 << 12 | 1 << 9 | 1 << 8, // GPIO function, FUN_IE | FUN_WPU
                GPIO + 0x74 + 4 * 7,
                4 << 7 | 1 << 10, // LOW_LEVEL | WAKEUP_ENABLE
                RTC_CNTL + 0x428 + 4 * 7,
                4 << 7 | 1 << 10, // RTC_GPIO_PIN7 LOW_LEVEL | WAKEUP_ENABLE
                RTC_CNTL + sleep::WAKEUP_STATE,
                crate::sleep::GPIO << 15,
                RTC_CNTL + sleep::TIMER5,
                2 << 8, // MIN_SLP_VAL = 2 slow cycles (~15 us)
                RTC_CNTL + sleep::STATE0,
                1 << 31, // default TIMER1: XTL_BUF_WAIT=80, CK8M_WAIT=16 -> ~735 us wake latency
                GPIO + 0x3c, // GPIO_IN_REG
                SAVE,
                GPIO + 0x04, // mark wake on GPIO4
                1 << 4,
            ]);
            for &(a, v) in &[(0, 1), (2, 3), (4, 5), (6, 7), (8, 9), (10, 11)] {
                program.l32r(2, a).l32r(3, v).rri8(6, 3, 2, 0);
            }
            // Immediately after wake: read GPIO_IN_REG into SAVE, then drive GPIO4 high.
            program
                .l32r(2, 12)
                .rri8(2, 4, 2, 0)
                .l32r(5, 13)
                .rri8(6, 4, 5, 0)
                .l32r(2, 14)
                .l32r(3, 15)
                .rri8(6, 3, 2, 0)
                .raw(&LOOP);
            let image = program.image();
            let mut chip = Esp32s3::new(
                &[4, 7],
                program.entry(),
                [(program.base, image.as_slice())],
                None,
            );
            chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
            chip.soc.gpio.write(0x20, 1 << 4).unwrap();
            chip.input(Tick(0), [(4, false), (7, true)]);
            let t_low = Tick(48_000); // 100 us (past MIN_SLP_VAL)
            // Enabling `FUN_WPU` on netted GPIO7 emits one drive-image change before sleep.
            assert!(matches!(
                chip.run_until(t_low),
                Some(Halt::Change { image: true, .. })
            ));
            assert_eq!(chip.run_until(t_low), None);
            assert!(chip.sleeping.is_some());
            chip.input(t_low, [(7, false)]);
            let t_high = Tick(t_low.0 + 48_000); // 100 us pulse width
            if !hold_low {
                assert_eq!(chip.run_until(t_high), None);
                assert!(
                    chip.sleeping.is_some(),
                    "still waiting on XTL/CK8M wake delay"
                );
                chip.input(t_high, [(7, true)]);
            }
            let halt = chip.run_until(Tick(t_low.0 + 960_000)); // +2 ms
            assert!(
                matches!(halt, Some(Halt::Change { at, image: true, .. }) if at > t_high),
                "expected wake after pulse ended, got {halt:?}"
            );
            assert_eq!(chip.unmodeled().count(), 0);
            let cause = chip.load_word(RTC_CNTL + sleep::SLP_WAKEUP_CAUSE).unwrap();
            let gpio_in = chip.load_word(SAVE).unwrap();
            (cause, (gpio_in >> 7) & 1)
        };
        // Short 100 us pulse: wakes by GPIO, reads HIGH (1) when CPU resumes ~735 us later.
        assert_eq!(run_case(false), (crate::sleep::GPIO, 1));
        // Held low level: wakes by GPIO, reads LOW (0) when CPU resumes.
        assert_eq!(run_case(true), (crate::sleep::GPIO, 0));
    }

    /// With `IO_MUX_SLP_SEL` set (TRM v1.8 §6.8 Table 6.8-1, p. 480; Register 6.36, p. 514),
    /// entering light sleep switches unheld pads to their `MCU_*` sleep settings on the entry
    /// tick and restores their awake settings on the wake tick: an output with `MCU_OE = 0` lets
    /// go, and a low-level wake pin pulled up awake and pulled down asleep enters sleep without
    /// rejecting, drops low on entry, and wakes by `GPIO` well before a 20 ms timer.
    #[test]
    fn light_sleep_slp_sel_switches_drives_wakes_by_gpio_and_restores_on_wake() {
        const SAVE: u32 = 0x3fc9_0020;
        let wake_ena = (crate::sleep::GPIO | crate::sleep::TIMER) << 15;
        let reject_conf = (1 << 30) | ((crate::sleep::GPIO | crate::sleep::TIMER) << 12);
        // 20 ms at 136 kHz RC_SLOW_CLK = 2720 cycles.
        let timer_20ms: u32 = 2720;
        // GPIO5: awake FUN_IE | FUN_WPU (GPIO func 1), asleep SLP_SEL | MCU_IE | MCU_WPD.
        let gpio5_mux = (1 << 12) | (1 << 9) | (1 << 8) | (1 << 4) | (1 << 2) | (1 << 1);
        // GPIO6: awake GPIO func 1 output HIGH, asleep SLP_SEL with MCU_OE=0, floating.
        let gpio6_mux = (1 << 12) | (1 << 1);
        let mut program = Program::new(&[
            IO_MUX + 4 + 4 * 5,
            gpio5_mux,
            IO_MUX + 4 + 4 * 6,
            gpio6_mux,
            GPIO + 0x08, // GPIO_OUT_W1TS
            1 << 6,
            GPIO + 0x24, // GPIO_ENABLE_W1TS
            1 << 6,
            GPIO + 0x74 + 4 * 5, // GPIO_PIN5: LOW_LEVEL | WAKEUP_ENABLE
            (4 << 7) | (1 << 10),
            RTC_CNTL + sleep::WAKEUP_STATE,
            wake_ena,
            RTC_CNTL + sleep::SLP_REJECT_CONF,
            reject_conf,
            RTC_CNTL + sleep::TIMER5,
            2 << 8, // MIN_SLP_VAL = 2 slow cycles (~15 us)
            RTC_CNTL + sleep::SLP_TIMER0,
            timer_20ms,
            RTC_CNTL + sleep::SLP_TIMER1,
            1 << 16, // MAIN_TIMER_ALARM_EN
            RTC_CNTL + sleep::STATE0,
            1 << 31, // SLEEP_EN
            RTC_CNTL + sleep::SLP_WAKEUP_CAUSE,
            SAVE,
            RTC_CNTL + sleep::SLP_REJECT_CAUSE,
        ]);
        for pair in 0..11 {
            program
                .l32r(2, pair * 2)
                .l32r(3, pair * 2 + 1)
                .rri8(6, 3, 2, 0);
        }
        // After wake, save wakeup cause at SAVE and reject cause at SAVE + 4.
        program
            .l32r(2, 22)
            .rri8(2, 4, 2, 0)
            .l32r(5, 23)
            .rri8(6, 4, 5, 0)
            .l32r(2, 24)
            .rri8(2, 4, 2, 0)
            .rri8(6, 4, 5, 4)
            .raw(&LOOP);

        let image = program.image();
        let mut chip = Esp32s3::new(
            &[5, 6],
            program.entry(),
            [(program.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        // Start with GPIO5 pulled high (matching its awake pull-up).
        chip.input(Tick(0), [(5, true), (6, false)]);

        // Drain initial awake drive changes (GPIO5 PullUp, GPIO6 High) until sleep entry.
        let mut sleep_entry = None;
        let mut now = Tick(0);
        let limit = Tick(9_600_000); // 20 ms
        while now < limit {
            let Some(halt) = chip.run_until(limit) else {
                break;
            };
            now = halt.at();
            if chip.sleeping.is_some() {
                sleep_entry = Some((now, chip.drive(5), chip.drive(6)));
                // The circuit sees GPIO5 switch to PullDown and brings the net low at entry.
                chip.input(now, [(5, false)]);
                break;
            }
            if matches!(halt, Halt::Change { image: true, .. }) {
                let l5 = matches!(chip.drive(5), PadDrive::High | PadDrive::PullUp);
                let l6 = matches!(chip.drive(6), PadDrive::High | PadDrive::PullUp);
                chip.input(now, [(5, l5), (6, l6)]);
            }
        }
        let (entered, d5_asleep, d6_asleep) =
            sleep_entry.expect("expected Halt::Change at light-sleep entry");
        assert_eq!(d5_asleep, PadDrive::PullDown, "GPIO5 switches to MCU_WPD");
        assert_eq!(d6_asleep, PadDrive::Off, "GPIO6 lets go when MCU_OE=0");

        // Advance well short of the 20 ms timer (5 ms): GPIO5 low wakes the chip and restores drives.
        let wake_halt = chip
            .run_until(Tick(entered.0 + 2_400_000))
            .expect("expected wake Halt::Change before 20 ms timer");
        assert!(
            matches!(wake_halt, Halt::Change { image: true, .. }),
            "expected drive-restoring Halt::Change on wake, got {wake_halt:?}"
        );
        assert!(chip.sleeping.is_none(), "chip should be awake");
        assert_eq!(chip.drive(5), PadDrive::PullUp, "GPIO5 restores FUN_WPU");
        assert_eq!(chip.drive(6), PadDrive::High, "GPIO6 restores output High");
        chip.input(wake_halt.at(), [(5, true), (6, true)]);
        assert_eq!(chip.run_until(Tick(wake_halt.at().0 + 10_000)), None);
        assert_eq!(
            chip.load_word(SAVE),
            Ok(crate::sleep::GPIO),
            "should wake by GPIO, not timer"
        );
        assert_eq!(
            chip.load_word(SAVE + 4),
            Ok(0),
            "sleep should enter and wake by GPIO, not reject"
        );
    }

    /// On light-sleep wake that moves a netted pad's drive (`SLP_SEL`), edge sensing waits until
    /// the circuit delivers the restored levels for that tick (all pins together), so fast pins
    /// whose sleep pull-down brought them low and awake pull-up restores high latch no edges,
    /// while a slow pin still low at wake latches its falling edge and later its rising edge —
    /// even when the circuit reports no level change on the wake tick. Nothing latches on entry.
    #[test]
    fn light_sleep_slp_sel_wake_senses_after_restored_inputs_without_spurious_edges() {
        const SAVE: u32 = 0x3fc9_0040;
        let wake_ena = crate::sleep::TIMER << 15;
        let timer_2ms: u32 = 272;
        // Awake: GPIO func 1, FUN_IE | FUN_WPU. Asleep: SLP_SEL | MCU_WPD (and optional MCU_IE).
        let slp_in = (1 << 12) | (1 << 9) | (1 << 8) | (1 << 4) | (1 << 2) | (1 << 1);
        let slp_dis = (1 << 12) | (1 << 9) | (1 << 8) | (1 << 2) | (1 << 1);

        // Part A: GPIO4 (Fall), GPIO5 (Rise), GPIO6 (Any), GPIO7 (Any, MCU_IE=0) all bounce back
        // high together at wake; slow GPIO8 (Any) stays low past wake, then rises later.
        let mut program = Program::new(&[
            IO_MUX + 4 + 4 * 4,
            slp_in,
            IO_MUX + 4 + 4 * 5,
            slp_in,
            IO_MUX + 4 + 4 * 6,
            slp_in,
            IO_MUX + 4 + 4 * 7,
            slp_dis,
            IO_MUX + 4 + 4 * 8,
            slp_in,
            GPIO + 0x74 + 4 * 4,
            2 << 7, // FALL
            GPIO + 0x74 + 4 * 5,
            1 << 7, // RISE
            GPIO + 0x74 + 4 * 6,
            3 << 7, // ANY
            GPIO + 0x74 + 4 * 7,
            3 << 7, // ANY
            GPIO + 0x74 + 4 * 8,
            3 << 7, // ANY
            GPIO + 0x4c,
            0x1f0, // clear GPIO_STATUS bits 4..=8 before sleep
            RTC_CNTL + sleep::WAKEUP_STATE,
            wake_ena,
            RTC_CNTL + sleep::TIMER5,
            2 << 8,
            RTC_CNTL + sleep::SLP_TIMER0,
            timer_2ms,
            RTC_CNTL + sleep::SLP_TIMER1,
            1 << 16,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
            GPIO + 0x44, // GPIO_STATUS_REG
            SAVE,
        ]);
        for pair in 0..16 {
            program
                .l32r(2, pair * 2)
                .l32r(3, pair * 2 + 1)
                .rri8(6, 3, 2, 0);
        }
        // After wake, read GPIO_STATUS_REG into SAVE.
        program
            .l32r(2, 32)
            .rri8(2, 4, 2, 0)
            .l32r(5, 33)
            .rri8(6, 4, 5, 0)
            .raw(&LOOP);

        let image = program.image();
        let mut chip = Esp32s3::new(
            &[4, 5, 6, 7, 8],
            program.entry(),
            [(program.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.input(
            Tick(0),
            [(4, true), (5, true), (6, true), (7, true), (8, true)],
        );

        let limit = Tick(4_800_000);
        let mut entered = None;
        while let Some(halt) = chip.run_until(limit) {
            if chip.sleeping.is_some() {
                entered = Some(halt.at());
                for pad in 4..=8 {
                    assert_eq!(chip.drive(pad), PadDrive::PullDown, "pad {pad} asleep");
                }
                chip.input(
                    halt.at(),
                    [(4, false), (5, false), (6, false), (7, false), (8, false)],
                );
                assert_eq!(
                    chip.load_word(GPIO + 0x44).unwrap() & 0x1f0,
                    0,
                    "sleep entry must latch no edge"
                );
                break;
            }
        }
        let entered = entered.expect("expected sleep entry halt");

        let wake = chip
            .run_until(Tick(entered.0 + 4_800_000))
            .expect("expected wake halt");
        assert!(matches!(wake, Halt::Change { image: true, .. }));
        assert!(chip.sleeping.is_none());
        // Fast pins 4..=7 all come back high together; slow pin 8 stays low past wake.
        chip.input(wake.at(), [(4, true), (5, true), (6, true), (7, true)]);
        assert_eq!(chip.run_until(Tick(wake.at().0 + 10_000)), None);
        assert_eq!(
            chip.load_word(SAVE).unwrap() & 0x1f0,
            1 << 8,
            "fast pins 4..=7 latch nothing; slow pin 8 latches its falling edge"
        );
        // Clear GPIO8 status, then bring slow pin 8 back high -> latches its rising edge.
        chip.soc.gpio.write(0x4c, 1 << 8).unwrap();
        assert_eq!(chip.load_word(GPIO + 0x44).unwrap() & (1 << 8), 0);
        chip.input(Tick(wake.at().0 + 20_000), [(8, true)]);
        assert_eq!(
            chip.load_word(GPIO + 0x44).unwrap() & (1 << 8),
            1 << 8,
            "slow pin 8 latches its rising edge when its net comes up"
        );

        // Part B: single slow pin stays low at wake, so the circuit calls NO chip.input() on wake.
        // The deferred wake sense must still run before the core reads GPIO_STATUS / GPIO_PCPU_INT.
        let mut slow_only = Program::new(&[
            IO_MUX + 4 + 4 * 4,
            slp_in,
            GPIO + 0x74 + 4 * 4,
            (2 << 7) | (1 << 13), // FALL | INT_ENA bit 0
            GPIO + 0x4c,
            1 << 4,
            RTC_CNTL + sleep::WAKEUP_STATE,
            wake_ena,
            RTC_CNTL + sleep::TIMER5,
            2 << 8,
            RTC_CNTL + sleep::SLP_TIMER0,
            timer_2ms,
            RTC_CNTL + sleep::SLP_TIMER1,
            1 << 16,
            RTC_CNTL + sleep::STATE0,
            1 << 31,
            GPIO + 0x44, // GPIO_STATUS_REG
            GPIO + 0x5c, // GPIO_PCPU_INT_REG
            SAVE,
        ]);
        for pair in 0..8 {
            slow_only
                .l32r(2, pair * 2)
                .l32r(3, pair * 2 + 1)
                .rri8(6, 3, 2, 0);
        }
        slow_only
            .l32r(2, 16)
            .rri8(2, 4, 2, 0)
            .l32r(5, 18)
            .rri8(6, 4, 5, 0)
            .l32r(2, 17)
            .rri8(2, 4, 2, 0)
            .rri8(6, 4, 5, 4)
            .raw(&LOOP);

        let image = slow_only.image();
        let mut chip = Esp32s3::new(
            &[4],
            slow_only.entry(),
            [(slow_only.base, image.as_slice())],
            None,
        );
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.input(Tick(0), [(4, true)]);
        let mut entered = None;
        while let Some(halt) = chip.run_until(limit) {
            if chip.sleeping.is_some() {
                entered = Some(halt.at());
                chip.input(halt.at(), [(4, false)]);
                assert_eq!(chip.load_word(GPIO + 0x44).unwrap() & (1 << 4), 0);
                break;
            }
        }
        let entered = entered.expect("expected sleep entry halt");
        let wake = chip
            .run_until(Tick(entered.0 + 4_800_000))
            .expect("expected wake halt");
        assert!(matches!(wake, Halt::Change { image: true, .. }));
        // Intentionally call NO chip.input() here (circuit reported no level change on wake).
        assert_eq!(chip.run_until(Tick(wake.at().0 + 10_000)), None);
        assert_eq!(
            chip.load_word(SAVE).unwrap() & (1 << 4),
            1 << 4,
            "deferred sense must latch GPIO4 falling edge before core reads GPIO_STATUS"
        );
        assert_eq!(
            chip.load_word(SAVE + 4).unwrap() & (1 << 4),
            1 << 4,
            "deferred sense must raise GPIO4 in GPIO_PCPU_INT before core runs"
        );
    }

    #[test]
    fn gpio_strap_and_usb_clock_gate_run_without_unmodeled_warnings() {
        let mut program = Program::new(&[
            GPIO + 0x38,            // GPIO_STRAP_REG
            SYSTEM + 0x1c,          // SYSTEM_PERIP_CLK_EN1_REG
            0x0200,                 // clear USB_DEVICE_CLK_EN (bit 10)
            0x0600,                 // re-enable USB_DEVICE_CLK_EN
            USB_SERIAL_JTAG + 0x18, // CONF0
        ]);
        // Read GPIO_STRAP_REG, toggle USB clock off and back on, read USB CONF0.
        program
            .l32r(2, 0)
            .rri8(2, 5, 2, 0)
            .l32r(2, 1)
            .l32r(3, 2)
            .rri8(6, 3, 2, 0)
            .l32r(3, 3)
            .rri8(6, 3, 2, 0)
            .l32r(2, 4)
            .rri8(2, 6, 2, 0)
            .raw(&LOOP);
        let mut chip = program.chip();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        assert_eq!(chip.run_until(c(200)), None);
        assert_eq!(chip.unmodeled().count(), 0);
        assert_eq!(chip.load_word(GPIO + 0x38), Ok(1 << 3));

        // Accessing USB_SERIAL_JTAG while its clock bit is clear is refused as clock_off.
        let mut gated = Program::new(&[SYSTEM + 0x1c, 0x0200, USB_SERIAL_JTAG + 0x18]);
        gated
            .l32r(2, 0)
            .l32r(3, 1)
            .rri8(6, 3, 2, 0)
            .l32r(2, 2)
            .rri8(2, 4, 2, 0)
            .raw(&LOOP);
        let mut chip = gated.chip();
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        let halt = chip.run_until(c(200));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register("USB_SERIAL_JTAG", "clock_off"), _)
                ))
            ),
            "gated USB access: got {halt:?}"
        );
    }
}
