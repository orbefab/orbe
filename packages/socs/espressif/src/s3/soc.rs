//! What the cores see: their memories and the peripherals, on the chip's tick timeline.
//!
//! Every chip has SRAM, both RTC memories and the peripherals. A chip booted from flash also has
//! the mask ROM and the flash through the MMU. Its registers that the captured state
//! names and no model owns are kept as plain words.
//!
//! Each core reaches the SoC through a [`CoreBus`], which knows the core and the step it is in.
//! Every peripheral access turns its cycle into a tick through [`Soc::stamp`], so a peripheral
//! never sees time go back when one core's access comes a cycle after its step's start.

use std::collections::BTreeMap;
use std::iter;
use std::ops::Range;
use std::sync::Arc;

use orbe_xtensa::{Bus, Cause, Cycle, Exit, PagedRam, Width};

use super::CoreId;

use super::aes::{self, Aes};
use super::analog::Analog;
use super::app::{self, AppControl, Hold, Move, Steer};
use super::blocks;
use super::boot;
use super::calibration::{self, Calibration};
use super::clock::{CpuClock, Source, Tick};
use super::code::Code;
use super::draw;
use super::efuse::{Efuse, EfuseSet};
use super::events::{Events, Peripheral};
use super::extmem;
use super::fixed::Fixed;
use super::flash::{self, Flash};
use super::gates::{self, Block, Gates};
use super::gdma::{self, Gdma};
use super::gpio::{self, Gpio, PADS, PadDrive};
use super::i2c::{self, I2C0, I2C1, I2c};
use super::icache;
use super::ledc::{self, Ledc};
use super::matrix::{self, Matrix};
use super::mcpwm::{self, Mcpwm};
use super::pcnt::{self, Pcnt};
use super::psram::{self, Psram, PsramKind, Spi0Regs};
use super::rmt::{self, Rmt};
use super::rng::{self, Rng};
use super::rom;
use super::rsa::{self, Rsa};
use super::rtc_io;
use super::sar::{self, Sar};
use super::sha::{self, Sha};
use super::sleep::{self, RtcSleep};
use super::spi1::{self, FlashRefusal, Spi1, Spi1Error};
use super::spi2::{self, SPI2 as SPI2_BASE, SPI3 as SPI3_BASE, Setting, Spi};
use super::timers::{Expiry, Register, Systimer, Watchdogs};
use super::tsens::{self, Tsens};
use super::uart::{self, Uarts};
use super::usb::{self, UsbSerialJtag};
use super::wifi::{self, Radio, Store};
use super::{Duty, Pc, RAM, Refused, ResetCause, Touch};
use crate::ahead::{Chip, Stretch, part};
use crate::host::recorded_cause;
use crate::sleep::{EXT0, Sleeping};

pub(crate) const SRAM: usize = 512 * 1024;
/// RTC fast memory, on both buses at one address.
pub(crate) const RTC_FAST: Range<u32> = 0x600f_e000..0x6010_0000;
/// RTC slow memory, on the data bus.
pub(crate) const RTC_SLOW: Range<u32> = 0x5000_0000..0x5000_2000;

/// Whether `addr` is in the data RAM or the flash data window, where a fetch raises
/// `InstructionFetchError`.
///
/// The bus refuses that fetch, not the region protection. The boot ROM's reset code writes
/// `_memmap_cacheattr_reset`, `0x2222_211f`, to the instruction side, which gives the region of
/// both windows attribute 1, and `core-matmap.h` lets that one fetch. ESP-IDF v5.5.5's
/// `esp_cpu_configure_region_protection` then sets the region with `wdtlb` alone, the data side.
/// But only the data bus reaches addresses below `0x4000_0000` (ESP32-S3 TRM v1.8, 4.3.1), and
/// `corebits.h` has a fetch the memory system refuses as `EXCCAUSE_INSTR_ERROR`, 2. ESP-IDF's page
/// on fatal errors names `InstrFetchProhibited` for a PC like this, but S3 boards print
/// `InstructionFetchError` with the PC's word in `EXCVADDR`: at `0x3fce_9f00`
/// (espressif/esp-tflite-micro#10), `0x3fcd_7324` (espressif/esp-webrtc-solution#29) and
/// `0x3c06_10b8` (espressif/esp-iot-solution#776). ESP-IDF's own panic test expects the same of an
/// S3 in the flash data window (`tools/test_apps/system/panic/pytest_panic.py`).
fn holds_data(addr: u32) -> bool {
    flash::DROM.contains(&addr) || Soc::sram_offset(addr, false).is_some()
}

/// Addresses with nothing behind them (ESP32-S3 TRM v1.8, tables 4.3-1 to 4.3-3) where an S3
/// board's panic shows what a fetch does. Each is an `IllegalInstruction`, and those with a register
/// dump leave `EXCVADDR` at 0, as the zero word does, which is `ill`: at `0x2978_2528`
/// (espressif/arduino-esp32#7283), `0x4fff_4fff` (waveshareteam/ESP32-S3-Touch-AMOLED-2.06#17),
/// `0x6c61_5674` (meshtastic/firmware#9880) and `0x6d75_645f` (espressif/esp-idf#13219). No panic
/// was found for the other gaps, the peripherals or RTC slow memory, so a fetch there ends the run.
const NOTHING: [Range<u32>; 3] = [
    0x2000_0000..0x3c00_0000,
    0x4400_0000..0x5000_0000,
    0x6010_0000..0x8000_0000,
];

/// The netted GPIOs fit one mask.
const _: () = assert!(PADS <= 64);

const PERIPHERALS: Range<u32> = 0x6000_0000..0x600d_1000;
pub(crate) const GPIO: u32 = 0x6000_4000;
pub(crate) const RTC_CNTL: u32 = 0x6000_8000;
pub(crate) const IO_MUX: u32 = 0x6000_9000;
/// SPI0, the controller the cache reads the flash through. Its registers are plain words.
pub(crate) const SPI0: u32 = 0x6000_3000;
pub(crate) const SPI1: u32 = 0x6000_2000;
pub(crate) const EFUSE: u32 = 0x6000_7000;
const ANALOG: u32 = 0x6000_e000;
pub(crate) const TIMG0: u32 = 0x6001_f000;
pub(crate) const TIMG1: u32 = 0x6002_0000;
pub(crate) const SYSTIMER: u32 = 0x6002_3000;
pub(crate) const SPI2: u32 = SPI2_BASE;
pub(crate) const SPI3: u32 = SPI3_BASE;
const SYSCON: u32 = 0x6002_6000;
pub(crate) const LEDC: u32 = 0x6001_9000;
pub(crate) const MCPWM0: u32 = 0x6001_e000;
pub(crate) const MCPWM1: u32 = 0x6002_c000;
pub(crate) const PCNT: u32 = 0x6001_7000;
pub(crate) const RMT: u32 = 0x6001_6000;
pub(crate) const USB_SERIAL_JTAG: u32 = 0x6003_8000;
pub(crate) const AES: u32 = 0x6003_a000;
pub(crate) const SHA: u32 = 0x6003_b000;
pub(crate) const RSA: u32 = 0x6003_c000;
const APB_SARADC: u32 = 0x6004_0000;
pub(crate) const GDMA: u32 = 0x6003_f000;
pub(crate) const SYSTEM: u32 = 0x600c_0000;
/// `SYSTEM_CPU_PER_CONF_REG` and `SYSTEM_SYSCLK_CONF_REG`, which pick the CPU clock.
const CPU_PER_CONF: u32 = 0x10;
const SYSCLK_CONF: u32 = 0x60;
/// The permission controls. Its registers start at 0 and keep what is written, and no access
/// is checked against them.
const SENSITIVE: u32 = 0x600c_1000;
const INTERRUPT_CORE0: u32 = 0x600c_2000;
pub(crate) const EXTMEM: u32 = 0x600c_4000;
const MMU_TABLE: Range<u32> = flash::MMU_TABLE..flash::MMU_TABLE + 4 * flash::ENTRIES as u32;
const BLOCK: u32 = 0x1000;

/// A change of a PWM output on a GPIO matrix signal, LEDC's or MCPWM's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Edge {
    pub(crate) at: Tick,
    pub(crate) signal: u16,
    pub(crate) level: bool,
}

/// What a GDMA OUT channel read: the SRAM offsets of its descriptors and buffers, the
/// physical PSRAM ranges of its buffers in external RAM, the same in the order sent with each
/// one's place in the data, and the channel.
#[derive(Default)]
struct Read {
    sram: Vec<Range<u32>>,
    psram: Vec<Range<u32>>,
    segments: Vec<psram::Segment>,
    channel: Option<usize>,
}

/// What GDMA reads a buffer in external RAM through: the MMU, the PSRAM array behind it, and the
/// EDMA permission registers. GDMA reaches external RAM on its own AHB bus through SPI0, not
/// through the data cache (ESP32-S3 TRM v1.8 §3.3 and §4.3.4).
struct External<'a> {
    flash: Option<&'a Flash>,
    psram: Option<&'a Psram>,
    /// SPI0 is set for octal PSRAM and no flash command holds SPI1 busy, as a data-bus access
    /// to PSRAM needs too.
    runs: bool,
    boundaries: [u32; 3],
    /// `SENSITIVE_EDMA_PMS_<peripheral>_REG` of each peripheral fed from external RAM.
    attrs: [(u32, u32); 3],
}

impl External<'_> {
    fn edma(&self, peripheral: u32) -> gdma::Edma {
        let attr = self
            .attrs
            .iter()
            .find(|&&(fed, _)| fed == peripheral)
            .map_or(0, |&(_, attr)| attr);
        gdma::Edma {
            boundaries: self.boundaries,
            attr,
        }
    }

    /// Appends the `len` bytes at `addr` in the external RAM window to `data`, through the MMU
    /// page by page, with their physical ranges added to `read` and, with their place in
    /// `data`, to `segments`.
    fn read(
        &self,
        edma: gdma::Edma,
        addr: u32,
        len: u32,
        data: &mut Vec<u8>,
        read: &mut Vec<Range<u32>>,
        segments: &mut Vec<psram::Segment>,
    ) -> Result<(), Setting> {
        if !edma.reads(addr, len) {
            return Err(Setting::DmaPermission);
        }
        let (Some(flash), Some(psram), true) = (self.flash, self.psram, self.runs) else {
            return Err(Setting::DmaExternal);
        };
        let end = addr + len;
        let mut at = addr;
        while at < end {
            let chunk = (end - at).min(flash::PAGE - (at & (flash::PAGE - 1)));
            let phys = flash.psram_addr(at).ok_or(Setting::DmaExternal)?;
            let sent = data.len() as u32;
            psram
                .dma_read(phys, chunk, data)
                .ok_or(Setting::DmaExternal)?;
            match segments.last_mut() {
                Some(last) if last.at + last.len == sent && last.phys + last.len == phys => {
                    last.len += chunk;
                }
                _ => segments.push(psram::Segment {
                    at: sent,
                    len: chunk,
                    phys,
                }),
            }
            match read.last_mut() {
                Some(last) if last.end == phys => last.end += chunk,
                _ => read.push(phys..phys + chunk),
            }
            at += chunk;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Soc {
    pub(crate) clock: CpuClock,
    pub(crate) sram: PagedRam,
    rtc_fast: PagedRam,
    rtc_slow: PagedRam,
    /// The mask ROM, on a chip booted from flash.
    rom: Option<Fixed>,
    flash: Option<Flash>,
    /// External PSRAM on SPI0/SPI1 CS1, when enabled.
    psram: Option<Box<Psram>>,
    /// Extra CPU wait cycles accrued by the current instruction's external-memory access.
    wait_cycles: u64,
    /// The code version the cores' decode tables run on, and the lines it watches.
    pub(crate) code: Code,
    /// The next event of each peripheral the last poll found.
    events: Events,
    /// Registers kept as plain words, by address.
    plain: BTreeMap<u32, u32>,
    /// The plain words `RTC_CNTL_OPTIONS0_REG` and `RTC_CNTL_SW_CPU_STALL_REG`, which the
    /// scheduler reads before each slice.
    stall: (u32, u32),
    pub(crate) gpio: Gpio,
    pub(crate) systimer: Systimer,
    pub(crate) watchdogs: Watchdogs,
    pub(crate) sleep: RtcSleep,
    rng: Rng,
    pub(crate) usb: UsbSerialJtag,
    pub(crate) spi: [Spi; 2],
    gdma: Gdma,
    pub(crate) aes: Aes,
    sha: Sha,
    rsa: Rsa,
    /// `SYSTEM_RSA_PD_CTRL_REG` (`0x600c_0040`), resets with `SYSTEM_RSA_MEM_PD` set.
    rsa_pd_ctrl: u32,
    pub(crate) ledc: Ledc,
    pub(crate) mcpwm: Mcpwm,
    pub(crate) pcnt: Pcnt,
    pub(crate) i2c: [I2c; 2],
    /// The I2C buses the host armed to run as records.
    pub(crate) i2c_armed: Option<Box<i2c::Armed>>,
    pub(crate) rmt: Rmt,
    pub(crate) uart: Uarts,
    /// The changes of the LEDC channels' and MCPWM generators' signals that the chip has not
    /// taken, in time order.
    pub(crate) edges: Vec<Edge>,
    /// The `Duty` records those updates and the routes to netted pads made, in time order.
    pub(crate) duties: Vec<Duty>,
    gates: Gates,
    analog: Analog,
    efuse: Efuse,
    /// The SAR ADCs' RTC controllers in SENS, and APB_SARADC's arbiter register.
    sar: Sar,
    /// The internal temperature sensor in SENS.
    tsens: Tsens,
    /// The Wi-Fi radio's registers, on a chip built with its radio.
    radio: Option<Box<Radio>>,
    pub(super) spi1: Spi1,
    matrix: Matrix,
    /// Each timer group's RTC clock calibration.
    calibration: [Calibration; 2],
    /// The GPIOs with nets, whose drives the image holds.
    netted: Vec<u8>,
    /// Bit `n` set for each GPIO `n` in `netted`, each below [`PADS`].
    netted_mask: u64,
    pub(crate) unmodeled: BTreeMap<u32, Touch>,
    /// Each write that changed a register the model keeps without running its effect, with
    /// that register, in the order the writes landed. The chip is copied on every landing, so
    /// copies share the list, and a change copies it once at most.
    pub(crate) changes: Arc<Vec<(u32, Touch)>>,
    /// The register, word and touch of the change the last stop reported, which is listed when
    /// the core runs the store again and it lands.
    pub(crate) pending: Option<(u32, u32, Touch)>,
    /// The SRAM offsets of the descriptors and buffers the last SPI2 or SPI3 transfer read
    /// through GDMA, which a store may not reach while it runs.
    in_flight: [Vec<Range<u32>>; 2],
    /// The physical PSRAM ranges of the buffers the last SPI2 or SPI3 transfer read through
    /// GDMA, which a write into PSRAM may not reach while it runs.
    in_flight_psram: [Vec<Range<u32>>; 2],
    /// The GDMA channel the last SPI2 or SPI3 transfer sent from.
    sent_from: [Option<usize>; 2],
    /// A store changed a netted pad's drive at this tick, so the next fetch stops the core.
    pub(crate) changed: Option<Tick>,
    /// A store started an ADC conversion that samples its pad at this tick, so the next fetch
    /// stops the core and the run asks the host for the pad's voltage.
    pub(crate) sampled: Option<Tick>,
    /// A store changed the CPU clock, so the next fetch stops the core and the run maps its
    /// limits to cycles again.
    pub(crate) reclocked: bool,
    /// A store moved a watchdog's deadline, the tick of the next LEDC update, an I2C or USB
    /// event, or the tick RMT next raises its interrupt, or sent a `Duty` record for a pad it
    /// routed, so the next fetch stops the core and the run reads the change.
    pub(crate) rearmed: bool,
    /// The first access to an unmodeled register stopped the core, so the timeline can take the
    /// access's PC.
    pub(crate) first_touch: Option<u32>,
    /// A change of a kept register stopped the core, so the timeline can take its PC.
    pub(crate) change_stop: bool,
    /// The core fetched outside its memories.
    pub(crate) unmapped_fetch: bool,
    /// A store started an SPI2/SPI3 transfer, an RMT transmission or a Wi-Fi frame, so the next
    /// fetch stops the core and the run reads its end.
    pub(crate) started: bool,
    /// A store by this core started an I2C0 or I2C1 transfer, so the run takes that core's PC as
    /// the transfer's.
    pub(crate) i2c_started: [Option<CoreId>; 2],
    /// `write_kept` started an SPI2 or SPI3 transfer that GDMA feeds from PSRAM, and has not
    /// handed the core to `spi_started`.
    spi_streamed: [bool; 2],
    /// A store by this core started an SPI2 or SPI3 transfer that GDMA feeds from PSRAM. The
    /// run takes that core's PC, which an underflow names.
    pub(crate) spi_started: [Option<CoreId>; 2],
    /// A store by this core started an RMT transmission. The run takes that core's PC, which a
    /// transmission that never ends names.
    pub(crate) rmt_started: Option<CoreId>,
    /// `write_kept` started a transmission and has not handed the core to `rmt_started`.
    rmt_pending: bool,
    /// A store by this core wrote a UART. The run takes that core's PC, which a frame that
    /// meets a setting names.
    pub(crate) uart_started: Option<CoreId>,
    /// The first tick, since the run last took it, at which a store or a core may have changed
    /// what the chip draws from its supply: the CPU clock's row, the radio's receiver, or how
    /// many cores run. A store that sets it stops the core at the next fetch.
    pub(crate) redrawn: Option<Tick>,
    /// Whether the run follows what the chip draws, so [`Soc::redraw`] keeps a tick.
    pub(crate) draws: bool,
    /// A store requested a sleep, so the next fetch stops the core and the run enters it.
    pub(crate) sleep_request: Option<Sleeping>,
    /// A store ended the run, and stopped the core.
    pub(crate) ending: Option<Ending>,
    app: AppControl,
    /// The chip booted from flash, so a reset of its CPUs boots it again.
    pub(crate) boots_again: bool,
    /// Taken by the scheduler after every slice. A step keeps the strongest of its steers.
    pub(crate) steer: Option<Steer>,
    /// The latest tick a peripheral saw. A later access is never earlier. A run split at a
    /// limit wakes a sleeping or spinning core there, and the steps it runs on from there stamp
    /// ticks that one run past the limit does not. Each such stamp is at or before the tick the
    /// cores reached, and every later access is at or after that tick, so it moves no access.
    latest: Tick,
    /// A CPU cycle after each core's last store that changed a pad, the soonest its next one lands.
    apart: [Tick; 2],
}

/// The step a core is in, as its bus sees it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub(crate) core: CoreId,
    /// The start of the step. The poll sets it, and so does a step that keeps its lines.
    pub(crate) start: Cycle,
    /// Whether the APP CPU has started. A clock switch then lands at `start`, or at the cycle
    /// the latest tick lies on when that is later.
    pub(crate) paired: bool,
    /// The cycle a store made an unstarted APP CPU runnable, as it stood when this step opened.
    /// The release store itself sees `None`. A later store sees the cycle.
    pub(crate) app_released: Option<Cycle>,
    /// Whether the other core is halted or parked, so a store outside SRAM and RTC memory wakes
    /// it unless [`Soc::quiet_store`] says otherwise.
    pub(crate) other_sleeps: bool,
    /// The other core's wake while it is parked, past every cycle otherwise.
    pub(crate) other_wakes: Cycle,
    /// The SRAM word offset the other core spins on while it is parked there. A store to it, or
    /// one that moves the code version, wakes that core.
    pub(crate) watched: Option<u32>,
}

impl Step {
    /// Whether `addr` falls in the SRAM word the other core spins on.
    fn watches(&self, addr: u32) -> bool {
        self.watched
            .is_some_and(|word| Soc::sram_word(addr) == Some(word))
    }
}

/// What one core sees of the SoC.
pub(crate) struct CoreBus<'a> {
    pub(crate) soc: &'a mut Soc,
    pub(crate) step: Step,
    /// `step.start` is set and [`Soc::stamp`] has not taken it yet.
    unstamped: bool,
}

impl<'a> CoreBus<'a> {
    pub(crate) fn new(soc: &'a mut Soc, step: Step) -> Self {
        CoreBus {
            soc,
            step,
            unstamped: false,
        }
    }
}

/// Why a store ended the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    /// It started an SPI2 or SPI3 transfer with a setting the model does not run.
    Setting(&'static str, Setting),
    /// It started an eFuse program command.
    EfuseProgram,
    /// It sent the flash a command the model refuses.
    FlashCommand(FlashRefusal),
    /// It took this pad of the flash for another use.
    FlashPin(u8),
    /// It reset a chip not booted from flash, from `esp_restart` when the cause is `None`.
    Restart(Option<ResetCause>),
    /// It reset the digital core, so the chip boots again with what the RTC keeps.
    CoreReset,
    /// Both CPUs were reset, so the chip boots again.
    Reboot,
    /// It set something the model does not run.
    Refused(Refused),
    /// It loaded from this address in a cache window, where the MMU maps no flash.
    UnmappedLoad(u32),
    /// It loaded from or stored to a PSRAM-mapped address past the end of the 8 MB PSRAM.
    PsramPastEnd { address: u32, write: bool },
    /// It picked a CPU clock the model does not run, the RC fast clock or a reserved setting.
    Clock,
}

/// `RTC_CNTL_OPTIONS0_REG`, and its bit that resets the whole chip.
pub(crate) const OPTIONS0: u32 = 0x0;
const SYS_RST: u32 = 1 << 31;
/// `RTC_CNTL_STORE6_REG`, where ESP-IDF records why it resets the chip. IDF v5.5.5,
/// `components/esp_system/port/soc/esp32s3/reset_reason.c`.
const STORE6: u32 = 0xc8;

