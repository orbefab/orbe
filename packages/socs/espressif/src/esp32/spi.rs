//! SPI2 and SPI3, which IDF and Arduino call HSPI and VSPI, as bus masters: the command, address,
//! dummy and data phases on one line each way, the buffer of 64 bytes, and the DMA's lists.
//!
//! The clock is the APB clock over `SPI_CLKDIV_PRE` plus 1 and `SPI_CLKCNT_N` plus 1, or the APB
//! clock itself with `SPI_CLK_EQU_SYSCLK` (20.4). [`Shift`] says when SCK and MOSI move in one.
//! With the values the manual gives, SCK is high for `SPI_CLKCNT_H` plus 1 parts, as IDF's
//! `duty_cycle_pos` has it, and Arduino's own values give the two halves too. Table 20.4-1 has the
//! four modes.
//!
//! MISO is read as each clock ends. `SPI_MISO_DELAY_MODE` and `SPI_MISO_DELAY_NUM` delay it before
//! that, and the GPIO matrix does by 2 APB clocks (20.4.2). So with the settings of the table the
//! pad is read at the edge the mode names, less those 2 clocks. A clock of 40 MHz reads each bit a
//! clock too early through the matrix, and one of 26.7 MHz or less reads it right.
//!
//! `SPI_CS_SETUP` holds CS for `SPI_SETUP_TIME` plus 1 clocks before the first one, and
//! `SPI_CS_HOLD` for `SPI_HOLD_TIME` clocks after the last. At the end `SPI_USR` clears and
//! `SPI_TRANS_DONE` sets, which software sets and clears too.
//!
//! A list started in `SPI_DMA_OUT_LINK` or `SPI_DMA_IN_LINK` feeds the next transfer or takes
//! what it reads, in place of the buffer. A read with a list at address 0 goes nowhere, which
//! IDF uses to work round a fault of the chip. A transfer of more than 64 bytes with no list goes
//! round the buffer (20.3.4).
//!
//! No source says these, so they are guesses:
//!
//! - CS falls one APB clock after the store that starts a transfer. It falls at least one APB
//!   clock before the first clock, and rises one after the last or after its hold time.
//! - `SPI_CS_KEEP_ACTIVE` counts as a transfer ends. IDF clears it before it starts the last
//!   transfer of a chain, and a display that answers a command in the next transfer has CS low all
//!   along (`examples/peripherals/spi_master/lcd`). So clearing it does not raise CS, and with no
//!   transfer after it CS stays low.
//! - MOSI keeps its last level through a dummy or read phase and after the transfer. With
//!   `SPI_SIO` (20.3.3) a read takes that line, so it reads the level MOSI left there, as no part
//!   here answers on it.
//! - The two counts mark SCK's edges, and the time between them is high in every mode.
//! - The DMA reads each 64 bytes as their first bit goes out, and stores what a transfer read at
//!   the transfer's end.
//!
//! A transfer whose clock only reaches parts that take whole bytes goes to them as its bytes, and
//! its SCK and MOSI rest on their pads while it lasts. They are told as its last clock ends. When
//! another pad moves before that, such as a CS or DC the sketch drives, the bytes sent by then are
//! told first, so each byte meets the levels its edges would. MISO comes from its pad either way,
//! and so does what a sketch reads of SCK and MOSI. A transfer such a part could not take as bytes
//! goes by its edges, which are that of modes 1 and 2 and that of a part of a byte.
//!
//! A transfer takes its settings and the buffer as they are when it starts. The model refuses the
//! controller as a slave, two and four data lines, and the settings
//! that the drivers of IDF, Arduino and LovyanGFX leave alone.
//!
//! ESP32 TRM v5.9, chapter 20, and IDF v5.5.5, `components/soc/esp32/register/soc/spi_reg.h`,
//! `components/hal/esp32/include/hal/spi_ll.h`, `components/hal/spi_hal_iram.c` and
//! `components/esp_driver_spi/src/gpspi/spi_master.c`.

use orbe_xtensa::Width;

use super::blocks::Refused;
use super::memory::{self, Memory, Place};
use super::outputs::NEVER;
use crate::s3::Tick;
use crate::shift::{Clocks, Shift, clock_parts};

pub(crate) const BASES: [u32; 2] = [0x3ff6_4000, 0x3ff6_5000];
const PARTS: [&str; 2] = ["SPI2 (HSPI)", "SPI3 (VSPI)"];
/// CLK, D and CS0 to CS2 of each, and then Q, which is MISO.
/// `components/soc/esp32/include/soc/gpio_sig_map.h`.
pub(crate) const OUTPUTS: [[u8; 5]; 2] = [[8, 10, 11, 61, 62], [63, 65, 68, 69, 70]];
pub(crate) const MISO: [u8; 2] = [9, 64];

