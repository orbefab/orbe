//! The SH1106 decoder, called the way the I2C engine calls it: a START, the bytes, a STOP. Each
//! test cites SH1106 V2.3 where the sheet says what it checks.

use orbe_model::{
    Ack, Cx, Device, Dir, Drawn, Fields, I2cTarget, Levels, Time, Value as FieldValue, View,
};

use super::model::{Registers, SH1106_FRAME_BYTES, SH1106_SETTINGS, Sh1106};
use crate::display::panel;

/// What Adafruit SH110X 2.1.15 sends an SH1106G before `display()`, less its `20h 10h`, which
/// `an_ssd1306_command_with_parameters_runs_its_parameters_as_commands` covers: display off,
/// clock, multiplex 64, offset 0, start line 0, DC-DC on, segment remap, COM scan from the top,
/// alternative COM pads, contrast, precharge, VCOM, pump 9 V, normal display, display on.
const INIT: [u8; 25] = [
    0x00, 0xae, 0xd5, 0x80, 0xa8, 0x3f, 0xd3, 0x00, 0x40, 0xad, 0x8b, 0xa1, 0xc8, 0xda, 0x12, 0x81,
    0xff, 0xd9, 0x1f, 0xdb, 0x40, 0x33, 0xa6, 0xa4, 0xaf,
];

struct Bus {
    dev: Sh1106,
    t: u64,
    broke: Vec<&'static str>,
    drawn: Vec<Drawn>,
}

impl Bus {
    fn new() -> Bus {
        let mut dev = Sh1106::new(&Fields::NONE).unwrap();
        dev.input(&mut Cx::default(), Time::ZERO, powered(true));
        Bus {
            dev,
            t: 0,
            broke: Vec::new(),
            drawn: Vec::new(),
        }
    }

    fn at(&mut self) -> Time {
        self.t += 1000;
        Time::from_ps(self.t)
    }

    fn keep(&mut self, cx: Cx) {
        if let Some((rule, _)) = cx.broken() {
            self.broke.push(rule);
        }
        if let Some(drawn) = cx.drawn() {
            self.drawn.push(drawn);
        }
    }

    /// One write transfer of `bytes`, START to STOP.
    fn send(&mut self, bytes: &[u8]) {
        let (mut cx, at) = (Cx::default(), self.at());
        self.dev.start(&mut cx, at, Dir::Write);
        self.keep(cx);
        for &byte in bytes {
            let (mut cx, at) = (Cx::default(), self.at());
            assert_eq!(self.dev.write(&mut cx, at, byte), Ack::Yes);
            self.keep(cx);
        }
        let (mut cx, at) = (Cx::default(), self.at());
        self.dev.stop(&mut cx, at);
        self.keep(cx);
    }

    fn init(&mut self) {
        self.send(&INIT);
    }

    /// A 128 by 64 frame of `byte`, page by page as an SSD1306 page-mode driver or Adafruit
    /// SH110X sends it: `B0h` plus the page, the column's high and low nibbles from `column`,
    /// then 128 data bytes in transfers of 16, 1024 data bytes in all.
    fn frame_from(&mut self, column: u8, byte: u8) {
        for page in 0..8 {
            self.send(&[0x00, 0xb0 | page, 0x10 | column >> 4, column & 0x0f]);
            for _ in 0..8 {
                let mut transfer = vec![0x40];
                transfer.extend_from_slice(&[byte; 16]);
                self.send(&transfer);
            }
        }
    }

    fn frame(&self) -> &[u8] {
        match self.dev.view() {
            View::Screen { frame, .. } => frame,
            _ => unreachable!(),
        }
    }

    /// The glass's lit pixels, as `(x, y)`.
    fn lit(&self) -> Vec<(usize, usize)> {
        let pixels = super::glass(&panel(Sh1106::SHOWS, self.dev.view()), self.frame());
        (0..128 * 64)
            .filter(|k| pixels[k * 4] == 255)
            .map(|k| (k % 128, k / 128))
            .collect()
    }

    fn registers(&self) -> Registers {
        *self.dev.registers()
    }
}

