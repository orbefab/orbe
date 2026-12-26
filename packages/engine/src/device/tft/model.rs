//! A colour TFT controller on 4-wire SPI as a device. One model runs the controllers that share
//! the MIPI DCS commands, and a [`Table`] row per chip sizes its frame memory and names what only
//! that chip has. The host's SPI engine gives it each transaction on its bus, and its PWM pin
//! each duty on `BL`. It reads `DC`, `RST` and its supply through watches and drives no pin.
//!
//! Each byte is a command while `DC` reads low and a parameter or pixel byte of the last command
//! while it reads high, at the level `DC` holds when the transaction lands. A release of `CS`
//! pauses a command, and the next transaction goes on with it. A command closes when the next
//! command comes, when `RST` goes low, or when the supply falls under the controller's floor. A
//! register command runs once its last parameter comes. One the next command cuts short keeps
//! the parameters it took and the rest at their old values. A pixel write puts each pixel in the
//! frame memory as it arrives and reports what it drew at each release of `CS` and when it
//! closes.
//!
//! The glass shows a window of the frame memory, which the part's params place. It keeps its
//! reset or sleep picture until the controller has left sleep. Each row names how long a reset
//! and a sleep command hold that picture.

use std::marker::PhantomData;

use orbe_model::{
    Cs, Cx, Device, Drawn, Drives, Duty, DutyTarget, Error, HeapPages, Lanes, Levels, Panel,
    Params, Settings, Sha256, Shows, Spi, SpiTarget, State, Stop, Time, View,
};

/// It drives no pin, and reads `DC`, `RST` and whether its supply is at its floor.
pub(crate) const OUTPUTS: usize = 0;
pub(crate) const WATCH_DC: usize = 0;
pub(crate) const WATCH_RST: usize = 1;
pub(crate) const WATCH_VCC: usize = 2;
pub(crate) const WATCH_CS: usize = 3;
pub(crate) const WATCH_SCLK: usize = 4;

/// `SCLK` rises this many times with `CS` low and no record between, one byte's clocks, before
/// the panel says it cannot read them. A single edge, such as a host setting its clock's idle
/// level, is no byte.
const BARE_CLOCKS: u8 = 8;

/// Rows of the frame memory in one page. A copy copies only the pages a write touched.
const BAND_ROWS: usize = 8;

const MS_PS: u64 = 1_000_000_000;
/// After `SWRESET`, `SLPIN` and `SLPOUT`, the next command waits this long. ST7789V v1.6
/// Table 9 note 7 and sections 9.1.2, 9.1.11 and 9.1.12. ILI9341 V1.11 sections 8.2.2, 8.2.11
/// and 8.2.12. GC9A01A rev 1.0 sections 6.2.3 and 6.2.4, which name the sleep commands and not
/// a software reset.
pub(crate) const BUSY_PS: u64 = 5 * MS_PS;
/// `SLPIN` waits this long after `SLPOUT`, and `SLPOUT` this long after `SLPIN`. The same
/// sections. A reset's own wait is on the row.
pub(crate) const SETTLE_PS: u64 = 120 * MS_PS;

/// The MIPI DCS commands the model runs or watches.
pub(crate) const NOP: u8 = 0x00;
pub(crate) const SWRESET: u8 = 0x01;
pub(crate) const SLPIN: u8 = 0x10;
pub(crate) const SLPOUT: u8 = 0x11;
pub(crate) const PTLON: u8 = 0x12;
pub(crate) const INVOFF: u8 = 0x20;
pub(crate) const INVON: u8 = 0x21;
pub(crate) const DISPOFF: u8 = 0x28;
pub(crate) const DISPON: u8 = 0x29;
pub(crate) const CASET: u8 = 0x2a;
pub(crate) const RASET: u8 = 0x2b;
pub(crate) const RAMWR: u8 = 0x2c;
pub(crate) const VSCRDEF: u8 = 0x33;
pub(crate) const MADCTL: u8 = 0x36;
pub(crate) const VSCRSADD: u8 = 0x37;
pub(crate) const IDMON: u8 = 0x39;
pub(crate) const COLMOD: u8 = 0x3a;
pub(crate) const RAMWRC: u8 = 0x3c;
/// LCM control, on a chip whose row names its reset value.
pub(crate) const LCMCTRL: u8 = 0xc0;

/// MADCTL's row order, column order, exchange and colour order bits.
pub(crate) const MY: u8 = 0x80;
pub(crate) const MX: u8 = 0x40;
pub(crate) const MV: u8 = 0x20;
pub(crate) const BGR: u8 = 0x08;
/// MADCTL's refresh order bits, `ML` for the rows and `MH` for the columns (ST7789V v1.6,
/// 9.1.28). They change the order the glass refreshes in and move no pixel, so the model stores
/// them and does not run that order.
pub(crate) const ML: u8 = 0x10;
pub(crate) const MH: u8 = 0x04;

