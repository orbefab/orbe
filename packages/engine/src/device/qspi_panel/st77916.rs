//! The ST77916, a 360 by 360 TFT controller. The page numbers are those of its sheet, Sitronix
//! V1.0.
//!
//! The opcode says how many lanes carry the data after the word, for any command: 0x02 one,
//! 0xA2 two, 0x32 four, and 0x38 four with the command's 24 bits on four too (pp. 69 and 71).
//! 0x0B reads a command's parameters back (p. 70).

use orbe_model::{Lanes, Settings};

use super::{Chip, Framing, MV, MX, MY, Pixel, Table, Window};

/// Command Set Ctrl 1 to 4, `F0h` to `F3h`, which open the pages of settings (pp. 141 to 145).
const CSC1: u8 = 0xf0;
const CSC4: u8 = 0xf3;

/// The settings its panel carries, by name.
const SETTINGS: [&str; 2] = ["madctl", "colmod"];

/// `CSC1` to `CSC4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct St77916 {
    csc: [u8; 4],
}

impl Chip for St77916 {
    const TABLE: Table = Table {
        kind: "st77916",
        width: 360,
        height: 360,
        // Of 390 rows (p. 119) the glass shows the first 360.
        memory_rows: 390,
        format: Pixel::Rgb565,
        // 18 bits a pixel.
        colmod: 0x66,
        // The first 360 rows (pp. 173 and 174).
        window: (359, 359),
        // Pages 173, 174, 184 and 190.
        keeps_layout: true,
        moves: MY | MX | MV,
        even_windows: false,
    };

    /// Every page closed (pp. 142 to 145).
    const RESET: St77916 = St77916 {
        csc: [0x00, 0x10, 0x84, 0x01],
    };

    fn framing(opcode: u32) -> Option<Framing> {
        let (word, data) = match opcode {
            0x02 => (Lanes::One, Lanes::One),
            0xa2 => (Lanes::One, Lanes::Two),
            0x32 => (Lanes::One, Lanes::Four),
            0x38 => (Lanes::Four, Lanes::Four),
            0x0b => return Some(Framing::Read),
            _ => return None,
        };
        Some(Framing::Write {
            word,
            data,
            pixels: false,
        })
    }

    fn pixel(colmod: u8) -> Option<Pixel> {
        (colmod & 0x07 == 0x05).then_some(Pixel::Rgb565)
    }

    fn take(&mut self, command: u8, params: &[u8]) -> bool {
        let csc = (CSC1..=CSC4).contains(&command);
        if csc && let Some(&value) = params.first() {
            self.csc[usize::from(command - CSC1)] = value;
        }
        csc
    }

    /// Gamma, command 2, test, CDC and GIP, 0 to 4. Each but gamma needs its enable bit in
    /// `CSC1` and its own pair of protection bits, one set and one clear (pp. 141 to 145). The
    /// sheet's table puts CDC's enable at bit 6 and its text at bit 7, so either opens it.
    fn pages(&self) -> impl Iterator<Item = u8> {
        let [enable, command2, test_cdc, gip] = self.csc;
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

    fn settings(&self, madctl: u8, colmod: u8, _glass: Window) -> Settings {
        Settings::new(&SETTINGS, [madctl, colmod].map(u32::from))
    }
}
