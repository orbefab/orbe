//! The SSD1306 128 by 64 OLED controller, and the SH1106 132 by 64 one that many 1.3 inch
//! modules carry in its place, as I2C targets. The host's I2C engine runs `SCL` and `SDA` and
//! hands this device each transfer's bytes. It reads `RES#` and drives nothing. [`Oled`] is
//! either one, as its [`Controller`] says: the RAM width, the reset values and the command table
//! differ, and the bus, the power and the glass's scan are shared.
//!
//! Each write transfer starts with a control byte (datasheet 8.1.5.1). `D/C#`, bit 6, says
//! whether the bytes after it are commands or display data. With `Co`, bit 7, clear, every
//! later byte of the transfer is of that one kind. With `Co` set, one byte of that kind follows
//! and then another control byte. A command is a byte and its parameter bytes, and the decoder
//! keeps a command that is short of its parameters across a STOP, so a parameter may come in a
//! transfer of its own, as Adafruit SSD1306 sends some. Display data goes into the GDDRAM at the
//! address pointer, which moves as the memory addressing mode says (datasheet 10.1.3).
//!
//! The GDDRAM is held by segment: byte `page * columns + seg` holds rows `8 * page` to
//! `8 * page + 7` of segment `seg`, bit 0 the top one, where `columns` is 128 on an SSD1306 and
//! 132 on an SH1106. Segment remap, `A1h`, maps column address `c` to segment `columns - 1 - c`
//! as each byte is written (SSD1306 datasheet 10.1.8, SH1106 V2.3 Table 7, page 15). The rows
//! the glass shows come from the display start line, the display offset, the multiplex ratio,
//! the COM scan direction and the COM pins configuration, as `Scan` maps them and `glass.rs`
//! draws them.
//!
//! The SH1106 has page addressing alone. Its column counter runs to 131 and the page never moves
//! on (SH1106 V2.3, commands 1 and 2, page 19). It has no `20h`, `21h`, `22h`, scroll or `8Dh`,
//! and its sheet says to send no command its table does not list (Command Table, page 31), so
//! each of those is an unknown command, and the bytes an SSD1306 would take as its parameters
//! are commands of their own. `20h`, `8Dh` and `2Eh` alone pass quietly and change nothing,
//! since Adafruit SH110X and U8g2 send them to every SH1106 and real modules run. Its DC-DC
//! converter, `ADh` then `8Ah` or `8Bh`, takes the charge pump's place (command 10, page 22).

use std::fmt::Debug;

use orbe_model::{
    Ack, Cx, Device, Dir, Draw, Drawn, Drives, Error, I2cTarget, Levels, Panel, Params, Settings,
    Sha256, Shows, State, Stop, Time, View,
};

/// The panel's pixels across and down.
pub const WIDTH: u16 = 128;
pub const HEIGHT: u16 = 64;
pub(super) const PAGES: usize = HEIGHT as usize / 8;
/// An SSD1306's GDDRAM, one bit a pixel.
pub const FRAME_BYTES: usize = Ssd1306Controller::COLUMNS * PAGES;
/// An SH1106's display RAM, 132 by 64 bits (SH1106 V2.3, Display Data RAM, page 14).
pub const SH1106_FRAME_BYTES: usize = Sh1106Controller::COLUMNS * PAGES;
/// The pixels on the glass.
const PIXELS: f64 = (WIDTH as usize * HEIGHT as usize) as f64;

/// Watch order: SCL, SDA, RES#, then the supply. `WATCH_VDD` is high at or above the logic
/// minimum.
pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
pub const WATCH_RES: usize = 2;
pub const WATCH_VDD: usize = 3;

/// It drives no output of its own. The I2C engine drives `SDA`.
pub const OUTPUTS: usize = 0;