/// Each LCMCTRL bit that flips a MADCTL bit while it differs from its reset value, and that bit:
/// `XMY`, `XBGR`, `XMX` and `XMV` (ST7789V v1.6, 9.2.10).
const FLIPS: [(u8, u8); 4] = [(0x40, MY), (0x20, BGR), (0x08, MX), (0x02, MV)];
/// LCMCTRL's `XINV`, which flips INVON while it differs from its reset value.
pub(crate) const XINV: u8 = 0x10;
/// LCMCTRL's `XGS`, which flips the gate scan of `GATECTRL`. The model does not run it.
const XGS: u8 = 0x01;

/// The settings its panel carries, by name.
pub(crate) const SETTINGS: [&str; 5] = ["madctl", "colmod", "lcmctrl", "glass_x", "glass_y"];
/// The settings of a panel whose glass is built flipped or inverted: [`SETTINGS`], then those.
pub(crate) const BUILT_SETTINGS: [&str; 8] = [
    "madctl",
    "colmod",
    "lcmctrl",
    "glass_x",
    "glass_y",
    "glass_flip_x",
    "glass_flip_y",
    "glass_inverted",
];

/// A command the controller cannot take as sent: a register command short of parameters, a window
/// whose start is past its end, a pixel past the frame memory, or an ILI9341 `RAMWRC` while the
/// controller is in Sleep In.
const COMMAND: &str = "command";
/// Pixels while the pixel format is not 16 bits.
const PIXEL_FORMAT: &str = "pixel_format";
/// A command that reads the controller back. It answers nothing, and the host reads `0xFF`.
const READ: &str = "read";
/// A scroll that would move the picture, which the model keeps still.
const SCROLL: &str = "scroll";
/// A command inside a wait the sheet sets. It still runs.
const TIMING: &str = "timing";
/// A transaction with a phase on more than one lane, or bits that are not whole bytes.
const BUS: &str = "bus";
/// Partial or idle mode, a MADCTL that sets a refresh order bit, or an LCMCTRL that flips the
/// gate scan. The model stores each and shows the picture without it.
const PANEL_MODE: &str = "panel_mode";
/// A byte's clocks on `SCLK` with `CS` low and no record, as bit-banged SPI gives. The model
/// reads records only.
const BIT_BANG: &str = "bit_bang";

/// One controller's row: what sets it apart from the others the model runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
    /// Its kind in a netlist.
    pub kind: &'static str,
    /// The frame memory's columns and rows, with MADCTL's MV clear.
    pub width: u16,
    pub height: u16,
    /// COLMOD after power-on and a hardware reset.
    pub colmod: u8,
    /// LCMCTRL after any reset, on a chip that has the register.
    pub lcmctrl: Option<u8>,
    /// The commands that read the controller back.
    pub reads: &'static [u8],
    /// `00h` is NOP. A row that leaves it clear stores `00h` with the other unlisted commands.
    pub nop: bool,
    /// `01h` is software reset. A row that leaves it clear stores `01h` and does not reset.
    pub swreset: bool,
    /// The 120 ms before the next `SLPOUT` after `SWRESET` applies when the chip was awake.
    /// Clear means that wait applies when the chip was asleep.
    pub swreset_settle_awake: bool,
    /// With MV set, the page counter steps before the column counter.
    pub page_first_when_mv: bool,
    /// `RAMWRC` is available in Sleep In. A row that leaves it clear warns and does not write.
    pub ramwrc_in_sleep: bool,
    /// The glass is the circle of diameter `width` about its centre. A corner pixel is absent.
    pub round: bool,
    /// After power-on and after `RST` rises, before any command.
    pub reset_command_ps: u64,
    /// After power-on and after `RST` rises, before `SLPOUT`.
    pub reset_sleep_out_ps: u64,
    /// The power-on column end when it is not the last column of the frame memory.
    pub power_on_x1: Option<u16>,
}

/// A controller the model runs, by its row.
pub trait Sheet: Clone + Copy + std::fmt::Debug + PartialEq + Eq + Send + Sync + 'static {
    const TABLE: Table;
}

/// The ST7789V, from its v1.6 sheet: 240 by 320 frame memory (8.12), COLMOD `06h` after a
/// hardware reset (9.1.7), LCMCTRL `2Ch` (9.2.10), and the read commands of 9.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum St7789v {}

impl Sheet for St7789v {
    const TABLE: Table = Table {
        kind: "st7789",
        width: 240,
        height: 320,
        colmod: 0x06,
        lcmctrl: Some(0x2c),
        reads: &[
            0x04, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x2e, 0x3e, 0x45, 0x52, 0x54, 0x56,
            0x5f, 0x68, 0xda, 0xdb, 0xdc,
        ],
        nop: true,
        swreset: true,
        // 9.1.2 holds `SLPOUT` for 120 ms when the reset was sent in sleep.
        swreset_settle_awake: false,
        // The table in 8.12 steps the column first with MV set. 8.12's prose and 9.1.33 step
        // the page first. The row follows the table.
        page_first_when_mv: false,
        // 9.1.33 marks RAMWRC available in Sleep In.
        ramwrc_in_sleep: true,
        round: false,
        reset_command_ps: BUSY_PS,
        reset_sleep_out_ps: SETTLE_PS,
        power_on_x1: None,
    };
}

