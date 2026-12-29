//! The ST77916 360 by 360 QSPI panel controller as a device. The host's SPI engine gives it each
//! transaction on its bus, and its PWM pin each duty on `BLK`. It reads `RST`, `CS` and `BLK`, and
//! pulses `TE` once a refresh while the firmware has it on.
//!
//! The page numbers are those of the ST77916 sheet, Sitronix V1.0.
//!
//! A command is one 32-bit word, `opcode << 24 | command << 8`, the first 32 bits CS carries,
//! from a transaction's phases and then its bytes. The opcode says how many lanes carry the data
//! after the word, for any command: 0x02 one, 0xA2 two, 0x32 four, and 0x38 four with the
//! command's 24 bits on four too (pp. 69 and 71). The lanes are checked only on bytes past the
//! word. A transaction that ends with CS held leaves its command open, and the next
//! transaction's bytes continue it. The command closes when CS is released or when RST goes
//! low. A register command runs when it closes. A pixel write puts each pixel in the frame
//! memory as it arrives and reports what it drew when it closes.
//!
//! CS is the sender's own, in its transactions, or a plain output of the firmware's on the `CS`
//! pin. While the pin reads low, CS is held whatever a transaction says, and its rise releases
//! it.
//!
//! Commands past the ones the model runs set the chip's power, gamma and row timing, which each
//! glass needs its own values of. They sit on pages that `CSC1` to `CSC4` open. Given the list its
//! glass needs, the model keeps which of those registers hold the list's values. It looks at them
//! each time a person sees a new picture, and tells of the first wrong one of each start.

use std::collections::BTreeMap;
use std::sync::Arc;

use orbe_model::{
    Cs, Cx, Device, Drawn, Drives, Duty, DutyTarget, Error, GlassCheck, HeapPages, Lanes, Levels,
    Panel, Params, Settings, Sha256, Shows, Spi, SpiTarget, State, Stop, TearingLine, Time, View,
    WrongStart,
};

/// The panel's pixels across and down.
pub const WIDTH: u16 = 360;
pub const HEIGHT: u16 = 360;
const ROW_BYTES: usize = WIDTH as usize * 2;
/// The chip's frame memory has 390 rows (p. 119). The glass shows the first `HEIGHT`, and the
/// model keeps no others.
const MEMORY_ROWS: u16 = 390;
/// Rows of the frame memory in one page. A copy copies only the pages a write touched.
const BAND_ROWS: usize = 8;
const BAND_BYTES: usize = BAND_ROWS * ROW_BYTES;
const BANDS: usize = (HEIGHT as usize).div_ceil(BAND_ROWS);

/// It drives `TE`, and reads `RST`, `CS` and `BLK`.
pub(crate) const OUTPUTS: usize = 1;
pub(crate) const WATCH_RST: usize = 0;
pub(crate) const WATCH_CS: usize = 1;
pub(crate) const WATCH_BLK: usize = 2;

/// The write opcode that sends the command's 24 bits on four lanes.
const OPCODE_QUAD_WORD: u32 = 0x38;
/// The opcode that reads a command's parameters back (p. 70).
const OPCODE_READ: u32 = 0x0b;
/// The bits of the word's opcode.
const OPCODE_BITS: u32 = 8;

/// MIPI DCS commands the model runs.
pub(crate) const SWRESET: u8 = 0x01;
pub(crate) const SLPIN: u8 = 0x10;
pub(crate) const SLPOUT: u8 = 0x11;
const INVOFF: u8 = 0x20;
const INVON: u8 = 0x21;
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
const RUN: [u8; 16] = [
    SWRESET, SLPIN, SLPOUT, INVOFF, INVON, DISPOFF, DISPON, CASET, RASET, RAMWR, TEOFF, TEON,
    MADCTL, COLMOD, RAMWRC, TESLWR,
];
/// Command Set Ctrl 1 to 4, `F0h` to `F3h`, which open the pages of settings (pp. 141 to 145).
const CSC1: u8 = 0xf0;
const CSC4: u8 = 0xf3;
/// Their values after any reset (pp. 142 to 145): every page closed.
const CSC_RESET: [u8; 4] = [0x00, 0x10, 0x84, 0x01];

