//! SPI2 and SPI3, the general-purpose SPI hosts IDF calls GPSPI2 and GPSPI3, as masters: the
//! firmware writes up to 64 bytes into `SPI_W0` to `SPI_W15`, or points a GDMA channel at them
//! with `SPI_DMA_TX_ENA` set, and sets `SPI_USR`, and the host sends a command phase, an address
//! phase and the data on one, two or four lanes. With `SPI_USR_MISO` it reads up to 64 bytes on
//! MISO into `SPI_W0` on: in a read phase after the data, or with `SPI_DOUTDIN` one byte beside
//! each byte it sends, on one lane. The read is `SPI_MS_DATA_BITLEN` long, as the data is. The
//! target's bytes come at the transfer's end, before the firmware can read `SPI_USR` as 0.
//!
//! A transfer whose lines take it whole is one [`Transfer`], with the phases and the data as the
//! registers set them when `SPI_USR` was written, and the pads its signals had then, through the
//! GPIO matrix or, for SPI2, past it by a pad's IO_MUX function. It lasts its clocks at the rate
//! `SPI_CLOCK` and the `SPI_CLK_GATE` source give. Until it ends `SPI_USR` reads 1, and at its end
//! `SPI_TRANS_DONE_INT_RAW` sets. Its interrupt line is that bit and `SPI_TRANS_DONE_INT_ENA`. A
//! write of `SPI_USR` while one runs starts nothing. `SPI_CS_KEEP_ACTIVE` leaves CS asserted after
//! it, which the transfer records.
//!
//! Any other transfer on one lane goes out on its pads, in all four modes, and reads MISO there.
//! CS falls at the store that starts it and rises at its end, [`Shift`] says when the lines move in
//! between, and MISO is read at the middle edge of each clock, the one the mode names. MOSI keeps
//! its last level through a read. No source says when CS moves, or that with
//! `SPI_CS_KEEP_ACTIVE` it stays low until a transfer without it ends, so those are guesses.
//!
//! Otherwise the pads carry the signals' idle levels for as long as they are routed: CS
//! deasserted, SCLK at `SPI_CK_IDLE_EDGE`, and each data line at its `SPI_*_POL` bit. A setting
//! the model does not run, such as a dummy phase, or a register written since the last
//! `SPI_UPDATE`, refuses the transfer with a [`Setting`]. The registers come from IDF's
//! `soc/esp32s3/register/soc/spi_reg.h`.
//!
//! A store of `SPI_USR` and `SPI_UPDATE` together starts the transfer with the registers it
//! syncs. The manual does not say so. LovyanGFX and M5GFX start every transfer that way on boards.
//!
//! With `SPI_USR_CONF`, SPI2 sends a configurable segmented transfer (ESP32-S3 TRM v1.8
//! §30.5.8.5): the DMA's list holds a CONF buffer and then the data of each segment. The model
//! runs one that only sends data, at one clock, on the same lanes and with no CS of SPI2's own,
//! as one [`Transfer`] that lasts all its segments and the CONF states between them. Any other
//! is refused.

use std::collections::VecDeque;

use orbe_model::Miso;

use super::clock::{TICK_HZ, Tick, XTAL};
use super::gpio::Gpio;
use crate::shift::{Shift, clock_parts};

/// `SPI_CMD`, whose `SPI_USR` software waits on.
pub(crate) const CMD: u32 = 0x00;
const ADDR: u32 = 0x04;
const CTRL: u32 = 0x08;
const CLOCK: u32 = 0x0c;
const USER: u32 = 0x10;
const USER1: u32 = 0x14;
const USER2: u32 = 0x18;
const MS_DLEN: u32 = 0x1c;
const MISC: u32 = 0x20;
const DOUT_MODE: u32 = 0x2c;
const DMA_CONF: u32 = 0x30;
const DMA_INT_ENA: u32 = 0x34;
const DMA_INT_CLR: u32 = 0x38;
const DMA_INT_RAW: u32 = 0x3c;
const DMA_INT_ST: u32 = 0x40;
const DMA_INT_SET: u32 = 0x44;
const W0: u32 = 0x98;
const W15: u32 = 0xd4;
const SLAVE: u32 = 0xe0;
const CLK_GATE: u32 = 0xe8;
const DATE: u32 = 0xf0;

const USR: u32 = 1 << 24;
const UPDATE: u32 = 1 << 23;

const WR_BIT_ORDER: u32 = 0x3 << 25;
const RD_BIT_ORDER: u32 = 0x3 << 23;
const WP_POL: u32 = 1 << 21;
const HOLD_POL: u32 = 1 << 20;
const D_POL: u32 = 1 << 19;
const Q_POL: u32 = 1 << 18;
const FREAD_OCT: u32 = 1 << 16;
const FREAD_QUAD: u32 = 1 << 15;
const FREAD_DUAL: u32 = 1 << 14;
const FCMD_OCT: u32 = 1 << 10;
const FCMD_QUAD: u32 = 1 << 9;
const FCMD_DUAL: u32 = 1 << 8;
const FADDR_OCT: u32 = 1 << 7;
const FADDR_QUAD: u32 = 1 << 6;
const FADDR_DUAL: u32 = 1 << 5;

const CLK_EQU_SYSCLK: u32 = 1 << 31;

const USR_COMMAND: u32 = 1 << 31;
const USR_ADDR: u32 = 1 << 30;
const USR_DUMMY: u32 = 1 << 29;
const USR_MISO: u32 = 1 << 28;
const USR_MOSI: u32 = 1 << 27;
const USR_MOSI_HIGHPART: u32 = 1 << 25;
const USR_MISO_HIGHPART: u32 = 1 << 24;
/// Another segment follows this one.
const USR_CONF_NXT: u32 = 1 << 15;
const SIO: u32 = 1 << 17;
const FWRITE_OCT: u32 = 1 << 14;
const FWRITE_QUAD: u32 = 1 << 13;
const FWRITE_DUAL: u32 = 1 << 12;
const CK_OUT_EDGE: u32 = 1 << 9;
const CS_SETUP: u32 = 1 << 7;
const CS_HOLD: u32 = 1 << 6;
const OPI_MODE: u32 = 1 << 4;
const QPI_MODE: u32 = 1 << 3;
const DOUTDIN: u32 = 1 << 0;

const CS_KEEP_ACTIVE: u32 = 1 << 30;
const CK_IDLE_EDGE: u32 = 1 << 29;
const DTR: u32 = 0xf << 16;
const MASTER_CS0_POL: u32 = 1 << 7;
const CS0_DIS: u32 = 1 << 0;

const DMA_TX_ENA: u32 = 1 << 28;
const DMA_RX_ENA: u32 = 1 << 27;
/// `SPI_DMA_AFIFO_RST`, `SPI_BUF_AFIFO_RST` and `SPI_RX_AFIFO_RST`, which read 0.
const AFIFO_RST: u32 = 0x7 << 29;
/// `SPI_DMA_INFIFO_FULL` and `SPI_DMA_OUTFIFO_EMPTY`, which read 1.
const FIFO_STATUS: u32 = 0x3;

const USR_CONF: u32 = 1 << 28;
/// `SPI_DMA_SEG_MAGIC_VALUE`, which the top four bits of each CONF buffer's first word match.
const SEG_MAGIC_SHIFT: u32 = 22;
/// The registers bits 0 to 10 of a CONF buffer's first word load, `SPI_ADDR` to `SPI_DOUT_MODE`
/// (Table 30.5-11). Bits 11 to 13 load the DMA's registers, which the model does not run.
const CONF_REGS: u32 = 11;
const CONF_OTHERS: u32 = 0x7 << CONF_REGS;
const SLAVE_MODE: u32 = 1 << 26;
const MST_CLK_SEL: u32 = 1 << 2;
const MST_CLK_ACTIVE: u32 = 1 << 1;
const CLK_EN: u32 = 1 << 0;

/// `SPI_TRANS_DONE_INT_*`, the one interrupt each host raises here.
pub(crate) const TRANS_DONE: u32 = 1 << 12;
/// `SPI_DMA_SEG_TRANS_DONE_INT_RAW`, at the end of a segmented transfer.
const SEG_TRANS_DONE: u32 = 1 << 13;

/// Base addresses of SPI2 and SPI3 (`DR_REG_SPI2_BASE`, `DR_REG_SPI3_BASE`).
pub(crate) const SPI2: u32 = 0x6002_4000;
pub(crate) const SPI3: u32 = 0x6002_5000;
pub(crate) const BASES: [u32; 2] = [SPI2, SPI3];
pub(crate) const NAMES: [&str; 2] = ["SPI2", "SPI3"];
/// `GDMA_PERI_OUT_SEL` values for SPI2 and SPI3 (`SOC_GDMA_TRIG_PERIPH_SPI2`, `..._SPI3`).
pub(crate) const DMA_PERIPHERALS: [u32; 2] = [super::gdma::SPI2, super::gdma::SPI3];

/// Port index for the peripheral block base `base`, or `None` when `base` is not an SPI host.
pub(crate) fn index(base: u32) -> Option<usize> {
    BASES.iter().position(|&b| b == base)
}