/// The ILI9341, from Ilitek ILI9341_DS V1.11. Frame memory 240 by 320 (the title and section
/// 7.5). COLMOD after power-on and a hardware reset is `66h`: DPI and DBI are both `110`, 18
/// bits (8.2.33). The command list prints `06h` on Read Display Pixel Format (8.1), and the
/// row follows 8.2.33. There is no LCMCTRL. `C0h` is not that register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ili9341 {}

/// Reads in 8.2: 04h, 09h, 0Ah to 0Fh, 2Eh, 3Eh, 45h, 52h, 54h, 56h, 5Fh, DAh to DCh.
const ILI9341_READS: &[u8] = &[
    0x04, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x2e, 0x3e, 0x45, 0x52, 0x54, 0x56, 0x5f, 0xda,
    0xdb, 0xdc,
];

impl Sheet for Ili9341 {
    const TABLE: Table = Table {
        kind: "ili9341",
        width: 240,
        height: 320,
        colmod: 0x66,
        lcmctrl: None,
        reads: ILI9341_READS,
        nop: true,
        swreset: true,
        // 8.2.2: a software reset during Sleep Out waits 120 ms before the next Sleep Out.
        // A reset during Sleep In does not add that wait. 15.4 note 7 still holds Sleep Out
        // for 120 ms after `RESX` rises.
        swreset_settle_awake: true,
        // Section 9.3's counter table steps the column first for every MADCTL B7, B6 and B5
        // setting. 8.2.24 and 8.2.34 step the page first when B5 is set. The row follows 9.3.
        // 8.2.34 ignores pixels past the window, and wraps when WEMODE is 1. WEMODE resets
        // to 1 (8.3.28), so a write past the window wraps.
        page_first_when_mv: false,
        // 8.2.34 marks RAMWRC unavailable in Sleep In. The bytes are not written.
        ramwrc_in_sleep: false,
        round: false,
        // 15.4 note 7: 5 ms after `RESX` rises before a command, and Sleep Out waits 120 ms.
        reset_command_ps: BUSY_PS,
        reset_sleep_out_ps: SETTLE_PS,
        power_on_x1: None,
    };
}

/// The GC9A01A, from GalaxyCore GC9A01A rev 1.0, 2019-07-02, LCD-DST-3014. The introduction
/// and section 5.3.1 give a 240 by 240 frame memory, pages and columns `0000h` to `00EFh`.
/// Section 5.1 locates each pixel by a (Page, Column) address (Y, X). Its map runs from
/// `(00,00)h` to `(EF,13F)h`, pages `00h` to `EFh` and columns up to `13Fh`, and calls the RAM
/// 320 by 18 by 240 bits. The row follows 5.3.1. COLMOD resets to `66h` (6.2.22). The command
/// list (6.1) has no `00h` and no `01h`. Default tables name a software-reset column, and 6.4.8
/// says a software reset clears Inter_command, with no opcode, so `01h` is stored and does not
/// reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gc9a01 {}

/// Reads in 6.1 and 6.2: 04h, 09h, 45h, DAh, DBh, DCh. There is no `RAMRD`.
const GC9A01_READS: &[u8] = &[0x04, 0x09, 0x45, 0xda, 0xdb, 0xdc];

impl Sheet for Gc9a01 {
    const TABLE: Table = Table {
        kind: "gc9a01",
        width: 240,
        height: 240,
        colmod: 0x66,
        lcmctrl: None,
        reads: GC9A01_READS,
        nop: false,
        swreset: false,
        swreset_settle_awake: false,
        // 5.2 steps the column counter first in every mode, and MV only exchanges the pointers.
        // 6.2.23 steps the page first when B5 is set. The row follows 5.2. 5.2 also wraps a
        // write past the window. 6.2.23's first sentence ignores those pixels, and its WEMODE
        // paragraph wraps when WEMODE is 1. F6h on this sheet (6.3.5) does not define WEMODE.
        page_first_when_mv: false,
        // 6.2.23 marks RAMWRC available in Sleep In.
        ramwrc_in_sleep: true,
        // 5.3.1 displays the square, including `(0, 0)`. The round module's glass is the circle
        // of that square's diameter about its centre, so a corner of the square is off the glass.
        // The sheet does not call the panel round.
        round: true,
        // 6.2.3 and 6.2.4 give 5 ms and 120 ms on the sleep commands. No section gives those
        // waits after `RESX` rises. The 10 us in 4.1.11 is the interface recovery while `RESX`
        // is low, which drops the open command.
        reset_command_ps: 0,
        reset_sleep_out_ps: 0,
        // 6.2.11 power-on column end is `013Fh`. Hardware reset on that page is `00EFh`, the
        // last column. 6.1 prints the same `013Fh` on the column command.
        power_on_x1: Some(0x013f),
    };
}

