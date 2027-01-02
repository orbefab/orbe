//! A round panel's controller on a QSPI bus as a device. One model runs the controllers that share
//! the bus framing and the MIPI DCS commands, and each chip is a [`Chip`]: a [`Table`] that sizes
//! its frame memory, and what only that chip has. [`st77916`] and [`co5300`] are those chips. The
//! host's SPI engine gives the model each transaction on its bus, and its PWM pin each duty on
//! `BLK`, on a chip that has one. It reads `RST`, `CS` and `BLK`, and pulses `TE` once a refresh
//! while the firmware has it on.
//!
//! A command is one 32-bit word, `opcode << 24 | command << 8`, the first 32 bits CS carries,
//! from a transaction's phases and then its bytes. The opcode says how many lanes carry the data
//! after the word, and the word's own last 24 bits, as [`Chip::framing`] has it. The lanes are
//! checked only on bytes past the word. A transaction that ends with CS held leaves its command
//! open, and the next transaction's bytes continue it. The command closes when CS is released or
//! when RST goes low. A register command runs when it closes. A pixel write puts each pixel in
//! the frame memory as it arrives and reports what it drew when it closes.
//!
//! CS is the sender's own, in its transactions, or a plain output of the firmware's on the `CS`
//! pin. While the pin reads low, CS is held whatever a transaction says, and its rise releases
//! it.
//!
//! Commands past the ones the model runs set the chip's power, gamma and row timing, which each
//! glass needs its own values of. They sit on pages the firmware opens. Given the list its
//! glass needs, the model keeps which of those registers hold the list's values. It looks at them
//! each time a person sees a new picture, and tells of the first wrong one of each start.

use std::collections::BTreeMap;
use std::sync::Arc;

#[path = "co5300.rs"]
pub mod co5300;
#[path = "st77916.rs"]
pub mod st77916;

use orbe_model::{
    Cs, Cx, Device, Drawn, Drives, Duty, DutyTarget, Error, GlassCheck, HeapPages, Lanes, Levels,
    Panel, Params, Settings, Sha256, Shows, Spi, SpiTarget, State, Stop, TearingLine, Time, View,
    WrongStart, widen,
};

/// Rows of the frame memory in one page. A copy copies only the pages a write touched.
const BAND_ROWS: usize = 8;

/// It drives `TE`, and reads `RST`, `CS` and `BLK`.
pub(crate) const OUTPUTS: usize = 1;
pub(crate) const WATCH_RST: usize = 0;
pub(crate) const WATCH_CS: usize = 1;
pub(crate) const WATCH_BLK: usize = 2;

/// The bits of the word's opcode.
const OPCODE_BITS: u32 = 8;

/// MIPI DCS commands the model runs.
pub(crate) const SWRESET: u8 = 0x01;
pub(crate) const SLPIN: u8 = 0x10;
pub(crate) const SLPOUT: u8 = 0x11;
const INVOFF: u8 = 0x20;
pub(crate) const INVON: u8 = 0x21;
pub(crate) const DISPOFF: u8 = 0x28;
pub(crate) const DISPON: u8 = 0x29;
pub(crate) const CASET: u8 = 0x2a;
pub(crate) const RASET: u8 = 0x2b;
pub(crate) const RAMWR: u8 = 0x2c;
pub(crate) const TEOFF: u8 = 0x34;
pub(crate) const TEON: u8 = 0x35;
pub(crate) const MADCTL: u8 = 0x36;
pub(crate) const COLMOD: u8 = 0x3a;
pub(crate) const RAMWRC: u8 = 0x3c;
pub(crate) const TESLWR: u8 = 0x44;

/// Every command the model runs. The others are settings it stores.
pub(crate) const RUN: [u8; 16] = [
    SWRESET, SLPIN, SLPOUT, INVOFF, INVON, DISPOFF, DISPON, CASET, RASET, RAMWR, TEOFF, TEON,
    MADCTL, COLMOD, RAMWRC, TESLWR,
];
/// The most bytes of a register command the model keeps. The sheet's longest setting is a gamma
/// curve of 14.
pub(crate) const PARAMS: usize = 16;
/// The most bytes the settings of a glass's list hold, at a bit each in [`Registers::right`].
pub(crate) const GLASS_BYTES: usize = 256;
/// The most starts with wrong settings the model tells of, so a sketch that resets its screen in
/// a loop gives no endless list.
const STARTS: usize = 4;