pub(crate) const CMD: u32 = 0x00;
const ADDR: u32 = 0x04;
const CTRL: u32 = 0x08;
const CTRL1: u32 = 0x0c;
const RD_STATUS: u32 = 0x10;
const CTRL2: u32 = 0x14;
const CLOCK: u32 = 0x18;
const USER: u32 = 0x1c;
const USER1: u32 = 0x20;
const USER2: u32 = 0x24;
const MOSI_DLEN: u32 = 0x28;
const MISO_DLEN: u32 = 0x2c;
const SLV_WR_STATUS: u32 = 0x30;
const PIN: u32 = 0x34;
const SLAVE: u32 = 0x38;
const SLAVE1: u32 = 0x3c;
const SLV_RD_BIT: u32 = 0x64;
const W0: u32 = 0x80;
const W15: u32 = 0xbc;
const DMA_CONF: u32 = 0x100;
const DMA_OUT_LINK: u32 = 0x104;
const DMA_IN_LINK: u32 = 0x108;
const DMA_STATUS: u32 = 0x10c;
const DMA_INT_ENA: u32 = 0x110;
const DMA_INT_RAW: u32 = 0x114;
const DMA_INT_ST: u32 = 0x118;
const DMA_INT_CLR: u32 = 0x11c;
const DATE: u32 = 0x3fc;
const WORDS: usize = DMA_INT_CLR as usize / 4 + 1;
/// The bytes of `SPI_W0` to `SPI_W15`.
const BUFFER: usize = 64;

const USR: u32 = 1 << 18;

const WR_BIT_ORDER: u32 = 1 << 26;
const RD_BIT_ORDER: u32 = 1 << 25;
/// `SPI_FREAD_QIO`, `_DIO`, `_QUAD` and `_DUAL`.
const READ_LINES: u32 = 1 << 24 | 1 << 23 | 1 << 20 | 1 << 14;

const MISO_DELAY_MODE_SHIFT: u32 = 16;
const MISO_DELAY_NUM_SHIFT: u32 = 18;
/// The delays of MOSI and CS, which IDF's master leaves at 0.
const OUTPUT_DELAYS: u32 = 0xffe0_0000;

const CLK_EQU_SYSCLK: u32 = 1 << 31;

const USR_COMMAND: u32 = 1 << 31;
const USR_ADDR: u32 = 1 << 30;
const USR_DUMMY: u32 = 1 << 29;
const USR_MISO: u32 = 1 << 28;
const USR_MOSI: u32 = 1 << 27;
/// `SPI_USR_MOSI_HIGHPART` and `SPI_USR_MISO_HIGHPART`.
const HIGH_HALF: [u32; 2] = [1 << 25, 1 << 24];
/// `SPI_USR_DUMMY_IDLE` and the holds of each phase.
const USER_OTHERS: u32 = 0x04fe_0000;
const SIO: u32 = 1 << 16;
/// `SPI_FWRITE_QIO`, `_DIO`, `_QUAD` and `_DUAL`.
const WRITE_LINES: u32 = 0xf << 12;
const BYTE_ORDERS: u32 = 0x3 << 10;
const CK_OUT_EDGE: u32 = 1 << 7;
const CS_SETUP: u32 = 1 << 5;
const CS_HOLD: u32 = 1 << 4;
const DOUTDIN: u32 = 1 << 0;

const CS_KEEP_ACTIVE: u32 = 1 << 30;
const CK_IDLE_EDGE: u32 = 1 << 29;
const CS_POL_SHIFT: u32 = 6;
/// `SPI_MASTER_CK_SEL` and `SPI_CK_DIS`.
const PIN_OTHERS: u32 = 0x7 << 11 | 1 << 5;

const SYNC_RESET: u32 = 1 << 31;
const SLAVE_MODE: u32 = 1 << 30;
const TRANS_CNT_SHIFT: u32 = 23;
const TRANS_CNT: u32 = 0xf << TRANS_CNT_SHIFT;
/// `SPI_SLV_LAST_STATE` and `SPI_SLV_LAST_COMMAND`, which only a slave moves.
const LAST: u32 = 0x3f << 17;
const TRANS_INTEN: u32 = 1 << 9;
const TRANS_DONE: u32 = 1 << 4;

/// The two loop tests and `SPI_DMA_CONTINUE`.
const DMA_OTHERS: u32 = 0x3 << 6 | 1 << 16;
const IN_RST: u32 = 1 << 2;
const OUT_RST: u32 = 1 << 3;
const LINK_ADDR: u32 = 0xf_ffff;
/// What a link's 20 bits of address leave out: the data bus of the SRAM.
const LINK_AT: u32 = 0x3ff0_0000;
const LINK_STOP: u32 = 1 << 28;
const LINK_START: u32 = 1 << 29;
const LINK_RESTART: u32 = 1 << 30;
/// `SPI_OUT_TOTAL_EOF_INT`, `SPI_OUT_EOF_INT` and `SPI_OUT_DONE_INT`.
const OUT_DONE: u32 = 0x7 << 6;
/// `SPI_IN_SUC_EOF_INT` and `SPI_IN_DONE_INT`.
const IN_DONE: u32 = 1 << 5 | 1 << 3;