/// MADCTL as the controller runs it: `madctl` with each bit LCMCTRL flips, where `lcmctrl`
/// differs from `reset`, its value after a reset.
pub(crate) fn effective(madctl: u8, lcmctrl: u8, reset: u8) -> u8 {
    let flipped = lcmctrl ^ reset;
    FLIPS.iter().fold(madctl, |madctl, &(flip, bit)| {
        if flipped & flip != 0 {
            madctl ^ bit
        } else {
            madctl
        }
    })
}

/// The controller of row `C` and its frame memory, `C::TABLE.height` rows of `C::TABLE.width`
/// pixels of two bytes, one page per 8 rows. A copy copies the controller whole and the frame
/// memory by the page, so a commit costs the pages a write touched.
#[derive(Clone, Debug)]
pub struct Tft<C: Sheet> {
    controller: Controller,
    frame: HeapPages,
    sheet: PhantomData<C>,
}

impl<C: Sheet> State for Tft<C> {
    fn copy_from(&mut self, source: &Tft<C>) {
        self.controller = source.controller;
        self.frame.copy_from(&source.frame);
    }
}

/// Everything but the frame memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Controller {
    /// The window of the frame memory the glass shows. The part's params fix it.
    glass: Glass,
    /// The supply is at the controller's floor. Under it the controller is off.
    powered: bool,
    /// `RST` reads low.
    reset: bool,
    /// `DC` reads high.
    data: bool,
    /// `SCLK` reads high.
    clock: bool,
    /// How often `SCLK` rose with `CS` low since `CS` was last high or a record came.
    bare: u8,
    registers: Registers,
    open: Open,
    waits: Waits,
    /// The glass shows the frame memory: the controller is out of sleep and past its waits.
    awake: bool,
    backlight: Option<Duty>,
}

/// Columns `x` to `x + width - 1` and rows `y` to `y + height - 1` of the frame memory, and
/// how the glass is built, scanned from its last column or row, or inverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Glass {
    x: u16,
    y: u16,
    width: u16,
    height: u16,
    flip_x: bool,
    flip_y: bool,
    inverted: bool,
}

impl Glass {
    fn built(&self) -> bool {
        self.flip_x || self.flip_y || self.inverted
    }
}

/// The times the sheet's waits end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waits {
    /// A command before this is early.
    command: Time,
    /// `SLPOUT` before this is early, and the glass leaves sleep no sooner.
    sleep_out: Time,
    /// `SLPIN` before this is early.
    sleep_in: Time,
    /// When the glass leaves its sleep picture, while it waits to.
    wake: Option<Time>,
}

impl Waits {
    /// The waits from a reset that ends at `at`: power-on or `RST` going high. `SWRESET` sets
    /// its own, from the sleep-command waits.
    fn after_reset(at: Time, table: &Table) -> Waits {
        Waits {
            command: later(at, table.reset_command_ps),
            sleep_out: later(at, table.reset_sleep_out_ps),
            sleep_in: Time::ZERO,
            wake: None,
        }
    }
}

fn later(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

/// What the bytes since the last command go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    /// Nothing: no command since a reset, or one that has all its parameters.
    Idle,
    /// A register command and its parameter bytes, each one that has not come still its old
    /// value. It runs once `taken` reaches `want`.
    Register {
        command: u8,
        bytes: [u8; 6],
        taken: u8,
        want: u8,
    },
    /// A pixel write, in the window it began with.
    Pixels(Pixels),
    /// A command whose bytes the model passes over.
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pixels {
    window: Window,
    map: Map,
    /// Bytes and their hash since the last row.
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

/// How a pixel write puts a column and row in the frame memory, from MADCTL as it runs.
/// MV exchanges them, then MX mirrors the frame memory column and MY its row, as the sheet's
/// figure of the display data RAM has it (ST7789V v1.6, Figure 33). A column or row past the
/// frame memory in that order is dropped (9.1.20, 9.1.21).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Map {
    madctl: u8,
    width: u16,
    height: u16,
}

impl Map {
    fn place(self, (column, row): (u16, u16)) -> Option<(u16, u16)> {
        let (x, y) = if self.madctl & MV != 0 {
            (row, column)
        } else {
            (column, row)
        };
        if x >= self.width || y >= self.height {
            return None;
        }
        let x = if self.madctl & MX != 0 {
            self.width - 1 - x
        } else {
            x
        };
        let y = if self.madctl & MY != 0 {
            self.height - 1 - y
        } else {
            y
        };
        Some((x, y))
    }
}

/// The register state a reset sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Registers {
    sleep: bool,
    display_on: bool,
    inverted: bool,
    madctl: u8,
    colmod: u8,
    lcmctrl: u8,
    window: Window,
    /// The next pixel's column and row, which RAMWR sets to the window's corner and RAMWRC
    /// continues from.
    cursor: (u16, u16),
    /// The top fixed area VSCRDEF sets and the start VSCRSADD sets. The picture moves when they
    /// differ.
    scroll: (u16, u16),
    /// Bit `c` is set when command `c`, one the model does not run, took a write.
    stored: [u64; 4],
}

