//! Sketches with the libraries makers use on I2C and SPI, against small stand-ins for the parts.

use std::collections::VecDeque;

use super::i2c::{Memory, PADS, Registers, Target};
use super::run::on_both_roms;
use super::spi::{Bytes, Port};
use super::wired::{Device, Put, wire};
use super::{Rom, chip, flash};
use orbe_espressif::esp32::Tick;

/// The registers of a BME280 (BST-BME280-DS002, table 18) with the readings and trimming words of
/// the BMP280's worked example (BST-BMP280-DS001, 3.11.3), which are 25.08 C and 100653 Pa. The
/// humidity words are made up, and give 55 %.
fn bme280() -> Memory {
    let mut memory = Memory::new();
    let trimming: [i32; 12] = [
        27504, 26435, -1000, 36477, -10685, 3024, 2855, 140, -7, 15500, -14600, 6000,
    ];
    for (n, word) in trimming.into_iter().enumerate() {
        let [low, high, ..] = word.to_le_bytes();
        memory.bytes[0x88 + 2 * n] = low;
        memory.bytes[0x89 + 2 * n] = high;
    }
    let [press, temp] = [415_148_u32, 519_888].map(|raw| (raw << 4).to_be_bytes());
    let hum = 30_000_u16.to_be_bytes();
    memory.bytes[0xf7..0xff].copy_from_slice(&[
        press[1], press[2], press[3], temp[1], temp[2], temp[3], hum[0], hum[1],
    ]);
    memory.bytes[0xa1] = 75;
    // 362, 0, 313, 50 and 30, of 16, 8, 12, 12 and 8 bits.
    memory.bytes[0xe1..0xe8].copy_from_slice(&[0x6a, 0x01, 0, 0x13, 0x29, 0x03, 30]);
    memory.bytes[0xd0] = 0x60;
    memory.bytes[0xf3] = 0;
    memory
}

/// An SSD1306's display memory, a byte for each 8 rows of a column, and its horizontal addressing
/// (SSD1306 datasheet, 8.1.5 and 10.1).
struct Oled {
    memory: [[u8; 128]; 8],
    /// The control byte of the transfer, and the command whose parameters come.
    control: Option<u8>,
    command: Vec<u8>,
    columns: [u8; 2],
    pages: [u8; 2],
    at: [u8; 2],
    on: bool,
}

impl Oled {
    fn new() -> Oled {
        Oled {
            // It powers on with anything in it.
            memory: [[0xa5; 128]; 8],
            control: None,
            command: Vec::new(),
            columns: [0, 127],
            pages: [0, 7],
            at: [0, 0],
            on: false,
        }
    }
}

impl Registers for Oled {
    fn start(&mut self, _read: bool) {
        self.control = None;
    }

    fn write(&mut self, byte: u8) -> bool {
        let Some(control) = self.control else {
            self.control = Some(byte);
            return true;
        };
        if control == 0x40 {
            let [page, column] = &mut self.at;
            self.memory[usize::from(*page)][usize::from(*column)] = byte;
            if *column != self.columns[1] {
                *column += 1;
                return true;
            }
            *column = self.columns[0];
            *page = if *page == self.pages[1] {
                self.pages[0]
            } else {
                *page + 1
            };
            return true;
        }
        assert_eq!(control, 0, "a control byte");
        self.command.push(byte);
        match self.command[..] {
            [0x21, from, to] => (self.columns, self.at[1]) = ([from, to], from),
            [0x22, from, to] => (self.pages, self.at[0]) = ([from, to.min(7)], from),
            [0xae | 0xaf] => self.on = byte == 0xaf,
            [0x21 | 0x22] | [0x21 | 0x22, _] => return true,
            [0x20 | 0x81 | 0x8d | 0xa8 | 0xd3 | 0xd5 | 0xd9 | 0xda | 0xdb] => return true,
            _ => {}
        }
        self.command.clear();
        true
    }

    fn read(&mut self) -> u8 {
        0
    }
}

/// The checksum the sketch makes of a picture.
fn sum(bytes: impl Iterator<Item = u8>) -> u32 {
    bytes.fold(0_u32, |sum, byte| {
        sum.wrapping_mul(31).wrapping_add(byte.into())
    })
}