/// MADCTL's row order, column order, row and column exchange and colour order bits.
pub(crate) const MY: u8 = 0x80;
pub(crate) const MX: u8 = 0x40;
pub(crate) const MV: u8 = 0x20;
pub(crate) const BGR: u8 = 0x08;

/// A command that is not one the model runs: a word cut short, phases past it, an opcode the
/// sheet does not have, the wrong lanes, a window past the chip's frame memory, or any command
/// to a chip in deep standby.
const COMMAND: &str = "command";
/// Pixels in a format the model does not draw.
const PIXEL_FORMAT: &str = "pixel_format";
/// A read, which it answers none.
const READ: &str = "read";
/// TE pulses at each line, or from a line of the firmware's.
const TEARING_LINES: &str = "tearing_lines";
/// A mode that would change the picture or its light, which the model stores and does not show.
const PANEL_MODE: &str = "panel_mode";
/// Pixels in a window with an odd start or size, on a chip that takes even ones only.
const ODD_WINDOW: &str = "odd_window";
/// Pixels while the chip's frame memory is closed to the SPI bus.
const MEMORY_CLOSED: &str = "memory_closed";

/// The numbers that set one controller apart from the others the model runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
    /// Its kind in a netlist.
    pub kind: &'static str,
    /// The frame memory's columns and the rows of it a glass can show.
    pub width: u16,
    pub height: u16,
    /// The rows a window can span. Those past `height` the model takes and does not keep.
    pub memory_rows: u16,
    /// How a pixel of the frame memory is kept, which `traces/display-<part>.<format>` holds.
    pub format: Pixel,
    /// COLMOD after a reset on `RST`.
    pub colmod: u8,
    /// The window's last column and row after a reset on `RST`.
    pub window: (u16, u16),
    /// Power-on and `SWRESET` open the window on the whole frame memory, and `SWRESET` keeps
    /// MADCTL and COLMOD. Clear means both do what a reset on `RST` does.
    pub keeps_layout: bool,
    /// The MADCTL bits that move a pixel, of `MY`, `MX` and `MV`.
    pub moves: u8,
    /// A window starts at an even column and row and is an even number of each.
    pub even_windows: bool,
}

/// How the pixels of a write come, and how a frame memory keeps them: 16 bits, red first, or
/// three bytes, red, green and blue, whose low two bits an 18-bit write leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pixel {
    Rgb565,
    Rgb666,
    Rgb888,
}

impl Pixel {
    pub const fn bytes(self) -> usize {
        match self {
            Pixel::Rgb565 => 2,
            Pixel::Rgb666 | Pixel::Rgb888 => 3,
        }
    }

    /// The name of the format in [`Shows::Screen`].
    pub const fn name(self) -> &'static str {
        match self {
            Pixel::Rgb565 => "rgb565",
            Pixel::Rgb666 => "rgb666",
            Pixel::Rgb888 => "rgb888",
        }
    }

    /// `pixel`, which came in this format, at the start of `memory`, kept in its format `kept`.
    /// A narrower channel's top bits repeat below it.
    #[inline]
    fn put(self, pixel: [u8; 3], kept: Pixel, memory: &mut [u8]) {
        let rgb = match self {
            _ if self == kept => pixel,
            Pixel::Rgb565 => widen(u16::from_be_bytes([pixel[0], pixel[1]])),
            Pixel::Rgb666 => pixel.map(|channel| channel & 0xfc | channel >> 6),
            Pixel::Rgb888 => pixel,
        };
        let bytes = kept.bytes();
        memory[..bytes].copy_from_slice(&rgb[..bytes]);
    }
}

/// How a command comes after its opcode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// The word's last 24 bits come on `word` lanes, and the data after it on `data`. An opcode
    /// for `pixels` alone carries no register command.
    Write {
        word: Lanes,
        data: Lanes,
        pixels: bool,
    },
    /// It reads the chip back.
    Read,
}