impl Registers {
    /// After power-on. A row may open the column window past the frame memory.
    fn power_on(table: &Table) -> Registers {
        let mut registers = Registers::soft_reset(table, 0, table.colmod);
        if let Some(x1) = table.power_on_x1 {
            registers.window.x1 = x1;
        }
        registers
    }

    /// After `RST` goes low. MADCTL returns to 0, so the window is the whole frame memory.
    fn hardware_reset(table: &Table) -> Registers {
        Registers::soft_reset(table, 0, table.colmod)
    }

    /// After `SWRESET`, which keeps MADCTL and COLMOD (9.1.28, 9.1.32) and sets the window to
    /// the whole frame memory as MADCTL's MV lays it out (9.1.20, 9.1.21).
    fn soft_reset(table: &Table, madctl: u8, colmod: u8) -> Registers {
        let (x1, y1) = if madctl & MV != 0 {
            (table.height - 1, table.width - 1)
        } else {
            (table.width - 1, table.height - 1)
        };
        Registers {
            sleep: true,
            display_on: false,
            inverted: false,
            madctl,
            colmod,
            lcmctrl: table.lcmctrl.unwrap_or(0),
            window: Window {
                x0: 0,
                y0: 0,
                x1,
                y1,
            },
            cursor: (0, 0),
            scroll: (0, 0),
            stored: [0; 4],
        }
    }

    fn store(&mut self, command: u8) {
        self.stored[usize::from(command / 64)] |= 1 << (command % 64);
    }

    fn map(&self, table: &Table) -> Map {
        Map {
            madctl: effective(
                self.madctl,
                self.lcmctrl,
                table.lcmctrl.unwrap_or(self.lcmctrl),
            ),
            width: table.width,
            height: table.height,
        }
    }
}

impl<C: Sheet> Device for Tft<C> {
    const SHOWS: Shows = Shows::Screen {
        kind: C::TABLE.kind,
        width: C::TABLE.width,
        height: C::TABLE.height,
        format: "rgb565",
    };

    /// `glass_x` and `glass_y` place the glass's top left pixel in the frame memory, 0 when
    /// absent, and `glass_width` and `glass_height` size it, the whole frame memory when absent.
    /// The glass lies inside the frame memory. `glass_flip_x`, `glass_flip_y` and
    /// `glass_inverted` are 1 for a glass built scanned from its last column, from its last
    /// row, or inverted, and 0 or absent otherwise.
    fn new(params: &Params<'_>) -> Result<Tft<C>, Error> {
        let table = C::TABLE;
        assert!(
            usize::from(table.height).is_multiple_of(BAND_ROWS),
            "a frame memory is whole pages"
        );
        let field = |name, absent: u16| match params.int(name) {
            None => Ok(absent),
            Some(value) => {
                u16::try_from(value).map_err(|_| Error("a glass field is from 0 to 65535"))
            }
        };
        let flag = |name| match params.int(name) {
            None | Some(0) => Ok(false),
            Some(1) => Ok(true),
            Some(_) => Err(Error("a glass flag is 0 or 1")),
        };
        let glass = Glass {
            x: field("glass_x", 0)?,
            y: field("glass_y", 0)?,
            width: field("glass_width", table.width)?,
            height: field("glass_height", table.height)?,
            flip_x: flag("glass_flip_x")?,
            flip_y: flag("glass_flip_y")?,
            inverted: flag("glass_inverted")?,
        };
        let fits = |start: u16, size: u16, all: u16| {
            size > 0 && u32::from(start) + u32::from(size) <= u32::from(all)
        };
        if !fits(glass.x, glass.width, table.width) || !fits(glass.y, glass.height, table.height) {
            return Err(Error("the glass is a window inside the frame memory"));
        }
        let pages = usize::from(table.height) / BAND_ROWS;
        Ok(Tft {
            controller: Controller {
                glass,
                powered: false,
                reset: false,
                data: false,
                clock: false,
                bare: 0,
                registers: Registers::power_on(&table),
                open: Open::Idle,
                waits: Waits::after_reset(Time::ZERO, &table),
                awake: false,
                backlight: None,
            },
            frame: HeapPages::new(pages, BAND_ROWS * usize::from(table.width) * 2),
            sheet: PhantomData,
        })
    }