/// The frame an SSD1306 driver sends from column 0 fills RAM columns 0 to 127. The glass shows
/// columns 2 to 129, so its two right columns stay dark and the picture sits two pixels left.
/// From column 2, where SH1106 drivers start, it fills the glass.
#[test]
fn a_frame_from_column_0_leaves_the_glass_two_columns_short_and_from_column_2_fills_it() {
    let mut bus = Bus::new();
    bus.init();
    bus.frame_from(0, 0xff);
    let lit = bus.lit();
    assert_eq!(lit.len(), 126 * 64);
    assert!(
        lit.iter().all(|&(x, _)| x < 126),
        "columns 126 and 127 dark"
    );
    assert_eq!(bus.drawn.len(), 64, "one row per data transfer");
    assert_eq!(bus.frame().len(), SH1106_FRAME_BYTES);
    // With A1h, column address c is segment 131 - c: columns 0 to 127 fill segments 4 to 131.
    for page in 0..8 {
        let ram = &bus.frame()[page * 132..][..132];
        assert_eq!(ram[..4], [0; 4], "page {page}");
        assert!(ram[4..].iter().all(|&byte| byte == 0xff), "page {page}");
    }

    let mut bus = Bus::new();
    bus.init();
    bus.frame_from(2, 0xff);
    assert_eq!(bus.lit().len(), 128 * 64);
    assert!(bus.broke.is_empty(), "{:?}", bus.broke);
}

/// The window of a run is in the RAM's columns, to 131, and the counter stops there without
/// moving to the next page (commands 1 and 2, page 19).
#[test]
fn the_column_counter_stops_at_131_on_its_page() {
    let mut bus = Bus::new();
    bus.init();
    bus.send(&[0x00, 0xb3, 0x18, 0x02]);
    bus.send(&[0x40, 1, 2, 4, 8]);
    let r = bus.registers();
    assert_eq!((r.column, r.page), (131, 3));
    let ram = &bus.frame()[3 * 132..][..132];
    // With A1h, column 130 is segment 1 and column 131 segment 0, which the last byte rewrote.
    assert_eq!((ram[1], ram[0]), (1, 8));
    assert_eq!(
        bus.drawn.last().map(|d| (d.x0, d.y0, d.x1, d.y1, d.bytes)),
        Some((130, 24, 131, 31, 4))
    );
    // A column past 131 has no RAM. The byte is lost and breaks rule `command`.
    let before = bus.frame().to_vec();
    bus.send(&[0x00, 0x19]);
    assert_eq!(bus.registers().column, 0x93);
    bus.send(&[0x40, 0xff]);
    assert_eq!(bus.broke, ["command"]);
    assert_eq!(bus.frame(), before);
}

/// The SH1106 has no `20h`, `21h` or `22h`, and its table says to send nothing it does not list
/// (Command Table, page 31). Each warns, and the bytes an SSD1306 takes as their parameters run
/// as commands: `21h 00h 7Fh` sets the start line to 63, and `22h 00h 07h` the column to 7.
#[test]
fn an_ssd1306_command_with_parameters_runs_its_parameters_as_commands() {
    let mut bus = Bus::new();
    bus.init();
    bus.send(&[0x00, 0x20, 0x00]);
    bus.send(&[0x00, 0x21, 0x00, 0x7f]);
    bus.send(&[0x00, 0x22, 0x00, 0x07]);
    assert_eq!(bus.broke, ["command"; 3]);
    let r = bus.registers();
    assert_eq!(r.start_line, 63);
    assert_eq!((r.column, r.page), (7, 0));
    // The SSD1306's charge pump, deactivate scroll and scroll setup are not its commands
    // either, and their parameters run as commands too: `8Dh 14h` sets the column's high bits.
    let mut bus = Bus::new();
    bus.send(&[0x00, 0x8d, 0x14, 0x2e, 0x26, 0x00, 0xa3, 0x00, 0x40]);
    assert_eq!(bus.broke, ["command"; 4]);
    assert_eq!(bus.registers().column, 0x40);
}

/// `ADh` then `8Ah` turns the DC-DC converter off, and with no outside `VPP` the glass is dark
/// with the display on. `8Bh`, the reset value, lights it (command 10 and Table 8, page 22).
#[test]
fn the_glass_is_lit_only_while_the_dc_dc_converter_is_on() {
    let mut bus = Bus::new();
    assert_eq!(bus.registers().dc_dc, 0x8b, "on at reset");
    bus.send(&[0x00, 0xaf]);
    bus.frame_from(2, 0x01);
    assert_eq!(bus.lit().len(), 128 * 8, "lit with display on alone");
    bus.send(&[0x00, 0xae, 0xad, 0x8a, 0xaf]);
    assert!(bus.lit().is_empty(), "dark with the converter off");
    bus.send(&[0x00, 0xae, 0xad, 0x8b, 0xaf]);
    assert_eq!(bus.lit().len(), 128 * 8);
    // A byte other than 8Ah or 8Bh after ADh breaks rule `command` and changes nothing.
    bus.send(&[0x00, 0xad, 0x14]);
    assert_eq!(bus.broke, ["command"]);
    assert_eq!(bus.registers().dc_dc, 0x8b);
    let view = bus.dev.view();
    let shown = panel(Sh1106::SHOWS, view);
    assert_eq!(shown.kind, "sh1106");
    assert_eq!(
        shown
            .settings
            .iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>(),
        SH1106_SETTINGS
    );
    assert_eq!(shown.settings.get("dc_dc"), Some(0x8b));
}