/// The GPIO matrix signals of one SPI host: CS0, CLK, and data lines D0 to D3 (MOSI, MISO, WP,
/// HD), from IDF's `soc/esp32s3/include/soc/gpio_sig_map.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Signals {
    cs0: u16,
    /// CS1 on, CS5 the last of SPI2 and CS2 of SPI3.
    cs1_on: &'static [u16],
    clk: u16,
    lanes: [u16; 4],
}

/// Output signal numbers for SPI2 (`FSPICLK`) and SPI3 (`SPI3_CLK`).
pub(crate) const CLOCKS: [u16; 2] = [SIGNALS[0].clk, SIGNALS[1].clk];

const SIGNALS: [Signals; 2] = [
    // SPI2 (FSPI): FSPICS0, FSPICLK, FSPID, FSPIQ, FSPIWP, FSPIHD.
    Signals {
        cs0: 110,
        cs1_on: &[111, 112, 113, 114, 115],
        clk: 101,
        lanes: [103, 102, 105, 104],
    },
    // SPI3 (HSPI): SPI3_CS0, SPI3_CLK, SPI3_D, SPI3_Q, SPI3_WP, SPI3_HD.
    Signals {
        cs0: 71,
        cs1_on: &[72, 127],
        clk: 66,
        lanes: [68, 67, 70, 69],
    },
];

/// `PLL_F80M`, the clock `SPI_MST_CLK_SEL` 1 picks. 0 picks the crystal.
const PLL_F80M: u64 = 80_000_000;
const XTAL_HZ: u64 = TICK_HZ / XTAL;

const BUFFER: usize = 64;
/// The bits `SPI_MS_DATA_BITLEN` can count, 2^18.
const DMA_BITS: u32 = 1 << 18;

/// The registers `SPI_UPDATE` carries into SPI2's own clock domain, `SPI_ADDR` to
/// `SPI_DOUT_MODE`, by offset over 4. They are the ones IDF's `spi_ll.h` has a segment's CONF
/// phase reload.
const SYNCED: std::ops::RangeInclusive<usize> = (ADDR / 4) as usize..=(DOUT_MODE / 4) as usize;

/// A setting of SPI2 that the model does not run. A transfer started with one ends the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// `SPI_SLAVE_MODE`.
    Slave,
    /// `SPI_DMA_RX_ENA`, or `SPI_USR_CONF` on SPI3, which has no segmented transfers.
    Dma,
    /// A segmented transfer with a segment that does more than send data as the first does, or
    /// a CONF buffer with another magic value.
    Segment,
    /// `SPI_DMA_TX_ENA` with no GDMA OUT channel started on SPI2, or more than one.
    DmaLink,
    /// A GDMA descriptor outside the data-bus SRAM, a buffer outside it and outside external
    /// RAM, one the owner check refuses, or a list that goes round a loop with no `suc_eof`.
    DmaDescriptor,
    /// A GDMA buffer in external RAM that no PSRAM page backs: no PSRAM, an MMU entry that maps
    /// none, or one past its end.
    DmaExternal,
    /// A GDMA buffer in external RAM that the EDMA permission registers bar the peripheral from
    /// reading, whose reject interrupt the model does not raise.
    DmaPermission,
    /// A GDMA buffer in external RAM read with the reserved `GDMA_OUT_EXT_MEM_BK_SIZE_CHn` 3.
    DmaBlockSize,
    /// A GDMA descriptor list that holds fewer bytes than the data phase sends.
    DmaLength,
    /// GDMA fell behind a transfer it sends from PSRAM: a burst reached the FIFO after SPI2
    /// needed its first byte. ESP-IDF's driver reports the underflow at the transfer's end, and
    /// the model does not say what SPI2 sends after one, so the run ends there.
    DmaUnderflow,
    /// A nonzero `SPI_WR_BIT_ORDER`, or `SPI_RD_BIT_ORDER` on a read.
    LsbFirst,
    /// `SPI_QPI_MODE`.
    Qpi,
    /// `SPI_OPI_MODE` or an octal phase.
    Octal,
    /// One of `SPI_*_DTR_EN`.
    Dtr,
    /// `SPI_USR_DUMMY`.
    Dummy,
    /// `SPI_USR_MISO` with `SPI_FREAD_DUAL` or `SPI_FREAD_QUAD`, a read on more than one lane.
    Read,
    /// `SPI_USR_MOSI_HIGHPART` or `SPI_USR_MISO_HIGHPART`.
    HighPart,
    /// `SPI_SIO`, MOSI and MISO on one line, in full duplex.
    ThreeLine,
    /// `SPI_DOUTDIN` with the data on more than one lane.
    FullDuplex,
    /// `SPI_CK_OUT_EDGE`, modes 1 and 2, on lines whose parts take transfers whole alone.
    ClockMode,
    /// `SPI_CS0_DIS`.
    CsDisabled,
    /// A data length that is not whole bytes, or more than the 64-byte buffer without DMA or
    /// with a read.
    DataLength,
    /// `SPI_CLK_EN` or `SPI_MST_CLK_ACTIVE` clear, or on its pads `SPI_CLKCNT_H` the same as
    /// `SPI_CLKCNT_L`, so SPI2 has no clock.
    ClockOff,
    /// A register of [`SYNCED`] that differs from its value at the last `SPI_UPDATE`.
    Unsynced,
}

impl Setting {
    pub fn name(self) -> &'static str {
        match self {
            Setting::Slave => "slave",
            Setting::Dma => "dma",
            Setting::Segment => "segment",
            Setting::DmaLink => "dma_link",
            Setting::DmaDescriptor => "dma_descriptor",
            Setting::DmaExternal => "dma_external",
            Setting::DmaPermission => "dma_permission",
            Setting::DmaBlockSize => "dma_block_size",
            Setting::DmaLength => "dma_length",
            Setting::DmaUnderflow => "dma_underflow",
            Setting::LsbFirst => "lsb_first",
            Setting::Qpi => "qpi",
            Setting::Octal => "octal",
            Setting::Dtr => "dtr",
            Setting::Dummy => "dummy",
            Setting::Read => "read",
            Setting::HighPart => "high_part",
            Setting::ThreeLine => "three_line",
            Setting::FullDuplex => "full_duplex",
            Setting::ClockMode => "clock_mode",
            Setting::CsDisabled => "cs_disabled",
            Setting::DataLength => "data_length",
            Setting::ClockOff => "clock_off",
            Setting::Unsynced => "unsynced",
        }
    }
}

/// One phase before the data: `bits` bits of `value`, most significant first, on `lanes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    pub bits: u8,
    pub lanes: u8,
    pub value: u32,
}

/// The pads the GPIO matrix or IO_MUX gave SPI2's signals when a transfer started. `None` for a
/// signal no pad carried.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pads {
    pub cs: Option<u8>,
    pub sclk: Option<u8>,
    /// D0 to D3. On a read D1 is the pad `FSPIQ`'s input reads, and on one that also sends on D1
    /// it is that pad only when the output is on it too. With `SPI_SIO` it is D0's pad.
    pub data: [Option<u8>; 4],
}

/// One SPI2 or SPI3 transfer as its registers set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    /// The host that sent it, `"SPI2"` or `"SPI3"`.
    pub peripheral: &'static str,
    /// The tick `SPI_USR` was written.
    pub start: Tick,
    /// The tick its first clock begins, once `SPI_CS_SETUP_TIME` is over.
    pub first: Tick,
    /// The tick its last clock ends, rounded up to a CPU cycle, from which `SPI_USR` reads 0.
    pub end: Tick,
    /// The command phase, then the address phase, each when enabled.
    pub phases: Vec<Phase>,
    /// The data's lanes.
    pub lanes: u8,
    pub data: Vec<u8>,
    /// What it reads on MISO into `SPI_W0` on.
    pub miso: Miso,
    pub clock_hz: u32,
    /// Whether CS stays asserted after it.
    pub held: bool,
    pub pads: Pads,
}

/// When a transfer's data goes out on the wire: its first byte at `data`, and each next one
/// `ticks_per_byte` later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wire {
    /// The transfer's own start and end, and its bytes of data.
    pub(crate) start: Tick,
    pub(crate) end: Tick,
    pub(crate) bytes: u32,
    pub(crate) data: Tick,
    pub(crate) ticks_per_byte: u64,
}

/// A transfer that goes out on its pads.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wave {
    sent: Transfer,
    shift: Shift,
    /// The clocks it sends a bit in, from the first one on.
    sends: u64,
    /// The tick through which its pads have moved.
    at: Tick,
    /// The level of MISO since it last changed.
    miso: bool,
}

impl Wave {
    /// The level of MOSI in clock `n`, which keeps the last one where it sends nothing.
    fn mosi(&self, n: u64) -> bool {
        let mut n = n.min(self.sends - 1);
        for phase in &self.sent.phases {
            let bits = u64::from(phase.bits);
            if n < bits {
                return phase.value >> (bits - 1 - n) & 1 != 0;
            }
            n -= bits;
        }
        self.sent.data[(n / 8) as usize] >> (7 - n % 8) & 1 != 0
    }