/// A controller the model runs: its [`Table`], and as a value the registers only it has.
pub trait Chip: Clone + Copy + std::fmt::Debug + PartialEq + Eq + Send + Sync + 'static {
    const TABLE: Table;
    /// Its registers after any reset.
    const RESET: Self;

    /// `None` for an opcode its sheet does not have.
    fn framing(opcode: u32) -> Option<Framing>;

    /// The format `colmod` sets, `None` for one the model does not draw.
    fn pixel(colmod: u8) -> Option<Pixel>;

    /// Whether the commands every chip shares are on the open page.
    fn shared(&self) -> bool {
        true
    }

    /// Sets a register of its own. Whether `command` is one, with its byte.
    fn take(&mut self, command: u8, params: &[u8]) -> bool;

    /// The pages open to the settings of a glass, each a number of the chip's own.
    fn pages(&self) -> impl Iterator<Item = u8>;

    /// Whether `command` asks for a mode the model does not show.
    fn mode(&self, _command: u8, _params: &[u8]) -> bool {
        false
    }

    /// In a sleep that only `RST` ends, which takes no command and loses the frame memory.
    fn standby(&self) -> bool {
        false
    }

    /// Whether the SPI bus may write the frame memory.
    fn memory_open(&self) -> bool {
        true
    }

    /// Whether the glass gives light by the chip's own registers. `None` on a chip whose glass a
    /// backlight lights.
    fn lit(&self) -> Option<bool> {
        None
    }

    /// The settings its panel carries, with the glass's first column and row.
    fn settings(&self, madctl: u8, colmod: u8, glass: Window) -> Settings;
}

/// The controller `C` and its frame memory, a page per 8 rows. A copy copies the controller whole
/// and the frame memory by the page, so a commit costs the pages a write touched.
#[derive(Clone, Debug)]
pub struct QspiPanel<C: Chip> {
    controller: Controller<C>,
    frame: HeapPages,
    /// The columns and rows of the frame memory the glass shows.
    window: Window,
    /// What its glass needs, in the order of page and command. Empty when its part gives no list.
    glass: Arc<[Setting]>,
    /// The first [`STARTS`] starts that showed a picture with settings the glass does not take.
    wrong_starts: Vec<WrongStart>,
}

/// The bytes a glass's list leaves in one register.
#[derive(Debug)]
struct Setting {
    page: u8,
    command: u8,
    bytes: Vec<u8>,
    /// The place of its first byte's bit in [`Registers::right`].
    bit: usize,
}

/// Everything but the frame memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Controller<C> {
    /// RST reads low.
    reset: bool,
    /// The `CS` pin reads low.
    selected: bool,
    registers: Registers<C>,
    open: Open,
    /// The lanes the open command's data takes, as its opcode says.
    lanes: Lanes,
    tearing: TearingLine,
    backlight: Option<Duty>,
    /// The `BLK` pin reads high, which lights the glass while no PWM does.
    lit: bool,
    /// How many starts showed a picture.
    starts: u32,
    /// A person sees a picture.
    seen: bool,
    /// The picture seen came with wrong settings, and some still are.
    wrong: bool,
}

impl<C: Chip> State for QspiPanel<C> {
    fn copy_from(&mut self, source: &QspiPanel<C>) {
        let QspiPanel {
            controller,
            frame,
            window: _,
            glass: _,
            wrong_starts,
        } = self;
        *controller = source.controller;
        frame.copy_from(&source.frame);
        wrong_starts.clone_from(&source.wrong_starts);
    }
}

/// What CS has carried since it fell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    /// The first `bits` bits of the command word, fewer than 32, as `word`.
    Word { bits: u32, word: u32 },
    /// A register command and its first parameter bytes. It runs when it closes.
    Register {
        command: u8,
        params: [u8; PARAMS],
        /// How many of `params` it has.
        taken: u8,
    },
    /// A pixel write, in the window it began with.
    Pixels(Pixels),
    /// A command the model drops, with its data.
    Dropped,
}

/// CS released: no bit of the next command word yet.
const IDLE: Open = Open::Word { bits: 0, word: 0 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pixels {
    window: Window,
    bytes: u64,
    hash: Sha256,
    format: Pixel,
    /// The bytes of a pixel whose last byte has not come, and how many.
    part: [u8; 3],
    taken: usize,
}

/// Columns `x0` to `x1` and rows `y0` to `y1`, both ends included, before MADCTL maps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub x0: u16,
    pub y0: u16,
    pub x1: u16,
    pub y1: u16,
}

impl Window {
    /// From the first column and row to `x1` and `y1`.
    const fn to((x1, y1): (u16, u16)) -> Window {
        Window {
            x0: 0,
            y0: 0,
            x1,
            y1,
        }
    }

    /// Whether it starts at an even column and row and has an even number of each.
    fn even(self) -> bool {
        (self.x0 | self.y0) & 1 == 0 && self.x1 & self.y1 & 1 == 1
    }
}

