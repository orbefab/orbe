//! An ESP32-S3 beside an `st77916`, sending as Arduino_GFX does: CS is a plain output of the
//! firmware's, SPI2 has no chip select on a pad, RAMWR goes out alone on one lane, and the
//! pixels follow on four, in transfers with no command word. The firmware then waits on TE.

use std::sync::Arc;

use orbe_model::Time;

use crate::blob::Blobs;
use crate::logic::Level;
use crate::name::{Name, Ref};
use crate::netlist::Netlist;
use crate::session::{BUDGET, Session, Status};

use super::fixtures::open;
use super::spi::Program;

const MS: u64 = 1_000_000_000;
const GPIO: u32 = 0x6000_4000;
const IO_MUX: u32 = 0x6000_9000;
const SPI2: u32 = 0x6002_4000;

const CS: u32 = 1 << 10;
const TE: u32 = 1 << 13;
/// Up once TE read high.
const SEEN: u32 = 1 << 21;

/// `SPI_USER`'s command, address and data phases, and its data on four lanes.
const WORD: u32 = 1 << 31 | 1 << 30;
const DATA: u32 = 1 << 27;
const QUAD: u32 = 1 << 13;

const TEON: Send = Send::Register(0x35, &[0]);

/// What one CS low carries.
#[derive(Clone, Copy)]
enum Send {
    /// A command under opcode 0x02, with its parameters on one lane.
    Register(u8, &'static [u8]),
    /// RAMWRC under opcode 0x32 with the first four bytes, then the rest four at a time.
    Pixels(&'static [u8]),
}

/// Two pixels of 0xabcd at the window's corner, then two of 0x1234 below them.
const PIXELS: [u8; 8] = [0xab, 0xcd, 0xab, 0xcd, 0x12, 0x34, 0x12, 0x34];

/// Awake, 16 bits a pixel, and `PIXELS` in the window at column 5 and row 7.
const PICTURE: [Send; 7] = [
    Send::Register(0x11, &[]),
    Send::Register(0x3a, &[0x55]),
    Send::Register(0x2a, &[0, 5, 0, 6]),
    Send::Register(0x2b, &[0, 7, 0, 8]),
    Send::Register(0x2c, &[]),
    Send::Pixels(&PIXELS),
    Send::Register(0x29, &[]),
];

/// The transfers of one `Send`: `SPI_USER`, `SPI_USER2`, `SPI_ADDR` and up to four bytes.
fn transfers(send: Send) -> Vec<(u32, u32, u32, &'static [u8])> {
    let opcode = |code: u32| 7 << 28 | code;
    match send {
        Send::Register(command, params) => {
            let data = if params.is_empty() { 0 } else { DATA };
            vec![(WORD | data, opcode(0x02), u32::from(command) << 16, params)]
        }
        Send::Pixels(bytes) => bytes
            .chunks(4)
            .enumerate()
            .map(|(k, chunk)| {
                let word = if k == 0 { WORD } else { 0 };
                (word | DATA | QUAD, opcode(0x32), 0x3c << 16, chunk)
            })
            .collect(),
    }
}

/// Sends `sends`, then raises `SEEN` once TE reads high.
fn program(sends: &[Send]) -> Vec<u8> {
    let mut words = vec![
        IO_MUX,
        1 << 12,
        1 << 12 | 1 << 9,
        GPIO + 0x500,
        GPIO,
        CS | SEEN,
        CS,
        SPI2,
        0x1f,
        23 << 27,
        0x3,
        1 << 23,
        1 << 24,
        TE,
        SEEN,
    ];
    let first = words.len();
    for (user, user2, addr, data) in sends.iter().copied().flat_map(transfers) {
        let mut word = [0; 4];
        word[..data.len()].copy_from_slice(data);
        words.extend([
            user,
            user2,
            addr,
            (8 * data.len() as u32).saturating_sub(1),
            u32::from_le_bytes(word),
        ]);
    }
    let mut code = Program::new(words);
    // CS high, then its pad and `SEEN`'s driven. The SPI pads on the matrix, TE's input on.
    code.l32r(8, 4)
        .l32r(9, 6)
        .s32i(9, 8, 0x08)
        .l32r(3, 5)
        .s32i(3, 8, 0x24)
        .l32r(2, 0)
        .l32r(3, 1);
    for pad in [10, 11, 12, 14, 15, 16, 21] {
        code.s32i(3, 2, 0x04 + 4 * pad);
    }
    code.l32r(3, 2).s32i(3, 2, 0x04 + 4 * 13).l32r(2, 3);
    // FSPID, FSPICLK, FSPIQ, FSPIWP and FSPIHD.
    for (pad, signal) in [(11, 103), (12, 101), (14, 102), (15, 105), (16, 104)] {
        code.movi(3, signal).s32i(3, 2, 0x54 + 4 * pad);
    }
    // CS0 off and CS5 on in `SPI_MISC`, as ESP-IDF leaves them, 24 address bits, and the clock.
    code.l32r(2, 7)
        .l32r(3, 8)
        .s32i(3, 2, 0x20)
        .l32r(3, 9)
        .s32i(3, 2, 0x14)
        .l32r(3, 10)
        .s32i(3, 2, 0xe8)
        .l32r(6, 11)
        .l32r(4, 12);
    let mut literal = first;
    for &send in sends {
        code.s32i(9, 8, 0x0c);
        for _ in transfers(send) {
            for register in [0x10, 0x18, 0x04, 0x1c, 0x98] {
                code.l32r(3, literal).s32i(3, 2, register);
                literal += 1;
            }
            code.s32i(6, 2, 0x00).s32i(4, 2, 0x00);
            let poll = code.pc();
            code.l32i(3, 2, 0x00).and(5, 3, 4).bnez(5, poll);
        }
        code.s32i(9, 8, 0x08);
    }
    // While TE's bit is 0, read `GPIO_IN` again: `beqz` is `bnez` with bit 6 clear.
    code.l32r(4, 13);
    let wait = code.pc();
    code.l32i(3, 8, 0x3c).and(5, 3, 4);
    let back = wait.wrapping_sub(code.pc() + 4);
    code.raw(&[0x16, 5 | (back as u8 & 0xf) << 4, (back >> 4) as u8]);
    code.l32r(3, 14).s32i(3, 8, 0x08);
    code.raw(&[0x06, 0xff, 0xff]);
    code.elf()
}

fn board(elf: Vec<u8>, stop: u64) -> Netlist {
    let mut blobs = Blobs::new();
    let bytes = elf.len();
    let sha256 = blobs.add(Arc::from(elf));
    let stage = |ohm: f64| {
        format!(
            r#"{{ "high_drop": {{ "value": 0.0, "unit": "V" }},
                  "high_resistance": {{ "value": {ohm:?}, "unit": "ohm" }},
                  "low_drop": {{ "value": 0.0, "unit": "V" }},
                  "low_resistance": {{ "value": {ohm:?}, "unit": "ohm" }} }}"#
        )
    };
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{ "stop_ps": {stop}, "max_step_ps": {MS}, "grid_ps": {MS} }} }},
          "ground": "gnd",
          "nets": ["gnd", "vdd", "cs", "sclk", "d0", "d1", "d2", "d3", "te", "blk", "seen"],
          "parts": [
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "vdd", "n": "gnd" }},
              "voltage": {{ "value": 3.3, "unit": "V" }} }},
            {{ "name": "u1", "kind": "esp32s3",
              "pins": {{ "VCC": "vdd", "GND": "gnd", "GPIO10": "cs", "GPIO11": "d0",
                        "GPIO12": "sclk", "GPIO13": "te", "GPIO14": "d1", "GPIO15": "d2",
                        "GPIO16": "d3", "GPIO21": "seen" }},
              "firmware": {{ "elf": {{ "sha256": "{sha256}", "bytes": {bytes} }} }},
              "output": {mcu},
              "pull_up_resistance": {{ "value": 45000.0, "unit": "ohm" }},
              "leakage_resistance": {{ "value": 66000000.0, "unit": "ohm" }},
              "input_threshold": {{ "low": {{ "value": 0.25, "unit": "1" }},
                                   "high": {{ "value": 0.75, "unit": "1" }} }} }},
            {{ "name": "lcd1", "kind": "st77916",
              "pins": {{ "VCC": "vdd", "GND": "gnd", "CS": "cs", "SCLK": "sclk", "D0": "d0",
                        "D1": "d1", "D2": "d2", "D3": "d3", "RST": "vdd", "TE": "te",
                        "BLK": "blk" }},
              "output": {panel},
              "input_threshold": {{ "low": {{ "value": 0.3, "unit": "1" }},
                                   "high": {{ "value": 0.7, "unit": "1" }} }} }},
            {{ "name": "rblk", "kind": "resistor", "pins": {{ "a": "blk", "b": "gnd" }},
              "resistance": {{ "value": 10000.0, "unit": "ohm" }},
              "ratings": {{ "power": null }} }}
          ]
        }}"#,
        mcu = stage(17.0),
        panel = stage(660.0),
    );
    crate::netlist::parse_with(json.as_bytes(), &blobs).unwrap()
}