    /// The levels of SCLK and MOSI, which is at `rests` before the first clock.
    fn lines(&self, rests: bool) -> [bool; 2] {
        let mosi = |n| if self.sends == 0 { rests } else { self.mosi(n) };
        self.shift.lines(self.at, rests, mosi)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spi {
    /// 0 for SPI2, 1 for SPI3.
    port: usize,
    /// The registers from `SPI_CMD` to `SPI_DATE`, by offset over 4.
    regs: [u32; 61],
    /// The registers of [`SYNCED`] as the last `SPI_UPDATE` left them.
    synced: [u32; 11],
    /// `SPI_TRANS_DONE_INT_RAW` comes due at this tick, the last transfer's end. An access at
    /// or after it sets the bit.
    done_at: Option<Tick>,
    /// The transfers started and not yet taken, in the order they started.
    transfers: VecDeque<Transfer>,
    /// The transfer that goes out on its pads, until they are back at their idle levels.
    wave: Option<Wave>,
    /// What the last such transfer read, until it ends.
    read: Vec<u8>,
    /// Its CS stays asserted.
    keeps_cs: bool,
    /// The wire timing of the last transfer started.
    wire: Option<Wire>,
    /// The last transfer that used D1 sent on it, and did not read it.
    drives_d1: bool,
    /// Where each CONF buffer of the last transfer lies in the bytes its DMA list held, and how
    /// long it is.
    confs: Vec<(u32, u32)>,
}

impl Spi {
    pub(crate) fn new(port: usize) -> Spi {
        let mut regs = [0; 61];
        for (offset, value) in [
            (CTRL, WP_POL | HOLD_POL | D_POL | Q_POL),
            (CLOCK, 0x8000_3043),
            (USER, USR_COMMAND | CS_SETUP | CS_HOLD),
            (USER1, 0xb841_0007),
            (USER2, 0x7800_0000),
            (MISC, 0x3e),
            (SLAVE, 0x0280_0000),
            (DATE, 0x0210_1190),
        ] {
            regs[(offset / 4) as usize] = value;
        }
        let mut synced = [0; 11];
        synced.copy_from_slice(&regs[SYNCED]);
        Spi {
            port,
            regs,
            synced,
            done_at: None,
            transfers: VecDeque::new(),
            wave: None,
            read: Vec::new(),
            keeps_cs: false,
            wire: None,
            drives_d1: false,
            confs: Vec::new(),
        }
    }

    fn kept(offset: u32) -> bool {
        matches!(offset, CMD..=DMA_INT_SET | W0..=W15 | SLAVE..=CLK_GATE | DATE)
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[(offset / 4) as usize]
    }

    /// Sets `SPI_TRANS_DONE_INT_RAW` once the last transfer has ended by `now`.
    fn settle(&mut self, now: Tick) {
        if self.done_at.is_some_and(|at| at <= now) {
            self.hear_to(now);
            let read = std::mem::take(&mut self.read);
            self.answered(&read);
            let segmented = if self.confs.is_empty() {
                0
            } else {
                SEG_TRANS_DONE
            };
            self.regs[(DMA_INT_RAW / 4) as usize] |= TRANS_DONE | segmented;
            self.done_at = None;
        }
    }

    /// Puts the registers back to power-on and drops a pending transfer-done bit. The transfers
    /// sent stay to be taken.
    pub(crate) fn reset(&mut self) {
        let transfers = std::mem::take(&mut self.transfers);
        *self = Spi {
            transfers,
            ..Spi::new(self.port)
        };
    }

    /// Whether a transfer runs at `now`.
    pub(crate) fn busy(&self, now: Tick) -> bool {
        self.busy_through().is_some_and(|end| now < end)
    }

    /// The end of the last transfer.
    pub(crate) fn busy_through(&self) -> Option<Tick> {
        let wave = self.wave.as_ref().map(|wave| wave.shift.end);
        wave.or(self.transfers.back().map(|last| last.end))
    }

    /// The tick its pads move next, for a transfer that goes out on them.
    pub(crate) fn next_edge(&self) -> Option<Tick> {
        self.wave.as_ref().map(|wave| wave.shift.edge(wave.at))
    }

    /// Moves its pads as they are at `at`, a tick [`Spi::next_edge`] gave.
    pub(crate) fn take_edge(&mut self, at: Tick) {
        let Some(wave) = &mut self.wave else {
            return;
        };
        wave.at = at;
        if at >= wave.shift.end {
            self.hear_to(at);
            self.wave = None;
        }
    }

    /// Reads MISO through `now`, at the level it has been at.
    fn hear_to(&mut self, now: Tick) {
        if let Some(wave) = &mut self.wave {
            wave.shift.sample(now, wave.miso);
            self.read.append(&mut wave.shift.got);
        }
    }

    /// Takes the level of MISO from `now` on.
    pub(crate) fn note_miso(&mut self, now: Tick, gpio: &Gpio) {
        if let Some(wave) = &mut self.wave {
            let miso = gpio.input(SIGNALS[self.port].lanes[1]).unwrap_or(false);
            if miso != wave.miso {
                wave.shift.sample(now, wave.miso);
                wave.miso = miso;
            }
        }
    }

    /// The register at `offset` at `now`, or `None` for one the model does not keep.
    pub(crate) fn read(&mut self, now: Tick, offset: u32) -> Option<u32> {
        if !Self::kept(offset) {
            return None;
        }
        self.settle(now);
        let value = self.reg(offset);
        Some(match offset {
            CMD => (value & !(USR | UPDATE)) | if self.busy(now) { USR } else { 0 },
            DMA_CONF => (value & !AFIFO_RST) | FIFO_STATUS,
            DMA_INT_CLR | DMA_INT_SET => 0,
            DMA_INT_ST => self.reg(DMA_INT_RAW) & self.reg(DMA_INT_ENA),
            _ => value,
        })
    }

    /// Writes the register at `offset` at `now`. A write of `SPI_USR` starts a transfer, with
    /// its pads as `gpio` routes them and, with `SPI_DMA_TX_ENA`, the bytes `dma` gives for
    /// its data length, or for `None` those left in its list, unless one runs. `Ok(true)` when it
    /// started one, and the setting that refused it otherwise, which leaves every register as it
    /// was. A write of `SPI_UPDATE` syncs the registers, before any start in the same write.
    pub(crate) fn write(
        &mut self,
        now: Tick,
        cpu: u64,
        offset: u32,
        value: u32,
        gpio: &Gpio,
        dma: impl FnOnce(Option<usize>) -> Result<Vec<u8>, Setting>,
    ) -> Result<bool, Setting> {
        debug_assert!(Self::kept(offset), "{offset:#x} is kept");
        self.settle(now);
        let start = offset == CMD && value & USR != 0 && !self.busy(now);
        let update = offset == CMD && value & UPDATE != 0;
        if start {
            if !update && self.regs[SYNCED] != self.synced {
                return Err(self.refused(gpio).unwrap_or(Setting::Unsynced));
            }
            let segmented = self.port == 0 && self.reg(SLAVE) & USR_CONF != 0;
            let (transfer, wire) = if segmented {
                self.segments(now, cpu, gpio, dma)?
            } else {
                let sent = self.transfer(now, cpu, gpio, dma)?;
                self.confs.clear();
                sent
            };
            let wave = match self.whole(gpio) {
                true => None,
                false => Some(self.wave(&transfer, &wire, gpio)?),
            };
            self.done_at = Some(transfer.end);
            self.wire = Some(Wire {
                start: transfer.start,
                end: transfer.end,
                bytes: transfer.data.len() as u32,
                ..wire
            });
            let lanes = (transfer.phases.iter()).map(|phase| phase.lanes);
            if transfer.miso != Miso::None {
                self.drives_d1 = false;
            } else if lanes.chain([transfer.lanes]).any(|lanes| lanes > 1) {
                self.drives_d1 = true;
            }
            self.keeps_cs = wave.is_some() && transfer.held;
            match wave {
                Some(_) => self.wave = wave,
                None => self.transfers.push_back(transfer),
            }
        }
        let reg = &mut self.regs[(offset / 4) as usize];
        match offset {
            CMD => *reg = value & !(USR | UPDATE),
            DMA_INT_CLR => self.regs[(DMA_INT_RAW / 4) as usize] &= !value,
            DMA_INT_RAW => *reg &= !value,
            DMA_INT_SET => self.regs[(DMA_INT_RAW / 4) as usize] |= value,
            DMA_INT_ST => {}
            DMA_CONF => *reg = value & !(AFIFO_RST | FIFO_STATUS),
            _ => *reg = value,
        }
        if update || start {
            self.synced.copy_from_slice(&self.regs[SYNCED]);
        }
        Ok(start)
    }

    /// Whether a chip select past CS0, whose lines the model does not run, is on and has a pad.
    /// ESP-IDF leaves CS5 on with no pad for a device whose CS the firmware drives itself.
    fn selects_on_a_pad(&self, gpio: &Gpio) -> bool {
        let misc = self.reg(MISC);
        (SIGNALS[self.port].cs1_on.iter())
            .enumerate()
            .any(|(k, &signal)| misc & CS0_DIS << (k + 1) == 0 && gpio.selected(signal))
    }

    /// Whether the next transfer goes out whole. One does when each line it uses takes it so, or
    /// when it could not go by its edges: to a part that reads none, on more than one lane, as
    /// segments, or with a read on the line it sends on.
    fn whole(&self, gpio: &Gpio) -> bool {
        let (ctrl, user, misc) = (self.reg(CTRL), self.reg(USER), self.reg(MISC));
        let (signals, whole) = (SIGNALS[self.port], gpio.whole);
        let on = |pads: u64, pad: Option<u8>| pad.is_none_or(|pad| pads >> pad & 1 != 0);
        let clock = gpio.routed(signals.clk);
        let reads = user & USR_MISO != 0;
        let lanes = ctrl & (FCMD_DUAL | FCMD_QUAD | FADDR_DUAL | FADDR_QUAD) != 0
            || user & (FWRITE_DUAL | FWRITE_QUAD) != 0;
        clock.is_some_and(|pad| whole.only >> pad & 1 != 0)
            || lanes
            || reads && user & SIO != 0
            || self.reg(SLAVE) & USR_CONF != 0
            || user & CK_OUT_EDGE == 0
                && on(whole.clock, clock)
                && on(whole.data, gpio.routed(signals.lanes[0]))
                && (misc & CS0_DIS != 0 || on(whole.cs, gpio.routed(signals.cs0)))
                && (!reads || on(whole.miso, gpio.reads(signals.lanes[1])))
    }

    /// `sent`, of the timing `wire`, on its pads.
    fn wave(&self, sent: &Transfer, wire: &Wire, gpio: &Gpio) -> Result<Wave, Setting> {
        let user = self.reg(USER);
        let clock = self.reg(CLOCK);
        let (parts, high) = match clock & CLK_EQU_SYSCLK {
            0 => clock_parts(clock),
            _ => (2, 1),
        };
        if high == 0 {
            return Err(Setting::ClockOff);
        }
        let heads: u64 = sent.phases.iter().map(|phase| u64::from(phase.bits)).sum();
        let sends = heads + 8 * sent.data.len() as u64;
        let reads = match sent.miso {
            Miso::None => sends..sends,
            Miso::Duplex => heads..sends,
            Miso::Read(bytes) => sends..sends + 8 * u64::from(bytes),
        };
        let period = wire.ticks_per_byte / 8;
        let high = period * high / parts;
        let starts = user & CK_OUT_EDGE != 0;
        let part = if starts { high } else { period - high };
        let shift = Shift {
            begin: sent.start,
            first: sent.first,
            end: sent.end,
            period,
            part,
            starts,
            idle: self.reg(MISC) & CK_IDLE_EDGE != 0,
            clocks: reads.end,
            reads,
            lsb_first: false,
            early: period - part,
            got: Vec::new(),
            bits: 0,
        };
        Ok(Wave {
            at: sent.start,
            sent: sent.clone(),
            shift,
            sends,
            miso: gpio.input(SIGNALS[self.port].lanes[1]).unwrap_or(false),
        })
    }

    fn refused(&self, gpio: &Gpio) -> Option<Setting> {
        let (ctrl, user, misc) = (self.reg(CTRL), self.reg(USER), self.reg(MISC));
        let data_bits = (self.reg(MS_DLEN) & 0x3ffff) + 1;
        let clocked = CLK_EN | MST_CLK_ACTIVE;
        let reads = user & USR_MISO != 0;
        [
            (self.reg(SLAVE) & SLAVE_MODE != 0, Setting::Slave),
            (
                self.reg(DMA_CONF) & DMA_RX_ENA != 0 || self.reg(SLAVE) & USR_CONF != 0,
                Setting::Dma,
            ),
            (
                ctrl & WR_BIT_ORDER != 0 || reads && ctrl & RD_BIT_ORDER != 0,
                Setting::LsbFirst,
            ),
            (user & QPI_MODE != 0, Setting::Qpi),
            (
                user & (OPI_MODE | FWRITE_OCT) != 0
                    || ctrl & (FCMD_OCT | FADDR_OCT) != 0
                    || reads && ctrl & FREAD_OCT != 0,
                Setting::Octal,
            ),
            (misc & DTR != 0, Setting::Dtr),
            (user & USR_DUMMY != 0, Setting::Dummy),
            (
                reads && ctrl & (FREAD_DUAL | FREAD_QUAD) != 0,
                Setting::Read,
            ),
            (
                user & (USR_MOSI_HIGHPART | USR_MISO_HIGHPART) != 0,
                Setting::HighPart,
            ),
            (user & SIO != 0 && user & DOUTDIN != 0, Setting::ThreeLine),
            (
                user & DOUTDIN != 0 && user & (FWRITE_DUAL | FWRITE_QUAD) != 0,
                Setting::FullDuplex,
            ),
            (
                user & CK_OUT_EDGE != 0 && self.whole(gpio),
                Setting::ClockMode,
            ),
            (
                misc & CS0_DIS != 0 && self.selects_on_a_pad(gpio),
                Setting::CsDisabled,
            ),
            (
                user & USR_MOSI != 0
                    && (!data_bits.is_multiple_of(8) || data_bits > self.data_limit())
                    || reads && (!data_bits.is_multiple_of(8) || data_bits > 8 * BUFFER as u32),
                Setting::DataLength,
            ),
            (self.reg(CLK_GATE) & clocked != clocked, Setting::ClockOff),
        ]
        .into_iter()
        .find_map(|(refused, setting)| refused.then_some(setting))
    }

    /// The most data bits one transfer sends: the buffer's, or with DMA what
    /// `SPI_MS_DATA_BITLEN` counts.
    fn data_limit(&self) -> u32 {
        if self.reg(DMA_CONF) & DMA_TX_ENA != 0 {
            DMA_BITS
        } else {
            8 * BUFFER as u32
        }
    }

    fn transfer(
        &self,
        now: Tick,
        cpu: u64,
        gpio: &Gpio,
        dma: impl FnOnce(Option<usize>) -> Result<Vec<u8>, Setting>,
    ) -> Result<(Transfer, Wire), Setting> {
        if let Some(setting) = self.refused(gpio) {
            return Err(setting);
        }
        let (ctrl, user, user1, user2) = (
            self.reg(CTRL),
            self.reg(USER),
            self.reg(USER1),
            self.reg(USER2),
        );
        let lanes = |quad: bool, dual: bool| match (quad, dual) {
            (true, _) => 4,
            (false, true) => 2,
            (false, false) => 1,
        };
        let mut phases = Vec::new();
        if user & USR_COMMAND != 0 {
            let bits = (user2 >> 28) + 1;
            // The command goes out from bit 7 to bit 0 of its field, then from bit 15 to 8.
            let field = user2 & 0xffff;
            let sent = (field & 0xff) << 8 | field >> 8;
            phases.push(Phase {
                bits: bits as u8,
                lanes: lanes(ctrl & FCMD_QUAD != 0, ctrl & FCMD_DUAL != 0),
                value: sent >> (16 - bits),
            });
        }
        if user & USR_ADDR != 0 {
            let bits = (user1 >> 27) + 1;
            phases.push(Phase {
                bits: bits as u8,
                lanes: lanes(ctrl & FADDR_QUAD != 0, ctrl & FADDR_DUAL != 0),
                value: self.reg(ADDR).checked_shr(32 - bits).unwrap_or(0),
            });
        }
        let data_lanes = lanes(user & FWRITE_QUAD != 0, user & FWRITE_DUAL != 0);
        let bytes = ((self.reg(MS_DLEN) & 0x3ffff) + 1) as usize / 8;
        let data: Vec<u8> = if user & USR_MOSI == 0 {
            Vec::new()
        } else if self.reg(DMA_CONF) & DMA_TX_ENA != 0 {
            dma(Some(bytes))?
        } else {
            self.regs[(W0 / 4) as usize..=(W15 / 4) as usize]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .take(bytes)
                .collect()
        };
        let miso = match (
            user & USR_MISO != 0,
            user & DOUTDIN != 0 && !data.is_empty(),
        ) {
            (false, _) => Miso::None,
            (true, true) => Miso::Duplex,
            (true, false) => Miso::Read(bytes as u32),
        };
        let read = match miso {
            Miso::Read(n) => 8 * u64::from(n),
            Miso::None | Miso::Duplex => 0,
        };
        let setup = if user & CS_SETUP != 0 {
            u64::from((user1 >> 17) & 0x1f) + 1
        } else {
            0
        };
        let hold = if user & CS_HOLD != 0 {
            u64::from((user1 >> 22) & 0x1f)
        } else {
            0
        };
        let head = setup
            + phases
                .iter()
                .map(|phase| u64::from(phase.bits).div_ceil(u64::from(phase.lanes)))
                .sum::<u64>();
        let clocks = head + (8 * data.len() as u64).div_ceil(u64::from(data_lanes)) + read + hold;
        let clock = self.reg(CLOCK);
        let divider = if clock & CLK_EQU_SYSCLK != 0 {
            1
        } else {
            (u64::from((clock >> 18) & 0xf) + 1) * (u64::from((clock >> 12) & 0x3f) + 1)
        };
        let source = if self.reg(CLK_GATE) & MST_CLK_SEL != 0 {
            PLL_F80M
        } else {
            XTAL_HZ
        };
        let clock_ticks = divider * (TICK_HZ / source);
        let ticks = clocks * clock_ticks;
        let wire = Wire {
            start: now,
            end: now,
            bytes: 0,
            data: Tick(now.0 + head * clock_ticks),
            ticks_per_byte: 8 / u64::from(data_lanes) * clock_ticks,
        };
        let signals = SIGNALS[self.port];
        let mut data_pads = signals.lanes.map(|signal| gpio.routed(signal));
        if miso != Miso::None {
            let one_line = user & SIO != 0;
            let line = usize::from(!one_line);
            let sends = if one_line {
                !data.is_empty() || !phases.is_empty()
            } else {
                data_lanes > 1 || phases.iter().any(|phase| phase.lanes > 1)
            };
            let out = data_pads[line];
            data_pads[1] =
                (gpio.reads(signals.lanes[line])).filter(|&pad| !sends || out == Some(pad));
        }
        let transfer = Transfer {
            peripheral: NAMES[self.port],
            start: now,
            first: Tick(now.0 + setup * clock_ticks),
            end: Tick(now.0 + ticks.div_ceil(cpu) * cpu),
            phases,
            lanes: data_lanes,
            data,
            miso,
            clock_hz: u32::try_from(source / divider).expect("an SPI clock below 4 GHz"),
            held: self.reg(MISC) & CS_KEEP_ACTIVE != 0,
            pads: Pads {
                cs: if self.reg(MISC) & CS0_DIS == 0 {
                    gpio.routed(signals.cs0)
                } else {
                    None
                },
                sclk: gpio.routed(signals.clk),
                data: data_pads,
            },
        };
        Ok((transfer, wire))
    }

    /// The transfer SPI2's `SPI_USR_CONF` starts, whose segments `dma` gives. It leaves the
    /// registers as the last CONF buffer loads them.
    fn segments(
        &mut self,
        now: Tick,
        cpu: u64,
        gpio: &Gpio,
        dma: impl FnOnce(Option<usize>) -> Result<Vec<u8>, Setting>,
    ) -> Result<(Transfer, Wire), Setting> {
        if self.reg(DMA_CONF) & DMA_TX_ENA == 0 {
            return Err(Setting::Segment);
        }
        let list = dma(None)?;
        let slave = self.reg(SLAVE);
        let magic = slave >> SEG_MAGIC_SHIFT & 0xf;
        let mut spi = self.clone();
        spi.regs[(SLAVE / 4) as usize] = slave & !USR_CONF;
        spi.confs.clear();
        let mut whole: Option<(Transfer, Wire)> = None;
        let mut at = 0;
        loop {
            let conf = at;
            let mut word = || {
                let bytes = list.get(at..at + 4).ok_or(Setting::DmaLength)?;
                at += 4;
                Ok(u32::from_le_bytes(bytes.try_into().expect("4 bytes")))
            };
            let map = word()?;
            if map >> 28 != magic || map & CONF_OTHERS != 0 {
                return Err(Setting::Segment);
            }
            for k in (0..CONF_REGS).filter(|k| map >> k & 1 != 0) {
                spi.regs[(ADDR / 4 + k) as usize] = word()?;
            }
            spi.confs.push((conf as u32, (at - conf) as u32));
            // "The CS high time in each segment is about (SPI_CONF_BITLEN + 5) x T_APB_CLK."
            let configures = u64::from(spi.reg(CMD) & 0x3ffff) + 5;
            let from = whole.as_ref().map_or(now, |(sent, _)| sent.end);
            let from = Tick(from.0 + configures * (TICK_HZ / PLL_F80M));
            let (part, wire) = spi.transfer(from, cpu, gpio, |bytes| {
                let data = &list[at..];
                let data = data.get(..bytes.expect("a segment's length"));
                Ok(data.ok_or(Setting::DmaLength)?.to_vec())
            })?;
            at += part.data.len();
            let sends = part.miso == Miso::None && part.phases.is_empty() && part.pads.cs.is_none();
            if !sends || part.data.is_empty() {
                return Err(Setting::Segment);
            }
            match &mut whole {
                None => whole = Some((Transfer { start: now, ..part }, wire)),
                Some((sent, _)) => {
                    if (sent.lanes, sent.clock_hz) != (part.lanes, part.clock_hz) {
                        return Err(Setting::Segment);
                    }
                    sent.data.extend(part.data);
                    sent.end = part.end;
                }
            }
            if spi.reg(USER) & USR_CONF_NXT == 0 {
                break;
            }
        }
        if at != list.len() {
            return Err(Setting::DmaLength);
        }
        spi.regs[(SLAVE / 4) as usize] = slave;
        *self = spi;
        Ok(whole.expect("a segment"))
    }

    /// Where byte `at` of the last transfer's DMA list goes out in its data, which leaves the
    /// CONF buffers out.
    pub(crate) fn sent_at(&self, at: u32) -> u32 {
        let before = self.confs.iter().filter(|conf| conf.0 < at);
        at - before.map(|conf| conf.1).sum::<u32>()
    }

    /// Whether it holds D1 as an output between transfers. The manual names no idle state, so
    /// this keeps what the last transfer that used the line made it, and an input before one.
    pub(crate) fn drives_d1(&self) -> bool {
        self.drives_d1
    }

    /// The wire timing of the last transfer started.
    pub(crate) fn wire(&self) -> Option<Wire> {
        self.wire
    }

    /// Drops the transfer that started at `start`, which never reaches the bus's devices.
    pub(crate) fn drop_started_at(&mut self, start: Tick) {
        self.transfers.retain(|transfer| transfer.start != start);
    }

    /// Each output signal and the level its pads drive while it is routed: CS deasserted, SCLK
    /// idle, and each data line at its polarity bit, or what a transfer on its pads has them at.
    pub(crate) fn levels(&self) -> [(u16, bool); 6] {
        let (ctrl, misc) = (self.reg(CTRL), self.reg(MISC));
        let signals = SIGNALS[self.port];
        let selects = (self.wave.is_some() || self.keeps_cs) && misc & CS0_DIS == 0;
        let rests = ctrl & D_POL != 0;
        let idle = [misc & CK_IDLE_EDGE != 0, rests];
        let [sclk, mosi] = self.wave.as_ref().map_or(idle, |wave| wave.lines(rests));
        [
            (signals.cs0, (misc & MASTER_CS0_POL == 0) != selects),
            (signals.clk, sclk),
            (signals.lanes[0], mosi),
            (signals.lanes[1], ctrl & Q_POL != 0),
            (signals.lanes[2], ctrl & WP_POL != 0),
            (signals.lanes[3], ctrl & HOLD_POL != 0),
        ]
    }

    /// Whether the interrupt line is high at `now`.
    pub(crate) fn line(&mut self, now: Tick) -> bool {
        self.settle(now);
        self.reg(DMA_INT_RAW) & self.reg(DMA_INT_ENA) != 0
    }

    /// The end of the transfer that runs, which latches its interrupt enabled or not.
    pub(crate) fn done(&self) -> Option<Tick> {
        self.done_at
    }

    /// The tick the interrupt line rises with no access, when a running transfer's end will
    /// raise it.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        self.done()
            .filter(|_| self.reg(DMA_INT_ENA) & TRANS_DONE != 0)
    }

    /// The end of the `n`th transfer not yet taken, counting from 0.
    pub(crate) fn end(&self, n: usize) -> Option<Tick> {
        self.transfers.get(n).map(|transfer| transfer.end)
    }

    /// Whether the `n`th transfer not yet taken reads bytes on MISO.
    pub(crate) fn reads(&self, n: usize) -> bool {
        self.transfers
            .get(n)
            .is_some_and(|transfer| transfer.miso != Miso::None)
    }

    /// Puts the bytes a transfer read into `SPI_W0` on, the first in the low byte of `SPI_W0`.
    pub(crate) fn answered(&mut self, miso: &[u8]) {
        debug_assert!(miso.len() <= BUFFER, "a read fits the buffer");
        let words = &mut self.regs[(W0 / 4) as usize..=(W15 / 4) as usize];
        for (k, &byte) in miso.iter().enumerate() {
            let shift = 8 * (k % 4);
            words[k / 4] = words[k / 4] & !(0xff << shift) | u32::from(byte) << shift;
        }
    }

    /// The transfers that started by `at` and end after it, in the order they started.
    pub(crate) fn running(&self, at: Tick) -> impl Iterator<Item = &Transfer> + '_ {
        self.transfers
            .iter()
            .filter(move |transfer| transfer.start <= at && transfer.end > at)
    }