impl Table {
    /// How many columns and rows a window can span, as MV lays the frame memory out.
    fn spans(&self, madctl: u8) -> (u16, u16) {
        if madctl & self.moves & MV == 0 {
            (self.width, self.memory_rows)
        } else {
            (self.memory_rows, self.width)
        }
    }
}

/// The register state a reset on `RST` sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Registers<C> {
    sleep: bool,
    display_on: bool,
    inverted: bool,
    madctl: u8,
    colmod: u8,
    window: Window,
    /// The next pixel's column and row, which RAMWR sets to the window's corner and RAMWRC
    /// continues from.
    cursor: (u16, u16),
    /// The firmware has TE on.
    tearing: bool,
    /// Bit `c` is set when register command `c`, one the model does not run, took a write.
    stored: [u64; 4],
    /// The registers only this chip has.
    own: C,
    /// Bit `k` is set while byte `k` of the glass's settings holds the list's value. A register
    /// no command has set since the reset counts as wrong, because what a glass starts with is
    /// not known.
    right: [u64; GLASS_BYTES / 64],
    /// A pixel write has landed since the reset.
    drawn: bool,
    /// A picture was seen since the reset.
    shown: bool,
    /// This start's wrong picture was told of.
    told: bool,
}

impl<C: Chip> Registers<C> {
    /// After a reset on `RST`.
    const RESET: Registers<C> = Registers {
        sleep: true,
        display_on: false,
        inverted: false,
        madctl: 0,
        colmod: C::TABLE.colmod,
        window: Window::to(C::TABLE.window),
        cursor: (0, 0),
        tearing: false,
        stored: [0; 4],
        own: C::RESET,
        right: [0; GLASS_BYTES / 64],
        drawn: false,
        shown: false,
        told: false,
    };

    /// After `SWRESET` with these `madctl` and `colmod`, or after power-on.
    fn soft_reset(madctl: u8, colmod: u8) -> Registers<C> {
        if !C::TABLE.keeps_layout {
            return Registers::RESET;
        }
        let (columns, rows) = C::TABLE.spans(madctl);
        Registers {
            madctl,
            colmod,
            window: Window::to((columns - 1, rows - 1)),
            ..Registers::RESET
        }
    }
}

impl<C: Chip> Device for QspiPanel<C> {
    const SHOWS: Shows = Shows::Screen {
        kind: C::TABLE.kind,
        width: C::TABLE.width,
        height: C::TABLE.height,
        format: C::TABLE.format.name(),
    };

    fn new(_params: &Params<'_>) -> Result<QspiPanel<C>, Error> {
        let Table {
            width,
            height,
            colmod,
            format,
            ..
        } = C::TABLE;
        Ok(QspiPanel {
            controller: Controller {
                reset: false,
                selected: false,
                registers: Registers::soft_reset(0, colmod),
                open: IDLE,
                lanes: Lanes::One,
                tearing: TearingLine::default(),
                backlight: None,
                lit: false,
                starts: 0,
                seen: false,
                wrong: false,
            },
            frame: HeapPages::new(
                usize::from(height).div_ceil(BAND_ROWS),
                BAND_ROWS * usize::from(width) * format.bytes(),
            ),
            window: Window::to((width - 1, height - 1)),
            glass: Arc::new([]),
            wrong_starts: Vec::new(),
        })
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let at = self.controller.tearing.run_until(limit)?;
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::new([self.controller.tearing.drive()])
    }

    /// The levels of RST, CS and BLK from `at` on. RST going low resets the registers and drops an
    /// open command with no row. The frame memory keeps its pixels. CS going high closes an open
    /// command.
    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        let low = !levels.high(WATCH_RST);
        let controller = &mut self.controller;
        if low && !controller.reset {
            controller.registers = Registers::RESET;
            controller.open = IDLE;
            controller.follow_tearing(at);
        }
        controller.reset = low;
        let selected = !levels.high(WATCH_CS);
        if controller.selected && !selected {
            self.close(cx, at);
        }
        self.controller.selected = selected;
        self.controller.lit = levels.high(WATCH_BLK);
        self.look(at, false);
    }

    fn shows(&self) -> Shows {
        let Window { x0, y0, x1, y1 } = self.window;
        Shows::Screen {
            kind: C::TABLE.kind,
            width: x1 - x0 + 1,
            height: y1 - y0 + 1,
            format: C::TABLE.format.name(),
        }
    }

    fn view(&self) -> View<'_> {
        let Controller {
            reset,
            registers,
            backlight,
            ..
        } = self.controller;
        let stored: u32 = registers.stored.iter().map(|word| word.count_ones()).sum();
        View::Screen {
            frame: self.frame.bytes(),
            generation: Some(self.frame.newest()),
            panel: Panel {
                on: registers.display_on,
                inverted: registers.inverted,
                reset,
                asleep: registers.sleep,
                settings: (registers.own).settings(registers.madctl, registers.colmod, self.window),
                registers: stored as u16,
                backlight,
            },
        }
    }

    fn glass_check(&self) -> Option<GlassCheck<'_>> {
        if self.glass.is_empty() {
            return None;
        }
        Some(GlassCheck {
            settings: self.glass.len(),
            starts: &self.wrong_starts,
            wrong_now: self.controller.wrong,
        })
    }
}