#[test]
fn a_sensor_and_a_display_share_wire() {
    on_both_roms(|rom| {
        let mut sensor = Target::new(PADS, 0x76, bme280());
        let mut display = Target::new(PADS, 0x3c, Oled::new());
        let chip = &mut chip(rom, flash("sensor"), &PADS);
        let run = wire(chip, &PADS, &mut [&mut sensor, &mut display], 700);
        let oled = &display.registers;
        let shown = sum(oled.memory.as_flattened().iter().copied());
        let reading = "25.08 C, 100653.28 Pa, 55.00 %";
        let lines = ["sensor: 1", "display: 1", reading, reading];
        let app = run.seen.app();
        assert_eq!(app[..4], lines, "{}", rom.name);
        assert_eq!(app[4..], [format!("shown: {shown:08x}"), "done".into()]);
        assert!(oled.on);
        // The box of 20 by 10 at 100, 40, and the top of the "2" at 0, 0.
        assert_eq!(
            oled.memory[5][99..121],
            [&[0][..], &[0xff; 20], &[0]].concat()
        );
        assert_eq!(oled.memory[6][100..120], [0x03; 20]);
        assert_eq!(oled.memory[0][..5], [0x72, 0x49, 0x49, 0x49, 0x46]);
    });
}

/// An ST7789's picture of 240 by 320, and the window it is written through (ST7789V datasheet,
/// 9.1.20 to 9.1.22).
struct Tft {
    /// The level of DC, low for a command.
    data: bool,
    command: u8,
    parameters: Vec<u8>,
    window: [[u16; 2]; 2],
    at: [u16; 2],
    picture: Vec<u16>,
    commands: Vec<u8>,
}

impl Bytes for Tft {
    fn next(&mut self) -> u8 {
        0
    }

    fn take(&mut self, byte: u8) {
        if !self.data {
            self.command = byte;
            self.commands.push(byte);
            self.parameters.clear();
            self.at = self.window.map(|range| range[0]);
            return;
        }
        self.parameters.push(byte);
        match (self.command, &self.parameters[..]) {
            (0x2a | 0x2b, &[a, b, c, d]) => {
                let range = [[a, b], [c, d]].map(u16::from_be_bytes);
                self.window[usize::from(self.command - 0x2a)] = range;
            }
            (0x2c, &[high, low]) => {
                self.parameters.clear();
                let [column, row] = self.at;
                let pixel = usize::from(row) * 240 + usize::from(column);
                self.picture[pixel] = u16::from_be_bytes([high, low]);
                let [columns, rows] = self.window;
                self.at = if column < columns[1] {
                    [column + 1, row]
                } else if row < rows[1] {
                    [columns[0], row + 1]
                } else {
                    [columns[0], rows[0]]
                };
            }
            _ => {}
        }
    }
}

/// The display with its DC pad.
struct Screen {
    port: Port<Tft>,
    dc: u8,
}

impl Device for Screen {
    fn see(&mut self, at: Tick, pad: u8, level: bool) -> Vec<Put> {
        if pad == self.dc {
            self.port.bytes.data = level;
        }
        self.port.see(at, pad, level);
        // It has no pad that answers.
        Vec::new()
    }
}

/// The CRC of an SD card's commands, with the end bit, and that of its blocks (SD Physical Layer
/// Simplified Specification, 4.5).
fn crc7(bytes: &[u8]) -> u8 {
    let bits = bytes
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1));
    let crc = bits.fold(0, |crc: u8, bit| {
        let carry = crc >> 6 & 1 ^ bit;
        ((crc << 1) ^ (carry * 0x09)) & 0x7f
    });
    crc << 1 | 1
}

fn crc16(bytes: &[u8]) -> [u8; 2] {
    let crc = bytes.iter().fold(0_u16, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte) << 8, |crc, _| {
            (crc << 1) ^ ((crc >> 15) * 0x1021)
        })
    });
    crc.to_be_bytes()
}