/// A descriptor's first word: the buffer's size, the bytes in it, the last of its list and whether
/// the DMA has it. `components/esp_rom/include/esp32/rom/lldesc.h`.
const SIZE: u32 = 0xfff;
const LENGTH_SHIFT: u32 = 12;
const EOF: u32 = 1 << 30;
const OWNER: u32 = 1 << 31;

pub(crate) const AS_A_SLAVE: &str = "a use as a slave";
const LIST: &str = "a DMA list outside the SRAM or with no end";

/// The buffers of a DMA list: each one's descriptor, address and bytes.
#[derive(Clone, Debug, Default, PartialEq)]
struct List {
    buffers: Vec<(Place, u32, u32)>,
    /// The buffer and the byte in it that come next.
    at: (usize, u32),
}

impl List {
    /// The list from the descriptor at `link`'s 20 bits of address on, for `bytes` of them.
    /// `filled` takes the bytes each buffer holds, in place of its size.
    fn read(memory: &Memory, link: u32, bytes: u64, filled: bool) -> Option<List> {
        let word = |at| Some(memory.read(sram(at)?, Width::Word));
        let mut list = List::default();
        let mut at = LINK_AT | link;
        let mut held = 0;
        while held < bytes && at != 0 {
            let first = word(at)?;
            let length = if filled {
                first >> LENGTH_SHIFT & SIZE
            } else {
                first & SIZE
            };
            let buffer = word(at + 4)?;
            if length > 0 {
                sram(buffer)?;
                sram(buffer + length - 1)?;
            } else if list.buffers.len() as u64 > bytes {
                return None;
            }
            list.buffers.push((sram(at)?, buffer, length));
            held += u64::from(length);
            at = word(at + 8)?;
        }
        Some(list)
    }

    fn bytes(&self) -> u64 {
        self.buffers.iter().map(|buffer| u64::from(buffer.2)).sum()
    }
}

impl Iterator for List {
    type Item = Place;

    /// Where the next byte lies.
    fn next(&mut self) -> Option<Place> {
        loop {
            let &(_, buffer, length) = self.buffers.get(self.at.0)?;
            if self.at.1 < length {
                self.at.1 += 1;
                return sram(buffer + self.at.1 - 1);
            }
            self.at = (self.at.0 + 1, 0);
        }
    }
}

fn sram(address: u32) -> Option<Place> {
    let place = memory::DRAM.contains(&address).then_some(address);
    place.and_then(memory::place)
}

/// Where a transfer's read data goes.
#[derive(Clone, Debug)]
enum Sink {
    /// The buffer, from this byte of it on.
    Buffer(usize),
    List(List),
}

/// The pads a controller's lines are on. CS0 to CS2 are its own, which most sketches leave alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiPads {
    pub sck: Option<u8>,
    pub mosi: Option<u8>,
    pub miso: Option<u8>,
    pub cs: [Option<u8>; 3],
}

/// Bytes SPI2 or SPI3 sent, told whole in place of their edges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    /// The controller, 0 or 1.
    pub spi: usize,
    pub pads: SpiPads,
    /// When the first clock of them started, and when they are told: as the last clock of the
    /// transfer ends, or where a pad moved before that.
    pub first: Tick,
    pub end: Tick,
    /// The ticks of a clock.
    pub period: u64,
    pub bytes: Vec<u8>,
    /// Whether it reads, from a part whose answer the controller then waits for.
    pub asks: bool,
}

/// What is kept of a transfer to tell its bytes.
#[derive(Clone, Debug)]
struct Whole {
    pads: SpiPads,
    /// MOSI in each clock so far, the first of eight in a byte's high bit.
    out: Vec<u8>,
    /// How many clocks `out` has.
    clocks: u64,
    /// The first clock not told yet.
    from: u64,
    /// The clocks each answer is for, and its bytes.
    heard: Vec<(Clocks, Vec<u8>)>,
}

impl Whole {
    fn push(&mut self, level: bool) {
        if self.clocks.is_multiple_of(8) {
            self.out.push(0);
        }
        let byte = self.out.last_mut().expect("a byte begun");
        *byte |= u8::from(level) << (7 - self.clocks % 8);
        self.clocks += 1;
    }

    /// The whole bytes from the first clock not told yet to before `end`.
    fn bytes(&self, end: u64) -> Vec<u8> {
        let count = (end - self.from) / 8;
        let (at, shift) = ((self.from / 8) as usize, self.from % 8);
        let bytes = &self.out[at..];
        (0..count as usize)
            .map(|n| match shift {
                0 => bytes[n],
                _ => bytes[n] << shift | bytes[n + 1] >> (8 - shift),
            })
            .collect()
    }
}

/// A transfer under way.
#[derive(Clone, Debug)]
struct Run {
    shift: Shift,
    /// The command and the address, the first bit in bit 127, and how many bits they are.
    head: u128,
    heads: u64,
    writes: Clocks,
    lsb_first: bool,
    /// The 64 bytes that go out now, and the list the next come from.
    chunk: [u8; BUFFER],
    list: Option<List>,
    /// The first clock of the next 64 bytes of `list`.
    refill: u64,
    sink: Sink,
    /// The level of MOSI before it.
    rests: bool,
    /// What its bytes are told from in place of its edges.
    whole: Option<Whole>,
}