/// A command byte the model does not know, a parameter outside the range the datasheet allows,
/// a control byte whose low six bits are not zero, or a data byte at an SH1106 column past 131.
const COMMAND: &str = "command";
/// A scroll setup or activation, `26h`, `27h`, `29h`, `2Ah`, `A3h` or `2Fh`. The model keeps
/// the picture still.
const SCROLL: &str = "scroll";
/// A read transfer. The model answers `0xFF`, the released line.
const READ: &str = "read";

/// The settings an SSD1306's panel carries, by name, in [`Registers::settings`] order.
pub const SETTINGS: [&str; 10] = [
    "contrast",
    "entire_on",
    "addressing",
    "start_line",
    "offset",
    "multiplex",
    "segment_remap",
    "com_scan",
    "com_pins",
    "charge_pump",
];

/// The settings an SH1106's panel carries, by name, in [`Registers::settings`] order. `dc_dc` is
/// the byte after `ADh`, `8Bh` with the converter on.
pub const SH1106_SETTINGS: [&str; 9] = [
    "contrast",
    "entire_on",
    "start_line",
    "offset",
    "multiplex",
    "segment_remap",
    "com_scan",
    "com_pins",
    "dc_dc",
];

/// Which controller an [`Oled`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Ssd1306,
    Sh1106,
}

/// What sets one controller apart: its kind, its RAM and the columns of it the glass shows.
pub trait Controller: Clone + Copy + Debug + PartialEq + Send + 'static {
    const VARIANT: Variant;
    /// The kind a reader sees.
    const KIND: &'static str;
    /// The RAM's columns, one segment each.
    const COLUMNS: usize;
    /// The first segment the glass shows. The glass shows `WIDTH` segments from it.
    const FIRST_SEGMENT: usize;
    /// The RAM, `COLUMNS` bytes a page, and that RAM empty.
    type Ram: Clone + Copy + Debug + PartialEq + Send + AsRef<[u8]> + AsMut<[u8]>;
    const EMPTY: Self::Ram;
}

/// The SSD1306: 128 columns, all on the glass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ssd1306Controller;

impl Controller for Ssd1306Controller {
    const VARIANT: Variant = Variant::Ssd1306;
    const KIND: &'static str = "ssd1306";
    const COLUMNS: usize = 128;
    const FIRST_SEGMENT: usize = 0;
    type Ram = [u8; 128 * PAGES];
    const EMPTY: Self::Ram = [0; 128 * PAGES];
}

/// The SH1106: 132 columns, of which a 128 by 64 glass shows segments 2 to 129, the middle
/// ones, so a picture sits in the same place with segment remap on or off. U8g2 sets
/// `default_x_offset` to 2 for this panel (u8x8_d_ssd1306_128x64_noname.c,
/// `u8x8_sh1106_128x64_noname_display_info`), and Adafruit SH110X writes each page from column 2
/// (Adafruit_SH1106G.cpp, `_page_start_offset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sh1106Controller;

impl Controller for Sh1106Controller {
    const VARIANT: Variant = Variant::Sh1106;
    const KIND: &'static str = "sh1106";
    const COLUMNS: usize = 132;
    const FIRST_SEGMENT: usize = 2;
    type Ram = [u8; 132 * PAGES];
    const EMPTY: Self::Ram = [0; 132 * PAGES];
}

/// The SSD1306 controller and its GDDRAM.
pub type Ssd1306 = Oled<Ssd1306Controller>;
/// The SH1106 controller and its display RAM.
pub type Sh1106 = Oled<Sh1106Controller>;

/// The memory addressing modes of `20h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Addressing {
    Horizontal = 0,
    Vertical = 1,
    Page = 2,
}