/// An access whose effect on a pin, a clock or a reading is nil with Wi-Fi and Bluetooth off.
/// A read returns 0 and a store is dropped, and the run does not list it. Any other address
/// is still listed.
fn quiet(word: u32) -> bool {
    match word {
        // `rtc_sleep_pu` clears the baseband FFT and DC-estimator force-up. Wi-Fi is off, so neither runs.
        0x6001_d054 => true,
        // `rtc_sleep_pu` clears the RX rotator, Viterbi and demapper force-up. Wi-Fi is off, so none runs.
        0x6001_ccd4 => true,
        // `rtc_sleep_pu` clears the front-end IQ-estimator force-up. Wi-Fi is off, so it does not run.
        0x6000_6090 => true,
        // `rtc_sleep_pu` clears the TX interpolator force-up. Wi-Fi is off, so it does not run.
        0x6000_50f0 => true,
        // `call_start_cpu1` enables the APP CPU's debug trace. The trace moves no pin, clock or reading.
        0x600c_e0d8 | 0x600c_e0dc => true,
        _ => false,
    }
}

/// What a write does that the model does not run.
#[derive(Clone, Copy, Debug)]
enum Effect {
    /// The write ends the run when it leaves any of these bits set.
    Refuse(u32, Ending),
    /// The write ends the run when it gives this pad of the flash another IO_MUX function, or turns
    /// its input off, unless the flash runs on without that.
    FlashPad(u8),
    /// The write ends the run when it takes a PSRAM's CS off IO_MUX function 0.
    PsramCs,
    /// The write ends the run when it takes this pad of a PSRAM off IO_MUX function 4.
    PsramPad,
    /// Each write that changes these bits is listed as an unmodeled register, and then kept.
    Report(u32),
    /// A write to SYSTEM's gates is listed when it changes a bit the model keeps without
    /// running, and then kept.
    Gates,
}

/// The effect of a write to the register at `addr`, when it has one the model does not run.
fn effect(addr: u32) -> Option<Effect> {
    let (base, offset) = (addr & !(BLOCK - 1), addr & (BLOCK - 1));
    let interrupt = |peripheral| Ending::Refused(Refused::Interrupt(peripheral));
    let dma = |setting| Ending::Refused(Refused::Register("GDMA", setting));
    Some(match (base, offset) {
        (RTC_CNTL, 0x74) => Effect::Report(!(tsens::CLK_CONF_RUN | sleep::CLK_CONF_RUN)),
        (RTC_CNTL, _) if rtc_io::PINS.contains(&offset) => Effect::Report(!rtc_io::PIN_RUN),
        (RTC_CNTL, _) if rtc_io::WORDS.contains(&offset) => Effect::Report(!rtc_io::WORD_RUN),
        (RTC_CNTL, sar::INT_ENA) => Effect::Refuse(sar::INT_BITS, interrupt("SENS")),
        (RTC_CNTL, _)
            if offset == sar::SENS + sar::CLK_GATE || offset == sar::SENS + sar::RESET_CONF =>
        {
            Effect::Report(!(sar::SARADC_BIT | sar::TSENS_BIT | sar::IOMUX_CLK_EN))
        }
        (RTC_CNTL, _) if offset == sar::SENS + 0x40 => Effect::Report(sar::SLAVE_ADDRS),
        (SPI2, 0x34) => Effect::Refuse(!spi2::TRANS_DONE, interrupt("SPI2")),
        (SPI3, 0x34) => Effect::Refuse(!spi2::TRANS_DONE, interrupt("SPI3")),
        (USB_SERIAL_JTAG, 0x10) => Effect::Refuse(!usb::ENA_ALLOWED, interrupt("USB_SERIAL_JTAG")),
        (AES, aes::INT_ENA) => Effect::Refuse(!aes::INT_ENA_ALLOWED, interrupt("AES")),
        (SHA, sha::INT_ENA) => Effect::Refuse(!sha::INT_ENA_ALLOWED, interrupt("SHA")),
        (RSA, rsa::INT_ENA) => Effect::Refuse(!rsa::INT_ENA_ALLOWED, interrupt("RSA")),
        (LEDC, ledc::INT_ENA) => Effect::Refuse(!ledc::INT_ENA_ALLOWED, interrupt("LEDC")),
        (MCPWM0, mcpwm::INT_ENA) => Effect::Refuse(u32::MAX, interrupt("MCPWM0")),
        (MCPWM1, mcpwm::INT_ENA) => Effect::Refuse(u32::MAX, interrupt("MCPWM1")),
        (PCNT, pcnt::INT_ENA) => Effect::Refuse(!pcnt::INT_ENA_ALLOWED, interrupt("PCNT")),
        (RMT, 0x78) => Effect::Refuse(!(1 | 1 << 8 | 1 << 12), interrupt("RMT")),
        (uart::UART0, 0x0c) => Effect::Refuse(!uart::ENA_ALLOWED, interrupt("UART0")),
        (uart::UART1, 0x0c) => Effect::Refuse(!uart::ENA_ALLOWED, interrupt("UART1")),
        (uart::UART2, 0x0c) => Effect::Refuse(!uart::ENA_ALLOWED, interrupt("UART2")),
        (GDMA, _) if offset < 5 * 0xc0 => match offset % 0xc0 {
            0x10 => Effect::Refuse(!gdma::IN_INT_ENA_ALLOWED, interrupt("GDMA")),
            0x70 => Effect::Refuse(!gdma::OUT_INT_ENA_ALLOWED, interrupt("GDMA")),
            0x00 => Effect::Refuse(gdma::MEM_TRANS_EN, dma("memory_copy")),
            0x60 => Effect::Refuse(gdma::AUTO_WRBACK, dma("write_back")),
            0x20 => Effect::Refuse(gdma::INLINK_RESTART, dma("restart")),
            0x80 => Effect::Refuse(gdma::OUTLINK_RESTART, dma("restart")),
            _ => return None,
        },
        (SPI0, 0x0) => Effect::Refuse(spi1::STARTS, Ending::FlashCommand(FlashRefusal::Spi0)),
        (SPI0, 0x18..=0x20) => Effect::Report(u32::MAX),
        (SPI1, spi1::INT_ENA) => Effect::Refuse(u32::MAX, interrupt("SPI1")),
        (SPI1, spi1::WAITI_CTRL) => Effect::Refuse(
            spi1::WAITI_EN,
            Ending::Refused(Refused::Register("SPI1", "auto_wait_idle")),
        ),
        (SPI1, spi1::SUS_CMD) => Effect::Refuse(
            spi1::SUS_CMD_UNRUN,
            Ending::Refused(Refused::Register("SPI1", "suspend")),
        ),
        (SPI1, spi1::SUS_CTRL) => Effect::Refuse(
            spi1::FLASH_PES_EN,
            Ending::Refused(Refused::Register("SPI1", "auto_suspend")),
        ),
        (SYSTEM, _) if gates::OFFSETS.contains(&offset) => Effect::Gates,
        // GPIO26, a PSRAM's CS, and the flash's pads, GPIO27 to GPIO32, are SPI0's and SPI1's on
        // IO_MUX function 0. The GPIO output enables and the matrix reach a pad only on the GPIO
        // function, so a write of theirs takes none of these.
        (IO_MUX, 0x6c) => Effect::PsramCs,
        (IO_MUX, 0x70..=0x84) => Effect::FlashPad((27 + (offset - 0x70) / 4) as u8),
        // GPIO33 to GPIO37, `SPIIO4` to `SPIIO7` and `SPIDQS` on function 4 (ESP32-S3 TRM v1.8,
        // Table 6.12-1), which an octal PSRAM needs once ESP-IDF has started it.
        (IO_MUX, 0x88..=0x98) => Effect::PsramPad,
        (GPIO, 0x74..=0x134) => Effect::Report(gpio::PIN_UNRUN),
        (I2C0 | I2C1, 0x04) => Effect::Report(i2c::CTR_UNRUN),
        (I2C0 | I2C1, 0x10 | 0x78 | 0x7c | 0x84) => Effect::Report(u32::MAX),
        (I2C0 | I2C1, 0x18) => Effect::Report(i2c::FIFO_CONF_UNRUN),
        _ => return None,
    })
}

/// The watchdog deadline, the next LEDC and MCPWM events and the I2C controllers', whether each
/// I2C runs, and any active AES DMA deadline.
#[derive(Debug, PartialEq, Eq)]
struct Armed {
    deadline: Option<Expiry>,
    ledc: Option<Tick>,
    mcpwm: Option<Tick>,
    i2c_runs: [bool; 2],
    i2c: [Option<Tick>; 2],
    aes: Option<Tick>,
}

impl Soc {
    pub(crate) fn new(clock: CpuClock, netted: &[u8], watchdogs: Watchdogs) -> Soc {
        let mut soc = Soc {
            clock,
            sram: PagedRam::new(0, SRAM),
            rtc_fast: PagedRam::new(RTC_FAST.start, (RTC_FAST.end - RTC_FAST.start) as usize),
            rtc_slow: PagedRam::new(RTC_SLOW.start, (RTC_SLOW.end - RTC_SLOW.start) as usize),
            rom: None,
            flash: None,
            psram: None,
            wait_cycles: 0,
            code: Code::default(),
            events: Events::default(),
            plain: BTreeMap::new(),
            stall: (0, 0),
            gpio: Gpio::new(netted),
            systimer: Systimer::new(),
            watchdogs,
            sleep: RtcSleep::new(),
            rng: Rng::new(clock.source.apb()),
            usb: UsbSerialJtag::default(),
            spi: [Spi::new(0), Spi::new(1)],
            gdma: Gdma::new(),
            aes: Aes::new(),
            sha: Sha::new(),
            rsa: Rsa::new(),
            rsa_pd_ctrl: 1,
            ledc: Ledc::new(),
            mcpwm: Mcpwm::new(),
            pcnt: Pcnt::new(),
            i2c: [I2c::new(0), I2c::new(1)],
            i2c_armed: None,
            rmt: Rmt::new(),
            uart: Uarts::new(),
            edges: Vec::new(),
            duties: Vec::new(),
            gates: Gates::new(),
            analog: Analog::default(),
            efuse: Efuse::default(),
            sar: Sar::new(),
            tsens: Tsens::new(),
            radio: None,
            spi1: Spi1::default(),
            matrix: Matrix::default(),
            calibration: Default::default(),
            netted: netted.to_vec(),
            netted_mask: netted.iter().fold(0, |mask, &gpio| mask | 1 << gpio),
            unmodeled: BTreeMap::new(),
            changes: Arc::default(),
            pending: None,
            in_flight: [Vec::new(), Vec::new()],
            in_flight_psram: [Vec::new(), Vec::new()],
            sent_from: [None; 2],
            changed: None,
            sampled: None,
            rearmed: false,
            reclocked: false,
            first_touch: None,
            change_stop: false,
            unmapped_fetch: false,
            started: false,
            i2c_started: [None; 2],
            spi_streamed: [false; 2],
            spi_started: [None; 2],
            rmt_started: None,
            rmt_pending: false,
            uart_started: None,
            redrawn: None,
            draws: false,
            sleep_request: None,
            ending: None,
            app: AppControl::default(),
            boots_again: false,
            steer: None,
            latest: Tick(0),
            apart: [Tick(0); 2],
        };
        soc.plain.insert(RTC_CNTL + OPTIONS0, 0);
        soc.plain.insert(RTC_CNTL + sleep::SDIO_CONF, 0);
        soc.plain.insert(RTC_CNTL + sleep::PWC, 0);
        soc.plain.insert(RTC_CNTL + sleep::DIG_PWC, 0);
        soc.plain.insert(RTC_CNTL + app::SW_CPU_STALL, 0);
        for (offset, _) in rtc_io::HOLDS {
            soc.plain.insert(RTC_CNTL + offset, 0);
        }
        for port in 0..2 {
            soc.idle_spi(port);
            soc.idle_i2c(port);
        }
        soc.idle_ledc();
        for unit in 0..mcpwm::UNITS {
            soc.idle_mcpwm(unit);
        }
        soc.idle_rmt();
        for &signal in &uart::SIGNAL {
            soc.gpio.set_signal(signal, true);
        }
        soc
    }

    /// Signal 81 is low from reset, so a pad routed to it drives low before `IDLE_OUT_EN`.
    fn idle_rmt(&mut self) {
        self.gpio.set_signal(rmt::SIGNAL, false);
    }

    /// The pads the matrix routes to signal 81, netted or not.
    fn rmt_routes(&self) -> Vec<rmt::Route> {
        (0..PADS)
            .filter_map(|pad| {
                let (signal, inverted) = self.gpio.carries(pad)?;
                (signal == rmt::SIGNAL).then_some(rmt::Route {
                    pad: pad as u8,
                    netted: self.netted(pad as u8),
                    inverted,
                    whole: self.gpio.whole.pulses >> pad & 1 != 0,
                })
            })
            .collect()
    }

    /// Puts `port`'s I2C outputs at their idle level, released.
    fn idle_i2c(&mut self, port: usize) {
        let (scl, sda) = i2c::SIGNALS[port];
        self.gpio.set_signal(scl, true);
        self.gpio.set_signal(sda, true);
    }

    /// Runs every I2C event due at or before `through` across both ports in tick order, stopping
    /// once any port waits for a drive move at an earlier tick to land.
    pub(crate) fn settle_i2c(&mut self, through: Tick) {
        loop {
            let moved = self
                .i2c
                .iter()
                .filter_map(|bus| bus.moved().map(|(at, ..)| at))
                .min();
            let bound = moved.map_or(through, |at| through.min(at));
            let next = self
                .i2c
                .iter()
                .enumerate()
                .filter(|(_, bus)| bus.moved().is_none())
                .filter_map(|(port, bus)| bus.next_event().map(|at| (at, port)))
                .filter(|&(at, _)| at <= bound)
                .min();
            let Some((at, port)) = next else {
                break;
            };
            self.i2c[port].settle(at, &mut self.gpio);
        }
    }

    /// Puts each LEDC channel's signal at its power-on level, low.
    fn idle_ledc(&mut self) {
        for channel in 0..ledc::CHANNELS as u16 {
            self.gpio.set_signal(ledc::SIGNAL + channel, false);
        }
    }

    /// Puts MCPWM unit `unit`'s six outputs at their power-on level, low.
    fn idle_mcpwm(&mut self, unit: usize) {
        for output in 0..6 {
            self.gpio.set_signal(mcpwm::SIGNALS[unit] + output, false);
        }
    }

    /// Lets every LEDC update due at or before `through` take effect, each with a `Duty` record
    /// on every netted pad that carries its channel, and every LEDC and MCPWM edge then pass.
    pub(crate) fn settle_pwm(&mut self, through: Tick) {
        self.ledc.settle(through, self.clock.source.apb());
        for effect in self.ledc.take_done_through(through) {
            for (pad, channel, inverted) in self.ledc_pads() {
                if channel == effect.channel {
                    self.duties.push(duty(effect, pad, inverted));
                }
            }
        }
        self.mcpwm.settle(through);
        let ledc = self.ledc.take_edges_through(through).into_iter();
        let mut edges: Vec<Edge> = ledc
            .map(|edge| Edge {
                at: edge.at,
                signal: ledc::SIGNAL + u16::from(edge.channel),
                level: edge.level,
            })
            .chain(self.mcpwm.take_edges_through(through))
            .collect();
        edges.sort_by_key(|edge| edge.at);
        self.edges.extend(edges);
    }

    /// Whether a netted pad carries an LEDC channel, or an update has yet to take effect or an
    /// edge to drive its signal. A reset then would leave a pad's last `Duty` record stale, or
    /// let the edge drive its signal after the reset.
    fn ledc_runs(&self) -> bool {
        let signals = ledc::SIGNAL..ledc::SIGNAL + ledc::CHANNELS as u16;
        self.ledc.pending()
            || self.ledc.fading()
            || self.edges.iter().any(|edge| signals.contains(&edge.signal))
            || !self.ledc_pads().is_empty()
    }

    /// Whether a timer of MCPWM unit `unit` counts, or an edge of its outputs waits to drive
    /// its signal, which a reset would leave to land after it.
    fn mcpwm_runs(&self, unit: usize) -> bool {
        let signals = mcpwm::SIGNALS[unit]..mcpwm::SIGNALS[unit] + 6;
        self.mcpwm.counts_unit(unit)
            || self.mcpwm.has_output()
            || self.edges.iter().any(|edge| signals.contains(&edge.signal))
    }

    /// Each netted pad that drives an LEDC channel's signal from the matrix, lowest first, with
    /// that channel and whether `OUT_INV_SEL` inverts it.
    fn ledc_pads(&self) -> Vec<(u8, u8, bool)> {
        let channels = ledc::SIGNAL..ledc::SIGNAL + ledc::CHANNELS as u16;
        let mut left = self.netted_mask;
        iter::from_fn(move || {
            let pad = (left != 0).then(|| left.trailing_zeros() as u8)?;
            left &= left - 1;
            Some(pad)
        })
        .filter_map(|pad| {
            let (signal, inverted) = self.gpio.carries(usize::from(pad))?;
            let channel = channels
                .contains(&signal)
                .then(|| (signal - ledc::SIGNAL) as u8)?;
            Some((pad, channel, inverted))
        })
        .collect()
    }

    /// Puts `set` in the eFuse controller's read registers, where IDF reads its calibration.
    pub(crate) fn use_efuse(&mut self, set: EfuseSet) {
        self.efuse.set = set;
    }

    pub(crate) fn use_radio(&mut self, now: Tick) {
        let mut radio = Box::new(Radio::new(&wifi::S3));
        let ana_conf = self.plain.get(&(RTC_CNTL + wifi::ANA_CONF)).copied();
        radio.power(now, ana_conf.unwrap_or(0));
        let dig_pwc = self
            .plain
            .get(&(RTC_CNTL + wifi::DIG_PWC))
            .copied()
            .unwrap_or(0);
        let dig_iso = self
            .plain
            .get(&(RTC_CNTL + wifi::DIG_ISO))
            .copied()
            .unwrap_or(0);
        radio.set_domain(now, dig_pwc, dig_iso);
        self.radio = Some(radio);
    }

    /// Ends the GDMA streams from PSRAM whose SPI2 or SPI3 transfers ended by `now`, and
    /// returns the first that underflowed, as its port and its transfer's start and end.
    pub(crate) fn finish_spi_dma(&mut self, now: Tick) -> Option<(usize, Tick, Tick)> {
        self.psram.as_deref_mut()?.finish_streams(now)
    }

    /// Whether external PSRAM is attached.
    #[cfg(test)]
    pub(crate) fn has_psram(&self) -> bool {
        self.psram.is_some()
    }