#[cfg(test)]
impl<C: Chip> QspiPanel<C> {
    /// How many pages of frame memory a copy of `source` over this would copy.
    pub(crate) fn pages_to_copy(&self, source: &QspiPanel<C>) -> usize {
        let mut frame = self.frame.clone();
        frame.copy_from(&source.frame)
    }
}

impl<C: Chip> DutyTarget for QspiPanel<C> {
    fn duty(&mut self, _cx: &mut Cx, at: Time, duty: Option<Duty>) {
        self.controller.backlight = duty;
        self.look(at, false);
    }
}

impl<C: Chip> SpiTarget for QspiPanel<C> {
    fn transaction(&mut self, cx: &mut Cx, at: Time, spi: &Spi) {
        let released = spi.cs == Cs::Released && !self.controller.selected;
        let mut data = &spi.data[..];
        let Some(opened) = self.take_word(cx, at, spi, &mut data) else {
            if released {
                self.close(cx, at);
            }
            return;
        };
        if !data.is_empty()
            && matches!(
                self.controller.open,
                Open::Register { .. } | Open::Pixels(_)
            )
            && spi.lanes != self.controller.lanes
        {
            cx.broke(COMMAND, at);
            if opened {
                self.controller.open = Open::Dropped;
            }
            data = &[];
        }
        self.feed(data);
        if released {
            self.close(cx, at);
        }
    }
}

impl<C: Chip> QspiPanel<C> {
    /// Takes the bits of the command word from the transaction's phases and then from the front
    /// of `data`, and begins the command once all 32 have come. Whether this transaction began
    /// it, or `None` when its phases run past the word or a bit of the word comes on other lanes
    /// than its opcode says, which drops the transaction.
    fn take_word(&mut self, cx: &mut Cx, at: Time, spi: &Spi, data: &mut &[u8]) -> Option<bool> {
        let Open::Word { mut bits, mut word } = self.controller.open else {
            if spi.phases.is_empty() {
                return Some(false);
            }
            cx.broke(COMMAND, at);
            return None;
        };
        for phase in &spi.phases {
            let expect = word_lanes::<C>(bits, word);
            bits += u32::from(phase.bits);
            if bits > 32 || phase.lanes != expect {
                cx.broke(COMMAND, at);
                self.controller.open = Open::Dropped;
                return None;
            }
            word = word.unbounded_shl(u32::from(phase.bits)) | phase.value;
        }
        while bits < 32
            && let Some((&byte, rest)) = data.split_first()
        {
            if spi.lanes != word_lanes::<C>(bits, word) {
                cx.broke(COMMAND, at);
                self.controller.open = Open::Dropped;
                return None;
            }
            (bits, word, *data) = (bits + 8, word << 8 | u32::from(byte), rest);
        }
        if bits < 32 {
            self.controller.open = Open::Word { bits, word };
            return Some(false);
        }
        let framing = C::framing(word >> 24);
        self.controller.open = match framing {
            Some(Framing::Write {
                data: lanes,
                pixels,
                ..
            }) if (data.is_empty() || spi.lanes == lanes)
                && (!pixels || matches!((word >> 8) as u8, RAMWR | RAMWRC)) =>
            {
                self.controller.lanes = lanes;
                self.begin(cx, at, (word >> 8) as u8)
            }
            Some(Framing::Read) => {
                cx.unmodeled(READ, at);
                Open::Dropped
            }
            _ => {
                cx.broke(COMMAND, at);
                Open::Dropped
            }
        };
        Some(true)
    }