    /// Takes the first `n` transfers.
    pub(crate) fn take(&mut self, n: usize) -> impl Iterator<Item = Transfer> + '_ {
        self.transfers.drain(..n)
    }
}

#[cfg(test)]
mod tests {
    use super::super::gpio::FUN_IE;
    use super::*;

    /// The tick of crystal cycle `n`.
    fn c(n: u64) -> Tick {
        Tick(n * XTAL)
    }

    const CLOCKED: u32 = CLK_EN | MST_CLK_ACTIVE;

    fn no_dma(_: Option<usize>) -> Result<Vec<u8>, Setting> {
        panic!("a transfer from the buffer reads no DMA")
    }

    fn spi() -> (Spi, Gpio) {
        spi_port(0)
    }

    fn spi_port(port: usize) -> (Spi, Gpio) {
        let (mut spi, gpio) = (Spi::new(port), Gpio::new(&[]));
        set(&mut spi, &gpio, &[(CLK_GATE, CLOCKED)]);
        (spi, gpio)
    }

    /// Flips a bit that no earlier refusal reads. `MS_DLEN` moves by 8 so a one-byte
    /// transfer stays a whole number of bytes.
    fn differ(offset: u32, value: u32) -> u32 {
        let bit = match offset {
            CTRL => 1 << 23,
            USER => CS_SETUP,
            MS_DLEN => 8,
            MISC => CK_IDLE_EDGE,
            _ => 1,
        };
        value ^ bit
    }