    #[cfg(test)]
    pub(crate) fn psram(&self) -> Option<&Psram> {
        self.psram.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn psram_mut(&mut self) -> Option<&mut Psram> {
        self.psram.as_deref_mut()
    }

    pub(crate) fn use_psram(&mut self, kind: PsramKind) {
        let mut psram = Box::new(Psram::new(kind));
        let spi0 = self.spi0_psram_regs();
        let cpu_ticks = self.clock.source.cpu();
        if let Some(&ctrl) = self.plain.get(&(EXTMEM + psram::EXTMEM_DCACHE_CTRL)) {
            psram.set_dcache_ctrl(ctrl, spi0, cpu_ticks);
        } else {
            psram.recompute_timing(spi0, cpu_ticks);
        }
        if let Some(&ctrl) = self.plain.get(&(EXTMEM + icache::EXTMEM_ICACHE_CTRL)) {
            psram.set_icache_ctrl(ctrl, spi0, cpu_ticks);
        }
        self.psram = Some(psram);
    }

    /// Reads the SPI0 PSRAM configuration and timing registers from `self.plain`.
    fn spi0_psram_regs(&self) -> Spi0Regs {
        Self::spi0_regs_of(&self.plain)
    }

    fn spi0_regs_of(plain: &BTreeMap<u32, u32>) -> Spi0Regs {
        let reg = |off| plain.get(&(SPI0 + off)).copied().unwrap_or(0);
        Spi0Regs {
            cache_sctrl: reg(psram::SPI0_CACHE_SCTRL),
            sram_drd_cmd: reg(psram::SPI0_SRAM_DRD_CMD),
            sram_clk: reg(psram::SPI0_SRAM_CLK),
            smem_timing_cali: reg(psram::SPI0_SMEM_TIMING_CALI),
            smem_din_mode: reg(psram::SPI0_SMEM_DIN_MODE),
            smem_din_num: reg(psram::SPI0_SMEM_DIN_NUM),
            smem_ac: reg(psram::SPI0_SMEM_AC),
            core_clk_sel: reg(psram::SPI0_CORE_CLK_SEL),
        }
    }

    fn sync_psram_timing(&mut self) {
        if self.psram.is_none() {
            return;
        }
        let spi0 = self.spi0_psram_regs();
        let cpu_ticks = self.clock.source.cpu();
        if let Some(psram) = self.psram.as_mut() {
            psram.recompute_timing(spi0, cpu_ticks);
        }
    }

    fn sync_psram_dcache_ctrl(&mut self, ctrl: u32) {
        if self.psram.is_none() {
            return;
        }
        let spi0 = self.spi0_psram_regs();
        let cpu_ticks = self.clock.source.cpu();
        if let Some(psram) = self.psram.as_mut() {
            psram.set_dcache_ctrl(ctrl, spi0, cpu_ticks);
        }
    }

    fn sync_psram_icache_ctrl(&mut self, ctrl: u32) {
        let spi0 = self.spi0_psram_regs();
        let cpu_ticks = self.clock.source.cpu();
        if let Some(psram) = self.psram.as_mut() {
            psram.set_icache_ctrl(ctrl, spi0, cpu_ticks);
        }
    }

    fn sync_psram_icache(&mut self, sync_ctrl: u32) {
        let reg = |off| self.plain.get(&(EXTMEM + off)).copied().unwrap_or(0);
        let addr = reg(icache::EXTMEM_ICACHE_SYNC_ADDR);
        let size = reg(icache::EXTMEM_ICACHE_SYNC_SIZE);
        if let Some(psram) = self.psram.as_mut() {
            psram.sync_icache(sync_ctrl, addr, size);
        }
    }

    /// The word at instruction-bus address `addr`, a multiple of 4, through the instruction
    /// cache, asked for at CPU cycle `now`. A chip with PSRAM runs the cache from the first
    /// instruction-bus access to a PSRAM page on, for flash pages too. `None` when the cache does
    /// not run and `addr` reaches no PSRAM, or when `addr` reaches nothing, so the caller reads
    /// the flash as before.
    ///
    /// A miss on a PSRAM line fills it on SPI0's queue, and the access waits until its word
    /// arrives, as does an access to a line still filling. A miss on a flash line fills it at
    /// once, as a flash fetch costs none. A `fetch` of word `k` of its line also follows the
    /// fetch-ahead measured on the JC3636K718 board: it waits for word `k + 1`, which is word 0
    /// of the next line when `k` is the last word, and when word `k + 2` is word 0 of the next
    /// line it asks for that line [`Psram::fetch_ahead_delay`] after it holds word `k + 1`. A
    /// taken branch does not cancel the fill.
    fn ibus_word(&mut self, addr: u32, now: u64, fetch: bool) -> Result<Option<u32>, Exit> {
        let Some(psram) = self.psram.as_deref_mut() else {
            return Ok(None);
        };
        let phys = self.flash.as_ref().and_then(|flash| flash.psram_addr(addr));
        if !psram.icache_runs() {
            if phys.is_none() {
                return Ok(None);
            }
            psram.start_icache();
            // The cores kept their flash decodes untimed. A move makes them fetch those again,
            // through the cache.
            self.code.moved();
        }
        if !psram.icache_geometry_exists() {
            self.ending = Some(Ending::Refused(Refused::Register(
                "EXTMEM",
                "icache_geometry",
            )));
            return Err(Exit::Stop);
        }
        let line = psram.icache_line_bytes();
        let last = addr & (line - 1) == line - 4;
        // The word whose arrival the access waits for in this line.
        let needs = if fetch && !last { addr + 4 } else { addr };
        let (word, ready) = match psram.icache_hit(addr, needs) {
            Some(hit) => hit,
            None => match self.icache_miss(addr, phys, needs, now)? {
                Some(miss) => miss,
                None => return Ok(None),
            },
        };
        let mut at = now.max(ready);
        if fetch && addr & (line - 1) >= line - 8 {
            let next = (addr | (line - 1)).wrapping_add(1);
            if last {
                if let Some(ready) = self.icache_ask(next, at) {
                    at = at.max(ready);
                }
            } else {
                let delay = self.psram.as_deref().map_or(0, Psram::fetch_ahead_delay);
                self.icache_ask(next, at + delay);
            }
        }
        self.wait_cycles += at - now;
        Ok(Some(word))
    }

    /// Fills the line of `addr`, which the running instruction cache misses, asked for at CPU
    /// cycle `now`, and returns the word at `addr` and the cycle the word at `needs` reaches the
    /// core. `phys` is where the MMU maps `addr` in PSRAM. `None` when `addr` reaches nothing.
    fn icache_miss(
        &mut self,
        addr: u32,
        phys: Option<u32>,
        needs: u32,
        now: u64,
    ) -> Result<Option<(u32, u64)>, Exit> {
        let psram = self.psram.as_deref_mut().expect("psram enabled");
        let line = psram.icache_line_bytes();
        let start = addr & !(line - 1);
        let Some(phys) = phys else {
            let Some(flash) = self.flash.as_ref() else {
                return Ok(None);
            };
            if flash.word(addr).is_none() {
                return Ok(None);
            }
            let mut bytes = [0u8; 32];
            for (k, chunk) in bytes[..line as usize].chunks_mut(4).enumerate() {
                // A line lies in one page. Only a flash image cut inside a line leaves a word of
                // it out, and that word reads erased.
                let word = flash.word(start + 4 * k as u32).unwrap_or(u32::MAX);
                chunk.copy_from_slice(&word.to_le_bytes());
            }
            return Ok(Some((psram.icache_fill(addr, &bytes[..line as usize]), 0)));
        };
        if self.spi0_psram_regs().unsupported_mode() {
            self.ending = Some(Ending::Refused(Refused::Register("SPI0", "psram_mode")));
            return Err(Exit::Stop);
        }
        let psram = self.psram.as_deref_mut().expect("psram enabled");
        let first = phys & !(line - 1);
        if first as usize + line as usize > psram.size() {
            self.ending = Some(Ending::PsramPastEnd {
                address: addr,
                write: false,
            });
            return Err(Exit::Stop);
        }
        Ok(Some(psram.icache_fill_psram(addr, first, needs, now)))
    }

    /// The cycle word 0 of the instruction-bus line at `next` reaches the core, when the
    /// instruction fetch asks for it at CPU cycle `at`. A line the running cache does not hold
    /// fills from PSRAM on SPI0's queue. `None` when the line is not in PSRAM, as a flash line
    /// costs no time, or when the MMU maps it nowhere the fetch could read, which a later fetch
    /// from that line refuses.
    fn icache_ask(&mut self, next: u32, at: u64) -> Option<u64> {
        if !flash::IROM.contains(&next) {
            return None;
        }
        let psram = self.psram.as_deref()?;
        if let Some(ready) = psram.icache_ready(next) {
            return Some(ready);
        }
        let phys = self.flash.as_ref()?.psram_addr(next)?;
        if self.spi0_psram_regs().unsupported_mode() {
            return None;
        }
        let psram = self.psram.as_deref_mut()?;
        if phys as usize + psram.icache_line_bytes() as usize > psram.size() {
            return None;
        }
        Some(psram.icache_fill_psram(next, phys, next, at).1)
    }

    /// Whether a fetch at `addr` goes through the running instruction cache, so its time can
    /// differ from one fetch to the next.
    #[inline]
    fn fetch_timed(&self, addr: u32) -> bool {
        flash::IROM.contains(&addr) && self.psram.as_deref().is_some_and(Psram::icache_runs)
    }

    fn sync_psram_dcache(&mut self, raw_sync_ctrl: u32) {
        if self.psram.is_none() {
            return;
        }
        let vaddr = self
            .plain
            .get(&(EXTMEM + psram::EXTMEM_DCACHE_SYNC_ADDR))
            .copied()
            .unwrap_or(0);
        let size = self
            .plain
            .get(&(EXTMEM + psram::EXTMEM_DCACHE_SYNC_SIZE))
            .copied()
            .unwrap_or(0);
        let flash = self.flash.as_ref();
        if let Some(psram) = self.psram.as_mut() {
            psram.sync_dcache(raw_sync_ctrl, vaddr, size, flash);
        }
    }

    /// The Wi-Fi radio, on a chip built with it.
    pub(crate) fn radio(&self) -> Option<&Radio> {
        self.radio.as_deref()
    }

    pub(crate) fn radio_mut(&mut self) -> Option<&mut Radio> {
        self.radio.as_deref_mut()
    }

    /// Passes an air ACK to the radio, and recomputes SAR ADC2's pending PWDET preemption if a
    /// TXOP follow-up frame starts background PWDET during an in-progress ADC2 conversion.
    pub(crate) fn acked(
        &mut self,
        now: Tick,
        ack: orbe_model::air::Ack,
    ) -> Result<(), (Tick, &'static str)> {
        let Some(radio) = self.radio.as_deref_mut() else {
            return Ok(());
        };
        radio.acked(ack);
        let preempt = radio.pwdet_preempt_at(now);
        self.sar
            .sync_pwdet(now, preempt, self.clock.source.apb())
            .map_err(|setting| (now, setting))
    }

    /// The radio hears `frame`, which ended at `now`, and writes what it received into SRAM.
    /// It returns whether the MAC acknowledges it, or the setting it refused.
    pub(crate) fn hear(&mut self, now: Tick, frame: wifi::Heard<'_>) -> Result<bool, &'static str> {
        let Some(radio) = self.radio.as_deref_mut() else {
            return Ok(false);
        };
        let sram = &self.sram;
        let byte = |at| Self::sram_offset(at, false).map(|k| sram.read(k, Width::Byte) as u8);
        match radio.hear(now, frame, byte) {
            wifi::Received::Missed => Ok(false),
            wifi::Received::Refused(setting) => Err(setting),
            wifi::Received::Kept { writes, ack } => {
                for (at, bytes) in writes {
                    for (k, byte) in bytes.iter().enumerate() {
                        let offset = Self::sram_offset(at + k as u32, false).ok_or("rx_buffer")?;
                        self.sram.write(offset, Width::Byte, u32::from(*byte));
                        self.code.stored_sram(offset);
                    }
                }
                Ok(ack)
            }
        }
    }

    /// The pad of each ADC conversion that waits for its sample.
    pub(crate) fn sampling(&self) -> impl Iterator<Item = u8> {
        self.sar.sampling()
    }

    /// Gives each ADC conversion that waits for its sample the code at its pad's `volts`.
    pub(crate) fn sample(&mut self, volts: impl Fn(u8) -> f64) {
        self.sar.sample(volts);
    }

    /// The tick at which a scheduled fair-mode PWDET contention will refuse ADC2 if still armed.
    pub(crate) fn sar_fair_contention(&self) -> Option<Tick> {
        self.sar.fair_contention()
    }

    /// Gives a pending temperature-sensor conversion the scene's ambient temperature in degC.
    pub(crate) fn sample_temperature(&mut self, temp_c: f64) {
        self.tsens.sample(temp_c);
    }

    /// Commits any completed AES operation at `now`, writing DMA output buffers and IN descriptor
    /// writebacks into SRAM and latching the GDMA completion interrupts.
    pub(crate) fn settle_aes(&mut self, now: Tick) {
        let Some(done) = self.aes.settle(now) else {
            return;
        };
        let mut pos = 0;
        for &(buf_addr, len) in &done.receive.buffers {
            let offset = Self::sram_offset(buf_addr, false).expect("validated SRAM buffer");
            self.sram.write_bytes(offset, &done.output[pos..pos + len]);
            pos += len;
        }
        for &(desc_addr, new_head) in &done.receive.writebacks {
            let offset = Self::sram_offset(desc_addr, false).expect("validated SRAM descriptor");
            self.sram.write(offset, Width::Word, new_head);
        }
        self.code.moved();
        self.gdma.finish_receive(&done.receive);
        self.gdma.finish_send(done.out_channel);
    }

    /// Synchronizes RSA clock, reset and memory power-down state at `now`.
    fn sync_rsa_power(&mut self, now: Tick) {
        let active = self.gates.clocked(Block::Rsa)
            && !self.gates.held(Block::Rsa)
            && rsa::powered(self.rsa_pd_ctrl);
        self.rsa.sync_power(now, self.clock.source.apb(), active);
    }

    /// Updates PCNT's input synchronizers and glitch filters from the current GPIO matrix levels.
    pub(crate) fn note_pins(&mut self, at: Tick) {
        self.pcnt.note_pins(at, &self.gpio, self.clock.source.apb());
        for spi in &mut self.spi {
            spi.note_miso(at, &self.gpio);
        }
    }

    /// The next tick an SPI transfer or an RMT transmission that goes out by its edges may move
    /// its pads.
    pub(crate) fn next_edge(&self) -> Option<Tick> {
        let spi = self.spi.iter().filter_map(Spi::next_edge);
        spi.chain(self.rmt.next_edge()).min()
    }

    /// Takes the moves of those pads at `at`, which [`Self::next_edge`] gave: each signal that
    /// changes, with its level.
    pub(crate) fn take_edges(&mut self, at: Tick) -> Vec<(u16, bool)> {
        let mut moved = Vec::new();
        for spi in (self.spi.iter_mut()).filter(|spi| spi.next_edge() == Some(at)) {
            let before = spi.levels();
            spi.take_edge(at);
            let after = spi.levels().into_iter().zip(before);
            moved.extend(after.filter(|(now, was)| now != was).map(|(now, _)| now));
        }
        if self.rmt.next_edge() == Some(at) {
            let before = self.rmt.level();
            self.rmt.take_edges(at);
            let level = self.rmt.level();
            moved.extend((level != before).then_some((rmt::SIGNAL, level)));
        }
        moved
    }

    /// Adds the ROM and the flash, as a chip booted from flash has them.
    pub(crate) fn attach_rom(&mut self, rom: Fixed) {
        self.rom = Some(rom);
        self.code.moved();
    }

    /// Gives the chip `flash`, which fetches then read through its MMU.
    pub(crate) fn attach_flash(&mut self, flash: Flash) {
        self.flash = Some(flash);
        self.code.moved();
    }

    /// The JEDEC ID and the size of a flash a 24-bit address does not reach the end of.
    pub(crate) fn flash_past_24_bits(&self) -> Option<[u32; 2]> {
        let flash = self.flash.as_ref().filter(|f| f.passes_24_bits())?;
        Some([spi1::rom_device_id(flash), flash.len() as u32])
    }

    /// Takes the external flash out of this SoC, preserving any programmed or erased sectors
    /// across a `CHIP_PU` reset.
    pub(crate) fn take_flash(&mut self) -> Option<Flash> {
        self.flash.take()
    }

    /// Reads `len` bytes from flash offset `start`, on a chip that has flash.
    pub(crate) fn read_flash(&self, start: usize, len: usize) -> Option<Vec<u8>> {
        self.flash.as_ref()?.read(start, len)
    }

    /// Maps `size` bytes of flash from `offset` at bus address `vaddr`, as the bootloader maps
    /// an app's segment.
    pub(crate) fn map_flash(&mut self, vaddr: u32, offset: u32, size: u32) {
        let flash = self.flash.as_mut().expect("a chip with flash");
        flash.map(vaddr, offset, size);
        self.code.moved();
    }

    /// The word at `addr`, as a load at `cycle` reads it.
    #[cfg(test)]
    pub(crate) fn load_word(&mut self, cycle: Cycle, addr: u32) -> Result<u32, Exit> {
        self.load(cycle, addr, Width::Word)
    }

    /// The PRO CPU's bus for one access outside a run, as a test makes it.
    #[cfg(test)]
    pub(crate) fn bus(&mut self) -> CoreBus<'_> {
        self.forget_events();
        CoreBus::new(
            self,
            Step {
                core: CoreId::Pro,
                start: Cycle(0),
                paired: false,
                app_released: None,
                other_sleeps: false,
                other_wakes: Cycle(u64::MAX),
                watched: None,
            },
        )
    }

    /// Takes what `other`, the same run split at other limits, may hold otherwise and no later
    /// output reads: the code's id, and the latest tick a peripheral saw while both are at or
    /// before `reached`, the tick the cores reached.
    pub(crate) fn take_bookkeeping(&mut self, other: &Soc, reached: Tick) {
        self.code.take_id(&other.code);
        if self.latest <= reached && other.latest <= reached {
            self.latest = other.latest;
        }
    }

    /// The tick of core cycle `cycle` for a peripheral, never before the latest one given.
    fn stamp(&mut self, cycle: Cycle) -> Tick {
        let tick = self.clock.tick(cycle).max(self.latest);
        self.latest = tick;
        tick
    }

    /// Gives no later access a tick before `closed`.
    pub(crate) fn stamp_from(&mut self, closed: Tick) {
        self.latest = self.latest.max(closed);
    }

    /// `RTC_CNTL_OPTIONS0_REG` and `RTC_CNTL_SW_CPU_STALL_REG`, which hold both cores' RTC
    /// stall fields.
    fn stall_words(&self) -> (u32, u32) {
        #[cfg(debug_assertions)]
        {
            let word = |offset| self.plain.get(&(RTC_CNTL + offset)).copied().unwrap_or(0);
            assert_eq!(self.stall, (word(OPTIONS0), word(app::SW_CPU_STALL)));
        }
        self.stall
    }

    /// Keeps `stall` equal to the plain word at `addr` the caller just wrote with `value`.
    fn wrote_plain(&mut self, now: Tick, addr: u32, value: u32) {
        if addr == RTC_CNTL + wifi::ANA_CONF
            && let Some(radio) = self.radio.as_mut()
        {
            if let Some(setting) = radio.power(now, value) {
                self.ending = Some(Ending::Refused(Refused::Register("RADIO", setting)));
            } else {
                let preempt = radio.pwdet_preempt_at(now);
                if let Err(setting) = self.sar.sync_pwdet(now, preempt, self.clock.source.apb()) {
                    self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
                }
            }
        }
        if (addr == RTC_CNTL + wifi::DIG_PWC || addr == RTC_CNTL + wifi::DIG_ISO)
            && let Some(radio) = self.radio.as_mut()
        {
            let dig_pwc = self
                .plain
                .get(&(RTC_CNTL + wifi::DIG_PWC))
                .copied()
                .unwrap_or(0);
            let dig_iso = self
                .plain
                .get(&(RTC_CNTL + wifi::DIG_ISO))
                .copied()
                .unwrap_or(0);
            radio.set_domain(now, dig_pwc, dig_iso);
            let preempt = radio.pwdet_preempt_at(now);
            if let Err(setting) = self.sar.sync_pwdet(now, preempt, self.clock.source.apb()) {
                self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
            }
        }
        if rtc_io::HOLDS.iter().any(|&(at, _)| addr == RTC_CNTL + at) {
            let holds = rtc_io::HOLDS.map(|(at, _)| self.word_kept(RTC_CNTL + at));
            self.gpio.take_holds(now, holds);
        }
        if addr == RTC_CNTL + OPTIONS0 {
            self.stall.0 = value;
        } else if addr == RTC_CNTL + app::SW_CPU_STALL {
            self.stall.1 = value;
        } else if self.psram.is_some() {
            if addr == EXTMEM + psram::EXTMEM_DCACHE_CTRL {
                self.sync_psram_dcache_ctrl(value);
            } else if addr == EXTMEM + icache::EXTMEM_ICACHE_CTRL {
                self.sync_psram_icache_ctrl(value);
            } else if matches!(
                addr,
                a if (SPI0..SPI0 + BLOCK).contains(&a)
                    && matches!(
                        a - SPI0,
                        psram::SPI0_CACHE_SCTRL
                            | psram::SPI0_SRAM_CMD
                            | psram::SPI0_SRAM_DRD_CMD
                            | psram::SPI0_SRAM_CLK
                            | psram::SPI0_SMEM_TIMING_CALI
                            | psram::SPI0_SMEM_DIN_MODE
                            | psram::SPI0_SMEM_DIN_NUM
                            | psram::SPI0_SMEM_AC
                            | psram::SPI0_CORE_CLK_SEL
                    )
            ) {
                self.sync_psram_timing();
            } else if matches!(
                addr,
                a if (SYSCON + 0x58..=SYSCON + 0x64).contains(&a)
            ) && value & psram::SYSCON_ECC_ENABLE != 0
            {
                self.ending = Some(Ending::Refused(Refused::Register("SYSCON", "psram_ecc")));
            }
        }
    }

    /// What holds the APP CPU now.
    fn hold(&self) -> Hold {
        let (options0, sw_cpu_stall) = self.stall_words();
        Hold::new(self.app.control, options0, sw_cpu_stall)
    }

    /// Whether the APP CPU may run.
    pub(crate) fn app_runs(&self) -> bool {
        self.hold().runs()
    }

    /// Whether the RTC stall of `core` is on.
    pub(crate) fn stalled(&self, core: CoreId) -> bool {
        let (options0, sw_cpu_stall) = self.stall_words();
        match core {
            CoreId::Pro => app::pro_stalled(options0, sw_cpu_stall),
            CoreId::App => app::app_stalled(options0, sw_cpu_stall),
        }
    }

    /// Whether a CPU is stalled through RTC_CNTL on a chip that boots again after its program
    /// resets it. ESP-IDF stalls the CPU it does not run on so, on its way to a restart.
    fn restarting(&self) -> bool {
        self.boots_again && (self.stalled(CoreId::Pro) || self.stalled(CoreId::App))
    }

    /// Why the program resets the chip, as `RTC_CNTL_STORE6_REG` holds it, which is `None` from
    /// `esp_restart`.
    pub(crate) fn reset_cause(&self) -> Option<ResetCause> {
        recorded_cause(self.plain.get(&(RTC_CNTL + STORE6)).copied())
    }

    /// Keeps `steer` unless the step already has a stronger one.
    fn steer(&mut self, steer: Steer) {
        if self.steer.is_none_or(|kept| kept.rank() < steer.rank()) {
            self.steer = Some(steer);
        }
    }

    /// The byte at `addr` in the GDMA's SRAM window, with its SRAM offset added to `read`.
    fn dma_byte(sram: &PagedRam, read: &mut Vec<Range<u32>>, addr: u32) -> u8 {
        let offset = Self::sram_offset(addr, false).expect("in the DMA window");
        match read.last_mut() {
            Some(last) if last.end == offset => last.end += 1,
            _ => read.push(offset..offset + 1),
        }
        sram.read(offset, Width::Byte) as u8
    }

    /// The `bytes` bytes GDMA's channel started on `peripheral` sends, with what it read added
    /// to `read`. While GDMA's clock is off no channel feeds it.
    fn feed(
        gdma: &mut Gdma,
        sram: &PagedRam,
        gates: &Gates,
        external: &External<'_>,
        peripheral: u32,
        bytes: Option<usize>,
        read: &mut Read,
    ) -> Result<Vec<u8>, Setting> {
        if !gates.clocked(Block::Gdma) {
            return Err(Setting::DmaLink);
        }
        let edma = external.edma(peripheral);
        let Read {
            sram: offsets,
            psram: ranges,
            segments,
            channel,
        } = read;
        *channel = gdma.feeding(peripheral);
        gdma.send(
            peripheral,
            bytes,
            |addr| Self::dma_byte(sram, offsets, addr),
            |addr, len, data| external.read(edma, addr, len, data, ranges, segments),
        )
    }

    /// What GDMA reads external RAM through, from these parts of the chip.
    fn external_of<'a>(
        flash: Option<&'a Flash>,
        psram: Option<&'a Psram>,
        plain: &BTreeMap<u32, u32>,
        spi1: &Spi1,
        now: Tick,
    ) -> External<'a> {
        let sensitive = |offset, reset| plain.get(&(SENSITIVE + offset)).copied().unwrap_or(reset);
        External {
            flash,
            psram,
            runs: !Self::spi0_regs_of(plain).unsupported_mode()
                && !(spi1.has_busy() && spi1.is_busy(now)),
            boundaries: gdma::EDMA_BOUNDARIES.map(|(offset, reset)| sensitive(offset, reset)),
            attrs: [gdma::SPI2, gdma::SPI3, sha::PERIPHERAL].map(|peripheral| {
                let offset = gdma::edma_attr(peripheral).expect("a peripheral GDMA feeds");
                (peripheral, sensitive(offset, gdma::EDMA_ATTR_RESET))
            }),
        }
    }

    /// Ends the run when a write into PSRAM, by the data cache or SPI1, reached a byte of a
    /// buffer that a running SPI2 or SPI3 transfer sends from through GDMA, as a store into one
    /// in SRAM does. On the board GDMA reads the buffer as the transfer runs, so what it sends
    /// would hang on when the write lands. Returns whether it ended the run.
    fn psram_written(&mut self, now: Tick) -> bool {
        let Some(hits) = self.psram.as_deref_mut().and_then(Psram::take_hits) else {
            return false;
        };
        let mut hit = false;
        for port in 0..2 {
            if !self.spi[port].busy(now) {
                self.in_flight_psram[port].clear();
            } else if self.in_flight_psram[port].iter().any(|range| {
                hits.iter()
                    .any(|h| h.start < range.end && range.start < h.end)
            }) {
                hit = true;
            }
        }
        let watch = self.in_flight_psram.concat();
        self.psram.as_deref_mut().expect("psram").watch(watch);
        if hit {
            self.ending = Some(Ending::Refused(Refused::Register("GDMA", "buffer_write")));
        }
        hit
    }

    /// Starts the GDMA stream that feeds the transfer SPI2 or SPI3 (`port`) just started from the
    /// PSRAM `read` lists.
    fn stream_psram(&mut self, port: usize, read: &mut Read) {
        let wire = self.spi[port].wire().expect("just started");
        let (start, end, total) = (wire.start, wire.end, wire.bytes);
        let channel = read.channel.expect("a started OUT channel");
        let (linked, block) = self.gdma.link(channel);
        let clock = self.clock;
        let plan = psram::StreamPlan {
            port,
            start,
            end,
            end_cycle: clock.cycle_after(end).0,
            segments: std::mem::take(&mut read.segments),
            total,
            block,
            linked: clock.cycle_after(linked).0,
            data: clock.cycle_after(wire.data).0,
            ticks_per_byte: wire.ticks_per_byte,
            cpu_ticks: clock.source.cpu(),
        };
        if let Some(psram) = self.psram.as_deref_mut() {
            psram.stream(plan);
            self.spi_streamed[port] = true;
        }
    }

    /// Hands each SPI2 or SPI3 transfer that `write_kept` just streamed to `core`, whose store
    /// started it.
    fn claim_spi_streamed(&mut self, core: CoreId) {
        for port in 0..2 {
            if std::mem::take(&mut self.spi_streamed[port]) {
                self.spi_started[port] = Some(core);
            }
        }
    }

    /// Whether a `width` store at SRAM offset `offset` reaches a descriptor or a buffer that a
    /// running SPI2 or SPI3 transfer sends from.
    fn in_flight(&mut self, now: Tick, offset: u32, width: Width) -> bool {
        let end = offset + width.bytes();
        let mut hit = false;
        for port in 0..2 {
            if !self.spi[port].busy(now) {
                self.in_flight[port].clear();
            } else if self.in_flight[port]
                .iter()
                .any(|range| offset < range.end && range.start < end)
            {
                hit = true;
            }
        }
        hit
    }

    /// SRAM, RTC memory, the ROMs and the flash windows do not move an interrupt line. A store
    /// there can still change an instruction, which the fetch compares byte for byte.
    pub(crate) fn access_moves_lines(addr: u32) -> bool {
        if Self::sram_offset(addr, false).is_some() {
            return false;
        }
        if RTC_FAST.contains(&addr) || RTC_SLOW.contains(&addr) {
            return false;
        }
        if rom::ROM.contains(&addr) || rom::DROM.contains(&addr) {
            return false;
        }
        if flash::IROM.contains(&addr) || flash::DROM.contains(&addr) {
            return false;
        }
        true
    }

    /// A load of a UART's `STATUS` or of USB Serial/JTAG's `EP1_CONF` settles its peripheral
    /// to the load's tick, as a poll does, and changes nothing else, so it moves no line. A
    /// firmware that prints reads one of them before each byte it sends. A load of any SYSTIMER
    /// register only fires the alarms due by its tick, and none is due before the next event
    /// the last poll found, so it moves no line either. `esp_timer_get_time`, under Arduino's
    /// `millis()` and `micros()`, reads `UNIT0_OP` and the value registers on every call. A load
    /// of a SHA or SPI1 register reads what the block keeps and changes nothing. PBKDF2 reads
    /// `SHA_H_MEM` after each block, and the flash driver polls SPI1 through each write. A load of
    /// the random number register shifts only its own generator, and one of SENS reads what the
    /// ADC and the temperature sensor hold. `random()` waits on the first and `analogRead` on a
    /// done bit in the second.
    pub(crate) fn load_moves_lines(addr: u32) -> bool {
        let word = addr & !3;
        let base = word & !(BLOCK - 1);
        let status = uart::BASES.iter().any(|&base| word == base + uart::STATUS);
        !status
            && word != USB_SERIAL_JTAG + usb::EP1_CONF
            && word != rng::WDEV_RND_REG
            && !(base == RTC_CNTL && word >= RTC_CNTL + sar::SENS)
            && !matches!(base, SYSTIMER | SHA | SPI1)
            && Self::access_moves_lines(addr)
    }

    /// A store to a SYSTIMER unit's `OP` word latches the count into its value registers and
    /// sets `VALUE_VALID`. It moves no line, no alarm and no event of the other core, so it
    /// neither ends a straight run nor wakes a sleeping core. So does a store to a SHA register
    /// that starts no DMA hash and leaves its interrupt alone: a block hash runs at its store and
    /// raises nothing. So does a store to an SPI1 register other than `INT_ENA`: SPI1 raises no
    /// line, a flash command it starts has no event, and a store that sets `INT_ENA` ends the
    /// run. While LEDC or MCPWM has output waiting, each of these stores rearms the run, so then
    /// none is quiet.
    pub(crate) fn quiet_store(&self, addr: u32) -> bool {
        let word = addr & !3;
        let (base, offset) = (word & !(BLOCK - 1), word & (BLOCK - 1));
        let quiet = match base {
            SYSTIMER => offset == 0x04 || offset == 0x08,
            SHA => sha::quiet(offset),
            SPI1 => offset != spi1::INT_ENA,
            _ => false,
        };
        quiet && !self.ledc.has_output() && !self.mcpwm.has_output()
    }

    pub(crate) fn sram_offset(addr: u32, fetch: bool) -> Option<u32> {
        RAM.iter()
            .filter(|w| w.code || !fetch)
            .find(|w| (w.start..w.end).contains(&addr))
            .map(|w| addr - w.start + w.offset)
    }

    /// The SRAM word offset `addr` falls in, if `addr` lies in either SRAM window.
    pub(crate) fn sram_word(addr: u32) -> Option<u32> {
        Self::sram_offset(addr, false).map(|offset| offset & !3)
    }

    /// Writes `bytes` from `addr` into SRAM or RTC memory, as a loader does. Every byte lies in
    /// one of them.
    pub(crate) fn poke(&mut self, addr: u32, bytes: &[u8]) {
        self.code.moved();
        if let Some(offset) = Self::sram_offset(addr, false) {
            self.sram.write_bytes(offset, bytes);
        } else if RTC_FAST.contains(&addr) {
            self.rtc_fast.write_bytes(addr, bytes);
        } else if RTC_SLOW.contains(&addr) {
            self.rtc_slow.write_bytes(addr, bytes);
        } else if MMU_TABLE.contains(&addr) {
            for (k, word) in bytes.chunks(4).enumerate() {
                let word = u32::from_le_bytes(word.try_into().expect("whole words"));
                let flash = self.flash.as_mut().expect("a chip with flash");
                flash.write_mmu(addr - MMU_TABLE.start + 4 * k as u32, word);
            }
        } else {
            panic!("{} bytes at {addr:#x} lie in no RAM", bytes.len());
        }
    }

    /// Keeps the clock registers of a chip no captured state gives, at the undivided crystal the
    /// clock starts on: `SYSTEM_SOC_CLK_SEL` and `SYSTEM_PRE_DIV_CNT` 0, and
    /// `SYSTEM_CPU_PER_CONF_REG` at its reset value: the 480 MHz PLL, `SYSTEM_CPUPERIOD_SEL` 0 and
    /// `SYSTEM_CPU_WAIT_MODE_FORCE_ON`.
    pub(crate) fn keep_crystal_clock(&mut self) {
        debug_assert_eq!(self.clock.source, Source::Xtal(1));
        self.plain.insert(SYSTEM + SYSCLK_CONF, 0);
        self.plain.insert(SYSTEM + CPU_PER_CONF, 0xc);
    }

    /// The plain word at `addr`, or 0 for a register that is none.
    pub(crate) fn word_kept(&self, addr: u32) -> u32 {
        self.plain.get(&addr).copied().unwrap_or(0)
    }

    /// `word` for the register at `addr` with the bits that hold pads or set up a sleep as they are.
    pub(crate) fn holding(&self, addr: u32, word: u32) -> u32 {
        let kept = rtc_io::HOLDS.iter().chain(&sleep::SETUP);
        let kept = kept.filter(|(at, _)| addr == RTC_CNTL + at);
        let bits = kept.fold(0, |all, (_, bits)| all | bits);
        word & !bits | self.word_kept(addr) & bits
    }

    /// The clock gate word at `addr` in SYSTEM.
    pub(crate) fn clock_gates(&self, addr: u32) -> u32 {
        self.gates.read(addr - SYSTEM)
    }

    /// What a reset of both CPUs at `at`, and the boot ROM after it, put back to power-on before
    /// the captured state goes over the chip: the flash's MMU and SPI1, the interrupt matrix, the
    /// timer groups, the system timer, UART0, PSRAM's caches and the radio. IDF v5.5.5's
    /// `esp_system_reset_modules_on_exit` resets those peripherals before it resets the CPUs, and
    /// its "Software Reset" text says the others keep running. The CPU clock switches there to the
    /// one `sysclk_conf` and `cpu_per_conf` select. Gives the tick of the switch.
    pub(crate) fn restart(&mut self, at: Cycle, [sysclk_conf, cpu_per_conf]: [u32; 2]) -> Tick {
        let now = self.stamp(at);
        self.plain.insert(SYSTEM + SYSCLK_CONF, sysclk_conf);
        self.plain.insert(SYSTEM + CPU_PER_CONF, cpu_per_conf);
        self.switch_clock(at, now);
        let flash = self.flash.as_mut().expect("a chip booted from flash");
        flash.reset_mmu();
        self.spi1 = Spi1::default();
        self.matrix = Matrix::default();
        self.calibration = Default::default();
        self.systimer.set_reset(now, true);
        self.systimer.set_reset(now, false);
        self.watchdogs.apply_gates(now, [true; 2], [true; 2]);
        self.watchdogs.apply_gates(now, [true; 2], [false; 2]);
        self.rmt.feed(now, false);
        self.uart.log_ended(now);
        self.uart.restart(0);
        self.gpio.set_signal(uart::SIGNAL[0], true);
        if let Some(psram) = &mut self.psram {
            psram.restart();
        }
        self.code.moved();
        self.events.forget();
        now
    }

    /// Finishes [`Soc::restart`] at `now`, over the captured registers.
    pub(crate) fn restarted(&mut self, now: Tick) {
        if self.radio.is_some() {
            self.use_radio(now);
        }
        self.sync_psram_timing();
        self.reclocked = false;
    }

    /// [`Soc::restore_at`] at power-on.
    pub(crate) fn restore(&mut self, addr: u32, value: u32) {
        self.restore_at(Tick(0), addr, value);
    }

    /// Keeps the register at `addr` with `value` at `now`, as the boot left it: in the model that
    /// owns it, or as a plain word.
    pub(crate) fn restore_at(&mut self, now: Tick, addr: u32, value: u32) {
        let (base, offset) = (addr & !(BLOCK - 1), addr & (BLOCK - 1));
        match base {
            TIMG0 | TIMG1
                if offset <= 0x44
                    || (0x48..=0x64).contains(&offset)
                    || (0x70..=0x7c).contains(&offset) =>
            {
                let group = usize::from(base == TIMG1);
                self.watchdogs
                    .restore(now, Register::Timg(group, offset), value);
            }
            RTC_CNTL if (0x98..=0xb8).contains(&offset) => {
                self.watchdogs.restore(now, Register::Rtc(offset), value);
            }
            RTC_CNTL if self.sleep.restore(offset, value) => {}
            SYSTIMER => self.systimer.restore(now, offset, value),
            TIMG0 | TIMG1 if calibration::OFFSETS.contains(&offset) => {
                self.calibration[usize::from(base == TIMG1)].write(offset, value);
            }
            SPI1 => {
                self.spi1
                    .write_with_psram(now, offset, value, None, None, Spi0Regs::default())
                    .expect("a register, not a command");
            }
            INTERRUPT_CORE0 if self.matrix.write(offset, value) => {}
            SYSTEM if matrix::FROM_CPU.contains(&offset) => {
                self.matrix.write_from_cpu(offset, value);
            }
            SYSTEM if offset == app::CONTROL_0 => self.app.control = value,
            SYSTEM if offset == app::CONTROL_1 => self.app.boot = value,
            SYSTEM if offset == rsa::PD_CTRL => {
                self.rsa_pd_ctrl = value & 0x7;
                self.sync_rsa_power(now);
            }
            SYSTEM if gates::OFFSETS.contains(&offset) => {
                self.gates.write(offset, value).for_each(drop);
                self.sync_timg(now);
                self.sync_uart_gates(now);
                self.sync_pcnt_gates(now);
                self.sync_rsa_power(now);
            }
            _ => {
                self.plain.insert(addr, value);
                self.wrote_plain(now, addr, value);
            }
        }
    }

    /// The SRAM offset a `width` load or store at `addr` reaches, if any. The core checks the
    /// instruction bus first, and the bus agrees.
    fn data_offset(addr: u32, width: Width) -> Result<Option<u32>, Exit> {
        Self::instruction_bus(addr, width)?;
        Ok(Self::sram_offset(addr, false))
    }

    /// Instruction RAM and the mask ROM, where only an aligned word load or store goes. The S3
    /// board's `s3-unaligned.txt` faults `iram l32 +=01` with cause 9 at `40378dc1`, `iram l16u
    /// +=00` and `iram l8 +=01` with cause 3, and `irom l32 +=01` with cause 9 at `40000401`.
    /// The windows around those two addresses come from the memory map. `dram l32 +=01` and
    /// `drom l32 +=01` complete, so data RAM and data ROM are not in them. Cached instruction ROM
    /// and RTC instruction RAM are not classified.
    pub(crate) fn on_instruction_bus(addr: u32) -> bool {
        matches!(addr, 0x4037_0000..0x403e_0000 | 0x4000_0000..0x4006_0000)
    }

    /// Through instruction RAM and the ROM only an aligned word goes.
    fn instruction_bus(addr: u32, width: Width) -> Result<(), Exit> {
        if Self::on_instruction_bus(addr) {
            if !addr.is_multiple_of(width.bytes()) {
                return Err(Exit::Fault(Cause::LoadStoreAlignment));
            }
            if width != Width::Word {
                return Err(Exit::Fault(Cause::LoadStoreError));
            }
        }
        Ok(())
    }

    /// The ROM's word at `addr`, a multiple of 4 in either ROM window.
    fn rom_word(&self, addr: u32) -> Option<u32> {
        let rom = self.rom.as_ref()?;
        let at = if rom::ROM.contains(&addr) {
            addr - rom::ROM.start
        } else if rom::DROM.contains(&addr) {
            addr - rom::DROM.start + rom::DROM_AT - rom::ROM.start
        } else {
            return None;
        } as usize;
        let b = &rom[at..at + 4];
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// The word at `addr`, a multiple of 4, in a memory that is not SRAM.
    fn memory_word(&self, addr: u32) -> Option<u32> {
        if RTC_FAST.contains(&addr) {
            return Some(self.rtc_fast.read(addr, Width::Word));
        }
        if RTC_SLOW.contains(&addr) {
            return Some(self.rtc_slow.read(addr, Width::Word));
        }
        if let Some(word) = self.rom_word(addr) {
            return Some(word);
        }
        if flash::IROM.contains(&addr) || flash::DROM.contains(&addr) {
            return self.flash.as_ref()?.word(addr);
        }
        None
    }

    /// Whether the RNG's clock bit is set. A kept word gates the read. A chip that has not kept
    /// the register, a bare-metal one, uses the reset value, whose bit is set.
    fn rng_clock_on(&self) -> bool {
        let gate = self
            .plain
            .get(&rng::WIFI_CLK_EN_REG)
            .copied()
            .unwrap_or(rng::WIFI_CLK_EN_RESET);
        gate & rng::RNG_EN != 0
    }

    /// The kept register's word at `addr`, a multiple of 4 in the peripherals, at `now`.
    fn read_kept(&mut self, now: Tick, addr: u32) -> Option<u32> {
        if addr == rng::WDEV_RND_REG {
            // A load refuses the register while its clock bit is clear, before it gets here. The
            // shifter still counts every APB cycle, so turning the bit back on matches a chip
            // that left it set.
            return Some(self.rng.read(now));
        }
        if let Some(word) = self.radio.as_mut().and_then(|radio| radio.read(now, addr)) {
            return Some(word);
        }
        let (base, offset) = (addr & !(BLOCK - 1), addr & (BLOCK - 1));
        let value = match base {
            GPIO => self.gpio.read(offset),
            IO_MUX => self.gpio.read_io_mux(offset),
            RTC_CNTL if offset == sar::SENS + tsens::CTRL || offset == sar::SENS + tsens::CTRL2 => {
                self.tsens.read(offset - sar::SENS)
            }
            RTC_CNTL if offset >= sar::SENS => self.sar.read(now, offset - sar::SENS),
            RTC_CNTL if rtc_io::BLOCK.contains(&offset) => self.gpio.read_rtc(offset),
            RTC_CNTL => self
                .watchdogs
                .read_rtc(offset)
                .or_else(|| self.sleep.read(offset)),
            APB_SARADC if offset == sar::ARB_CTRL => Some(self.sar.arb_ctrl()),
            TIMG0 | TIMG1 if calibration::OFFSETS.contains(&offset) => {
                self.calibration[usize::from(base == TIMG1)].read(offset)
            }
            TIMG0 => self.watchdogs.read_timg(now, 0, offset),
            TIMG1 => self.watchdogs.read_timg(now, 1, offset),
            SYSTIMER => self.systimer.read(now, offset),
            USB_SERIAL_JTAG => self.usb.read(now, offset),
            base if spi2::index(base).is_some() => {
                let port = spi2::index(base).expect("an spi host");
                self.spi[port].read(now, offset)
            }
            GDMA => {
                self.settle_aes(now);
                if let Some(channel) = Gdma::fifo_status_of(offset) {
                    let from = Some(channel);
                    if (0..2).any(|port| self.sent_from[port] == from && self.spi[port].busy(now)) {
                        return None;
                    }
                    let (linked, block) = self.gdma.link(channel);
                    let [linked, now] = [linked, now].map(|at| self.clock.cycle_after(at).0);
                    let landed = self.psram.as_deref();
                    let landed = landed.map_or(0, |psram| psram.landed(linked, block, now));
                    let byte = |addr| Self::dma_byte(&self.sram, &mut Vec::new(), addr);
                    return Some(self.gdma.fifo_status(channel, landed, byte));
                }
                self.gdma.read(offset)
            }
            SHA => {
                self.sha.settle(now);
                self.sha.read(now, offset)
            }
            AES => {
                self.settle_aes(now);
                self.aes.read(offset)
            }
            RSA => self.rsa.read(now, offset),
            LEDC => self.ledc.read(now, offset, self.clock.source.apb()),
            MCPWM0 => self.mcpwm.read(0, now, offset),
            MCPWM1 => self.mcpwm.read(1, now, offset),
            PCNT => self.pcnt.read(now, offset),
            RMT => self.rmt.read(now, offset),
            base if i2c::index(base).is_some() => {
                let port = i2c::index(base).expect("an i2c port");
                self.i2c[port].read(now, offset, &mut self.gpio)
            }
            base if uart::Uarts::index(base).is_some() => {
                let index = uart::Uarts::index(base).expect("a uart");
                let apb = self.clock.source.apb();
                self.uart.read(index, now, offset, &self.gpio, apb)
            }
            SYSTEM if gates::OFFSETS.contains(&offset) => Some(self.gates.read(offset)),
            SYSTEM if offset == rsa::PD_CTRL => Some(self.rsa_pd_ctrl),
            ANALOG => self.analog.read(offset),
            EFUSE => self.efuse.read(offset),
            SPI1 => self.spi1.read(offset),
            SYSTEM if matrix::FROM_CPU.contains(&offset) => Some(self.matrix.read_from_cpu(offset)),
            SYSTEM if offset == app::CONTROL_0 => Some(self.app.control),
            SYSTEM if offset == app::CONTROL_1 => Some(self.app.boot),
            INTERRUPT_CORE0 => {
                let sources = self.sources(now);
                self.matrix.read(offset, sources)
            }
            _ if MMU_TABLE.contains(&addr) => self.flash.as_ref()?.read_mmu(addr - MMU_TABLE.start),
            _ => None,
        };
        value
            .or_else(|| {
                self.plain.get(&addr).copied().map(|word| {
                    if addr == RTC_CNTL + wifi::ANA_CONF {
                        word & !wifi::ANA_CONF_RESERVED29
                    } else {
                        word
                    }
                })
            })
            .or_else(|| (base == SENSITIVE).then_some(0))
    }

    pub(crate) fn write_kept(&mut self, now: Tick, addr: u32, value: u32) -> bool {
        if let Some(radio) = &mut self.radio {
            let sram = &self.sram;
            let byte = |at| Self::sram_offset(at, false).map(|k| sram.read(k, Width::Byte) as u8);
            let store = radio.write(now, addr, value, byte);
            match store {
                Store::Unkept => {}
                Store::Kept | Store::Sent => {
                    if matches!(store, Store::Sent) {
                        self.started = true;
                    }
                    let preempt = radio.pwdet_preempt_at(now);
                    if let Err(setting) = self.sar.sync_pwdet(now, preempt, self.clock.source.apb())
                    {
                        self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
                    }
                    return true;
                }
                Store::Refused(setting) => {
                    self.ending = Some(Ending::Refused(Refused::Register("RADIO", setting)));
                    return true;
                }
            }
        }
        let (base, offset) = (addr & !(BLOCK - 1), addr & (BLOCK - 1));
        let done = match base {
            GPIO => self
                .gpio
                .write_at(now, offset, value)
                .unwrap_or_else(|setting| {
                    self.ending = Some(Ending::Refused(Refused::Register("GPIO", setting)));
                    true
                }),
            IO_MUX => self
                .gpio
                .write_io_mux_at(now, offset, value)
                .unwrap_or_else(|setting| {
                    self.ending = Some(Ending::Refused(Refused::Register("IO_MUX", setting)));
                    true
                }),
            RTC_CNTL if offset == sar::SENS + tsens::CTRL || offset == sar::SENS + tsens::CTRL2 => {
                let context = tsens::Context {
                    efuse: &self.efuse.set,
                    analog: &self.analog,
                    clocked: self.sar.tsens_clocked(),
                    reset: self.sar.tsens_reset(),
                    clk_conf: self.plain.get(&(RTC_CNTL + sar::CLK_CONF)).copied(),
                };
                match self.tsens.write(offset - sar::SENS, value, &context) {
                    Ok(true) => self.sampled = Some(now),
                    Ok(false) => {}
                    Err(setting) => {
                        self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
                    }
                }
                true
            }
            RTC_CNTL if offset >= sar::SENS => {
                let context = sar::Context {
                    efuse: &self.efuse.set,
                    analog: &self.analog,
                    clk_conf: self.plain.get(&(RTC_CNTL + sar::CLK_CONF)).copied(),
                    apb_ticks: self.clock.source.apb(),
                    pwdet_preempt_at: self
                        .radio
                        .as_ref()
                        .and_then(|radio| radio.pwdet_preempt_at(now)),
                    netted: &self.netted,
                };
                let sens_offset = offset - sar::SENS;
                match self.sar.write(now, sens_offset, value, &context) {
                    Ok(started) => {
                        if started.is_some() {
                            self.sampled = Some(now);
                        }
                        if sens_offset == sar::RESET_CONF && value & sar::TSENS_BIT != 0 {
                            self.tsens.reset();
                        }
                        true
                    }
                    Err(Some(setting)) => {
                        self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
                        true
                    }
                    Err(None) => false,
                }
            }
            APB_SARADC if offset == sar::ARB_CTRL => {
                if let Err(setting) = self.sar.write_arb_ctrl(now, value) {
                    self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
                }
                true
            }
            RTC_CNTL if rtc_io::BLOCK.contains(&offset) => self
                .gpio
                .write_rtc(now, offset, value)
                .unwrap_or_else(|setting| {
                    self.ending = Some(Ending::Refused(Refused::Register("RTCIO", setting)));
                    true
                }),
            RTC_CNTL => match self.watchdogs.write_rtc(now, offset, value) {
                Ok(true) => true,
                Ok(false) => match self.sleep.write(now, offset, value) {
                    Ok(sleep::Write::Unkept) => false,
                    Ok(sleep::Write::Kept) => true,
                    Ok(sleep::Write::SleepRequested) => {
                        self.try_enter_sleep(now);
                        true
                    }
                    Err(refused) => {
                        self.ending = Some(Ending::Refused(refused));
                        true
                    }
                },
                Err(setting) => {
                    self.ending = Some(Ending::Refused(Refused::Register("RTC_CNTL", setting)));
                    true
                }
            },
            TIMG0 | TIMG1 if calibration::OFFSETS.contains(&offset) => {
                self.calibration[usize::from(base == TIMG1)].write(offset, value)
            }
            TIMG0 | TIMG1 => {
                let group = usize::from(base == TIMG1);
                self.watchdogs
                    .write_timg(now, group, offset, value)
                    .unwrap_or_else(|setting| {
                        let block = if group == 0 { "TIMG0" } else { "TIMG1" };
                        self.ending = Some(Ending::Refused(Refused::Register(block, setting)));
                        true
                    })
            }
            SYSTIMER => self.systimer.write(now, offset, value),
            USB_SERIAL_JTAG => match self.usb.write(now, offset, value) {
                Ok(done) => {
                    if offset == usb::CONF0 {
                        self.gpio
                            .set_usb_pads(self.usb.pad_enabled(), self.usb.dp_pullup_on());
                        self.gpio.sync_off_drives(now);
                    }
                    done
                }
                Err(setting) => {
                    self.ending = Some(Ending::Refused(Refused::Register(
                        "USB_SERIAL_JTAG",
                        setting,
                    )));
                    true
                }
            },
            ANALOG => self.analog.write(offset, value),
            GDMA => {
                self.settle_aes(now);
                match self.gdma.write(offset, value) {
                    Ok(kept) => {
                        self.gdma.wrote_at(offset, value, now);
                        kept
                    }
                    Err(setting) => {
                        self.ending = Some(Ending::Refused(Refused::Register("GDMA", setting)));
                        true
                    }
                }
            }
            SHA => {
                let apb = self.clock.source.apb();
                let (gdma, sram, gates) = (&mut self.gdma, &self.sram, &self.gates);
                let (flash, psram, plain, spi1) = (
                    self.flash.as_ref(),
                    self.psram.as_deref(),
                    &self.plain,
                    &self.spi1,
                );
                let mut read = Read::default();
                let dma = |bytes| {
                    let external = Self::external_of(flash, psram, plain, spi1, now);
                    let peripheral = sha::PERIPHERAL;
                    let bytes = Some(bytes);
                    let sent =
                        Self::feed(gdma, sram, gates, &external, peripheral, bytes, &mut read)?;
                    // A list longer than the message is not SHA's to share.
                    match gdma.feeding(peripheral) {
                        Some(_) => Err(Setting::DmaLength),
                        None => Ok(sent),
                    }
                };
                self.sha
                    .write(now, apb, offset, value, dma)
                    .unwrap_or_else(|setting| {
                        self.ending = Some(Ending::Refused(Refused::Register("SHA", setting)));
                        true
                    })
            }
            AES => {
                self.settle_aes(now);
                let apb = self.clock.source.apb();
                let (gdma, sram, gates) = (&mut self.gdma, &self.sram, &self.gates);
                let start_dma =
                    |bytes: usize| -> Result<(usize, Vec<u8>, gdma::ReceivePlan), &'static str> {
                        if !gates.clocked(Block::Gdma) || gates.held(Block::Gdma) {
                            return Err("dma_link");
                        }
                        let read_byte = |addr: u32| {
                            let offset = Self::sram_offset(addr, false).expect("in the DMA window");
                            sram.read(offset, Width::Byte) as u8
                        };
                        let map_err = |setting: Setting| match setting {
                            Setting::DmaLink => "dma_link",
                            Setting::DmaDescriptor => "dma_descriptor",
                            Setting::DmaLength => "dma_length",
                            _ => "dma",
                        };
                        // Validate IN channel first so a bad IN list does not consume the OUT list.
                        let plan = gdma
                            .prepare_receive(aes::PERIPHERAL, bytes, read_byte)
                            .map_err(map_err)?;
                        let (out_ch, input) = gdma
                            .read_out_list(aes::PERIPHERAL, bytes, read_byte, |_, _, _| {
                                Err(Setting::DmaDescriptor)
                            })
                            .map_err(map_err)?;
                        Ok((out_ch, input, plan))
                    };
                self.aes
                    .write(now, apb, offset, value, start_dma)
                    .unwrap_or_else(|setting| {
                        self.ending = Some(Ending::Refused(Refused::Register("AES", setting)));
                        true
                    })
            }
            RSA => {
                let apb = self.clock.source.apb();
                self.rsa
                    .write(now, apb, offset, value)
                    .unwrap_or_else(|setting| {
                        self.ending = Some(Ending::Refused(Refused::Register("RSA", setting)));
                        true
                    })
            }
            SYSTEM if matrix::FROM_CPU.contains(&offset) => {
                self.matrix.write_from_cpu(offset, value);
                true
            }
            SYSTEM if offset == app::CONTROL_0 => {
                self.app.control = value & 0x7;
                true
            }
            SYSTEM if offset == app::CONTROL_1 => {
                self.app.boot = value;
                true
            }
            SYSTEM if offset == rsa::PD_CTRL => {
                self.rsa.settle(now);
                if self.rsa.busy(now) && !rsa::powered(value) {
                    self.ending = Some(Ending::Refused(Refused::Register(
                        "RSA",
                        "power_down_while_running",
                    )));
                    return true;
                }
                self.rsa_pd_ctrl = value & 0x7;
                self.sync_rsa_power(now);
                true
            }
            SYSTEM if gates::OFFSETS.contains(&offset) => {
                let mut gates = self.gates.clone();
                let held: Vec<Block> = gates.write(offset, value).collect();
                self.settle_i2c(now);
                self.pcnt.settle(now);
                self.settle_aes(now);
                self.sha.settle(now);
                self.rsa.settle(now);
                self.usb.poll(now);
                let i2c0 = self.i2c[0].runs() && !self.i2c[0].pulses();
                let i2c1 = self.i2c[1].runs() && !self.i2c[1].pulses();
                let rmt_sends = self.rmt.sending(now);
                let sending0 = self.spi[0].busy(now);
                let sending1 = self.spi[1].busy(now);
                let dma = (sending0 && !self.in_flight[0].is_empty())
                    || (sending1 && !self.in_flight[1].is_empty());
                let aes_busy = self.aes.busy(now);
                let aes_dma = self.aes.dma_busy(now);
                let sha_busy = self.sha.busy(now);
                let sha_dma = self.sha.dma_busy(now);
                let rsa_busy = self.rsa.busy(now);
                let usb_busy = self.usb.tx_busy(now);
                // ESP-IDF resets both units on its way to a restart, and what they drive ends.
                let restarting = self.restarting();
                let refused = [
                    (
                        sending0 && held.contains(&Block::Spi2),
                        "SPI2",
                        "reset_while_sending",
                    ),
                    (
                        sending0 && !gates.clocked(Block::Spi2),
                        "SPI2",
                        "clock_off_while_sending",
                    ),
                    (
                        sending1 && held.contains(&Block::Spi3),
                        "SPI3",
                        "reset_while_sending",
                    ),
                    (
                        sending1 && !gates.clocked(Block::Spi3),
                        "SPI3",
                        "clock_off_while_sending",
                    ),
                    (
                        (dma || aes_dma || sha_dma) && held.contains(&Block::Gdma),
                        "GDMA",
                        "reset_while_sending",
                    ),
                    (
                        (dma || aes_dma || sha_dma) && !gates.clocked(Block::Gdma),
                        "GDMA",
                        "clock_off_while_sending",
                    ),
                    (
                        aes_busy && held.contains(&Block::Aes),
                        "AES",
                        "reset_while_running",
                    ),
                    (
                        aes_busy && !gates.clocked(Block::Aes),
                        "AES",
                        "clock_off_while_running",
                    ),
                    (
                        sha_busy && held.contains(&Block::Sha),
                        "SHA",
                        "reset_while_running",
                    ),
                    (
                        sha_busy && !gates.clocked(Block::Sha),
                        "SHA",
                        "clock_off_while_running",
                    ),
                    (
                        rsa_busy && held.contains(&Block::Rsa),
                        "RSA",
                        "reset_while_running",
                    ),
                    (
                        rsa_busy && !gates.clocked(Block::Rsa),
                        "RSA",
                        "clock_off_while_running",
                    ),
                    (
                        self.ledc.counts() && !gates.clocked(Block::Ledc),
                        "LEDC",
                        "clock_off_while_running",
                    ),
                    (
                        held.contains(&Block::Ledc)
                            && !self.gates.held(Block::Ledc)
                            && self.ledc_runs(),
                        "LEDC",
                        "reset_while_running",
                    ),
                    (
                        self.mcpwm.counts_unit(0) && !gates.clocked(Block::Mcpwm0),
                        "MCPWM0",
                        "clock_off_while_running",
                    ),
                    (
                        held.contains(&Block::Mcpwm0)
                            && !self.gates.held(Block::Mcpwm0)
                            && self.mcpwm_runs(0)
                            && !restarting,
                        "MCPWM0",
                        "reset_while_running",
                    ),
                    (
                        self.mcpwm.counts_unit(1) && !gates.clocked(Block::Mcpwm1),
                        "MCPWM1",
                        "clock_off_while_running",
                    ),
                    (
                        held.contains(&Block::Mcpwm1)
                            && !self.gates.held(Block::Mcpwm1)
                            && self.mcpwm_runs(1)
                            && !restarting,
                        "MCPWM1",
                        "reset_while_running",
                    ),
                    (
                        held.contains(&Block::I2c0) && self.i2c[0].target_moves(now),
                        "I2C0",
                        "records_reset",
                    ),
                    (
                        held.contains(&Block::I2c1) && self.i2c[1].target_moves(now),
                        "I2C1",
                        "records_reset",
                    ),
                    (
                        i2c0 && !gates.clocked(Block::I2c0),
                        "I2C0",
                        "reset_while_sending",
                    ),
                    (
                        i2c1 && !gates.clocked(Block::I2c1),
                        "I2C1",
                        "reset_while_sending",
                    ),
                    (
                        rmt_sends && held.contains(&Block::Rmt),
                        "RMT",
                        "reset_while_sending",
                    ),
                    (
                        rmt_sends && !gates.clocked(Block::Rmt),
                        "RMT",
                        "clock_off_while_sending",
                    ),
                    (
                        self.pcnt.has_pending() && !gates.clocked(Block::Pcnt),
                        "PCNT",
                        "clock_off_while_running",
                    ),
                    (
                        usb_busy && held.contains(&Block::UsbSerialJtag),
                        "USB_SERIAL_JTAG",
                        "reset_while_sending",
                    ),
                    (
                        usb_busy && !gates.clocked(Block::UsbSerialJtag),
                        "USB_SERIAL_JTAG",
                        "clock_off_while_sending",
                    ),
                ]
                .into_iter()
                .find(|&(refused, ..)| refused);
                if let Some((_, block, setting)) = refused {
                    self.ending = Some(Ending::Refused(Refused::Register(block, setting)));
                    return true;
                }
                self.gates = gates;
                for (port, block) in [Block::I2c0, Block::I2c1].into_iter().enumerate() {
                    if !self.gates.clocked(block) {
                        self.i2c[port].freeze_pulses();
                    }
                }
                for block in held {
                    self.reset(now, block);
                }
                self.sync_timg(now);
                // A gated UART keeps its registers, and a later FIFO write completes without
                // leaving the port.
                self.sync_uart_gates(now);
                self.sync_pcnt_gates(now);
                self.sync_rsa_power(now);
                true
            }
            LEDC => {
                let apb = self.clock.source.apb();
                self.ledc
                    .write(now, offset, value, apb)
                    .unwrap_or_else(|setting| {
                        self.ending = Some(Ending::Refused(Refused::Register("LEDC", setting)));
                        true
                    })
            }
            MCPWM0 | MCPWM1 => {
                let unit = usize::from(base == MCPWM1);
                let crypto = self.clock.source.crypto_pwm();
                self.mcpwm
                    .write(unit, now, offset, value, crypto)
                    .unwrap_or_else(|setting| {
                        let name = ["MCPWM0", "MCPWM1"][unit];
                        self.ending = Some(Ending::Refused(Refused::Register(name, setting)));
                        true
                    })
            }
            PCNT => {
                let apb = self.clock.source.apb();
                self.pcnt
                    .write(now, offset, value, apb)
                    .unwrap_or_else(|setting| {
                        self.ending = Some(Ending::Refused(Refused::Register("PCNT", setting)));
                        true
                    })
            }
            base if i2c::index(base).is_some() => {
                let port = i2c::index(base).expect("an i2c port");
                self.i2c[port]
                    .write(
                        now,
                        offset,
                        value,
                        &mut self.gpio,
                        self.i2c_armed.as_deref(),
                    )
                    .unwrap_or_else(|setting| {
                        let refused = Refused::Register(i2c::NAMES[port], setting);
                        self.ending = Some(Ending::Refused(refused));
                        true
                    })
            }
            base if uart::Uarts::index(base).is_some() => {
                let index = uart::Uarts::index(base).expect("a uart");
                // While `SYSTEM_UARTn_RST` holds the port in reset (TRM v1.8 §17.3.5, p. 826;
                // Register 17.7, p. 834), stores stay ignored and the port remains at reset.
                if self
                    .gates
                    .held([Block::Uart0, Block::Uart1, Block::Uart2][index])
                {
                    return true;
                }
                let apb = self.clock.source.apb();
                if let Err(setting) =
                    self.uart
                        .write(index, now, offset, value, &mut self.gpio, apb)
                {
                    let refused = Refused::Register(uart::NAMES[index], setting);
                    self.ending = Some(Ending::Refused(refused));
                }
                true
            }
            RMT => {
                let routes = if Rmt::wants_routes(offset, value) {
                    self.rmt_routes()
                } else {
                    Vec::new()
                };
                let apb = self.clock.source.apb();
                match self.rmt.write(now, offset, value, apb, &routes) {
                    Ok(started) => {
                        self.started |= started;
                        self.rmt_pending |= started;
                        self.gpio.set_signal(rmt::SIGNAL, self.rmt.level());
                    }
                    Err(setting) => {
                        self.ending = Some(Ending::Refused(Refused::Register("RMT", setting)));
                    }
                }
                true
            }
            INTERRUPT_CORE0 => self.matrix.write(offset, value),
            EFUSE => self.efuse.write(offset, value).unwrap_or_else(|()| {
                self.ending = Some(Ending::EfuseProgram);
                true
            }),
            SPI1 => {
                let spi0 = self.spi0_psram_regs();
                match self.spi1.write_with_psram(
                    now,
                    offset,
                    value,
                    self.flash.as_mut(),
                    self.psram.as_deref_mut(),
                    spi0,
                ) {
                    Ok(outcome) => {
                        if outcome.mutated {
                            self.code.moved();
                        }
                        self.psram_written(now);
                        outcome.handled
                    }
                    Err(Spi1Error::Flash(refusal)) => {
                        self.ending = Some(Ending::FlashCommand(refusal));
                        true
                    }
                    Err(Spi1Error::Psram(setting)) => {
                        self.ending = Some(Ending::Refused(Refused::Register("SPI1", setting)));
                        true
                    }
                }
            }
            base if spi2::index(base).is_some() => {
                let port = spi2::index(base).expect("an spi host");
                let cpu = self.clock.source.cpu();
                let (gdma, sram, gates) = (&mut self.gdma, &self.sram, &self.gates);
                let (flash, psram, plain, spi1) = (
                    self.flash.as_ref(),
                    self.psram.as_deref(),
                    &self.plain,
                    &self.spi1,
                );
                let mut read = Read::default();
                let peripheral = spi2::DMA_PERIPHERALS[port];
                let dma = |bytes| {
                    let external = Self::external_of(flash, psram, plain, spi1, now);
                    Self::feed(gdma, sram, gates, &external, peripheral, bytes, &mut read)
                };
                match self.spi[port].write(now, cpu, offset, value, &self.gpio, dma) {
                    Ok(started) => {
                        self.started |= started;
                        for segment in &mut read.segments {
                            segment.at = self.spi[port].sent_at(segment.at);
                        }
                        if started && !read.segments.is_empty() {
                            self.stream_psram(port, &mut read);
                        }
                        if started {
                            self.sent_from[port] = read.channel;
                            self.in_flight[port] = read.sram;
                            if self.in_flight_psram[port] != read.psram {
                                self.in_flight_psram[port] = read.psram;
                                let watch = self.in_flight_psram.concat();
                                if let Some(psram) = self.psram.as_deref_mut() {
                                    psram.watch(watch);
                                }
                            }
                        }
                    }
                    Err(setting) => self.ending = Some(Ending::Setting(spi2::NAMES[port], setting)),
                }
                self.idle_spi(port);
                true
            }
            _ if MMU_TABLE.contains(&addr) => {
                let Some(flash) = self.flash.as_mut() else {
                    return false;
                };
                let offset = addr - MMU_TABLE.start;
                let before = flash.read_mmu(offset);
                let done = flash.write_mmu(offset, value);
                if flash.read_mmu(offset) != before {
                    self.code.moved();
                }
                done
            }
            _ => false,
        };
        if matches!(base, GPIO | IO_MUX) {
            self.check_i2c_pads();
        }
        let raw_value = value;
        let value = if base == EXTMEM {
            extmem::written(offset, value)
        } else {
            value
        };
        if base == SENSITIVE {
            self.plain.insert(addr, value);
            return true;
        }
        if done {
            return true;
        }
        let kept = self
            .plain
            .get_mut(&addr)
            .map(|word| *word = value)
            .is_some();
        if kept {
            if base == EXTMEM && offset == psram::EXTMEM_DCACHE_SYNC_CTRL {
                self.sync_psram_dcache(raw_value);
                self.psram_written(now);
            }
            if base == EXTMEM && offset == icache::EXTMEM_ICACHE_SYNC_CTRL {
                self.sync_psram_icache(raw_value);
            }
            self.wrote_plain(now, addr, value);
        }
        kept
    }

    /// The interrupt sources' levels at `now`. The GPIO matrix, GDMA, the watchdogs and the
    /// cores' own sources read what they hold, and the rest come from [`Self::settle`].
    fn sources(&mut self, now: Tick) -> u128 {
        let settled = self.settle(now);
        settled
            | self.gdma.interrupt_sources()
            | self.matrix.sources(
                self.watchdogs.lines(),
                self.gpio.pending() != 0,
                self.sleep.line(),
            )
    }

    /// Settles each peripheral of [`Peripheral`] at `now` and returns the sources they hold high.
    /// [`Events`] keeps each one's until it is due or an access can move it, since a settle
    /// before then changes nothing.
    #[inline]
    fn settle(&mut self, now: Tick) -> u128 {
        #[cfg(debug_assertions)]
        self.check_settled(now);
        match self.events.lines(now) {
            Some(lines) => lines,
            None => self.settle_moved(now),
        }
    }

    fn settle_moved(&mut self, now: Tick) -> u128 {
        for peripheral in Peripheral::ALL {
            if self.events.settled(peripheral, now).is_none() {
                let (lines, due) = self.settle_one(peripheral, now);
                self.events.keep_lines(peripheral, lines, due);
            }
        }
        self.events.keep_all_lines()
    }

    /// Settles every peripheral whose lines [`Events`] keeps at `now`, which must change none.
    #[cfg(debug_assertions)]
    fn check_settled(&mut self, now: Tick) {
        for peripheral in Peripheral::ALL {
            if let Some(kept) = self.events.settled(peripheral, now) {
                let settled = self.settle_one(peripheral, now);
                assert_eq!(kept, settled, "the kept lines of {peripheral:?} at {now:?}");
            }
        }
    }

    /// Settles `peripheral` at `now`. Returns the sources it holds high, and the first tick after
    /// `now` at which another settle can change it.
    fn settle_one(&mut self, peripheral: Peripheral, now: Tick) -> (u128, Option<Tick>) {
        let apb = self.clock.source.apb();
        let source = |high: bool, source: u32| u128::from(high) << source;
        match peripheral {
            Peripheral::Systimer => {
                self.systimer.settle(now);
                let lines = u128::from(self.systimer.lines()) << matrix::SYSTIMER_TARGET0;
                (lines, self.systimer.next_event(now))
            }
            Peripheral::Timers => {
                let lines = Matrix::timer_levels(self.watchdogs.timer_lines(now));
                (lines, self.watchdogs.next_alarm(now))
            }
            Peripheral::Spi => {
                let [two, three] = &mut self.spi;
                let lines =
                    source(two.line(now), matrix::SPI[0]) | source(three.line(now), matrix::SPI[1]);
                (
                    lines,
                    [two.done(), three.done()].into_iter().flatten().min(),
                )
            }
            Peripheral::Usb => (source(self.usb.poll(now), usb::SOURCE), self.usb.latches()),
            Peripheral::Rmt => {
                let lines = source(self.rmt.line(now), matrix::RMT);
                (lines, self.rmt.moves())
            }
            Peripheral::Uart => {
                // A settle that ends a frame can move the wire, which the next one senses.
                let moves = self.uart.upcoming().filter(|&at| at <= now);
                self.uart.settle(now, &self.gpio, apb);
                let lines = (0..3)
                    .map(|index| source(self.uart.line(index), uart::SOURCES[index]))
                    .fold(0, |lines, line| lines | line);
                (lines, moves.or_else(|| self.uart.upcoming()))
            }
            Peripheral::Ledc => {
                let lines = source(self.ledc.line(now, apb), ledc::SOURCE);
                (lines, self.ledc.next_int_event(now, apb))
            }
            Peripheral::Pcnt => {
                self.pcnt.settle(now);
                (source(self.pcnt.line(), pcnt::SOURCE), self.pcnt.commits())
            }
            Peripheral::Aes => {
                self.settle_aes(now);
                (source(self.aes.line(), aes::SOURCE), self.aes.next_event())
            }
            Peripheral::Sha => {
                self.sha.settle(now);
                (source(self.sha.line(), sha::SOURCE), self.sha.done())
            }
            Peripheral::Rsa => {
                self.rsa.settle(now);
                (source(self.rsa.line(), rsa::SOURCE), self.rsa.moves())
            }
            // An access to a port settles it, and so does the end of a run. A poll does not.
            Peripheral::I2c => {
                let lines = (0..2).map(|port| source(self.i2c[port].line(), matrix::I2C_EXT[port]));
                (lines.fold(0, |lines, line| lines | line), None)
            }
            Peripheral::Radio => self.radio.as_mut().map_or((0, None), |radio| {
                let lines = source(radio.line(now), wifi::SOURCE)
                    | source(radio.pwr_line(now), wifi::PWR_SOURCE);
                (lines, radio.due())
            }),
        }
    }

    /// Runs the CPU from the clock the SYSTEM registers now pick, from core cycle `at` on, which
    /// lies at tick `tick`.
    fn switch_clock(&mut self, at: Cycle, tick: Tick) {
        let register = |offset| self.plain.get(&(SYSTEM + offset)).copied().unwrap_or(0);
        match Source::of(register(SYSCLK_CONF), register(CPU_PER_CONF)) {
            None => self.ending = Some(Ending::Clock),
            Some(source) if source != self.clock.source => {
                if draw::Speed::of(source) != draw::Speed::of(self.clock.source) {
                    self.redraw(tick);
                }
                self.clock.switch(at, source);
                self.sync_psram_timing();
                self.watchdogs.reclock(tick, source.apb());
                self.rng.reclock(tick, source.apb());
                if let Err(setting) = self.sar.reclock(tick, source.apb()) {
                    self.ending = Some(Ending::Refused(Refused::Register("SENS", setting)));
                }
                self.reclocked = true;
            }
            Some(_) => {}
        }
    }

    /// The timer groups, the system timer and the RTC watchdog follow their reset bits, and the
    /// general timers follow their clock bits.
    fn sync_timg(&mut self, now: Tick) {
        let mut clocked = [false; 2];
        let mut held = [false; 2];
        for group in 0..2 {
            let (clock, reset) = self.gates.timg(group);
            clocked[group] = clock;
            held[group] = reset;
        }
        self.watchdogs.apply_gates(now, clocked, held);
        self.watchdogs
            .apply_system_wdg(now, self.gates.system_wdg_reset());
        self.systimer.set_reset(now, self.gates.systimer_reset());
    }

    /// An access to a register no model keeps, at `addr`. In a block the model does not
    /// simulate it ends the run, naming the block. In one it runs it goes through [`Self::touch`].
    fn unkept(&mut self, now: Tick, addr: u32, write: bool) -> Result<(), Exit> {
        if let Some((block, what)) = blocks::unsimulated(addr) {
            self.ending = Some(Ending::Refused(Refused::Unsimulated(block, what)));
            return Err(Exit::Stop);
        }
        self.touch(now, addr, write, false)
    }

    /// Lets an access to an unmodeled register through, or stops the core at the first one.
    /// `kept` marks a write the register keeps while its effect does not run.
    ///
    /// [`quiet`] names the accesses that are not listed. A read of one returns 0 and a store
    /// is dropped, the same as any other register the model does not keep.
    fn touch(&mut self, now: Tick, addr: u32, write: bool, kept: bool) -> Result<(), Exit> {
        if self.unmodeled.contains_key(&addr) {
            return Ok(());
        }
        let touch = Touch {
            at: now,
            pc: Pc {
                core: CoreId::Pro,
                pc: 0,
            },
            write,
            kept,
        };
        self.unmodeled.insert(addr, touch);
        self.first_touch = Some(addr);
        Err(Exit::Stop)
    }

    /// Whether the interrupt matrix routes a source to `core`'s NMI line.
    pub(crate) fn routes_to_nmi(&self, core: CoreId) -> bool {
        self.matrix.routes_to(core, matrix::NMI)
    }

    /// Stops the core at the write of `value` to the kept register at `addr`, whose effect the
    /// model does not run, so the timeline can take its PC. When the core runs the store again,
    /// the touch to list once it lands.
    fn report(&mut self, now: Tick, addr: u32, value: u32) -> Result<Option<Touch>, Exit> {
        if let Some((.., touch)) = self
            .pending
            .take_if(|&mut (at, word, _)| (at, word) == (addr, value))
        {
            return Ok(Some(touch));
        }
        let touch = Touch {
            at: now,
            pc: Pc {
                core: CoreId::Pro,
                pc: 0,
            },
            write: true,
            kept: true,
        };
        self.pending = Some((addr, value, touch));
        self.change_stop = true;
        Err(Exit::Stop)
    }

    /// Puts `block` back to its power-on state, as its reset bit does. SPI2's transfers already
    /// sent stay to be taken, and its pads go to its idle levels.
    fn reset(&mut self, now: Tick, block: Block) {
        match block {
            Block::Spi2 => self.reset_spi(0),
            Block::Spi3 => self.reset_spi(1),
            Block::Ledc => {
                self.ledc = Ledc::new();
                self.idle_ledc();
            }
            Block::Mcpwm0 => {
                self.mcpwm.reset(0);
                self.idle_mcpwm(0);
            }
            Block::Mcpwm1 => {
                self.mcpwm.reset(1);
                self.idle_mcpwm(1);
            }
            Block::Gdma => self.gdma = Gdma::new(),
            Block::Sha => self.sha = Sha::new(),
            Block::Aes => self.aes = Aes::new(),
            Block::Rsa => self.rsa = Rsa::new(),
            Block::I2c0 => self.reset_i2c(now, 0),
            Block::I2c1 => self.reset_i2c(now, 1),
            Block::Rmt => {
                self.rmt = Rmt::new();
                self.idle_rmt();
            }
            Block::Pcnt => self.pcnt = Pcnt::new(),
            Block::Uart0 => self.reset_uart(now, 0),
            Block::Uart1 => self.reset_uart(now, 1),
            Block::Uart2 => self.reset_uart(now, 2),
            Block::UsbSerialJtag => {
                self.usb = self.usb.reset();
                self.gpio
                    .set_usb_pads(self.usb.pad_enabled(), self.usb.dp_pullup_on());
                self.gpio.sync_off_drives(now);
            }
        }
    }

    fn reset_spi(&mut self, port: usize) {
        self.spi[port].reset();
        self.idle_spi(port);
    }

    /// Puts the host's levels between two moves of its lines on the pads that carry its signals.
    fn idle_spi(&mut self, port: usize) {
        for (signal, level) in self.spi[port].levels() {
            self.gpio.set_signal(signal, level);
        }
        if spi2::BASES[port] == spi2::SPI2 {
            self.gpio.set_fspiq_out(self.spi[port].drives_d1());
        }
    }

    fn reset_i2c(&mut self, now: Tick, port: usize) {
        self.i2c[port].reset(now, port);
        self.idle_i2c(port);
        // A record the release sent ends here, so the core stops.
        self.started |= self.i2c[port].unreported_end().is_some();
    }

    /// Ends the run where a store takes the pads of a bus of records from their I2C port while a
    /// target holds SDA low, or drives one low by hand while a target is inside a transfer. They
    /// are plain pads then, which neither show what the target does nor reach it.
    fn check_i2c_pads(&mut self) {
        for port in 0..2 {
            let Some((pads, sda_low)) = self.i2c[port].target_inside() else {
                continue;
            };
            let (scl, sda) = self.i2c[port].signals();
            let left = pads.into_iter().zip([scl, sda]).any(|(pad, signal)| {
                self.gpio.routed(signal) != Some(pad)
                    && (sda_low || self.gpio.drive(usize::from(pad)) == PadDrive::Low)
            });
            if left {
                let refused = Refused::Register(i2c::NAMES[port], "records_pins");
                self.ending = Some(Ending::Refused(refused));
            }
        }
    }

    fn reset_uart(&mut self, now: Tick, index: usize) {
        self.uart.log_ended(now);
        self.uart.reset(index);
        self.gpio.set_signal(uart::SIGNAL[index], true);
    }

    /// A UART held in reset does not shift, and its line returns to mark. The module clock is the
    /// APB clock of its registers and FIFOs (TRM v1.8, 26.4.1 and 26.5.2.1). With it off, the byte
    /// under way goes out if the crystal clocks the shifter, and the next one stays in the FIFO.
    /// Register loads and stores still complete.
    fn sync_uart_gates(&mut self, now: Tick) {
        self.uart.log_ended(now);
        self.uart.set_mem_clock(self.gates.uart_mem_clock());
        for (index, block) in [Block::Uart0, Block::Uart1, Block::Uart2]
            .into_iter()
            .enumerate()
        {
            let (clocked, held) = (self.gates.clocked(block), self.gates.held(block));
            if held || !clocked && self.uart.uses_apb(index) {
                self.halt_uart(index);
            } else if !clocked {
                self.uart.unclock(index);
            }
            self.uart.set_runs(index, now, clocked && !held);
        }
    }

    fn halt_uart(&mut self, index: usize) {
        self.uart.halt(index);
        self.gpio.set_signal(uart::SIGNAL[index], true);
    }

    fn sync_pcnt_gates(&mut self, now: Tick) {
        let clocked = self.gates.clocked(Block::Pcnt) && !self.gates.held(Block::Pcnt);
        self.pcnt.set_clocked(now, clocked, &self.gpio);
    }

    /// The block whose registers hold `addr` and why an access to them ends the run: its
    /// clock is off, or a reset bit holds it. A UART is not one of these: with its clock off
    /// or its reset held, a load or store still completes and the shifter stays idle.
    fn gated(&self, addr: u32) -> Option<Refused> {
        let block = match addr & !(BLOCK - 1) {
            SPI2 => Block::Spi2,
            SPI3 => Block::Spi3,
            LEDC => Block::Ledc,
            MCPWM0 => Block::Mcpwm0,
            MCPWM1 => Block::Mcpwm1,
            GDMA => Block::Gdma,
            SHA => Block::Sha,
            AES => Block::Aes,
            RSA => Block::Rsa,
            I2C0 => Block::I2c0,
            I2C1 => Block::I2c1,
            RMT => Block::Rmt,
            PCNT => Block::Pcnt,
            USB_SERIAL_JTAG => Block::UsbSerialJtag,
            _ => return None,
        };
        let why = if !self.gates.clocked(block) {
            "clock_off"
        } else if self.gates.held(block) {
            "held_in_reset"
        } else {
            return None;
        };
        Some(Refused::Register(block.name(), why))
    }

    /// What `word` reads in a module with its clock off, for the two registers LovyanGFX and M5GFX
    /// load there: `SPI_CMD`, to wait for a transfer to end before they turn SPI on, and
    /// `GDMA_OUT_PERI_SEL_CHn`, to look for a channel that serves SPI when they asked for none. No
    /// manual says what a board reads. The words the model keeps say that nothing sends and which
    /// peripheral each channel serves, and both libraries go on from there as they do on a board.
    fn unclocked(&mut self, word: u32) -> Option<u32> {
        let (base, offset) = (word & !(BLOCK - 1), word & (BLOCK - 1));
        let now = self.latest;
        match spi2::index(base) {
            Some(port) if offset == spi2::CMD && !self.spi[port].busy(now) => {
                self.spi[port].read(now, offset)
            }
            None if base == GDMA && Gdma::selects_out(offset) => self.gdma.read(offset),
            _ => None,
        }
    }

    /// An access of an RMT FIFO register, which the model does not run.
    fn rmt_fifo(&self, word: u32) -> bool {
        word & !(BLOCK - 1) == RMT && Rmt::fifo(word & (BLOCK - 1))
    }

    /// A clock store whose new APB rate differs while channel 0 sends, while an LEDC timer
    /// counts that clock, or while an MCPWM timer counts `CRYPTO_PWM_CLK`, which changes with
    /// it. The store writes nothing. A source the model does not run still writes, and
    /// `switch_clock` ends that run. ESP-IDF goes to the crystal just before it resets the CPUs,
    /// and the boot after that, which takes no time here, sets the clock back. So what runs through
    /// a restart keeps its rate, and that store is not refused.
    fn refuse_clock_change(&mut self, word: u32, value: u32, now: Tick) -> Result<(), Exit> {
        if word != SYSTEM + SYSCLK_CONF && word != SYSTEM + CPU_PER_CONF || self.restarting() {
            return Ok(());
        }
        let sysclk = if word == SYSTEM + SYSCLK_CONF {
            value
        } else {
            self.plain
                .get(&(SYSTEM + SYSCLK_CONF))
                .copied()
                .unwrap_or(0)
        };
        let cpu = if word == SYSTEM + CPU_PER_CONF {
            value
        } else {
            self.plain
                .get(&(SYSTEM + CPU_PER_CONF))
                .copied()
                .unwrap_or(0)
        };
        let Some(source) = Source::of(sysclk, cpu) else {
            return Ok(());
        };
        if source != self.clock.source
            && let Some(port) = self
                .psram
                .as_deref()
                .and_then(|psram| psram.streams_at(now))
        {
            // A GDMA stream from PSRAM keeps its transfer's wire times in CPU cycles.
            let refused = Refused::Register(spi2::NAMES[port], "clock_change_while_sending");
            self.ending = Some(Ending::Refused(refused));
            return Err(Exit::Stop);
        }
        if source.apb() == self.clock.source.apb() {
            return Ok(());
        }
        self.settle_aes(now);
        self.sha.settle(now);
        self.rsa.settle(now);
        let uart = (0..3).find(|&index| self.uart.shifting(index) && self.uart.uses_apb(index));
        let setting = if self.rmt.sending(now) {
            ("RMT", "clock_change_while_sending")
        } else if self.ledc.counts_apb() {
            ("LEDC", "clock_change_while_running")
        } else if let Some(unit) = (0..mcpwm::UNITS).find(|&unit| self.mcpwm.counts_unit(unit)) {
            (["MCPWM0", "MCPWM1"][unit], "clock_change_while_running")
        } else if let Some(index) = uart {
            (uart::NAMES[index], "clock_change_while_sending")
        } else if self.pcnt.has_pending() {
            ("PCNT", "clock_change_while_running")
        } else if self.aes.busy(now) {
            ("AES", "clock_change_while_running")
        } else if self.sha.busy(now) {
            ("SHA", "clock_change_while_running")
        } else if self.rsa.busy(now) {
            ("RSA", "clock_change_while_running")
        } else {
            return Ok(());
        };
        self.ending = Some(Ending::Refused(Refused::Register(setting.0, setting.1)));
        Err(Exit::Stop)
    }

    /// Whether pad `gpio` has a net.
    pub(crate) fn netted(&self, gpio: u8) -> bool {
        usize::from(gpio) < PADS && self.netted_mask >> gpio & 1 != 0
    }

    /// Puts GPIO and IO_MUX back to power-on at `now`, as a reset does.
    pub(crate) fn reset_pads(&mut self, now: Tick) {
        self.gpio.reset_core(now);
    }

    /// The drive of each netted pad, `Off` for the others.
    pub(crate) fn image(&self) -> [PadDrive; PADS] {
        let mut image = [PadDrive::Off; PADS];
        for &gpio in &self.netted {
            image[usize::from(gpio)] = self.gpio.drive(usize::from(gpio));
        }
        image
    }
}