    /// RAMWR moves the next pixel to the window's corner as it is accepted, before any data and
    /// whether data follows or not (ST77916 V1.0, p. 175).
    fn begin(&mut self, cx: &mut Cx, at: Time, command: u8) -> Open {
        let registers = &mut self.controller.registers;
        if registers.own.standby() {
            cx.broke(COMMAND, at);
            return Open::Dropped;
        }
        if !registers.own.shared() || !matches!(command, RAMWR | RAMWRC) {
            return Open::Register {
                command,
                params: [0; PARAMS],
                taken: 0,
            };
        }
        if command == RAMWR {
            registers.cursor = (registers.window.x0, registers.window.y0);
        }
        if !registers.own.memory_open() {
            cx.broke(MEMORY_CLOSED, at);
            return Open::Dropped;
        }
        let Some(format) = C::pixel(registers.colmod) else {
            cx.unmodeled(PIXEL_FORMAT, at);
            return Open::Dropped;
        };
        if C::TABLE.even_windows && !registers.window.even() {
            cx.broke(ODD_WINDOW, at);
        }
        Open::Pixels(Pixels {
            window: registers.window,
            bytes: 0,
            hash: Sha256::new(),
            format,
            part: [0; 3],
            taken: 0,
        })
    }

    fn feed(&mut self, data: &[u8]) {
        let Table {
            width,
            height,
            format: kept,
            ..
        } = C::TABLE;
        let row_bytes = usize::from(width) * kept.bytes();
        let Controller {
            registers, open, ..
        } = &mut self.controller;
        match open {
            Open::Word { .. } | Open::Dropped => {}
            Open::Register { params, taken, .. } => {
                for &byte in data.iter().take(params.len() - usize::from(*taken)) {
                    params[usize::from(*taken)] = byte;
                    *taken += 1;
                }
            }
            Open::Pixels(pixels) => {
                pixels.bytes += data.len() as u64;
                pixels.hash.update(data);
                for &byte in data {
                    pixels.part[pixels.taken] = byte;
                    pixels.taken += 1;
                    if pixels.taken < pixels.format.bytes() {
                        continue;
                    }
                    pixels.taken = 0;
                    let (column, row) = registers.cursor;
                    registers.cursor = advance(pixels.window, registers.cursor);
                    // Past the rows a glass can show, nothing shows.
                    if column >= width || row >= height {
                        continue;
                    }
                    let (x, y) = place::<C>(registers.madctl, (column, row));
                    let (x, y) = (usize::from(x), usize::from(y));
                    let band = self.frame.page_mut(y / BAND_ROWS);
                    let at = (y % BAND_ROWS) * row_bytes + x * kept.bytes();
                    (pixels.format).put(pixels.part, kept, &mut band[at..]);
                }
            }
        }
    }

    fn close(&mut self, cx: &mut Cx, at: Time) {
        match std::mem::replace(&mut self.controller.open, IDLE) {
            Open::Word { bits: 0, .. } | Open::Dropped => {}
            Open::Word { .. } => cx.broke(COMMAND, at),
            Open::Pixels(pixels) => {
                if pixels.bytes > 0 {
                    self.controller.registers.drawn = true;
                    self.look(at, true);
                    let Window { x0, y0, x1, y1 } = pixels.window;
                    let digest = pixels.hash.finish();
                    let mut hash = [0; 8];
                    hash.copy_from_slice(&digest[..8]);
                    cx.drew(Drawn {
                        x0,
                        y0,
                        x1,
                        y1,
                        bytes: pixels.bytes,
                        hash,
                    });
                }
            }
            Open::Register {
                command,
                params,
                taken,
            } => {
                self.run(cx, at, command, &params[..usize::from(taken)]);
                self.controller.follow_tearing(at);
                self.look(at, false);
            }
        }
    }

    /// The model given the list its glass needs: each entry a command and its parameters, in the
    /// order the list sends them.
    pub(crate) fn with_glass(self, list: &[Vec<u8>]) -> QspiPanel<C> {
        QspiPanel {
            glass: settings::<C>(list).into(),
            ..self
        }
    }

    /// The model on a glass that shows `window` of its frame memory.
    pub(crate) fn with_window(self, window: Window) -> QspiPanel<C> {
        QspiPanel { window, ..self }
    }

    /// How many of the glass's settings do not hold the list's value.
    fn wrong(&self) -> usize {
        let right = &self.controller.registers.right;
        let holds = |bit: usize| right[bit / 64] >> (bit % 64) & 1 == 1;
        self.glass
            .iter()
            .filter(|setting| !(setting.bit..setting.bit + setting.bytes.len()).all(holds))
            .count()
    }