    /// The glass leaves its sleep picture at its wake, the one time it stops.
    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let controller = &mut self.controller;
        let at = controller.waits.wake.filter(|&wake| wake <= limit)?;
        controller.waits.wake = None;
        controller.awake = true;
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    /// The supply falling under the controller's floor loses the frame memory and holds the
    /// controller off, and rising back to it is a power-on reset whose waits start there. `RST`
    /// going low, while powered, resets the registers and drops an open command with no row,
    /// and its waits start when it goes high. The frame memory keeps its pixels through it.
    /// A byte's clocks on `SCLK` with `CS` low and no record are bits it cannot read, which
    /// are feature `bit_bang`.
    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        let table = C::TABLE;
        let powered = levels.high(WATCH_VCC);
        let controller = &mut self.controller;
        let clock = levels.high(WATCH_SCLK);
        let rose = clock && !controller.clock;
        controller.clock = clock;
        if levels.high(WATCH_CS) {
            controller.bare = 0;
        } else if rose && powered && !controller.reset {
            controller.bare = controller.bare.saturating_add(1);
            if controller.bare == BARE_CLOCKS {
                cx.unmodeled(BIT_BANG, at);
            }
        }
        if powered != controller.powered {
            if controller.powered {
                self.frame.clear();
            }
            controller.powered = powered;
            controller.registers = Registers::power_on(&table);
            controller.open = Open::Idle;
            controller.awake = false;
            controller.reset = false;
            controller.waits = Waits::after_reset(at, &table);
        }
        if !powered {
            return;
        }
        controller.data = levels.high(WATCH_DC);
        let low = !levels.high(WATCH_RST);
        if low && !controller.reset {
            controller.registers = Registers::hardware_reset(&table);
            controller.open = Open::Idle;
            controller.awake = false;
            controller.waits.wake = None;
        }
        if !low && controller.reset {
            controller.waits = Waits::after_reset(at, &table);
        }
        controller.reset = low;
    }

    fn shows(&self) -> Shows {
        let Glass { width, height, .. } = self.controller.glass;
        Shows::Screen {
            kind: C::TABLE.kind,
            width,
            height,
            format: "rgb565",
        }
    }

    fn view(&self) -> View<'_> {
        let Controller {
            glass,
            powered,
            reset,
            registers,
            awake,
            backlight,
            ..
        } = self.controller;
        let stored: u32 = registers.stored.iter().map(|word| word.count_ones()).sum();
        View::Screen {
            frame: self.frame.bytes(),
            generation: Some(self.frame.newest()),
            panel: Panel {
                on: powered && registers.display_on,
                inverted: registers.inverted,
                reset,
                asleep: !awake,
                settings: if glass.built() {
                    Settings::new(
                        &BUILT_SETTINGS,
                        [
                            u32::from(registers.madctl),
                            u32::from(registers.colmod),
                            u32::from(registers.lcmctrl),
                            u32::from(glass.x),
                            u32::from(glass.y),
                            u32::from(glass.flip_x),
                            u32::from(glass.flip_y),
                            u32::from(glass.inverted),
                        ],
                    )
                } else {
                    Settings::new(
                        &SETTINGS,
                        [
                            u32::from(registers.madctl),
                            u32::from(registers.colmod),
                            u32::from(registers.lcmctrl),
                            u32::from(glass.x),
                            u32::from(glass.y),
                        ],
                    )
                },
                registers: stored as u16,
                backlight,
            },
        }
    }
}

impl<C: Sheet> DutyTarget for Tft<C> {
    fn duty(&mut self, _cx: &mut Cx, _at: Time, duty: Option<Duty>) {
        self.controller.backlight = duty;
    }
}

impl<C: Sheet> SpiTarget for Tft<C> {
    fn transaction(&mut self, cx: &mut Cx, at: Time, spi: &Spi) {
        if !self.controller.powered {
            return;
        }
        self.controller.bare = 0;
        let bits: u32 = spi.phases.iter().map(|phase| u32::from(phase.bits)).sum();
        let one_lane = spi.phases.iter().all(|phase| phase.lanes == Lanes::One)
            && (spi.data.is_empty() || spi.lanes == Lanes::One);
        if !one_lane || !bits.is_multiple_of(8) {
            cx.broke(BUS, at);
        } else {
            let (mut word, mut held) = (0u64, 0u32);
            for phase in &spi.phases {
                word = word << phase.bits | u64::from(phase.value);
                held += u32::from(phase.bits);
                while held >= 8 {
                    held -= 8;
                    self.bytes(cx, at, &[(word >> held) as u8]);
                }
                word &= (1 << held) - 1;
            }
            self.bytes(cx, at, &spi.data);
        }
        if spi.cs == Cs::Released {
            self.pause(cx);
        }
    }
}

impl<C: Sheet> Tft<C> {
    /// Bytes on the bus at `DC`'s level.
    fn bytes(&mut self, cx: &mut Cx, at: Time, bytes: &[u8]) {
        if self.controller.data {
            self.feed(cx, at, bytes);
        } else {
            for &command in bytes {
                self.command(cx, at, command);
            }
        }
    }