/// `effect`'s `Duty` record on `pad`, which sends every step the channel does not when
/// `inverted`, since the pad drives the inverted level.
fn duty(effect: ledc::Effect, pad: u8, inverted: bool) -> Duty {
    let steps = 1 << effect.resolution;
    Duty {
        at: effect.at,
        pad,
        duty: Some(orbe_model::Duty {
            duty: if inverted {
                steps - effect.duty
            } else {
                effect.duty
            },
            resolution: effect.resolution,
            hz: effect.hz,
        }),
    }
}

/// Splits `addr` into its word and the bit shift of a `width` access in it.
fn word_of(addr: u32, width: Width) -> (u32, u32, u32) {
    let shift = (addr & 3) * 8;
    let mask = match width {
        Width::Byte => 0xff,
        Width::Half => 0xffff,
        Width::Word => u32::MAX,
    };
    (addr & !3, shift, mask)
}

impl Soc {
    fn sleep_config(&self) -> sleep::SleepConfig {
        let plain = |offset| self.word_kept(RTC_CNTL + offset);
        sleep::SleepConfig {
            options0: plain(OPTIONS0),
            clk_conf: plain(sleep::CLK_CONF),
            sdio_conf: plain(sleep::SDIO_CONF),
            pwc: plain(sleep::PWC),
            dig_pwc: plain(sleep::DIG_PWC),
            timer4: plain(sleep::TIMER4),
        }
    }