    /// Looks at the settings when a person sees a new picture: a pixel write that lands on a lit
    /// screen, as `landed` says, or the screen turning on or its light over the picture it holds.
    /// A setting sent between two pictures is judged at the next, so half a list is no fault.
    fn look(&mut self, at: Time, landed: bool) {
        if self.glass.is_empty() {
            return;
        }
        let controller = &self.controller;
        let Registers {
            display_on, sleep, ..
        } = controller.registers;
        let lit =
            controller.registers.own.lit().unwrap_or_else(|| {
                (controller.backlight).map_or(controller.lit, |duty| duty.duty > 0)
            });
        let on = !controller.reset && display_on && !sleep && lit;
        let seen = on && controller.registers.drawn;
        let new = seen && (landed || !controller.seen);
        let wrong = if new || controller.wrong {
            self.wrong()
        } else {
            0
        };
        let controller = &mut self.controller;
        controller.seen = seen;
        controller.wrong = seen && wrong > 0;
        if !new {
            return;
        }
        let registers = &mut controller.registers;
        controller.starts += u32::from(!registers.shown);
        registers.shown = true;
        if wrong > 0 && !registers.told && self.wrong_starts.len() < STARTS {
            registers.told = true;
            self.wrong_starts.push(WrongStart {
                at,
                start: controller.starts,
                wrong,
            });
        }
    }

    /// Stores a command the model does not run. One of a page lands on each page that is open.
    fn store(&mut self, command: u8, params: &[u8]) {
        let registers = &mut self.controller.registers;
        registers.stored[usize::from(command / 64)] |= 1 << (command % 64);
        if registers.own.take(command, params) {
            return;
        }
        for page in registers.own.pages() {
            let key = (page, command);
            let Ok(k) = self
                .glass
                .binary_search_by_key(&key, |setting| (setting.page, setting.command))
            else {
                continue;
            };
            let Setting { bytes, bit, .. } = &self.glass[k];
            for (k, (byte, wanted)) in params.iter().zip(bytes).enumerate() {
                let (word, mask) = ((bit + k) / 64, 1 << ((bit + k) % 64));
                if byte == wanted {
                    registers.right[word] |= mask;
                } else {
                    registers.right[word] &= !mask;
                }
            }
        }
    }

    fn run(&mut self, cx: &mut Cx, at: Time, command: u8, params: &[u8]) {
        let own = self.controller.registers.own;
        if own.mode(command, params) {
            cx.unmodeled(PANEL_MODE, at);
        }
        if !own.shared() || !RUN.contains(&command) {
            self.store(command, params);
            if self.controller.registers.own.standby() {
                self.controller.registers.sleep = true;
                self.frame.clear();
            }
            return;
        }
        // No command it runs reads past the fourth byte.
        let params = &params[..params.len().min(4)];
        let registers = &mut self.controller.registers;
        match command {
            SWRESET => *registers = Registers::soft_reset(registers.madctl, registers.colmod),
            SLPIN | SLPOUT => registers.sleep = command == SLPIN,
            INVOFF | INVON => registers.inverted = command == INVON,
            DISPOFF | DISPON => registers.display_on = command == DISPON,
            CASET | RASET => {
                let window = &mut registers.window;
                let (columns, rows) = C::TABLE.spans(registers.madctl);
                let (start, end, limit) = if command == CASET {
                    (window.x0, window.x1, columns)
                } else {
                    (window.y0, window.y1, rows)
                };
                // The bytes that came are stored, and the others keep their values (ST77916 V1.0,
                // p. 58).
                let mut bytes = [0; 4];
                bytes[..2].copy_from_slice(&start.to_be_bytes());
                bytes[2..].copy_from_slice(&end.to_be_bytes());
                bytes[..params.len()].copy_from_slice(params);
                let [s0, s1, e0, e1] = bytes;
                let (start, end) = (u16::from_be_bytes([s0, s1]), u16::from_be_bytes([e0, e1]));
                let ends = params.len() > 2;
                if !params.is_empty() && start > end || ends && end >= limit {
                    return cx.broke(COMMAND, at);
                }
                if command == CASET {
                    (window.x0, window.x1) = (start, end);
                } else {
                    (window.y0, window.y1) = (start, end);
                }
            }
            MADCTL | COLMOD => {
                // With no byte it keeps its value (ST77916 V1.0, p. 58).
                let Some(&value) = params.first() else {
                    return;
                };
                if command == MADCTL {
                    registers.madctl = value;
                } else {
                    registers.colmod = value;
                }
            }
            TEOFF => registers.tearing = false,
            // A parameter that never came is 0, its default (ST77916 V1.0, pp. 181 and 197).
            TEON | TESLWR => {
                registers.tearing = true;
                let once_a_refresh = match command {
                    TEON => params.first().is_none_or(|mode| mode & 1 == 0),
                    _ => params.iter().all(|&line| line == 0),
                };
                if !once_a_refresh {
                    cx.unmodeled(TEARING_LINES, at);
                }
            }
            // A pixel write never comes here.
            _ => {}
        }
    }
}