    /// Makes `writes`, then syncs them with `SPI_UPDATE`.
    fn set(spi: &mut Spi, gpio: &Gpio, writes: &[(u32, u32)]) {
        for &(offset, value) in writes.iter().chain(&[(CMD, UPDATE)]) {
            assert_eq!(
                spi.write(c(0), XTAL, offset, value, gpio, no_dma),
                Ok(false)
            );
        }
    }

    /// A command of 8 bits, a 24-bit address and `data` on `lanes`, with CS kept, at 10 MHz from
    /// the crystal.
    fn command_and_data(spi: &mut Spi, gpio: &Gpio, data: &[u8], quad: bool) {
        let mut words = [0u32; 16];
        for (k, &byte) in data.iter().enumerate() {
            words[k / 4] |= u32::from(byte) << (8 * (k % 4));
        }
        let mut writes = vec![
            (CLOCK, 3 << 12 | 1 << 6 | 3),
            (
                USER,
                USR_COMMAND | USR_ADDR | USR_MOSI | if quad { FWRITE_QUAD } else { 0 },
            ),
            (USER1, 23 << 27),
            (USER2, 7 << 28 | 0x32),
            (ADDR, 0x2c << 16),
            (MS_DLEN, 8 * data.len() as u32 - 1),
            (MISC, CS_KEEP_ACTIVE),
        ];
        writes.extend((0..16).map(|k| (W0 + 4 * k, words[k as usize])));
        set(spi, gpio, &writes);
    }