/// `sends` run up to `stop`, and the edges the chip read on `pin`: each time and level.
fn run(sends: &[Send], stop: u64, pin: &str) -> (Session, Vec<(u64, bool)>) {
    let mut session = open(&board(program(sends), stop), Vec::new(), BUDGET);
    let start = session.edge_cursor();
    session.advance_to(Time::from_ps(stop));
    assert_eq!(session.status(), Status::Stopped, "{:?}", session.fault());
    assert_eq!(session.diagnostics(), []);
    let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
    let index = session.signals().iter().position(|s| *s == signal).unwrap();
    let (changes, _) = session.edges_since(start).unwrap();
    let edges = changes
        .iter()
        .filter(|change| change.signal == index)
        .map(|change| (change.at.as_ps(), change.level == Level::High))
        .collect();
    (session, edges)
}

#[test]
fn a_picture_sent_the_arduino_gfx_way_lands_in_its_window() {
    let (session, te) = run(&PICTURE, 40 * MS, "GPIO13");
    let display = session.display(&Name::new("lcd1").unwrap()).unwrap();
    assert!(display.panel().flags.display_on);
    let image = display.image();
    let at = |x: usize, y: usize| 2 * (360 * y + x);
    assert_eq!(image[at(5, 7)..][..4], PIXELS[..4]);
    assert_eq!(image[at(5, 8)..][..4], PIXELS[4..]);
    assert_eq!(image.iter().filter(|&&byte| byte != 0).count(), 8);
    assert_eq!(te, [], "TE stays low for a sketch that never turns it on");
}