/// Every register a reset sets (SSD1306 datasheet Table 9-1 and section 10, SH1106 V2.3 Reset
/// Circuit, page 18, and Command Table, pages 30 and 31).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registers {
    pub display_on: bool,
    pub inverted: bool,
    /// `A5h`: every pixel lit whatever the GDDRAM holds.
    pub entire_on: bool,
    pub contrast: u8,
    pub addressing: Addressing,
    /// `21h`, the column window of horizontal and vertical addressing.
    pub columns: (u8, u8),
    /// `22h`, the page window of horizontal and vertical addressing.
    pub pages: (u8, u8),
    /// The column page addressing wraps back to, which `00h` to `1Fh` set.
    pub page_column: u8,
    /// The address pointer: the column and the page the next data byte goes to.
    pub column: u8,
    pub page: u8,
    pub start_line: u8,
    pub offset: u8,
    /// The multiplex ratio less one, 15 to 63.
    pub multiplex: u8,
    /// `A1h`: column address `c` writes segment `127 - c`.
    pub segment_remap: bool,
    /// `C8h`: the COM scan runs from `COM[N-1]` to `COM0`.
    pub com_scan: bool,
    /// The `DAh` byte.
    pub com_pins: u8,
    /// The `8Dh` byte. Bit 2 enables the charge pump. An SSD1306's alone.
    pub charge_pump: u8,
    /// The byte after `ADh`. Bit 0 turns the DC-DC converter on with the display. An SH1106's
    /// alone.
    pub dc_dc: u8,
    /// The column `E0h` saved, which `EEh` returns the counter to. An SH1106's alone.
    pub modify: Option<u8>,
    /// Bit 0, 1 or 2 set once `D5h`, `D9h` or `DBh` took a write, and on an SH1106 bit 3 once
    /// `30h` to `33h` did. The model stores them and they change nothing it draws.
    pub stored: u8,
}

impl Registers {
    /// An SSD1306's reset values.
    pub const RESET: Registers = Registers {
        display_on: false,
        inverted: false,
        entire_on: false,
        contrast: 0x7f,
        addressing: Addressing::Page,
        columns: (0, 127),
        pages: (0, 7),
        page_column: 0,
        column: 0,
        page: 0,
        start_line: 0,
        offset: 0,
        multiplex: 63,
        segment_remap: false,
        com_scan: false,
        com_pins: 0x12,
        charge_pump: 0x10,
        dc_dc: 0,
        modify: None,
        stored: 0,
    };

    /// An SH1106's reset values: contrast `80h`, multiplex 64, alternative COM pads `12h` and
    /// the DC-DC converter on, `8Bh` (SH1106 V2.3 Command Table, pages 30 and 31). The column
    /// window, page window and charge pump are an SSD1306's, and stay at its values.
    pub const SH1106_RESET: Registers = Registers {
        contrast: 0x80,
        dc_dc: 0x8b,
        charge_pump: 0,
        ..Registers::RESET
    };

    const fn reset(variant: Variant) -> Registers {
        match variant {
            Variant::Ssd1306 => Registers::RESET,
            Variant::Sh1106 => Registers::SH1106_RESET,
        }
    }

    fn settings(&self, variant: Variant) -> Settings {
        if variant == Variant::Sh1106 {
            return Settings::new(
                &SH1106_SETTINGS,
                [
                    self.contrast,
                    u8::from(self.entire_on),
                    self.start_line,
                    self.offset,
                    self.multiplex,
                    u8::from(self.segment_remap),
                    u8::from(self.com_scan),
                    self.com_pins,
                    self.dc_dc,
                ]
                .map(u32::from),
            );
        }
        Settings::new(
            &SETTINGS,
            [
                self.contrast,
                u8::from(self.entire_on),
                self.addressing as u8,
                self.start_line,
                self.offset,
                self.multiplex,
                u8::from(self.segment_remap),
                u8::from(self.com_scan),
                self.com_pins,
                self.charge_pump,
            ]
            .map(u32::from),
        )
    }
}

/// What the next byte of a write transfer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// No write transfer is open, or it is a read.
    Closed,
    Control,
    /// Every byte to the STOP, commands or data.
    Stream {
        data: bool,
    },
    /// One byte, then a control byte.
    One {
        data: bool,
    },
}

