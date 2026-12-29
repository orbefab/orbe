//! The CO5300, a 480 by 480 AMOLED controller, whose glass makes its own light. The page and
//! section numbers are those of its sheet, Chipone V0.01, 2023.
//!
//! 0x02 carries a command or pixels on one lane. The other write opcodes carry pixels alone, with
//! the word on one lane or on the lanes of the pixels (p. 20). 0x03 reads a command back. 0x3B,
//! 0x38 and 0xFF, which switch the whole bus to two or four lanes and back, are no opcode here,
//! because no library sends them.

use orbe_model::{Lanes, Settings};

use super::{BGR, Chip, Framing, MADCTL, MX, MY, Pixel, Table, Window};

pub(crate) const PTLON: u8 = 0x12;
pub(crate) const ALLPOFF: u8 = 0x22;
pub(crate) const ALLPON: u8 = 0x23;
pub(crate) const IDMON: u8 = 0x39;
/// Deep standby.
pub(crate) const DSTBON: u8 = 0x4f;
/// The brightness, and what turns its control and its dimming on.
pub(crate) const WRDISBV: u8 = 0x51;
pub(crate) const WRCTRLD: u8 = 0x53;
/// The current limit, colour enhancement, high brightness and the source of the picture's
/// timing. 0 turns each off.
pub(crate) const WRACL: u8 = 0x55;
pub(crate) const WRCE: u8 = 0x58;
pub(crate) const HBM: u8 = 0x66;
pub(crate) const DISPMODE: u8 = 0xc2;
/// Bit 7 opens the frame memory to the SPI bus.
pub(crate) const SPIMODE: u8 = 0xc4;
/// The page every later command lands on, and the page that holds the lock of the others.
pub(crate) const PAGE: u8 = 0xfe;
const LOCK_PAGE: u8 = 0x20;
const PASSWORD1: u8 = 0xf4;
const PASSWORD2: u8 = 0xf5;

/// The settings its panel carries, by name. `dbv` is the brightness.
const SETTINGS: [&str; 5] = ["madctl", "colmod", "dbv", "glass_x", "glass_y"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Co5300 {
    page: u8,
    passwords: [u8; 2],
    brightness: u8,
    memory_open: bool,
    standby: bool,
}

impl Chip for Co5300 {
    const TABLE: Table = Table {
        kind: "co5300",
        width: 480,
        height: 480,
        memory_rows: 480,
        format: Pixel::Rgb888,
        // The command list (p. 123) and the register's own table (7.5.32) say 77h, 24 bits a
        // pixel. The table of resets under it says 70h, which is no format.
        colmod: 0x77,
        // 01C5h (7.5.21 and 7.5.22).
        window: (453, 453),
        // Pages of 7.5.21, 7.5.22, 7.5.29 and 7.5.32: `SWRESET` sets the same values.
        keeps_layout: false,
        moves: MY | MX,
        // The restrictions of 7.5.21 and 7.5.22.
        even_windows: true,
    };

    const RESET: Co5300 = Co5300 {
        page: 0,
        passwords: [0xa5; 2],
        brightness: 0,
        memory_open: false,
        standby: false,
    };

    fn framing(opcode: u32) -> Option<Framing> {
        let (word, data) = match opcode {
            0x02 => (Lanes::One, Lanes::One),
            0x72 => (Lanes::One, Lanes::Two),
            0x52 => (Lanes::Two, Lanes::Two),
            0x32 => (Lanes::One, Lanes::Four),
            0x12 => (Lanes::Four, Lanes::Four),
            0x03 => return Some(Framing::Read),
            _ => return None,
        };
        Some(Framing::Write {
            word,
            data,
            pixels: opcode != 0x02,
        })
    }

    /// Bit 7 picks the high format bits over the low (pp. 135 and 176).
    fn pixel(colmod: u8) -> Option<Pixel> {
        let format = if colmod & 0x80 == 0 {
            colmod
        } else {
            colmod >> 4
        };
        match format & 0x07 {
            5 => Some(Pixel::Rgb565),
            6 => Some(Pixel::Rgb666),
            7 => Some(Pixel::Rgb888),
            _ => None,
        }
    }

    fn shared(&self) -> bool {
        self.page == 0
    }

    fn take(&mut self, command: u8, params: &[u8]) -> bool {
        let Some(&value) = params.first() else {
            return false;
        };
        match (self.page, command) {
            (_, PAGE) => self.page = value,
            (LOCK_PAGE, PASSWORD1) => self.passwords[0] = value,
            (LOCK_PAGE, PASSWORD2) => self.passwords[1] = value,
            (0, WRDISBV) => self.brightness = value,
            (0, SPIMODE) => self.memory_open = value & 0x80 != 0,
            (0, DSTBON) => self.standby = value & 0x01 != 0,
            _ => return false,
        }
        true
    }

    /// The page itself. Those past the first take a write once both passwords unlock them (7.1
    /// and 7.3).
    fn pages(&self) -> impl Iterator<Item = u8> {
        let open = self.page == 0 || self.passwords == [0x5a, 0x59];
        open.then_some(self.page).into_iter()
    }

    fn mode(&self, command: u8, params: &[u8]) -> bool {
        let value = params.first().copied();
        self.page == 0
            && match command {
                PTLON | IDMON | ALLPOFF | ALLPON => true,
                // Its other bits are not in the sheet (7.5.29), and libraries set some to turn
                // the picture.
                MADCTL => value.is_some_and(|value| value & !(MY | MX | BGR) != 0),
                // Brightness control off, or a slow change to each new brightness (7.5.40).
                WRCTRLD => value.is_some_and(|value| value & 0x28 != 0x20),
                WRACL | WRCE | HBM | DISPMODE => value.is_some_and(|value| value != 0),
                _ => false,
            }
    }

    fn standby(&self) -> bool {
        self.standby
    }

    fn memory_open(&self) -> bool {
        self.memory_open
    }

    fn lit(&self) -> Option<bool> {
        Some(self.brightness > 0)
    }

    fn settings(&self, madctl: u8, colmod: u8, glass: Window) -> Settings {
        Settings::new(
            &SETTINGS,
            [
                u32::from(madctl),
                u32::from(colmod),
                u32::from(self.brightness),
                u32::from(glass.x0),
                u32::from(glass.y0),
            ],
        )
    }
}