/// An SDHC card in SPI mode (SD Physical Layer Simplified Specification, chapter 7).
struct Card {
    blocks: Vec<[u8; 512]>,
    /// The clocks it got before it takes a command.
    clocks: u32,
    idle: bool,
    /// It takes `ACMD41` for the first time as it is still starting.
    asked: bool,
    app: bool,
    answers: VecDeque<u8>,
    command: Vec<u8>,
    /// The block a write goes to next, and what of it came so far.
    writes: Option<usize>,
    many: bool,
    block: Vec<u8>,
    log: Vec<u8>,
}

impl Card {
    fn send(&mut self, block: &[u8]) {
        self.answers.extend([0xff, 0xfe]);
        self.answers.extend(block);
        self.answers.extend(crc16(block));
    }

    /// Runs a command of six bytes.
    fn run(&mut self, command: [u8; 6]) {
        assert_eq!(crc7(&command[..5]), command[5], "{command:02x?}");
        let [index, argument @ .., _] = command;
        let argument = u32::from_be_bytes(argument);
        let index = index & 0x3f;
        self.log.push(index);
        let app = std::mem::take(&mut self.app);
        self.answers.clear();
        // A byte goes by before the answer.
        self.answers.push_back(0xff);
        let at = argument as usize;
        match (index, app) {
            (0, _) => self.idle = true,
            (41, true) => {
                assert_eq!(argument, 1 << 30, "it says it knows cards past 2 GB");
                self.idle &= !std::mem::replace(&mut self.asked, true);
            }
            (55, _) => self.app = true,
            _ => {}
        }
        self.answers.push_back(self.idle.into());
        match (index, app) {
            (0 | 55 | 59, _) | (23 | 41 | 42, true) => {}
            (8, _) => self.answers.extend(argument.to_be_bytes()),
            (9, _) => {
                let mut csd = [0; 16];
                csd[0] = 0x40;
                csd[9] = (self.blocks.len() / 1024 - 1) as u8;
                csd[15] = crc7(&csd[..15]);
                self.send(&csd);
            }
            (13, _) => self.answers.push_back(0),
            (17, _) => self.send(&{ self.blocks[at] }),
            (24 | 25, _) => (self.writes, self.many) = (Some(at), index == 25),
            // Voltages of 2.7 to 3.6 V, and a card past 2 GB that has started.
            (58, _) => {
                let started = if self.idle { 0 } else { 0xc0 };
                self.answers.extend([started, 0xff, 0x80, 0]);
            }
            _ => panic!("command {index}, {app}"),
        }
    }
}

impl Bytes for Card {
    fn select(&mut self) {
        self.command.clear();
    }

    fn clock_unselected(&mut self) {
        self.clocks += 1;
    }

    fn next(&mut self) -> u8 {
        self.answers.pop_front().unwrap_or(0xff)
    }

    fn take(&mut self, byte: u8) {
        if let Some(at) = self.writes
            && self.command.is_empty()
        {
            match (self.block.is_empty(), byte) {
                (true, 0xfd) if self.many => {
                    self.writes = None;
                    self.answers.extend([0xff, 0, 0, 0]);
                    return;
                }
                (true, 0xfc | 0xfe) if (byte == 0xfc) == self.many => {}
                (true, _) => return,
                _ => {}
            }
            self.block.push(byte);
            if self.block.len() == 1 + 512 + 2 {
                let block = std::mem::take(&mut self.block);
                assert_eq!(crc16(&block[1..513]), block[513..], "block {at}");
                self.blocks[at] = block[1..513].try_into().unwrap();
                self.writes = self.many.then_some(at + 1);
                // It has the block, and is busy for a while.
                self.answers.extend([0xe5, 0, 0, 0, 0]);
            }
            return;
        }
        if self.command.is_empty() && byte >> 6 != 1 {
            return;
        }
        self.command.push(byte);
        if let Ok(command) = self.command[..].try_into() {
            self.command.clear();
            assert!(self.clocks >= 74, "{} clocks before a command", self.clocks);
            self.run(command);
        }
    }
}

const HELLO: &[u8] = b"a card says hello";