/// A command short of its parameter bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pending {
    command: u8,
    params: [u8; 6],
    taken: u8,
}

/// An open run of display data: the window it began in, its bytes and their hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    window: (u16, u16, u16, u16),
    bytes: u64,
    hash: Sha256,
}

/// What the panel draws, in ampere, and the supply in volt at and above which it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Supply {
    sleep: f64,
    logic: f64,
    half_lit: f64,
    all_lit: f64,
    holds_above_v: f64,
}

/// The controller and its RAM, 1024 bytes on an SSD1306 and 1056 on an SH1106.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oled<C: Controller> {
    ram: C::Ram,
    registers: Registers,
    /// `VDD` is at or above the logic minimum. Below it the controller is off: the bus gets no
    /// ACK, the GDDRAM is lost, and the registers sit at their reset values until power returns.
    powered: bool,
    /// RES# reads low.
    reset: bool,
    next: Next,
    pending: Option<Pending>,
    run: Option<Run>,
    supply: Supply,
    /// The pixels the glass would light with the display on, counted at each STOP and each
    /// power or reset change. Its draw follows them.
    lit: u16,
}

impl<C: Controller> State for Oled<C> {}

impl<C: Controller> Device for Oled<C> {
    const SHOWS: Shows = Shows::Screen {
        kind: C::KIND,
        width: WIDTH,
        height: HEIGHT,
        format: "mono-pages",
    };

    /// `sleep_na`, `logic_na`, `half_lit_na` and `all_lit_na` are its draw in nanoamperes, as
    /// `PanelDraw` names them, 0 or absent for none, and `holds_above_mv` the supply in
    /// millivolts at and above which it holds.
    fn new(params: &Params<'_>) -> Result<Oled<C>, Error> {
        let amps = |field| match params.int(field).unwrap_or(0) {
            nanoamps @ 0.. => Ok(nanoamps as f64 * 1e-9),
            _ => Err(Error("a draw is 0 or more nanoamperes")),
        };
        let holds_above_v = match params.int("holds_above_mv").unwrap_or(1_000) {
            millivolts @ 1.. => millivolts as f64 * 1e-3,
            _ => return Err(Error("holds_above_mv is more than 0")),
        };
        let supply = Supply {
            sleep: amps("sleep_na")?,
            logic: amps("logic_na")?,
            half_lit: amps("half_lit_na")?,
            all_lit: amps("all_lit_na")?,
            holds_above_v,
        };
        Ok(Oled {
            ram: C::EMPTY,
            registers: Registers::reset(C::VARIANT),
            powered: false,
            reset: false,
            next: Next::Closed,
            pending: None,
            run: None,
            supply,
            lit: 0,
        })
    }

    fn run_until(&mut self, _cx: &mut Cx, _limit: Time) -> Option<Stop> {
        None
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }

    /// `VDD` falling below the logic minimum loses the GDDRAM and holds the controller reset.
    /// Rising back to it is the power-on reset: the registers take their reset values and the
    /// GDDRAM stays empty, which is what a static RAM holds with its supply gone. `RES#` going
    /// low, while the controller is powered, resets every register and drops a command short
    /// of its parameters and an open run of data, with no row. The GDDRAM keeps what it holds
    /// (SSD1306 datasheet 8.9, SH1106 V2.3 Reset Circuit, page 18).
    fn input(&mut self, _cx: &mut Cx, _at: Time, levels: Levels) {
        let powered = levels.high(WATCH_VDD);
        if powered != self.powered {
            self.ram = C::EMPTY;
            self.registers = Registers::reset(C::VARIANT);
            self.next = Next::Closed;
            self.pending = None;
            self.run = None;
            self.powered = powered;
            self.lit = self.count_lit();
        }
        if !self.powered {
            self.reset = false;
            return;
        }
        let low = !levels.high(WATCH_RES);
        if low && !self.reset {
            self.registers = Registers::reset(C::VARIANT);
            self.next = Next::Closed;
            self.pending = None;
            self.run = None;
            self.lit = self.count_lit();
        }
        self.reset = low;
    }