impl Run {
    /// Fills `chunk` from the list.
    fn fill(&mut self, memory: &Memory) {
        let list = self.list.as_mut().expect("a list to fill from");
        for (byte, place) in self.chunk.iter_mut().zip(list) {
            *byte = memory.read(place, Width::Byte) as u8;
        }
        self.refill += 8 * BUFFER as u64;
    }

    /// The tick the next 64 bytes of a list are due.
    fn refills(&self) -> Tick {
        if self.list.is_some() && self.refill < self.writes.end {
            self.shift.clock(self.refill)
        } else {
            NEVER
        }
    }

    /// The level of MOSI in clock `n`, which keeps the last one where it sends nothing.
    fn mosi(&self, n: u64) -> bool {
        let n = if n < self.writes.start || self.writes.is_empty() {
            if self.heads == 0 {
                return self.rests;
            }
            let n = n.min(self.heads - 1);
            return self.head >> (127 - n) & 1 != 0;
        } else {
            n.min(self.writes.end - 1)
        };
        let bit = n - self.writes.start;
        let byte = self.chunk[(bit / 8) as usize % BUFFER];
        let shift = if self.lsb_first { bit % 8 } else { 7 - bit % 8 };
        byte >> shift & 1 != 0
    }

    /// The first change of a line after `now`.
    fn edge(&self, now: Tick) -> Tick {
        let last = self.shift.clock(self.shift.clocks);
        if self.whole.is_some() && now >= self.shift.begin && now < last {
            last
        } else {
            self.shift.edge(now)
        }
    }

    /// The levels of SCK and MOSI at `now`.
    fn lines(&self, now: Tick) -> [bool; 2] {
        self.shift.lines(now, self.rests, |n| self.mosi(n))
    }

    /// Keeps MOSI's levels in the clocks before `end`, for a transfer told whole. The bytes they
    /// come from are in `chunk`.
    fn keep(&mut self, end: u64) {
        let Some(mut whole) = self.whole.take() else {
            return;
        };
        while whole.clocks < end {
            let n = whole.clocks;
            let bit = n.wrapping_sub(self.writes.start);
            if self.writes.contains(&n) && n + 8 <= end.min(self.writes.end) && (n | bit) % 8 == 0 {
                let byte = self.chunk[(bit / 8) as usize % BUFFER];
                let byte = if self.lsb_first {
                    byte.reverse_bits()
                } else {
                    byte
                };
                whole.out.push(byte);
                whole.clocks += 8;
            } else {
                whole.push(self.mosi(n));
            }
        }
        self.whole = Some(whole);
    }

    /// The bytes a part has by `now` that are not told yet, for a transfer told whole. With
    /// `anew` the part counts its next byte's bits from `now` on.
    fn tell(&mut self, spi: usize, now: Tick, anew: bool) -> Option<Transfer> {
        self.whole.as_ref()?;
        // A part takes each bit at the middle edge of its clock.
        let (first, period, clocks) = (self.shift.first.0, self.shift.period, self.shift.clocks);
        let taken = (now.0 + period).saturating_sub(first + self.shift.part) / period;
        let sent = if self.list.is_some() {
            self.refill
        } else {
            clocks
        };
        let taken = taken.min(sent).min(clocks);
        self.keep(taken);
        let whole = self.whole.as_mut()?;
        let bytes = whole.bytes(taken);
        let from = whole.from;
        whole.from = if anew {
            taken
        } else {
            from + 8 * bytes.len() as u64
        };
        (!bytes.is_empty()).then(|| Transfer {
            spi,
            pads: whole.pads,
            first: Tick(first + from * period),
            end: now,
            period,
            bytes,
            asks: false,
        })
    }

    /// Puts what the parts answered in place of the level of MISO in the clocks they answered.
    fn hear(&mut self) {
        let heard = self.whole.as_ref().map_or(&[][..], |whole| &whole.heard);
        let (reads, lsb_first) = (self.shift.reads.clone(), self.shift.lsb_first);
        for (clocks, bytes) in heard {
            for n in clocks.start.max(reads.start)..clocks.end.min(reads.end) {
                let (at, bit) = (n - clocks.start, n - reads.start);
                let high = bytes[at as usize / 8] >> (7 - at % 8) & 1;
                let shift = if lsb_first { bit % 8 } else { 7 - bit % 8 };
                let byte = &mut self.shift.got[bit as usize / 8];
                *byte = *byte & !(1 << shift) | high << shift;
            }
        }
    }
}