/// The rest of the table: `10h` to `1Fh` take four bits, a multiplex ratio of 1 is allowed,
/// `C0h` to `CFh` set the scan by bit 3, `DAh` keeps bit 4, `30h` to `33h` are stored, and
/// `E0h` then `EEh` return the counter to where read-modify-write began (pages 19 to 29).
#[test]
fn the_sh1106_table_runs_where_the_ssd1306_one_differs() {
    let mut bus = Bus::new();
    let reset = bus.registers();
    assert_eq!(
        (
            reset.contrast,
            reset.multiplex,
            reset.com_pins,
            reset.stored
        ),
        (0x80, 63, 0x12, 0)
    );
    bus.send(&[0x00, 0xa8, 0x00, 0xc9, 0xda, 0x02, 0x32, 0x1f, 0x00]);
    let r = bus.registers();
    assert_eq!((r.multiplex, r.com_scan, r.com_pins), (0, true, 0x02));
    assert_eq!((r.stored, r.column), (8, 0xf0));
    assert!(bus.broke.is_empty(), "{:?}", bus.broke);
    bus.send(&[0x00, 0xc7]);
    assert!(!bus.registers().com_scan);

    let mut bus = Bus::new();
    bus.send(&[0x00, 0x0a, 0x10, 0xe0]);
    bus.send(&[0x40, 1, 2, 3]);
    bus.send(&[0x00, 0xee]);
    assert_eq!(bus.registers().column, 10);
    bus.send(&[0x40, 9]);
    assert_eq!(bus.frame()[10], 9, "the next byte goes back to column 10");
    assert_eq!(bus.frame()[11..13], [2, 3]);
}

/// The draw adds the pump's current, here the DC-DC converter's, only while it is on: with
/// `ADh 8Ah` the lit display draws its logic current alone.
#[test]
fn the_draw_adds_the_pump_only_with_the_dc_dc_converter_on() {
    let draw = [
        ("sleep_na", FieldValue::Int(1_000)),
        ("logic_na", FieldValue::Int(180_000)),
        ("half_lit_na", FieldValue::Int(17_300_000)),
        ("all_lit_na", FieldValue::Int(23_100_000)),
        ("holds_above_mv", FieldValue::Int(1_650)),
    ];
    let mut bus = Bus::new();
    bus.dev = Sh1106::new(&Fields::new(&draw)).unwrap();
    bus.dev
        .input(&mut Cx::default(), Time::from_ps(1), powered(true));
    let amps = |bus: &Bus| bus.dev.draw().amps;
    assert!((amps(&bus) - 1e-6).abs() < 1e-12, "display off sleeps");
    bus.init();
    bus.send(&[0x00, 0xa5]);
    assert!((amps(&bus) - (180e-6 + 23.1e-3)).abs() < 1e-12);
    bus.send(&[0x00, 0xad, 0x8a]);
    assert!((amps(&bus) - 180e-6).abs() < 1e-12, "the logic alone");
}

/// Unpowered at t = 0 it answers nothing. Losing the supply loses the RAM and resets the
/// registers, the DC-DC converter back on, and power returning leaves the glass dark until the
/// display is turned on again (Reset Circuit, page 18).
#[test]
fn a_supply_below_the_minimum_loses_the_ram_and_resets_the_registers() {
    let mut dev = Sh1106::new(&Fields::NONE).unwrap();
    assert!(!dev.awake());
    assert_eq!(
        dev.write(&mut Cx::default(), Time::from_ps(1), 0x00),
        Ack::No
    );
    let mut bus = Bus::new();
    bus.init();
    bus.send(&[0x00, 0xad, 0x8a]);
    bus.frame_from(2, 0xff);
    bus.dev
        .input(&mut Cx::default(), Time::from_ps(1), powered(false));
    assert!(bus.lit().is_empty());
    assert_eq!(bus.frame(), &[0; SH1106_FRAME_BYTES]);
    bus.dev
        .input(&mut Cx::default(), Time::from_ps(2), powered(true));
    assert_eq!(bus.registers(), Registers::SH1106_RESET);
    bus.send(&[0x00, 0xaf]);
    assert!(bus.lit().is_empty(), "power-on RAM is empty");
}

/// SCL and SDA high, RES# high, and the supply watch at `on`.
fn powered(on: bool) -> Levels {
    Levels::from_slice(&[true, true, true, on])
}