    /// Validates `RTC_CNTL_SLEEP_EN` at `now` and schedules the sleep, records an immediate
    /// hardware reject, or ends the run when a sleep setting or, in a light sleep, an active
    /// peripheral is unsupported. A deep sleep ends what the peripherals do. A chip no flash
    /// starts has no deep sleep, since nothing loads its program again.
    fn try_enter_sleep(&mut self, now: Tick) {
        let wifi_wake = self.wifi_wake();
        let asleep = match self
            .sleep
            .start_sleep(now, self.sleep_config(), &self.gpio, wifi_wake)
        {
            Ok(sleep::Outcome::Enter(asleep)) if asleep.deep && !self.boots_again => {
                let refused = Refused::Register("RTC_CNTL", "deep_sleep");
                self.ending = Some(Ending::Refused(refused));
                return;
            }
            Ok(sleep::Outcome::Enter(asleep)) if asleep.deep => {
                self.sleep_request = Some(asleep);
                return;
            }
            Ok(sleep::Outcome::Enter(asleep)) => asleep,
            Ok(sleep::Outcome::Rejected) => return,
            Err(setting) => {
                self.ending = Some(Ending::Refused(Refused::Register("RTC_CNTL", setting)));
                return;
            }
        };
        let apb = self.clock.source.apb();
        self.settle_aes(now);
        self.sha.settle(now);
        self.rsa.settle(now);
        self.settle_i2c(now);
        self.rmt.settle(now);
        self.uart.settle(now, &self.gpio, apb);
        self.usb.poll(now);
        self.pcnt.settle(now);
        let busy = [
            (self.spi[0].busy(now), "SPI2", "sleep_while_sending"),
            (self.spi[1].busy(now), "SPI3", "sleep_while_sending"),
            (self.i2c[0].runs(), "I2C0", "sleep_while_sending"),
            (self.i2c[1].runs(), "I2C1", "sleep_while_sending"),
            (self.rmt.sending(now), "RMT", "sleep_while_sending"),
            (self.aes.busy(now), "AES", "sleep_while_running"),
            (self.sha.busy(now), "SHA", "sleep_while_running"),
            (self.rsa.busy(now), "RSA", "sleep_while_running"),
            (self.ledc.counts(), "LEDC", "sleep_while_running"),
            (self.mcpwm.counts_unit(0), "MCPWM0", "sleep_while_running"),
            (self.mcpwm.counts_unit(1), "MCPWM1", "sleep_while_running"),
            (self.uart.busy(), "UART", "sleep_while_sending"),
            (
                self.usb.tx_busy(now),
                "USB_SERIAL_JTAG",
                "sleep_while_sending",
            ),
            (
                self.radio.as_deref().is_some_and(Radio::tx_busy),
                "RADIO",
                "sleep_while_sending",
            ),
        ]
        .into_iter()
        .find(|&(active, ..)| active);
        if let Some((_, block, setting)) = busy {
            self.ending = Some(Ending::Refused(Refused::Register(block, setting)));
            return;
        }
        // The crystal stops in the sleep, and with it a byte whose UART's module clock is off.
        for (index, block) in [Block::Uart0, Block::Uart1, Block::Uart2]
            .into_iter()
            .enumerate()
        {
            if !self.gates.clocked(block) {
                self.halt_uart(index);
            }
        }
        self.sleep_request = Some(asleep);
    }