    /// The sleep current with the display off, `RES#` low or `VDD` under its logic minimum.
    /// With the display on, the logic current, and while the charge pump, or an SH1106's DC-DC
    /// converter, is on the pump's current for the pixels lit, on the line through half and all
    /// of them lit.
    fn draw(&self) -> Draw {
        let s = &self.supply;
        let r = &self.registers;
        let amps = if !self.powered || self.reset || !r.display_on {
            s.sleep
        } else if !self.pumped() {
            s.logic
        } else {
            let share = f64::from(self.lit) / PIXELS;
            let pump = s.half_lit + (s.all_lit - s.half_lit) * (2.0 * share - 1.0);
            s.logic + pump.max(0.0)
        };
        Draw {
            amps,
            holds_above_v: s.holds_above_v,
        }
    }

    fn view(&self) -> View<'_> {
        let registers = &self.registers;
        View::Screen {
            frame: self.ram.as_ref(),
            generation: None,
            panel: Panel {
                on: self.powered && registers.display_on,
                inverted: registers.inverted,
                reset: self.reset,
                asleep: !self.powered || !registers.display_on,
                settings: registers.settings(C::VARIANT),
                registers: registers.stored.count_ones() as u16,
                backlight: None,
            },
        }
    }
}

impl<C: Controller> I2cTarget for Oled<C> {
    fn awake(&self) -> bool {
        self.powered && !self.reset
    }

    fn start(&mut self, cx: &mut Cx, at: Time, dir: Dir) {
        if !self.awake() {
            return;
        }
        self.close(cx);
        self.next = match dir {
            Dir::Write => Next::Control,
            Dir::Read => {
                cx.unmodeled(READ, at);
                Next::Closed
            }
        };
    }

    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if !self.awake() {
            return Ack::No;
        }
        match self.next {
            Next::Closed => {}
            Next::Control => {
                if byte & 0x3f != 0 {
                    cx.broke(COMMAND, at);
                }
                let data = byte & 0x40 != 0;
                self.next = if byte & 0x80 != 0 {
                    Next::One { data }
                } else {
                    Next::Stream { data }
                };
            }
            Next::Stream { data } => self.take(cx, at, data, byte),
            Next::One { data } => {
                self.take(cx, at, data, byte);
                self.next = Next::Control;
            }
        }
        Ack::Yes
    }

    fn read(&mut self, _cx: &mut Cx, _at: Time) -> u8 {
        0xff
    }

    fn stop(&mut self, cx: &mut Cx, _at: Time) {
        self.close(cx);
        self.next = Next::Closed;
        self.lit = self.count_lit();
    }
}

impl<C: Controller> Oled<C> {
    #[cfg(test)]
    pub(crate) fn registers(&self) -> &Registers {
        &self.registers
    }

    /// Whether the panel's high voltage is made: an SSD1306's charge pump, `8Dh` bit 2, or an
    /// SH1106's DC-DC converter, the byte after `ADh` bit 0. A module with no outside `VPP`
    /// lights nothing without it (SH1106 V2.3 Table 8, page 22).
    fn pumped(&self) -> bool {
        match C::VARIANT {
            Variant::Ssd1306 => self.registers.charge_pump & 0x04 != 0,
            Variant::Sh1106 => self.registers.dc_dc & 0x01 != 0,
        }
    }