#[test]
fn a_sketch_that_waits_for_te_goes_on_at_the_first_pulse() {
    let mut sends = PICTURE.to_vec();
    sends.push(TEON);
    let (_, seen) = run(&sends, 20 * MS, "GPIO21");
    let [(at, true)] = seen[..] else {
        panic!("one rise after the pulse: {seen:?}");
    };
    assert!((13 * MS..18 * MS).contains(&at), "{at}");
    let (_, without) = run(&PICTURE, 20 * MS, "GPIO21");
    assert_eq!(without, [], "with no TEON it waits on");
}

/// Section 9.5.2 of the ST77916 sheet: high for at least 1 ms, low for at least 13 ms, once a
/// refresh at 60 Hz. The run ends before the chip's own watchdog, which no program feeds.
#[test]
fn te_pulses_sixty_times_a_second_at_the_pin() {
    let mut sends = PICTURE.to_vec();
    sends.push(TEON);
    let (_, te) = run(&sends, 500 * MS, "GPIO13");
    let rises = te.iter().filter(|(_, level)| *level).count();
    assert!(
        (29..=30).contains(&rises),
        "{rises} pulses in half a second"
    );
    for edges in te.windows(2) {
        let [(from, level), (to, _)] = *edges else {
            unreachable!()
        };
        let least = if level { MS } else { 13 * MS };
        // An edge at the pin follows the drive through the net, a few nanoseconds at most.
        assert!(to - from + 10_000 >= least, "{level} for {} ps", to - from);
    }
}