    /// Takes over what the RTC domain of `old`, the chip that falls into a deep sleep at `entered`,
    /// keeps through it: RTC memory, the RTC's timer and sleep registers, its side of the pads with
    /// their holds, how a sleep is set up, and the words the program left there. Tick 0 of this chip is `entered`, and the
    /// random numbers go on from there.
    pub(crate) fn take_rtc(&mut self, mut old: Soc, entered: Tick, asleep: bool) {
        if asleep {
            let powered = old.sleep_config().rtc_pads_powered();
            old.gpio.sleep(entered, powered);
        } else {
            old.sleep.clear_interrupts();
        }
        old.gpio.reset_core(Tick(0));
        self.gpio = old.gpio;
        self.rtc_fast = old.rtc_fast;
        self.rtc_slow = old.rtc_slow;
        self.sleep = old.sleep;
        self.sleep.rebase(entered);
        self.rng.follow(old.rng, entered);
        let holds = rtc_io::HOLDS.map(|(at, bits)| (RTC_CNTL + at, bits));
        let setup = sleep::SETUP.map(|(at, bits)| (RTC_CNTL + at, bits));
        let stores = boot::STORES.map(|at| (at, u32::MAX));
        for (at, bits) in stores.into_iter().chain(holds).chain(setup) {
            let word = self.word_kept(at) & !bits | old.plain.get(&at).copied().unwrap_or(0) & bits;
            self.plain.insert(at, word);
        }
        let holds = holds.map(|(at, _)| self.word_kept(at));
        self.gpio.take_holds(Tick(0), holds);
    }