/// The most bytes of a register command the model keeps. The sheet's longest setting is a gamma
/// curve of 14.
pub(crate) const PARAMS: usize = 16;
/// The most bytes the settings of a glass's list hold, at a bit each in [`Registers::right`].
pub(crate) const GLASS_BYTES: usize = 256;
/// The most starts with wrong settings the model tells of, so a sketch that resets its screen in
/// a loop gives no endless list.
const STARTS: usize = 4;

/// MADCTL's row order, column order and row and column exchange bits.
pub(crate) const MY: u8 = 0x80;
pub(crate) const MX: u8 = 0x40;
pub(crate) const MV: u8 = 0x20;

/// The settings its panel carries, by name.
pub(crate) const SETTINGS: [&str; 2] = ["madctl", "colmod"];

/// COLMOD after a reset: 18 bits a pixel.
const COLMOD_RESET: u8 = 0x66;

/// A command that is not one the model runs: a word cut short, phases past it, an opcode the
/// sheet does not have, the wrong lanes, or a window past the chip's frame memory.
const COMMAND: &str = "command";
/// Pixels while the pixel format is not 16 bits.
const PIXEL_FORMAT: &str = "pixel_format";
/// A read, which it answers none.
const READ: &str = "read";
/// TE pulses at each line, or from a line of the firmware's.
const TEARING_LINES: &str = "tearing_lines";

/// The controller and its frame memory, `HEIGHT` rows of `WIDTH` pixels of two bytes, one page
/// per 8 rows. A copy copies the controller whole and the frame memory by the page, so a commit
/// costs the pages a write touched.
#[derive(Clone, Debug)]
pub struct St77916 {
    controller: Controller,
    frame: HeapPages,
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
struct Controller {
    /// RST reads low.
    reset: bool,
    /// The `CS` pin reads low.
    selected: bool,
    registers: Registers,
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

impl State for St77916 {
    fn copy_from(&mut self, source: &St77916) {
        let St77916 {
            controller,
            frame,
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
    /// The first byte of a pixel whose second byte has not come.
    half: Option<u8>,
}

/// Columns `x0` to `x1` and rows `y0` to `y1`, both ends included, before MADCTL maps them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    x0: u16,
    y0: u16,
    x1: u16,
    y1: u16,
}

/// The window a reset on `RST` leaves (pp. 173 and 174): the first 360 rows.
const FULL: Window = Window {
    x0: 0,
    y0: 0,
    x1: WIDTH - 1,
    y1: HEIGHT - 1,
};

impl Window {
    /// The whole frame memory as MV lays it out, which power-on and `SWRESET` leave (pp. 173
    /// and 174).
    fn whole(madctl: u8) -> Window {
        Window {
            x0: 0,
            y0: 0,
            x1: columns(madctl) - 1,
            y1: rows(madctl) - 1,
        }
    }
}

/// How many columns a window can span (p. 172).
fn columns(madctl: u8) -> u16 {
    if madctl & MV == 0 { WIDTH } else { MEMORY_ROWS }
}

/// How many rows a window can span (p. 174).
fn rows(madctl: u8) -> u16 {
    if madctl & MV == 0 { MEMORY_ROWS } else { WIDTH }
}

/// The register state a reset on `RST` sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Registers {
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
    /// `CSC1` to `CSC4`.
    csc: [u8; 4],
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

impl Registers {
    const RESET: Registers = Registers {
        sleep: true,
        display_on: false,
        inverted: false,
        madctl: 0,
        colmod: COLMOD_RESET,
        window: FULL,
        cursor: (0, 0),
        tearing: false,
        stored: [0; 4],
        csc: CSC_RESET,
        right: [0; GLASS_BYTES / 64],
        drawn: false,
        shown: false,
        told: false,
    };
}

impl Device for St77916 {
    const SHOWS: Shows = Shows::Screen {
        kind: "st77916",
        width: WIDTH,
        height: HEIGHT,
        format: "rgb565",
    };