    #[test]
    fn a_transfer_sends_its_phases_and_buffer_and_lasts_its_clocks() {
        let (mut spi, gpio) = spi();
        command_and_data(&mut spi, &gpio, &[0xab, 0xcd, 0xef], true);
        assert_eq!(spi.write(c(100), XTAL, CMD, USR, &gpio, no_dma), Ok(true));
        let transfer = spi.transfers.back().unwrap().clone();
        assert_eq!(
            transfer.phases,
            [
                Phase {
                    bits: 8,
                    lanes: 1,
                    value: 0x32
                },
                Phase {
                    bits: 24,
                    lanes: 1,
                    value: 0x2c00
                },
            ]
        );
        assert_eq!(
            (transfer.lanes, &transfer.data[..]),
            (4, &[0xab, 0xcd, 0xef][..])
        );
        assert!(transfer.held);
        // 8 + 24 clocks for the phases and 24 bits over 4 lanes, 38 clocks of 4 cycles.
        assert_eq!(transfer.clock_hz, 10_000_000);
        assert_eq!((transfer.start, transfer.end), (c(100), c(100 + 38 * 4)));
    }

    /// A command and a 3-byte read: the read adds its 24 clocks, and the bytes the target
    /// answered land in `SPI_W0` from its low byte. MISO is read on the pad `FSPIQ`'s input reads.
    #[test]
    fn a_read_phase_lasts_its_clocks_and_its_bytes_land_in_w0() {
        for (port, name) in [(0, "SPI2"), (1, "SPI3")] {
            let (mut spi, _) = spi_port(port);
            let mut gpio = Gpio::new(&[13]);
            let q = SIGNALS[port].lanes[1];
            gpio.write(0x154 + 4 * u32::from(q), 1 << 7 | 13).unwrap();
            gpio.write_io_mux(4 + 4 * 13, 1 << 12 | FUN_IE).unwrap();
            set(
                &mut spi,
                &gpio,
                &[
                    (CLOCK, 3 << 12 | 1 << 6 | 3),
                    (USER, USR_COMMAND | USR_MISO),
                    (USER2, 7 << 28 | 0x9f),
                    (MS_DLEN, 8 * 3 - 1),
                    (W0, 0xaaaa_aaaa),
                ],
            );
            assert_eq!(spi.write(c(100), XTAL, CMD, USR, &gpio, no_dma), Ok(true));
            let transfer = spi.transfers.back().unwrap().clone();
            assert_eq!(transfer.peripheral, name);
            assert_eq!(transfer.miso, Miso::Read(3));
            assert!(transfer.data.is_empty());
            assert_eq!(transfer.pads.data[1], Some(13));
            // 8 clocks for the command and 24 for the read, of 4 cycles each.
            assert_eq!(transfer.end, c(100 + 32 * 4));
            spi.answered(&[0xef, 0x40, 0x18]);
            assert_eq!(spi.read(transfer.end, W0), Some(0xaa18_40ef));
        }
    }

    /// ESP32-S3 Technical Reference Manual v1.8, sections 6.4 and 6.14: `SIG_IN_SEL` picks the
    /// matrix whatever pad has `FSPIQ`'s own function, and a pad with `FUN_IE` clear reads
    /// nothing. A transfer that also sends on D1 needs both ways on one pad.
    #[test]
    fn a_read_takes_miso_from_the_pad_the_input_reads() {
        let matrix = 1 << 7 | 15;
        for (sel, input, sends, read) in [
            (0, FUN_IE, false, Some(13)),
            (0, FUN_IE, true, Some(13)),
            (0, 0, false, None),
            (matrix, FUN_IE, false, Some(15)),
            (matrix, FUN_IE, true, None),
        ] {
            let (mut spi, _) = spi();
            let mut gpio = Gpio::new(&[13, 15]);
            for (signal, level) in spi.levels() {
                gpio.set_signal(signal, level);
            }
            gpio.write_io_mux(4 + 4 * 13, 4 << 12 | input).unwrap();
            gpio.write_io_mux(4 + 4 * 15, 1 << 12 | FUN_IE).unwrap();
            gpio.write(0x154 + 4 * 102, sel).unwrap();
            let quad = if sends { FCMD_QUAD } else { 0 };
            let ctrl = spi.reg(CTRL) | quad;
            set(
                &mut spi,
                &gpio,
                &[
                    (CTRL, ctrl),
                    (USER, USR_COMMAND | USR_MISO),
                    (USER2, 7 << 28 | 0x9f),
                    (MS_DLEN, 7),
                ],
            );
            assert_eq!(spi.write(c(100), XTAL, CMD, USR, &gpio, no_dma), Ok(true));
            let pads = spi.transfers.back().unwrap().pads;
            let case = format!("select {sel:#x}, input {input:#x}, sends on D1 {sends}");
            assert_eq!(pads.data[1], read, "{case}");
        }
    }

    /// With `SPI_SIO` a read takes D0's pad, the line it sends on.
    #[test]
    fn a_read_on_one_line_takes_the_pad_of_d0() {
        let (mut spi, _) = spi();
        let mut gpio = Gpio::new(&[11, 13]);
        for pad in [11, 13] {
            let io_mux = 4 + 4 * pad;
            gpio.write_io_mux(io_mux, 4 << 12 | FUN_IE).unwrap();
        }
        for (user, read) in [(USR_MISO, 13), (USR_MISO | SIO, 11)] {
            set(&mut spi, &gpio, &[(USER, user), (MS_DLEN, 7)]);
            let at = spi.end(0).unwrap_or(c(100));
            assert_eq!(spi.write(at, XTAL, CMD, USR, &gpio, no_dma), Ok(true));
            let transfer = spi.transfers.back().unwrap();
            assert_eq!(transfer.pads.data[1], Some(read));
        }
    }

    /// With `SPI_DOUTDIN` the read is one byte beside each byte it sends, and adds no clocks.
    #[test]
    fn a_full_duplex_transfer_reads_beside_its_data() {
        let (mut spi, gpio) = spi();
        command_and_data(&mut spi, &gpio, &[1, 2], false);
        set(
            &mut spi,
            &gpio,
            &[(USER, USR_COMMAND | USR_ADDR | USR_MOSI | USR_MISO | DOUTDIN)],
        );
        assert_eq!(spi.write(c(100), XTAL, CMD, USR, &gpio, no_dma), Ok(true));
        let transfer = spi.transfers.back().unwrap().clone();
        assert_eq!(transfer.miso, Miso::Duplex);
        assert_eq!(transfer.end, c(100 + (8 + 24 + 16) * 4));
    }

    #[test]
    fn usr_reads_1_and_done_reads_0_until_the_end() {
        let (mut spi, gpio) = spi();
        command_and_data(&mut spi, &gpio, &[1], false);
        spi.write(c(10), XTAL, CMD, USR, &gpio, no_dma).unwrap();
        let end = spi.end(0).unwrap();
        let done = |spi: &mut Spi, at| {
            (
                spi.read(Tick(at), CMD).unwrap() & USR != 0,
                spi.read(Tick(at), DMA_INT_RAW).unwrap() & TRANS_DONE != 0,
            )
        };
        assert_eq!(done(&mut spi, end.0 - XTAL), (true, false));
        assert_eq!(
            spi.write(Tick(end.0 - XTAL), XTAL, CMD, USR, &gpio, no_dma),
            Ok(false),
            "a start while one runs starts nothing"
        );
        assert_eq!(done(&mut spi, end.0), (false, true));
        spi.write(end, XTAL, DMA_INT_CLR, TRANS_DONE, &gpio, no_dma)
            .unwrap();
        assert_eq!(done(&mut spi, end.0), (false, false));
        assert_eq!(spi.take(1).count(), 1);
        assert_eq!(spi.end(0), None);
    }