    /// The pixels the glass lights with the display on: each row the scan reaches, from its
    /// GDDRAM row, all of them with entire display on, and flipped by inverse display, as
    /// `glass.rs` draws them.
    fn count_lit(&self) -> u16 {
        let r = &self.registers;
        let scan = Scan {
            start_line: r.start_line,
            offset: r.offset,
            multiplex: r.multiplex,
            remapped: r.com_scan,
            com_pins: r.com_pins,
        };
        let mut lit = 0;
        for y in 0..HEIGHT as u8 {
            let Some(row) = scan.row(y) else {
                continue;
            };
            let (page, bit) = (usize::from(row / 8), row % 8);
            let set = match r.entire_on {
                true => WIDTH,
                false => self.ram.as_ref()[page * C::COLUMNS + C::FIRST_SEGMENT..]
                    [..usize::from(WIDTH)]
                    .iter()
                    .map(|byte| u16::from(byte >> bit & 1))
                    .sum(),
            };
            lit += if r.inverted { WIDTH - set } else { set };
        }
        lit
    }

    fn take(&mut self, cx: &mut Cx, at: Time, data: bool, byte: u8) {
        if data {
            self.put(cx, at, byte);
        } else {
            self.close(cx);
            self.command(cx, at, byte);
        }
    }

    /// Closes an open run of data with its row.
    fn close(&mut self, cx: &mut Cx) {
        let Some(run) = self.run.take() else {
            return;
        };
        let (x0, y0, x1, y1) = run.window;
        let mut hash = [0; 8];
        hash.copy_from_slice(&run.hash.finish()[..8]);
        cx.drew(Drawn {
            x0,
            y0,
            x1,
            y1,
            bytes: run.bytes,
            hash,
        });
    }

    /// The window a run of data that starts now writes: columns and rows, both ends included.
    fn window(&self) -> (u16, u16, u16, u16) {
        let r = &self.registers;
        let rows = |first: u8, last: u8| (u16::from(first) * 8, u16::from(last) * 8 + 7);
        match r.addressing {
            Addressing::Page => {
                let (y0, y1) = rows(r.page, r.page);
                (u16::from(r.column), y0, C::COLUMNS as u16 - 1, y1)
            }
            Addressing::Horizontal | Addressing::Vertical => {
                let (y0, y1) = rows(r.pages.0, r.pages.1);
                (u16::from(r.columns.0), y0, u16::from(r.columns.1), y1)
            }
        }
    }

    /// One byte of display data at the address pointer, which then moves on.
    ///
    /// An SH1106's counter moves along the page to column 131 and stays there, and the page does
    /// not change (SH1106 V2.3, commands 1 and 2, page 19). A column past 131, which `10h` to
    /// `1Fh` can set and the sheet does not list, has no RAM: the byte is lost, rule `command`.
    fn put(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        if self.run.is_none() {
            self.run = Some(Run {
                window: self.window(),
                bytes: 0,
                hash: Sha256::new(),
            });
        }
        let run = self.run.as_mut().expect("a run is open");
        run.bytes += 1;
        run.hash.update(&[byte]);
        let r = &mut self.registers;
        let last = (C::COLUMNS - 1) as u8;
        if r.column > last {
            cx.broke(COMMAND, at);
            return;
        }
        let segment = if r.segment_remap {
            C::COLUMNS - 1 - usize::from(r.column)
        } else {
            usize::from(r.column)
        };
        self.ram.as_mut()[usize::from(r.page) * C::COLUMNS + segment] = byte;
        if C::VARIANT == Variant::Sh1106 {
            r.column = r.column.saturating_add(1).min(last);
            return;
        }
        match r.addressing {
            Addressing::Page => {
                r.column = if r.column >= last {
                    r.page_column
                } else {
                    r.column + 1
                };
            }
            Addressing::Horizontal => {
                if r.column == r.columns.1 || r.column >= last {
                    r.column = r.columns.0;
                    r.page = if r.page == r.pages.1 || r.page >= 7 {
                        r.pages.0
                    } else {
                        r.page + 1
                    };
                } else {
                    r.column += 1;
                }
            }
            Addressing::Vertical => {
                if r.page == r.pages.1 || r.page >= 7 {
                    r.page = r.pages.0;
                    r.column = if r.column == r.columns.1 || r.column >= last {
                        r.columns.0
                    } else {
                        r.column + 1
                    };
                } else {
                    r.page += 1;
                }
            }
        }
    }