    fn new(_params: &Params<'_>) -> Result<St77916, Error> {
        Ok(St77916 {
            controller: Controller {
                reset: false,
                selected: false,
                registers: Registers {
                    window: Window::whole(0),
                    ..Registers::RESET
                },
                open: IDLE,
                lanes: Lanes::One,
                tearing: TearingLine::default(),
                backlight: None,
                lit: false,
                starts: 0,
                seen: false,
                wrong: false,
            },
            frame: HeapPages::new(BANDS, BAND_BYTES),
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
                settings: Settings::new(
                    &SETTINGS,
                    [registers.madctl, registers.colmod].map(u32::from),
                ),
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
impl St77916 {
    /// How many pages of frame memory a copy of `source` over this would copy.
    pub(crate) fn pages_to_copy(&self, source: &St77916) -> usize {
        let mut frame = self.frame.clone();
        frame.copy_from(&source.frame)
    }
}

impl DutyTarget for St77916 {
    fn duty(&mut self, _cx: &mut Cx, at: Time, duty: Option<Duty>) {
        self.controller.backlight = duty;
        self.look(at, false);
    }
}

impl SpiTarget for St77916 {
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

impl St77916 {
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
            let expect = word_lanes(bits, word);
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
            if spi.lanes != word_lanes(bits, word) {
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
        let opcode = word >> 24;
        let lanes = match opcode {
            0x02 => Some(Lanes::One),
            0xa2 => Some(Lanes::Two),
            0x32 | OPCODE_QUAD_WORD => Some(Lanes::Four),
            _ => None,
        };
        self.controller.open = match lanes {
            Some(lanes) if data.is_empty() || spi.lanes == lanes => {
                self.controller.lanes = lanes;
                self.begin(cx, at, (word >> 8) as u8)
            }
            None if opcode == OPCODE_READ => {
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
    /// whether data follows or not (p. 175).
    fn begin(&mut self, cx: &mut Cx, at: Time, command: u8) -> Open {
        let registers = &mut self.controller.registers;
        if command == RAMWR {
            registers.cursor = (registers.window.x0, registers.window.y0);
        }
        if matches!(command, RAMWR | RAMWRC) && registers.colmod & 0x07 != 0x05 {
            cx.unmodeled(PIXEL_FORMAT, at);
            return Open::Dropped;
        }
        match command {
            RAMWR | RAMWRC => Open::Pixels(Pixels {
                window: registers.window,
                bytes: 0,
                hash: Sha256::new(),
                half: None,
            }),
            _ => Open::Register {
                command,
                params: [0; PARAMS],
                taken: 0,
            },
        }
    }

    fn feed(&mut self, data: &[u8]) {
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
                    let Some(first) = pixels.half.take() else {
                        pixels.half = Some(byte);
                        continue;
                    };
                    let (column, row) = registers.cursor;
                    registers.cursor = advance(pixels.window, registers.cursor);
                    // Past the glass, in the memory's last 30 rows, nothing shows.
                    if column >= WIDTH || row >= HEIGHT {
                        continue;
                    }
                    let (x, y) = place(registers.madctl, (column, row));
                    let (x, y) = (usize::from(x), usize::from(y));
                    let band = self.frame.page_mut(y / BAND_ROWS);
                    let at = (y % BAND_ROWS) * ROW_BYTES + x * 2;
                    band[at..at + 2].copy_from_slice(&[first, byte]);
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
    pub(crate) fn with_glass(self, list: &[Vec<u8>]) -> St77916 {
        St77916 {
            glass: settings(list).into(),
            ..self
        }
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
        let lit = (controller.backlight).map_or(controller.lit, |duty| duty.duty > 0);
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
        if (CSC1..=CSC4).contains(&command) {
            if let Some(&value) = params.first() {
                registers.csc[usize::from(command - CSC1)] = value;
            }
            return;
        }
        for page in open_pages(registers.csc) {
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
        if !RUN.contains(&command) {
            return self.store(command, params);
        }
        // No command it runs reads past the fourth byte.
        let params = &params[..params.len().min(4)];
        let registers = &mut self.controller.registers;
        match command {
            // MADCTL and COLMOD keep their values (pp. 184 and 190).
            SWRESET => {
                *registers = Registers {
                    madctl: registers.madctl,
                    colmod: registers.colmod,
                    window: Window::whole(registers.madctl),
                    ..Registers::RESET
                }
            }
            SLPIN | SLPOUT => registers.sleep = command == SLPIN,
            INVOFF | INVON => registers.inverted = command == INVON,
            DISPOFF | DISPON => registers.display_on = command == DISPON,
            CASET | RASET => {
                let window = &mut registers.window;
                let (start, end, limit) = if command == CASET {
                    (window.x0, window.x1, columns(registers.madctl))
                } else {
                    (window.y0, window.y1, rows(registers.madctl))
                };
                // The bytes that came are stored, and the others keep their values (p. 58).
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
                // With no byte it keeps its value (p. 58).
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
            // A parameter that never came is 0, its default (pp. 181 and 197).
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

impl Controller {
    /// TE pulses while the firmware has it on and the panel is awake (pp. 124 and 181).
    fn follow_tearing(&mut self, at: Time) {
        let runs = self.registers.tearing && !self.registers.sleep;
        self.tearing.set(at, runs);
    }
}

/// The pages `CSC1` to `CSC4` leave open: gamma, command 2, test, CDC and GIP, 0 to 4. Each
/// but gamma needs its enable bit in `CSC1` and its own pair of protection bits, one set and one
/// clear (pp. 141 to 145). The sheet's table puts CDC's enable at bit 6 and its text at bit 7, so
/// either opens it.
fn open_pages([enable, command2, test_cdc, gip]: [u8; 4]) -> impl Iterator<Item = u8> {
    let open = [
        enable & 0x02 != 0,
        enable & 0x01 != 0 && command2 & 0x11 == 0x01,
        enable & 0x08 != 0 && test_cdc & 0x88 == 0x08,
        enable & 0xc0 != 0 && test_cdc & 0x44 == 0x40,
        enable & 0x10 != 0 && gip & 0x11 == 0x10,
    ];
    (0..)
        .zip(open)
        .filter_map(|(page, open)| open.then_some(page))
}

/// What the registers of each page hold after `list`, in the order of page and command. A
/// command the model runs, or one with no page open, sets none.
fn settings(list: &[Vec<u8>]) -> Vec<Setting> {
    let mut csc = CSC_RESET;
    let mut held: BTreeMap<(u8, u8), Vec<u8>> = BTreeMap::new();
    for entry in list {
        let Some((&command, params)) = entry.split_first() else {
            continue;
        };
        if (CSC1..=CSC4).contains(&command) {
            if let Some(&value) = params.first() {
                csc[usize::from(command - CSC1)] = value;
            }
        } else if !RUN.contains(&command) && !params.is_empty() {
            for page in open_pages(csc) {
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
/// [`St77916::with_glass`] takes.
pub(crate) fn setting_bytes(list: &[Vec<u8>]) -> usize {
    settings(list)
        .iter()
        .map(|setting| setting.bytes.len())
        .sum()
}

/// The lanes the next bit of a command word takes, after its first `bits` bits, `word`.
fn word_lanes(bits: u32, word: u32) -> Lanes {
    if bits >= OPCODE_BITS && word >> (bits - OPCODE_BITS) == OPCODE_QUAD_WORD {
        Lanes::Four
    } else {
        Lanes::One
    }
}

/// The frame memory column and row of a pixel at `(column, row)`. MADCTL's MX mirrors the
/// column, MY mirrors the row, and then MV exchanges them.
pub(crate) fn place(madctl: u8, (column, row): (u16, u16)) -> (u16, u16) {
    let column = if madctl & MX != 0 {
        WIDTH - 1 - column
    } else {
        column
    };
    let row = if madctl & MY != 0 {
        HEIGHT - 1 - row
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
            std::mem::size_of::<St77916>() < 4 * 1024,
            "st77916 {}",
            std::mem::size_of::<St77916>()
        );
        assert!(
            std::mem::size_of::<HeapPages>() < 4 * 1024,
            "frame {}",
            std::mem::size_of::<HeapPages>()
        );
    }
}