/// What a transfer takes from the rest of the chip as it starts.
pub(crate) struct Around<'a> {
    pub(crate) memory: &'a Memory,
    /// Whether MISO comes through the GPIO matrix.
    pub(crate) matrix: bool,
    /// Whether the DMA has its clock and a channel for this controller.
    pub(crate) dma: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Spi {
    index: usize,
    /// Ticks per APB clock.
    clock: u64,
    regs: [u32; WORDS],
    /// The link of each list started and not yet used, to send and to receive.
    links: [Option<u32>; 2],
    /// The levels it puts on [`OUTPUTS`].
    out: [bool; 5],
    /// CS stays active after the last transfer.
    kept: bool,
    miso: bool,
    /// Whether anything sees each edge of the outputs.
    seen: bool,
    /// The pads of its lines, where the next transfers are told whole.
    whole: Option<SpiPads>,
    /// Whether a part that takes them whole answers on MISO, and whether an answer is owed.
    asks: bool,
    waits: bool,
    /// The bytes told since the last [`Spi::take_told`].
    told: Vec<Transfer>,
    /// The tick of the last step.
    at: Tick,
    run: Option<Run>,
}

impl Spi {
    pub(crate) fn new(index: usize, clock: u64) -> Spi {
        let mut regs = [0; WORDS];
        for (offset, value) in [
            (CTRL, 0x0020_a400),
            (CTRL1, 0x5fff_0000),
            (CTRL2, 0x11),
            (CLOCK, 0x8000_3043),
            (USER, USR_COMMAND | 1 << 6),
            (USER1, 0x5c00_0007),
            (USER2, 0x7000_0000),
            (PIN, 0x6),
            (SLAVE, TRANS_INTEN),
            (SLAVE1, 0x0200_0000),
            (DMA_CONF, 1 << 9),
        ] {
            regs[offset as usize / 4] = value;
        }
        Spi {
            index,
            clock,
            regs,
            links: [None; 2],
            out: [false, false, true, true, true],
            kept: false,
            miso: false,
            seen: false,
            whole: None,
            asks: false,
            waits: false,
            told: Vec::new(),
            at: Tick(0),
            run: None,
        }
    }

    /// Resets the controller, whose pads and MISO stay as they are.
    pub(crate) fn reset(&mut self) {
        *self = Spi {
            miso: self.miso,
            seen: self.seen,
            whole: self.whole,
            asks: self.asks,
            told: std::mem::take(&mut self.told),
            at: self.at,
            ..Spi::new(self.index, self.clock)
        };
    }

    /// Resets the DMA, which drops the lists started and not yet used.
    pub(crate) fn reset_dma(&mut self) {
        self.links = [None; 2];
    }

    /// Follows a change of the APB clock.
    pub(crate) fn reclock(&mut self, clock: u64) -> Result<(), Refused> {
        if self.run.is_some() && clock != self.clock {
            return self.refused("a change of the APB clock in the middle of a transfer");
        }
        self.clock = clock;
        Ok(())
    }

    fn refused<T>(&self, what: &'static str) -> Result<T, Refused> {
        Err(Refused::Setting(PARTS[self.index], what))
    }

    pub(crate) fn runs(&self) -> bool {
        self.run.is_some()
    }

    /// The input it reads: MISO, or D with `SPI_SIO`.
    pub(crate) fn reads(&self) -> u8 {
        if self.reg(USER) & SIO != 0 {
            OUTPUTS[self.index][1]
        } else {
            MISO[self.index]
        }
    }

    /// The levels of [`OUTPUTS`].
    pub(crate) fn out(&self) -> [bool; 5] {
        self.out
    }

    pub(crate) fn interrupt(&self) -> bool {
        self.reg(SLAVE) & (TRANS_INTEN | TRANS_DONE) == TRANS_INTEN | TRANS_DONE
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[offset as usize / 4]
    }

    /// The tick of its next step.
    pub(crate) fn next(&self) -> Tick {
        let Some(run) = self.run.as_ref().filter(|_| !self.waits) else {
            return NEVER;
        };
        let edge = if self.seen { run.edge(self.at) } else { NEVER };
        run.shift.end.min(run.refills()).min(edge)
    }

    /// Tells the bytes sent by `now`, before a pad moves then. With `anew` a part on the bus counts
    /// its next byte's bits from there on, as one does whose CS moves.
    pub(crate) fn tell(&mut self, now: Tick, anew: bool) {
        let Some(run) = &mut self.run else {
            return;
        };
        if let Some(mut told) = run.tell(self.index, now, anew) {
            told.asks = self.asks && !run.shift.reads.is_empty();
            self.waits = told.asks;
            let from = (told.first.0 - run.shift.first.0) / told.period;
            if let Some(whole) = run.whole.as_mut().filter(|_| told.asks) {
                let clocks = from..from + 8 * told.bytes.len() as u64;
                whole.heard.push((clocks, vec![0xff; told.bytes.len()]));
            }
            self.told.push(told);
        }
    }

    /// The parts answered the bytes told last with `miso`.
    pub(crate) fn answered(&mut self, miso: &[u8]) {
        self.waits = false;
        let whole = self.run.as_mut().and_then(|run| run.whole.as_mut());
        if let Some((_, bytes)) = whole.and_then(|whole| whole.heard.last_mut()) {
            bytes.copy_from_slice(miso);
        }
    }