/// A card of 512 KB with a FAT12 volume and HELLO.TXT on it.
fn card() -> Card {
    let mut blocks = vec![[0; 512]; 1024];
    let boot = &mut blocks[0];
    boot[..11].copy_from_slice(b"\xeb\x3c\x90ORBE    ");
    // 512 bytes to a sector, one sector to a cluster, one reserved, one FAT of three sectors, 16
    // names in the root and 1024 sectors.
    boot[11..24].copy_from_slice(&[0, 2, 1, 1, 0, 1, 16, 0, 0, 4, 0xf8, 3, 0]);
    boot[38] = 0x29;
    boot[43..62].copy_from_slice(b"ORBE       FAT12   ");
    boot[510..].copy_from_slice(&[0x55, 0xaa]);
    blocks[1][..5].copy_from_slice(&[0xf8, 0xff, 0xff, 0xff, 0x0f]);
    let entry = &mut blocks[4][..32];
    entry[..12].copy_from_slice(b"HELLO   TXT\x20");
    entry[26] = 2;
    entry[28] = HELLO.len() as u8;
    blocks[5][..HELLO.len()].copy_from_slice(HELLO);
    Card {
        blocks,
        clocks: 0,
        idle: false,
        asked: false,
        app: false,
        answers: VecDeque::new(),
        command: Vec::new(),
        writes: None,
        many: false,
        block: Vec::new(),
        log: Vec::new(),
    }
}

/// Runs the sketch, checks the picture and the card it leaves, and returns what it printed.
fn draw_and_save(rom: &Rom, whole: bool) -> [Vec<(Tick, u8)>; 3] {
    let nets = [18, 19, 23, 5, 15, 2, 4];
    let tft = Tft {
        data: false,
        command: 0,
        parameters: Vec::new(),
        window: [[0, 239], [0, 319]],
        at: [0, 0],
        picture: vec![0xaaaa; 240 * 320],
        commands: Vec::new(),
    };
    let mut screen = Screen {
        port: Port::new([18, 19, 23, 15], 0, tft),
        dc: 2,
    };
    let mut card = Port::new([18, 19, 23, 5], 0, card());
    let chip = &mut chip(rom, flash("screen"), &nets);
    chip.tell_transfers(whole);
    let run = wire(chip, &nets, &mut [&mut screen, &mut card], 1500);
    let lines = [
        "card: 1",
        "type 3, 524288 bytes",
        "read: a card says hello",
        "wrote 1200, 300 right",
        "done",
    ];
    assert_eq!(run.seen.app(), lines, "{}", rom.name);

    let tft = &screen.port.bytes;
    let start = [0x01, 0x11, 0x3a, 0x36, 0x2a, 0x2b, 0x21, 0x13, 0x29];
    assert_eq!(tft.commands[..9], start, "{:02x?}", tft.commands);
    let picture = (0..240 * 320).map(|pixel| {
        let (x, y) = (pixel % 240, pixel / 240);
        // The library puts the 240 rows of such a screen at the end of the 320.
        let Some(y) = usize::checked_sub(y, 80) else {
            return 0xaaaa;
        };
        match (x, y) {
            (239, 239) => 0x1234,
            (20..80, 30..80) => 0xf800,
            (200..208, 10..18) => 0xffff,
            (100..116, 120..136) => (((y - 120) * 16 + x - 100) as u16 * 257).wrapping_add(1),
            _ => 0x001f,
        }
    });
    assert!(picture.eq(tft.picture.iter().copied()), "the picture");

    let blocks = &card.bytes.blocks;
    let sent: String = (0..300).map(|n| format!("{n:03}\n")).collect();
    let written = blocks[5..].as_flattened();
    assert_eq!(written[..HELLO.len()], *HELLO);
    assert_eq!(written[512..512 + sent.len()], *sent.as_bytes());
    assert_eq!(card.bytes.log[..3], [0, 0, 59]);
    run.seen.sent
}

#[test]
fn a_screen_and_an_sd_card_share_spi() {
    on_both_roms(|rom| {
        // Once with each edge of a transfer, and once with each transfer told whole.
        let [edges, whole] = [false, true].map(|whole| draw_and_save(rom, whole));
        assert!(edges == whole, "the prints and their times");
    });
}