    /// One byte of the command stream: a command, or the next parameter of the one pending.
    fn command(&mut self, cx: &mut Cx, at: Time, byte: u8) {
        let pending = match self.pending {
            Some(mut pending) => {
                pending.params[usize::from(pending.taken)] = byte;
                pending.taken += 1;
                pending
            }
            None => Pending {
                command: byte,
                params: [0; 6],
                taken: 0,
            },
        };
        if pending.taken < params(C::VARIANT, pending.command) {
            self.pending = Some(pending);
            return;
        }
        self.pending = None;
        let taken = usize::from(pending.taken);
        self.run(cx, at, pending.command, &pending.params[..taken]);
    }

    /// Runs a whole command, its parameters in `p`.
    fn run(&mut self, cx: &mut Cx, at: Time, command: u8, p: &[u8]) {
        if C::VARIANT == Variant::Sh1106 {
            self.run_sh1106(cx, at, command, p);
            return;
        }
        let r = &mut self.registers;
        let first = p.first().copied().unwrap_or(0);
        match command {
            0x00..=0x0f => {
                r.column = r.column & 0xf0 | command;
                r.page_column = r.column;
            }
            0x10..=0x17 => {
                r.column = (command & 0x07) << 4 | r.column & 0x0f;
                r.page_column = r.column;
            }
            0x20 => match first & 0x03 {
                0 => r.addressing = Addressing::Horizontal,
                1 => r.addressing = Addressing::Vertical,
                2 => r.addressing = Addressing::Page,
                _ => cx.broke(COMMAND, at),
            },
            0x21 => {
                r.columns = (first & 0x7f, p[1] & 0x7f);
                r.column = r.columns.0;
            }
            0x22 => {
                r.pages = (first & 0x07, p[1] & 0x07);
                r.page = r.pages.0;
            }
            0x2e => {}
            0x26 | 0x27 | 0x29 | 0x2a | 0x2f | 0xa3 => cx.unmodeled(SCROLL, at),
            0x40..=0x7f => r.start_line = command & 0x3f,
            0x81 => r.contrast = first,
            0x8d => r.charge_pump = first,
            0xa0 | 0xa1 => r.segment_remap = command == 0xa1,
            0xa4 | 0xa5 => r.entire_on = command == 0xa5,
            0xa6 | 0xa7 => r.inverted = command == 0xa7,
            0xa8 => {
                if first & 0x3f < 15 {
                    cx.broke(COMMAND, at);
                } else {
                    r.multiplex = first & 0x3f;
                }
            }
            0xae | 0xaf => r.display_on = command == 0xaf,
            0xb0..=0xb7 => r.page = command & 0x07,
            0xc0 | 0xc8 => r.com_scan = command == 0xc8,
            0xd3 => r.offset = first & 0x3f,
            0xda => r.com_pins = first & 0x32,
            0xd5 => r.stored |= 1,
            0xd9 => r.stored |= 2,
            0xdb => r.stored |= 4,
            0xe3 => {}
            _ => cx.broke(COMMAND, at),
        }
    }