impl<C: Chip> Controller<C> {
    /// TE pulses while the firmware has it on and the panel is awake (ST77916 V1.0, pp. 124 and
    /// 181; CO5300 V0.01, p. 32).
    fn follow_tearing(&mut self, at: Time) {
        let runs = self.registers.tearing && !self.registers.sleep;
        self.tearing.set(at, runs);
    }
}

/// What the registers of each page hold after `list`, in the order of page and command. A
/// command the model runs, or one with no page open, sets none.
fn settings<C: Chip>(list: &[Vec<u8>]) -> Vec<Setting> {
    let mut own = C::RESET;
    let mut held: BTreeMap<(u8, u8), Vec<u8>> = BTreeMap::new();
    for entry in list {
        let Some((&command, params)) = entry.split_first() else {
            continue;
        };
        let runs = own.shared() && RUN.contains(&command);
        if !runs && !own.take(command, params) && !params.is_empty() {
            for page in own.pages() {
                let bytes = held.entry((page, command)).or_default();
                bytes.resize(bytes.len().max(params.len()), 0);
                bytes[..params.len()].copy_from_slice(params);
            }
        }
    }
    let mut bit = 0;
    held.into_iter()
        .map(|((page, command), bytes)| {
            let first = bit;
            bit += bytes.len();
            Setting {
                page,
                command,
                bytes,
                bit: first,
            }
        })
        .collect()
}

/// How many bytes the settings of `list` hold, which is at most [`GLASS_BYTES`] in a list
/// [`QspiPanel::with_glass`] takes.
pub(crate) fn setting_bytes<C: Chip>(list: &[Vec<u8>]) -> usize {
    settings::<C>(list)
        .iter()
        .map(|setting| setting.bytes.len())
        .sum()
}

/// The lanes the next bit of a command word takes, after its first `bits` bits, `word`.
fn word_lanes<C: Chip>(bits: u32, word: u32) -> Lanes {
    if bits < OPCODE_BITS {
        return Lanes::One;
    }
    match C::framing(word >> (bits - OPCODE_BITS)) {
        Some(Framing::Write { word, .. }) => word,
        _ => Lanes::One,
    }
}

/// The frame memory column and row of a pixel at `(column, row)`. MADCTL's MX mirrors the
/// column, MY mirrors the row, and then MV exchanges them.
pub(crate) fn place<C: Chip>(madctl: u8, (column, row): (u16, u16)) -> (u16, u16) {
    let madctl = madctl & C::TABLE.moves;
    let column = if madctl & MX != 0 {
        C::TABLE.width - 1 - column
    } else {
        column
    };
    let row = if madctl & MY != 0 {
        C::TABLE.height - 1 - row
    } else {
        row
    };
    if madctl & MV != 0 {
        (row, column)
    } else {
        (column, row)
    }
}

/// The next pixel's column and row: along the row, then to the next row at the window's right
/// edge, and back to its top after its bottom row.
fn advance(window: Window, (column, row): (u16, u16)) -> (u16, u16) {
    if column < window.x1 {
        return (column + 1, row);
    }
    let row = if row < window.y1 { row + 1 } else { window.y0 };
    (window.x0, row)
}

#[cfg(test)]
mod size_probe {
    use super::*;

    #[test]
    fn the_frame_bytes_are_not_inside_the_value() {
        assert!(
            std::mem::size_of::<QspiPanel<co5300::Co5300>>() < 4 * 1024,
            "co5300 {}",
            std::mem::size_of::<QspiPanel<co5300::Co5300>>()
        );
        assert!(
            std::mem::size_of::<HeapPages>() < 4 * 1024,
            "frame {}",
            std::mem::size_of::<HeapPages>()
        );
    }
}