    /// Whether the register at `addr` belongs to the RTC's timer and sleep, which
    /// [`Soc::take_rtc`] took over.
    pub(crate) fn sleeps_with(&self, addr: u32) -> bool {
        addr & !(BLOCK - 1) == RTC_CNTL && self.sleep.read(addr - RTC_CNTL).is_some()
    }

    /// Suspends the digital domain on entry into a sleep at `entered`.
    pub(crate) fn enter_sleep(&mut self, entered: Tick, deep: bool) {
        if !deep {
            self.gpio.enter_light_sleep(entered);
        }
        let sources = self.sleep.sources();
        let ext0 = sources & EXT0 != 0;
        let gpio = sources & crate::sleep::GPIO != 0;
        self.gpio
            .watched_asleep(entered, ext0, self.sleep.ext1_pads(), gpio);
        if let Some(radio) = self.radio.as_mut() {
            radio.set_sleeping(entered, true);
        }
    }

    /// The next tick the Wi-Fi MAC's TBTT 0 wakes the SoC from light sleep, if armed.
    pub(crate) fn wifi_wake(&self) -> Option<Tick> {
        self.radio.as_deref().and_then(Radio::soc_wakeup)
    }

    /// The wakeup sources up at `now`, in a sleep.
    pub(crate) fn wakes(&mut self, now: Tick) -> u32 {
        let wifi_wake = self.wifi_wake();
        self.sleep.wakes(now, &self.gpio, wifi_wake)
    }

    /// Resumes the digital domain when the sleep `asleep` ends at `wake` for `sources`: advances
    /// the paused CPU clock, shifts every clock-gated timer and RNG forward across the sleep,
    /// restores GPIO and radio state, and latches the RTC wakeup cause and raw interrupt flags.
    pub(crate) fn wake_from_sleep(
        &mut self,
        asleep: &Sleeping,
        wake: Tick,
        sources: u32,
        sense_now: bool,
    ) {
        let entered = asleep.entered;
        debug_assert!(wake >= entered, "wake {wake:?} before entry {entered:?}");
        let delta = wake.0 - entered.0;
        self.clock.advance_paused(delta);
        self.systimer.shift(entered, wake);
        self.watchdogs.shift_for_sleep(entered, wake, asleep.deep);
        self.rng.shift(entered, wake);
        if asleep.deep {
            self.gpio.wake(wake);
            self.usb.drop_received(wake);
        } else {
            self.gpio.wake_from_sleep(wake, sense_now);
        }
        self.sleep.finish_wake(sources, asleep.deep);
        if let Some(radio) = self.radio.as_mut() {
            radio.set_sleeping(wake, false);
        }
        self.latest = self.latest.max(wake);
        self.events.forget();
    }

    /// Whether a store set something the run reads before the next instruction, so every fetch
    /// stops.
    fn fetch_held(&self) -> bool {
        self.changed.is_some()
            || self.sampled.is_some()
            || self.rearmed
            || self.reclocked
            || self.started
            || self.redrawn.is_some()
            || self.sleep_request.is_some()
    }

    /// Something the chip's supply current follows may have changed at `at`.
    pub(crate) fn redraw(&mut self, at: Tick) {
        if self.draws {
            self.redrawn = Some(self.redrawn.map_or(at, |first| first.min(at)));
        }
    }

    fn fetch(&mut self, cycle: Cycle, addr: u32) -> Result<u32, Exit> {
        if self.fetch_held() {
            return Err(Exit::Stop);
        }
        if let Some(offset) = Self::sram_offset(addr, true) {
            self.code.fetched_sram(offset);
            return Ok(self.sram.read(offset, Width::Word));
        }
        if flash::IROM.contains(&addr) {
            if self.spi1.has_busy() {
                let now = self.clock.tick(cycle).max(self.latest);
                if self.spi1.is_busy(now) {
                    self.ending = Some(Ending::FlashCommand(FlashRefusal::Busy(None)));
                    return Err(Exit::Stop);
                }
            }
            if let Some(word) = self.ibus_word(addr, cycle.0 + self.wait_cycles, true)? {
                return Ok(word);
            }
        }
        let word = if flash::IROM.contains(&addr) || rom::ROM.contains(&addr) {
            self.memory_word(addr)
        } else if RTC_FAST.contains(&addr) {
            self.code.fetched_rtc_fast(addr - RTC_FAST.start);
            Some(self.rtc_fast.read(addr, Width::Word))
        } else if self.boots_again && holds_data(addr) {
            return Err(Exit::Fault(Cause::InstructionFetchError));
        } else if self.boots_again && NOTHING.iter().any(|range| range.contains(&addr)) {
            Some(0)
        } else {
            None
        };
        word.ok_or_else(|| {
            self.unmapped_fetch = true;
            Exit::Stop
        })
    }

    fn load(&mut self, cycle: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        if let Some(offset) = Self::data_offset(addr, width)? {
            return Ok(self.sram.read(offset, width));
        }
        if (flash::IROM.contains(&addr) || flash::DROM.contains(&addr)) && self.spi1.has_busy() {
            let now = self.clock.tick(cycle).max(self.latest);
            if self.spi1.is_busy(now) {
                self.ending = Some(Ending::FlashCommand(FlashRefusal::Busy(None)));
                return Err(Exit::Stop);
            }
        }
        if self.psram.is_some() {
            if flash::DROM.contains(&addr)
                && let Some(phys) = self.flash.as_ref().and_then(|flash| flash.psram_addr(addr))
            {
                if self.spi0_psram_regs().unsupported_mode() {
                    self.ending = Some(Ending::Refused(Refused::Register("SPI0", "psram_mode")));
                    return Err(Exit::Stop);
                }
                let psram = self.psram.as_deref_mut().expect("psram enabled");
                if !psram.dcache_geometry_exists() {
                    self.ending = Some(Ending::Refused(Refused::Register(
                        "EXTMEM",
                        "dcache_geometry",
                    )));
                    return Err(Exit::Stop);
                }
                if (phys as usize) + (width.bytes() as usize) <= psram.size() {
                    let (value, wait) = psram.load(phys, width, cycle.0 + self.wait_cycles);
                    self.wait_cycles += wait;
                    if psram.has_hits() {
                        let now = self.clock.tick(cycle).max(self.latest);
                        if self.psram_written(now) {
                            return Err(Exit::Stop);
                        }
                    }
                    return Ok(value);
                }
                self.ending = Some(Ending::PsramPastEnd {
                    address: addr,
                    write: false,
                });
                return Err(Exit::Stop);
            }
            if flash::IROM.contains(&addr) {
                let (word, shift, mask) = word_of(addr, width);
                if let Some(value) = self.ibus_word(word, cycle.0 + self.wait_cycles, false)? {
                    return Ok((value >> shift) & mask);
                }
            }
        }
        let (word, shift, mask) = word_of(addr, width);
        if let Some(value) = self.memory_word(word) {
            return Ok((value >> shift) & mask);
        }
        if flash::IROM.contains(&addr) || flash::DROM.contains(&addr) {
            self.ending = Some(Ending::UnmappedLoad(addr));
            return Err(Exit::Stop);
        }
        if !PERIPHERALS.contains(&addr) {
            return Err(Exit::Fault(Cause::LoadStoreError));
        }
        self.events.touch(word);
        if let Some(refused) = self.gated(word) {
            if let Some(value) = self.unclocked(word) {
                return Ok((value >> shift) & mask);
            }
            self.ending = Some(Ending::Refused(refused));
            return Err(Exit::Stop);
        }
        if self.rmt_fifo(word) {
            self.ending = Some(Ending::Refused(Refused::Register("RMT", "fifo")));
            return Err(Exit::Stop);
        }
        // No source says what the register reads with its clock off. The technical reference
        // says only that it reads pseudo-random numbers with no entropy source.
        if word == rng::WDEV_RND_REG && !self.rng_clock_on() {
            self.ending = Some(Ending::Refused(Refused::Register("RNG", "clock_off")));
            return Err(Exit::Stop);
        }
        let now = self.stamp(cycle);
        let kept = self.read_kept(now, word);
        if let Some((_at, name, setting)) = self.uart.take_refused() {
            self.ending = Some(Ending::Refused(Refused::Register(name, setting)));
            return Err(Exit::Stop);
        }
        if let Some(index) = uart::Uarts::index(word)
            && word == uart::BASES[index]
        {
            self.uart.pop(index);
        }
        if word == USB_SERIAL_JTAG {
            self.usb.take_received(now);
        }
        if let Some(port) = i2c::index(word & !(BLOCK - 1))
            && word & (BLOCK - 1) == i2c::DATA
        {
            self.i2c[port].take();
        }
        match kept {
            Some(value) => Ok((value >> shift) & mask),
            None if quiet(word) => Ok(0),
            None => self.unkept(now, word, false).map(|()| 0),
        }
    }

    fn store(
        &mut self,
        step: &Step,
        cycle: Cycle,
        addr: u32,
        width: Width,
        value: u32,
    ) -> Result<(), Exit> {
        if let Some(offset) = Self::data_offset(addr, width)? {
            if !self.in_flight[0].is_empty() || !self.in_flight[1].is_empty() {
                let now = self.stamp(cycle);
                if self.in_flight(now, offset, width) {
                    let refused = Refused::Register("GDMA", "buffer_write");
                    self.ending = Some(Ending::Refused(refused));
                    return Err(Exit::Stop);
                }
            }
            self.sram.write(offset, width, value);
            self.code.stored_sram(offset);
            return Ok(());
        }
        if RTC_FAST.contains(&addr) {
            self.rtc_fast.write(addr, width, value);
            self.code.stored_rtc_fast(addr - RTC_FAST.start);
            return Ok(());
        }
        if RTC_SLOW.contains(&addr) {
            self.rtc_slow.write(addr, width, value);
            return Ok(());
        }
        if self.psram.is_some() {
            if flash::DROM.contains(&addr)
                && let Some(phys) = self.flash.as_ref().and_then(|flash| flash.psram_addr(addr))
            {
                if self.spi1.has_busy() {
                    let now = self.clock.tick(cycle).max(self.latest);
                    if self.spi1.is_busy(now) {
                        self.ending = Some(Ending::FlashCommand(FlashRefusal::Busy(None)));
                        return Err(Exit::Stop);
                    }
                }
                if self.spi0_psram_regs().unsupported_mode() {
                    self.ending = Some(Ending::Refused(Refused::Register("SPI0", "psram_mode")));
                    return Err(Exit::Stop);
                }
                let psram = self.psram.as_deref_mut().expect("psram enabled");
                if !psram.dcache_geometry_exists() {
                    self.ending = Some(Ending::Refused(Refused::Register(
                        "EXTMEM",
                        "dcache_geometry",
                    )));
                    return Err(Exit::Stop);
                }
                if (phys as usize) + (width.bytes() as usize) <= psram.size() {
                    let wait = psram.store(phys, width, value, cycle.0 + self.wait_cycles);
                    self.wait_cycles += wait;
                    if psram.has_hits() {
                        let now = self.clock.tick(cycle).max(self.latest);
                        if self.psram_written(now) {
                            return Err(Exit::Stop);
                        }
                    }
                    return Ok(());
                }
                self.ending = Some(Ending::PsramPastEnd {
                    address: addr,
                    write: true,
                });
                return Err(Exit::Stop);
            }
            if flash::IROM.contains(&addr)
                && self
                    .flash
                    .as_ref()
                    .and_then(|flash| flash.psram_addr(addr))
                    .is_some()
            {
                self.ending = Some(Ending::Refused(Refused::Register("EXTMEM", "psram_ibus")));
                return Err(Exit::Stop);
            }
        }
        if !PERIPHERALS.contains(&addr) {
            return Err(Exit::Fault(Cause::LoadStoreError));
        }
        let quiet = self.quiet_store(addr);
        self.events.touch(addr);
        self.store_register(step, cycle, addr, width, value)?;
        if step.other_sleeps && !quiet {
            self.steer(Steer::Wake(step.start));
        }
        Ok(())
    }

    /// Whether the program lets go of the pads it does not hold, those of a PSRAM too, as
    /// `esp_sleep_isolate_digital_gpio` in IDF v5.5.5's `sleep_gpio.c` does right before a deep
    /// sleep that holds the others.
    fn parts_with_pads(&self) -> bool {
        self.word_kept(RTC_CNTL + rtc_io::DIG_ISO) & rtc_io::AUTOHOLD_EN != 0
    }

    /// How the run ends as the flash loses `pad`, or `None` when the flash runs on.
    ///
    /// GPIO27 and GPIO28 are HD and WP, which carry data only when the flash is read on four
    /// lines. On fewer they are its HOLD and WP pins, as `esp32/pins.rs` says. The model starts at
    /// the app, past the bootloader that picks the lines, so it takes them from the app's own
    /// reads through SPI1, which IDF does in the same mode. Before the first it can't tell.
    fn without_flash_pad(&self, pad: u8) -> Option<Ending> {
        let quad_pin = |name| Ending::Refused(Refused::Register(name, "flash_quad_pin"));
        match (pad, self.spi1.lines()) {
            (27, 0..4) => Some(quad_pin("GPIO27")),
            (28, 0) => Some(quad_pin("GPIO28")),
            (28, 1..4) => None,
            _ => Some(Ending::FlashPin(pad)),
        }
    }

    /// As [`Soc::without_flash_pad`], as `pad` turns its input off. GPIO31 is Q, which each read
    /// needs, and GPIO32 is D, which carries data from two lines up.
    fn without_flash_input(&self, pad: u8) -> Option<Ending> {
        match (pad, self.spi1.lines()) {
            (27 | 28, 0 | 4) | (31, _) | (32, 2..) => self.without_flash_pad(pad),
            _ => None,
        }
    }