    /// Runs a whole SH1106 command, its parameters in `p` (SH1106 V2.3, Command Set, pages 19
    /// to 29). A command its table does not list breaks rule `command` and changes nothing, and
    /// takes no parameters, so what follows it is read as commands. `20h`, `8Dh` and `2Eh` are
    /// not in the table either and take no parameters, but they pass without a warning: Adafruit
    /// SH110X sends `20h 10h`, and U8g2's `sh1106_128x64_noname` sends `8Dh 14h`, `20h 00h` and
    /// `2Eh`, and real modules run both. What follows them only moves the column, which both
    /// libraries set again before each page.
    fn run_sh1106(&mut self, cx: &mut Cx, at: Time, command: u8, p: &[u8]) {
        let r = &mut self.registers;
        let first = p.first().copied().unwrap_or(0);
        match command {
            0x00..=0x0f => r.column = r.column & 0xf0 | command,
            0x10..=0x1f => r.column = (command & 0x0f) << 4 | r.column & 0x0f,
            0x30..=0x33 => r.stored |= 8,
            0x40..=0x7f => r.start_line = command & 0x3f,
            0x81 => r.contrast = first,
            0xa0 | 0xa1 => r.segment_remap = command == 0xa1,
            0xa4 | 0xa5 => r.entire_on = command == 0xa5,
            0xa6 | 0xa7 => r.inverted = command == 0xa7,
            0xa8 => r.multiplex = first & 0x3f,
            0xad => match first {
                0x8a | 0x8b => r.dc_dc = first,
                _ => cx.broke(COMMAND, at),
            },
            0xae | 0xaf => r.display_on = command == 0xaf,
            0xb0..=0xb7 => r.page = command & 0x07,
            0xc0..=0xcf => r.com_scan = command & 0x08 != 0,
            0xd3 => r.offset = first & 0x3f,
            0xda => r.com_pins = first & 0x10 | 0x02,
            0xd5 => r.stored |= 1,
            0xd9 => r.stored |= 2,
            0xdb => r.stored |= 4,
            0xe0 => r.modify = Some(r.column),
            0xee => {
                if let Some(column) = r.modify.take() {
                    r.column = column;
                }
            }
            0xe3 | 0x20 | 0x2e | 0x8d => {}
            _ => cx.broke(COMMAND, at),
        }
    }
}

/// How many parameter bytes follow `command` (SSD1306 datasheet Table 9-1, SH1106 V2.3 Command
/// Table, pages 30 and 31).
fn params(variant: Variant, command: u8) -> u8 {
    if variant == Variant::Sh1106 {
        return match command {
            0x81 | 0xa8 | 0xad | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => 1,
            _ => 0,
        };
    }
    match command {
        0x20 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb => 1,
        0x21 | 0x22 | 0xa3 => 2,
        0x29 | 0x2a => 5,
        0x26 | 0x27 => 6,
        _ => 0,
    }
}

/// The settings that pick the GDDRAM row each glass row shows.
pub(super) struct Scan {
    pub(super) start_line: u8,
    pub(super) offset: u8,
    pub(super) multiplex: u8,
    pub(super) remapped: bool,
    pub(super) com_pins: u8,
}

impl Scan {
    /// The GDDRAM row glass row `y` shows, or `None` when the scan does not reach it.
    ///
    /// The panel's row `y` sits on the COM line that row `y` of an alternative, remapped scan
    /// drives. A normal scan, `C0h`, runs the other way, so the picture turns upside down. A
    /// sequential COM pin configuration on this panel puts the scan's row `2y` on the top half's
    /// row `y` and row `2y - 63` on the bottom half's, so the picture shows every other row
    /// twice over. Left and right COM remap, bit 5, swaps the scan's halves. The display offset
    /// moves the picture up by its rows, a row of the scan past the multiplex ratio stays dark,
    /// and the display start line is the GDDRAM row the scan's first row shows (datasheet 10.1.6,
    /// 10.1.12, 10.1.14, 10.1.15 and 10.1.18).
    pub(super) fn row(&self, y: u8) -> Option<u8> {
        let mut line = if self.remapped { y } else { 63 - y };
        if self.com_pins & 0x10 == 0 {
            line = if line < 32 { 2 * line } else { 2 * line - 63 };
        }
        if self.com_pins & 0x20 != 0 {
            line = (line + 32) % 64;
        }
        let counter = (line + self.offset) % 64;
        (counter <= self.multiplex).then_some((counter + self.start_line) % 64)
    }
}