    fn command(&mut self, cx: &mut Cx, at: Time, command: u8) {
        let table = C::TABLE;
        self.close(cx, at);
        let controller = &mut self.controller;
        let waits = &mut controller.waits;
        let registers = &mut controller.registers;
        if at < waits.command {
            cx.broke(TIMING, at);
        }
        controller.open = match command {
            NOP if table.nop => Open::Idle,
            SWRESET if table.swreset => {
                // SWRESET cannot come during the sleep out sequence. The model takes that
                // sequence as the 120 ms after SLPOUT (ST7789V v1.6, 9.1.2 and 9.1.12;
                // ILI9341 V1.11, 8.2.2, which likewise gives the sequence no duration).
                if !registers.sleep && at < waits.sleep_in {
                    cx.broke(TIMING, at);
                }
                // ST7789V 9.1.2 adds the 120 ms when the reset was sent in sleep. ILI9341
                // 8.2.2 adds it when the reset was sent in Sleep Out.
                let hold = if table.swreset_settle_awake {
                    !registers.sleep
                } else {
                    registers.sleep
                };
                if hold {
                    waits.sleep_out = later(at, SETTLE_PS);
                }
                *registers = Registers::soft_reset(&table, registers.madctl, registers.colmod);
                waits.command = later(at, BUSY_PS);
                waits.wake = None;
                controller.awake = false;
                Open::Idle
            }
            SLPIN => {
                if !registers.sleep {
                    if at < waits.sleep_in {
                        cx.broke(TIMING, at);
                    }
                    registers.sleep = true;
                    waits.command = later(at, BUSY_PS);
                    waits.wake = None;
                    controller.awake = false;
                }
                Open::Idle
            }
            SLPOUT => {
                if registers.sleep {
                    if at < waits.sleep_out {
                        cx.broke(TIMING, at);
                    }
                    registers.sleep = false;
                    waits.command = later(at, BUSY_PS);
                    waits.sleep_in = later(at, SETTLE_PS);
                    waits.wake = Some(waits.command.max(waits.sleep_out));
                }
                Open::Idle
            }
            INVOFF | INVON => {
                registers.inverted = command == INVON;
                Open::Idle
            }
            DISPOFF | DISPON => {
                registers.display_on = command == DISPON;
                Open::Idle
            }
            CASET | RASET => {
                let Window { x0, y0, x1, y1 } = registers.window;
                let (start, end) = if command == CASET { (x0, x1) } else { (y0, y1) };
                let [s0, s1] = start.to_be_bytes();
                let [e0, e1] = end.to_be_bytes();
                register(command, [s0, s1, e0, e1, 0, 0], 4)
            }
            MADCTL => register(command, [registers.madctl, 0, 0, 0, 0, 0], 1),
            COLMOD => register(command, [registers.colmod, 0, 0, 0, 0, 0], 1),
            LCMCTRL if table.lcmctrl.is_some() => {
                register(command, [registers.lcmctrl, 0, 0, 0, 0, 0], 1)
            }
            VSCRDEF => {
                registers.store(command);
                let [t0, t1] = registers.scroll.0.to_be_bytes();
                register(command, [t0, t1, 0, 0, 0, 0], 6)
            }
            VSCRSADD => {
                registers.store(command);
                let [s0, s1] = registers.scroll.1.to_be_bytes();
                register(command, [s0, s1, 0, 0, 0, 0], 2)
            }
            RAMWR | RAMWRC => {
                if registers.colmod & 0x07 != 0x05 {
                    cx.unmodeled(PIXEL_FORMAT, at);
                    Open::Skip
                } else if command == RAMWRC && registers.sleep && !table.ramwrc_in_sleep {
                    // The row's sheet marks RAMWRC unavailable in Sleep In, so the pixels are
                    // not written. A command the sheet will not take warns `command` and does
                    // not run.
                    cx.broke(COMMAND, at);
                    Open::Skip
                } else {
                    if command == RAMWR {
                        registers.cursor = (registers.window.x0, registers.window.y0);
                    }
                    Open::Pixels(Pixels {
                        window: registers.window,
                        map: registers.map(&table),
                        bytes: 0,
                        hash: Sha256::new(),
                        half: None,
                    })
                }
            }
            _ if table.reads.contains(&command) => {
                cx.unmodeled(READ, at);
                Open::Skip
            }
            _ => {
                if matches!(command, PTLON | IDMON) {
                    cx.unmodeled(PANEL_MODE, at);
                }
                registers.store(command);
                Open::Skip
            }
        };
    }

    fn feed(&mut self, cx: &mut Cx, at: Time, data: &[u8]) {
        let Controller {
            registers, open, ..
        } = &mut self.controller;
        match open {
            Open::Idle | Open::Skip => {}
            Open::Register {
                command,
                bytes,
                taken,
                want,
            } => {
                for &byte in data.iter().take(usize::from(*want - *taken)) {
                    bytes[usize::from(*taken)] = byte;
                    *taken += 1;
                }
                if taken == want {
                    let (command, bytes) = (*command, *bytes);
                    *open = Open::Idle;
                    self.run(cx, at, command, bytes);
                }
            }
            Open::Pixels(pixels) => {
                pixels.bytes += data.len() as u64;
                pixels.hash.update(data);
                let row_bytes = usize::from(pixels.map.width) * 2;
                for &byte in data {
                    let Some(first) = pixels.half.take() else {
                        pixels.half = Some(byte);
                        continue;
                    };
                    match pixels.map.place(registers.cursor) {
                        Some((x, y)) => {
                            let (x, y) = (usize::from(x), usize::from(y));
                            let band = self.frame.page_mut(y / BAND_ROWS);
                            let at = (y % BAND_ROWS) * row_bytes + x * 2;
                            band[at..at + 2].copy_from_slice(&[first, byte]);
                        }
                        None => cx.broke(COMMAND, at),
                    }
                    let page_first = C::TABLE.page_first_when_mv && pixels.map.madctl & MV != 0;
                    registers.cursor = advance(pixels.window, registers.cursor, page_first);
                }
            }
        }
    }