    #[test]
    fn the_command_goes_out_low_byte_first_and_the_address_from_its_top_bit() {
        let (mut spi, gpio) = spi();
        set(
            &mut spi,
            &gpio,
            &[
                (USER, USR_COMMAND | USR_ADDR),
                (USER2, 11 << 28 | 0x0234),
                (USER1, 7 << 27),
                (ADDR, 0xa500_0000),
            ],
        );
        spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma).unwrap();
        let transfer = spi.transfers.back().unwrap();
        // 12 bits of 0x34 then 0x02: 0011_0100 0000.
        assert_eq!(transfer.phases[0].value, 0x340);
        assert_eq!(transfer.phases[1].value, 0xa5);
        assert!(transfer.data.is_empty());
        assert!(!transfer.held);
    }

    #[test]
    fn each_setting_the_model_does_not_run_refuses_the_transfer_and_writes_nothing() {
        let user = USR_COMMAND | USR_ADDR | USR_MOSI;
        let ctrl = WP_POL | HOLD_POL | D_POL | Q_POL;
        let slave = 0x0280_0000;
        let rows = [
            (vec![(SLAVE, slave | SLAVE_MODE)], Setting::Slave),
            (vec![(DMA_CONF, DMA_RX_ENA)], Setting::Dma),
            (vec![(SLAVE, slave | USR_CONF)], Setting::Segment),
            (vec![(CTRL, ctrl | 1 << 25)], Setting::LsbFirst),
            (vec![(CTRL, ctrl | 2 << 25)], Setting::LsbFirst),
            (
                vec![(USER, user | USR_MISO), (CTRL, ctrl | 1 << 23)],
                Setting::LsbFirst,
            ),
            (vec![(USER, user | QPI_MODE)], Setting::Qpi),
            (vec![(USER, user | OPI_MODE)], Setting::Octal),
            (vec![(USER, user | FWRITE_OCT)], Setting::Octal),
            (vec![(CTRL, ctrl | FCMD_OCT)], Setting::Octal),
            (vec![(CTRL, ctrl | FADDR_OCT)], Setting::Octal),
            (
                vec![(USER, user | USR_MISO), (CTRL, ctrl | FREAD_OCT)],
                Setting::Octal,
            ),
            (vec![(MISC, CS_KEEP_ACTIVE | 1 << 16)], Setting::Dtr),
            (vec![(MISC, CS_KEEP_ACTIVE | 1 << 17)], Setting::Dtr),
            (vec![(MISC, CS_KEEP_ACTIVE | 1 << 18)], Setting::Dtr),
            (vec![(MISC, CS_KEEP_ACTIVE | 1 << 19)], Setting::Dtr),
            (vec![(USER, user | USR_DUMMY)], Setting::Dummy),
            (
                vec![(USER, user | USR_MISO), (CTRL, ctrl | FREAD_QUAD)],
                Setting::Read,
            ),
            (
                vec![(USER, user | USR_MISO), (CTRL, ctrl | FREAD_DUAL)],
                Setting::Read,
            ),
            (vec![(USER, user | USR_MOSI_HIGHPART)], Setting::HighPart),
            (vec![(USER, user | USR_MISO_HIGHPART)], Setting::HighPart),
            (vec![(USER, user | SIO | DOUTDIN)], Setting::ThreeLine),
            (
                vec![(USER, user | DOUTDIN | FWRITE_QUAD)],
                Setting::FullDuplex,
            ),
            (
                vec![(USER, user | CK_OUT_EDGE | FWRITE_DUAL)],
                Setting::ClockMode,
            ),
            (vec![(MS_DLEN, 8 * 65 - 1)], Setting::DataLength),
            (vec![(MS_DLEN, 11)], Setting::DataLength),
            (
                vec![(USER, USR_COMMAND | USR_MISO), (MS_DLEN, 11)],
                Setting::DataLength,
            ),
            (vec![(CLK_GATE, 0)], Setting::ClockOff),
            (vec![(CLK_GATE, CLK_EN)], Setting::ClockOff),
            (
                vec![(CLK_GATE, MST_CLK_ACTIVE | MST_CLK_SEL)],
                Setting::ClockOff,
            ),
        ];
        for (writes, setting) in rows {
            let (mut spi, gpio) = spi();
            command_and_data(&mut spi, &gpio, &[1], false);
            set(&mut spi, &gpio, &writes);
            let before = spi.clone();
            assert_eq!(
                spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma),
                Err(setting),
                "{writes:x?}"
            );
            assert_eq!(spi, before, "{} writes nothing", setting.name());
        }

        let (mut spi, gpio) = spi();
        command_and_data(&mut spi, &gpio, &[1], false);
        spi.write(c(0), XTAL, ADDR, 0, &gpio, no_dma).unwrap();
        assert_eq!(
            spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma),
            Err(Setting::Unsynced)
        );
        let mut both = spi.clone();
        assert_eq!(
            both.write(c(0), XTAL, CMD, USR | UPDATE, &gpio, no_dma),
            Ok(true),
            "a start in the update's own store uses the registers it syncs"
        );
        assert_eq!(both.transfers.back().unwrap().phases[1].value, 0);
        spi.write(c(0), XTAL, CMD, UPDATE, &gpio, no_dma).unwrap();
        spi.write(c(0), XTAL, W0, 0xff, &gpio, no_dma).unwrap();
        assert_eq!(
            spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma),
            Ok(true),
            "the buffer needs no update"
        );
    }

    /// ESP-IDF turns CS0 off and leaves CS5 on, with no pad, for a device whose CS the firmware
    /// drives. The transfer has no CS of the peripheral's. A chip select past CS0 on a pad is one
    /// the model does not run.
    #[test]
    fn a_transfer_with_cs0_off_goes_out_with_no_cs_unless_another_select_has_a_pad() {
        const CS5_ON: u32 = 0x1f;
        for (pad_signal, misc, starts) in [
            (110, CS5_ON, true),
            (115, CS5_ON, false),
            (115, 0x3f, true),
            (111, CS5_ON & !(1 << 1), false),
        ] {
            let (mut spi, mut gpio) = spi();
            // GPIO10 on `pad_signal`.
            gpio.write_io_mux(0x04 + 4 * 10, 1 << 12).unwrap();
            gpio.write(0x554 + 4 * 10, pad_signal).unwrap();
            command_and_data(&mut spi, &gpio, &[1], false);
            set(&mut spi, &gpio, &[(MISC, misc)]);
            let started = spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma);
            let case = format!("signal {pad_signal}, SPI_MISC {misc:#x}");
            if starts {
                assert_eq!(started, Ok(true), "{case}");
                let sent = spi.transfers.back().unwrap();
                assert_eq!(sent.pads.cs, None, "{case}");
            } else {
                assert_eq!(started, Err(Setting::CsDisabled), "{case}");
            }
        }
    }

    #[test]
    fn each_synced_register_refuses_a_start_until_it_is_updated() {
        for offset in (ADDR..=DOUT_MODE).step_by(4) {
            let (mut spi, gpio) = spi();
            command_and_data(&mut spi, &gpio, &[1], false);
            let value = spi.read(c(0), offset).unwrap();
            spi.write(c(0), XTAL, offset, differ(offset, value), &gpio, no_dma)
                .unwrap();
            let before = spi.clone();
            assert_eq!(
                spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma),
                Err(Setting::Unsynced),
                "offset {offset:#x} with no SPI_UPDATE"
            );
            assert_eq!(spi, before, "offset {offset:#x} writes nothing");
        }
    }

    #[test]
    fn the_settings_beside_the_refused_ones_still_start() {
        let (mut spi, gpio) = spi();
        command_and_data(&mut spi, &gpio, &[1], false);
        set(
            &mut spi,
            &gpio,
            &[
                (
                    CTRL,
                    WP_POL | HOLD_POL | D_POL | Q_POL | 3 << 23 | 0x7 << 14,
                ),
                (MISC, CS_KEEP_ACTIVE | CK_IDLE_EDGE | 0x3e),
                (DMA_INT_ENA, 0x1f_ffff),
                (CLK_GATE, CLOCKED | MST_CLK_SEL),
            ],
        );
        spi.write(c(0), XTAL, CMD, 0x3ffff, &gpio, no_dma).unwrap();
        assert_eq!(spi.write(c(0), XTAL, CMD, USR, &gpio, no_dma), Ok(true));
    }

    /// IDF's `esp_lcd` sends each command word as a 32-bit data phase from DMA, and its pixels
    /// in DMA transfers of up to 32,768 bytes on four lanes.
    #[test]
    fn a_dma_transfer_sends_the_bytes_the_channel_gives_for_its_data_length() {
        let (mut spi, gpio) = spi();
        let pixels = 32_768;
        set(
            &mut spi,
            &gpio,
            &[
                (CLOCK, 1 << 12 | 1),
                (CLK_GATE, CLOCKED | MST_CLK_SEL),
                (USER, USR_MOSI | FWRITE_QUAD),
                (MS_DLEN, 8 * pixels - 1),
                (DMA_CONF, DMA_TX_ENA),
            ],
        );
        let mut asked = None;
        let dma = |bytes: Option<usize>| {
            asked = bytes;
            Ok((0..bytes.unwrap()).map(|k| k as u8).collect())
        };
        assert_eq!(spi.write(c(0), XTAL, CMD, USR, &gpio, dma), Ok(true));
        assert_eq!(asked, Some(pixels as usize));
        let transfer = spi.transfers.back().unwrap();
        assert_eq!(transfer.data.len(), pixels as usize);
        assert_eq!(transfer.data[..3], [0, 1, 2]);
        let clocks_on_four_lanes = 8 * u64::from(pixels) / 4;
        assert_eq!(spi.end(0), Some(c(clocks_on_four_lanes)));

        set(&mut spi, &gpio, &[(MS_DLEN, 8 * pixels - 2)]);
        let at = c(clocks_on_four_lanes);
        assert_eq!(
            spi.write(at, XTAL, CMD, USR, &gpio, no_dma),
            Err(Setting::DataLength)
        );
        set(&mut spi, &gpio, &[(DMA_CONF, 0), (MS_DLEN, 8 * 65 - 1)]);
        assert_eq!(
            spi.write(at, XTAL, CMD, USR, &gpio, no_dma),
            Err(Setting::DataLength),
            "65 bytes need DMA"
        );
    }

    /// Two segments, each a CONF buffer of the four words LovyanGFX sends and then its data, go
    /// out as one transfer of the data alone. It lasts each CONF state, with CS setup after it,
    /// and each data phase.
    #[test]
    fn a_segmented_transfer_sends_the_data_of_each_segment() {
        let conf = |user: u32, bytes: u32| {
            let map = 0xa << 28 | 1 << 3 | 1 << 4 | 1 << 6;
            [map, user, 0, 8 * bytes - 1].map(u32::to_le_bytes).concat()
        };
        let user = USR_MOSI | CS_SETUP;
        let first = conf(user | USR_CONF_NXT, 3);
        let list = [&first[..], &[1, 2, 3], &conf(user, 2), &[4, 5]].concat();
        let start = |list: Vec<u8>| {
            let (mut spi, gpio) = spi();
            command_and_data(&mut spi, &gpio, &[1], false);
            let slave = 0xa << SEG_MAGIC_SHIFT | USR_CONF;
            let writes = [(SLAVE, slave), (DMA_CONF, DMA_TX_ENA), (USER, user)];
            set(&mut spi, &gpio, &writes);
            let before = spi.clone();
            let started = spi.write(c(0), XTAL, CMD, USR, &gpio, |_| Ok(list));
            if started.is_err() {
                assert_eq!(spi, before, "a refusal writes nothing");
            }
            started.map(|_| spi)
        };
        let mut spi = start(list.clone()).unwrap();
        let transfer = spi.transfers.back().unwrap();
        assert_eq!(transfer.data, [1, 2, 3, 4, 5]);
        assert_eq!(transfer.start, c(0));
        // 5 cycles of 80 MHz and one clock of 10 MHz before the bits of each segment.
        let clock = 4 * XTAL;
        let ends = 2 * 5 * XTAL / 2 + (2 + 8 * 5) * clock;
        assert_eq!(transfer.end, Tick(ends));
        assert_eq!(
            [0, 16, 18, 35, 36].map(|at| spi.sent_at(at)),
            [0, 0, 2, 3, 4]
        );
        assert_eq!(spi.reg(MS_DLEN), 15, "as the last CONF buffer has it");
        let raw = spi.read(Tick(ends), DMA_INT_RAW).unwrap();
        assert_eq!(raw, TRANS_DONE | SEG_TRANS_DONE);

        let mut magic = list.clone();
        magic[3] = 0x5a;
        let reads = [&conf(user | USR_MISO, 1)[..], &[1]].concat();
        for (list, setting) in [
            (magic, Setting::Segment),
            (reads, Setting::Segment),
            (list[..list.len() - 1].to_vec(), Setting::DmaLength),
            ([&list[..], &[0]].concat(), Setting::DmaLength),
        ] {
            assert_eq!(start(list), Err(setting));
        }
    }

    #[test]
    fn a_dma_refusal_refuses_the_transfer_and_writes_nothing() {
        for setting in [Setting::DmaLink, Setting::DmaDescriptor, Setting::DmaLength] {
            let (mut spi, gpio) = spi();
            command_and_data(&mut spi, &gpio, &[1, 2, 3, 4], false);
            set(&mut spi, &gpio, &[(DMA_CONF, DMA_TX_ENA)]);
            let before = spi.clone();
            assert_eq!(
                spi.write(c(0), XTAL, CMD, USR, &gpio, |_| Err(setting)),
                Err(setting)
            );
            assert_eq!(spi, before, "{} writes nothing", setting.name());
        }
    }

    #[test]
    fn the_interrupt_line_rises_at_the_end_of_a_transfer_while_trans_done_is_enabled() {
        let (mut spi, gpio) = spi();
        command_and_data(&mut spi, &gpio, &[0x5a], false);
        set(&mut spi, &gpio, &[(DMA_INT_ENA, TRANS_DONE)]);
        spi.write(c(10), XTAL, CMD, USR, &gpio, no_dma).unwrap();
        let end = spi.end(0).unwrap();
        assert_eq!(spi.next_event(), Some(end));
        assert!(!spi.line(Tick(end.0 - 1)));
        assert!(spi.line(end));
        assert_eq!(spi.next_event(), None, "it rose");
        let write = |spi: &mut Spi, offset, value| {
            spi.write(end, XTAL, offset, value, &gpio, no_dma).unwrap();
        };
        write(&mut spi, DMA_INT_CLR, TRANS_DONE);
        assert!(!spi.line(end));
        write(&mut spi, DMA_INT_SET, TRANS_DONE);
        assert!(
            spi.line(end),
            "SPI_TRANS_DONE_INT_SET raises it, as spi_hal_init does"
        );
        write(&mut spi, DMA_INT_CLR, TRANS_DONE);
        write(&mut spi, DMA_INT_ENA, 0);
        write(&mut spi, CMD, USR);
        let second = spi.end(1).unwrap();
        assert_eq!(spi.next_event(), None, "not enabled");
        assert!(!spi.line(second));
        assert_eq!(spi.read(second, DMA_INT_RAW), Some(TRANS_DONE));
    }

    /// Setup is `SPI_CS_SETUP_TIME` + 1 clocks, as IDF's `spi_ll_master_set_cs_setup` writes
    /// the field as one less than the clocks, and hold is `SPI_CS_HOLD_TIME` clocks, as
    /// `spi_ll_master_set_cs_hold` writes it. A clock is the source over
    /// (`SPI_CLKDIV_PRE` + 1)(`SPI_CLKCNT_N` + 1).
    #[test]
    fn a_transfer_lasts_its_cs_setup_its_phases_and_its_cs_hold_at_the_divided_clock() {
        let (mut spi, gpio) = spi();
        let (setup_time, hold_time, pre, n) = (2u64, 3u64, 2u64, 1u64);
        set(
            &mut spi,
            &gpio,
            &[
                (USER, USR_COMMAND | USR_MOSI | CS_SETUP | CS_HOLD),
                (USER2, 7 << 28),
                (USER1, (setup_time as u32) << 17 | (hold_time as u32) << 22),
                (MS_DLEN, 15),
                (CLOCK, (pre as u32) << 18 | (n as u32) << 12 | 1),
            ],
        );
        assert_eq!(spi.write(c(50), XTAL, CMD, USR, &gpio, no_dma), Ok(true));
        let transfer = spi.transfers.back().unwrap();
        let clocks = (setup_time + 1) + 8 + 16 + hold_time;
        let divider = (pre + 1) * (n + 1);
        assert_eq!(u64::from(transfer.clock_hz), XTAL_HZ / divider);
        assert_eq!(
            (transfer.start, transfer.end),
            (c(50), c(50 + clocks * divider))
        );
    }

    #[test]
    fn the_idle_levels_follow_the_polarity_and_idle_edge_bits() {
        for (port, expected) in [
            (0, [110, 101, 103, 102, 105, 104]),
            (1, [71, 66, 68, 67, 70, 69]),
        ] {
            let (mut spi, gpio) = spi_port(port);
            assert_eq!(
                spi.levels(),
                [
                    (expected[0], true),
                    (expected[1], false),
                    (expected[2], true),
                    (expected[3], true),
                    (expected[4], true),
                    (expected[5], true),
                ]
            );
            set(
                &mut spi,
                &gpio,
                &[(MISC, CK_IDLE_EDGE | MASTER_CS0_POL), (CTRL, Q_POL)],
            );
            assert_eq!(
                spi.levels().map(|(_, level)| level),
                [false, true, false, true, false, false]
            );
        }
    }
}