    pub(crate) fn take_told(&mut self) -> std::vec::Drain<'_, Transfer> {
        self.told.drain(..)
    }

    /// The levels of SCK and MOSI at `now`, where [`Spi::out`] may not have them.
    pub(crate) fn hidden(&self, now: Tick) -> Option<[bool; 2]> {
        let run = self.run.as_ref()?;
        (!self.seen || run.whole.is_some()).then(|| run.lines(now))
    }

    /// Whether something sees the outputs from `now` on. With `whole`, its pads, the next transfers
    /// are told whole. One told whole goes on by its edges when its pads change or something else
    /// comes to see them.
    /// With `asks`, a part they go to answers them.
    pub(crate) fn watch(&mut self, now: Tick, seen: bool, whole: Option<SpiPads>, asks: bool) {
        (self.whole, self.asks) = (whole, asks);
        let told = self.run.as_ref().and_then(|run| run.whole.as_ref());
        let changed = told.is_some_and(|told| Some(told.pads) != whole);
        if changed {
            self.tell(now, true);
            self.run.as_mut().expect("a transfer").whole = None;
        }
        if seen && (changed || !self.seen) {
            self.at = self.at.max(now);
            self.put();
        }
        self.seen = seen;
    }

    /// Takes the level of MISO from `now` on.
    pub(crate) fn note(&mut self, now: Tick, miso: bool) {
        if miso != self.miso {
            if let Some(run) = &mut self.run {
                run.shift.sample(now, self.miso);
            }
            self.miso = miso;
        }
    }

    /// Sets the outputs to what the last step's tick gives them.
    fn put(&mut self) {
        let pin = self.reg(PIN);
        let mut active = self.kept;
        self.out[0] = pin & CK_IDLE_EDGE != 0;
        if let Some(run) = &self.run {
            active |= self.at >= run.shift.begin;
            [self.out[0], self.out[1]] = if run.whole.is_some() && self.at < run.shift.end {
                [run.shift.idle, run.rests]
            } else {
                run.lines(self.at)
            };
        }
        for cs in 0..3 {
            let on = active && pin >> cs & 1 == 0;
            self.out[2 + cs] = !on ^ (pin >> (CS_POL_SHIFT + cs as u32) & 1 != 0);
        }
    }

    /// Runs its step due at `now`, which [`Spi::next`] gave.
    pub(crate) fn step(&mut self, now: Tick, memory: &mut Memory) {
        self.at = now;
        let Some(run) = &mut self.run else {
            return;
        };
        if run.refills() <= now {
            run.keep(run.refill);
            run.fill(memory);
        }
        let end = run.shift.end;
        if now >= run.shift.clock(run.shift.clocks) {
            self.tell(now, false);
        }
        if let Some(run) = self.run.as_mut().filter(|_| now >= end) {
            run.shift.sample(now, self.miso);
            run.hear();
            self.put();
            self.finish(memory);
        }
        self.put();
    }

    /// Ends the transfer: what it read goes where it belongs.
    fn finish(&mut self, memory: &mut Memory) {
        let run = self.run.take().expect("a transfer to end");
        if run.list.is_some() {
            self.regs[DMA_INT_RAW as usize / 4] |= OUT_DONE;
        }
        match run.sink {
            Sink::Buffer(from) => {
                for (n, byte) in (from..).zip(run.shift.got) {
                    let (word, shift) = (n % BUFFER / 4, 8 * (n % 4));
                    let word = &mut self.regs[W0 as usize / 4 + word];
                    *word = *word & !(0xff << shift) | u32::from(byte) << shift;
                }
            }
            Sink::List(mut list) => {
                for byte in &run.shift.got {
                    let Some(place) = list.next() else {
                        break;
                    };
                    memory.write(place, Width::Byte, (*byte).into());
                }
                let last = list.at.0;
                for (n, &(place, _, size)) in list.buffers.iter().enumerate().take(last + 1) {
                    let filled = if n == last { list.at.1 } else { size };
                    let first = memory.read(place, Width::Word) & !(SIZE << LENGTH_SHIFT | OWNER);
                    let first = first | filled << LENGTH_SHIFT | if n == last { EOF } else { 0 };
                    memory.write(place, Width::Word, first);
                }
                self.regs[DMA_INT_RAW as usize / 4] |= IN_DONE;
            }
        }
        self.kept = self.reg(PIN) & CS_KEEP_ACTIVE != 0;
        let slave = &mut self.regs[SLAVE as usize / 4];
        let count = (*slave & TRANS_CNT).wrapping_add(1 << TRANS_CNT_SHIFT) & TRANS_CNT;
        *slave = *slave & !TRANS_CNT | count | TRANS_DONE;
    }

    /// The buffer's bytes, `SPI_W0`'s low one first.
    fn buffer(&self) -> [u8; BUFFER] {
        std::array::from_fn(|n| self.regs[W0 as usize / 4 + n / 4].to_le_bytes()[n % 4])
    }

    /// What it is set to that the model does not do.
    fn unmodeled(&self) -> Option<&'static str> {
        let (user, clock) = (self.reg(USER), self.reg(CLOCK));
        let duplex = user & DOUTDIN != 0;
        let field = |shift: u32| clock >> shift & 0x3f;
        let found = [
            (
                self.reg(CTRL) & READ_LINES != 0 || user & WRITE_LINES != 0,
                "two or four data lines",
            ),
            (
                user & SIO != 0 && duplex,
                "MOSI and MISO on one line in full duplex",
            ),
            (
                user & (USER_OTHERS | BYTE_ORDERS) != 0,
                "a hold or a byte order",
            ),
            (
                duplex && user & USR_DUMMY != 0,
                "a dummy phase in full duplex",
            ),
            (
                duplex && user & USR_MISO != 0 && user & USR_MOSI == 0
                    || duplex && self.count(MISO_DLEN) > self.count(MOSI_DLEN),
                "a read longer than the write beside it",
            ),
            (
                self.reg(CTRL2) & OUTPUT_DELAYS != 0,
                "a delay of MOSI or CS",
            ),
            (
                self.reg(PIN) & PIN_OTHERS != 0,
                "no clock, or the clock on a CS pin",
            ),
            (
                clock & CLK_EQU_SYSCLK == 0
                    && (field(0) > field(12) || field(6) > field(12) || field(0) == field(6)),
                "a clock with no edge",
            ),
        ];
        found.into_iter().find_map(|(is, what)| is.then_some(what))
    }

    /// The bits a length register gives, which holds one less.
    fn count(&self, register: u32) -> u64 {
        u64::from(self.reg(register) & 0xff_ffff) + 1
    }

    fn start(&mut self, now: Tick, around: &Around<'_>) -> Result<(), Refused> {
        let &Around {
            memory,
            matrix,
            dma,
        } = around;
        if let Some(what) = self.unmodeled() {
            return self.refused(what);
        }
        let (ctrl, ctrl2, user) = (self.reg(CTRL), self.reg(CTRL2), self.reg(USER));
        let clock = self.reg(CLOCK);
        let (period, high) = if clock & CLK_EQU_SYSCLK != 0 {
            (self.clock, self.clock / 2)
        } else {
            let unit = (u64::from(clock >> 18 & 0x1fff) + 1) * self.clock;
            let (parts, high) = clock_parts(clock);
            (unit * parts, unit * high)
        };
        let starts = user & CK_OUT_EDGE != 0;
        let part = if starts { high } else { period - high };

        let lsb_first = [WR_BIT_ORDER, RD_BIT_ORDER].map(|bit| ctrl & bit != 0);
        let (mut head, mut heads) = (0, 0);
        let mut send = |bytes: &[u8], bits: u64| {
            for bit in 0..bits {
                let byte = bytes[bit as usize / 8];
                let byte = if lsb_first[0] {
                    byte.reverse_bits()
                } else {
                    byte
                };
                let level = byte >> (7 - bit % 8) & 1;
                head |= u128::from(level) << (127 - heads);
                heads += 1;
            }
        };
        if user & USR_COMMAND != 0 {
            let command = self.reg(USER2);
            send(&command.to_le_bytes()[..2], u64::from(command >> 28) + 1);
        }
        if user & USR_ADDR != 0 {
            let address = u64::from(self.reg(ADDR)) << 32 | u64::from(self.reg(SLV_WR_STATUS));
            let bits = u64::from(self.reg(USER1) >> 26) + 1;
            send(&address.to_be_bytes(), bits);
        }
        let dummies = if user & USR_DUMMY != 0 {
            u64::from(self.reg(USER1) & 0xff) + 1
        } else {
            0
        };
        let count = |on: u32, register| {
            if user & on != 0 {
                self.count(register)
            } else {
                0
            }
        };
        let data = heads + dummies;
        let writes = data..data + count(USR_MOSI, MOSI_DLEN);
        let read = if user & DOUTDIN != 0 {
            data
        } else {
            writes.end
        };
        let reads = read..read + count(USR_MISO, MISO_DLEN);
        let clocks = writes.end.max(reads.end);

        let setup = if user & CS_SETUP != 0 {
            (u64::from(ctrl2 & 0xf) + 1) * period
        } else {
            self.clock
        };
        let hold = if user & CS_HOLD != 0 {
            u64::from(ctrl2 >> 4 & 0xf) * period
        } else {
            0
        };
        let begin = Tick(now.0 + self.clock);
        let first = Tick(begin.0 + setup);
        let half = period - part;
        let delay = match (ctrl2 >> MISO_DELAY_MODE_SHIFT & 0x3, starts) {
            (0, _) => 0,
            (1, true) | (2, false) => half,
            _ => period,
        };
        let fixed = u64::from(ctrl2 >> MISO_DELAY_NUM_SHIFT & 0x7) + if matrix { 2 } else { 0 };

        let [out, into] = self.links;
        let out = out.filter(|_| !writes.is_empty());
        let into = into.filter(|_| !reads.is_empty());
        if !dma && out.or(into).is_some() {
            return self.refused("its DMA with no clock or no channel of its own");
        }
        let bytes = |clocks: &Clocks| (clocks.end - clocks.start).div_ceil(8);
        let half = BUFFER / 2;
        let halves = HIGH_HALF.map(|bit| if user & bit != 0 { half } else { 0 });
        let past = |from: usize, clocks: &Clocks| from > 0 && bytes(clocks) > half as u64;
        if past(halves[0], &writes) && out.is_none() || past(halves[1], &reads) && into.is_none() {
            return self.refused("more bytes than the high half of its buffer holds");
        }
        let mut chunk = self.buffer();
        chunk.rotate_left(halves[0]);
        let list = match out {
            Some(link) => match List::read(memory, link, bytes(&writes), true) {
                Some(list) if list.bytes() >= bytes(&writes) => Some(list),
                Some(_) => return self.refused("a DMA list shorter than its transfer"),
                None => return self.refused(LIST),
            },
            None => None,
        };
        let sink = match into {
            Some(0) => Sink::List(List::default()),
            Some(link) => match List::read(memory, link, bytes(&reads), false) {
                Some(list) => Sink::List(list),
                None => return self.refused(LIST),
            },
            None => Sink::Buffer(halves[1]),
        };
        if out.is_some() {
            self.links[0] = None;
        }
        if into.is_some() {
            self.links[1] = None;
        }
        let mut run = Run {
            shift: Shift {
                begin,
                first,
                end: Tick(first.0 + clocks * period + hold + self.clock),
                period,
                part,
                starts,
                idle: self.reg(PIN) & CK_IDLE_EDGE != 0,
                clocks,
                reads,
                lsb_first: lsb_first[1],
                early: delay + fixed * self.clock,
                got: Vec::new(),
                bits: 0,
            },
            head,
            heads,
            refill: writes.start,
            writes,
            lsb_first: lsb_first[0],
            chunk,
            list,
            sink,
            rests: self.out[1],
            whole: None,
        };
        // A part takes MOSI as SCK rises, which modes 0 and 3 are made for.
        if clocks.is_multiple_of(8) && !starts {
            run.whole = self.whole.map(|pads| Whole {
                pads,
                out: Vec::new(),
                clocks: 0,
                from: 0,
                heard: Vec::new(),
            });
        }
        if run.list.is_some() {
            run.fill(memory);
        }
        self.at = now;
        self.run = Some(run);
        self.put();
        Ok(())
    }

    pub(crate) fn read(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            CMD => u32::from(self.run.is_some()) * USR,
            DMA_STATUS | DMA_INT_CLR | SLV_RD_BIT => 0,
            DMA_INT_ST => self.reg(DMA_INT_RAW) & self.reg(DMA_INT_ENA),
            DATE => 0x0160_4270,
            _ if kept(offset) || offset == DMA_INT_RAW => self.reg(offset),
            _ => return None,
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        offset: u32,
        value: u32,
        around: &Around<'_>,
    ) -> Option<Result<(), Refused>> {
        let word = offset as usize / 4;
        match offset {
            CMD if value & !USR != 0 => return Some(self.refused("a command of the flash")),
            CMD if value & USR != 0 && self.run.is_none() => {
                return Some(self.start(now, around));
            }
            SLAVE if value & SLAVE_MODE != 0 => return Some(self.refused(AS_A_SLAVE)),
            SLAVE => {
                let kept = TRANS_CNT | LAST;
                self.regs[word] = self.regs[word] & kept | value & !(kept | SYNC_RESET);
            }
            DMA_CONF if value & DMA_OTHERS != 0 => {
                return Some(self.refused("a loop test or a list that never ends"));
            }
            DMA_CONF => {
                self.regs[word] = value & 0x1_ffff;
                for (link, bit) in self.links.iter_mut().zip([OUT_RST, IN_RST]) {
                    link.take_if(|_| value & bit != 0);
                }
            }
            DMA_OUT_LINK | DMA_IN_LINK => {
                if value & LINK_RESTART != 0 {
                    return Some(self.refused("a DMA list started again"));
                }
                self.regs[word] = value & !(LINK_START | LINK_STOP);
                let link = &mut self.links[usize::from(offset == DMA_IN_LINK)];
                if value & LINK_START != 0 {
                    *link = Some(value & LINK_ADDR);
                } else if value & LINK_STOP != 0 {
                    *link = None;
                }
            }
            DMA_INT_ENA if value != 0 => {
                return Some(self.refused("an interrupt of its DMA"));
            }
            DMA_INT_CLR => self.regs[DMA_INT_RAW as usize / 4] &= !value,
            CMD | DMA_INT_RAW | DMA_INT_ST | DMA_STATUS | SLV_RD_BIT | DATE => {}
            _ if kept(offset) => {
                self.regs[word] = value;
                if offset == PIN {
                    self.put();
                }
            }
            _ => return None,
        }
        Some(Ok(()))
    }
}

/// The registers that read back what a store left.
fn kept(offset: u32) -> bool {
    matches!(offset, ADDR..=SLAVE1 | W0..=W15 | DMA_CONF..=DMA_IN_LINK | DMA_INT_ENA)
        && offset != RD_STATUS
}