    /// A store to the peripheral register at `addr`.
    fn store_register(
        &mut self,
        step: &Step,
        cycle: Cycle,
        addr: u32,
        width: Width,
        value: u32,
    ) -> Result<(), Exit> {
        let (word, shift, mask) = word_of(addr, width);
        if let Some(refused) = self.gated(word) {
            self.ending = Some(Ending::Refused(refused));
            return Err(Exit::Stop);
        }
        if self.rmt_fifo(word) {
            self.ending = Some(Ending::Refused(Refused::Register("RMT", "fifo")));
            return Err(Exit::Stop);
        }
        let clock = word == SYSTEM + SYSCLK_CONF || word == SYSTEM + CPU_PER_CONF;
        // The other core's refetched access on a tie can have stamped the cycle after `start`,
        // and a switch at `start` would hold the reported tick until the new clock caught up.
        // `latest` can also be the tick after a halt at `start`, which moves no switch: the other
        // core may still have a step there.
        let at = if clock && step.paired {
            let latest = Tick(self.latest.0.saturating_sub(1));
            step.start.max(self.clock.cycle_after(latest))
        } else {
            cycle
        };
        let now = self.stamp(at);
        let resets = if word == RTC_CNTL + OPTIONS0 {
            (value & mask) << shift
        } else {
            0
        };
        if self.boots_again && resets & SYS_RST != 0 {
            self.ending = Some(Ending::CoreReset);
            return Err(Exit::Stop);
        }
        if !self.boots_again && resets & (SYS_RST | app::PROCPU_RST) != 0 {
            self.ending = Some(Ending::Restart(self.reset_cause()));
            return Err(Exit::Stop);
        }
        let kept = self.read_kept(now, word);
        let value = (kept.unwrap_or(0) & !(mask << shift)) | ((value & mask) << shift);
        let change = match effect(word) {
            Some(Effect::Refuse(bits, ending)) if value & bits != 0 => {
                self.ending = Some(ending);
                return Err(Exit::Stop);
            }
            Some(Effect::FlashPad(pad))
                if let Some(ending) = if value & gpio::MCU_SEL != 0 {
                    self.without_flash_pad(pad)
                } else if value & gpio::FUN_IE == 0 {
                    self.without_flash_input(pad)
                } else {
                    None
                } =>
            {
                self.ending = Some(ending);
                return Err(Exit::Stop);
            }
            Some(Effect::PsramCs) if value & gpio::MCU_SEL != 0 && !self.parts_with_pads() => {
                self.ending = Some(Ending::FlashCommand(FlashRefusal::Pads));
                return Err(Exit::Stop);
            }
            Some(Effect::PsramPad)
                if self.psram.is_some()
                    && !self.parts_with_pads()
                    && kept.is_some_and(|kept| kept & gpio::MCU_SEL == gpio::FUNCTION_4)
                    && value & gpio::MCU_SEL != gpio::FUNCTION_4 =>
            {
                self.ending = Some(Ending::FlashCommand(FlashRefusal::Pads));
                return Err(Exit::Stop);
            }
            Some(Effect::Report(bits)) if kept.map(|kept| kept & bits) != Some(value & bits) => {
                self.report(now, word, value)?
            }
            Some(Effect::Gates)
                if self.gates.reports(word - SYSTEM, value)
                    && !(gates::RESETS.contains(&(word - SYSTEM)) && self.restarting()) =>
            {
                self.report(now, word, value)?
            }
            _ => None,
        };
        if kept.is_none() {
            if quiet(word) {
                return Ok(());
            }
            return self.unkept(now, word, true);
        }
        let base = word & !(BLOCK - 1);
        let pads = matches!(base, GPIO | IO_MUX | SPI2 | SPI3 | RMT)
            || uart::Uarts::index(base).is_some()
            || (base == SYSTEM && gates::OFFSETS.contains(&(word - SYSTEM)))
            || word == USB_SERIAL_JTAG + usb::CONF0
            || (base == RTC_CNTL && self.holds_pads(word, value ^ kept.unwrap_or(0)));
        if !pads {
            // A store to USB Serial/JTAG or to SYSTIMER moves no watchdog, LEDC or I2C event.
            // `esp_timer_get_time` stores to SYSTIMER on every call.
            let usb = base == USB_SERIAL_JTAG;
            let systimer = base == SYSTIMER;
            let armed = (!(usb || systimer) || cfg!(debug_assertions)).then(|| self.armed());
            let app = [
                SYSTEM + app::CONTROL_0,
                RTC_CNTL + OPTIONS0,
                RTC_CNTL + app::SW_CPU_STALL,
            ]
            .contains(&word)
            .then(|| (self.hold(), self.stalled(CoreId::Pro)));
            let resets = if word == RTC_CNTL + OPTIONS0 {
                value & (app::APPCPU_RST | app::PROCPU_RST)
            } else {
                0
            };
            let control_store = word == SYSTEM + app::CONTROL_0;
            let kept = value & !resets;
            let usb_due = self.usb.due(now);
            self.refuse_clock_change(word, kept, now)?;
            let tuned = self.draws.then(|| self.radio.as_deref().map(Radio::tuned));
            self.write_kept(now, word, kept);
            self.claim_spi_streamed(step.core);
            if tuned.is_some_and(|tuned| self.radio.as_deref().map(Radio::tuned) != tuned) {
                self.redraw(now);
            }
            if clock {
                self.switch_clock(at, now);
            }
            if let Some(before) = app {
                self.steer_cores(now, step, before, resets, control_store);
            }
            if self.ending.is_some() {
                return Err(Exit::Stop);
            }
            if let Some(touch) = change {
                Arc::make_mut(&mut self.changes).push((word, touch));
            }
            if let Some(before) = armed {
                let after = self.armed();
                debug_assert!(
                    !usb || after == before,
                    "a USB Serial/JTAG store moved {after:?}"
                );
                debug_assert!(
                    !systimer || after == before,
                    "a SYSTIMER store moved {after:?}"
                );
                for port in 0..2 {
                    if !before.i2c_runs[port] && after.i2c_runs[port] {
                        self.i2c_started[port] = Some(step.core);
                    }
                }
                self.rearmed |= after.deadline != before.deadline
                    || after.ledc != before.ledc
                    || after.mcpwm != before.mcpwm
                    || after.i2c != before.i2c
                    || after.aes != before.aes;
            }
            // Outside the comparison, so a release build, which skips it for USB and SYSTIMER
            // stores, rearms exactly as a debug build does.
            self.rearmed |= self.ledc.has_output() || self.mcpwm.has_output();
            self.rearmed |= self.usb.due(now) != usb_due;
            return Ok(());
        }
        // The other core's late access can have stamped a tick past this store's cycle, and the next
        // store's too. They still land a cycle apart, or a pulse between them would have no length.
        let now = now.max(self.apart[step.core as usize]);
        self.latest = now;
        self.settle_pwm(now);
        self.rmt.settle(now);
        // A UART store routes no pad to LEDC and moves no RMT event.
        let uart = uart::Uarts::index(base).is_some();
        let compared = !uart || cfg!(debug_assertions);
        let rmt_due = compared.then(|| self.rmt.next_event());
        let uart_due = self.uart.next_event(now);
        let usb_due = (base == USB_SERIAL_JTAG).then(|| self.usb.due(now));
        let before = self.image();
        let carried = compared.then(|| self.ledc_pads());
        self.write_kept(now, word, value);
        self.claim_spi_streamed(step.core);
        if self.rmt_pending {
            self.rmt_started = Some(step.core);
            self.rmt_pending = false;
        }
        if self.ending.is_some() {
            return Err(Exit::Stop);
        }
        self.note_pins(now);
        if let Some(touch) = change {
            Arc::make_mut(&mut self.changes).push((word, touch));
        }
        if self.image() != before {
            self.changed = Some(now);
            self.apart[step.core as usize] = Tick(now.0 + self.clock.source.cpu());
        }
        // A UART store moves no pad.
        if !uart {
            self.uart.note_pads(now, &self.gpio);
        }
        if let Some(due) = rmt_due {
            let after = self.rmt.next_event();
            debug_assert!(!uart || after == due, "a UART store moved the RMT event");
            self.rearmed |= after != due;
        }
        if self.uart.next_event(now) != uart_due {
            self.rearmed = true;
        }
        if let Some(due) = usb_due
            && self.usb.due(now) != due
        {
            self.rearmed = true;
        }
        if uart {
            self.uart_started = Some(step.core);
        }
        let Some(carried) = carried else {
            return Ok(());
        };
        let pads = self.ledc_pads();
        debug_assert!(
            !uart || pads == carried,
            "a UART store routed a pad to LEDC"
        );
        for &(pad, channel, inverted) in &pads {
            if let Some(effect) = self.ledc.sent(usize::from(channel))
                && !carried.contains(&(pad, channel, inverted))
            {
                self.duties
                    .push(duty(ledc::Effect { at: now, ..effect }, pad, inverted));
                self.rearmed = true;
            }
        }
        // A pad that took a duty and now carries no channel with one is a plain level again.
        let has_duty = |channel: u8| self.ledc.sent(usize::from(channel)).is_some();
        for &(pad, channel, _) in &carried {
            let kept = pads
                .iter()
                .any(|&(on, channel, _)| on == pad && has_duty(channel));
            if has_duty(channel) && !kept {
                self.duties.push(Duty {
                    at: now,
                    pad,
                    duty: None,
                });
                self.rearmed = true;
            }
        }
        Ok(())
    }

    /// Whether a store that changes `bits` of the RTC_CNTL or RTC_IO register at `word` may move a
    /// pad.
    fn holds_pads(&self, word: u32, bits: u32) -> bool {
        let offset = word - RTC_CNTL;
        let holds = |&(at, held): &(u32, u32)| at == offset && bits & held != 0;
        rtc_io::BLOCK.contains(&offset) || rtc_io::HOLDS.iter().any(holds)
    }

    /// The events a store outside the pads compares before and after itself.
    fn armed(&self) -> Armed {
        Armed {
            deadline: self.watchdogs.deadline(),
            ledc: self.ledc.next(self.clock.source.apb()),
            mcpwm: self.mcpwm.next(),
            i2c_runs: [self.i2c[0].runs(), self.i2c[1].runs()],
            i2c: [self.i2c[0].next_event(), self.i2c[1].next_event()],
            aes: self.aes.next_event(),
        }
    }

    /// Steers the run after a store took the APP CPU's hold and the PRO CPU's stall from `before`,
    /// with `resets` the bits it set that reset a CPU, and `control_store` a write of
    /// `SYSTEM_CORE_1_CONTROL_0_REG`. A `CONTROL_0` store that does not set `RESETING`, while an earlier store already made an
    /// unstarted APP CPU runnable, ends the run too. The release store itself sees no such
    /// cycle and does not end it.
    fn steer_cores(
        &mut self,
        now: Tick,
        step: &Step,
        (hold, stalled): (Hold, bool),
        resets: u32,
        control_store: bool,
    ) {
        let after = self.hold();
        let app = Move::of_app(hold, after, resets & app::APPCPU_RST != 0);
        let pro = Move::of_pro(
            stalled,
            self.stalled(CoreId::Pro),
            resets & app::PROCPU_RST != 0,
        );
        let restarting = self.restarting();
        self.rmt.feed(now, !restarting);
        let later = control_store
            && step.app_released.is_some()
            && !after.resetting()
            && app != Some(Move::Reset);
        if later {
            let refused = Refused::Register("SYSTEM", "app_cpu_without_reset");
            self.ending = Some(Ending::Refused(refused));
            return;
        }
        if let Some(steer) = Steer::of_moves(step.start, pro, app) {
            self.steer(steer);
        }
    }

    fn interrupts(&mut self, core: CoreId, cycle: Cycle) -> u32 {
        let now = self.stamp(cycle);
        let sources = self.sources(now);
        self.matrix.lines(core, sources)
    }

    /// Forgets the next event of every peripheral, at the start of a slice. The pads and the
    /// host's input may have changed since the last one.
    pub(crate) fn forget_events(&mut self) {
        self.events.forget();
    }

    /// The cycle the lines can next change at. Each peripheral's event comes from
    /// [`Events`] while it holds there, and from the peripheral when not.
    fn next_event(&mut self, cycle: Cycle) -> Option<Cycle> {
        let now = self.stamp(cycle);
        self.settle(now);
        #[cfg(debug_assertions)]
        for peripheral in Peripheral::ALL {
            if let Some(kept) = self.events.kept(peripheral, now) {
                let asked = self.ask(peripheral, now);
                assert_eq!(kept, asked, "the kept event of {peripheral:?} at {now:?}");
            }
        }
        let next = match self.events.next(now) {
            Some(next) => next,
            None => self.ask_moved(now),
        };
        Some(self.clock.cycle_after(next?))
    }

    fn ask_moved(&mut self, now: Tick) -> Option<Tick> {
        for peripheral in Peripheral::ALL {
            if self.events.kept(peripheral, now).is_none() {
                let at = self.ask(peripheral, now);
                self.events.keep(peripheral, at);
            }
        }
        self.events.keep_next()
    }

    /// The first tick after `now` at which `peripheral`, settled at `now`, can move a line.
    fn ask(&mut self, peripheral: Peripheral, now: Tick) -> Option<Tick> {
        match peripheral {
            // Their event is the tick they are due, enabled or not.
            Peripheral::Systimer | Peripheral::Timers | Peripheral::Ledc | Peripheral::Aes => {
                self.events.due(peripheral)
            }
            Peripheral::Spi => [self.spi[0].next_event(), self.spi[1].next_event()]
                .into_iter()
                .flatten()
                .min(),
            Peripheral::Usb => self.usb.next_event(now),
            Peripheral::Rmt => self.rmt.next_event(),
            Peripheral::Uart => match self.events.due(peripheral) {
                Some(due) if due <= now => self.uart.next_event(now),
                due => due,
            },
            Peripheral::Pcnt => self.pcnt.next_event(now),
            Peripheral::Sha => self.sha.next_event(),
            Peripheral::Rsa => self.rsa.next_event(),
            // An event no access has settled yet stays next until the run ends.
            Peripheral::I2c => {
                let next = self.i2c.iter().filter_map(I2c::next_event).min();
                next.map(|at| at.max(Tick(now.0 + 1)))
            }
            Peripheral::Radio => self.radio.as_mut().and_then(|radio| radio.next_event(now)),
        }
    }
}

/// Every field, by how two cores that run ahead of each other learn of what it does to RAM or to
/// an interrupt line. A new field does not compile until it has a place here, which
/// `docs/engine/README.md#two-busy-cores` helps to choose.
const _: fn(Soc) = |soc| {
    let Soc {
        // Acts at a cycle `next_event` gives, which ends a stretch. `Peripheral` names each.
        events: _,
        systimer: _,
        watchdogs: _,
        usb: _,
        spi: _,
        aes: _,
        sha: _,
        rsa: _,
        ledc: _,
        pcnt: _,
        rmt: _,
        uart: _,
        i2c: _,
        i2c_armed: _,
        radio: _,
        // Acts only between two runs of the cores, at a cycle `Esp32s3::run_until` ends a run at.
        mcpwm: _,
        sleep: _,
        sar: _,
        // Reads RAM while it sends. `plain_store` guards the buffers.
        in_flight: _,
        // Changes only at an access to a register, which no stretch runs.
        gpio: _,
        gdma: _,
        matrix: _,
        clock: _,
        plain: _,
        stall: _,
        rng: _,
        rsa_pd_ctrl: _,
        gates: _,
        analog: _,
        efuse: _,
        tsens: _,
        app: _,
        calibration: _,
        netted: _,
        netted_mask: _,
        spi_streamed: _,
        in_flight_psram: _,
        sent_from: _,
        // The memory. `plain_store`, `constant` and `code` say what a stretch may do there, and none
        // starts while SPI1 keeps the flash busy.
        sram: _,
        rtc_fast: _,
        rtc_slow: _,
        rom: _,
        flash: _,
        psram: _,
        code: _,
        spi1: _,
        wait_cycles: _,
        // What an access leaves for the end of its slice. A stretch starts with no steer.
        edges: _,
        duties: _,
        unmodeled: _,
        changes: _,
        pending: _,
        changed: _,
        sampled: _,
        reclocked: _,
        rearmed: _,
        first_touch: _,
        change_stop: _,
        unmapped_fetch: _,
        started: _,
        i2c_started: _,
        spi_started: _,
        rmt_started: _,
        rmt_pending: _,
        uart_started: _,
        redrawn: _,
        draws: _,
        sleep_request: _,
        ending: _,
        boots_again: _,
        steer: _,
        // `ran` stamps it as the steps would have.
        latest: _,
        apart: _,
    } = soc;
};

impl Chip for Soc {
    const RAM: usize = SRAM;

    #[inline]
    fn ram_offset(addr: u32, width: Width) -> Result<Option<u32>, Exit> {
        Soc::data_offset(addr, width)
    }

    fn ram(&self) -> &PagedRam {
        &self.sram
    }

    fn ram_mut(&mut self) -> &mut PagedRam {
        &mut self.sram
    }

    #[inline]
    fn plain_store(&self, at: u32, width: Width) -> bool {
        let end = at + width.bytes();
        let sent = |range: &Range<u32>| at < range.end && range.start < end;
        !self.code.fetches_sram(at) && !self.in_flight.iter().flatten().any(sent)
    }

    /// The mask ROM, and flash through either cache window, whose accesses take no time in the
    /// model unless PSRAM lies behind the page or the instruction cache runs. No stretch starts
    /// while the flash is busy, and only a store to a register makes it so.
    fn constant(&self, _: CoreId, addr: u32, width: Width) -> Option<u32> {
        let timed = self.psram.is_some()
            && (self.fetch_timed(addr)
                || (self.flash.as_ref()).is_some_and(|flash| flash.psram_addr(addr).is_some()));
        let rtc = RTC_FAST.contains(&addr) || RTC_SLOW.contains(&addr);
        if timed || rtc {
            return None;
        }
        Some(part(self.memory_word(addr & !3)?, addr, width))
    }

    fn code(&self, core: CoreId, addr: u32) -> Option<u32> {
        if let Some(at) = Self::sram_offset(addr, true) {
            return (self.code.fetches_sram(at)).then(|| self.sram.read(at, Width::Word));
        }
        if flash::IROM.contains(&addr) || rom::ROM.contains(&addr) {
            return self.constant(core, addr, Width::Word);
        }
        None
    }

    fn code_version(&self) -> u64 {
        self.code.version()
    }

    fn on_instruction_bus(addr: u32) -> bool {
        Soc::on_instruction_bus(addr)
    }

    /// The stretch ends where a line can move, which is also where AES writes RAM. A store beside
    /// a transfer that reads RAM stamps its own cycle, which can be the one after its step's
    /// start, so the stretch ends a cycle before the transfer does. The next store then lets go
    /// of the transfer's buffers, in the strict order.
    fn stretch(&mut self, start: Cycle, until: Cycle) -> Option<Stretch> {
        if self.fetch_held() || self.steer.is_some() {
            return None;
        }
        let now = self.stamp(start);
        if self.spi1.is_busy(now) {
            return None;
        }
        let lines = self.lines(start);
        let next = self.next_event(start);
        let mut limit = until.min(next.unwrap_or(until));
        for (spi, reads) in self.spi.iter().zip(&self.in_flight) {
            if !reads.is_empty() {
                let end = spi.busy_through().filter(|&end| now < end)?;
                limit = Cycle(limit.min(self.clock.cycle_after(end)).0 - 1);
            }
        }
        Some(Stretch { limit, lines, next })
    }

    fn lines(&mut self, at: Cycle) -> [u32; 2] {
        let now = self.stamp(at);
        let sources = self.sources(now);
        [CoreId::Pro, CoreId::App].map(|core| self.matrix.lines(core, sources))
    }

    fn ran(&mut self, last: Cycle, stored: Option<Cycle>) {
        self.stamp(last);
        if let Some(stored) = stored
            && self.in_flight.iter().any(|reads| !reads.is_empty())
        {
            self.stamp(stored);
        }
    }

    fn strict_load(&mut self, _: CoreId, now: Cycle, addr: u32, width: Width) -> Option<u32> {
        let value = self.load(now, addr, width).ok();
        value.filter(|_| self.wait_cycles == 0)
    }

    fn strict_fetch(&mut self, _: CoreId, now: Cycle, addr: u32) -> Option<u32> {
        let word = self.fetch(now, addr).ok();
        word.filter(|_| self.wait_cycles == 0)
    }
}

impl CoreBus<'_> {
    /// Stamps the step's start before the first access of a step that did not poll. A poll
    /// stamps that cycle itself, before the instruction fetches, so a later access of this step
    /// must not stamp it again and a clock store must see it already stamped.
    fn stamp_start(&mut self) {
        if self.unstamped {
            self.soc.stamp(self.step.start);
            self.unstamped = false;
        }
    }

    /// Wakes a parked core when an access at `now` reaches its wake. A step's refetch can put its
    /// access a cycle past its start, and what the access settles there shows at once in a poll
    /// that comes later in the order, even one at a cycle before the wake.
    #[inline]
    fn wake_other(&mut self, now: Cycle) {
        if now >= self.step.other_wakes {
            self.soc.steer(Steer::Wake(self.step.start));
        }
    }

    /// The start of the slice's last step. A step that kept its lines and made no access has
    /// not stamped it, so this stamps it now. The other core's next access then finds the tick
    /// it found when every step polled.
    pub(crate) fn last_start(mut self) -> Cycle {
        self.stamp_start();
        self.step.start
    }
}

impl Bus for CoreBus<'_> {
    fn instruction_bus(&self, addr: u32) -> bool {
        Soc::on_instruction_bus(addr)
    }

    fn fetch(&mut self, now: Cycle, addr: u32) -> Result<u32, Exit> {
        self.soc.fetch(now, addr)
    }

    fn fetch_timed(&self, addr: u32) -> bool {
        self.soc.fetch_timed(addr)
    }

    fn load(&mut self, now: Cycle, addr: u32, width: Width) -> Result<u32, Exit> {
        self.stamp_start();
        self.wake_other(now);
        self.soc.load(now, addr, width)
    }

    /// A store to the word the other core spins on, or one that moves the code version, wakes
    /// that core, which would read the word or fetch its next op after this step.
    fn store(&mut self, now: Cycle, addr: u32, width: Width, value: u32) -> Result<(), Exit> {
        self.stamp_start();
        self.wake_other(now);
        if self.step.watched.is_none() {
            return self.soc.store(&self.step, now, addr, width, value);
        }
        let version = self.soc.code.version();
        let stored = self.soc.store(&self.step, now, addr, width, value);
        if self.step.watches(addr) || self.soc.code.version() != version {
            self.soc.steer(Steer::Wake(self.step.start));
        }
        stored
    }

    /// The poll that opens a step whose lines may have changed, so it marks the step's start.
    fn interrupts(&mut self, now: Cycle) -> u32 {
        self.step.start = now;
        self.unstamped = false;
        self.soc.interrupts(self.step.core, now)
    }

    fn begin_step(&mut self, now: Cycle) {
        self.step.start = now;
        self.unstamped = true;
    }

    /// A store to the word the other core spins on ends a straight run, so this core returns
    /// before its next step and the other core wakes first.
    fn access_moves_lines(&self, addr: u32) -> bool {
        (Soc::access_moves_lines(addr) && !self.soc.quiet_store(addr)) || self.step.watches(addr)
    }

    fn load_moves_lines(&self, addr: u32) -> bool {
        Soc::load_moves_lines(addr)
    }

    fn next_event(&mut self, now: Cycle) -> Option<Cycle> {
        self.stamp_start();
        self.soc.next_event(now)
    }

    fn yields(&self) -> bool {
        self.soc.steer.is_some()
    }

    fn code_version(&self) -> Option<u64> {
        Some(self.soc.code.version())
    }

    /// SRAM changes only by a store, a DMA write that an event or a run's end lands, or a
    /// loader between runs, and a load from it has no side effect.
    fn ram_word(&self, addr: u32) -> Option<u32> {
        let offset = Soc::sram_offset(addr, false)?;
        Some(self.soc.sram.read(offset, Width::Word))
    }

    /// SRAM, the ROM, and flash while no program or erase runs in it, which only a store starts.
    /// With PSRAM the caches in front of the flash window take time, so its words are left out.
    fn steady_word(&self, now: Cycle, addr: u32) -> bool {
        if flash::IROM.contains(&addr) || flash::DROM.contains(&addr) {
            let now = self.soc.clock.tick(now).max(self.soc.latest);
            return self.soc.psram.is_none() && !self.soc.spi1.is_busy(now);
        }
        Soc::sram_offset(addr, false).is_some() || self.soc.rom_word(addr).is_some()
    }

    fn fetch_held(&self) -> bool {
        self.soc.fetch_held()
    }

    #[inline]
    fn take_wait_cycles(&mut self) -> u64 {
        std::mem::take(&mut self.soc.wait_cycles)
    }

    #[inline]
    fn tracks_load(&self, addr: u32) -> bool {
        let w = addr & !3;
        (w == GPIO + 0x3c || w == GPIO + 0x40)
            && self.soc.gpio.has_unread(usize::from(w == GPIO + 0x40))
    }

    fn note_kept(&mut self, now: Cycle, addr: u32, kept: u32) {
        let tick = self.soc.stamp(now);
        self.soc
            .gpio
            .note_in_read(tick, usize::from((addr & !3) == GPIO + 0x40), kept);
    }

    fn peek_word(&self, addr: u32) -> Option<u32> {
        Soc::sram_offset(addr, true)
            .or_else(|| Soc::sram_offset(addr, false))
            .map(|offset| self.soc.sram.read(offset, Width::Word))
            .or_else(|| self.soc.memory_word(addr))
    }
}