    /// A release of `CS`: an open pixel write reports what it drew since its last row, and goes
    /// on with the next transaction.
    fn pause(&mut self, cx: &mut Cx) {
        if let Open::Pixels(pixels) = &mut self.controller.open {
            if pixels.bytes > 0 {
                cx.drew(row(pixels));
            }
            pixels.bytes = 0;
            pixels.hash = Sha256::new();
        }
    }

    /// The next command closes the open one. A register command short of parameters runs with
    /// those it took.
    fn close(&mut self, cx: &mut Cx, at: Time) {
        match std::mem::replace(&mut self.controller.open, Open::Idle) {
            Open::Idle | Open::Skip => {}
            Open::Register {
                command,
                bytes,
                taken,
                ..
            } => {
                cx.broke(COMMAND, at);
                if taken > 0 {
                    self.run(cx, at, command, bytes);
                }
            }
            Open::Pixels(pixels) => {
                if pixels.bytes > 0 {
                    cx.drew(row(&pixels));
                }
            }
        }
    }

    fn run(&mut self, cx: &mut Cx, at: Time, command: u8, bytes: [u8; 6]) {
        let table = C::TABLE;
        let registers = &mut self.controller.registers;
        let word = |k: usize| u16::from_be_bytes([bytes[k], bytes[k + 1]]);
        match command {
            CASET | RASET => {
                let (start, end) = (word(0), word(2));
                if start > end {
                    return cx.broke(COMMAND, at);
                }
                let window = &mut registers.window;
                if command == CASET {
                    (window.x0, window.x1) = (start, end);
                } else {
                    (window.y0, window.y1) = (start, end);
                }
            }
            MADCTL => {
                registers.madctl = bytes[0];
                if bytes[0] & (ML | MH) != 0 {
                    cx.unmodeled(PANEL_MODE, at);
                }
            }
            COLMOD => registers.colmod = bytes[0],
            LCMCTRL => {
                registers.lcmctrl = bytes[0];
                if (bytes[0] ^ table.lcmctrl.unwrap_or(bytes[0])) & XGS != 0 {
                    cx.unmodeled(PANEL_MODE, at);
                }
            }
            VSCRDEF => registers.scroll.0 = word(0),
            VSCRSADD => {
                registers.scroll.1 = word(0);
                if registers.scroll.1 != registers.scroll.0 {
                    cx.unmodeled(SCROLL, at);
                }
            }
            _ => unreachable!("only a register command runs"),
        }
    }
}

fn register(command: u8, bytes: [u8; 6], want: u8) -> Open {
    Open::Register {
        command,
        bytes,
        taken: 0,
        want,
    }
}

/// The row of what `pixels` drew since its last one.
fn row(pixels: &Pixels) -> Drawn {
    let Window { x0, y0, x1, y1 } = pixels.window;
    let digest = pixels.hash.finish();
    let mut hash = [0; 8];
    hash.copy_from_slice(&digest[..8]);
    Drawn {
        x0,
        y0,
        x1,
        y1,
        bytes: pixels.bytes,
        hash,
    }
}

/// The next pixel's column and row.
///
/// The column steps first, then the row, unless `page_first` is set. That flag is the row's
/// reading of MV. ST7789V v1.6 8.12's table, ILI9341 V1.11 section 9.3's counter table and
/// GC9A01A rev 1.0 section 5.2 step the column first with MV set. ST7789V 8.12's prose and
/// 9.1.33, ILI9341 8.2.24 and 8.2.34, and GC9A01A 6.2.23 step the page first. Each row follows
/// its counter table.
///
/// Past the window's last pixel the write wraps to its first. ST7789V 8.12 (p. 124) says so,
/// and 9.1.33 says a `RAMWRC` ignores those pixels. ILI9341 8.2.34 ignores them and then says
/// WEMODE 1 wraps. WEMODE resets to 1 (8.3.28). GC9A01A 5.2 wraps, and 6.2.23 ignores them.
fn advance(window: Window, (column, row): (u16, u16), page_first: bool) -> (u16, u16) {
    if page_first {
        if row < window.y1 {
            return (column, row + 1);
        }
        let column = if column < window.x1 {
            column + 1
        } else {
            window.x0
        };
        return (column, window.y0);
    }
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
            std::mem::size_of::<Tft<St7789v>>() < 1024,
            "st7789 {}",
            std::mem::size_of::<Tft<St7789v>>()
        );
    }
}
